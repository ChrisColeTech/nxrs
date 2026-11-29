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

### Diagnosis: NSMBU Deluxe is a 32-bit (AArch32) program, in every version

- `main.npdm` META +0xC is `0x04`: bit 0 (64-bit instructions) clear, address space type 2 (32-bit, no reserved
  region). The same byte is `0x04` in MK8D's 1.0 program (`--no-update`) and `0x07` in MK8D's update. Every other
  NSP in the library is 64-bit (`0x7`, `0x17`, `0x37`); NSMBU Deluxe is the only 32-bit title there.
- The modules agree: main's MOD0 dynamic section is Elf32 (`DT_REL` 0x9af048 with `DT_RELENT` 8, `DT_RELCOUNT`
  0x1fb69, `DT_SYMENT` 0x10, `DT_PLTREL` = `DT_REL`), read as Elf64 pairs by `loader/nso.rs` it yields garbage tags,
  so no symbols, no relocations (the 0 of WEB-W10d), one seed (the entry), and the 631 "functions" are A32 code
  decoded as A64 (2.3 M traps). sdk the same (516 functions, 1 seed). No `_init_libc0` because no symbol was read.
- **Hypothesis (1) is disproved for code.** The 1.0.2 update's ExeFS carries the same `main` (build id
  `aee6dccc...`, 8,001,591 bytes) and `sdk`: an updated build is the same 32-bit program. The update only patches the
  RomFS.
- **The update could not be attached at all**: `update-info` refused it with `a BKTR table is cut short`. Its
  RomFS patch section is 0xc200 bytes; the indirect table is 0x0+0x8000 (one entry), the AesCtrEx table
  0x8000+**0x0** (its BucketTree header says 0 entries: every byte comes from the base game). A zero-size table is
  an empty tree, not a short one.

### Built

1. `package/bktr.rs`: a table of size 0 is an empty tree; counter generations are required only when some
   relocation reads the patch. `update-info` now accepts the update: `UPDATE ... 0100ea80032ea000 131072 1.0.2`.
2. `cli/src/pipeline.rs`: `npdm_is_32bit`; a build of a 32-bit program stops at open with `Cannot load the game:
   <source> is a 32-bit (AArch32) program; nxrs translates 64-bit (AArch64) programs only` (plus, when the
   package's own update was left out, a hint that the update may be 64-bit: MK8D `--no-update`), instead of
   translating A32 code into a module of traps that dies at boot.

### Verified (worktree dist, `scripts/build/build.ps1 -KeepCache`)

- `dist\nxrs\nxrs.exe --select-title "New Super Mario Bros U Deluxe" --install-update <1.0.2 nsp>`: `Updates:
  Added: 1.0.2 (v131072). The next build will be update 1.0.2 (v131072).` The entry now lists the update (choice
  "newest"). The main dist's engine refused this same package (`a BKTR table is cut short`).
- `... --build` (waited on its PID): exit 1 in the open stage, build log in the entry's build folder:
  `Cannot load the game: ...[v0].nsp is a 32-bit (AArch32) program; nxrs translates 64-bit (AArch64) programs
  only`. No translation, no module; the launcher marks the entry `buildIncomplete` (it was never built).
- No `nsmbu` scenario: the title cannot run, so there is no route to check.

### Not built: an AArch32 path (plan, for the lead)

Reaching gameplay needs a 32-bit program path end to end, a project of its own (weeks, not a wave):
- translator: an A32 + T32 (Thumb-2) decoder and C emitter (conditional execution, IT blocks, banked/flag
  semantics, VFP/NEON-32), interworking (BX/BLX mode switches), Elf32 MOD0/dynamic/`REL` relocations and symbols;
- runtime: the 32-bit SVC ABI (arguments in r0-r7, 64-bit values in register pairs, the 32-bit SVC table of
  Horizon), TLS through TPIDRURO, a 32-bit address space (code at 0x200000, 4 GiB) and its stack/heap layout;
- os: services see 32-bit pointers in IPC buffers (layout unchanged), the 32-bit nnSdk's expectations.
The only library title it would serve is NSMBU Deluxe (MK8D's update is 64-bit).
