# MEM3 — Ocarina of Time's memory (O9), Mario Kart World's growth (M6)

Owner: one delegated agent. Lead: main session. Opened 2026-11-29 04:40, worktree
`D:\Projects\RecompLauncherEngine-MEM3`, branch `MEM3` (base `1d89abe`). Protocol `docs/31-DELEGATION-PROTOCOL.md`.
Titles: Ocarina of Time (GPU 1), Mario Kart World (GPU 0). Deadline ~8 h.

## Plan (written first)

1. **Why device-local memory is charged** (question 1): a standalone Vulkan probe (scratchpad, not in the repo) on
   this driver: each memory type, sizes 4 MB-1 GB, `VK_EXT_memory_priority`, `VK_EXT_pageable_device_local_memory`,
   dedicated image allocations, mapped vs unmapped ReBAR, 40 x 256 MB freed and made again.
2. **Baseline** with the census on (`NXGFX_MEM_CENSUS`): `oot` (full route, house peak) and `oot-saved`; peak and
   steady private bytes, the census and memory lines, FPS in the windows.
3. **Owners of the unplaced ~5.7 GB** (question 2): the census marks new large allocations between named steps of
   the back end (diagnostic only).
4. **Copies of the same bytes** (question 3): guest memory, mirror pools, staging, images; remove the copies no use
   needs.
5. **The peak** (question 4): the house's one-frame burst of ~6,200 textures; bound its transient (staging, decode)
   without deferring any texture past the draw that samples it.
6. **Freed memory** (question 5): ours, the allocator's, or the driver's.
7. **MKW (M6)**: census on `mkw-still`, where 17.7 -> 18.5 GB came from.

Expected files: `src/graphics/src/vk/census.rs`, `vk/mod.rs`, `vk/queue.rs`, `vk/image.rs`, `vk/mem.rs`,
`docs/env_switches.tsv`, this document.

## Log

### 1. Why device-local memory is charged (question 1): every byte of every VkDeviceMemory, whatever its kind

A standalone probe (scratchpad `vkprobe`, ash only; GPU 1, RTX 5090, driver 616.92) allocated device memory and read
`PrivateUsage` and the committed private regions (`VirtualQuery`) around each allocation:

| allocation | private bytes | regions |
|---|---|---|
| device-local only (type 1), 4 / 16 / 64 / 256 / 1024 MB | +5.9 / +16.0 / +64.1 / +256.5 / +1026 MB | the same, as committed private regions of **32 MB each** |
| the same, `VK_EXT_memory_priority` 0.0 or 1.0 | +256.5 MB | 8 x 32 MB |
| the same, `VK_EXT_pageable_device_local_memory` enabled, then priority 0 | +256.5 MB, +0 at the priority change | 8 x 32 MB |
| dedicated image allocation (8192x8192 RGBA8 sampled; a colour target) | +256.5 MB each | 8 x 32 MB |
| ReBAR (device-local + host-visible, type 4), unmapped; mapping it | +256.5 MB; +0 | one 256 MB region |
| host memory (type 2); mapping it | +256.5 MB; +0 | one 256 MB region |
| 40 x 256 MB, freed, made again, freed | +10,260 / -10,260 / +10,260 / -10,036 MB | |

So this driver backs every device allocation with committed private memory of its size, whether it is mapped,
host-visible, prioritized, pageable or dedicated. The memory type is not the cause (the allocator's `GpuOnly` is the
plain device-local type 1 already), and no allocation flag or extension moves the charge. What a process holds in
`VkDeviceMemory` is what it is charged: the only lever is holding fewer bytes of device memory.

Freeing gives it back: 40 x 256 MB freed gave back 10,260 MB at once (the second time 10,036 MB at once, the last
~224 MB within 2 s: the driver defers the release of the newest frees). OOT-MEM2's "only 34 MB came back" was one
256 MB free read during the load's own growth, not a retention. (Question 5: answered in §5 below.)

The 32 MB regions also say which census allocations are device memory: device-local allocations come as 32 MB
regions, host-visible ones (ReBAR or system) as one region of the allocation's size. The census's "387 of 32-64 MB"
are the allocator's device-local blocks; the 4-16 MB and ~1 GB ones are host-visible allocations or not Vulkan's.

