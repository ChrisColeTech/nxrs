// The media worker (WEB-W10d): the movie decoders' H.264 through the browser's WebCodecs VideoDecoder. An engine
// thread never returns to its event loop, so the decoders' output callbacks could never run there; they run here.
// Started by the page (boot.js) when the engine publishes its table (os/src/web/media.rs, the engine's side).
//
// Protocol: a table of 32-bit words in linear memory; header 16 words ([0] doorbell, [1] slot count, [2] version,
// [3] slots freed), then slots of 16 words: [0] state 0 idle / 4 claimed / 1 requested / 3 taken here / 2 done,
// [1] op, [2] decoder id, [3..5) address, [5] length or capacity, [6..8) time (µs), [8] flags (bit 0 key), [9] result;
// a taken picture adds [10] width, [11] height, [12..14) time, [14] colour (bit 0 matrix declared, bit 1 BT.709,
// bit 2 full range), [15] bytes needed (result -2). Ops: 1 open H.264 (result: the decoder id), 2 decode one access
// unit (Annex B; copied before the answer), 3 take one picture (1, or 0 when none is ready), 4 drain (every held
// picture out), 5 reset, 6 close. Pictures are kept as tight NV12 (stride = width rounded up to even) until taken;
// each VideoFrame is closed as soon as it is copied.
'use strict';

const OP_OPEN = 1, OP_DECODE = 2, OP_TAKE = 3, OP_DRAIN = 4, OP_RESET = 5, OP_CLOSE = 6;

let memory = null;
let table = 0;
let slots = 0;
let nextId = 1;
const decs = new Map(); // id -> decoder state

const log = (text) => postMessage({ log: text });
const hex = (n) => n.toString(16).padStart(2, '0');

// The first SPS of an Annex B unit: its codec string avc1.PPCCLL (profile_idc, constraint flags, level_idc), or null.
function codecOf(au) {
  for (let i = 0; i + 6 < au.length; i++) {
    if (au[i] === 0 && au[i + 1] === 0 && au[i + 2] === 1) {
      if ((au[i + 3] & 31) === 7) return `avc1.${hex(au[i + 4])}${hex(au[i + 5])}${hex(au[i + 6])}`;
      i += 2;
    }
  }
  return null;
}

// A frame's planes (copyTo's layout) as tight NV12 of w x h; null for a format other than NV12 / I420(A).
function packNV12(fmt, src, layout, w, h) {
  const stride = (w + 1) & ~1, cw = (w + 1) >> 1, ch = (h + 1) >> 1;
  const out = new Uint8Array(stride * h + stride * ch);
  const [Y, A, B] = layout;
  for (let r = 0; r < h; r++) out.set(src.subarray(Y.offset + r * Y.stride, Y.offset + r * Y.stride + w), r * stride);
  const base = stride * h;
  if (fmt === 'NV12') {
    for (let r = 0; r < ch; r++) out.set(src.subarray(A.offset + r * A.stride, A.offset + r * A.stride + cw * 2), base + r * stride);
  } else if (fmt === 'I420' || fmt === 'I420A') {
    for (let r = 0; r < ch; r++) {
      const o = base + r * stride, u = A.offset + r * A.stride, v = B.offset + r * B.stride;
      for (let x = 0; x < cw; x++) {
        out[o + 2 * x] = src[u + x];
        out[o + 2 * x + 1] = src[v + x];
      }
    }
  } else {
    return null;
  }
  return out;
}

function colourBits(cs) {
  let c = 0;
  if (cs && cs.matrix) {
    if (cs.matrix === 'bt709') c |= 3;
    else if (cs.matrix === 'bt470bg' || cs.matrix === 'smpte170m') c |= 1;
  }
  if (cs && cs.fullRange) c |= 4;
  return c;
}

async function framePicture(d, frame) {
  try {
    const w = frame.visibleRect.width, h = frame.visibleRect.height;
    const buf = new Uint8Array(frame.allocationSize());
    const layout = await frame.copyTo(buf);
    const data = packNV12(frame.format, buf, layout, w, h);
    if (!data) {
      if (!d.saidFormat) log(`[RED] media: decoder ${d.id}: pictures in ${frame.format}, not NV12 or I420: not handed to the game`);
      d.saidFormat = true;
      d.lost++;
      return;
    }
    d.frames.push({ w, h, pts: frame.timestamp, colour: colourBits(frame.colorSpace), data });
    d.outputs++;
  } catch (e) {
    d.lost++;
    if (!d.saidCopy) log(`[RED] media: decoder ${d.id}: a picture could not be copied out: ${e.message || e}`);
    d.saidCopy = true;
  } finally {
    frame.close();
  }
}

function makeDecoder(VD) {
  const d = { id: nextId++, dec: null, codec: null, frames: [], chain: Promise.resolve(), broken: null, inputs: 0, outputs: 0, lost: 0 };
  d.dec = new VD({
    output: (frame) => { d.chain = d.chain.then(() => framePicture(d, frame)); },
    error: (e) => {
      d.broken = String(e.message || e);
      log(`[RED] media: decoder ${d.id} (${d.codec}): ${d.broken}`);
    },
  });
  return d;
}

