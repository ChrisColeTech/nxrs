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

### Built

1. **Comparison sampler** (cause: a sampler created with `compareEnable = 0`, bound by the game where the shader's
   depth-compare lookup reads a `sampler_comparison`; the same draw binds an `rgba8unorm` texture there, already
   replaced by a depth stand-in). `web/obj.rs` keeps each sampler's compare flag (`Objs::sampler`: (id, compares)),
   `web/icd.rs` records it. `web/bind.rs` (new, host-tested like `seg.rs`) `twin_for(compares, binding type)`
   picks a twin: compare added as `always` for a comparison binding, removed for a filtering / non-filtering one,
   nearest filtering for non-filtering. `submit.rs` `sampler_twin` makes it once per (sampler, kind) (red line
   once). Twins are destroyed with their sampler. `gpu-worker.js` `samplerDesc` builds a twin from the original's
   descriptor (`nearest`, `compare` set or removed).
2. **Race FPS** (measured each step on W10d run5's route; profiles from `drive.mjs --cpu 200,206` with names):
   - Profile of run1 (sampler fix only): the thread the frame waited on was the **replay/submission thread**
     (`submit.rs`, 60% busy). A third of it was building and printing every draw's render-pipeline JSON just to hash
     it for the cache; then bind-group creation (about 500 new groups a submission of about 500 draws); then malloc.
     The lanes waited 61 ms a frame for the pools' lock at resolves (W10d's suspect), but that was not the critical
     path.
   - (a) `vk/mem.rs`: a pool compared by use goes into the lanes' `PLAIN` copy with per-page marks
     (`Pool::web_ready`, set after `web_sync` uploaded the range's changes in this sync). A range whose every page is
     marked with this sync is answered without the pools' lock (`pages_marked`); otherwise the locked path compares
     it as before. `NXGFX_WEB_UNLOCKED=0` turns this off. Lanes waiting at resolves: 61 → 17-24 ms a frame;
     ~2,300 resolves a frame now answered without the lock.
   - (b) `submit.rs` `draw_setup`: the render pipeline's cache key is hashed from the values its descriptor is made
     of, under the same conditions as the JSON. The JSON is built only for a new pipeline. Run2 (a+b): race
     14.4-21.2 FPS.
   - (c) `submit.rs`: the first 5 uniform buffers of a draw's groups 0-2 are bound with **dynamic offsets**
     (`hasDynamicOffset`, offsets passed to setBindGroup, at most 5 because group 3 takes 3 of WebGPU's guaranteed
     8). Bind groups are keyed without those offsets (`bind.rs` `take_dynamic`). Bind groups made per submission:
     ~500 → ~80. Run3: 17-24 FPS.
   - (d) `cli/src/cc.rs`: web builds link **mimalloc** (`-sMALLOC=mimalloc`; `NXRS_WEB_MALLOC` picks another).
     After (c), every busy thread's top item was `emscripten_futex_wake` under dlmalloc's single lock. Lanes
     98 → 41 ms a frame together. Run4: 25-43 FPS.
   - Stats line every 300 submissions (`web replay, over the last 300 submissions: draws, bind groups looked up /
     made, render pipelines made, ms translating a submission`).

### Tests

- Rust: `cargo test --release -p os -p graphics -p front -p runtime -p shaders --lib`: front 11, graphics 348 (new
  `web_bind::tests::a_sampler_takes_the_comparison_its_binding_has`,
  `web_bind::tests::dynamic_offsets_leave_the_group_and_two_draws_share_it`,
  `vk::mem::extents_tests::a_compared_range_is_answered_only_when_every_page_is_marked_with_this_sync`), os 183,
  runtime 54, shaders 88: all pass. `cargo test --release -p nxrs-cli --bins`: 51 pass (new
  `the_web_build_links_mimalloc_unless_told_otherwise`). The new tests cover new code: there was nothing for them to
  fail against before.
- Node: gpu-worker 5 (new: a sampler twin takes or drops the comparison), hid-rumble 5, media-worker, pad-bridge 5:
  all pass.

### Verified: MK8D in Chrome on GPU 1, `build/WEB/W10e/mk8d/run1..run5`

Same route as W10d run5 (`drive.mjs`: X every 2 s from 30 s). Each run waited for 60 s with no other game, play.py
or game Chrome on the machine. The 3DS-MOON wave's Sonic runs were waited out before runs 3, 4 and 5. Runs 1-4 were
profiled over 200-206 s, so FPS in that window is lower; run5 had no profiler.

| Run | Change | Race FPS (page presents, 140-260 s) | Lanes together / at resolves (ms a frame) | Bind groups made a submission | WebGPU errors |
|---|---|---|---|---|---|
| W10d run5 (baseline) | - | 10.4-13.6 | 124 / 61 | - | 92 from 229 s |
| run1 | sampler twins | 10.3-13.2 | 133 / 61 | - | **0 to 260 s** (the shadow binding came at 212 s) |
| run2 | + lock-free resolves, pipeline key | 14.4-21.2 | 121 / 17 | ~500 | 0 |
| run3 | + dynamic uniform offsets | 17.1-23.9 | 98 / 20 | ~80 | 0 |
| run4 | + mimalloc | 24.7-43.2 | 41 / 20 | ~90 | 0 |
| **run5** | final build (no names, no profiler), 300 s | **25.8-43.7** (start 26, 190-230 s 43, end 37-39) | 45 / 24 | ~50 | **0 to 300 s** |

- Menus: 59-60 FPS (run5 20-31 s). Native, same race (`build/play/20261128-022358-mk8d`): 59.5-60.0.
- Captures read (run5 t60-t295; run1 t245): kart select, intro, the grid, Mario 12th, lap 1/3, then Mario driving
  under the stadium bridge with the field ahead on the minimap (t220, t295). Textures complete, HUD correct. Nothing
  broken seen; pop-in cannot be judged from stills 25 s apart.
- The sampler's red line (`a sampler without depth compare bound where the shader compares depth: its twin compares
  'always'`) fired in run1 at 212 s, followed by 0 WebGPU errors. Runs 2, 3 and 5 did not bind that shadow lookup
  (the event depends on the race's state), and 0 errors throughout.
- GPU 1 was 18% busy at 200-230 s: the race is still CPU-bound. In run4's profile the replay/submission thread is
  43% busy (`group` 6.5%, SipHash 3%), the GPU worker 16.5%, the game's main thread 26%. No single thread is
  saturated, so the remaining frame time is waits between threads.

### Unproven / gaps

- **60 FPS not reached.** The race runs at 26-44 FPS. Next: a per-thread wait timeline of the frame (which thread
  waits on which). After that: faster hashing in `group()` and in the caches (SipHash → a multiply hasher, as
  `mem::AddrHash`); the lanes' remaining 20-24 ms at resolves (the first use of each page per sync still takes the
  lock); the GPU worker's per-bind-group error scope.
- The twin's `always` is an approximation. On NVIDIA hardware a lookup that compares depth through a sampler without
  compare returns the texel; here it reads as lit. That holds where the game bound a colour default texture; a real
  depth map bound with such a sampler would lose its shadow.
- More than 5 uniforms in one draw: the rest keep their offset in the group (correct, just not reused).
- Not attempted (time): the duplicate colour target's higher slot, graphics-stage storage aliasing, 2D-array views of
  3D textures (W10d's list, unchanged).
- The red lines also seen before this wave are unchanged: vertex stride 1/2, B5G6R5, occlusion queries, more than 8
  vertex buffers, the uniform bank `in no memory pool` at boot, `storage buffer ... offset not aligned to 256`.

### Files

`src/graphics/src/web/{bind (new),submit,obj,icd,mod}.rs`, `src/graphics/src/lib.rs`, `src/graphics/src/vk/mem.rs`,
`src/front/web/page/gpu-worker.js`, `src/front/web/tests/gpu-worker.test.js`, `src/cli/src/cc.rs`, this document,
`docs/35-WEB-TARGET-PLAN.md`. MK8D's web files before the wave: `build/WEB/W10e/mk8d/backup-before`; build logs
`build/WEB/W10e/mk8d/build{1..5}.log` (builds 1-4 linked with `--profiling-funcs`).
