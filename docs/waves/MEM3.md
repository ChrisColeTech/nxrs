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
