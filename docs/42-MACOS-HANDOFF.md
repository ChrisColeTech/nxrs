# 42 - macOS port handoff (2026-12-09)

Handoff for the next session. The plan is `docs/40-MACOS-PORT-PLAN.md`; the decision/evidence record is
`docs/41-MACOS-LEDGER.md`; the binding rules are `AGENTS.md`, `docs/ARCHITECTURE-AND-STYLE-GUIDE.md` and
`docs/31-DELEGATION-PROTOCOL.md`. Nothing here overrides those.

**Branch:** `macos` (local; this session's commit is the tip, not pushed).
**Base:** `2153924d`.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11).** The base is `d0849db` (`git merge-base macos
> main`); `2153924d` is psxrs's `origin/main`. "This session's commit is the tip" and "E-M1…E-M14 being ported by
> the other wave" are stale: that wave landed under `docs/43`'s P2-M numbering. The previous handoff's §5 traps,
> which §5 below said "still apply" after they were overwritten, are restored at the end of §5.
**Scope of this session:** launcher only — the `.app` bundle + signing (L-M6), the engine-discovery and
game-bundle layout code (L-M4), and the `.app`/`Contents/MacOS` game-executable resolution that the other
wave's engine CLI now emits. No engine source was changed.

## 1. Where things stand

