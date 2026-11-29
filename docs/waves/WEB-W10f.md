# WEB-W10f: MK8D's race in Chrome from 26-44 toward 60 FPS (issue W6), then Anime Girls re-measured (W12)

Branch `web-w10f` (from `gameplay-harness` cf2a0bb). Titles: Mario Kart 8 Deluxe (0100152000022000), web folder
`P:\Games\Nintendo\DUMPS\Mario Kart 8 Deluxe\nxrs-web\Mario Kart 8 Deluxe 1G1U1D`; Anime Girls Sun of a Beach (W8's
title, web folder under its `nxrs-web`). Chrome on GPU 1 only (`--use-adapter-luid=0,113326`), one game process on GPU
1 at a time (60 s clear of any other game exe or game Chrome before a run). Baseline: `build/WEB/W10e/mk8d/run5`
(W10e's final build, 300 s, no profiler). Evidence `build/WEB/W10f`.

## Baseline facts (W10e run5, read before any change)

- Race 25.8-43.7 FPS (worker `frames:` lines; 190-230 s: 41-43.7 FPS, median present interval 22-23 ms). Native,
  same race (`build/play/20261128-022358-mk8d`): 59.5-60.0.
- Per 60 frames at 190-230 s: **the game waited 15.3-18.7 ms a frame in `nvnSyncWait`** (native: 0.01-0.36 ms);
  the replay thread busy 14.2-16.5 ms and idle 7-10 ms a frame (native: busy 8.3-10.0, idle 7.4-8.4); replay CPU
  8.0-9.2 ms a frame; lanes 37-41 ms a frame together, 18-21 ms of it at resolves; the replay thread waited 1.6-1.8
  ms a frame for the lanes; GPU 1 18% busy.
- So the game's frame is ~6-7 ms of its own work and ~16 ms waiting for a fence. Busy replay (15) + the game's own
  work (6.5) ~= the 22 ms frame: the game's fence wait looks serialized behind the replay of the frame it waits for,
  plus the worker's execute, the GPU and the completion's path back (`onSubmittedWorkDone` -> signal word -> H_GEN
  -> the completion thread -> `done_cv` -> the game).

## Plan

1. **Per-thread wait timeline of a race frame.** The engine already has an opt-in frame-chain trace
   (`NXGFX_CHAIN_TRACE=<start s>:<length s>`, `vk/chain_trace.rs`: the game's queue ops, fence syncs and sync waits,
   the replay thread's ops and `vk_submit`, the completion thread's `gpu_done` / `cpl_done`). Added for the web: the
   GPU worker's own events in the same window (woken, submission execute begin/end, `queue.submit`, done resolved,
   signals written, present, yields), on one clock (`performance.timeOrigin + now`, which is Emscripten's
   `emscripten_get_now`); the chain dump names its clock offset, and the worker is told the window through a ring
   header word (`H_TRACE`). A scratch script merges the two into a per-frame timeline: which fence each game wait is
   for, which submission carries it, and how long each hop took (game op -> replay start -> `vk_submit` -> worker
   execute -> GPU done -> signal -> completion thread -> game wakes).
2. **Fix the critical path structurally**, biggest hop first; each step measured on W10d run5's route (drive.mjs, X
   every 2 s from 30 s, 300 s), FPS and the game's wait / replay busy lines against run5.
3. **Anime Girls (W12)**: rebuild its web build through the normal CLI if its engine is older than W10e's
   mimalloc, run it on the W8 route, FPS against 60 and its old ~52.
4. If time remains: W8 (duplicate colour target), W9 (2D-array views of 3D textures), W10 (graphics-stage storage
   aliasing), each with a test.

Expected files: `src/graphics/src/vk/chain_trace.rs`, `src/graphics/src/web/ring.rs`,
`src/front/web/page/gpu-worker.js` (+ its test), then whatever the critical path names (likely
`src/graphics/src/web/{submit,icd}.rs`, `src/graphics/src/vk/queue.rs`, `gpu-worker.js`), this document,
`docs/35-WEB-TARGET-PLAN.md` (W10f row).

## Pinned facts (sources)

- Emscripten `emscripten_get_now` = `performance.timeOrigin + performance.now()` on every thread
  (`build/tools/emsdk/upstream/emscripten/src/lib/libcore.js`), the same clock a worker reads.
- WebGPU `GPUQueue.onSubmittedWorkDone()`: a promise resolved on the worker's event loop once the work submitted
  so far is done; the worker only sees it when it returns to its event loop.
