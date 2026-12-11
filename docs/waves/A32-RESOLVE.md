# A32-RESOLVE: how the 32-bit NVN lane resolves objects on macOS, measured and fixed (docs/46 F1–F5, F12, F18, F20)

Owner: one delegated wave agent. Lead: main session. Opened 2026-12-11, worktree
`/Users/chris/Projects/nxrs-a32-resolve`, branch `a32-resolve` (base `182b77d` on `macos`, plus `6d95a2f`: the
previous agent's F2/F3/F12 partial work). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title owned: New Super Mario
Bros. U Deluxe (`0100EA80032EA000`, v0 + the 1.0.2 update), built at
`/Users/chris/games/New Super Mario Bros U Deluxe [0100EA80032EA000][v0]/nxrs/…/*.app`. One GPU, shared with the
MAC-LEAKS wave (Sonic): every performance number here is indicative.

Hypothesis (docs/46 §1): the black screen is specific to the backed map, and the earlier evidence mixed views and
pools in with textures. Disproved if the clean dumps show texture-proc hits behaving as docs/44 §4 described.

## Plan

1. **Baseline**: one NSMBU run on the start state (`6d95a2f`), diagnostics on (`NXGFX_A32_GUARD=all`,
   `NXGFX_A32_GUARD_DUMP`), frame time, replay ms, the F3 counters, the image census.
2. **F12 (finish)**: `play_events` takes a screenshot's file name across both separators (the `Events`/`Events3ds`
   fixtures are Windows paths); `bind_to_harness` on POSIX starts an orphan watchdog that ends the game's process
   group (or the game) when the harness disappears. Gate: `scripts.test_play` green, a real `play.py` smoke run
   against NSMBU's `.app` with its shots and `report.md`.
3. **F4**: `tex32_fill` stops storing game-filled objects by address. A content-keyed cache `FILL32`, keyed by
   (pool, offset), holds the decoded entries matched on (descriptor, storage); `fill32_forget_pool(p)` releases
   their serials from `nvnMemoryPoolFinalize` under `a32::backed()`. `tex32_fill_with(t, pool_of)` is the testable
   core. `tex32_put` drops the replaced serial's tag (the TEX32_TAG leak on re-Initialize).
4. **F5**: the target at +0x4a is a u16.
5. **F18**: macOS `limit_cpus` returns false; the boot log says the CPUs were not pinned.
6. **F1 (code only)**: `NXRS_A32_BACKED=1` backs the 32-bit space off-identity on Linux and Windows (default off:
   nothing changes); the platform layers translate as macOS's do.
7. **F20**: `docs/env_switches.tsv` rows for `NXGFX_VULKAN_LIB`, `NXGFX_A32_GUARD`, `NXGFX_A32_GUARD_DUMP`,
   `NXRS_A32_BACKED`; the macOS rows in `docs/INTERFACES.md` / `PORT_MAP.tsv` where clear.
8. **F2/F3 verified in NSMBU**: the guard's per-kind hits (texture, view, pool apart), the `hostwrite` list per kind
   and offset, the per-frame resolution counters, a title-screen pass dump (do any passes write non-black texels?),
   and the docs/44 §4 object map rewritten below from the new dumps.
9. **Final run** against the baseline; F4's host-image balance over ≥600 frames.

Expected files: `scripts/play.py`, `scripts/play_events.py`, `src/graphics/src/nvn/tex.rs`,
`src/graphics/src/nvn/pool.rs`, `src/runtime/src/macos.rs`, `src/runtime/src/linux.rs`, `src/runtime/src/mem.rs`,
`src/runtime/src/a32/mod.rs`, `src/os/src/boot.rs`, `docs/env_switches.tsv`, `docs/INTERFACES.md`, this doc.

## Log
