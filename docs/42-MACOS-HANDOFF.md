# 42 - macOS port handoff (2026-12-09)

Handoff for the next session. The plan is `docs/40-MACOS-PORT-PLAN.md`; the decision/evidence record is
`docs/41-MACOS-LEDGER.md`; the binding rules are `AGENTS.md`, `docs/ARCHITECTURE-AND-STYLE-GUIDE.md` and
`docs/31-DELEGATION-PROTOCOL.md`. Nothing here overrides those.

**Branch:** `macos` (local; this session's commit is the tip, not pushed).
**Base:** `2153924d` (same base as the psxrs `macos` reference).
**Scope of this session:** launcher only. No engine source was changed or built; the engine work is still the plan
in `docs/40` §8.

## 1. Where things stand

| Track | State |
|---|---|
| Launcher L-M0 - platform cfg split | **done** |
| Launcher L-M1 - process backend | **done** |
| Launcher L-M2 - window chrome + fonts | **done** |
| Launcher L-M3 - suffixes + data dir | **done** |
| Launcher L-M4 - engine discovery/bundle | not started (needs the engine bundle) |
| Launcher L-M5 - native menus/update | not started |
| Launcher L-M6 - `.app` + signing | not started (binary runs directly) |
| Launcher L-M7 - CI | not started |
| Engine E-M1…E-M14 | plan only |

Gates run on this Mac (Apple M5, macOS 27.2.1, arm64, Rust 1.100.1):

- `cd src/launcher && cargo build --release` - success.
- `cargo test` - 130 passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings` - clean.
- `cargo fmt` - clean.
- Release binary smoke start with a temp `NXRS_DATA_DIR`: window created, `gpu Metal Apple M5`, exits on
  SIGTERM (killed by PID).
- `--screenshot` capture: exit 0, 84 KB PNG.

## 2. What changed in this session

Launcher source:

- `src/services/platform/mod.rs` - `linux_process` is now `#[cfg(target_os = "linux")]`; macOS selects the new
  backend. This was the first build blocker: `#[cfg(unix)]` had Linux `SYS_pidfd_*` code compiling on macOS.
- `src/services/platform/macos_process.rs` (**new**) - `proc_pidpath` for a process's executable,
  `proc_listpids`/`PROC_ALL_PIDS` for enumeration, `kill(pid, SIGTERM)` after a full-path re-check,
  `CommandExt::process_group(0)` for detached runs/builds, and `Tree` terminating `-pgid` with SIGTERM then
  SIGKILL after the grace period. All `unsafe` blocks carry `// SAFETY:`.
- `src/constants/engine.rs` - `MODULE_SUFFIX = "_code.dylib"` on macOS; Linux/Windows arms unchanged.
- `src/services/font_files.rs` - macOS font folders and faces; Windows/Linux loaders unchanged. `first` is now
  non-macOS only and `first_face` macOS only, so there is no dead code on either side.
- `src/cli/window.rs` - `.with_decorations(!cfg!(target_os = "linux"))`: macOS and Windows keep native
  decorations, Linux stays frameless.
- `src/ui/chrome/caption.rs` - new `os_draws_caption()` (macOS); `buttons()` still returns slot rectangles for
  layout but paints/interacts with none when the OS draws the caption; edge resize is skipped.
- `src/ui/chrome/title_bar.rs` - no `StartDrag` when the OS draws the caption; doc comment updated.
- `src/ui/title_bar_install.rs` - doc comment updated; the Windows-only body is unchanged.

Tests and test doubles (these are what made the port runnable, not behaviour changes):

- `src/bin/fake_engine.rs`, `src/bin/fake_engine/relink.rs` - suffixes from `constants::engine` instead of
  `.dll`/`.so` literals.
- `tests/cli.rs` - fixture module suffix from the constant.
- `tests/relink.rs` - expected link line built from `MODULE_SUFFIX`.
- `tests/build_stream.rs` - `fake_processes()` now uses `services::platform::find_running_games`, so the same
  full-path rule runs on Windows, Linux and macOS (the old `/proc` scan is Linux-only).
- `tests/ui_scaffold.rs` - the custom `Close` count is 0 on macOS (native traffic lights), 1 elsewhere.

Docs:

- `docs/40-MACOS-PORT-PLAN.md` - new §0.1 records all 16 review findings and the launcher implementation notes;
  §1/§4/§7/§8/§8.1/§9/§10/§11/§12 and Appendix A corrected.
- `docs/41-MACOS-LEDGER.md` (**new**) - decisions D-M1…D-M11, wave status, findings, measured evidence, open
  questions.
- `docs/42-MACOS-HANDOFF.md` (**this file**).

## 3. How to reproduce

Always build the launcher **from `src/launcher`**; its `.cargo/config.toml` routes to the repository's root
`target/`. `--manifest-path src/launcher/Cargo.toml` from the root builds into `src/launcher/target` instead and
is not what the launcher's own docs/CI expect.

```sh
cd /Users/chris/Projects/nxrs/src/launcher
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Smoke start (kill by PID, never by image name):

```sh
DATA=$(mktemp -d)
NXRS_DATA_DIR="$DATA" ../../target/release/nxrs &
PID=$!
sleep 4
kill "$PID"
```

Startup steps go to `$TMPDIR/nxrs-startup.log` (or `nxrs-startup-cargo.log` under cargo). The window can be
captured headlessly:

```sh
DATA=$(mktemp -d)
NXRS_DATA_DIR="$DATA" ../../target/release/nxrs \
  --library "$DATA/library.json" --screenshot "$DATA/shot.png" --screenshot-delay 900
```

## 4. Next steps, in order

1. **L-M4** (engine discovery + bundle): once `nxrs-build` exists for macOS, verify the launcher finds it beside
   the app / in `nxrs-engine/`, builds a title and gets `<name>` + `<name>_code.dylib` + `<name>_data`. The
   suffix and process layer are already ready.
2. **L-M6** (`.app` + ad-hoc signing): the current binary is runnable directly, so this is packaging, not a
   blocker for feature work. Add `Info.plist` (`CFBundleIdentifier`, `LSMinimumSystemVersion = 14.4`,
   `NSHighResolutionCapable`), ad-hoc sign, launch, then replace the bare binary in the smoke test.
3. **L-M5** (menus/update): macOS `.app`/zip shape, or explicitly disable with a recorded reason.
4. **L-M7** (CI): add an unsigned `macos-14` job; keep notarization in the release job only (D-M10).
5. **Engine:** start with MAC-0 (driver probe, `docs/40` §5.3), then E-M1 including the `std::arch` audit, then
   E-M2/E-M3. Do not start E-M6 before the write-watch design in `docs/40` §8 E-M6 is settled (finding 1).
6. **Docs bookkeeping:** add the macOS rows to `docs/PORT_PLAN.md`, `docs/INTERFACES.md`, `docs/DECISIONS.md`,
   `PORT_MAP.tsv` and `docs/env_switches.tsv` as phases land (D-M11), and tick `src/launcher/PLAN.md`.

## 5. Traps this session hit (read before touching the launcher)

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

- Engine verification is blocked on the owner-side probe (driver + required extensions) and on the engine bundle
  for L-M4.
- The macOS floor (14.4 vs 13.x) is a recommendation; it only changes `MACOSX_DEPLOYMENT_TARGET`, the linker
  target and the CI image.
- x86_64 is best-effort; no Intel Mac was used.
- Notarization secrets do not exist in this session and are not needed until release.
- Nothing is pushed: `macos` is local by instruction.
