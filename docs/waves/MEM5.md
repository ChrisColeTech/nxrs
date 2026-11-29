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
