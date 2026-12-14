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

## Step 2 as built

`vk/pipe.rs`: a graphics key with a static vertex input, blend state or clip range is written as record
tag 2 (the key, both hashes, the range), preceded once a session by the layout (tag 3) and blend state
(tag 4) records it names. Both hashes are FNV-1a over the state's fields, the same in every process.
`read_key_file` records the states, and the prewarm builds every key whose states it holds
(`key_buildable`). Old records, and every record on a driver with dynamic state, keep their bytes, and
the crash list keeps its form. An iPad builds at most the latest 1,024 keys (no private-memory figure
there). Shader variants come back through the existing recipes (`shader-variants.tsv`).

This helps every launch after the one that recorded a pipeline. The first launch of a fresh install
still makes each pipeline at its first draw.

Host: `cargo test --release -p graphics` 424 passed, 9 ignored (GPU tests). Odyssey relinked from this
branch and signed by `nxrs-build --sign` (team 68UXRFWBF2); the previous Payload is kept in
`build/play/odyssey-speed/previous/`.

## Device results (A14 iPad, 2026-12-13, 21:15 to 21:55)

Runs in `build/play/odyssey-speed/`, each the Continue route from a copy of the gameplay save.

| Run | Build and settings | Frames over 0.5 s, total | Pipeline time at draws | Still view 65-95 s: median / p95 / p99 ms | Moving 100-120 s |
|---|---|---|---|---|---|
| run8 (baseline) | `0e677bd` | 21.6 s (largest 14.0) | 19.0 s | 30.2 / 32.6 / 35.6 | 25.0 / 30.4 / 38.7 |
| slot1 | `0e677bd` | 23.2 s (14.3) | 20.5 s | 30.5 / 32.9 / 35.0 | 25.1 / 30.3 / 37.6 |
| fix1 | prewarm build, first launch (records the states) | 22.1 s (14.5) | 19.2 s | 30.2 / 32.4 / 34.1 | 25.0 / 30.3 / 32.0 |
| fix2 | the same, next launch | 5.3 s (2.5) | 0.5 s | 30.9 / 33.3 / 35.4 | 24.4 / 26.5 / 27.8 |
| final3 | the same pipeline code, `NXGFX_KICK_AT=25` (the branch's default) | 6.9 s (2.4) | 0 | 30.2 / 32.2 / 33.5 | (95 s run) |

- Prewarm: 427 pipelines in 10 to 11 s on four threads during the boot, none skipped for a missing
  shader, no Metal compile failure, 0 draws skipped. The 571 other records are older runs' without states.
- The largest frame left (2.4 to 2.8 s, the scene's load) is 2.0 to 2.3 s of texture uploads.
- Pictures (`sheet.png` of fix2, final1, final3) show the same Cap Kingdom scene as the baseline.
- Audio underruns 4 to 6 in every run, before and after.

**Frame chain** (slot1, `NXGFX_CHAIN_TRACE`, one still frame of 31.1 ms): hand-over to the replay
thread; pool sync and preparation 1.5 ms; translation up to the quarter cut 5.5 ms (the cut falls 69 %
into the stream); `vkQueueSubmit2` 2.6 ms (MoltenVK encodes there); GPU 9.5 + 8.8 ms; the game woken and
the next hand-over 1.6 ms. The GPU alone is 18 ms (105 passes, 101 of them small, the game's own), so 60
is out of reach at docked 1600x900 without less GPU work.

**Tried for the frame time, none kept:**

| Attempt | Result |
|---|---|
| Cut after 5 % of the draws, by env (kick5) | still view 28.3 / 30.6 ms; no fault in that run |
| Cuts at 5 % and 25 % (final1) | 28.5 / 30.6, no better than one early cut; `MTLCounterSampleBuffer` allocation failed 7 times |
| 5 % as the default for long streams (final2) | **device lost**, GPU timeout, presents stopped at frame 9 (details below) |
| MoltenVK prefill (`MVK_CONFIG_PREFILL_METAL_COMMAND_BUFFERS=1`) | black picture (its 53 fps is not a result) |

The lost device is not explained, and it holds the merge.

- `final2/frames.csv` ends at frame 9 and the writer flushes every 250 ms, while the console runs on past
  12 s: presents stopped at about 9.5 s. So the work that hung was submitted then, during the prewarm
  (it ended at 11.07 s), not after it as first written here.
- The frames up to 9 drew one draw each. A stream of under 64 draws is never cut, so the early cut most
  likely played no part (streams between presents are not counted in the log).
- The prewarm is therefore not excluded. Every prewarmed launch compiles during this stretch; fix2,
  kick5, final1 and final3 did so without a loss.

The early cut stays out. It is worth about 2 ms and can be looked at once the loss is understood.

The pipeline key file of this build is in `Library/Caches/nxrs` (the launch has no Apple title paths),
which iOS may purge; a purge costs one launch with the old stalls.

At the end of the slot the iPad was given back the previous build (`0e677bd`): the corrected build could
not be installed in the time left. The configured output is relinked from the branch's last commit.

## The lost device, reproduced (second slot, 22:28 to 23:10)

| Condition | Launches | Devices lost |
|---|---|---|
| Prewarm built beside the drawing frames (fix2, kick5, final1, final2, final3, rel-later1, trials 1 to 4) | 10 | 3 (final2, rel-later1, trial 4) |
| Same binary (`A7471973`), nothing prewarmed (`NXGFX_PREWARM_MAX=0` trials 10 to 17, rel-first, handheld) | 10 | 0 |
| Prewarm built before the first frame (`A932AEF5`: blk-later1 to 3, trials 18 to 30) | 16 | 0 |

- All three losses are alike: `kIOGPUCommandBufferCallbackErrorTimeout` on the graphics queue, exit 72,
  presents stopping just after the first one-second pause of the boot (frames 9, 10 and 29), while the
  prewarm's four threads were still compiling.
- No fault report exists on the device for it (`systemCrashLogs` has no GPU event), and MoltenVK's debug
  mode (trial 4) adds no encoder status.
- The correction: on MoltenVK the prewarm is built before the game's first frame (`os/src/nvn/mod.rs`).
  Which part of the driver fails under concurrent compilation is not known.
- Its cost: with a recorded key file the first frame comes about 9.5 s later (13.8 to 14.7 s against
  4.5 s), and it grows with the file, up to the 1,024 cap.

## Final build (`A932AEF5`, commit `58529a3`)

| Launch | Frames over 0.5 s, total (largest) | Pipeline time at draws | Still view median / p95 / p99 ms | First frame |
|---|---|---|---|---|
| blk-first (empty key cache) | 23.8 s (16.3) | 20.2 s | 30.2 / 32.4 / 34.1 | 4.5 s |
| blk-later1 | 5.3 s (2.3) | 0.05 s | 29.5 / 32.3 / 35.3 | 14.0 s |
| blk-later2 | 4.8 s (2.5) | 0 | 29.2 / 32.3 / 50.0 | 13.8 s |
| blk-later3 | 4.9 s (2.6) | 0 | 29.8 / 32.7 / 37.2 | 14.7 s |

0 draws skipped, audio underruns 2 to 4, sheets read.

Handheld (`NXOS_OPMODE=0`, measurement only, one run, still view 72 to 95 s): 29.2 / 31.7 / 32.5 ms,
GPU 16.2 ms, against docked 30.1 / 32.2 / 33.6 and 18.0 ms. Handheld does not bring 60 near.
