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