function configure(d, au) {
  const codec = codecOf(au) || d.codec;
  if (!codec) return false;
  if (d.dec.state !== 'configured' || codec !== d.codec) {
    if (!d.codec) log(`media: decoder ${d.id}: ${codec} through WebCodecs`);
    d.codec = codec;
    d.dec.configure({ codec, optimizeForLatency: true, hardwareAcceleration: 'no-preference' });
  }
  return true;
}

function mem8(addr, n) {
  return new Uint8Array(memory.buffer, addr, n);
}

// One request; returns the result word (the slot's other answer words written here too).
async function serve(i32, s) {
  const op = i32[s + 1], id = i32[s + 2] >>> 0;
  const addr = (i32[s + 3] >>> 0) + (i32[s + 4] >>> 0) * 4294967296;
  const len = i32[s + 5] >>> 0;
  if (op === OP_OPEN) {
    const VD = globalThis.VideoDecoder;
    if (!VD) {
      log('[RED] media: this browser has no WebCodecs VideoDecoder');
      return -1;
    }
    const d = makeDecoder(VD);
    decs.set(d.id, d);
    return d.id;
  }
  const d = decs.get(id);
  if (!d) return -5;
  if (op === OP_DECODE) {
    if (d.broken) {
      // a failed decoder (WebCodecs closes it): a new one takes the next key unit
      if (!(i32[s + 8] & 1)) return -3;
      const n = makeDecoder(globalThis.VideoDecoder);
      d.dec = n.dec;
      d.broken = null;
      d.codec = null;
      log(`media: decoder ${d.id}: made again after its failure`);
    }
    const au = mem8(addr, len).slice();
    if (!configure(d, au)) {
      if (!d.saidSps) log(`[RED] media: decoder ${d.id}: a key unit without a sequence parameter set before any: not decoded`);
      d.saidSps = true;
      return -4;
    }
    const pts = (i32[s + 6] >>> 0) + i32[s + 7] * 4294967296;
    try {
      d.dec.decode(new EncodedVideoChunk({ type: i32[s + 8] & 1 ? 'key' : 'delta', timestamp: pts, data: au }));
    } catch (e) {
      log(`[RED] media: decoder ${d.id}: decode: ${e.message || e}`);
      return -3;
    }
    d.inputs++;
    return 0;
  }
  if (op === OP_TAKE) {
    const f = d.frames[0];
    if (!f) return 0;
    if (f.data.length > len) {
      i32[s + 15] = f.data.length;
      return -2;
    }
    d.frames.shift();
    mem8(addr, f.data.length).set(f.data);
    i32[s + 10] = f.w;
    i32[s + 11] = f.h;
    i32[s + 12] = f.pts % 4294967296;
    i32[s + 13] = Math.floor(f.pts / 4294967296);
    i32[s + 14] = f.colour;
    return 1;
  }
  if (op === OP_DRAIN) {
    try {
      if (d.dec.state === 'configured') await d.dec.flush();
    } catch (e) {
      log(`[RED] media: decoder ${d.id}: flush: ${e.message || e}`);
    }
    await d.chain;
    return d.broken ? -3 : 0;
  }
  if (op === OP_RESET || op === OP_CLOSE) {
    try {
      if (op === OP_CLOSE) d.dec.close();
      else if (d.dec.state !== 'closed') d.dec.reset();
    } catch { /* already closed */ }
    await d.chain;
    d.frames = [];
    if (op === OP_CLOSE) {
      log(`media: decoder ${d.id} closed: ${d.inputs} units in, ${d.outputs} pictures out${d.lost ? `, ${d.lost} lost` : ''}`);
      decs.delete(id);
    }
    return 0;
  }
  return -6;
}

async function handle(i32, s) {
  let r;
  try {
    r = await serve(i32, s);
  } catch (e) {
    log(`[RED] media: op ${i32[s + 1]}: ${e.message || e}`);
    r = -7;
  }
  i32[s + 9] = r;
  Atomics.store(i32, s, 2);
  Atomics.notify(i32, s);
}

async function loop() {
  const i32 = new Int32Array(memory.buffer, table, 16 + 16 * slots);
  for (;;) {
    const bell = Atomics.load(i32, 0);
    for (let i = 0; i < slots; i++) {
      const s = 16 + 16 * i;
      if (Atomics.compareExchange(i32, s, 1, 3) === 1) handle(i32, s);
    }
    const w = Atomics.waitAsync(i32, 0, bell);
    if (w.async) await w.value;
  }
}

globalThis.onmessage = (e) => {
  if (!e.data.start) return;
  ({ memory, table } = e.data.start);
  slots = new Int32Array(memory.buffer, table, 16)[1];
  log(`media: serving the movie decoders (${slots} slots at ${table}; WebCodecs VideoDecoder ${globalThis.VideoDecoder ? 'present' : 'absent'})`);
  loop();
};

if (typeof module !== 'undefined') module.exports = { codecOf, packNV12, colourBits, serve, decs, setMemory: (m, t, n) => { memory = m; table = t; slots = n; } };
