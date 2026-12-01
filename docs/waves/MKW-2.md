# MKW-2 — Mario Kart World off the Grand Prix path: Free Roam flat ground (M9), Battle / Free Roam / Knockout frame rate and freezes (M10)

Owner: one delegated agent. Lead: main session. Opened 2026-11-30 18:10, worktree
`D:\Projects\RecompLauncherEngine-MKW-2`, branch `MKW-2` (base `gameplay-harness` `6c4f402`). Protocol
`docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart World, GPU 0. Deadline ~8 h. The owner is away: questions are
settled per §6 and recorded under "Decisions".

**Outcome in one line each.**

- **M9 (flat ground): not fixed.** What it is was found (the kart on a terrain cell whose full-size baked textures
  are not in the game's 2x2 inner window yet); the engine's part of a window move takes under half a second and the
  picture follows it at once; what remains is when the game moves its window, which no change of this wave touches.
  One real fault on the same path is fixed (cells under 256 texels a side were never written into the arrays), with
  no picture found that shows it.
- **M10 freezes (1-5 s at a first-use pipeline): cause found, fix built.** A pipeline first used while the 500 MB
  pipeline cache is being saved waited the save out (the driver holds the cache for the whole save: 0.7 s on an idle
  disk, 4-9 s on a busy one), and in an open world the cache was saved every ~10 s. Now a pipeline made during a save
  is made without the cache, and saves keep their distance. (Some of MKW-CHECK's 2-15 s frames were the full P:
  drive on top: its 7.8 s "texture upload" was one pack read.) A second first-use fault fixed beside it: shader
  parts stopped being made ahead 39-120 s into every MKW run.
- **M10 frame rate off the path:** three things found and changed. The dense-shot scenarios lost a tenth of their
  frame rate to their own screenshots (~100 ms a shot on the replay thread -> ~6-10 ms). Every indirect draw ended
  its render pass and began it again (the limit clamp of its record): 400-950 times a frame in Free Roam, 630-1,130
  passes a frame against Grand Prix's ~200; a recording now keeps the records it holds (~250 passes a frame at the
  same place). First-use part compiles were 80-440 ms hitches in Free Roam (above).

## Plan (written before code)

1. **Build and baseline.** Build this worktree's `dist` (`scripts\build\build.ps1 -KeepCache`), relink MKW from it
   (P: free space checked first), then one diagnostic baseline per mode worked on (`mkw-roam`, `mkw-battle`, `mkw-ko`)
   with `--diag` and the frame CSV.
2. **M9, Free Roam flat ground.** A scenario that holds the view where the ground near the kart goes flat
   (`hand1` 72-75, `base-mkw-roam` 13, 42-48: read those shots and the route that reached them). Trace there:
   `NXGFX_COPY_TRACE=1`, the tex trace, the stand-in lines near the shot. Candidate from MKW-CHECK §4: the
   ASTC-kept-as-RGBA8 -> BC7 array copies done as blits (36 in `diag-copytrace-mkw-roam`). Fix in source with a
   test; before/after shots at the same spot, and a moving Free Roam run.
3. **M10, Battle freezes.** `mkw-battle --diag pipeline`: which pipelines are looked up for the first time in the
   arena, and why they were not compiled ahead or read from the cache (prewarm list, pipeline cache, GPL parts).
   Fix so first use does not stall; verify no multi-second frames.
4. **M10, Free Roam / Knockout frame rate.** Per-stage times from the frame CSV against Grand Prix's; what bounds
   the frame (streaming uploads, pool sync, draw counts); fix what is in reach.
5. **Regression** across `mkw`, `mkw-vs`, `mkw-ko`, `mkw-menus`, `mkw-roam`: every sheet and `report.md` read.

Expected files: `src/graphics/src/vk/exec.rs`, `image.rs`, `astc*.rs` (the copy path), the pipeline prewarm / cache
files under `src/graphics/src/vk/`, `scripts/scenarios.toml` (a held Free Roam scenario), `docs/env_switches.tsv`,
this document. (Also changed, not expected: `shot.rs`, `perf.rs`, `texahead.rs`, `src/front/src/lib.rs`.)

## Decisions (§6, owner away)

- **"The same spot" in Free Roam.** Free Roam starts where the title's demo kart is when Plus is pressed, and the
  title's place is random (the sand desert, ice, the red-rock road, a forest ... in `base-mkw-roam`,
  `diag-copytrace`, `fix-mkw-roam`, the seed scans below). `NXRS_PATCH_MKW_SEED=1` + `NXRS_MKW_SEED=6` (mkw-recomp's
  seed set, already in the engine, off by default) gives the same region in five runs of six (a forest path by a
  cliff; once the sand desert); the place inside it still moves with the boot's length, as the demo drives on while
  the title waits. `NXOS_FIXED_TIME` changes nothing here. Scenario `mkw-roam-hold` uses seed 6. Sources: runs
  `seedscan-*`, `fixtime-a/b`, `base-roam-hold`, `fix-roam-hold`. No harness change (a wait for the title) was made
  for it. Before/after at one spot was therefore possible only once (`base-roam-hold` / `fix-roam-hold`, the same
  wall).
- **The Battle baseline of MKW-CHECK is not used.** It ran with P: (the game's folder: pipeline cache, key file,
  compile marker, ASTC pack, the game's own files) at 0-55 MB free; its 7.8 s "texture upload" was one 256x256 ASTC
  texture whose pack read took 7.79 s (`ASTC pack ... 233 levels read, 7790.33 ms reading`), its 4.6 s "pipeline
  lookup" made one pipeline in 0.7 ms. A new baseline was taken with 80 GB free (`base-battle`). **Corrected
  later in the wave:** I first wrote from this that the freezes were the full drive and not the engine. That was
  wrong for the pipeline ones: three of that run's stalls were 2.5-5.3 s inside pipeline creation itself, and the
  same came back with 81 GB free (`cw2-roam-hold`: 4.1 s, 1.6 s, 0.7 s), each ending with a
  `pipeline cache saved ... in 9061 ms` / `4088 ms` line (M10 item 1 below).
- **The copy encode is kept although no picture shows it.** §4 says a change that moves nothing visible is taken
  out, and this one was taken out twice for that (MKW-ATLAS, MKW-CHECK). It is kept this time because what it
  targets is measured: 16-36 copies a run wrote nothing (a blit into a block-compressed image) and now land
  (`texture copy N ... encoded to BC7`), the reference implementation does the same (`vk_texture_astc_copy`), it has
  tests and a switch (`NXGFX_ASTC_BC7_COPY=0`). The lead may still take it out: it is one commit (`01c36d7`).
- **The texture-ahead bounds stay as they were.** 4096 queued / 2 GB kept was tried (`fix2-battle3`) and moved no
  stage (below), so it was taken out; only its counters stay.
- **A cold cache was not forced.** A first-ever visit (no pipeline in the cache) could be made again only by
  emptying the game's pipeline cache on P:, which is the owner's data. The second and third arenas' first visits
  were used instead (their keys were not in the key file; most of their shaders were in the driver's cache).

## M9: what the flat ground is

The terrain's colour comes from baked textures per world cell, streamed into the three sparse 8192x8192x68 arrays
(`ser33391` BC7, `ser33393` BC6H, `ser33395` BC7; one layer a cell). `NXOS_FS_TRACE=1` names them:
`Tex/RBake_Scene_World_Game03_X<col>_Z<row>_{d0,d1,Bounce_d0}_t0[.min].bntx.zs`. The game keeps a 4x4 window of cells
around the camera: each cell's `.min` textures (1024x1024 and 512x512, copied into levels 3-10 of its layer) and, for
the inner 2x2 cells only, the full ones (8192x8192 and 4096x4096, copied into levels 0-2). The shader's table (a copy
of the game's 16x16 cell grid, `(**0x70036ce208)->[0xb0]`, 64 bytes a cell: two uv rects, 4 x min LOD, the layer)
names for each cell its layer and the finest level it may sample: 0 for the inner four, 3 for the ring, 11 of
layer 0 for a cell outside the window (MKW-ATLAS's "not in the atlas"). A cell at min LOD 3 is 1024 texels across the
whole cell: from the kart that is flat colour with soft bands, no ripples or stones.

`grid2-roam-hold` polled the grid over the control pipe (`peek`, scratch script `gridpoll.py`) against the file
opens (`NXOS_FS_TRACE=1`) and the copies (`NXGFX_COPY_TRACE=1`):

| event | files opened | last copy recorded | grid entries changed |
|---|---|---|---|
| boot | 12.78-14.34 s: X06-09 x Z01-04 `.min`, X07-08 x Z02-03 full | | inner = rows 2-3, cols 7-8 at min LOD 0 |
| window one row on | 126.33-126.61 s: 4 `.min` (Z05), full X07/X08 Z04 | 126.52 s (`[vk]` clock, ~0.2 s behind) | 126.41 s (new row at min LOD 3, old row to 11, the two cells leaving the inner four to 3), 126.56 / 126.72 s (the two new inner cells to 0) |
| window one column on | 159.84-160.22 s: 4 `.min` (X10), full X09 Z03/Z04 | 160.17 s | 159.90 s, 160.06 s, 160.37 s |

So from the game deciding to move its window to its table naming the full textures is 0.4-0.5 s, the engine's copies
inside it, and the picture follows at once (41 at 159 s soft grass, 42 at 160 s sharp, 43-44 sharp). The flat seconds
are before the move: the kart is already on (or looking at) a cell that has only its `.min` texture (39-41:
157-159 s). The move does not wait for the engine: the kart stood 20 s with no move, and the move came 2.3 s after it
drove off.

**Not found:** the game's rule for when the window moves (at a cell's edge, or before it), and so whether the 1-3 s
of soft ground at a move are what the console shows too. Nothing the engine does was found to delay it: the files
are read and the copies recorded in under half a second in every move seen, on the full drive as well
(`diag-copytrace-mkw-roam`: both moves' copies inside one second). Next step: the sampled level per pixel (a
terrain shader instrumented as MKW-SHRUB did) at a held view on a soft patch, to tell a cell at min LOD 3 from art
that is smooth by design (the forest's grass and cliff walls look the same before and after a move); and the
streamer's position input (MKW-ATLAS §1: the four view slots of `f_700036ec10`'s object).

**The fault fixed on this path.** A cell whose `.min` texture is under 256 texels on a side is an ASTC texture the
engine keeps as RGBA8, while the arrays hold BC7: the copy differed in format and fell to `vkCmdBlitImage`, which
cannot write a block-compressed image, so that cell's levels 3-10 were never written in two of the three arrays
(16-36 copies a run: `230x128`, `255x194`, `225x419`, `1x1` ...). mkw-recomp fixes the same thing the same way
(`vk_texture_astc_copy`). Now `image::copy_astc_into_bc7`: the source's own ASTC blocks of the region are encoded to
BC7 in the upload command buffer and copied at the copy's place. `base-roam-hold` / `fix-roam-hold` hold the same
wall with and without it: no difference in the view (those cells are small edge ones, not under the kart there).

## M10: what was found and changed

1. **The 1-5 s freezes at a first-use pipeline are the pipeline cache's save.** `pcache` saves the live
   VkPipelineCache "2 s after the last new pipeline" by having the driver write it into a mapped file, and the
   driver holds the cache for the whole write: any pipeline (or library part) created with that cache meanwhile
   waits. MKW's cache is 480-508 MB: a save took 685-1,059 ms with the disk idle, 4,088 and 9,061 ms with it busy.
   `cw2-roam-hold`: `slow frame 7408: 4118 ms ... pipeline lookups 4077.02` logged at 163.30 s, and
   `pipeline cache saved through a mapped file: 508 MB in 9061 ms (mapped save 16)` at 163.27 s; the 1.6 s frame at
   150.8 s and the 0.7 s one at 157.1 s sit inside the same save and the one before. In Free Roam new pipelines
   never stop for long, so the 2 s of quiet came round every ~10 s: 17 saves in 170 s, 8.6 GB written to the
   game's drive. MKW-CHECK's Battle run had the same three ways (5.3, 3.9, 2.5 s of `pipelines ... made`), with the
   full drive making each save slower still. **Changed** (`pcache.rs`, `pipe.rs`): (a) a creation holds a gate
   shared and a save holds it alone while the driver reads the cache; a creation that cannot have the gate at once
   is made without the cache (`VK_NULL_HANDLE`), so no draw waits for a save; (b) a save waits, after the last
   one's end, sixty times what that one took, 15 s to 120 s (`NXGFX_PCACHE_MIN_S`). A pipeline that takes 250 ms
   or more at its draw is now explained in the log: `a pipeline made at its draw took N ms on <thread> (...):
   driver calls: <each with its time and the compiles under way beside it>; the in-flight marker file written k
   times in m ms`. `cw3-roam-hold` (the gate, saves at least 15 s apart: the factor was 20 in that build): 10 saves
   of 760-782 ms in 175 s instead of 17, 10 pipelines made without the cache, no pipeline of 250 ms or more, no
   frame over 58 ms in [125, 165] (`cw2-roam-hold`, the build before: 4,186 / 1,637 / 738 ms).
   On the base build with 80 GB free and no save in the way, a Battle run has no frame over 0.76 s
   (`base-battle`).
2. **Screenshots cost the frame rate of every dense-shot scenario.** A 2560x1440 screenshot held the replay thread
   ~103 ms (readback, conversion, PNG, file: `screenshot: present ... (103.6 ms)`), and the off-path scenarios shoot
   every second: `fix-mkw-roam` (MKW-CHECK) has 80 slow frames outside the replay in [117, 207] = its 80 shots,
   7.4 s of 88 s; without them 58.1 FPS against the 52.4 reported. Much of Free Roam's and Knockout's "42-52 against
   Grand Prix's ~59" was this (Grand Prix's scenario takes 3 shots in its window). **Changed** (`shot.rs`): the
   readback stays on the replay thread (5.9-10 ms), conversion, PNG and file go to a writer thread, in order, at
   most 8 waiting; the exit waits up to 2 s for it (`front/src/lib.rs`).
3. **Shader parts stopped being made ahead in every MKW run.** Parts are made ahead at `nvnProgramSetShaders` on
   two threads until the process's private memory passes an eighth of the machine's (16,302 MB here). MKW's process
   is 17-19 GB, 13 GB of it the game's own memory and the GPU allocator's blocks, so `shader parts are no longer made
   ahead` came at 39-120 s of every run and every program set later had its parts compiled at its first draw on the
   replay thread: 80-440 ms a pipeline in Free Roam, where new programs keep coming (`fix-mkw-roam`: 13 frames with
   over 60 ms of pipeline work, 1.6 s; `base-roam-hold`: 4 frames, 1.0 s), 0.9 s at the main menu and 0.53 s over
   four frames at a new arena's start (`cold-battle2`). **Changed** (`pipe.rs`): the budget counts the process's
   private memory other than the game's own (heap + physical maps, committed) and the allocator's blocks, as growth
   since the first part (3,291 MB at 4.6 s, 243 MB of it the game's). `fix-battle3` (a new arena): the line is gone,
   8,070 parts made ahead (5,307 in `cold-battle2`), pipelines 419.7 ms creating in all, worst 41.1 ms (1,841.5 /
   916.2 ms), 1 frame with over 60 ms of pipeline work (6); `reg-mkw-roam`: 0 such frames.
4. **Textures decoded ahead: the bounds are not what costs.** A Battle arena takes a third of its uploads from the
   results decoded ahead (371 of 1,138 in 15 s) and drops 1,312. With 4096 queued and 2 GB kept (`fix2-battle3`):
   the same third, 1-75 first uses in 15 s whose result had aged out, the process 4 GB larger, no stage moved. Taken
   out; the two miss counters stay in the `textures decoded ahead` line (at 256 MB: 0-11 aged out in 15 s of Free
   Roam, `reg-mkw-roam`).
5. **Every indirect draw ended its render pass.** Free Roam frames were 630-1,130 render passes (Grand Prix: ~200),
   and the new line `passes ended a frame, by what ended them` says why: `record 26` (an indexed draw) ended
   394-946 of them, against 80 by render-target changes and 84 by barriers. `clamped_draw_record` holds each
   indirect draw's record to the device's limits with a copy and a compute dispatch, which cannot run inside a
   pass, so the pass ended before every indirect draw and began again after. The indirect log
   (`NXGFX_INDIRECT_LOG`, 0.4 s at 128 s) shows what MKW does: 763 indirect indexed draws a frame over 17
   recordings, of only 229 different records lying 20 bytes apart in two arrays, and **689 of the 763 records
   have 0 instances** (the game's culling): nine tenths of those pass breaks were for draws that draw nothing.
   **Changed** (`clampwin.rs`, `exec.rs`, `mem.rs`): a recording remembers the staged copies it made; a record
   already held is drawn from its copy with the pass left open; at a record not held, the records around it are
   held with it (128 before, 128 from it on, inside its pool) once the step between records is known. A copy
   stands only while the GPU does not write the record: every GPU write to guest memory in a recording
   (`mem::note_gpu_write`) drops the windows it touches, and a dispatch or transform feedback drops them all.
   `NXGFX_CLAMP_WINDOW=0`: as before.

   | same scenario and seed (`mkw-roam-hold`) | draws ending a pass, a frame | passes a frame | GPU ms | replay ms | frame ms (frames <= 25 ms) |
   |---|---|---|---|---|---|
   | before (`pe-roam-hold`, `grid2-roam-hold`) | 713-946 | 934-1,131 | 12.0-13.6 | 17.4-19.4 | 23.5-24.4 |
   | windows from the missed record on (`cw-roam-hold`) | 206-258 | 409 | 11.6 | 13.5 | 21.5 |
   | windows around it (`cw2-roam-hold`) | 58-76 | 252 | 7.8 | (stalls: item 1) | 20.3 |
   | the same inside the pool, with item 1's change (`cw3-roam-hold`) | 57-58 | 239 | 7.2 | 10.4 | 16.6 |

   The kart's place differs from run to run (the title's demo), and with it the frame's load: `cw3` drew 1,815
   draws a frame, `cw2` 2,516, the "before" runs 2,330-2,550, `base-roam-hold` 1,880 (670 passes, GPU 9.0 ms,
   replay 11.9 ms, 17.5 ms a frame, 49.9 / 33.0 FPS). `cw3-roam-hold`: **59.5 / 58.0 FPS** over [125, 165], 11
   frames of 2,392 over 25 ms.

   (`cw2-roam-hold` logged `[RED] GPU address ... is in no memory pool` nine times: a window asked for records before
   its pool's start. Fixed before the next run, where the line is gone: the records before are asked for only
   when `room` says they are in the record's own pool.)
6. **Tried and taken out:** keeping the pass when SetRenderTargets names the open pass's own targets (13 times a
   frame of ~400 passes: nothing measurable; the count stays in the pass-ends line).
7. **What bounds a normal frame after these.** Battle (before item 5): the replay thread busy 20.8 ms a frame
   (replay 15.0 ms; 2,526 draws, 321 passes, 3,389 descriptor sets), idle 1.75 ms; GPU 5.6 ms. Free Roam: GPU
   7.8-11.6 ms, replay 13.5-13.8 ms, and the game's own frame step holds two vsyncs when a frame's cost passes one
   (`frame step: hold 1 -> 2 vsyncs`). Not fixed in this wave. Diagnostics added for it: the slow-frame line names
   the replay thread's busy and idle time and the game's waits.

## Runs

GPU 0. Other load on the machine throughout: three psxrs agents building and running (GPU 1), a LAUNCH-ENGINES
launcher open; my own `cargo test` / build ran during the first 85 s (boot wait) of `base-battle` and
`reg-mkw-battle`. FPS: mean / 5 % low over the scenario's window.

| run (`build/play/`) | build | what | result |
|---|---|---|---|
| `20261130-182948-seed1-roam` | base (`6c4f402`) | `mkw-roam`, seed 1, copy trace, 125 s | the red-rock highway; 32 RGBA8 -> BC7 copies |
| `-183219-seedscan-2` ... `-184722-seedscan-9`, `-183500-seedscan-1` | base | title place per seed (90 s each) | 2 grass field, 3 tunnel, 4 road, 5 deck, 6 sand desert, 7 harbour road, 8 red rock, 9 plaza |
| `-184920-base-roam-hold` | base | `mkw-roam-hold` (seed 6), copy trace | forest path, held by a cliff wall; 49.9 / 33.0 over [125, 165] |
| `-185300-fixtime-a`, `-185437-fixtime-b` | base | seed 6 + `NXOS_FIXED_TIME` | the forest again, two places |
| `-185908-fix-roam-hold` | + copy encode | `mkw-roam-hold`, copy trace | same wall, 16 copies encoded, no difference in the held view; 31.7 / 2.0 (machine loaded) |
| `-190502-fstrace-roam-hold` | + copy encode | + `NXOS_FS_TRACE=1` | the cell files and the window's moves; 29.4 / 23.4 |
| `-191322-grid-roam-hold`, `-191654-grid2-roam-hold` | + copy encode | + the grid polled | the table above (the first read a quarter of the grid) |
| `-192144-base-battle` | + copy encode | `mkw-battle --diag pipeline` (the M10 baseline) | 41.7 / 23.9; max frame 0.76 s; on route (arena, HUD, items) |
| `-193002-cold-battle2` | + shot writer | `mkw-battle2 --diag pipeline` (new arena) | 43.1 / 32.0; parts stop at 44.8 s; 6 frames over 60 ms of pipeline work (1.6 s); a shot 5.9 ms on the replay thread |
| `-193845-fix-battle3` | + parts budget | `mkw-battle3 --diag pipeline` (new arena) | 41.3 / 31.0; parts never stop; 1 such frame (60 ms) |
| `-194727-fix2-battle3` | + texture-ahead 4096 / 2 GB | `mkw-battle3 --diag pipeline` | 38.5 / 27.0; nothing moved (taken out) |
| `-200008-reg-mkw-roam` ... `-202144-reg-mkw-menus` | `5ed5090` | a first regression set (roam, battle, ko, vs, mkw, menus) | roam 43.8 / 26.8, battle 48.3 / 32.0, ko 45.2 / 30.0 (on route), vs 33.4 / 22.6, mkw 54.4 / 47.0 (3/3 on route), menus off its route (below); superseded by the final set |
| `-203130-pe-roam-hold` | + pass-end tally | `mkw-roam-hold` + file trace, threads sampled | `record 26` ends 394-946 passes a frame; 34.5 / 27.0 |
| `-204312-cw-roam-hold` | + clamp windows (from the missed record on) | `mkw-roam-hold` | 640-710 draws a frame found their record held, 206-258 did not; 42.3 / 28.0 |
| `-204629-indlog-roam-hold` | same | + `NXGFX_INDIRECT_LOG=128-128.4`, 134 s | the record layout (item 5). The log file went into the game's folder on P: (`indirect-log.txt`, 3.2 MB): moved to the scratchpad and removed there |
| `-205724-cw2-roam-hold` | + windows around the record | `mkw-roam-hold` | 42-67 misses a frame; three pipeline stalls of 0.7-4.2 s at cache saves of 4.1 and 9.1 s; 9 `[RED] ... in no memory pool`; 38.9 / 0.0 |
| `-211032-cw3-roam-hold` | + windows inside the pool, the save gate, slow-pipeline notes | `mkw-roam-hold` | **59.5 / 58.0**; no red line of its own; 10 saves; sheets 1 and 3 read (wall, fences, trees, flowers, grass, minimap: nothing missing) |
| `-195134-fix2-roam` | same | `mkw-roam --diag pipeline` | 31.6 / 19.0 in a heavy place (1,031 passes a frame; 6,994 gate give-ups at first GPU writes, not seen in any other run) |

## Regression (final build `894c911` + the save interval at sixty times, normal runs)

`final-*` (21:20-21:48). **From ~21:28 another agent's build ran 55 clang processes and the machine's CPU stood at
99 %** (a 1.5 MB log search of mine took two minutes); the first two runs were made before it.

| run | FPS (mean / 5 % low) | longest frame in the window | notes |
|---|---|---|---|
| `-212034-final-mkw-roam` | 39.4 / 30.4 over [117, 207] (`reg-mkw-roam`: 43.8 / 26.8; another place each run) | 306 ms (texture uploads) | 223 passes a frame; the replay thread busy 19.4 ms a frame there; all 8 sheets read: grass, roads, bridge, cliffs, trees, traffic, minimap, pause plates, nothing missing or flat |
| `-212414-final-mkw-battle` | **57.4 / 48.2** over [167, 267] (`base-battle` 41.7 / 23.9) | 492 ms (the arena's first frame: 584 new images) | no frame over 0.5 s after the arena starts; all 9 sheets read: grids, plates, balloons, HUD, items, the whole arena; shot 35 is a near-black frame with the HUD (MKW-CHECK's problem 4, not new) |
| `-212820-final-mkw-ko` | 41.9 / 30.8 over [167, 267]; on route | one 5.0 s frame at 119.9 s (the course load) | under the other build |
| `-213224-final-mkw-vs` | 35.2 / 15.0 | 4.7 s x3 during the title (35-63 s), 9.5 s at 160.4 s | under the other build |
| `-213654-final-mkw` | 44.9 / 0.0 over [250, 325]; 3/3 on route | - | under the other build |
| `-214316-final-mkw-menus` | 49.8 / 41.5 | 17.8 s at 41.3 s (boot), 4.8 s at 74.6 s | under the other build |

**The multi-second frames of the last four runs are not explained.** Each has almost no replay work (3-13 ms), no
pipeline made, GPU 0.3-1.9 ms, `the replay thread busy <the whole frame>, idle 0.0`, and the game's main thread in
`nvnSyncWait` (the 6 s watchdog at 157.2 s of `final-mkw-vs`). None is at a pipeline cache save (those are logged),
none logs `a pipeline made at its draw took`, and no allocation was refused over the system memory cap. They were
not in `cw3-roam-hold`, `final-mkw-roam` or `final-mkw-battle` (the same code, before the other build started), nor
in the `reg-*` set of `5ed5090`. MKW-CHECK's runs under a build had the same kind (`fix-mkw-ko`: 1.0-4.9 s frames
with 1.5-16 ms of replay during the title). So the saturated machine is the likely cause, **but it is not shown**:
these four are to be run again on a machine that is not saturated before the wave is accepted (see "Handover").

## Scope correction (lead, 21:55 and 21:58)

The wave is cut to one deliverable: what is fixed so far (the screenshot stall, the indirect-draw pass breaks, the
pipeline cache save freezes), verified by one run each of `mkw-battle` and `mkw-roam`, with `mkw` and `mkw-menus` as
regression, then the report; M9 as far as it is known. One hour from 21:58. `mkw-vs` and `mkw-ko` are no longer
part of the verification (their `final-*` runs above stay as they are, under the other build). The queued second
runs of those two were stopped; `final2-mkw` and `final2-mkw-menus` are the regression runs.

### The verification set of the cut scope (final build `d768875`)

| scenario | run | FPS (mean / 5 % low) | before | sheets |
|---|---|---|---|---|
| `mkw-battle` | `-212414-final-mkw-battle` (machine not yet saturated) | **57.4 / 48.2** over [167, 267]; no frame over 0.5 s after the arena starts; 0 frames with over 60 ms of pipeline work | `base-battle` 41.7 / 23.9 (this wave's baseline); MKW-CHECK 18.5 with 2-15 s frames | all 9 read: right |
| `mkw-roam` | `-212034-final-mkw-roam` (not yet saturated) | 39.4 / 30.4 over [117, 207]; longest frame 306 ms; 223 passes a frame | `reg-mkw-roam` (`5ed5090`) 43.8 / 26.8, 770 passes; MKW-CHECK 41.9-52.5. Another place every run: not comparable as FPS. The held scenario at one seed: `base-roam-hold` 49.9 / 33.0 -> `cw3-roam-hold` **59.5 / 58.0** | all 8 read: right |
| `mkw` | `-220228-final2-mkw` (44 compiler processes, CPU 93 %) | **OFF-ROUTE, FPS invalid** (49.9 / 39.0): the title came early, the menu presses chose another character and one landed on the pause menu at the `race` shot; `grid` and `race_later` on route. `-213654-final-mkw` (CPU 99 %): 3/3 on route, 44.9 / 0.0 | `hx-mkw-ahead` 58.8 / 53.0, `reg-mkw` 54.4 / 47.0 | both read: character and kart grids, cup and class screens, intro, start grid, race with HUD: right |
| `mkw-menus` | `-220814-final2-mkw-menus` (same load) | 38.0 / 20.0; no frame over a second | off its route as in every run of it (the Knockout Tour never starts) | all 3 read: menus, plates, pause, character and kart grids right; the three icon screens show a near-black page with one small icon (04, 05, 20), as in `reg-mkw-menus` |

Neither regression run could be made on an unsaturated machine inside the hour: Grand Prix's frame rate after this
wave is **not measured** (`reg-mkw` 54.4 / 47.0 was before the clamp windows and the save gate).

**Slip:** two copies of the game ran together from 22:04:33 to about 22:05 (a chain reported as failed at 21:59 had
in fact started `final2-mkw` at 22:02:28; the chain started in its place launched a second `mkw`, folder
`-220433-final2-mkw`, killed when I stopped that chain). The crash list still names 2 pipelines, as before.

## Handover (written 21:50, context large)

State: branch `MKW-2`, last commit `894c911` plus uncommitted: `pcache.rs` (save interval 20 -> 60 times),
`docs/env_switches.tsv`, this document. The library's MKW build is this code (relinked 21:19).

To do next, in order:
1. Commit the above. Wait for the other agent's clang build to end (`Get-Process clang*`), then run once each:
   `mkw-vs`, `mkw-ko`, `mkw`, `mkw-menus` (`py scripts/play.py <s> --env NXGFX_GPU=0 --label final2-<s>`). If no
   frame over a second with small replay time shows, the stalls above were the machine. If they show again on a
   quiet machine: `--diag pipeline` (it sets `NXGFX_WAIT_DIAG=1`, which names what `nvnSyncWait` waits on) on
   `mkw-vs`, and suspect in this order: the shader-part threads now working through the whole run at below-normal
   priority (the parts budget, `pipe.rs` `parts_past_cap`; `NXGFX_PARTS_PRIVATE_MB=1` brings the old early stop
   back), the clamp windows (`NXGFX_CLAMP_WINDOW=0`), the save gate (`NXGFX_PCACHE_MIN_S=0` only undoes the interval).
2. Read the sheets of `final-mkw-ko`, `-vs`, `-mkw`, `-menus` (not read yet when this was written).
3. `mkw-menus` is off its route in both sets (`reg-mkw-menus`, sheet 2-3): the Knockout Tour never starts (the A
   presses after "Single Player" land on the Wireless Play prompt, `[RED] error applet` x3-4), and the run ends in
   Free Roam's pause and the character select. MKW-CHECK's `fix-mkw-menus` shows the same kind of drift. Not a
   picture fault: the scenario's presses. Not fixed here.

## Left open

- M9: the game's window-move rule and whether the soft seconds at a move are the console's too (above).
- M10: the replay thread's cost of a Battle frame and of a heavy Free Roam place (descriptor sets, pass count).
- `fix2-roam`'s 6,994 gate give-ups (first GPU writes of textures, `tex_gpu_written`, 3,804 asked in 600 frames at
  126 s): one run, one place; `reg-mkw-roam` has 152.
- The shader parts' budget on machines of 64 GB and less was not run: by the numbers of this machine MKW's growth
  is ~3 GB against their 6-8 GB.
- From MKW-CHECK, untouched: black screenshots with only the HUD timer; route drift of the off-path scenarios.
