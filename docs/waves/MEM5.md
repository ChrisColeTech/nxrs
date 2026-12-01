# MEM5 — measure what MEM4 left: textures OoT's shaders really read, and the prewarm's share of the pipeline heap

Owner: one delegated agent. Lead: main session. Opened 2026-11-29, worktree `D:\Projects\RecompLauncherEngine-MEM5`,
branch `MEM5` (base `ce57ae1`: MEM4 merged). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Titles: Ocarina of Time
(GPU 1), Mario Kart World (GPU 0).

## Plan (written first)

1. **Pool reads, a diagnostic** (`NXGFX_POOL_READS=1`, off by default, no picture change): every module that reads the
   texture or image pool (set 6, bindings 0 and 2) gets, after each access chain into it, a store of 1 into a host-
   visible bitmap (one word per pool ID) through a baked buffer device address (`vk/poolreads.rs`). The memory line's
   period reads and clears it: IDs read in the period, IDs read since start, and how many of those IDs have an image,
   against images made. One `oot` run (house and walk: the numbers at the house and on the walk).
2. **Prewarm trim, one experiment**: the startup pipeline prewarm cut (its own switch), one `oot-saved` run: the
   process's private bytes after the prewarm and at the house, the driver's pipeline heap (census), and first-use
   hitches (pipelines made in frames, slow frames) with the window right after the load.
3. **Optional**: the render-target release that frees a target only when no pool slot can name it, if 1 shows it is
   worth it.

Baselines: MEM4's `oot-saved` (`20261129-150956-m4-v1-saved`: 58.9 / 54.0, window 21.4-21.5 GB) and the lead's
59.1 / 54.5. Expected files: `src/graphics/src/vk/poolreads.rs` (new), `vk/shader.rs`, `vk/perf.rs`, `vk/pipe.rs`,
`docs/env_switches.tsv`, this document.

## Log

### 1. Pool reads (`vk/poolreads.rs`, `NXGFX_POOL_READS=1`)

Built: `instrument` (a SPIR-V pass run after `remap` on modules that read the pool: Int64 and
PhysicalStorageBufferAddresses declared, PSB64 addressing, after each access chain into set 6 binding 0 or 2:
`bitmap[(id as u64) & (ids - 1)] = 1` through the baked address), the bitmap (262,144 words), and the period line.
A real OoT module marked this way passes `spirv-val --target-env vulkan1.3`. Tests:
`a_pool_access_is_marked_and_the_module_declares_what_the_mark_needs`, `a_module_without_pool_access_is_left_alone`,
`take_returns_the_set_ids_and_clears_them`, and the opt-in `mark_a_module_from_disk` (the spirv-val check).

Runs (`oot-saved`, GPU 1, alone):

- `20261129-154424-m5-reads-saved`: the bitmap in system memory (GpuToCpu): every pixel's store crossed PCIe, the
  house ran at 3.4 FPS (GPU 270 ms a frame) and too few memory lines came to count. Moved to ReBAR (CpuToGpu).
- **`20261129-155100-m5-reads2-saved`**: completed, every sheet read, pictures as without the marks (the marks only
  store). FPS 49.8 / 18.0 with the marked shaders (a diagnostic run; their pipelines compiled again). The counts, pool-
  indexed reads only (textures bound directly are made at their binding as before):

| period ending | where | IDs read in the period (with an image, MB) | read since the start (with an image, MB) | live images (MB) |
|---|---|---|---|---|
| 31 s, 44 s | title, Load list, black load | 0 | 0 | 98-111 (123-141) |
| 72.3 s | the house load just made 4,562 waiting textures | 44 (44, 198) | 44 (44, 198) | 6,129 (4,755) |
| 83-157 s (7 periods) | standing in the house | 16-74 (16-64, 99-371) | 45 -> **119** (45 -> 110, 203 -> 483) | 6,130 -> 6,209 (4,760 -> 5,015) |
| 173.5 s | walk begins | 129 (117, 841) | 223 (198, 1,167) | 6,635 (5,628) |
| 185-232 s (5 periods) | the walk | 178-305 (147-246, 1,254-1,837) | 472 -> **1,201** (317 -> 696, 1,577 -> 2,363) | 6,627 -> 6,637 (5,628 -> 6,496) |

So standing in the house the shaders read **~110 of ~6,200 images (~0.5 of ~5.0 GB)** through the pool; the walk
reads more as the camera turns: **~700 of ~6,630 images (1.9-2.4 of 6.0-6.5 GB) by its end**, still rising. Much
of what the walk adds is render targets (the per-period MB is large for the count).

What it implies for a real change: making only what the shaders read would hold ~0.5 GB of pool-indexed images in
the house instead of ~5 GB, and ~2.4 GB after the walk instead of ~6.5: **~3.5-4.5 GB**. But each newly read ID is
known only after the frame that read it, and the walk keeps reading new ones (130-300 a 10 s period): built as
nxnative did, each of those is a frame with the dummy texture. A version without it needs the images made before the
read, which the CPU cannot know for a pool-indexed read; candidates for a later design: keep everything made at the
load (as now) and release only IDs unread for a long time (the house's ~6,000), accepting a one-frame dummy on the
rare re-read, or no release at all. This is the owner's call (it trades a picture rule).

### 2. Prewarm trim, one experiment (`NXGFX_PREWARM_MAX=0`, no code change)

`20261129-155534-m5-noprewarm-saved` against MEM4's `20261129-150956-m4-v1-saved` (same engine code):

| | MEM4 (prewarm 1,225 of 1,665) | prewarm off |
|---|---|---|
| private at 5 s | 3,275 MB | 2,669 MB (-606) |
| private at 40 s (load) / 100 s (house) / 230 s (walk end) | 9,406 / 21,469 / 24,875 | 10,034 / 21,849 / 25,151 |
| pipelines made in frames [0, 30] / [55, 80] / [80, 155] s | 0 / 6 / 0 | 45 (60 ms) / 26 (34 ms) / 1 |
| frame mean / p95 after the load [55, 80] s | 23.52 / 33.30 ms | 24.01 / 33.40 ms |
| standing FPS [80, 155] mean / 5 % low | 58.9 / 54.0 | 55.7 / 20.9 |

The prewarm's +600 MB at start does not survive into play: by the house the run without it holds as much or more
(+380 MB here, of which part is the pipeline cache file, which the marked run of §1 grew from 401 to 532 MB: the
driver loads it whole). Only 72 pipelines were made in play by 155 s, so most of the 1,225 are not this route's; the
driver's pipeline heap at the house is not the prewarm's. And the run lost FPS (pipelines compiled in frames at boot
and the load). **Not worth taking**: no memory at the house, a cost in hitches.

### 3. Pop-in-free render-target release: not built

Its condition is that no pool slot can name the target. OOT-MEM's and MEM3's image census lines count the covered
targets "still in a pool slot": all of them (518 of 518 at the house, 883 of 883 after the walk). So a release by
that rule frees nothing in Ocarina of Time; the pool reads above say which of those slots are read, which is the
release §1's design would need.