- W8c: V8 counts a shared memory's length as a worker's external memory when it is handed over; keep the GPU
  worker's allocations per draw low (GC).

## Results

### The timeline (`build/WEB/W10f/mk8d/t2`, chain trace 200.0-200.4 s, 8 race frames)

Run on a shared machine (Mario Kart World natively on GPU 1 and an Anime Girls web link at the same time), so the
frame was ~46 ms (20 FPS) instead of run5's 23 ms; the order of the hops is what it shows. Merged by a scratch
script (engine `chain` lines + worker `wchain` lines on one clock). Every frame, the same chain:

| hop (ms after the game's `nvnSyncWait` began) | frame 1 | frame 3 | frame 5 | frame 8 |
|---|---|---|---|---|
| the game waits on the fence of the **frame it just submitted** (`0x40..288ad` -> timeline 9746) | 0 | 0 | 0 | 0 |
| replay thread: the frame's NVN streams replayed to Vulkan (lanes), web translation starts (`web_xl0`) | 7.2 | 6.9 | 6.6 | 7.3 |
| web translation of the submission done, packet in the ring (`vk_submit`) | 20.9 | 20.4 | 20.8 | 21.1 |
| worker: execute done, `queue.submit` (`se`) | 23.7 | 22.9 | 23.3 | 23.7 |
| GPU done seen by the worker (`sd`, `onSubmittedWorkDone`) | 33.3 | 34.0 | 34.9 | 31.8 |
| signal words, completion thread, `done_cv` | 33.9 | 34.7 | 35.6 | 32.4 |
| the game wakes | 34.0 | 34.7 | 35.6 | 32.4 |

- The game keeps one frame on the GPU: its render thread (`guest 0x1004`) pushes the frame's big submit op only once
  the main thread's (`guest 0x1001`) wait for the previous frame's fence has ended (e.g. wait ends 105.2 ms, op
  `0x28901` pushed 106.0 ms), and the main thread then waits ~35 ms of a 46 ms frame for that op's GPU completion.
  Natively the same wait costs 0.01 ms because the whole chain (replay ~8 ms + GPU ~1.5 ms) is done before the game
  gets there. So **the frame time is the chain's latency, one serial path per frame**: op pushed -> replay thread
  takes it at once (0.02 ms) -> pool scan / prep 1 ms -> **lanes replay the NVN streams to Vulkan (`xlated`, ~16
  ms)** -> **web translation 13.5 ms** -> worker execute 2.7 ms -> GPU (+ done) 8-13 ms -> back to the game 0.6 ms
  -> the next op ~1 ms later. (The table above counts from the wait's start, which comes ~10 ms after the op's push.)
- **The biggest hop is the web translation of the frame's big submission (13.5-15 ms, 14 command buffers, one
  thread, under the ICD's object lock)**; the second submission of each frame (2 command buffers, the present) takes
  0.02 ms. The worker's execute is 2.5-2.9 ms; the return path (signals -> completion thread -> game) is 0.6 ms in
  all, and `Atomics.waitAsync` wakes are 15-100 us: neither the ring handshake nor the completion path is the cost.
- The GPU hop (8-13 ms here) was inflated by the other game on GPU 1; run5's 18% GPU at 43 FPS is ~4 ms a frame.
- Side observation: the worker sleeps and wakes every 15-100 us while a translation pushes its object packets (each
  push wakes it). Not on the critical path (the worker has nothing else to do then).

Fix order from this: (1) the translation: the 14 command buffers are independent (Vulkan: each starts with no
state), so they are translated in parallel; (2) then whatever the next timeline names.

### Step 1: the submission's command buffers resolved in parallel

- `web/par.rs` (new, host-tested): a pool of `NXGFX_WEB_XLATE_THREADS` (default 5) threads; `map` runs one part per
  command buffer on them and the calling thread, `join` puts the parts together in order and moves each part's
  uniform-block offsets (the only position-dependent values: the three offsets of group 3's `SET_BIND_GROUP`, noted
  as `uni_at`) by the blocks before it. `submit_one` holds the ICD's object lock and lends the helpers read access;
  `NXGFX_WEB_XLATE_THREADS=0` is the old single `Rs` over every command buffer.
- `t3` (parallel, one mutex cache): translation 12-15 ms, no gain. `t4` (per-part times in the trace): the six big
  parts ran at once but each took 9-10 ms, ~6x a part's own work: contention.
- `submit.rs` cache a read-write lock with read-first lookups (`cache_r`): `t5` translation 8.4-10 ms (frames
  33 vs 20-24 FPS in t3/t4 on the same shared machine), parts still 7-9.6 ms.
- `p1` (CPU profile with names, 150-154 s): the xlate threads' waits inside a part are the cache lock again
  (`RwLock::read_contended` in `group` / `groups` / `playout` / `cache_r`, ~3.6 ms a frame a thread): readers queue
  behind the writers that make the ~60 new bind groups a submission and build their JSON under the write lock.
- So: each resolution keeps the groups and render pipelines it already looked up (`seen_groups`, `seen_rpipes`:
  a command buffer asks for the same few again and again; an id the cache drops meanwhile stays valid until the
  submission is in the ring, as before), and a new group's JSON is written before the write lock is taken.
- `t6` (same shared machine, Ocarina of Time natively on GPU 1: GPU 1 66-71% busy): **translation of the big
  submission 4.4-5.4 ms** (t2 13.5-15, t5 8.4-10); the chain per frame is now op pushed -> prep 0.8 ms -> lanes
  ~7.5 ms -> translation ~4.5 ms -> worker execute ~2.1 ms -> GPU + done ~9.8 ms (the other game's GPU load) -> back
  0.6 ms; 29.3 FPS on that machine (t3/t4 20-24).

### MK8D measured alone (W10d run5's route, 300 s, nothing else running at the start)

| run | build | race FPS 140-260 s | 190-230 s | 240-298 s | translating a submission (both of a frame, mean) | the game's wait a frame | replay thread busy | WebGPU errors |
|---|---|---|---|---|---|---|---|---|
| W10e run5 (baseline) | W10e final | 34.9 | 43.2 | 33.6 | 2.5-2.7 ms | 15.3-18.7 ms | 14.2-16.5 ms | 0 |
| **run2** | parallel translation + memo | **36.8** | 40.5 | 34.7 | **1.9 ms** | 17-19 ms | 14.3-15.9 ms | 0 |

Native, same race: 59.5-60.0. GPU 1 17% busy at 190-225 s in run2 (run5 18%).

- **The gain on a quiet machine is small** (+1.9 FPS over 140-260 s, inside run-to-run spread; 190-230 s 2.7 lower):
  alone, the big submission's translation was only ~5 ms (t2's 13.5 ms was the shared machine's), and the parallel
  version takes ~3.8 ms of it off; the hop is now ~1.5 ms. Under load (the shared machine of every debug run) it
  is worth much more (t5 -> t6: translation 8.4-10 -> 4.4-5.4 ms, 20-24 -> 29 FPS). Kept: it moved the stage it
  targeted, and it is the hop that grows first when the machine is busy.
- **The next hop is the lanes** (`translate (parallel)` line, run2): 46-54 ms a frame together, **24-26 ms of it
  waiting for the pools' lock at resolves**, segments ~10-11 ms wall a frame: the largest CPU hop left on the chain
  (the remaining ~9 ms of the replay thread's 15 are this wait plus the replay's own work). W10e's lock-free
  resolves cover pages already compared in the sync; each page's first use in a sync still compares and uploads
  under the one lock, and six lanes queue there. Not done in this wave (time): comparing the previous sync's used
  pages before the lanes start (in parallel, `par`), so the lanes find them marked.
- Captures read (run2 t60-t295): kart select, the intro, the grid, then Mario in the race (12th, lap 1/3, coins 5)
  past the start and under the stadium bridge, the field on the minimap; textures complete, HUD and minimap
  correct, nothing broken seen; same pictures as run5.
- `run1-device-lost-at-boot`: Chrome reported `device lost: A valid external Instance reference no longer exists` at
  8.6 s, before any frame (submission 2), right after Pokemon Moon (another wave, natively on GPU 1) had exited; the
  same build booted and raced normally in t6 and run2. Not reproduced; not this wave's code (the worker had not
  executed a translated frame yet). Kept as evidence.

### Anime Girls (W12), W8's route

Its web build (Nov 27, before W10e's mimalloc) was rebuilt twice through the CLI with this branch (`anime/build1`,
`build2`; the folder's files backed up to `build/WEB/W10f/anime/backup-before`), and run on W8's route (drive.mjs
defaults: X every 6 s from 40 s, 145 s, captures 60/100/140; FPS over 95-135 s by W8e's `fps.mjs`), alone on the
machine, a new Chrome profile (cold caches).

| run | FPS 95-135 s | worker lines | the game's wait a frame | translating a submission | GPU 1 |
|---|---|---|---|---|---|
| W8c final (`build/WEB/W8c`) | 51.7 | - | - | - | - |
| **`anime/run1`** (W10e mimalloc + W10f) | **59.2** (91-132 s) | 59.7 60 59.3 58.6 56.3 60 59.5 59.9 | 0.00-1.0 ms | 0.50 ms | 24% |

- Captures read (t60/t100/t140): the beach, Kayla with the pistol by the pier, two crab enemies, HUD (5 kills,
  ammo 08); t100 has the game's red damage vignette while she is hit. Nothing broken seen. 0 WebGPU errors.
- The game does not wait for the GPU here (0-1 ms a frame) and a submission translates in 0.5 ms, so this wave's
  change is not what moved it: the gain over W8c is W10e's mimalloc (the allocator's one lock was every thread's top
  item). At the target within a frame or two; the dips (56.3) are not diagnosed.

### Tests

- Rust `cargo test --release -p os -p graphics -p front -p runtime -p shaders --lib`: front 11, graphics 350 (new
  `web_par::tests::parts_join_in_order_with_their_uniform_offsets_moved_by_the_blocks_before`,
  `web_par::tests::map_returns_every_index_in_order_whatever_thread_ran_it`), os 183, runtime 54, shaders 88: all
  pass. `cargo test --release -p nxrs-cli --bins`: 52 pass. New tests cover new code (nothing to fail before).
- Node: gpu-worker 6 (new: the worker notes its events only while `H_TRACE` is set and writes them as one `wchain`
  line on `timeOrigin + now` when it ends), hid-rumble 5, media-worker, pad-bridge 5: all pass.

### Gaps

- **MK8D is not at 60** (36.8 FPS mean over the race window alone, native 59.9). The chain on a quiet machine is
  ~22-26 ms: the lanes' first-use page compares under the pools' lock (24-26 ms of lane time a frame, ~half the
  lanes' total), the replay's own work, the worker's 2-3 ms execute, the GPU's ~4 ms. Next: compare the previous
  sync's used pages before the lanes start (in parallel), so their resolves find the pages marked; then overlap the
  worker's execute with the translation (parts pushed as they finish).
- The timeline window is 0.3-0.4 s (8 frames) by design (the dump goes through the log); no per-frame worker GC
  check was done this wave (no GC lines seen; the worker allocates nothing new per draw here).
- Anime Girls' 56-60 dips and the MK8D side items (W5, W7-W10) not taken (time).
- `t1-base-program`: a build of mine passed `--no-update`, which the launcher does not for this entry, and linked
  the 1.0 base program of the combined NSP (`main` b5c39b..., 1,166 functions, no rtld): `the modules do not define
  _init_libc0` at 1.1 s. The same message as NSMBU Deluxe's W11: its base-only NSP may be the same case (worth a
  look when W11 is taken).

### Slips

- A stopped background task (the harness's stop) left its Windows bash children running twice: a first run script
  kept waiting and started a Chrome (with the dev server it was blocked on killed), which ran ~1 min next to
  another wave's Sonic on GPU 1 (allowed by the lead's later correction: games may share GPU 1, only two game
  Chromes may not), and a second stale script kept polling into `t2.drive.txt` until killed by PID. No two game
  Chromes ran at once. Everything was killed by PID.

### Files

`src/graphics/src/web/par.rs` (new), `src/graphics/src/web/{submit,ring,mod}.rs`, `src/graphics/src/lib.rs`,
`src/graphics/src/vk/chain_trace.rs`, `src/front/web/page/gpu-worker.js`, `src/front/web/tests/gpu-worker.test.js`,
this document, `docs/35-WEB-TARGET-PLAN.md`. Evidence `build/WEB/W10f/mk8d/{t2..t6,p1,run2}` (timelines: `t2`, `t5`,
`t6`; profile `p1`), `build/WEB/W10f/anime/run1`; builds `mk8d/build{1..7}.log`, `anime/build{1,2}.log`; the
games' web folders before the wave: `mk8d/backup-before`, `anime/backup-before`. The merge script for the
timeline (engine `chain` + worker `wchain` lines) was a scratch tool, not kept in the repository.
