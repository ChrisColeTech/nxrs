# IOS-IPA — a native iOS build of a title (phase 2: executing docs/47)

Worktree `/Users/chris/Projects/nxrs-ios-ipa`, branch `IOS-IPA`, base `5ddbac7`. The plan is
`docs/47-IOS-IPA-PORT-PLAN.md` (revised `c3fc503`); this file records what was decided and built, package
by package, and the exact next step. Milestones: M0 (the engine on iOS without a game), M1 (NSMBU in the
simulator), M2 (NSMBU and the probe as unsigned device `.ipa`s). Nothing is signed with an identity; ad-hoc
(`--sign -`) only. Title owned from M1: New Super Mario Bros. U Deluxe, iOS outputs only
(`<title folder>/nxrs-ios/<name>/`); its native build, save and game folder are read-only.

## 1. Downloads and installs (each named before it happens)

| What | From | Why | State |
|---|---|---|---|
| Rust targets `aarch64-apple-ios`, `aarch64-apple-ios-sim` | `rustup target add` | P0 | installed 2026-12-11 (`rustup target list --installed` shows both) |
| MoltenVK 1.4.2, iOS build | `https://github.com/KhronosGroup/MoltenVK/releases/download/v1.4.2/MoltenVK-ios.tar` (the official release asset; if that asset name does not exist, `MoltenVK-all.tar` of the same release), into `build/ios-deps/` | P3: the static library for `ios-arm64` and the simulator | see §4 |
| opus 1.5.2, libvpx v1.14.0, dav1d 1.5.1 sources | the URLs of `scripts/build/macos-deps.sh` (the same versions as the macOS archives) | P4 | see §5 |

No Homebrew install, no Apple account action, no simulator runtime download.

## 2. P1: the cfg classification

199 sites of `target_os = "macos"` in 67 files at the base (docs/47 Appendix A, command 10). The rule:

- **Darwin-common** (the kernel and system libraries iOS shares with macOS: Mach memory, signals, fibers,
  thread policy, clocks, sockets, VideoToolbox, the Metal surface): `target_os = "macos"` becomes
  `target_vendor = "apple"`, which is true for macOS and iOS (device and simulator) and false elsewhere.
  In a file where every site is Darwin-common this is one replace-all edit.
- **Desktop-only** (AppKit, the menu bar, `osascript`/`open`, spawning a process, Homebrew paths): the site
  stays `target_os = "macos"` and iOS gets its own arm (`target_os = "ios"`) or a named refusal.
- **Not built for iOS** (the build tool, the 3DS crates): untouched.

