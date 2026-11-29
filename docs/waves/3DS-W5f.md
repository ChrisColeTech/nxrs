# 3DS-W5f - Sonic Generations 3DS: the scenario's timing, FPS toward 60 (D4), Moon's gray silhouette (D31)

Brief: owner via the lead, 2026-11-28. Base gameplay-harness `a33ce66`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W5f`, branch `3DS-W5f`. Title: Sonic Generations (3DS). GPU:
`NXGFX_GPU=1`. Base wave: `docs/waves/3DS-W5e.md`. Issue rows D4, D22, D31
(`32-REMAINING-WORK-PLAN.md`). Moon belongs to 3DS-MOON5: not run here.

## Plan

1. **Scenario off route** (`D:\Projects\RecompLauncherEngine\build\play\20261128-213943-lead-moon4-check`):
   settle what moved the title (a faster boot and an attract demo, or something else) from the
   run logs and one idle run, then a `[sonic3ds]` that presses Start soon after the title is up and
   A soon after the menu, with a route check right after Start; re-take the references from a run
   whose sheets are read.
2. **D4, the GX queue off the guest thread.** Today `TriggerCmdReqQueue` runs every GX command
   (command lists, transfers, copies, fills, DMAs) on the calling guest thread while it holds the
   core, so no guest thread runs while the GPU work is assembled, submitted and waited for. On the
   hardware the GPU runs beside the CPU and says it is done with an interrupt. The trigger takes
   the queued commands and hands them to a GX thread, which runs them in order and pushes each
   command's interrupt (P3D, PPF, PSC0/1, DMA) and signals the GSP event when that command is done.
   This is the PPF raised when the GPU work completes, for every command. `GSP3DS_GX_SYNC=1` keeps
   the old in-line path.
3. **D4, then the GX thread's own throughput**: the full GPU wait inside each transfer/read-back,
   the CPU texture copy and downscale chain, draw assembly; biggest first, by the profile.
4. **D31**: the draw-shape lines of `D:\Projects\RecompLauncherEngine\build\play\20261128-212855-moon3ds`
   around 220 s and the gpu3ds paths they take; a fix with a unit test if gpu3ds is the cause; a Moon
   run asked of the lead.
5. D22 if time remains.

## Expected files

| File | What |
|---|---|
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | `[sonic3ds]` steps and checks |
| `src/os3ds/src/services/gsp.rs` | the GX thread, interrupts at completion |
| `src/os3ds/src/hle.rs` | the GX thread's handle on the host (if needed) |
| `src/gpu3ds/src/{vk.rs,lib.rs}` | transfer waits, copies |
| `src/gpu3ds/tests/*.rs`, os3ds tests | tests for each |
| this document | plan, pinned facts, outcome |

## Pinned facts

- **The boot is not faster.** The title (logo over Press START) is up at ~8 s in the reference run
  `20261128-175630-sonic3ds` (shot `01-logos` at 8 s) and in the lead's run (`01-logos`, the logo
  still sliding in); the title's draws reach their steady 5124 per second at 8.3 s in both
  `191308` and `213943`.
- **The title has no attract demo within 45 s.** `20261128-214728-sonic-idle` (this worktree, the
  lead's MOON4 build, no input at all): the title holds from 8 s to the end at 45 s, no `CFL_DB`
  access, the same pass/draw counts every second.
- **What moved in `213943` were two inputs.** At 14.49 s the title did exactly what it does after
  Start in every other run (reads `/CFL_DB.dat`, re-creates it, loads the menu; passes 278, keep 98
  for one second: `191308` shows the same at 23.3 s, 1.2 s after its `press Plus`). At 18.50 s it
  re-opened `/CFL_DB.dat` and loaded Green Hill (20.5 s: 245 ms of pipelines), exactly the
  response to A on Play Game (`191308`: 73.4 s after `press A` at 72.3 s). No `ctl: press` before
  22.1 s and no pad detected in that run (no DualSense, XInput or WinMM line). The front end takes
  the keyboard only through its own window's key messages (`window.rs`: `WM_KEYDOWN` -> `keys::HELD`;
  Enter = Plus/Start, Space or X = A), so the likely source is keys typed while the game's window
  had the focus. The harness's `press Plus` at 22.2 s then fell on the stage's title card (no
  effect); the later shots are real play (the replay at 178 s moves Sonic).
- W6b's two off-route runs (`...-194223`, `...-194841`: the menu left for Green Hill at 31-35 s,
  `CFL_OldDB.dat` created) are the same signature (A on Play Game with no scripted press).
- GPU: the lead moved this wave to `NXGFX_GPU=0` mid-wave (GPU 1 went to the Chrome web wave), shared
  with MOON5, and then dropped the quiet-GPU wait; every number below is a GPU 0 run with Moon running.

## Outcome

### Built

1. **The scenario (diagnosis, then the route).** The boot is not faster and the title has no attract
   demo (pinned facts). `[sonic3ds]` now presses Start at 11 s and A on Play Game at ~25 s, so a
   stray key has 3 s on the title and 8 s on the menu instead of 14 s and 50 s, and a new route
   check `start` (the menu right after Start) catches a divert at the first shot. The replay starts
   right after the stage loads (~42 s), not at 178 s: where the enemies are at the replay goes with
   the game time spent standing, and at ~55 FPS (1 game s per wall s) that was 4:44, against
   1:28-2:06 at 27-30 FPS (`222104`: the Motobug met Sonic at the dash). The run right is now the
   spin dash and a coast, and Sonic turns back at 3.5 s (`221509`: holding right after the dash
   reached the Crabmeats). The route references were taken from `215919` (sheets read).
2. **D4, the GX queue on its own thread** (`os3ds/services/gsp.rs`, `hle.rs`). `TriggerCmdReqQueue`
   takes the queued commands out of the shared queue and hands them to the `os3ds-gx` thread, which
   runs them in order and pushes each command's interrupts (P3D, PPF, PSC0/1, DMA) under the core
   (as the frame clock does) and signals the GSP event when that command is done. Before, the whole
   GX work (~430 ms/s) ran on the calling guest thread while it held the core, so no guest thread
   ran meanwhile. A command list's bytes are taken at the trigger (`take_list`, `Taken`), so a title
   that reuses its list buffer while the GX thread is behind can't change a queued list.
   `GSP3DS_GX_SYNC=1` keeps the in-line path.
3. **D4/D6, every new pipeline on the worker** (`gpu3ds/vk.rs`). Structured vertex programs also
   build on the pipeline worker now, their draws drawn with CPU vertices and the stand-in meanwhile.
   On GPU 0's cold driver cache, the in-line builds took 0.25-2.3 s each and held one command list
   for 7.1 s (`220828`). With the GX thread behind by seconds, the title then reused a buffer:
   "texture with an invalid size" and 226 draws missing a stage, seen only in that run.

### Tests

- os3ds `devices::the_gx_thread_runs_the_queue_and_raises_the_interrupts_when_done` (new): the
  trigger takes the queue at once; the DMA runs on the GX thread while a guest thread holds the
  core; no interrupt is written until the core is free; then DMA and PSC0 land in order and the
  fill has run. Its first version expected both commands before the release, but the GX thread
  rightly waits for the core after the DMA; the test was corrected to that order.
- os3ds `devices::a_taken_command_list_overlays_only_its_own_range` (new): the taken bytes serve
  their range only; only process-command-list commands take a list.
- The existing `gsp_runs_cpu_gx_commands_and_refuses_gpu_ones` keeps covering the in-line path.
- No unit test for "structured pipelines go to the worker" (it needs Vulkan); the runs show it.
- `cargo test --release -p os3ds -p gpu3ds -p runtime3ds -p front3ds`: all pass;
  `py -m unittest scripts.test_play`: OK. No shared crate changed.

### Verified (`py scripts/play.py sonic3ds --env NXGFX_GPU=0`, this worktree's `build\play\`)

Moon (MOON5) ran on GPU 0 during every run; other waves' cargo builds ran during `220828` and
`221509` onward. The profile columns are the mean of the `3ds gpu profile:` lines over 120-170 s.

| run | build | FPS mean / 5% low / min | lists/s (ms) | transfers ms/s | frames >100 ms after boot | lives |
|---|---|---|---|---|---|---|
| `20261128-215919-baseline-gpu0` | lead's MOON4 build, new menus | 28.0 / 19.0 / 12 | 838 (332) | 101 | none in the stage | 02 all through |
| `20261128-220338-gx-thread` | + GX thread | 52.8 / 9.5 / 0 | 1587 (596) | 163 | 13, up to 5.3 s (cold builds) | 02 -> 01 |
| `20261128-220828-gx-thread-warm` | same | 38.7 / 0.0 / 0 | 1460 (632) | 163 | 25, up to 10.5 s (new programs, in-line builds) | - |
| `20261128-221509-all-on-worker` | + every pipeline on the worker | 54.5 / 39.0 / 20 | 1512 (610) | 171 | 8, up to 535 ms | 02 -> 01 (route) |
| `20261128-222104-final` | + taken lists, the turn-back route | 56.3 / 51.0 / 45 | - | - | none | 02 -> 01 (Motobug at the dash) |
| `20261128-222553-final-route` | + early replay | **55.6 / 43.0 / 38** | - | - | none | **02 all through** |

Route checks: title, start, menu_later, green_hill on route in every run of this table.

### D31 (Moon's gray silhouette): not settled

The evidence run `20261128-212855-moon3ds` no longer exists (it was not moved out of the MOON4
worktree), and MOON5's runs (`...-215040-moon3ds-d29`) are black after the name entry. Hypothesis,
from the code: a skinned figure drawn through the CPU-vertex stand-in while the worker builds its
pipeline (transient, one shot). The interpreter covers the opcodes these programs use, so it is not
proven. Item 3 makes stand-in draws more common (structured programs too). To settle it: a moon3ds
run with `--faults`, checking the gray figure's frames against the `builds on the worker; CPU
vertices meanwhile` lines for its program.

### Gaps and next

- D4: 55.6 of 60. The GX thread now carries ~780 ms of work per second (lists 610, of which
  assembly 261 and vertices 130, record 153; transfers 171). Next: the texture copy and downscale
  chain on the GPU (~9 of 11 transfers a frame still run on the CPU, 55 MB/s read back), then
  assembly/vertices.
- The GX thread's hazard (a title that stops waiting and reuses buffers while the GPU is seconds
  behind) is handled for command lists only; vertex and texture data are still read when the list
  runs, as on the hardware.
- Moon on the GX thread is unverified (MOON5 owns Moon).
- D22 not started.
