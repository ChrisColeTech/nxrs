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

(filled in as the wave goes)
