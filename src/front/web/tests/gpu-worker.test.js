// gpu-worker.js's pipeline creation (WEB-W8e), against a fake WebGPU device (not shipped; run with node:
// build\tools\emsdk\node\<version>\node.exe src\front\web\tests\gpu-worker.test.js). The worker script runs in a vm context whose
// later scripts see its top-level bindings (objs, run, settlePipelines, ...).
'use strict';
const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

function worker() {
  const posted = [];
  const ctx = vm.createContext({
    posted, console, TextDecoder, URL, performance, setTimeout,
    setInterval: () => 0,
    postMessage: (m) => posted.push(m),
    MessageChannel: class { constructor() { this.port1 = {}; this.port2 = { postMessage() {} }; } },
    self: { location: { href: 'http://127.0.0.1/' } },
    navigator: {},
  });
  vm.runInContext(fs.readFileSync(path.join(__dirname, '..', 'page', 'gpu-worker.js'), 'utf8'), ctx);
  // a fake device whose async pipelines resolve when the test says so; the sync calls are counted
  vm.runInContext(`
    var pending = [], syncMade = 0, scopes = [];
    device = {
      createRenderPipelineAsync: (d) => new Promise((ok, no) => pending.push({ d, ok, no })),
      createComputePipelineAsync: (d) => new Promise((ok, no) => pending.push({ d, ok, no })),
      createRenderPipeline: (d) => { syncMade++; return { invalid: true, d }; },
      createComputePipeline: (d) => { syncMade++; return { invalid: true, d }; },
      pushErrorScope: (f) => scopes.push(f),
      popErrorScope: () => { scopes.pop(); return Promise.resolve({ message: 'bad blend' }); },
      features: new Set(),
    };
    D8 = new Uint8Array(4096);
    DV = new DataView(D8.buffer);
    var op = (o, j) => { const b = new TextEncoder().encode(JSON.stringify(j)); D8.set(b, 0); return run(o, 0, b.length); };
  `, Object.assign(ctx, { TextEncoder }));
  return ctx;
}
const js = (ctx, code) => vm.runInContext(code, ctx);
const tick = () => new Promise((r) => setTimeout(r, 0));

