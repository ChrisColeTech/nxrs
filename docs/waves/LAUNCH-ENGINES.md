# LAUNCH-ENGINES - No contract gate; a second engine, psxrs-build

**Status: built and verified (2026-11-30); results in section 4.** Branch `LAUNCH-ENGINES`, worktree
`D:\Projects\RecompLauncherEngine-LAUNCH-ENGINES`, base `c173ef3`. Launcher work only on this side; the psxrs side
of the same wave (psxrs plan X10, its `docs/03-LAUNCHER-CONTRACT.md`) is branch `wave-x10` in
`D:\Projects\psxrs-x10`, base `8bddbd4`, merged into psxrs by its own lead.

## 1. The contract version gate goes (issue L3)

Owner: the launcher and the engine ship together in `dist\nxrs`, the contract has never changed, and nobody asked
for a gate. Right after a fresh engine build the `engine.json` read or the `nxrs-build contract` probe (10 s) timed
out and was reported as "contract 0, use a newer nxrs-build", which refused a build that would have worked.

- `Toolchain::find` no longer reads a contract number and never starts nxrs-build; `problem()` is only "nxrs-build
  was not found". `engine.json` is still read for the version shown in Settings > Engine > Status.
- Gone with it: `nxrs_contract`, the `nxrs-contract <n>` regex, `CONTRACT_NEEDED`, `timing::CONTRACT_MS`,
  `words_build::OLD_CONTRACT`, `args::CONTRACT`, and the test that asserted a contract-1 refusal.
- `docs/LAUNCHER_CONTRACT.md` "Version" and "Ready to build" say this and why.

## 2. psxrs-build, the second engine

Settings > Engine gets a **psxrs-build** row beside nxrs-build: same field, picker and info mark. Found in this
order: `PSXRS_BUILD` (a file or its folder), the path chosen in Settings (library.json `"psxrsBuild"`, a top-level
key this launcher writes like `consolePanel`; unknown keys stay kept), `nxrs.exe --psxrs-build <exe>` (saved the
same way), then a release's `psxrs-engine\psxrs-build.exe` beside nxrs.exe. Its status (path, whether it runs, its
`doctor` checks) is read on the same worker thread as nxrs-build's, never on the UI thread, and never gates nxrs.

Routing (psxrs X10, both sides in this wave): a source whose container is a PS4/PS5 package (`\x7FCNT`) or a game
folder psxrs recognizes (`eboot.bin` + `sce_sys/param.sfo`, or `app0` + `sce_sys/param.json`) is a psxrs entry
(`"engine": "psxrs"`, `"titleId"`; a PS5 package's `\x7FFIH` counts too). Its card comes from `psxrs-build info <source> --icon <png>` (title, title ID, icon); Build
runs `psxrs-build build <source> --outdir <dir> -o <name> --jobs <n> --machine` through the same build job,
progress and result lines as nxrs; Play starts `<name>.exe`, psxrs's own front window around the lift run; Web is
disabled for these entries with its reason. The details are psxrs's docs/03.

## 3. Verification

`cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` in `src/launcher`; psxrs's gate in
its worktree. A real build of one PS4 dump through the launcher in a scratch `NXRS_DATA_DIR` library (Build
location inside psxrs-x10's `target\`), PrintWindow captures of Settings > Engine, the card, the build's progress
and Play's window. Results in section 4.

## 4. Results

- Tests: `src/launcher` `cargo test` 125 passed (new `tests/engines.rs`, 6 tests), clippy `-D warnings` clean,
  `cargo fmt --check` clean.
- A real build through the launcher (scratch `NXRS_DATA_DIR`, Build location `D:\Projects\psxrs-x10\target\launcher`,
  psxrs-build from `D:\Projects\psxrs-x10\target\release`): SENRAN KAGURA Burst Re:Newal
  (`P:\Games\PS4\DUMPS\...\CUSA11712`), imported by `--smoke-build` (the card from `psxrs-build info --icon`: title,
  `titleId` CUSA11712, icon copied to the artwork folder, `"engine": "psxrs"`), built by `--select-title ... --build`:
  `@progress` load / translate / generate / compile 62/62 / link, `@result ok`, "Build complete" (the first build
  compiled all 62 units at Below Normal; it then failed at its rename because the package replaced the whole build
  folder while the launcher's log was open in it, hence the `<name>_data` layout; the rebuild took 44 s on cache
  hits). Play (`--show-window play`) started `<name>.exe`: psxrs's window with the game's title, icon, title ID and
  version; its run stopped after 0.5 s at `sceVideoOutOpen`, said in the window and in `run.log`.
- Evidence (not committed): `D:\Projects\RecompLauncherEngine\build\LAUNCH-ENGINES\` (`shot-settings.png`,
  `shot-add.png`, `shot-card.png`, `shot-play.png`, `player-2-stopped.png`, run.log, lift-run.log, build log).
  The launcher shots are its own `--screenshot` renders: the Windows session was disconnected for most of the wave
  and `PrintWindow` returned black for the launcher's GPU-drawn windows (one PrintWindow of Settings > Engine
  worked at the start and was overwritten by a later black one); the psxrs window (GDI) was captured with
  `PrintWindow`.
