// media-worker.js (WEB-W10d): the codec string, the NV12 packing and the slot protocol against a fake WebCodecs
// VideoDecoder (not shipped; run with node: build\tools\emsdk\node\<version>\node.exe
// src\front\web\tests\media-worker.test.js).
'use strict';
const assert = require('assert');
const path = require('path');

const posted = [];
global.postMessage = (m) => posted.push(m);
const W = require(path.join(__dirname, '..', 'page', 'media-worker.js'));

// ---- the codec string from the first SPS (High profile 4.0: 0x64 0x00 0x28)
assert.strictEqual(W.codecOf(new Uint8Array([0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac])), 'avc1.640028');
assert.strictEqual(W.codecOf(new Uint8Array([0, 0, 1, 0x65, 0x88, 0x80, 0, 0])), null);

// ---- packing: I420 3x2 (odd width) and NV12 with padded strides
{
  // Y stride 4, U/V stride 2 (chroma 2x1)
  const src = new Uint8Array([1, 2, 3, 0, 4, 5, 6, 0, 10, 11, 20, 21]);
  const out = W.packNV12('I420', src, [{ offset: 0, stride: 4 }, { offset: 8, stride: 2 }, { offset: 10, stride: 2 }], 3, 2);
  assert.deepStrictEqual([...out], [1, 2, 3, 0, 4, 5, 6, 0, 10, 20, 11, 21]);
  const nv = new Uint8Array([1, 2, 9, 9, 3, 4, 9, 9, 7, 8, 9, 9]);
  const o2 = W.packNV12('NV12', nv, [{ offset: 0, stride: 4 }, { offset: 8, stride: 4 }], 2, 2);
  assert.deepStrictEqual([...o2], [1, 2, 3, 4, 7, 8]);
  assert.strictEqual(W.packNV12('RGBA', nv, [{ offset: 0, stride: 8 }], 2, 1), null);
  assert.strictEqual(W.colourBits({ matrix: 'bt709', fullRange: false }), 3);
  assert.strictEqual(W.colourBits({ matrix: 'smpte170m', fullRange: true }), 5);
  assert.strictEqual(W.colourBits(null), 0);
}

// ---- the protocol against a fake VideoDecoder whose pictures come out asynchronously, in presentation order
const made = [];
global.EncodedVideoChunk = class { constructor(c) { Object.assign(this, c); } };
global.VideoDecoder = class {
  constructor(cb) { this.cb = cb; this.state = 'unconfigured'; this.chunks = []; made.push(this); }
  configure(c) { this.config = c; this.state = 'configured'; }
  decode(chunk) {
    if (this.state !== 'configured') throw new Error('not configured');
    this.chunks.push(chunk);
    // a 2x2 I420 picture whose luma is the chunk's first data byte after the start code's NAL header
    setTimeout(() => this.cb.output(frame(chunk.timestamp, chunk.data[chunk.data.length - 1])), 0);
  }
  async flush() { await new Promise((r) => setTimeout(r, 1)); }
  reset() { this.state = 'unconfigured'; }
  close() { this.state = 'closed'; }
};
let closed = 0;
function frame(ts, v) {
  return {
    timestamp: ts, format: 'I420', visibleRect: { width: 2, height: 2 }, colorSpace: { matrix: 'bt709', fullRange: false },
    allocationSize: () => 6,
    copyTo: async (buf) => { buf.set([v, v, v, v, 128, 129]); return [{ offset: 0, stride: 2 }, { offset: 4, stride: 1 }, { offset: 5, stride: 1 }]; },
    close: () => { closed++; },
  };
}

const mem = { buffer: new SharedArrayBuffer(1 << 16) };
const TABLE = 1024, DATA = 8192, OUT = 16384;
W.setMemory(mem, TABLE, 4);
const i32 = new Int32Array(mem.buffer, TABLE, 16 + 16 * 4);
const s = 16;
const req = (op, id, addr = 0, len = 0, pts = 0, flags = 0) => {
  i32.fill(0, s, s + 16);
  [i32[s + 1], i32[s + 2], i32[s + 3], i32[s + 5], i32[s + 6], i32[s + 8]] = [op, id, addr, len, pts, flags];
  return W.serve(i32, s);
};
const tick = () => new Promise((r) => setTimeout(r, 5));

(async () => {
  const id = await req(1, 0);
  assert.ok(id > 0, 'open gives an id');
  // a key unit: SPS + PPS + IDR, then the luma byte 0x50
  const key = [0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0, 0, 0, 1, 0x68, 0xee, 0, 0, 1, 0x65, 0x50];
  new Uint8Array(mem.buffer, DATA, key.length).set(key);
  assert.strictEqual(await req(2, id, DATA, key.length, 16666, 1), 0);
  assert.strictEqual(made[0].config.codec, 'avc1.64001f');
  assert.strictEqual(made[0].config.optimizeForLatency, true);
  assert.strictEqual(made[0].chunks[0].type, 'key');
  assert.strictEqual(await req(3, id, OUT, 100), 0, 'nothing ready before the output callback ran');
  await tick();
  // too small a buffer: the size it needs (stride 2 x 2 rows + 1 chroma row of 2)
  assert.strictEqual(await req(3, id, OUT, 1), -2);
  assert.strictEqual(i32[s + 15], 6);
  assert.strictEqual(await req(3, id, OUT, 100), 1);
  assert.deepStrictEqual([...new Uint8Array(mem.buffer, OUT, 6)], [0x50, 0x50, 0x50, 0x50, 128, 129]);
  assert.deepStrictEqual([i32[s + 10], i32[s + 11], i32[s + 12], i32[s + 14]], [2, 2, 16666, 3]);
  assert.strictEqual(closed, 1, 'the frame is closed once copied');
  // a delta unit, then drain: its picture is ready after the drain
  const p = [0, 0, 0, 1, 0x41, 0x60];
  new Uint8Array(mem.buffer, DATA, p.length).set(p);
  assert.strictEqual(await req(2, id, DATA, p.length, 33333, 0), 0);
  assert.strictEqual(made[0].chunks[1].type, 'delta');
  assert.strictEqual(await req(4, id), 0);
  assert.strictEqual(await req(3, id, OUT, 100), 1);
  assert.strictEqual(i32[s + 12], 33333);
  // a reset unconfigures; the next key unit configures again with the codec it carries
  assert.strictEqual(await req(5, id), 0);
  new Uint8Array(mem.buffer, DATA, key.length).set(key);
  assert.strictEqual(await req(2, id, DATA, key.length, 0, 1), 0);
  assert.strictEqual(made[0].state, 'configured');
  assert.strictEqual(await req(6, id), 0);
  assert.strictEqual(await req(3, id, OUT, 100), -5, 'a closed decoder is gone');
  console.log('media-worker: all passed');
})().catch((e) => { console.error(e); process.exit(1); });