const tests = {
  async 'a render pipeline is compiled asynchronously and is there once settled'() {
    const w = worker();
    js(w, `op(OP.RPIPE, { id: 7, layout: 1, vertex: { module: 2, entryPoint: 'vs', buffers: [] }, primitive: {}, multisample: {} })`);
    assert.strictEqual(js(w, 'pending.length'), 1, 'createRenderPipelineAsync called');
    assert.strictEqual(js(w, 'syncMade'), 0, 'no synchronous pipeline');
    assert.strictEqual(js(w, 'pipesPending.length'), 1, 'the next submission waits for it');
    let settled = false;
    js(w, 'settlePipelines()').then(() => { settled = true; });
    await tick();
    assert.strictEqual(settled, false, 'the submission does not start before the compile');
    js(w, `pending[0].ok({ pipeline: 7 })`);
    await tick(); await tick();
    assert.strictEqual(settled, true);
    assert.strictEqual(js(w, 'objs.get(7).pipeline'), 7);
    assert.strictEqual(js(w, 'pipesPending.length'), 0);
  },
  async 'a compute pipeline too'() {
    const w = worker();
    js(w, `op(OP.CPIPE, { id: 9, layout: 1, module: 3, entry: 'main' })`);
    assert.strictEqual(js(w, 'pending[0].d.compute.entryPoint'), 'main');
    js(w, `pending[0].ok({ compute: 9 })`);
    await js(w, 'settlePipelines()');
    assert.strictEqual(js(w, 'objs.get(9).compute'), 9);
  },
  async 'an invalid pipeline falls back to the synchronous call: the same invalid object and its message'() {
    const w = worker();
    js(w, `op(OP.RPIPE, { id: 4, layout: 1, vertex: { module: 2, entryPoint: 'vs', buffers: [] }, primitive: {}, multisample: {} })`);
    js(w, `pending[0].no(new Error('GPUPipelineError'))`);
    await js(w, 'settlePipelines()');
    await tick();
    assert.strictEqual(js(w, 'syncMade'), 1);
    assert.strictEqual(js(w, 'objs.get(4).invalid'), true);
    assert.strictEqual(js(w, 'scopes.length'), 0, 'the error scope is popped');
    assert.ok(js(w, 'posted').some((m) => /render pipeline 4: bad blend/.test(m.log)), 'the validation message is logged');
  },
  async 'a sampler twin takes or drops the comparison its binding needs (WEB-W10e)'() {
    const w = worker();
    js(w, `var made = []; device.createSampler = (d) => { made.push(d); return { d }; }`);
    js(w, `op(OP.SAMPLER, { id: 20, magFilter: 'linear', minFilter: 'linear', mipmapFilter: 'linear', maxAnisotropy: 4 })`);
    // (deepEqual: the objects come from the vm's realm)
    assert.deepEqual(js(w, 'made[0]'), { magFilter: 'linear', minFilter: 'linear', mipmapFilter: 'linear', maxAnisotropy: 4 });
    // a comparison binding: the twin compares 'always', keeps the filters
    js(w, `op(OP.SAMPLER, { id: 21, twinOf: 20, nearest: false, compare: 'always' })`);
    assert.deepEqual(js(w, 'made[1]'), { magFilter: 'linear', minFilter: 'linear', mipmapFilter: 'linear', maxAnisotropy: 4, compare: 'always' });
    // a plain binding given a comparing sampler: compare removed
    js(w, `op(OP.SAMPLER, { id: 22, twinOf: 21, nearest: false, compare: null })`);
    assert.strictEqual(js(w, `'compare' in made[2]`), false);
    assert.strictEqual(js(w, 'made[2].magFilter'), 'linear');
    // the nearest twin as before (no `nearest` field: nearest)
    js(w, `op(OP.SAMPLER, { id: 23, twinOf: 21, compare: null })`);
    assert.deepEqual(js(w, 'made[3]'), { magFilter: 'nearest', minFilter: 'nearest', mipmapFilter: 'nearest', maxAnisotropy: 1 });
    assert.strictEqual(js(w, 'objs.get(23).d.magFilter'), 'nearest');
  },
  async 'settling with nothing pending returns at once'() {
    const w = worker();
    await js(w, 'settlePipelines()');
    assert.strictEqual(js(w, 'posted.length'), 0);
  },
  async 'the worker notes its events only while the chain trace runs and writes them when it ends (WEB-W10f)'() {
    const w = worker();
    js(w, 'H = new Int32Array(64)');
    js(w, `wnote('sb', 1)`);
    assert.strictEqual(js(w, 'wEvs.length'), 0, 'nothing noted while H_TRACE is 0');
    js(w, `H[H_TRACE] = 1; wnote('sb', 100); wnote('se', 7)`);
    assert.strictEqual(js(w, 'posted.length'), 0, 'nothing written while the trace runs');
    js(w, `H[H_TRACE] = 0; wnote('sd', 7)`);
    const logs = js(w, 'posted').map((m) => m.log);
    assert.strictEqual(logs.length, 1);
    assert.match(logs[0], /^wchain sb@[\d.]+:100 se@[\d.]+:7$/, 'the noted events, the one after the end left out');
    const t = +logs[0].match(/sb@([\d.]+)/)[1];
    assert.ok(Math.abs(t - (performance.timeOrigin + performance.now())) < 5000, 'on timeOrigin + now');
    assert.strictEqual(js(w, 'wEvs.length'), 0);
  },
};

(async () => {
  let failed = 0;
  for (const [name, f] of Object.entries(tests)) {
    try {
      await f();
      console.log(`ok   ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAIL ${name}\n     ${e.stack}`);
    }
  }
  console.log(`${Object.keys(tests).length - failed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
