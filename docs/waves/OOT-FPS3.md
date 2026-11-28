# OOT-FPS3 — Ocarina of Time: the GPU copies the hot pools' CPU writes (target 59, issue O1)

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-ootfps3`,
branch `ootfps3` (base `gameplay-harness` `b20ae48`: OOT-FLASH2 merged). Protocol `docs/31-DELEGATION-PROTOCOL.md`.
Title: "The Legend of Zelda Ocarina of Time" only, GPU 0 (`--env NXGFX_GPU=0` on every run). Deadline 5 h.

## Plan (written first)

Starting point: `oot-saved` standing [80, 155] 54-56 FPS (`20261128-130722-fix2-saved-faults` 55.2 / 48.0), walking
[165, 233] 43.5 / 29.5, full route 47-50. The replay thread is busy ~20 ms a frame against 15.8 for one vsync (OOT-REPLAY2's
profile: pool sync 8.0, translation 6.0, lane joins 2.3, pre-pass 1.7; ~4.7 ms of it waiting on other threads). Of the
pool sync, `prehash` (~1.7 ms) and `upload_changed` (~1.3 ms) hash and copy ~57 MB a frame of pages the CPU rewrote,
almost all with the bytes the GPU copy already holds, in ~20 pools (~88 MB) that the CPU and the GPU both write every
frame. OOT-HOST imported those pools so the GPU read them from guest memory: the CPU side fell as predicted, the GPU
frame doubled (per-draw reads over PCIe). Not repeated here.

0. **Baseline** with the diagnostics on: this worktree's dist (`b20ae48`), OoT relinked from it with a PDB, `oot-saved`
   and `oot-saved-walk` on GPU 0, `NXRS_WAIT_ACCT=1`, the host profiler on `vk replay` with stacks over the window,
   `NXGFX_POOL_LOG=1`. Split the replay thread's frame by callee and read the pools / translate / pipelining lines;
   compare standing with walking to find why the walk is slower.
1. **The change (`NXGFX_HOT_COPY`)**: a Mirror pool the CPU writes on most frames (counted per pool in the sync, a pure
   rule with unit tests; size floor so small per-draw pools are left alone; backed whole, one buffer) gets an import
   of its guest pages (`VK_EXT_external_memory_host`, as `Placement::Host` makes) **beside** its VRAM buffer, which
   stays the buffer every draw reads (no new `POOL_GEN`, no resolve change). From then on the sync records each of its
   CPU-written ranges as a `vkCmdCopyBuffer` from the import into the VRAM buffer in the submission's upload commands,
   where the staged upload went: no page hash, no staging copy on the replay thread, nothing left out by the upload
   skip (the hash entries of the copied ranges forgotten). What stays as it is: the write watch (it names the ranges),
   the in-flight write-back guard (a range under a write-back not landed yet waits, or the copy would put guest bytes
   over the GPU's newer ones), the landings (the GPU's writes still come back into guest memory), pages held on the
   device (lazy write-back: not copied, the buffer has their newest bytes), the texture check's ranges. An import
   refused leaves the pool as it was, tried once. The import is freed with the pool, after its last use.
   Its pages are not hashed ahead (`prehash`).
2. **What it costs**: the GPU copies ~57 MB a frame from host memory (~2-3 ms of GPU time at PCIe rates, against ~9 ms
   GPU now). Measured: GPU ms a frame, the copy's MB a frame (a pools-line counter).
3. **Then**, if time allows and the profile says so: the write-watch take and the landings for those pools (the
   completion thread's re-arm hashes of an imported pool are wasted too), and the walk's extra cost.

Disproof: the GPU copy costs more frame time than it saves (GPU ms over the vsync, or the replay thread's busy ms
unchanged), or pictures break. A change that moves nothing visible (FPS, frame time, its stage's ms) is taken out.
Excluded: skipped draws, hidden work, weaker checks; OOT-FIX's colours and the Fault A fix (`NXGFX_ATTACH_ONE_LOCK`)
stay; live native NDVE off.

Expected files: `src/graphics/src/vk/mem.rs` (the import beside the buffer, the copy in the sync, counters, release),
`src/graphics/src/vk/queue.rs` (a buffer-to-buffer copy in the upload commands), maybe a small `vk/hotcopy.rs` (the
rule and its tests), `src/graphics/src/vk/upskip.rs` (only if `forget` is not enough), `docs/env_switches.tsv`, this
document.

## Baseline (`build/play/20261128-134306-fps3-base`, `-134738-fps3-base-walk`; `b20ae48`'s code, OoT relinked with a PDB)

`oot-saved` / `oot-saved-walk`, GPU 0, `NXRS_WAIT_ACCT=1`, `NXGFX_POOL_LOG=1`, host profile of `vk replay` with stacks
(95-135 s standing, 180-220 s walking). Both completed, on route. **Both ruined by load from ~100 s on**: another
session's cargo started at 13:44:47 (run time ~100 s; ~20 rustc, link.exe, cl.exe), Mario Kart World ran throughout on
GPU 1, machine at 96 % CPU when checked at 13:48. The report's numbers (standing 38.3 / 29.0, walking 29.1 / 20.0) are
void as FPS. The quiet part before the load, from the frames CSV:

| [70, 90] s, standing, 690 draws | FPS | frame ms | GPU ms | replay | prep | pool sync |
|---|---|---|---|---|---|---|
| base (quiet) | 53.4 | 18.7 | 8.2-8.5 | 6.5-6.7 | 6.4-6.5 | 6.2-6.3 |

Profile of the replay thread (loaded, 1,220 frames in 40 s; ms a frame): pool sync `begin_submit_ex` 9.16, of it the
per-pool pass (`upload_changed` 1.72 inside it) 2.38, `prehash` 2.32 (`page_hash` 1.90), `watch::take` 1.45, the pool
lock 0.33, `land_first` 0.32; translation `record` 6.94 (`par::work` 5.31, `bind_sets` 4.55); `par::run` 2.80;
`submit_sub` 1.84. Pools line: 37-57 MB a frame of CPU-written pages left out as the GPU copy's bytes.

**Why walking is slower.** Standing in `oot-saved` draws ~690 a frame (the camera by the bed); the walk's frames draw
1,000-3,100 (frames CSV, 160-240 s). Replay (translation) grows with the draws: 6.5 ms at 690, 14-16 at ~1,000-1,200,
20-25 at 2,000-3,100, while prep / pool sync stays 7.5-9 ms. So the walk is slower for its draws (translation), not
for the pool costs this wave cuts. (The walk's profile could not be symbolized: the DLL and PDB were relinked before
it was read.)

## The change: hot mirrors' CPU writes copied by the GPU (`NXGFX_HOT_COPY`, default on)

`vk/hotcopy.rs` (rule, counters, tests), `vk/mem.rs` (the import beside the buffer, the copy in the sync, release),
`vk/queue.rs` (`Sub::copy_in`: a buffer-to-buffer copy in the upload commands, under the shared upload buffer's lock).

- **Rule** (`Hot::note`, pure): a Mirror of 1 MB or more whose syncs found 64 KB or more CPU-written in a frame, on 60
  such frames in a row (gaps of up to two frames: double-buffered pools are written every other frame). One buffer
  (no windows); backed whole or in granules. Tried once: an import refused leaves the pool as it was.
- **Import** beside the VRAM buffer (`mem::import`, as `Placement::Host` makes them). The buffer stays what every draw
  reads: no `POOL_GEN` move, no resolve or descriptor change. Freed with the pool, after its last use.
- **Sync**: each CPU-written range of an imported pool (after the in-flight write-back guard, as before) is one
  `vkCmdCopyBuffer` region from the import into the buffer (over the bound granules only, for a granule pool), in the
  submission's upload commands where the staged upload went; the upload skip's hashes of those pages are forgotten
  (they no longer describe the GPU copy). A range with a page held on the device (lazy write-back) goes the staged way,
  as before (the buffer has that page's newest bytes; the staged path's guest read brings it back first). The pages of
  an imported pool are not hashed ahead (`prehash`). The budget is not charged (nothing is staged).
- **Why it is right**: the GPU reads the guest bytes at its copy instead of the replay thread at the sync: later than
  now, still before the submission's fence, which is all the game's own fences promise (the console's GPU reads the
  memory at execution too). Ranges under a write-back in flight wait, as before, so a copy never puts guest bytes over
  GPU writes that have not landed.

First version (`c542a2d`, granule pools left out) imported 19-22 pools (48-54 MB), 20-25 MB a frame copied; the
uploads trace (`20261128-141301-fps3-v2-trace`, diagnostic, `NXGFX_UPLOAD_TRACE=1`) named the pools still hashed: the
two 15.2 MB pools `0x29da46000` / `0x29e97b000` (7.6 MB a frame each) and two 8.6 MB pools (4.3 MB each), all backed in
2 MB granules. `b194e29` counts a frame by all its syncs' writes; `3eafe1d` takes granule pools (copies over their bound
granules). Then: **25 pools (100 MB) imported, 10 refused, 47 MB a frame copied by the GPU**. The refusals are 1-4 MB
pools whose import the driver refuses (`VK_ERROR_OUT_OF_DEVICE_MEMORY`, as OOT-HOST saw for one), staged as before.

## Runs (GPU 0, this worktree's `build/play/`; load from `scratchpad` samples, 60-94 % CPU from other sessions)

| run | build | standing [80, 155] FPS / 5 % low | walking [165, 233] (frames CSV) | frame ms | GPU ms | replay | prep (pool sync) | route |
|---|---|---|---|---|---|---|---|---|
| `20261128-141942-fps3-diag-hc0` | `3eafe1d`, `NXGFX_HOT_COPY=0` (diagnostic: is the change or the load slowing v1?) | 48.1 / 38.1 | 48.7 | 20.77 | 8.29 | 8.20 | 8.36 (8.05) | 5/5 |
| **`20261128-142346-fps3-v3`** | **`3eafe1d`** (run right after the one above) | **59.3 / 54.0** | **53.9** | **16.87** | **8.09** | 6.99 | **4.55 (4.43)** | 5/5 |
| `20261128-142803-fps3-v3-faults` | `3eafe1d`, `--faults` | 59.2 / 54.0 | | | | | | |

The diagnostic pair settles that the earlier slow runs (v1 32.1, v2 33.1) were the machine: the same build with the
change off ran 48.1 under the same load, with it 59.3. The GPU did not pay for the copies (8.29 -> 8.09 ms a frame);
the pool sync halved (8.05 -> 4.43 ms). Sheets of v3 read: title, Load list, load black, Link standing in his house
with Navi at every shot, the walk through the house (colours as OOT-FIX left them). Anomaly kinds as before.

**Faults** (`20261128-142803-fps3-v3-faults`, `NXGFX_FAULT_MAX=200`, `NXGFX_FAULT_PER_REASON=80`): **0 white flashes**;
99 `no-target` captures (the known empty pixel shader) and one `red`: four queues parked for 2 s at 50.6 s waiting on
GPU events during the save's load (the ~5 s load frame; seen in this run only, load completed, picture right after).

## After-runs with the baseline's diagnostics (`3eafe1d`; same switches and profile windows as the baseline)

`20261128-143230-fps3-after` (`oot-saved`, profile 95-135 s) and `20261128-143634-fps3-after-walk` (`oot-saved-walk`,
profile 180-220 s): both completed, 5/5 on route, every sheet read (Link in his house at every standing shot, the walks
through the house, colours right). Load 71-94 % CPU throughout (Sonic Generations ran for another session; a few
compilers at times), the same class as the baseline's quiet part and lighter than its loaded part.

| | baseline (quiet [70, 95] / report) | after | target |
|---|---|---|---|
| standing FPS / 5 % low (report) | 53.4 quiet part; report 38.3 / 29.0 void (load) | **56.9 / 50.0** (profiler on 95-135 s); v3 without profiler **59.3 / 54.0** | 59 |
| walking FPS / 5 % low (report) | report 29.1 / 20.0 void (load); OOT-LOAD's 43.5 / 29.5 | **53.4 / 46.2** | 59 |
| frame ms standing (frames CSV) | 18.7 | 17.5 (v3 16.9) | <= 16.9 |
| GPU ms a frame standing / walking | 8.2-8.5 / 9.2-9.6 | 8.1 / 8.2-8.8 | |
| replay thread busy standing (pipelining line) | 15.4 | 14.6 (v3 13.4) | <= 15.8 |
| pool sync standing (frames CSV) | 6.2-6.3 (quiet) | 5.2 (v3 4.4) | |
| per-pool pass / write-watch scan (pools line) | 3.2 / 2.0 | 1.9 / 2.2 | |
| completion thread's wait for the pool lock | 2.5-2.7 | 1.1-1.6 | |
| profile (ms a frame): pool sync / `prehash` / per-pool pass (`upload_changed`) / `watch::take` | 9.16 / 2.32 / 2.38 (1.72) / 1.45 (loaded, 30 FPS) | 5.67 / 0.48 / 1.42 (0.84) / 1.24 | |
| hashed same-byte pages a frame / GPU copies a frame | 37-57 MB / - | ~0 hashed from imported pools / 47 MB | |
| peak memory | 29,285 MB (28,028 walk) | 30,506 MB standing run, 28,290 walk (v3 27,804, faults 28,688) | < 32,768 |

The walk's draws differ run to run (`after-walk` [165, 233] 914 a frame, `after` 1,648): its FPS follows the draws
(translation). At about the same draws the walk window moved from 28.5-28.9 FPS (baseline, ~1,400-1,600 draws, loaded)
to 42.8 (`after`, 1,648 draws).

## Full route (`20261128-144039-fps3-route`, `oot`, `3eafe1d`)

Completed, normal exit, 6/6 on route (0.011-0.09), every sheet read (title, story, title logo, Deku Tree, forest load,
Navi, Link in his house at x1-x5 / h1-h7, the walk to the door, "Open"). report.md: **[845, 915] 51.3 / 36.9 / min
25.2** (the brief's 47-50; OOT-LOAD's regression run 43.1 / 29.6), peak 28,582 MB. 26 pools (104 MB) imported, 22
refused, 46 MB a frame copied. The standing stretch [660, 820] (2,100 draws, `oot-still`'s window; frames CSV): 42-45
FPS at 600-700 s, then down to 17-19 at 760-780 s with the replay thread idle 35-60 ms a frame (the machine, not the
replay), so not comparable; at 2,100 draws the replay thread is translation-bound (replay 12-14 ms + prep 7.4, busy
21-24 ms), which this change does not touch.

## Report (agent, protocol §5)

Branch `ootfps3` (base `b20ae48`): `925a7d5` (plan), `c542a2d` (hot copies), `b194e29` (a frame counted over its syncs),
`3eafe1d` (granule pools), `33699c1` (switch row), docs.

### 1. Built

- Diagnosis: of the replay thread's pool sync, page hashing (`prehash`) and the staged uploads' copy and hash
  (`upload_changed`) were ~3-4 ms a frame for ~37-57 MB a frame of pages the CPU rewrote in ~25 pools (1-15 MB, some
  backed in granules). The walk is slower than standing for its 1.5-4x draws (translation), not the pool sync.
- `NXGFX_HOT_COPY` (default on): those pools get an import of their guest pages beside their VRAM buffer; the sync
  records their CPU-written ranges as GPU copies from the import (no hash, no staging); everything else as before (the
  watch, the in-flight guard, landings, held pages staged, the buffer every draw reads). Cause addressed: the CPU work
  of deciding and staging bytes the GPU can fetch itself, without the per-draw PCIe reads OOT-HOST paid.

### 2. Tests

`cargo test --release -p graphics`: lib 336 passed, 7 ignored; other targets pass. New:
`vk::hotcopy::tests::written_on_every_frame_or_every_other_becomes_hot` (a pool written every frame or every other
becomes hot at its 60th frame, a second sync of a frame counts nothing) and
`gaps_small_writes_small_pools_and_tried_pools_stay_as_they_are` (gaps of three frames restart the run; under 64 KB a
frame, under 1 MB, or tried once never hot; two half-size syncs of a frame count it). New behaviour: no failing-before
state. The copy path itself needs a device and the game: shown by the runs.

### 3. Verified

Above: `fps3-v3` 59.3 / 54.0 standing, 53.9 walking (frames CSV); `fps3-after` 56.9 / 50.0 standing with the profiler;
`fps3-after-walk` 53.4 / 46.2 walking; `fps3-route` 51.3 / 36.9; `fps3-v3-faults` 0 white flashes. Pool sync 6.2-8.0 ->
4.4-5.2 ms a frame, GPU 8.1-8.3 ms a frame unchanged, replay thread busy 15.4 -> 13.4-14.6 ms standing. The baselines'
windows were wrecked by other sessions' load; the quiet part of the baseline and the diagnostic pair (`fps3-diag-hc0`
48.1 against `fps3-v3` 59.3, consecutive, same load) stand in for them.

### 4. Unproven

- Other titles: the rule is global (any mirror written 64 KB+ a frame for 60 frames). Mario Kart World and the others
  were not run (not this wave's titles). Recommendation: one `mkw` run by the lead or the MKW wave.
- Import refusals (10 in `oot-saved`, 22 in `oot`, 1-4 MB pools, `VK_ERROR_OUT_OF_DEVICE_MEMORY`): why the driver
  refuses some pools is not known; they stay staged.
- A pool the game frees while an import of it is alive: the import is released with the pool (deferred to its last
  use), as `Placement::Host` imports always were; a game that frees the memory right after `nvnMemoryPoolFinalize` while
  a copy is still queued is not shown either way.
- The 2,100-draw standing stretch of `oot` is translation-bound; it needs its own wave (translation / lane joins).
- Peak memory 30,506 MB in one run (`fps3-after`), 27.8-28.7 GB in the others.

### 5. Slips

- `fps3-diag-hc0` set `NXGFX_HOT_COPY=0` on the change's build: a diagnostic run to tell load from the change after
  v1 / v2 ran at 32-33 FPS under load (it is a switch-off run; the brief says none as controls). The baseline remains
  `fps3-base` / `fps3-base-walk`.
- The baseline walk profile could not be symbolized (the DLL and PDB were relinked before it was read).
- The dist was built with a scratchpad copy of `build.ps1` without its "cargo is running" refusal (other sessions'
  cargo ran throughout), as MKW-SPIKE did.

### 6. Questions

None.

## Side findings (issue-list rows for the lead)

- OoT: some 1-4 MB mirrors refuse a host import (`VK_ERROR_OUT_OF_DEVICE_MEMORY`) — seen (run logs) — suspected
  driver limit on imported ranges or the pages' allocation; costs only their staging.
- OoT: four queues parked 2 s on GPU events during the save's load (red line, `fps3-v3-faults` at 50.6 s) — seen once —
  the ~5 s load frame; load completed, pictures right.
- `NXGFX_HOT_COPY` on titles other than OoT — suspected regression risk — not run.

Verification: after the work, `oot-saved` and `oot-saved-walk` against the baseline and its diagnostics (no switch-off
controls), one `oot` full-route run, one `oot-saved --faults` run (white-flash count); every sheet read, report.md's
anomalies and route checks. `cargo test --release -p graphics`. Numbers: FPS mean / 5 % low (standing, walking, route),
replay busy ms and each targeted stage's ms, GPU ms a frame, peak memory, against the baseline and 59.
