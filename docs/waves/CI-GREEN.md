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

(filled in as the work lands)