| Crate | Files | Class | Notes |
|---|---|---|---|
| `src/cli` (32 sites), `src/front3ds`, `src/runtime3ds` (9) | 8 | not built for iOS | the tool runs on the Mac; iOS is a cross target chosen by `--target` |
| `src/runtime` (65) | 14 | Darwin-common, all | the simulator has the Mac's address space (docs/47 §B2), so the macOS layout, faults, fibers and profiler apply as they are. The device layout for 64-bit titles is P2's later half and is not a cfg matter |
| `src/graphics` (24) | 11 | Darwin-common, except `vk/device.rs:230` (the Homebrew loader paths: macOS only) and the loader itself, which gets an iOS arm (P3) | `host_window.rs`'s macOS refusal ("needs the front end's main-thread window") is right for iOS too |
| `src/os` (53) | 27 | Darwin-common, except the desktop pieces: `lib.rs:13` (`desk_macos`), `ui.rs:475`, `services/swkbd.rs:378`, `services/oe.rs:321` (the successor's `.app` path), `boot.rs:151` | each desktop piece is read when the iOS compile reaches it and recorded in §3 |
| `src/front` (16) | 8 | mixed: `ctl.rs`, `capture.rs:236`, `lsfg.rs`, `metrics.rs` common; `lib.rs` (the entry and `window_macos`), `help.rs`, `rec.rs`, `capture.rs:197` desktop | the iOS window is P5 |

Cross-platform check before each commit that widens cfgs (docs/47 P1): `cargo check --workspace
--all-targets` for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc` with the do-nothing C tools of
`build/ios-probe/nullcc/` (CI-GREEN's method), and the macOS tests of the changed crates.

## 3. P1: what was done

- **runtime** (14 files): every site widened by one replace-all per file. Both iOS targets checked clean at once.
- **graphics** (11 files): widened, except `vk/device.rs`: the Homebrew loader paths stay `target_os = "macos"`,
  the loader function is not built for iOS, and iOS has its own `vulkan_entry` (§4).
- **os** (26 files): widened, except `lib.rs`'s `desk_macos` (stays macOS) and `services/oe.rs:321` (the successor's
  `.app` path, macOS only, untouched). New `src/os/src/desk_ios.rs`: no dialog can be shown yet, so every caller
  takes its headless path (it logs what it would have shown); the UIKit alerts are P5. `savehome` on iOS takes the
  macOS place for now (`$HOME/Library/Application Support/nxrs`, inside the app's container); P7 moves it.
- **front** (8 files): `window_macos.rs` is now the window on both Apple systems (`lib.rs` includes it under
  `target_vendor = "apple"`); inside it the UIKit handle is taken beside the AppKit one, the menu bar and the
  window-restoration shim are macOS-only, `Task::Quit` ends the process on iOS (UIKit's run loop never returns), a
  `suspended` handler logs and drops held keys, and a finger is the game's touch screen (`WindowEvent::Touch`).
  `menu_macos` and the control pipe's `menu` command stay macOS. `build.rs` compiles `adapter/ios_view.m` for iOS
  with the iphoneos or iphonesimulator SDK.
- **Not touched:** `src/cli`, the 3DS crates.

Proved (2026-12-11):

| Check | Result |
|---|---|
| `cargo build --release -p front -p runtime --target aarch64-apple-ios-sim` and `--target aarch64-apple-ios` | both finish; `libnxfront.a` 290 MB and `libnxrt.a` 29 MB for each |
| macOS `cargo test --release -p runtime -p os -p graphics -p front -p config` | config 5, front 18, graphics 398 (+9 ignored), os 228, runtime 72 (+1 ignored): the same counts as at the base (`build/ios-probe/base-tests.txt`, `after-tests.txt`), none failed |
| `cargo check --workspace --all-targets --target x86_64-unknown-linux-gnu` | finishes (do-nothing C tools: `build/ios-probe/nullcc/cc`, `ar`, `pc/*.pc`, `PKG_CONFIG_ALLOW_CROSS=1`) |
| the same for `x86_64-pc-windows-msvc` | finishes (the null tools take MSVC's `-Fo` and `-out:` forms) |
| `cargo build --release -p nxrs-cli -p front -p runtime` (the host) | finishes |

## 4. P3: MoltenVK

Downloaded as named in §1: `MoltenVK-ios.tar` has only the device slice, so the simulator's arm64 slice comes from
`MoltenVK-all.tar` (the fallback named there). Both SHA-256 equal the digests GitHub's release API reports; the
script checks them (`scripts/build/ios-deps.sh moltenvk`). Archives, sizes and hashes: `src/os/third_party/
IOS-ARCHIVES.md`. Its objects are `minos 15.0`, so the port's deployment target of 17.0 holds. Linked by
`src/graphics/build.rs` (`static=nxmoltenvk`, bundled into the engine's library); `vk/device.rs`'s iOS
`vulkan_entry` builds the `ash::Entry` from MoltenVK's `vkGetInstanceProcAddr`. Not yet run: §7.

## 5. P4: codecs

`scripts/build/ios-deps.sh codecs` built opus 1.5.2, libvpx v1.14.0 and dav1d 1.5.1 for both triples at the first
attempt: every object platform 2 or 7, `minos 17.0`; a second run gave the same six files byte for byte.
`src/os/build.rs` links them by target (`ios-arm64` or `ios-arm64-sim` by the target's ABI). Table and flags:
`src/os/third_party/IOS-ARCHIVES.md`. Not yet run: a movie.

## 6. P5 spike: winit or an own shell — winit

Read in winit 0.30.13 (`~/.cargo/registry/src/*/winit-0.30.13/src/platform_impl/ios/`):

| Question | Answer | Where |
|---|---|---|
| Background and foreground events? | Yes: observers for did-become-active, will-resign-active, will-enter-foreground, did-enter-background, will-terminate and the memory warning, delivered as `resumed`, `suspended` and `memory_warning` | `event_loop.rs:191-253` |
| Safe-area insets? | Yes: the window's inner position and inner size are the safe-area rectangle (`safeAreaInsets`), the outer size the whole screen | `window.rs:159-191,672-683` |
| Can the view's layer be a `CAMetalLayer`? | Not winit's own view (no `layerClass` override), but its `UIView` comes out through the window handle (`RawWindowHandle::UiKit`), and a Metal-layer view of ours goes inside it | `adapter/ios_view.m`; winit itself expects such views (`window.rs:141-146,526`) |
| Does an overlay `UIView` for the pad coexist? | Yes by construction: any subview added to winit's view takes the touches that hit it and winit's view gets the rest as `WindowEvent::Touch`; the Metal view has interaction off | `adapter/ios_view.m` |

Limits found: winit calls `UIApplicationMain` itself and never returns (`event_loop.rs:273-306`), so the process
ends by `exit` (done); it has no `UIScene` support, so no second scene for an external display, and an app without
the scene life cycle is something later iOS versions may warn about or refuse (not measured). The fallback stays an
own shell shaped like nxnative's `main.m:246-273`. The answer is proven only when the probe app shows a frame (§7).

## 7. Next step

P6's packaging half and the probe app (M0): `--target ios` / `ios-sim` in `src/cli` (the iOS clang target, the
static link with `-lc++` and the UIKit frameworks, `package_ios`, the zip, the ad-hoc signature with the
entitlement, `legal/`), then `nxrs-build ios-probe`, run in the simulator, `simctl io screenshot`.
