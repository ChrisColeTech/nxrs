# 3DS-MOON - Pokémon Moon (.cia) through the whole pipeline to gameplay

Brief: lead, 2026-11-28 (the owner asked how far the `.cia` gets with the build and gameplay, with every issue
documented). Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON`, branch `3DS-MOON`, base `34db14c`
(gameplay-harness). Title: Pokémon Moon, `P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon
Moon-USA-RF-Retail.cia` (read-only). GPU: `NXGFX_GPU=1`. Evidence: this worktree's `build\MOON\` (logs) and
`build\play\` (runs). Issues: `docs/waves/3DS-CIA.md`'s table, C-14 onward.

## Plan

1. **Library + build.** Moon is not in the owner's library. Add it through the launcher's own add + build path
   (`nxrs.exe --library <the real library.json> --build-output <its default folder> --smoke-build <the .cia>`,
   as 3DS-RUN added Sonic), `NXRS_BUILD` pointing at this worktree's `nxrs-build` (env only), below-normal
   priority. Record the time, the sizes (C, objects, DLL), and every compile/link/size issue.
2. **Run.** `[moon3ds]` in `scripts/scenarios.toml`: boot, logos, title, the opening and new-game screens,
   then character creation / first movement as far as it goes, with shots. `py scripts/play.py moon3ds --env
   NXGFX_GPU=1 --faults`; read report.md and the sheets; one rebuild with the `discovered.tsv` hints, re-run.
3. **Push to first controllable gameplay.** Small contained defects with a clear spec get fixed with tests
   (expected first: `ldr:ro`, refused today: Moon ships 115 CROs and loads them at run time; then services
   Sonic never opened: cecd, frd, boss, nim, am, ...). Real CRO loading if Moon needs it (3dbrew `CRO0`,
   `RO Services`; Citra/Azahar `cro_helper.cpp` as the reference). Larger engine/GPU blockers go in the table
   with evidence and an owner wave.
4. **Issues** C-14.. in `3DS-CIA.md`; outcome here (run folders, report.md excerpts).

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/services/ldr_ro.rs` (+ a `cro` module if loading is built) | CRO loading |
| `src/os3ds/src/services/*.rs`, `hle.rs` | services/commands Moon needs |
| `src/front3ds`, `src/gpu3ds`, `src/runtime3ds` | only what a Moon blocker proves |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | `[moon3ds]` |
| `docs/waves/3DS-CIA.md` | issues C-14.. |
| this document | plan and outcome |
