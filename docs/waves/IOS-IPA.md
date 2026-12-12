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

## 7. M0: the probe app, and what the simulator cannot do

Built: `src/front/src/probe.rs` (`nxfront_probe_main`: the window as a game's entry opens it, the address-space
and memory report, the engine's device, a test picture), `src/graphics/src/vk/bare.rs` (a present of its own, see
below), `src/cli/src/ios.rs` (the targets, the app's `main`, the static link, `Info.plist`, `legal/`, the ad-hoc
signature, the `.ipa` writer, `ios-probe`) and the `ios-probe` subcommand in `main.rs`.

**Coordination (lead, 2026-12-11):** wave IOS-SIGN-UX owns the identity listing, `--sign <sha1>|none` and its
contract text. Nothing here signs with an identity or adds a signing flag; unsigned is the only output (what
`--sign none` will mean). This wave's `main.rs` change is one module line, one subcommand and one helper.

**Finding 1: the umbrella feature bit.** `vkCreateDevice` was refused on the simulator's GPU ("the 10th flag in
VkPhysicalDeviceVulkan12Features"): the engine asked for `descriptorIndexing` unconditionally, the bit that says the
whole extension is there, while it needs (and checks) four of its features. Corrected in `vk/device.rs`: the bit is
asked for only where the device reports it. A device that reports it (every one so far) is asked as before.

**Finding 2: the engine's renderer cannot come up on the simulator's GPU. This redefines M1.** With the device made,
`Layout::new` refuses it by name:

```text
the shared pipeline layout (6 stage sets of 176 bindings, a pool set of 256 textures / 64 samplers) exceeds this
device's descriptor limits: maxPerStageDescriptorUpdateAfterBindSamplers: needs 384, the device allows 16;
...UniformBuffers: needs 160, allows 31; ...SampledImages: needs 912, allows 31; ...StorageImages: needs 672,
allows 31; maxPerStageUpdateAfterBindResources: needs 1912, allows 62; maxDescriptorSet...SampledImages: needs 992,
allows 155 (and five more)
```

The simulator's Metal device is "Apple iOS simulator GPU", GPU family Apple 2 (MoltenVK's own start-up lines):
MoltenVK reports plain Metal limits there, where on the Mac's GPU it reports 500000 / 1000000 (docs/43 R16). The
layout's 176 bindings a stage set are its structure, not a size to turn down. So no NVN title can draw in the
simulator, NSMBU included: not BC textures, the descriptor limits, and before the first frame. This is the brief's
"what would disprove the plan" case in a stronger form than it named: there is no "first present with stand-ins"
either, because the device object the whole renderer hangs from is refused.

What the simulator still proves, and M0 shows: the UIKit app starts, winit's loop runs, the Metal-layer view inside
winit's view is presented to, the statically linked MoltenVK makes an instance, a device and a swapchain, the app
writes only into its container. For that the probe falls back to `vk::bare` when the engine's device is refused: a
swapchain of its own and a picture drawn with clears, labelled in the log as no part of the renderer.

**M0 acceptance (2026-12-11):**

| Acceptance | Proved by |
|---|---|
| Static libraries for both triples | §3's builds; the probe links from each (`otool -l`: platform 2 `minos 17.0` for the device executable, platform 7 for the simulator's) |
| Other platforms unharmed | after the last change: Linux and Windows `cargo check --workspace --all-targets` finish; macOS tests config 5, front 18, graphics 398, os 228, runtime 72, nxrs-cli 65 (62 at the base + 3 new), none failed; the host build finishes |
| A UIKit app shows a MoltenVK frame in the simulator | `target/release/nxrs-build ios-probe --target ios-sim --outdir build/ios/probe/sim`; `xcrun simctl install`, `launch com.nxrs.probe`, `xcrun simctl io <sim> screenshot build/ios/probe/m0.png`: eight colour bars inside a grey frame and the white block (read; two earlier shots a second apart, `build/ios-probe/m0/m0-sim-1.png` and `-2.png`, have the block in different places). **Through `vk::bare`, not the engine's present** (finding 2). Log: `build/ios/probe/m0-run.log` |
| The same link for a device, an unsigned `.ipa` | `nxrs-build ios-probe --target ios --outdir build/ios/probe/dev`: `nxrs-probe.ipa`, 39.0 MB, 26 entries; `unzip -Z`: `Payload/NxrsProbe.app/nxrsprobe` `-rwxr-xr-x` 67.5 MB, `Info.plist`, `PkgInfo`, `legal/` (19 notices, MoltenVK, libopus, libvpx, dav1d among them), no `_CodeSignature`; `codesign -d --entitlements -`: `Signature=adhoc`, `TeamIdentifier=not set`, `com.apple.developer.kernel.increased-memory-limit`; `plutil -p`: `com.nxrs.probe`, `MinimumOSVersion 17.0`, `UIFileSharingEnabled`, `DTPlatformName iphoneos`, `UIRequiredDeviceCapabilities` |
| A test reads the same back | `cargo test --release -p nxrs-cli ios`: 3 passed (the bundle's plist, notices and entitlement in an ad-hoc signature with a stand-in executable; the `.ipa` read back by `unzip` and `zipinfo` with modes and bytes; the targets' triples) |
| winit or own shell | §6: winit; the probe ran on it (`window: resumed`, `make_window`, `2250x1146 client`: the safe area of a 2622x1206 screen) |

Simulator log facts: page 16384; every size up to 76 GiB reserved anywhere; the macOS layout's fixed regions all
reserved; a 5 GiB window fixed at 8, 16 or 32 GiB refused (the same on macOS: that range is the system's);
`os_proc_available_memory()` answers 0 in the simulator; the app wrote `run.log` and `nxrsprobe.ini` into its
container's `Documents` and nothing else.

Not done in M0: the probe's deliberate fault (docs/47 C2.3); the periodic memory line in a game (C2.5; the probe
has it); the icon; pads, audio session, touch overlay (P5 proper).

## 8. Next step (waits for the lead's answer to the M0 report)

M1 as written cannot be met in the simulator (finding 2). The choices, for the lead:

1. **A Mac Catalyst build as the test vehicle** (`aarch64-apple-ios-macabi`): the same UIKit front end and iOS file
   layout, running on this Mac's real GPU, where MoltenVK has the limits the renderer needs; ad-hoc signed, driven by
   `play.py`. Needs: the Rust target (`rustup target add`), a third set of codec archives, and a MoltenVK for
   Catalyst, which the 1.4.2 release does not ship (slices: iOS, iOS simulator, macOS, tvOS, visionOS), so a source
   build. About two days; proves the whole iOS code path with NSMBU's real picture, but not a device's address space.
2. **The device binary run on this Mac as an "iOS app on Mac"**: the exact `--target ios` output on the real GPU. It
   needs a development signature and a profile that names this Mac, so the personal team and the lead's word.
3. **Straight to M2** (the unsigned NSMBU `.ipa`, built and inspected but not run) and the owner's device.

Recommendation: 3 now (it is what the owner asked for and needs no new vehicle), with `--target ios-sim` kept for
the front end, files and packaging; then 2 as soon as signing is allowed, because it runs the very file the device
gets. 1 only if a signed run stays out of reach.

For M2 the remaining work is P6 for a title: `--target ios|ios-sim` on `build` for a 32-bit title (the entry file
and engine as the static executable, the `code32` module libraries compiled for the iOS triple and signed ad-hoc
inside the bundle, the data folder with `--shaders-from`), P7's writers audit (`astc_bc7.pack`, `pipeline-*.bin`,
captures and the save must leave the data folder), then the checks of docs/47 §F M2.
