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

Verification: after the work, `oot-saved` and `oot-saved-walk` against the baseline and its diagnostics (no switch-off
controls), one `oot` full-route run, one `oot-saved --faults` run (white-flash count); every sheet read, report.md's
anomalies and route checks. `cargo test --release -p graphics`. Numbers: FPS mean / 5 % low (standing, walking, route),
replay busy ms and each targeted stage's ms, GPU ms a frame, peak memory, against the baseline and 59.
