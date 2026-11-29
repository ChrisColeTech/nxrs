# MEM4 — what kid-with-sword-remake did about memory, and what of it applies to nxrs

Owner: one delegated agent. Lead: main session. Opened 2026-11-29, worktree `D:\Projects\RecompLauncherEngine-MEM4`,
branch `MEM4` (base `eef2eed`: MEM3 merged, the device block back at 256 MB, `27f90a2`). Protocol
`docs/31-DELEGATION-PROTOCOL.md`. Titles: Ocarina of Time (GPU 1), Mario Kart World (GPU 0). ~5 h.

## Plan (written first)

1. Read `D:\Projects\kid-with-sword-remake` as data (clone of github.com/cheemu21/kid-with-sword-remake; nothing
   run): what it is, its memory fixes (commits, `docs/reference/memory.md`, code), with `file:line` and commits.
2. Map each technique onto nxrs: have it / applies to our remaining memory (driver pipeline heap ~3 GB, covered
   render targets 1-2 GB on the walk, mirror pools 2.2 GB, process heap 1.2 GB) / expected saving.
3. Patch what applies, in source; no eviction that breaks pictures, no stand-ins, no skipped work.
4. Unit tests; then one verified run per change: `oot-saved` (steady memory, standing FPS, the window right after
   the house load), the full `oot` only for a change aimed at the burst or the walk; `mkw-still`. Games alone where
   possible. FPS at or above OoT standing 59.3 / 54.5, MKW ~58 mean.

Expected files: `src/graphics/src/nvn/pool.rs`, `nvn/tex.rs`, `vk/gmem.rs`, `vk/mem.rs`, `docs/env_switches.tsv`,
this document.

## Log

### 1. What kid-with-sword-remake is

A fork of **nxnative** (seedds/nxnative), the native-recompilation host nxrs's design follows, packaged as an iPhone
/ Mac app for *The Legend of Zelda: Ocarina of Time* (Switch 2 Edition, `0400486024DEC000`): the game's own ARM code
runs natively, NVN is implemented on Metal 4 (`README.md:1-40`; `AGENTS.md`). 2,857 commits, most of them
nxnative's, merged in with the fork's own (`L8`..`L10`). Its memory knowledge is `docs/reference/memory.md` (Symptom /
Cause / Fix / Found-on entries) plus `docs/reference/rendering.md`. Its own L9 memory commit is `f8a97f97`
("gfx/nvn: L9.1-L9.7 memory ... for iPhone"); the pool-table rule it carries is `37805ad2` (cherry-picked from
nxnative `3dd1f7a6` + `9143b6ff`).

### 2. Its memory techniques mapped onto nxrs