### 2. Baselines (base `1d89abe`, census on)

- **OoT** `20261129-045623-m3-base-oot` (`oot`, GPU 1, `NXGFX_MEM_CENSUS=10`): completed, 6/6 on route (the save
  copy holds a file: A at the title continues into Link's house, as in OOT-MEM2's census run). Peak **29,464 MB at
  57.2 s** (the house's texture burst); steady **26,382 MB** (median after 100 s; 26.4-26.8 GB from 70 to 850 s);
  the walk then grows it to **28,146 MB** at 900 s. FPS [845, 915] 55.9 / 5 % low 44.3. (A `cargo build -p graphics`
  of ~1 min and the dist build ran during its first 400 s, outside the window.)
  - house (101.7 s): allocator 11,437 MB in blocks for 9,315 allocated (texture 6,131 = 5,148; pool granule 1,370;
    scratch 18 = 1,152; pool 856; write-back 599; staging 184); census: guest heap 2,831 + alias 2,675, host-visible
    blocks 1,152, process heap 1,753, other private 18,108 of which 3 x ~1 GB, 373 of 4-8 MB (1,498 MB), 71 of 8-16 MB
    (714 MB), 372 of 32-64 MB (12,264 MB).
  - end of the walk (897 s): blocks 12,589 for 10,431 allocated, textures 6,504 MB; the image census's "live under a
    newer live image's storage" 934 MB at 102 s -> 2,051 MB at 897 s (render targets of another format or shape
    placed over the transient heap: the walk's growth).
- **MKW** `20261129-050015-m3-base-mkwstill` (`mkw-still`, GPU 0, the library's current build of 2026-11-28 20:56,
  not relinked; census every 15 s): completed. Peak **18,762 MB**; window [270, 320] 18,372 -> 18,311 MB; FPS 57.2 /
  53.0. Allocator 8,960 MB in blocks for 7,382 allocated (texture 3,290; sparse tiles 1,712; **scratch 25-26 = 1,600-
  1,664 MB**; pool 333; staging 224). That build predates the census, so it has the memory lines only.

### 3. Where the bytes are (questions 2-5), from the diagnostics

- **Commit stacks** (`NXGFX_MEM_STACKS=1`, run `20261129-051419-m3-v1-oot`): the hook works on this machine
  (`vmstacks::tests`, and in the game from 0 s). At 21 s two of the ~1 GB allocations are already there, and all ~1 GB
  ones are committed from `nvoglv64.dll` (the driver's own: 3,261 MB in 4 allocations by 614 s, the first four
  frames all inside the driver). Device-local memory has no stack (the kernel maps it: "(no stack)" 10.1 GB in 384
  allocations, the 32 MB class). Ours outside the heaps are small (video decode's NV12 frames, the loader, the
  dispatch table, `guest_bytes` copies: < 400 MB together).
  A standalone probe: creating the device (with or without descriptor buffers), a command pool and a first submit
  commit 30 MB, not 1 GB; so the driver's ~1 GB allocations come later (the next stack run names their caller).
- **The 4-8 MB class (373 allocations, 1.5 GB)**: the submissions' descriptor-buffer chunks
  (`tables::desc_buffer`, 4 MB of host-visible device memory each, one `vkAllocateMemory` each). Pooled submissions
  are never freed and `trim_free` gave back staging and scratch but not these, so every submission the forest load's
  burst made kept its chunks for good. With the trim (change 2) the class is 5 allocations (23 MB) at 614 s.
- **The 8-16 MB class (71-113)**: texture-pool snapshots (10.3 MB each: 262,144 texture IDs x 4 descriptor kinds),
  up to `NXGFX_SNAP_KEEP` 256 kept; 40-60 are made a frame in the walk and each lives 1-2 frames, so this is mostly
  what is in flight. Left as is.
- **Scratch** (question 3, copies kept): 18-20 chunks of 64 MB in OoT's house (1.15-1.28 GB), 25-26 in MKW's race
  (1.6 GB): each pooled submission kept one chunk for its next use. A frame uses a few.
- **Staging at the peak** (question 4): the census's new-high lines (`v1-oot`) show what grows in the house burst:
  staging 104 MB at 43 s -> 1,116 MB at 50 s -> **3,449 MB at 55 s -> 3,792 MB at 58.6 s** (474 chunks of 8 MB), while
  textures grow 0.1 -> 4.2 GB. A submission kept every staging chunk it filled until it was used again (`make_sub`
  freed the extra ones only then), so completed submissions in the free lists held the burst's staging.
- **Allocator slack**: 11,437 MB of blocks for 9,315 allocated in the house (2.1 GB empty space in 256 MB blocks
  that still hold something).
- **Freed memory** (question 5): the probe shows the driver gives freed device memory back (§1); ours is what we
  keep: the pooled submissions' chunks above and the allocator's partly used blocks.

### 4. Changes (all in `vk/queue.rs` unless named; code shared by every title)

1. **Shared spares for the submissions' chunks.** A completed submission hands its staging chunks (8 MB) and scratch
   chunks (64 MB) to shared spare lists instead of keeping them for its own next use; a submission that needs one
   takes a spare before allocating. At most 32 staging (256 MB) and `NXGFX_SCRATCH_KEEP` (4) scratch chunks wait; the
   rest are freed. (`Spare`, `give_stage`, `give_scratch`, `stage_alloc`, `gpu_scratch`.) Fixes the burst's staging
   (3.8 GB held by completed submissions) and the per-submission scratch (1.2 GB OoT, 1.6 GB MKW).
2. **Trimmed free submissions give back their descriptor-buffer chunks** (`trim_free`), to a spare list of 32
   (128 MB) that `db_reserve` takes from first, the rest freed (`tables::free_desc_buffer`). Before, a pooled
   submission kept every 4 MB chunk it ever filled for the rest of the run (OoT: 373 of them, 1.5 GB).
   Without the spare list (run `v1`) the reused submissions allocated chunks anew and OoT's descriptor time per frame
   went 13.3 -> 19.3 ms; with it (`v2`) 13.4 ms.
3. **The allocator's device-local block is 64 MB** (`vk/mod.rs`, `NXGFX_VK_BLOCK_MB`, was the allocator's default
   256 MB): a block goes back only when every allocation in it is freed; the house's slack between blocks and
   allocations went 2,122 MB -> 581 MB.
