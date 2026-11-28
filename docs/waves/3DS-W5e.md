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