| technique (where) | have it? | applies to our remaining memory? | expected |
|---|---|---|---|
| **Only pools the game was given an address in go into the raw pool table** (`memory.md:760-765` "Memory pools nothing gave an address to stay out of the raw pool table"; `dm/gfx/nvn/hle_nvn.c:358-366` `pool_mark_addressed` / `nvnMemoryPoolGetBufferAddress`, `:759-768` `tex_bytes_elsewhere` / `nvnTextureGetTextureAddress`, `:4026` `nvnBufferInitialize`, `:4622-4623` MapVirtual; `dm/gfx/nvn/nvn_mtl.m:1519` `mtl_pool_addressed`) | **No.** OOT-FIX's `gmem::back_all` gives *every* pool a buffer (granule pools bound where committed) so the table lists it | **Yes: the 2.2 GB of mirror pools.** Texture-only pools need no device copy: textures upload from guest memory | the share of pool + pool granule memory in pools no address was given out in (measured below) |
| shader-code pools' own address does not admit them (`memory.md:736-742`, `hle_nvn.c:360-366`; `9143b6ff` in `37805ad2`) | No | yes, part of the row above | OoT: 223 pools, 317 MB on nxnative |
| a block-linear `CPU_NO_ACCESS` texture's address does not admit its pool (`memory.md:744-750`, `37805ad2`) | No | yes, part of the row above (OoT's 305 MB render-target pool) | up to ~300 MB |
| shaders mark the texture IDs they read through a pool (`memory.md:767-776`, `dmsh_reflect.py pool_arrays`, `DMSH_POOL_HEAD`) and only marked ones are made | No (OOT-MEM2: "needs GPU-side use feedback") | would apply to the house burst's ~6,200 textures (nxnative: OoT reads ~300 of 33,000 IDs) **but** a first read gets the dummy until the next submission: a stand-in, which this wave may not show. Not taken; follow-up design item | GBs, if a no-stand-in variant exists |
| render targets drawn over and unused 3 s are released (`rendering.md:580-587` `own_alias_dead_locked`) | No (OOT-MEM's retire attempt went black) | the walk's covered targets (1-2 GB), **but** its "unused" includes the pool-read bitmap above; without that, a pool-indexed read cannot be seen and the picture breaks (OOT-MEM). Follow-up, after the bitmap | 1-2 GB |
| render targets in recycled placement heaps (`rendering.md:564-570` `rh_heap`) | partly (OOT-MEM's alias of same-shape overlaps) | churn, not steady memory ("the live total stayed bounded") | none for steady memory |
| upload staging bounded per batch, retired at upload completion (`memory.md:579-585`); idle staging trimmed (`:587-593`) | **Yes** (MEM3 change 1: shared spares, freed at completion) | done | - |
| per-frame arena blocks follow the bytes, not the submissions (`memory.md:620-626`) | **Yes** (MEM3: scratch and descriptor chunks to shared spares) | done | - |
| pool tables / readback buffers reused (`memory.md:679-685`) | Yes (OOT-DESC write-back buffer recycling, snapshot recycling) | - | - |
| pipeline archive mapped, not read (`memory.md:644-650`) / shader libraries borrowed, not copied (`:660-669`, L9.1 in `f8a97f97`) | n/a: Metal-specific; our pipeline cache data is dropped after `vkCreatePipelineCache` (MEM3 §3: the driver keeps ~100 MB) | no | - |
| smaller startup prewarm list (L9.3 in `f8a97f97`: 65,517 -> 31,846 rows, 2.5 GB before play) | our prewarm: 1,225 of 1,665 pipelines, +511 MB | the driver's pipeline heap (~3 GB, ~0.4 MB a pipeline) grows with pipelines made; a shorter list trades memory for first-use hitches. Not taken (the owner's FPS bar) | ~0.5 GB at most |
| guest memory in files, memory-pressure trims, zero-buffer banding, recycled-heap headroom cap, idle texture eviction (`memory.md:695-733, 752-758, 794-808`) | n/a: iOS jetsam / Metal heaps; idle eviction makes stand-ins | no | - |

### 3. The change (`ea19e2a`, plus this doc): addressed pools only in the raw pool table

- `vk/gmem.rs`: `ADDRESSED` (sorted, merged guest ranges; `add_range`, `meets`), `addressed(a, n)` (moves
  `POOL_GEN` so the next table walks again), and `bindings`' backing loop gives a buffer only to pools that meet an
  addressed range (physical pools always, as virtual pools map onto them). A log line counts the pools left out.
  `NXGFX_GMEM_ADDRESSED=0` lists every pool as before.
- `nvn/pool.rs`: `nvnMemoryPoolGetBufferAddress` marks the pool (not a shader-code pool's own address);
  `nvnBufferInitialize` marks the buffer's pool. `nvn/tex.rs`: `nvnTextureGetTextureAddress` marks the texture's range
  unless `texels_elsewhere` (block-linear, not a buffer texture, CPU_NO_ACCESS pool).
- Why it is safe: a pointer a shader loads from memory is one the game built from an address NVN gave it; a pool no
  getter named holds only what is read through texture descriptors (textures upload from guest memory) or through
  bindings, which still give their pools buffers as before. OOT-FIX's case (light-probe data read through pointers in
  a storage buffer; a too-bright picture under a pale veil without it) is in an addressed pool: the pictures below are
  right.
- Tests: `addressed_tests::addressed_ranges_merge_and_pools_meet_them_by_overlap`,
  `texels_elsewhere_tests::only_block_linear_gpu_only_textures_are_elsewhere`; `cargo test --release -p graphics`
  377 passed, 8 ignored.

### 4. Runs (all alone, census off: its lines cost frames; GPU 1 OoT, GPU 0 MKW)

| run (`build/play/`) | build | window memory | peak | pools in the memory line (~105 s) | FPS window mean / 5 % low | post-load [55, 80] s frame mean / p95 | standing [80, 155] mean / p95 |
|---|---|---|---|---|---|---|---|
| `20261129-150351-m4-base2-saved` | base `eef2eed` | 22,307 -> 22,614 MB | 25,230 | pool granule 1,371 + pool 855 MB | 59.1 / 54.5 | 23.13 / 33.15 ms | 16.90 / 19.92 ms |
| `20261129-150956-m4-v1-saved` | `ea19e2a` | **21,446 -> 21,484 MB** | **24,894** | pool granule **773** + pool **727** MB | 58.9 / 54.0 | 23.52 / 33.30 ms | 16.98 / 20.44 ms |
| `20261129-151429-m4-v1-mkwstill` | `ea19e2a` | 17,123 -> 17,126 MB | 17,187 | (MKW: every pool addressed; none left out) | 57.5 / 54.4 | - | - |

The first base run, `20261129-145941-m4-base-saved`, had the census on (55.4 / 28.6 from its 400 ms lines): not
comparable; taken again without it. OoT leaves 227 pools (1,290 MB of pool space) out of the table; device memory
for pools fell 726 MB and private bytes ~0.9-1.1 GB in the window, 340 MB at the peak (the house load). The walk
([160, 236] s) took another path in each run (Link at the door vs. at the shelves), so its frame times are not
compared. Sheets read: both OoT runs (3 each: title, Load list, the black load, the house standing, the walk) and
MKW's 2: pictures right, the house's exposure normal (no veil). Anomaly tables: the same kinds and counts; routes on.
