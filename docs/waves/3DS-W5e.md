# 3DS-W5e - Sonic Generations 3DS: the lost lives (D21), FPS toward 60 (D4), cold skinning compiles (D6)

Brief: owner via the lead, 2026-11-28. Base gameplay-harness `0611497`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W5e`, branch `3DS-W5e`. Title: Sonic Generations (3DS). GPU:
`NXGFX_GPU=1`. Base wave: `docs/waves/3DS-W5d.md`. Baseline run:
`D:\Projects\RecompLauncherEngine\build\play\20261128-175630-sonic3ds` (28.6 / 24.0 FPS of 60, sky
drawn, 3 route checks on route). Issue rows: D4, D6, D21, D22 (`32-REMAINING-WORK-PLAN.md`).

## Plan

1. **D21, lost lives.** Settle from the existing runs first (shots between the deaths, the HUD timer
   against wall time, the place of each death across runs); then the cause's fix: a speed-robust
   route in `scripts/inputs/sonic3ds_run.txt` if it is the script (the replay is wall-clock and
   lives in the shared `os` input module, so it stays as it is), a source fix with a test if it is a
   defect.
2. **D4, display transfers and texture copies on the GPU.** W5d's profile: transfers + copies 152
   ms/s (275/s) and read-backs 42 ms/s (125/s, all transfer inputs) of the ~0.55 s the GX calls
   take; the waits for the GPU are only ~40 ms/s, so the cost is the CPU's per-pixel work (the
   read-back encode into the tiled guest format, then the transfer's own pixel loop over guest
   memory). A compute shader (`shader/transfer.rs`) runs both on the GPU, reading the resident image
   directly: a display transfer whose input is a resident target (same address, width, format)
   writes its output bytes in the guest layout into the read-back buffer, and the CPU copies them
   to the output; the input target stays dirty (no read-back). A read-back that remains (a texture
   copy's input, the LCD, a cache invalidate) is encoded by the same shader. Pixel-exact against the
   CPU path (opt-in Vulkan test on GPU 1).
3. **D4, vertex gather** (if time): bulk per-attribute decoding (format-specialised loops over the
   span) instead of a per-vertex, per-attribute `match`.
4. **D6, cold skinning compiles.** Pipelines compile on a worker thread. While a draw's pipeline is
   compiling, the draw is still drawn: its vertex program runs on the CPU (`shader::interp`, the
   GLSL's semantics) and a small "precomputed outputs" vertex shader (keyed only by the output
   routing, compiles in milliseconds) feeds the same fragment shader. Only the draws of that
   program pay the CPU cost, and only until the worker finishes; no draw is skipped.
5. **D22** only if time remains.
6. Before/after per step from `play.py sonic3ds --env NXGFX_GPU=1` on the same route.

## Expected files

| File | What |
|---|---|
| `scripts/inputs/sonic3ds_run.txt`, `scripts/scenarios.toml` | the speed-robust route, its shots |
| `src/gpu3ds/src/shader/transfer.rs` | the transfer / encode compute shader (GLSL) and its parameters |
| `src/gpu3ds/src/vk.rs` | the compute pipeline, GPU transfers, GPU read-back encode, the pipeline worker, the CPU-vertex fallback |
| `src/gpu3ds/src/lib.rs` | `display_transfer` / `texture_copy` take the GPU path |
| `src/gpu3ds/src/transfer.rs` | the parameters shared by both paths |
| `src/gpu3ds/src/vertex.rs` | bulk gather |
| `src/gpu3ds/tests/*.rs` | tests: GPU transfer = CPU transfer (opt-in GPU), gather, the pipeline worker |
| this document | plan, pinned facts, outcome |

## Pinned facts

- D21 evidence (shots of the W5d runs): the deaths are at one game position in every run since
  the frame rate rose: Sonic disappears next to the Motobug in front of the first checkered block
  (an item monitor on top, a Buzz Bomber top right) with 0 rings: `175630` 11-jump (181.1 s, HUD
  1:28.94) and 15-after_run (193.3 s, HUD 0:06.18, the restarted act), `173806` 15-after_run (HUD
  0:06.27), `171626` 15-after_run (HUD 0:05.64; that build had the black sky, so not the culling
  fix). The W5c run `143756` (17.9 FPS) took the same inputs but had not reached that block by the
  time the run inputs ended, and collected rings (0 -> 1 -> 2 -> 9).
- Guest time against wall time (HUD timer between shots): W5c `143756` 0:54.13 at 180.1 s -> 0:56.43
  at 184.7 s = **0.50 game s per wall s** at 17.9 FPS; W5d `175630` 1:28.10 at 180.1 s -> 1:28.94 at
  181.1 s and 0:02.88 at 189.2 s -> 0:06.18 at 193.3 s = **0.80-0.84** at 28.6 FPS. The title's
  clock advances per rendered frame (about 34 frames per game second here), so a wall-clock replay
  lands Sonic at a place that depends on the FPS.
- The replay (`NXRS_INPUT_REPLAY`) is the shared `os` input module's (`src/os/src/input/script.rs`),
  wall-clock, used by every Switch scenario; it is out of this wave's scope.
- The relink: `dist\nxrs\nxrs.exe --select-title "Sonic Generations (USA) Decrypted" --build` with
  `NXRS_BUILD` = this worktree's `target\release\nxrs-build.exe`, `NXRS_TOOLCHAIN=msvc` and
  `NXRS_ENGINE3DS_LIB` = its `target\release\nxfront3ds.lib` (environment only; the main dist has
  no 3DS engine library, and without `msvc` nxrs-build looks for a gnu `libnxfront3ds.a`).

## Outcome

### Built

1. **D21, the lost lives: the script, not a defect.** Diagnosis above (pinned facts): the deaths
   are at one game position in every run after the speed-up, Sonic with no rings meeting the first
   Motobug; the title's clock advances per rendered frame, so a wall-clock replay puts Sonic
   elsewhere at each FPS. No missing draw (the Motobug, the Buzz Bomber and the block are drawn in
   the shots before each death). Correction (`scripts/inputs/sonic3ds_run.txt`, the scenario's shots):
   a route that does not depend on the speed. Every move is an attack (a spin dash first destroys
   the Motobug wherever it walks; then a jump / homing attack every 0.8 s) and the run ends where it
   began: right to 10 s, then left for 14 s (a boost on the way) over the stretch just cleared, to
   the wall at the act's start, where Sonic stood 100 s unharmed in every run. Two intermediate
   routes are evidence for that shape: stopping mid-level (`181935`) cost a life to a Crabmeat in
   the idle tail; running on to the end (`182847`) met spikes with no rings.
2. **D4, the PPF copy engine on the GPU** (`shader/transfer.rs`, `vk.rs`, `lib.rs`). A compute
   shader computes a display transfer's output bytes straight from the resident target (one
   invocation per output word: the output pixel's scale block of input pixels, read where the CPU
   path reads them in guest memory, input-format quantised, encoded in the output format), into the
   read-back buffer; the CPU copies them to the output. It runs when the transfer's input is one
   dirty resident target it can read exactly (`Params::display_transfer`: input at the target's
   address and inside it, tiled, in the target's format, output not over the target); the target
   stays dirty (no read-back). Every remaining read-back (the texture copy of the top target, the
   LCD, cache invalidates) is encoded by the same shader (`Params::encode`), so the CPU's
   per-pixel encode is gone (read-back CPU time 42-45 -> 3 ms/s). Sonic: the two LCD transfers per
   frame (~55/s) run on the GPU.
3. **D4, vertex gather** (`vertex.rs`): attribute-major, the format a constant per attribute
   (`fill::<F>`), instead of a per-vertex, per-attribute, per-component `match`: 82 -> 68 ms/s.
4. **D4, recording** (`vk.rs`): dynamic state (viewport, scissor, cull, depth, stencil, blend
   constants) set only when it changes within a pass, front face once a pass, push constants
   without an allocation per draw.
5. **D6, cold skinning compiles** (`vk.rs`, `pica.rs`). Pipelines of switch-form vertex programs
   (the four 462-471-word skinning programs) build on a worker thread (`pipeline_worker`: GLSL ->
   SPIR-V and the driver's build, its own `ash::Device` clone). Until one is done its draws are
   still drawn: the vertex program runs on the CPU (`interp::run`, the GLSL's semantics) and a
   stand-in pipeline (the precomputed-outputs vertex shader `pica::precomputed_glsl`, keyed only by
   the output routing, plus the draw's own fragment shader and blend) draws them. No draw waits
   for, or skips, the slow build; the guest thread pays only the CPU vertices of those draws until
   the worker finishes. Structured programs keep the synchronous build (50-120 ms cold).
6. **Merge** of gameplay-harness `cf2a0bb` (3DS-MOON2: the Thumb interpreter fix, hints with the
   Thumb bit) at the lead's request, Sonic rebuilt from it with its hints (125 of 126 units, 148
   s) before the final run.

### Tests

- gpu3ds `tests/gpu_transfer.rs` (5, new): the copy shader builds (naga, compute); Sonic's LCD
  transfer qualifies with the CPU path's geometry (flip, crop line, the size before a downscale);
  transfers the GPU cannot read exactly stay on the CPU (linear input, other format, offset input,
  output over the target, texture-copy flag); a read-back encodes the target's own tiled layout;
  **`gpu_transfers_equal_the_cpu_path`** (opt-in, `GPU3DS_VK_TEST=1 NXGFX_GPU=1`, run on GPU 1:
  pass): a gradient drawn into a 48x64 target, nine transfers (every output format, flip, crop,
  2x1 and 2x2) on the GPU, all nine counted as GPU transfers, byte-equal to the CPU path over the
  read-back target.
- gpu3ds `tests/vulkan.rs` (opt-in, GPU 1: pass): its pixel checks now go through the GPU-encoded
  read-back.
- gpu3ds `tests/gather.rs` (1, new): the attribute-major gather equals a vertex-by-vertex
  reference (signed/unsigned byte, short, float, a fixed attribute, two attributes on one register,
  repeated and unordered indices).
- gpu3ds `tests/pica.rs` (+1): `the_stand_in_routes_cpu_outputs_like_the_program` (the stand-in's
  routing text equals the program's own, no program code, compiles; the CPU run gives the outputs).
- New tests were written with the change; none ran against the old code (the paths did not exist).
- `cargo test --release -p gpu3ds -p os3ds -p runtime3ds -p front3ds` (after the merge): all pass;
  `py -m unittest scripts.test_play`: OK. No shared crate changed (only `gpu3ds` and the scripts).

### Verified (`py scripts/play.py sonic3ds --env NXGFX_GPU=1 --faults`, this worktree's `build\play\`)

Machine: shared. Every run waited for GPU 1 to be free of other waves' games for 60 s (3DS-MOON2's
Moon and an OoT wave's `oot-saved-walk` runs took turns on GPU 1; the last run waited ~15 min). An
OoT exe started without the harness (no metrics flag, the owner's own session) ran during the
first runs. Other waves' builds ran at times; FPS is indicative. The profile columns are the mean
of the once-a-second `3ds gpu profile:` lines over 120-170 s (stage loaded, before the inputs).

| run | build | FPS mean / 5% low | lists/s | transfers ms/s (GPU) | read-back CPU ms/s | vertices ms/s | record ms/s | lives |
|---|---|---|---|---|---|---|---|---|
| `...\RecompLauncherEngine\build\play\20261128-175630-sonic3ds` | baseline (W5d) | 28.6 / 24.0 | 739 | 156 (0) | 41 | 87 | 75 | 02 -> 00 |
| `20261128-181935-sonic3ds` | baseline code, first new route | 27.1 / 22.0 | 709 | 186 (0) | 45 | 82 | 81 | 02 -> 01 (idle tail, Crabmeat) |
| `20261128-182847-sonic3ds` | + GPU copy engine, worker, gather | **30.8 / 23.0** | 770 | 153 (53) | 3.1 | 68 | 82 | 02 -> 00 (ran on into spikes) |
| `20261128-191308-sonic3ds` | + dynamic-state cache, route back to the start, merged `cf2a0bb` + hints rebuild | 27.2 / 18.0 | 666 | 180 (46) | 3.9 | 71 | 99 | **02 all through** |

The same-machine pair `181935` -> `182847` (baseline code -> the GPU copy engine, worker, gather)
is the cleanest comparison: +3.7 FPS, read-back CPU work 45 -> 3 ms/s, gather 82 -> 68 ms/s. The
last run is slower across every column the change did not touch (waits 108 ms/s against 66-88,
record 99 against 75-82, lists 666 against 709-770) on a busier machine; it is not a quiet-machine
number. Route checks: 3 of 3 on route in every run. Longest frame in the window: 194-203 ms (no
multi-second stall); the first frame of each run ~300 ms as before.

Sheets read (`191308`): logos, title, window shot, menu, Green Hill from 78 s with the sky, sea,
checkered walls and ground; spin charge (dust), spin dash, running right with jumps (rings 2 -> 4
-> 9), the boost back left, then Sonic standing at the act's start from ~202 s to the end (HUD
2:05.60 at 233 s), **lives 02 on every shot**. `182847`: the same pictures through 205 s, then the
long run into a spiked wall section and 00 lives at the end (the evidence for the route's final
shape). The LCD pictures, now written by the GPU copy engine, match the CPU-path runs'. Anomalies:
the known apt/fs gap lines and fault captures (black frame at boot / the loading card), no
`interp` or guest-fault lines; `182847` had two `[RED] screenshot: the window could not be
captured` (the harness's window shot; its full-resolution shots were fine).

### Issue rows (for the lead's ledger)

- **D21**: fixed (the route; not a gameplay defect), verified in `191308` (lives 02 all through).
- **D4**: open, improved: 30.8 / 23.0 in `182847` (27.1 on the same machine before); GPU transfers
  for resident inputs, GPU read-back encode, attribute-major gather, fewer state calls.
- **D6**: fixed in design, verified warm only: the four skinning programs' pipelines build on the
  worker (81 jobs in `191308`, 0-34 ms each with a warm driver cache), their draws drawn with CPU
  vertices meanwhile (~755 such draws at the stage's first second, a handful after). A cold-cache
  first run was not reproduced (the driver cache was warm on this machine).
- **D22**: not started.

### Gaps and next

- FPS 27-31 of 60. The transfers still cost ~150-180 ms/s: each GPU copy (and each remaining
  read-back) submits and waits for all the queued GPU work, so the CPU waits on the frame's GPU
  work 2-4 times a frame. Next: complete a transfer without the wait (the output materialised in
  guest memory only when read: the LCD scan-out, a texture read, a cache op), which needs the PPF
  interrupt raised when the copy lands (`os3ds` timing; a coordinated change).
- The texture copy of the top target and the 2x2 capture chain still run on the CPU (the chain's
  inputs are the copy's output in guest memory). A GPU texture copy into a resident destination,
  and sampling resident targets directly, would remove the per-frame read-back.
- Draw assembly ~140 ms/s, vertices ~70: indexed draws still expand to 16 vec4 per triangle-list
  vertex on the CPU; a vertex-buffer cache across lists and GPU-side index expansion are next.
- D6 on a cold driver cache is unproven in a run (design: no draw waits for the build).
- D22 (CPU reads of GPU-resident ranges no GSP call announces) not started.
