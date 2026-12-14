# ODYSSEY-SPEED: Odyssey frame rate and first-use stalls on the A14 iPad, base f92c1e6

Goal (ledger SMO2): Cap Kingdom gameplay from 29.1 / 32.5 ms (median / p95) toward 16.7 ms, and the
pipeline stalls (20.7 s and 6.6 s in the opening) removed or shortened, by a source correction shown on
the device. Title: Odyssey (`com.nxrs.t0100000000010000`) only.

## The split, from IOS-A64-CONFIRM's logs (before any change)

Evidence: `nxrs/build/play/ios-a64-confirm/device-phase/run8` (`frames.csv`, `console.log`), gameplay
from the save master, game 45 to 100 s.

| Part, per frame | ms | Source |
|---|---|---|
| Frame interval, median | 29 to 31 | `frames.csv` |
| GPU (sum of the submissions' timestamps) | 17 to 18.5 | `gpu_ns` |
| Replay thread translating (`ReplayNs`) | 9.3 to 10.4 | `replay_ns` |
| Replay thread busy in all (with pool sync and submit) | about 15 | `pipelining` lines |
| Game's main thread CPU | about 14 (478 ms/s at 34 fps) | `threads` lines |
| Game's threads blocked in `nvnSyncWait` | 12 to 13 | `GPU time` lines |

Reading, not yet proven for this title: the chain NSMBU showed (IOS-IPA §8k): hand-over, replay
translation, GPU, the game woken by its fence, next hand-over. The GPU alone (17 to 18 ms) is past
16.7 ms, so 60 is not reachable by CPU overlap alone at docked 1600x900. A chain trace and a frame log
on this title decide what is changed.

Stalls: 424 graphics pipelines are made at their first draw in every process. No driver cache on iOS
and no prewarm (`the key file records neither` the vertex input nor the blend state MoltenVK bakes into
each pipeline). run8, a later process (Metal's own shader cache warm): 14.0 s, 2.6 s and 1.2 s frames,
19.0 s of pipeline creation. run3, the first: 20.7 s and 6.6 s frames, 56.6 s of creation.

## Plan

1. Device measurement run (no new build): Continue route with `NXGFX_CHAIN_TRACE` and `NXGFX_FRAME_LOG`
   in gameplay.
2. Prewarm on MoltenVK: the key file records the vertex input layout, blend state and clip range with a
   key, so the next process builds the recorded pipelines on background threads before their draws.
   Expected files: `src/graphics/src/vk/pipe.rs`, `src/graphics/src/lib.rs`, unit tests in `pipe.rs`,
   `docs/env_switches.tsv` if a switch is added. Desktop drivers with dynamic state keep the old records.
3. Frame time: only what step 1 shows. Candidates: translated segments handed to the GPU as they are
   ready (`vk/queue.rs`, `vk/exec.rs`); GPU passes the engine adds. A change that moves nothing is
   taken out.
4. Release tests of changed crates; device runs from the gameplay save, captures read, median / p95 /
   p99 and stall times against the table above.

Exclusions: no skipped draws, no early fence signal, no lowered resolution passed off as a fix.
