# WEB-W10g: MK8D's race in Chrome toward 60 FPS (issue W6), the lanes and the pools' lock

Branch `web-w10g` (from `gameplay-harness` 8fa9d21). Title: Mario Kart 8 Deluxe (0100152000022000), web folder
`P:\Games\Nintendo\DUMPS\Mario Kart 8 Deluxe\nxrs-web\Mario Kart 8 Deluxe 1G1U1D` (built with its combined NSP's
update, the launcher's own arguments: no `--no-update`). Chrome on GPU 1 only (`--use-adapter-luid=0,113326`), one game
Chrome at a time, a profile of this wave's own (`build/WEB/W10g/mk8d/chrome-profile`). FPS runs alone (60 s clear of
any game exe or game Chrome). Baseline: `build/WEB/W10f/mk8d/run2` (W10f's final build, 300 s, X every 2 s from 30 s).
Evidence `build/WEB/W10g`.

## Baseline facts (W10f run2 and its timeline, read before any change)

- Race 36.8 FPS mean over 140-260 s (native, same race: 59.5-60.0). The game waits 17-19 ms a frame in
  `nvnSyncWait` on the fence of the frame it just submitted (native 0.01 ms): the frame time is one serial chain (op
  pushed -> prep -> lanes -> web translation -> worker execute -> GPU -> back).
- The lanes (`translate (parallel)` line, run2 140-180 s): 53.6-59.0 ms a frame together, **25.2-26.5 ms of it waiting
  for the pools' lock at resolves**; segments 11.65 ms wall a frame; the replay thread waits 3-5 ms a frame for them.
- The compare by use (`pools:` line): ~30 MB a frame compared in ~4.2 ms, **all of it under the pools' lock**
  (`resolve_in` -> `Pool::web_sync`), ~3,800 resolves a frame answered without the lock (W10e's marks), ~1 sync a
  frame (`syncs a frame 1.0 replays`), upload 0.6 MB a frame (most compared pages have not changed).
- So the lock is held ~4-5 ms a frame by lanes comparing pages one lane at a time, while the other five wait.

## Plan

1. **Compare at the sync's start, in parallel, the pages the last syncs used.** At a replay sync (`begin_submit_ex`,
   not a present's), after the generation moves: every page of a pool compared by use whose ready mark is from one of
   the last `NXGFX_WEB_PRECOMPARE` syncs (default 2; 0 off) is compared with the snapshot now, the pieces split over
   `web::par`'s threads (the snapshot and marks split into disjoint pieces), what changed uploaded into the sync's
   submission (the same upload path `web_sync` uses, split out of it unchanged), and the pages marked ready. The lanes
   then find them marked and answer without the lock; the changed ranges go to this sync's texture check.
   Semantics: a page's bytes are taken at the sync, as the native write-watch scan takes them there; nothing that a
   use would compare later is left uncompared (a page not in the window is compared at first use, as before).
2. Re-run the timeline (chain trace) and the race on W10f run2's route after the step: lanes' lock wait, segments,
   prep, FPS against run2 and native. Then the next hop the timeline names.
3. If time remains: W8 / W9 / W10 recorded as still parked or fixed with a test.

Expected files: `src/graphics/src/vk/mem.rs` (web-only code under `cfg(target_os = "emscripten")` and host-tested pure
helpers; native paths untouched), maybe `src/graphics/src/web/par.rs`, this document, `docs/35-WEB-TARGET-PLAN.md`
(W10g row).

## Pinned facts (sources)

- `mem::resolve_in` (web): a pool compared by use answers from `PLAIN` without the lock only when every page of the
  range has `web_ready == Pools::gen` (`pages_marked`); otherwise it takes the pools' lock and runs `web_sync`
  (compare + upload) for the range (W10e (a)).
- `begin_submit_ex` moves `Pools::gen` and `POOL_GEN` under the pools' lock before any stream of the submission is
  replayed; presents under `NXGFX_PRESENT_LEAN` carry no game stream and no sync.
- Native: the CPU's writes are found by the write watch at the sync (`begin_submit_ex`'s scan), not at the use.

## Results

Runs on W10f run2's route (`drive.mjs`: X every 2 s from 30 s), Chrome on GPU 1, this wave's own profile. **No run
was on a quiet machine**: Pokemon Moon, Ocarina of Time and Sonic Generations (other waves, native) ran during every
one of them (named in each `<run>.drive.txt`); the web translation time per submission (`xl`) is given as the load
gauge. Timelines: chain trace 200.0-200.4 s, merged by `build/WEB/W10f/timeline.py`; the hops below are per frame,
mean of the window's 8-17 frames.

### Baseline: `t0-base` (the folder's build as found: W10f's branch build, Ocarina of Time running)

| hop (ms) | sync (`scan`->`prep`) | lanes (`prep`->`xlated`) | web translation | worker execute | Chrome GPU process + GPU (`se`->`sd`) | back to the game |
|---|---|---|---|---|---|---|
| t0-base | 0.8 | **8.1** | 3.6-4.2 | 1.3-1.7 | 7.1-9.6 | 0.4 |

Frame ~22.7 ms (race 35.8 FPS mean 140-215 s, 44 at 200 s). Lanes 46.6 ms a frame together, **23.2 ms of it waiting
for the pools' lock at resolves**; 28 MB a frame compared by use in 3.1 ms, all under the lock. GPU 1 13% busy;
Chrome's GPU process 375-470 ms of CPU a second (its busiest thread ~8.5 ms a frame), which is the `se`->`sd` hop: not
the GPU, Dawn's command processing in the GPU process.

### Step 1: compare at the sync's start, in parallel (taken out)

`web_precompare` (commit 0fdcf27): at a replay sync, the pages ready in the last 2 syncs compared on `web::par`'s
threads in disjoint pieces, uploads through `web_sync`'s own upload half, pages marked. Host tests for the run finder
and for the pieces matching `compare_unseen` over the whole pool.

| run | sync | lanes | translation | lanes together / at resolves |
|---|---|---|---|---|
| `t1-pre` (Moon running) | **5.1-6.2** | 4.6-6.3 | 4.8-5.6 | 22-28 / 1.0-1.1 |

The lanes' wait went (23 -> 1 ms) and their hop shrank by ~3 ms, but the sync grew by ~5 ms on the same serial path:
`t2-phases` split it: 36 MB compared (the 2-sync window takes 30% more than one sync's uses), 2.5 ms wall for 14 ms of
work on six threads (each thread at ~2.5 GB/s against ~9 GB/s alone: memory-bound), plus 0.6 ms upload and marks.
Net worse; removed (commit bf38d1c), not kept behind a switch.

### Step 2: the first use compares without the lock (`NXGFX_WEB_FREE`, kept)

`vk/mem.rs` (web-only paths; native unchanged): a pool compared by use carries a claim word per page
(`Pool::web_claim`) next to its ready marks; the lanes' `PLAIN` copy holds the marks, the claims and the snapshot's
address (`WebPlain`). A resolve whose range is not all marked runs `compare_free` before taking the lock: each page
not ready in this sync is claimed (one compare a page a sync), compared with the snapshot, and marked ready when
unchanged; the range is answered without the lock when every page is ready and `POOL_GEN` has not moved meanwhile.
A changed page, or one another lane claimed and has not marked yet, sends the use to the locked path, which compares
it (`web_sync` now skips pages already ready) and uploads it as before. The snapshot is only written in place while
the pool has its buffer (a new snapshot is taken with the buffer, which moves `POOL_GEN`); a landing writing it
meanwhile can only make a page read as changed (locked path).

| run | xl (load) | sync | lanes | translation | lanes together / at resolves | race FPS |
|---|---|---|---|---|---|---|
| t0-base | 3.6-4.2 | 0.8 | 8.1 | 3.9 | 46.6 / 23.2 | 35.8 (140-215 s) |
| `t3-free` (OoT + Sonic) | 7.0-9.3 | 1.7-2.6 | 11.7-14.9 | 7.6 | 48.3 / 3.4 | 24.3 |
| **`t5-free`** (Moon + Sonic) | 4.2-4.4 | **1.8-1.9** | **6.4-7.1** | 4.3 | 24-26 / 1.9-3.5 | 36-41 at 190-215 s |
| `run1` (Moon + OoT, 300 s) | 2.6-3.1 per submission | - | - | - | 28-40 / 1.9-4.5 | **33.6** (140-260 s; W10f run2 37.3) |

In t5 (the same translation load as t0) the lanes' hop is 1.3 ms shorter and their lock wait 23 -> 2-3.5 ms; ~900
ranges a frame are compared without the lock (29.6 MB), 1.4-1.6 MB still under it. **But the sync is ~1 ms longer.**
That is not this change: the per-pool pass of the sync went 0.12-0.35 -> 0.42-1.35 ms in every build of this branch,
from the menus on, and t0's build predates HOOKSHOT-EXEC WB-CHUNKS (5024e51, merged into `gameplay-harness` before
this wave's base but after W10f's branch build that the web folder held). The named profile `p1` (150-156 s) put
~0.75 ms a frame of the replay thread in `Instant::now` (`_emscripten_get_now`, `clock_time_get`, the JS call) inside
that pass: WB-CHUNKS's per-pool split reads the clock 2-4 times for each of MK8D's ~1,080 mirrors at every sync, and
on the web every reading is a call out to JavaScript.

run1's FPS (33.6 vs 37.3) is not comparable: two native games ran beside it and it carries the WB-CHUNKS cost.

### Step 3: the per-pool pass's clock off on the web (built, not measured)

`pass_clock()`: the split's per-pool readings are skipped on the web (the split reads 0 there; the pass's own total is
still measured); native reads them as before (host test). Build6 linked; `run2` (300 s) lost its WebGPU device at
77 s, before the race ("A valid external Instance reference no longer exists", the same message as W10f's
`run1-device-lost-at-boot`), no TDR in the System log at that time (`mk8d/run2-device-lost-events.txt`: the last
`nvlddmkm`/`Display` entries are 19:36). Runs stopped there, as the lead instructed.

