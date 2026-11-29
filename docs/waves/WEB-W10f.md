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
