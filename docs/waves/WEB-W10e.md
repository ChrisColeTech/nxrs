# WEB-W10e: MK8D's race in Chrome, from ~11 FPS toward 60, and the comparison-sampler error

Branch `web-w10e` (from `gameplay-harness` 15ee96d). Title: Mario Kart 8 Deluxe (0100152000022000), web folder
`P:\Games\Nintendo\DUMPS\Mario Kart 8 Deluxe\nxrs-web\Mario Kart 8 Deluxe 1G1U1D`. Chrome on GPU 1 only
(`--use-adapter-luid=0,113326`), one game process on GPU 1 at a time (60 s clear of any other before a run).
Baseline: `build/WEB/W10d/mk8d/run5` (W10d's last run). Evidence `build/WEB/W10e`.

## Baseline facts (W10d run5, read before any change)

- Race 10.4-13.6 FPS (page present rate; `pacing` 11.6-15.2). Native, same race
  (`build/play/20261128-022358-mk8d`): 59.5-60.0 FPS.
- `slow frame` lines in the race: 64-74 ms a frame, `replay 23 ms`, `sets 45-58 ms`, `vertex input 30-45 ms`,
  ~1,010 draws. Native: replay 3.4 ms, sets 6.4, vertex input 0.8, 1,148 draws.
- The translate line (600 frames): **lanes 124 ms a frame together, 61 ms of it waiting for the pools' lock at
  resolves**; replay thread waits 8 ms a frame for the lanes. Native: lanes 6-8 ms together, 0.00 ms at resolves.
- Address caches a frame: `resolve 3592 found / 4281 asked mem`: ~4,300 `mem::resolve` calls a frame go under the
  pools' lock.
- Why only the web: `mem::resolve_in`, for a pool "compared by use" (web: no write watch, `Pool::web_sync`), never
  takes the lane caches (`PLAIN`, `LAST`) and always takes the pools' lock to compare the range's pages with the
  snapshot, even when every page of the range was already compared in this sync. Compare work itself is small
  (29 MB in 4.5 ms a frame); the serialization of 5-6 lanes on one lock is the cost.
- At 229 s: `[RED] web: a rgba8unorm texture bound where the shader reads depth: a stand-in`, then `bind group ...:
  Non-comparison sampler ... is incompatible with comparison sampler binding` (92 errors to 247 s).

## Plan

1. **Comparison sampler.** `submit.rs` `group()` puts the game's sampler into a `comparison` binding (the WGSL reads
   it as `sampler_comparison`, a Maxwell depth-compare TEX) whatever the sampler is; the game's sampler there has
   `compareEnable = 0`. WebGPU requires a comparison sampler for that binding (and a non-comparison one for a
   `filtering` / `non-filtering` binding). Fix: the ICD remembers whether each sampler compares; `group()` binds a
   twin made for the binding (`compare` added as `always` / removed / nearest filtering), cached per (sampler,
   kind). Pure choice `twin_for(compares, binding type)` with a unit test; worker `SAMPLER` op takes the twin's
   overrides (node test).
2. **Race FPS, structural first**:
   - (a) resolves of by-use pools without the pools' lock when every page of the range was already compared in
     this sync (a per-pool record of the pages seen this sync, readable without the lock); measured by the
     translate line's "at resolves" wait and the lanes' total.
   - (b) then the next largest cost by the slow-frame split and a CPU profile of the workers (`drive.mjs --cpu`):
     descriptor sets (bind group / layout content caches, per-draw allocations), vertex input, the ICD's global
     object lock.
   - Each step: one run on W10d run5's route (drive.mjs, X every 2 s from 30 s, 250 s), FPS and the stage splits
     against run5.
3. If both are done: the duplicate colour target's higher slot, graphics-stage storage aliasing, 2D-array views of
   3D textures, each with a test.

Expected files: `src/graphics/src/web/{submit,obj,icd}.rs`, `src/front/web/page/gpu-worker.js`,
`src/front/web/tests/gpu-worker.test.js`, `src/graphics/src/vk/mem.rs`, maybe `src/graphics/src/vk/exec.rs`, this
document, `docs/35-WEB-TARGET-PLAN.md` (W10e row).

## Pinned facts (sources)

- WebGPU (W3C, `GPUBindGroup` creation validation): a `sampler` binding of type `"comparison"` requires
  `sampler.[[isComparison]]` true; `"filtering"` / `"non-filtering"` require it false, and `"non-filtering"` also
  requires a sampler that does not filter. `isComparison` is true when the descriptor has `compare`.
- Vulkan: a `Dref` sample with a sampler of `compareEnable = VK_FALSE` has undefined results (the NVIDIA hardware
  returns the texel). WebGPU has no such combination: a comparison is the only way to bind it. `compare: "always"`
  returns 1.0 (the lookup reads as lit).
- W8c: V8 counts a shared memory's length as a worker's external memory when it is handed over; keep the GPU
  worker's allocations per draw low (GC).

## Results

(filled in at the end)