### Next hops the timeline names (not done)

1. The Chrome GPU process (`se`->`sd`, 7-9.6 ms a frame of ~1,250 draws): fewer WebGPU calls a frame (bind groups
   made ~100-200 a submission, `setBindGroup` per draw).
2. The web translation (~4 ms): it waits for its largest command buffer (one part 4 ms of 14; the others 1.4-2 ms);
   smaller segments (`t4-seg96`, `NXGFX_TRANSLATE_BALANCE=0`, 96 draws) made it worse (more bind groups made,
   13 segments, lanes 57-62 ms), so the lanes' cut is not the lever.
3. Overlapping the worker's execute with the translation (parts pushed as they finish).

### Tests

- `cargo test --release -p os -p graphics -p front -p runtime -p shaders --lib`: front 17, graphics 364, os 183,
  runtime 54, shaders 88, all pass (`build/WEB/W10g/test2.log`, runtime and shaders in `test3.log`: in test2 the
  runtime binary hung 15 min with `hostprof::tests::*` and `fault::tests::minidump_is_written` unfinished while the
  machine was loaded, was killed by PID and passed on its own in 1.4 s; the runtime crate is not changed here). New:
  `vk::mem::extents_tests::a_first_use_compares_unchanged_pages_without_the_lock_and_leaves_changes_to_it` (claims,
  ready marks, a changed page left claimed and not ready, a later sync compares again, no marks -> locked path) and
  `the_per_pool_pass_is_timed_natively`. `cargo test --release -p nxrs-cli --bins`: 53 pass. Node: gpu-worker 6,
  hid-rumble 5, media-worker, pad-bridge 5: pass.

