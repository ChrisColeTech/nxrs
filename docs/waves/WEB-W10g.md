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
