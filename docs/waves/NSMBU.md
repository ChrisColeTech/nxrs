# NSMBU — New Super Mario Bros. U Deluxe builds wrong and dies at boot (issue N1)

Owner: one delegated wave agent. Lead: main session. Opened 2026-11-28, worktree
`D:\Projects\RecompLauncherEngine-NSMBU`, branch `NSMBU` (base `gameplay-harness` `4f1c8da`). Protocol
`docs/31-DELEGATION-PROTOCOL.md`. Title owned: "New Super Mario Bros U Deluxe" (no other title touched). GPU 0.
Deadline ~3 h.

## Evidence before any code

- Dump folder `P:\Games\Nintendo\DUMPS\New Super Mario Bros U Deluxe [0100EA80032EA800][v131072][US]\`: the base
  `...[0100EA80032EA000][v0].nsp` (2.5 GB) and the update `...[Up v1.0.2].nsp` (12 MB).
- The library entry: `source` the base NSP, `updates: []`, `updateChoice: ""`, never built natively. So every build
  so far was base-only (the launcher passes neither `--update` nor `--no-update`; the engine applies only an update
  the package itself holds).
- `nxrs-translate info` of the base: ExeFS `main` (8.0 MB, build id `aee6dccc...`), `main.npdm`, `rtld`, `sdk`
  (4.1 MB). No subsdk: "only main and sdk" in WEB-W10d is what this game has (rtld is dropped by design,
  `loader/layout.rs`). Both NSOs' headers are ordinary (all three segments LZ4-compressed and hash-checked, flags
  `0x3f`; main text 0x9ae990, ro 0x210a53, data 0xbb274).
- `nxrs-translate info <base> --update <update>` **fails**: `a BKTR table is cut short` (`package/bktr.rs`). So the
  update cannot be applied either: hypothesis (1) can't even be tried until that is understood.
- WEB-W10d's base-only web build: `main: 631 functions (1 seeds)`, 2.3 M traps, 0 relocations; the boot dies with
  `the modules do not define _init_libc0`. WEB-W10f: MK8D's 1.0 base program (`--no-update`) dies with the same line.

## Plan

1. **The update.** Find why the BKTR table reads as cut short for this 12 MB update (bucket tree layout, a
   compressed or sparse layer, a table offset past the section). Fix in `package/bktr.rs` (or the NCA section
   reader) with a test, then check `info --update` and attach the update through the launcher's own path
   (`nxrs.exe --select-title ... --install-update <pkg>`).
2. **Why the launcher did not offer the update.** The launcher (like the Qt one, PLAN.md U-01..U-06) only knows
   updates the user installs; it never looks beside the source. Decide from the sources whether detection is promised
   behaviour; if not, report, not build.
3. **The base program.** 631 functions from one seed and 0 relocations from an 8 MB main is the analysis not finding
   MOD0 / the dynamic section / the symbols of this NSO. Find why in `loader/nso.rs` / `loader/module.rs` (compare
   with the sdk, which is read fine), fix it with a test on the fact that breaks it.
4. Build natively through the launcher CLI into the entry's build folder; add an `nsmbu` scenario; run
   `py scripts/play.py nsmbu --env NXGFX_GPU=0`; read sheets and report.md.

## Files expected

`src/translator/src/package/bktr.rs` (and/or `nca.rs`), `src/translator/src/loader/{nso,module}.rs`,
`scripts/scenarios.toml`, `scripts/checkpoints.json` (if a route reference is taken), this document.

## Log