### Captures read

`run1` t60-t295: kart select, the intro, the grid, Mario 12th, lap 1/3, coins 5 under the stadium bridge (t220) and
on; textures, HUD and minimap correct, nothing broken seen; same pictures as W10f run2. 0 WebGPU errors in run1, t3,
t5. `run2` never reached the race (device lost).

### Gaps

- **No FPS number for the final build, and no quiet-machine number for any step.** Needed: one 300 s run of build6
  (`run3`) alone on the machine, and its timeline (chain trace at 200 s), against W10f run2 / t0-base.
- The device loss in run2 is not diagnosed (second occurrence of the same Dawn message; both while native games ran).
- W8 (one texture as two colour targets), W9 (2D-array views of 3D textures), W10 (graphics-stage storage aliasing):
  still parked, not touched.

### Files

`src/graphics/src/vk/mem.rs`, this document, `docs/35-WEB-TARGET-PLAN.md` (W10g row). Evidence `build/WEB/W10g/mk8d`:
`t0-base`, `t1-pre`, `t2-phases`, `t3-free`, `t4-seg96`, `t5-free`, `p1` (profile with names), `run1`, `run2`
(device lost), `x-t1-no-engine-lib` (a build without the web engine library, stopped at once), builds `build1..6`,
the folder's files before the wave `backup-before`.
