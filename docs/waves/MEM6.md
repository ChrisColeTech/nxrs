# MEM6 — release the pool-indexed images no shader reads (the owner's go-ahead after MEM5)

Owner: one delegated agent. Lead: main session. Opened 2026-11-29, worktree `D:\Projects\RecompLauncherEngine-MEM6`,
branch `MEM6` (base `eca1ddc`: MEM5 merged). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Titles: Ocarina of Time
(GPU 1), Mario Kart World (GPU 0).

The owner accepted a one-frame placeholder **on a re-read only** (an image released after a minute unread, read
again); never on a texture's first use after a load.

## Plan (written first)

1. **Cheap marks** (`vk/poolreads.rs`): the mark reads the bitmap word first and stores only when it is 0 (a selection
   construct after each pool access chain; blocks that hold an `OpLoopMerge` keep the plain store). Accepted only if
   OoT `oot-saved` standing FPS holds at 59.1 / 54.5, the window right after the load included.
2. **The release**: with the marks on, a pool-indexed image whose IDs no shader read for ~60 s is released (parked,
   its memory freed, its registration kept); a later read seen in the bitmap makes it again at the next submission.
   Images made at a load stay until they have been unread for the whole interval after it, so a first use after a
   load never finds a released image.
3. **Measure**: the full `oot` route with `--faults`: re-read placeholders counted (each logged), the frames shown,
   memory before / after; `oot-saved` standing FPS; `mkw-still`.

Housekeeping: OoT's pipeline cache (594 MB, MEM5's marked pipelines in it) backed up to the scratchpad and deleted;
the first run rebuilds it. Baseline: MEM4's `20261129-150956-m4-v1-saved` (58.9 / 54.0, window 21.4-21.5 GB) and the
lead's 59.1 / 54.5.

## Log
