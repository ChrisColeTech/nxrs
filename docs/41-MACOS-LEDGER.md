# 41 - macOS (Apple Silicon) port ledger

**Status (2026-12-09):** branch `macos`, base `2153924d`. The **launcher** port L-M0…L-M3 is implemented and green
on this Apple Silicon Mac (an M5, macOS 27.2.1, arm64). The **engine** is still plan-only: no engine source was
changed. This ledger tracks the waves of `docs/40-MACOS-PORT-PLAN.md`; the plan remains the detailed document, and
`docs/42-MACOS-HANDOFF.md` is the state-and-next-steps handoff. Decisions here are cited from `docs/40` §0.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11).** The status line is stale: the engine was ported
> after it (the engine's rows live in `docs/43` §8 as P2-M*, the open work in `docs/46` F1–F21). nxrs's base is
> `d0849db` (`git merge-base macos main`); `2153924d` is psxrs's `origin/main`. Notes in place mark the rows the
> code contradicts.

## Provenance tags

- `measured` - produced by a command or a run on this Mac in this session.
- `reference-matched` - taken from the plan, psxrs's macOS work, Apple's headers/SDK, or documented Darwin
  behaviour; it becomes `measured` when a run confirms it.
- `refused` - no defensible behaviour; fail by name. Never a silent stub.
- `plan` - an accepted design not yet exercised.

## Decisions

| Id | Decision | Provenance |
|---|---|---|
| D-M1 | Scope is the **engine + launcher**. `src/oracle` (x86_64 developer tool), the 3DS lane and web builds are out of scope; their existing Windows/Linux/web behaviour is unchanged. *docs/46: superseded — the 3DS lane (`dac8243`, `19ebf88`) and the A32 lane (`35abe97` onward) were ported; to revise.* | plan (finding 13) |
| D-M2 | **arm64 native is the release target**; x86_64 is best-effort/untested. The floor is macOS 14.4 (proposed, owner to confirm). | plan (`docs/40` §0/§5) |
| D-M3 | **Native macOS window decorations first.** The shared in-window menu/wordmark row stays, but AppKit draws the title bar and traffic lights. No frameless window, no emulated buttons, no traffic-light inset, no custom drag/edge resize. | measured (launcher L-M2) |
| D-M4 | The launcher's process layer is selected by `target_os`, not `#[cfg(unix)]`: `linux_process` on Linux, new `macos_process` on macOS (Windows unchanged). The macOS backend uses `proc_listpids` + `proc_pidpath`, `SIGTERM` after a path re-check, and `process_group(0)` + `kill(-pgid)` for build trees. libc has no Apple `kinfo_proc`; do not parse `sysctl(KERN_PROC_ALL)`. | measured (build/tests) |
| D-M5 | Output is `<name>` + `<name>_code.dylib` + `<name>_data`; `constants::engine::MODULE_SUFFIX` gained the `_code.dylib` arm and all fake-engine/test literals now use it. *docs/46: the engine emits `<name>.app/Contents/MacOS/<name>` with the dylib beside it (`pipeline.rs:2409-2471`), as 42 says.* | measured |
| D-M6 | Vulkan driver is **probe first**; preferred KosmicKrisp (conformant) with MoltenVK as fallback, because nxrs requires extensions MoltenVK may not expose. This deliberately differs from psxrs's default. *docs/46: answered by measurement — MoltenVK (43 R1/R16); KosmicKrisp unavailable.* | plan (`docs/40` §5.3) |
| D-M7 | Media uses AVFoundation/VideoToolbox/AudioToolbox; **no FFmpeg in the default macOS bundle**. A missing codec is a separate owner decision with size/licence numbers. | plan (finding 8) |
| D-M8 | Reservations use `mach_vm_region` + `VM_FLAGS_FIXED` (Darwin has no `MAP_FIXED_NOREPLACE`); decommit uses `MADV_FREE_REUSABLE`/`MADV_FREE` (Linux's `MADV_DONTNEED` is not a Darwin decommit). *docs/46: the code has no `mach_vm_region` pre-check; a fixed `mach_vm_map` that fails on collision is the check (`macos.rs:6,250-257`).* | plan (findings 2/3) |
| D-M9 | Packaging has one producer: `scripts/package_engine.py --platform macos`. `docs/40` §9 and CI consume its archive and do not restate the file list. *docs/46: not so today — `scripts/build/build_macos.sh:38-53` is a second producer and `package_engine.py:68-69` still refuses macOS arm64 (F19).* | plan (finding 7) |
| D-M10 | PR CI is unsigned and needs no Apple secrets; notarization lives only in the release job (`APPLE_ID`/`APPLE_TEAM_ID`/`APPLE_APP_PASSWORD` or an API key) and fails closed. | plan (finding 14) |
| D-M11 | Docs bookkeeping is part of each phase: `docs/PORT_PLAN.md`, `docs/INTERFACES.md`, `docs/DECISIONS.md`, `PORT_MAP.tsv`, `docs/env_switches.tsv`, and the launcher checklist. This ledger and the handoff are the macOS record. | plan (finding 15) |

## Waves

`done` = merged/implemented and its gate met on this Mac; `plan` = designed, not started. Engine waves keep the
plan's E-M numbering; launcher waves keep L-M.

| Wave | Phase | Status | Decisions | Evidence / remaining |
|---|---|---|---|---|
| L-M0 | launcher builds on macOS | **done** | D-M4 | The `#[cfg(unix)]` platform gate was the first blocker; the split landed before anything else. `cargo build --release` from `src/launcher` succeeds; `build.rs` resource embedding is a no-op. |
| L-M1 | launcher process/platform layer | **done** | D-M4 | `macos_process.rs` (136 lines) implements `process_path`, `find_running_games`, `request_close`, `detach`, `prepare_tree`, `Tree`. `tests/process.rs` 5/5, `tests/build_stream.rs` 1/1 (cancel kills the tree), `tests/cli.rs` 3/3. |
| L-M2 | launcher window chrome + fonts | **done** | D-M3 | Native decorations via `with_decorations(!cfg!(target_os="linux"))`; `caption::os_draws_caption()` hides the custom buttons/drag/edge resize; menus/wordmark remain. Fonts: `/System/Library/Fonts`, `.../Supplemental`, `/Library/Fonts`, `~/Library/Fonts` (SF, Helvetica, Menlo, Hiragino, Apple Symbols). `tests/ui_scaffold.rs` 8/8. |
| L-M3 | suffixes + data dir | **done** | D-M5 | `_code.dylib` arm; `dirs::data_local_dir()` already resolves `~/Library/Application Support/nxrs`. The fake engine and CLI/relink tests no longer hard-code `.dll`/`.so`. |
| L-M4 | engine discovery + bundle layout | plan (code done) | D-M9 | `release_dir()` and `services/build_paths.rs` are in: the launcher finds `nxrs-engine/` beside `nxrs.app` and resolves a game's `<name>.app` loader. The build-a-title gate is unverified until the engine wave produces the bundle. |
| L-M5 | native menus / update path | plan | — | Decide `.app`/zip shape or explicitly disable with a reason. |
| L-M6 | `.app` + signing | **done** | D-M3/D-M10 | `dist/nxrs/nxrs.app` via `scripts/build/build_macos.sh` + `src/launcher/assets/Info.plist`; ad-hoc signed, `codesign -dv`/`-v` pass, `open` shows the window. |
| L-M7 | launcher CI | plan | D-M10 | `macos-14` job builds/tests/smoke-starts; no secrets. |
| E-M* | *docs/46 note* | — | — | *The E-M rows below are stale: E-M1/2/3/4/5/7/12/13 are in code (see `docs/43` §8 P2-M* and R15–R19); E-M6 phase 2, E-M9, E-M10, E-M11, E-M14 remain (docs/46 F17, F15, F13, F12, F19).* |
| E-M1 | engine crates build on arm64 | plan | D-M1 | Includes the `std::arch` x86-intrinsic audit (finding 9). |
| E-M2 | Mach-O asm boundary | plan | — | Mach-O symbol prefix and section directives. |
| E-M3 | memory + faults | plan | D-M8 | Reservations/decommit as D-M8; `sigaction` + `ucontext` (ARM_THREAD_STATE64). |
| E-M4 | fibers | plan | — | Custom arm64 context switch, not `ucontext`. |
| E-M5 | threads, sampler, process cap | plan | — | No hard affinity: leave threads unpinned; pin tests Linux-only (finding 4). |
| E-M6 | pool write-watch | plan | — | P1 use-sync; P2 `mprotect`+`SIGBUS` re-arm loop. AArch64 has no user-mode single step (finding 1). |
| E-M7 | Vulkan on Metal | plan | D-M6 | Probe required extensions before committing to a driver. |
| E-M8 | audio | plan | — | cpal/CoreAudio is expected to need nothing. |
| E-M9 | input | plan | — | GameController first, IOHID/CoreBluetooth if a title needs them. |
| E-M10 | movie/media | plan | D-M7 | H.264/HEVC/AAC via the system frameworks. |
| E-M11 | control channel + harness | plan | — | `scripts/play.py`: AF_UNIX, `kill`/`os.killpg`, `python3` (finding 16). |
| E-M12 | CLI codegen + link + output | plan | D-M5 | Includes the generated-C `/proc/self/exe` replacement in `cli/src/mods.rs` (finding 6) and `_NSGetExecutablePath`. |
| E-M13 | shader tool | plan | — | `src/shaders/src/xlate.rs` needs a macOS priority arm (finding 10). |
| E-M14 | engine packaging | plan | D-M9 | `package_engine.py --platform macos` is the sole producer. |

## Review findings carried into the plan

The sixteen findings from the 2026-12-09 review are recorded in `docs/40-MACOS-PORT-PLAN.md` §0.1. In short:

1. AArch64 write-watch has no user-mode single step (first write only today).
2. Darwin has no `MAP_FIXED_NOREPLACE`.
3. `MADV_DONTNEED` is not a Darwin decommit.
4. Darwin has no `sched_setaffinity`.
5. The launcher's `#[cfg(unix)]` gate blocked L-M0 until split.
6. Generated mod-marker C reads `/proc/self/exe`.
7. Packaging was described in three places.
8. "Toolchain bits" and codec bundling were unspecified.
9. x86-only `std::arch` intrinsics needed a `target_arch` audit.
10. `xlate.rs` only lowers child priority on Linux.
11. APFS is case-insensitive by default.
12. Hardened-runtime library validation is a release gate, not a given.
13. `oracle`/3DS/web scope was unstated.
14. Notarization secrets were not planned.
15. Docs bookkeeping was missing.
16. `scripts/play.py` is Windows-shaped (`taskkill`, named pipe, `py`).

## Evidence (this session, measured)

Environment: macOS 27.2.1, arm64 (Apple M5), Apple clang 17. Rust was updated from 1.91.1 to stable **1.100.1**
because the workspace requires 1.95 and eframe/rfd 0.37 need the newer toolchain. *(docs/46: rfd is 0.18,
`src/launcher/Cargo.toml:33`; 1.95 is the launcher's `rust-version`, `Cargo.toml:9`.)*

- `cd src/launcher && cargo build --release` - success.
- `cargo test` - **130 passed, 0 failed** across the launcher's unit and integration binaries.
- `cargo clippy --all-targets -- -D warnings` - clean.
- `cargo fmt` - applied; `max_width = 100`, edition 2024.
- Smoke start: `NXRS_DATA_DIR=<temp> ../../target/release/nxrs`, killed by PID. Startup log:
  `start 0.6.0`, data folder, library open `0 games`, `window created`, `gpu Metal Apple M5`; exits on SIGTERM.
- Windowed screenshot: `--screenshot <temp>/shot.png --screenshot-delay 900` exited 0 and wrote an 84 KB PNG
  (the empty-library window, menu row present, native decorations).
- File-size rules: production files are within 200 lines except pre-existing `*_tests.rs` files (206-243 lines,
  not touched by this port); `tests/ui.rs` is 256 lines (pre-existing, over the 250 test limit). New files:
  `macos_process.rs` 136, `mod.rs` 159, `font_files.rs` 139, `build_stream.rs` 116, `cli.rs` 140, `relink.rs` 62,
  `ui_scaffold.rs` 235.
- `.app` wave (L-M4/L-M6, same session): `game.rs` 199 (trimmed under the 200 floor), `macos_process.rs` 139,
  `build_paths.rs` 52 (new), `kept_saves.rs` 179; `cargo test` 130 passed, clippy `-D warnings` and
  `cargo fmt --check` clean. `scripts/build/build_macos.sh` assembles `dist/nxrs/nxrs.app` (+ an
  `nxrs-engine/` copied best-effort) and ad-hoc signs it: `codesign -dv` shows `Format=app bundle`,
  `Identifier=com.chriscoletech.nxrs`, `Signature=adhoc`, `TeamIdentifier=not set`; `codesign -v` passes;
  `open dist/nxrs/nxrs.app --args --library <temp>` logs `start 0.6.0 … window created … gpu Metal Apple M5`
  and the process is killed by PID.

## Open questions

| Id | Question | Status / blocking |
|---|---|---|
| Q-M1 | Confirm the macOS floor (14.4 vs 13.x). | Owner; non-blocking for the launcher. |
| Q-M2 | Driver: probe then pick, or KosmicKrisp up front? | Owner; blocks E-M7 only. *docs/46: answered by measurement — MoltenVK.* |
| Q-M3 | Is x86_64 wanted at all? | Owner; arm64 is the release target either way. |
| Q-M4 | Which title is the Apple Silicon release gate? | Owner; blocks MAC-4…MAC-8. |
| Q-M5 | Does the launcher ship as a bare binary until L-M6, or is `.app` required for the first handoff? | Non-blocking; the binary runs directly. *docs/46: closed — L-M6 is done.* |
| Q-M6 | Are the pre-existing over-limit test files (`model_tests.rs`, `sources_tests.rs`, `library_tests.rs`, `dlc_tests.rs`, `ini_tests.rs`, `tests/ui.rs`) to be split as part of the macOS work? | Out of scope unless the owner asks; recorded, not touched. |

## What is deliberately not done

- No engine source was changed or built; the engine port remains plan-only.
- The launcher's `.app` is done and ad-hoc signed (L-M6), but there is no Developer ID and no notarization.
- No macOS CI job (L-M7).
- No traffic-light emulation, no frameless window: native decorations won (D-M3).
- No push: the branch is local, as instructed.
