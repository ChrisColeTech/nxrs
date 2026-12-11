# CI-GREEN — the GitHub CI workflow passes again on the macOS branch (2026-12-11)

Base `f2b32a0` (`macos`), worktree `/Users/chris/Projects/nxrs-ci-green`, branch `CI-GREEN`. No title, no GPU.

## 1. The problem

`CI` was last green at `d0849db` (2026-12-09). Every push since the macOS port waves merged is red on all three
jobs that run on a feature branch: build + tests (msvc), build + tests (x86-64 Linux), build + package (arm64
Linux). None of the merged waves (A32-RESOLVE, MAC-LEAKS, A32-TARGETS, SONIC-P1, FPS-MENU, SAVE-HOME and the port
itself) was compiled for Windows or Linux. Run 48840302499 stops at the first errors:

- `src/gpu3ds/src/vk.rs:237` (arm64 Linux): a `Vec<*const i8>` given to ash, which wants `*const c_char` (`u8` on
  arm64 Linux).
- `src/cli/src/cc.rs:260, 297, 528, 1173` and `src/cli/src/main.rs:938`: items that exist only under
  `#[cfg(target_os = "macos")]` used inside `if cfg!(target_os = "macos")` branches, which every platform compiles.
- a warning `unused import: std::path::PathBuf` in `src/front/src/capture.rs` on msvc.

## 2. Plan

1. Find as much as possible locally: `cargo check --target x86_64-unknown-linux-gnu` and
   `--target x86_64-pc-windows-msvc` per crate (`nice -n 19`, `-j 4`, one cargo at a time), as far as the build
   scripts with C dependencies allow.
2. Fix each error with the smallest change that leaves macOS as it is: gate the use site with `#[cfg]`, or make
   the item exist on every platform, whichever the file already does for Linux and Windows. No macOS code is
   removed; nothing that worked on Windows or Linux at `d0849db` is stubbed.
3. Push `CI-GREEN`; GitHub is the compiler and the test runner for what the local check cannot reach (arm64 Linux,
   the C build scripts, the tests). Fixes are batched per round; at most 8 rounds.
4. A test that fails on Linux or Windows because a merged wave changed behaviour is fixed when the cause is clear
   and small, otherwise reported; no test is ignored silently and no workflow file is changed to hide a failure.
5. On the final commit: the macOS release build and the tests of every crate touched, with counts against the base.

## 3. Expected files

`src/gpu3ds/src/vk.rs`, `src/cli/src/cc.rs`, `src/cli/src/main.rs`, `src/front/src/capture.rs`, and whatever the
later crates show (os, front, graphics, runtime, the launcher, tests). This document.

## 4. What was changed and why

Found locally with `cargo check --workspace --all-targets --target x86_64-unknown-linux-gnu` and
`--target x86_64-pc-windows-msvc` (the C build scripts were given a compiler, archiver and pkg-config files that
build nothing: a check needs no objects). Two of the five causes were not in the failing run's log, because the
compile stopped before them. One CI round was needed (run 48873207496, all three jobs green).

| Class | Where | Cause | Change | macOS |
|---|---|---|---|---|
| A dependency under the wrong platform | `src/os/Cargo.toml` | the macOS port put its `[target.'cfg(target_os = "macos")'.dependencies]` header between Linux's `libc` and `zbus`, so `zbus` (BlueZ, `input/switch2_ble.rs`'s Linux transport) became a macOS dependency and Linux lost it: 31 errors in `os` | `zbus` is back under the Linux header; the macOS header keeps `libc` | the macOS transport of `switch2_ble.rs` is the stub (`cfg(any(emscripten, macos))`); nothing on macOS names `zbus`. `Cargo.lock` is unchanged (it lists `zbus` for the workspace either way) |
| macOS-only items used in `cfg!()` branches | `src/cli/src/cc.rs` (`TARGET_MACOS`, `MARCH_MACOS`, `link_dylib`), `src/cli/src/main.rs` (`macos_vulkan_entry`) | `if cfg!(target_os = "macos")` is compiled on every host, the `#[cfg(target_os = "macos")]` items it names were not | the four `#[cfg]` attributes are removed: the items are plain Rust (strings, a clang command line, `ash::Entry::load_from`), defined on every host as `TARGET_LINUX` and `link_so` already are. They are reached only from the `cfg!(target_os = "macos")` branches | the same items, the same code, the same callers |
| One function defined twice | `src/front/src/lsfg.rs` | the port added an empty `steam_libraries` under `#[cfg(not(windows))]`; Linux already has its own (the Steam folders and `libraryfolders.vdf`) | the stub is `#[cfg(not(any(windows, target_os = "linux")))]`; Linux keeps the search it had at `d0849db` | macOS still gets the empty list |
| `i8` for a C character | `src/gpu3ds/src/vk.rs` | `Vec<*const i8>` for the instance extension names; `c_char` is `u8` on arm64 Linux | `Vec<*const std::ffi::c_char>` | `c_char` is `i8` on Apple targets: the same type |

Not changed:

- `unused import: std::path::PathBuf` (`src/front/src/capture.rs:10`, Windows and Linux) and `variable does not need
  to be mutable` (`src/gpu3ds/src/vk.rs:232`, off macOS) are warnings. `ci.yml` has no `-D warnings` and no clippy
  step; only `launcher.yml` denies warnings, and the launcher is not touched.
- No workflow file, no test, no launcher file.
- The changed `.rs` files were not run through `rustfmt`: `cc.rs`, `main.rs` and `gpu3ds/src/vk.rs` are not
  rustfmt-clean at the base (27, 8 and 101 hunks; `rustfmt src/cli/src/main.rs` would also rewrite seven more
  files of the crate), so formatting them would bury a four-line change. The edits add no formatting difference
  (`rustfmt --check` reports the same hunks before and after); `lsfg.rs` is clean before and after.

No test failed on Linux or Windows once the workspace compiled: no behaviour change of the merged waves showed in
the tests CI runs (arm64 Linux runs the runtime's tests and the guest end-to-end programs only).

## 5. Verification

See the wave's report: the `CI` and `Launcher` runs on the final commit, the macOS release build and the tests of
`nxrs-cli`, `gpu3ds`, `os` and `front` against the base.