4. Diagnostics: `vmstacks.rs` (`NXGFX_MEM_STACKS=1`), the census's new-high memory lines, and the spares' counts in the
   memory line (kept / made new).

### 5. Runs after the changes

| run (`build/play/`) | build | memory: peak / steady / window | FPS window (mean / 5 % low) | route, pictures |
|---|---|---|---|---|
| `045623-m3-base-oot` | base | **29,464** / **26,382** / 26,491 -> 28,138 | 55.9 / 44.3 | 6/6; baseline |
| `051412-m3-v1-oot` | changes 1 (scratch), 2 (no spare list), 3, stack hook on | 25,572 / - / 23,817 -> 24,869 | 43.0 / 28.6 (hook + descriptor-chunk churn) | 6/6 |
| **`053238-m3-v2-oot`** | changes 1-3 | **25,003** (23,796 at the burst, 57.4 s) / **22,955** / 24,412 -> 25,002 | **56.8 / 47.5** | 6/6; all 3 sheets read, pictures right |
| `050015-m3-base-mkwstill` | library build of 11-28 | **18,762** / - / 18,372 -> 18,311 | 57.2 / 53.0 | grid on route |
| `051418-m3-v1-mkwstill` | v1, stack hook on | - | - | **access violation at 106 s** (see below) |
| `051723-m3-v1b-mkwstill` | v1, hook off | 17,382 / - / 16,463 -> 16,467 | 53.3 / 44.6 | completed |
| **`053240-m3-v2-mkwstill`** | changes 1-3 | **17,335** / - / 16,996 -> 16,995 | 54.3 / 45.5 | completed; both sheets read, pictures right |

OoT house (v2, 104.7 s): private 22,614 MB (base 26,808); blocks 9,069 for 8,488 allocated (base 11,437 / 9,315);
scratch 4 = 256 MB (base 18 = 1,152); staging 32 = 256 MB. The burst's peak is now 23.8 GB at 57.4 s (base 29.5);
the run's peak, 25.0 GB, is the end of the walk (the covered render targets' growth, §6).
