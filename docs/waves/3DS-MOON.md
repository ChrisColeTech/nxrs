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

## Outcome

### Library (what changed in `%LOCALAPPDATA%\nxrs\library.json`)

One entry, added by the launcher's own add + build path (no hand edit):
`D:\Projects\RecompLauncherEngine\dist\nxrs\nxrs.exe --library "%LOCALAPPDATA%\nxrs\library.json" --build-output
"P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\nxrs\Pokemon Moon" --smoke-build "<the .cia>"` with `NXRS_BUILD` = this
worktree's `nxrs-build.exe` (env only), started below normal. Entry: id `22ef0d74-5477-4063-9949-bd66fdd84199`,
title **Pokémon Moon** (the SMDH short title), source and builtSource the `.cia`, buildDir
`P:/Games/Nintendo/DUMPS/Pokemon Moon (cia)/nxrs/Pokemon Moon` (the launcher's default layout), cover
`artwork\22ef0d74-…-cover.smdh`, renderer vulkan, lastBuilt 2026-11-28T14:56:31. A diff against a copy taken before
the add shows nothing else changed (21 -> 22 games, no other key or entry). Relinks:
`nxrs.exe --library … --select-title "Pokémon Moon" --build` (from PowerShell: a `.cmd` cannot pass the `é`).

### Build

`build\MOON\moon-smoke-build.log`, the build folder's `Pokemon Moon.build.log`:

| Stage | Time | Output |
|---|---|---|
| open + decrypt | < 1 s | `3DS keys: builtin`, exe at 0x00100000 (4.6 MB) + 115 CROs |
| translate | 17.2 s | 526 C files, 721.5 MB, 75,361 functions (188,111 entry points in the table) |
| data | 5.9 s | RomFS 665 files, 3023.8 MB extracted into `Pokemon Moon_data\romfs` |
| compile (clang, 3DS flags, 8 jobs, below normal) | 386.2 s | 527 units |
| link | 1.0 s | `Pokemon Moon_code.dll` 308 MB + `Pokemon Moon.exe` 11 KB |
| whole add + build | 6 min 50 s wall | `@result ok`, "Build complete" |

No compile error, no link error, no size limit hit: the 721 MB of C and 308 MB DLL built on the first try. A relink
after an engine change reuses every object (3 s). C-01 is closed by 3DS-RUN's link on a real `.cia`.