| Track | State |
|---|---|
| Launcher L-M0…L-M3 | **done** (previous session) |
| Launcher L-M4 - engine discovery/bundle layout | **code done, verified with the fake engine**; the real engine bundle is still the engine wave's |
| Launcher L-M5 - native menus/update | not started |
| Launcher L-M6 - `.app` + ad-hoc signing | **done** (`dist/nxrs/nxrs.app`, signed, opens) |
| Launcher L-M7 - CI | not started |
| Engine E-M1…E-M14 | being ported by the other wave (not this session's) |

## 2. What changed this session

**Game `.app` resolution** (the engine CLI now emits `<name>.app`, loader at
`<name>.app/Contents/MacOS/<name>`, `<name>_code.dylib` beside it in `Contents/MacOS`):

- `src/launcher/src/model/game.rs` — `run_dir()` returns the loader's folder: `<name>.app/Contents/MacOS`
  on macOS for an **nxrs** build, else `build_dir` (psxrs builds stay flat on every platform, since
  psxrs-build is a second engine with its own flat layout). `executable()`, `code_module()`, `data_dir()`
  and `ini_path()` all join `run_dir()`, so the loader, `.dylib`, `_data` and `.ini` resolve inside the
  bundle for nxrs on macOS and to the build folder otherwise. `flat_executable()` (macOS) is the loader of
  a build made before the bundle layout; platform process matching accepts it too.
- `src/launcher/src/constants/engine.rs` — `BUNDLE_SUFFIX = ".app"`, `BUNDLE_CONTENTS = "Contents"`,
  `BUNDLE_MACOS_DIR = "MacOS"`, `BUNDLE_EXECUTABLE_DIR = "Contents/MacOS"` (macOS only).
  `EXECUTABLE_SUFFIX = ""`, `MODULE_SUFFIX = "_code.dylib"` unchanged.
- `src/launcher/src/services/build_paths.rs` (**new**) — `loader_in_app` (the loader inside a `.app`),
  `build_dir_of` (the build folder a loader belongs to: `parent(<name>.app)` on macOS), `app_loaders`
  (every `.app` bundle's loader in a folder). Wired into `sources.rs::game_from_executable` (import a
  `.app` or its loader) and `library_ops.rs::discover_builds`.
- `src/launcher/src/services/platform/macos_process.rs` — `find_running_games` matches `proc_pidpath`
  against `executable()` **or** `flat_executable()`, so `proc_pidpath` of the bundle loader matches.

**Engine discovery beside the `.app`:**

- `src/launcher/src/services/data_dir.rs` — `release_dir()` = the folder holding `nxrs.app` on macOS (the
  inner binary `Contents/MacOS/nxrs` walks up three levels), else the launcher's own folder. This is
  `../../nxrs-engine/` from the inner binary.
- `src/launcher/src/services/toolchain.rs` — `find` looks for `nxrs-build` under `release_dir()/nxrs-engine`
  (and `release_dir()` itself), not `app_dir()`.
- `src/launcher/src/services/psxrs.rs` — `psxrs-engine/` is looked for under `release_dir()` too.

**Fixtures follow the model** (so the launcher's own tests stay honest on macOS):

- `src/launcher/src/bin/fake_engine.rs` (+ `fake_engine/relink.rs`) — the fake `build`/`relink` write the
  loader/module/data/ini where `Game` places them (bundle on macOS), matching what the launcher checks.
- `src/launcher/src/services/kept_saves.rs` — `player_folders`/`restore` scan `run_dir()` (data folders sit
  beside the loader, in the bundle on macOS), `mods/` stays in `build_dir`.
- Test fixtures in `model/web_tests.rs`, `services/{sources,library,ini}_tests.rs`, `tests/cli.rs` that
  wrote flat paths now construct a `Game` and write `executable()`/`code_module()`/`data_dir()`/`ini_path()`.

**Packaging:**

- `src/launcher/assets/Info.plist` (**new**) — `CFBundleName` nxrs, `CFBundleIdentifier`
  `com.chriscoletech.nxrs`, `CFBundleExecutable` nxrs, `CFBundlePackageType` APPL, `LSMinimumSystemVersion`
  14.4, `NSHighResolutionCapable` true, `LSApplicationCategoryType` `public.app-category.games`. No icon
  (no `.icns` in the repo).
- `scripts/build/build_macos.sh` (**new**) — builds the launcher, assembles `dist/nxrs/nxrs.app` +
  `dist/nxrs/nxrs-engine/` (engine artifacts copied best-effort, each missing one named), ad-hoc signs and
  verifies.

## 3. How to reproduce

Always from `src/launcher` (its `.cargo/config.toml` routes to the root `target/`):

```sh
cd /Users/chris/Projects/nxrs/src/launcher
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Package and sign the `.app`:

```sh
cd /Users/chris/Projects/nxrs
scripts/build/build_macos.sh
codesign -dv dist/nxrs/nxrs.app
open dist/nxrs/nxrs.app --args --library "$(mktemp -d)/library.json"
# find its pid, kill by PID (never by image name)
```

Startup steps go to `$TMPDIR/nxrs-startup.log`.

## 4. Next steps, in order

1. **L-M5** (menus/update): macOS `.app`/zip shape, or explicitly disable with a recorded reason.
2. **Engine bundle for L-M4**: once the engine wave builds `nxrs-build` + `libnxfront.a` + `libnxrt.a` +
   `tools/dmsh_xlate` + `tools/spirv-val`, re-run `build_macos.sh` and confirm `nxrs-build contract` /
   `doctor` inside `dist/nxrs/nxrs-engine/`. Until then "self-contained" is verified only structurally.
   *docs/46: `tools/spirv-val` left the engine bundle in `e79694f` (`build_macos.sh:6,47` still looks for it);
   the script also copies `libnxfront3ds.a`. The precondition is met (`target/release` has the engine) but the step
   was never re-run — `dist/nxrs/nxrs-engine/` is the empty Dec-9 tree, so the L-M4 gate is unverified (F19).*
3. **L-M7** (CI): unsigned `macos-14` job; notarization in the release job only (D-M10).
4. **Engine:** the other wave's E-M1…E-M14 (do not start here).
5. **Docs bookkeeping:** D-M11 as phases land.

## 5. Traps this session hit (read before touching the launcher)

All of §5 from the previous handoff still applies, plus:

- **The `.app` layout is nxrs-only.** psxrs-build (the second engine) has its own flat output (player +
  `<name>_data/lift-image.exe` + manifest). `Game::run_dir()` must not move psxrs builds into a bundle, or
  psxrs import/build/relink break. One engine, one layout.
- **The model change has a wide blast radius.** Making `data_dir()`/`ini_path()`/`code_module()` resolve
  inside the bundle on macOS touch every test that lays a build out flat. Put fixture files at
  `Game::executable()`/`code_module()`/`data_dir()`/`ini_path()`, never at hand-built `build_dir/<name>…`.
- **A flat running binary (a pre-bundle build, or the dev/fake engine) is still a game.** Process matching
  accepts `flat_executable()` too, so the process tests and the build-cancel tree test can use the running
  test/fake binary as "the game" without a real bundle.
- **`release_dir()` is the folder holding `nxrs.app`**, not `Contents/MacOS`. A dev (cargo) build is not in
  a bundle and `release_dir()` falls back to the binary's own folder, so development still finds a
  side-by-side nxrs-build.
- **The 200-line floor minus the previous over-limit files.** `sources_tests.rs` (236), `library_tests.rs`
  (205), `ini_tests.rs` (216) were already over 200 as tests (250 is their limit); `model/game.rs` was
  trimmed to 199 to stay under the source file's 200.

The previous handoff's §5, restored from `git show 68f4ad0:docs/42-MACOS-HANDOFF.md` (docs/46):

- **`#[cfg(unix)]` is not "portable".** It exposed Linux `SYS_pidfd_open`/`SYS_pidfd_send_signal` on macOS. Gate
  syscall-specific modules with `target_os`, as the style guide says.
- **libc has no Apple `kinfo_proc`.** Use `proc_listpids` + `proc_pidpath`; parsing `sysctl(KERN_PROC_ALL)` needs
  a hand-written struct layout.
- **`#[cfg(unix)]` also hid test assumptions.** The fake engine and CLI/relink tests wrote `.so` files; on macOS
  the launcher looked for `.dylib`. Always ask `constants::engine` for suffixes.
- **The `Close` button is a test-visible difference.** With native decorations the custom caption must not
  paint, or the window will have two sets of buttons. `os_draws_caption()` is the single switch.
- **`with_decorations(cfg!(windows))` was wrong for macOS**: it made the window frameless on every non-Windows
  host. The correct expression is `!cfg!(target_os = "linux")` (Windows and macOS native, Linux frameless).
- **Pre-existing over-limit files were not touched.** `model_tests.rs` (206), `sources_tests.rs` (231),
  `library_tests.rs` (206), `dlc_tests.rs` (243), `ini_tests.rs` (215), `tests/ui.rs` (256). Splitting them is
  separate work; do not mix it into the macOS diff.
- **Do not run `cargo build --release` from the repository root for the launcher.** It uses the engine workspace
  and writes to a different target; the launcher is its own workspace.

## 6. Blocked / open

- Engine verification is blocked on the engine wave's bundle; `nxrs-build doctor`/`contract` cannot run
  inside the bundle until it is built.
- The macOS floor (14.4 vs 13.x) remains a recommendation (Q-M1); it only changes
  `MACOSX_DEPLOYMENT_TARGET`, the linker target and the CI image.
- No Developer ID: the bundle is ad-hoc signed (`TeamIdentifier=not set`); notarization is release-only.
- Nothing is pushed: `macos` is local by instruction.
