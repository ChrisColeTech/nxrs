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
| The same link for a device, an unsigned `.ipa` | `nxrs-build ios-probe --target ios --outdir build/ios/probe/dev`: `nxrs-probe.ipa`, 39.0 MB, 25 entries; `unzip -Z`: `Payload/NxrsProbe.app/nxrsprobe` `-rwxr-xr-x` 67.5 MB, `Info.plist`, `PkgInfo`, `legal/` (19 notices, MoltenVK, libopus, libvpx, dav1d among them), no `_CodeSignature`; `codesign -d --entitlements -`: `Signature=adhoc`, `TeamIdentifier=not set`, `com.apple.developer.kernel.increased-memory-limit`; `plutil -p`: `com.nxrs.probe`, `MinimumOSVersion 17.0`, `UIFileSharingEnabled`, `DTPlatformName iphoneos`, `UIRequiredDeviceCapabilities` |
| A test reads the same back | `cargo test --release -p nxrs-cli ios`: 3 passed (the bundle's plist, notices and entitlement in an ad-hoc signature with a stand-in executable; the `.ipa` read back by `unzip` and `zipinfo` with modes and bytes; the targets' triples) |
| winit or own shell | §6: winit; the probe ran on it (`window: resumed`, `make_window`, `2250x1146 client`: the safe area of a 2622x1206 screen) |

Simulator log facts: page 16384; every size up to 76 GiB reserved anywhere; the macOS layout's fixed regions all
reserved; a 5 GiB window fixed at 8, 16 or 32 GiB refused (the same on macOS: that range is the system's);
`os_proc_available_memory()` answers 0 in the simulator; the app wrote `run.log` and `nxrsprobe.ini` into its
container's `Documents` and nothing else.

Not done in M0: the probe's deliberate fault (docs/47 C2.3); the periodic memory line in a game (C2.5; the probe
has it); the icon; pads, audio session, touch overlay (P5 proper).

## 8. M1 (redefined) and M2: NSMBU for the simulator and as a device `.ipa` (2026-12-11)

The lead's decision on §9's choices: 3 now (M2), 2 put to the owner, 1 not started; M1 redefined as "NSMBU starts
in the simulator and stops at the renderer's device check, with the reason logged".

**Built.** `nxrs-build build <package> --target ios|ios-sim` for a 32-bit title (`src/cli/src/pipeline.rs`
`build_a32`, `src/cli/src/cc.rs` `Clang::for_ios`, `src/cli/src/ios.rs`): the output folder is beside the native
one (`<input folder>/nxrs-ios/<name>` or `nxrs-ios-sim/<name>`); everything the app carries is made inside the app
from the start (`<name>.app/<name>` the one executable, `<name>.app/<name>_data` with `code32/`, the RomFS, the
shaders), the generated C and objects in `<name>_build` outside it; each `code32` library is ad-hoc signed where it
lies; the executable is the entry file, the engine and the app's `main`; then the icon (the title's own, two loose
PNGs named in the plist), `Info.plist` (name and version from the control data, `com.nxrs.t<title id>`), `legal/`,
the signature, and for a device the `.ipa` and `build.json`. A 64-bit title is refused by name (docs/47 §B2).
`NXRS_IOS_PROBE` in `Documents/env.txt` runs the probe from the same app (`=fault`: with a deliberate fault at 5 s).
Files (P7): the app's `main` sends the log, the settings file and the save home to `Documents`; the front end's
"beside the game" folder is `Documents` on iOS (captures, `threads.txt`, the 32-bit trace); graphics' caches are
`Library/Caches/nxrs`, started from the build's `shader-variants.tsv` and `pipeline-keys.bin`. On iOS the front
loop logs resident memory and `os_proc_available_memory()` every 10 s.

Commands (keys: `NXRS_PROD_KEYS`; `G` the title folder, `N` the name, both builds 282 s):

```sh
target/release/nxrs-build build "$G/<base>.nsp" --update "$G/<update>.nsp" --target ios-sim \
    --shaders-from "$G/nxrs/$N/$N.app/Contents/MacOS/${N}_data"      # and --target ios
```

**M1: the simulator run** (`build/ios/nsmbu-sim-run.log`, iPhone 17 Pro, iOS 26.0; `xcrun simctl install` of the
3.2 GB app took 8 s):

| Reached | Log line |
|---|---|
| The backed map | `[a32] the guest map is backed at 0x7000000000` |
| Settings in Documents | `settings …/Documents/<name>.ini` |
| The window and MoltenVK | `window: 2250x1146 client`, `[vk] device 0 Apple iOS simulator GPU (Vulkan 1.3.357)` |
| The control socket | `control socket: /tmp/nxrs_ctl_58890` (an installed app binds it: the harness route holds) |
| Caches out of the bundle | `graphics: caches in …/Library/Caches/nxrs` |
| The modules from the bundle | `a32: main: 290467 code entries`, `sdk: 160063 code entries`, `loaded main 0x200000+0xcd1000, sdk 0x1000000+0x941000` |
| Guest code running | `nn::init::Start`, both `DT_INIT` returned, `heap 2.15 GB` |
| The RomFS from the bundle | `fs: RomFS from folder …/<name>.app/<name>_data/romfs` |
| **The stop** | `[RED] nvnDeviceInitialize: no Vulkan device: the shared pipeline layout (6 stage sets of 176 bindings, …) exceeds this device's descriptor limits: maxPerStageDescriptorUpdateAfterBindSamplers: needs 384, the device allows 16; …` at 1.23 s |
| After it | the game reads its null device: `[RED] thread 0x1001 stops: guest fault: read32 at 0x00000010`, `the 32-bit main thread ended`; the app stays up and writes the memory line every 10 s (`resident 247 MB`) |

Nothing in the bundle changed during the run (`find <installed app> -newer <launch>`: 0 files). Written: `Documents/`
`<name>.ini`, `run.log`, `threads.txt`, `trace32.log`; `Library/Caches/nxrs/astc_bc7.pack`, `.idx`,
`shader-variants.tsv`. `build/ios/nsmbu-sim.png` is black, as it must be. The save in that run was under
`Library/Application Support/nxrs`; the app's `main` now sets the save home to `Documents` (`Documents/games/<id>/save`),
in the device build below; not run again in the simulator.

**The probe from the title's app, and a fault** (`build/ios/nsmbu-sim-probe-fault.log`): with `NXRS_IOS_PROBE=fault`
in `Documents/env.txt` the log has `boot: env NXRS_IOS_PROBE=fault (Documents/env.txt)`, the probe's lines and
picture, `the deliberate fault now`, and then nothing: **the engine's own fault report was not written** for this
host fault (the handler is installed, `nxrt::fault::install`; why its report did not come is not found). What did
arrive is the system's crash report, `~/Library/Logs/DiagnosticReports/<name>-2026-12-11-223846.ips`:
`EXC_BAD_ACCESS`, `KERN_INVALID_ADDRESS at 0x10`, thread `probe fault`, frames symbolised. Guest faults do reach
the log (the two red lines of M1). So on a device today: a guest fault is in `run.log`; a host fault is only in the
`.ips`. Open.

**Orientation (the lead's point 3).** The plist's landscape keys are honoured. `simctl io screenshot` saves the
panel's own portrait scan-out whatever the app's orientation; the app was landscape (`2250x1146 client`, a
`2622x1206` swapchain). Rotated a quarter turn, `build/ios/probe/m0-landscape.png` shows the eight bars upright
side by side with the camera housing on the left.

**M2: the device `.ipa`** `"$G/nxrs-ios/$N/$N.ipa"`:

| Check | Result |
|---|---|
| Size | 2,473,681,989 bytes (2.30 GiB): **the `.ipa` itself is over 2 GiB**; 3,230,689,014 bytes unpacked; 11,760 entries; `unzip -tq`: no errors |
| Largest single files | `romfs/Sound/Sound.bfsar` 354 MB, `code32/main.dylib` 238 MB, `code32/sdk.dylib` 100 MB, the executable 67.5 MB: none near 2 GiB |
| Layout | `Payload/<name>.app/`: the executable (mode 755), `Info.plist`, `PkgInfo`, two icon PNGs, `legal/`, `<name>_data/` (`a32.tsv`, `code32/`, `control.nacp`, `exefs/`, `romfs/`, `shaders/`, the icon source); no `_CodeSignature`, no `.ini`, no build folder |
| Platform | executable and both libraries: platform 2 (iOS), `minos 17.0` |
| `otool -L` | executable: `/usr/lib/` libc++, libobjc, libiconv, libresolv, libSystem and 13 system frameworks, nothing else. Libraries: their own `@rpath/<module>.dylib` name and `/usr/lib/libSystem.B.dylib` |
| `dlopen` paths | `a32.tsv`: `code32/main.dylib`, `code32/sdk.dylib`, relative to the data folder, which the app's `main` sets to `<executable>_data` inside the bundle; the simulator run loaded them that way |
| Signatures | all three `Signature=adhoc`, `TeamIdentifier=not set`; the executable carries `com.apple.developer.kernel.increased-memory-limit` |
| Plist | `New Super Mario Bros. U Deluxe`, `1.0.2`, `com.nxrs.t0100ea80032ea000`, `CFBundleIcons` and `~ipad` naming the two PNGs |
| The native build | its files' modification times equal those recorded before the iOS builds (`build/ios/native-before.txt`) |

**Signing order, for whoever signs it for a device** (a tool or `codesign`; nothing here was signed with an identity):

1. Unzip. Sign each code library with the identity: `Payload/<name>.app/<name>_data/code32/main.dylib`, then
   `sdk.dylib` (`codesign --force --sign <SHA-1> <library>`). They are nested code in a place a signer does not
   look by itself (a data folder, not `Frameworks/`): a tool that re-signs only `Frameworks/` and the executable
   would leave them ad-hoc, and the device would refuse to load them (risk I11; the fix is then to move them under
   `Frameworks/`, one line in `a32.tsv`'s paths).
2. Put the profile in as `Payload/<name>.app/embedded.mobileprovision`.
3. Sign the app last, with the profile's entitlements: `codesign --force --sign <SHA-1> --entitlements <from the
   profile> Payload/<name>.app`. This seals every file of the bundle, the data included (11,700 files hashed).
4. Zip `Payload/` again, or install the folder.

## 8b. After M2 (2026-12-12): Frameworks, the fault report, `--sign`, the contract

- **Merged `origin/macos`** (`27e0cea`, wave IOS-SIGN-UX) without conflict. The contract's "iOS builds" needed
  nothing renamed here (`<iosDir>/<outputName>.ipa` was already the output); `--sign` was missing and is added, and
  the section gained what the engine writes (layout, `build.json`, the profile search, `ios-sim`, `ios-probe`).
  `nxrs-build ios-identities` from this branch answers `"build": true`. The launcher against this engine and a
  scratch data folder (`NXRS_BUILD=target/release/nxrs-build NXRS_DATA_DIR=build/ios/launcher-data
  target/debug/nxrs --show-window ios-settings --screenshot build/ios/launcher-ios-settings.png`, read): Settings
  has the iOS tab, "Nothing is chosen yet", and both of this Mac's identities by team. The launcher's tests pass
  (one of that wave's, `never_use_hides_an_identity_until_use_again`, failed once while a title build was using
  every core and passed three times alone: a timing matter of theirs, reported).
- **The code libraries are in `<app>/Frameworks/`** (`a32.tsv`: `../Frameworks/main.dylib`, relative to the
  table's folder, so the loader is unchanged), each ad-hoc signed. Rebuilt and re-run: the simulator reaches the
  same stop (`build/ios/nsmbu-sim-run2.log`: both modules loaded from `Frameworks`, the layout refusal at 1.19 s),
  the bundle unchanged by the run, the save now `Documents/games/0100ea80032ea000/save`. The device `.ipa`:
  2,473,678,236 bytes, `unzip -tq` clean, `Frameworks/main.dylib` and `sdk.dylib`, no `code32`, no
  `_CodeSignature`; all three images ad-hoc, nothing linked outside `/usr/lib` and the system frameworks; the native
  build's timestamps unchanged. Signing order is now: `Frameworks/*.dylib`, the profile, the app.
- **The fault report: cause found and corrected** (`src/runtime/src/macos.rs`). The handler ran, but it took the
  interrupted pc from `thread_get_state` on its own thread, which inside a handler is the handler's own state: the
  pc was in libsystem_kernel's trap, the crash reporter took the fault for one "in another module" and left it to
  the default action without a line (shown by `NXRT_FOREIGN_FAULTS=1`: `fault in another module … at
  libsystem_kernel.dylib+0xb5c`). The pc, sp and fp now come from the signal's own context. After it, the probe's
  deliberate fault in the simulator ends `run.log` with `[nxrt] FATAL: host access violation at 0x1001feb24 (read
  of 0x10)` and the host frames. This was the macOS handler too, so macOS host faults were as silent; macOS tests
  unchanged (runtime 72). Left as it was: the report says "read" for this write (the write flag is not taken from
  the context; `wwatch.rs` reads that flag and was not looked into), and the frames are bare addresses.
- **`--sign <sha1>|none`** (`src/cli/src/ios.rs` `sign_app`, `pick_identity`, `pick_profile`): the identity by its
  SHA-1 from the keychain listing of `iosident` or the build fails; a profile of that identity's team for the
  bundle id, live and naming the certificate, or the build fails; then `Frameworks/*` signed, the profile embedded,
  the app signed with the profile's entitlements, `codesign --verify --deep --strict`, and the team read back. No
  team id or fingerprint is in source or tests. Tests: every refusal (unknown fingerprint, a name instead of a
  fingerprint, expired, not accepted by the keychain, no profile of the team, none for the bundle id, expired
  profile, profile without the certificate, exact app id before a wildcard) and the whole step with a fingerprint
  no certificate has. **The success path has not been run**: see §8a.
- **Docs:** DECISIONS §12, README "An iOS build (experimental)", three rows in `env_switches.tsv`, the contract.
- **Not done:** tests of the title build path and the icon keys; a `play.py` simulator mode; a macOS CI job;
  docs/47's status column.

## 8c. The first runs of the signed app (the lead's, 2026-12-12) and the host-stack correction

The lead signed and ran the `nxrs-ios` Payload app with the owner's personal team; this agent signed, installed and
launched nothing.

- **On this Mac, as an iPad app.** macOS refuses the bare `.app` ("incorrect executable format"). It starts from
  the wrapper layout: `X.app/Wrapper/<name>.app` (the signed app) and a symlink `X.app/WrappedBundle ->
  Wrapper/<name>.app`. Seen by the lead: 60 fps, about 147 draws a frame, sound, for over a minute, and the owner
  saw the window. So the renderer's device does come up through the linked MoltenVK in an iOS process on a GPU
  with argument buffers of tier 2 (docs/47 C2.6's expectation, now seen on the Mac).
- **On an iPad** (10th generation, iPad13,18, A14, 4 GB, iPadOS 18.6): installs and starts, the guest map backed at
  `0x300000000`, `device 0 Apple A14 GPU`, `room to the app's memory limit 2845 MB`, the first present, then at
  2.3 s `[nxrt] FATAL: kernel: host thread for guest thread 0x100b: Resource temporarily unavailable (os error
  35)`. An A14 is under the floor nxnative states (A17 Pro, M1), and the renderer's device came up on it.
- **Cause, by the numbers (not reproduced here: the simulator has the Mac's address space).** Each guest thread's
  host stack was 256 MiB (`src/runtime/src/kernel.rs` `HOST_STACK`, used at the thread's creation; a second
  constant in `fiber.rs`). Handles 0x1001-0x100a are ten threads, 2.5 GiB of stacks; with the 4 GiB guest map that
  is 6.5 GiB before the eleventh, against the roughly 6 GiB an app without the extended-addressing entitlement has
  (nxnative's figure, docs/47 §A3). The guest map at 12 GiB ending at 16 GiB fits the same picture. A free team
  cannot have that entitlement, so the size is the engine's to fit.
- **Correction, iOS only:** `HOST_STACK` is 32 MiB on iOS (8 MiB the host's own below the lifted code,
  `a32::run_thread`; 24 MiB the lifted code's, with the limit it checks itself against); the fibers' constant
  follows. The title makes about 19 guest threads on macOS (handles to 0x1013): 0.6 GiB. Windows, Linux, macOS and
  the web keep their values. Other large reservations on iOS, read: the 4 GiB backed map (needed whole: the
  title's regions span it); the front end's 16 MiB guest-main and probe workers; 4 MiB codec threads; nothing else
  asks for a fixed large range in the 32-bit lane. **How deep the lifted code really goes was not measured**: if
  24 MiB is too little the run stops at the lane's stack limit, and the size is one constant.
- **Two smaller things from the same log, corrected:** the iPad window was 1640x2310, portrait, for a 16:9
  picture: the plist allowed an iPad every orientation; it is now landscape only on both, with
  `UIRequiresFullScreen` (an iPad app that can sit beside another must allow all four). The first log line said
  "not reservable on macOS" on iOS: it now says iOS. Also seen, not changed: `[RED] control socket
  /tmp/nxrs_ctl_533: Operation not permitted` (a device's sandbox has no `/tmp`: the harness route is the
  simulator's only), and `[RED] sampler pool IDs up to 4096 pass the pool set's 640` (the A14's limits give a
  smaller sampler set than the Mac's; not looked into).
- **Rebuilt:** the device output under `nxrs-ios/` (19 s, every object reused): `Payload/<name>.app` and the
  `.ipa` (2,473,680,419 bytes, `unzip -tq` clean), ad-hoc signed as before, ready for the lead to sign and install.

## 8d. After the first iPad picture (2026-12-12): BC textures, the pictures a device leaves, signing facts

**The iPad run of `a0e0e9c`** (the lead's; log `…/scratchpad/ipad-docs/run3.log`): the stack correction held:
over a minute, landscape, sound, about 38 frames a second. The owner sees only the background; everything else
is black. The log names why: `format BC1_RGBA / BC3 / BC4 / BC5 / BC7 … is not supported by the device` (an A14
has ASTC and ETC only) and 230 zero stand-ins for the textures that then had no image.

- **BC textures decoded on the CPU** (`src/graphics/src/tex/bcdec.rs`; docs/47 C2.1 said this decoder did not
  exist). Where the device lacks a BC format the image is made RGBA8 (sRGB or signed as the format is) and its
  blocks are decoded when they are uploaded: in the upload from the texture's storage (`vk/image.rs`
  `decode_parts_of`, beside the 3-component expansion) and in a buffer-to-texture copy (`vk/exec.rs`
  `COPY_B2T`, from the game's memory). BC4 comes out (r, 0, 0, 1) and BC5 (r, g, 0, 1), what sampling the block
  format gives, so no shader changes. Not converted: a texture-to-buffer copy of such a texture (a red line),
  and BC6H (no decoder; not among this title's formats).
  - *Why this and not a transcode to ASTC:* the engine has no ASTC encoder (it only decodes ASTC, on the GPU),
    and an encoder is a project of its own; RGBA8 is what every device has and what the ASTC path already ends
    in. *Cost:* 4 to 8 times the memory of the blocks. The iPad had 2.8 GB of room at start; what this title's
    BC textures come to decoded is not known until the run's memory lines say.
  - *Proved here:* `cargo test --release -p graphics --features gpu-tests --test bcdec` on this Mac's GPU: random
    blocks of BC1, BC2, BC3 (within 3 of 255, the rounding the formats leave open), BC4, BC5 (within 2) and of
    each of BC7's eight modes (exact) against the GPU's own decoders; BC7's three-subset partition table was
    read off the GPU's decoder by the test that now holds it. *Not proved:* the two integration points in a
    running game. `NXGFX_BC=decode` turns the path on where BC exists, so the lead's "iPad app on Mac" run can
    show the decoded picture on the Mac before the iPad.
- **The sampler line** (`sampler pool IDs up to 4096 pass the pool set's 640`): the A14 allows 1024 samplers a
  stage; the layout's own take 384, 640 are left for the game's pool. A sampler the game registers at an ID of 640
  or more is refused with `sampler ID <n> past the pool set` and not written (`vk/tables.rs` `reg_samp`). The
  iPad log has no such line: this title's pool is 4096 wide and it registered no ID that high in that minute.
  Nothing changed; if the line ever appears, textures drawn with that sampler are the casualty.
- **Speed, from the same log, not pursued:** the slow-frame lines say `GPU 6.9-7.7 ms (2 submissions)`, `the
  replay thread busy 2.8 ms, idle 55.3 ms (idle: the frame waited for the game, not for the replay)`. So at
  those frames the renderer and the GPU were waiting for the game's own threads: the lifted code on the A14's
  cores, not the GPU, is what holds it under 60. Two submissions a frame against the Mac's one was not traced.
- **Pictures from a device:** `NXRS_SHOTS=10,30,60` in `Documents/env.txt` writes the presented picture to
  `Documents/captures/shot-0010.png` (and so on) at those seconds (`src/front/src/lib.rs`, iOS). The control
  socket is in the app's own temporary folder on a device (`$TMPDIR`; the simulator keeps `/tmp`, whose path fits
  a socket address and is the Mac's), so the red line goes; nothing outside the app can reach it there.
- **Signing facts (the lead, 2026-12-12).** The team the first runs were signed under is the owner's work
  account's and is not to be used again; runs are now under the owner's personal-account team, chosen by the
  lead, a paid team with a wildcard profile (docs/47 §D1 rewritten; no team id or fingerprint is written in these
  documents, in source or in tests). `--sign` already took a wildcard profile of the chosen team (the exact app id
  first); the app's own `application-identifier` entitlement is now written as the concrete `<team>.<bundle id>`
  instead of the profile's `<team>.*`. Still not run with a real identity by this agent.
- **The bundle id collides across teams: a proposal, nothing changed.** An explicit bundle id can be registered
  by one Apple team only, among all teams. `com.nxrs.t<title id>` is the same for everyone, so with free teams
  (no wildcard profile) the second person to build a title would be refused its app id.

| Option | Bundle id | Consequence |
|---|---|---|
| A (recommended) | `<prefix>.t<title id>`, the prefix a launcher setting (Settings > iOS) passed as `--bundle-prefix`, default `com.nxrs.<team id in lower case>` when signing with an identity and `com.nxrs` when unsigned | Unique per team with no typing; a sideloading tool that rewrites the id of an unsigned `.ipa` keeps working. The app's data (save, settings, in `Documents`) belongs to the bundle id on the device: an install under a new id is a new, empty app beside the old one, and the save has to be copied across in the Files app. So the id must not change between builds of one user: it follows the team, not the build |
| B | `com.nxrs.<random per-user element>.t<title id>`, generated once and kept in `library.json` | Unique without naming the team; but a second Mac of the same person gets another id unless the library moves with it, and then the same save problem |
| C | Keep `com.nxrs.t<title id>` and require a wildcard profile | Works only for paid teams |

  Reinstalling under the same id and team keeps `Documents`; the save's place inside it
  (`Documents/games/<title id>/save`) does not depend on the bundle id, so a copied `Documents` works under any id.

## 8e. Controls (2026-12-12): the on-screen pad and controllers, first form

Owner, through the lead: the iPad build had no on-screen pad and no controller support; finish the plan.

- **Built** (`src/front/adapter/ios_pad.m`, `window_macos.rs`, `build.rs`; `GameController` in the link):
  - *The on-screen pad*: a view over winit's view with a left stick, A B X Y in the Switch's places, L, ZL, ZR, R,
    minus and plus, laid out inside the safe area from the short side of the screen. It takes only the touches that
    land on a control (`pointInside`); every other touch still reaches winit's view and is the game's touch
    screen. Multi-touch: each finger holds the control it began on.
  - *Controllers*: every `GCController` with an extended gamepad, by position as a Switch pad (the right face
    button is A, the bottom one B), both sticks, shoulders, triggers, the D-pad, menu as plus and options as minus.
    The on-screen pad hides while one is connected (`NXRS_IOS_PAD=1` in `Documents/env.txt` keeps it, `=0` never
    shows it).
  - *How it reaches the game*: the window module reads the state each tick (`nxrs_ios_pad_state`) and gives it to
    the input layer as player 1's buttons and sticks beside the keyboard's (`nxos::input::set_keyboard`). So it is
    one player, as the keyboard is. The screen is kept awake (`idleTimerDisabled`). `resumed` gives the focus back
    after a suspend (nothing else did, so keys and pad would have stayed dead after the first trip to the home
    screen).
- **Proved here:** in the simulator, the probe app with `NXRS_IOS_PAD=1`: `build/ios/pad.png` (read: the stick
  bottom left, the four face buttons bottom right, L ZL top left, ZR R top right, minus and plus top centre, over
  the test picture); the log's `controls: 1 controller(s) connected; the on-screen pad is shown` (the simulator
  counts a controller of the Mac's, which is how the hiding was seen to work without the switch).
  **Not proved:** a touch pressing a button in a game, a real controller's buttons, the stick's feel: the lead's
  device run.
- **Departures from docs/47 P5, said plainly:** this is not the `gc_apple.rs` backend of the plan. It is a shim
  in the front end feeding the keyboard's path: one player, no rumble, no motion, no per-controller slots, and
  macOS gets nothing from it (macOS still has no pad backend). No gear and no menu (Frame Rate, FPS counter, Quit
  stay in the `.ini`); no right stick or D-pad on screen; no audio-session set-up (cpal's default session played
  sound on the iPad, per the lead's log); no thermal state.

## 8g. The black models on the iPad (2026-12-12, a second agent): views of decoded textures, and two more

**The lead's run of `2937f1d`** (`…/scratchpad/ipad-docs/r4/run.log`, `captures/shot-0040.png`, `shot-0070.png`,
read): over 70 s, the 2D layer right, every 3D model black or dark and flat. The log: 110
`[mvk-error] VK_ERROR_FORMAT_NOT_SUPPORTED: VkFormat VK_FORMAT_BC3_UNORM_BLOCK / BC1 / BC5 / BC4 / BC7`, five
`[RED] a view of a R8G8B8A8_UNORM image as BC…_BLOCK has no usage the image allows (storage)`, and 267
`Render pipeline compile failed … Function requires stage_in attributes but no descriptor was set`.

**Reproduced on this Mac** with a macOS build of the title made from this branch in a folder of its own
(`<title>/nxrs-ios-mactest/<name>`, never `nxrs/`; `nxrs-build build … --outdir`) and `NXGFX_BC=decode`:
`build/play/20261212-110059-bc-decode-before` stops at the first such view with Metal's own words, `source texture
pixelFormat (MTLPixelFormatRGBA8Unorm) not compatible with texture view pixelFormat (MTLPixelFormatBC3_RGBA)`.

| Cause | Where | Correction |
|---|---|---|
| **1. A texture view that names its format.** The game registers its model textures through views with a format set (1075 `nvnTextureViewSetFormat` in a minute; the 2D layer's textures have none). `raw_view_format` took the view's format, the BC one, for an image that is RGBA8: the device refuses the view (the mvk line), the slot is never written, the shader samples the zero stand-in: black. | `vk/image.rs` `raw_view_format` | a view of a decoded image is of the decoded format, sRGB or not as the view asked (`tex::bcdec::Bc::decoded_view_format`) |
| **2. The GPU deswizzle took decoded textures.** Seen only once cause 1 was gone (`build/play/20261212-110603-bc-decode`, sheet read: text, the tree's bark and the ground in 4-texel stripes): a texture of 256 KiB or more is deswizzled by a compute pass and its *blocks* copied into the image as if they were RGBA8 texels. On the iPad's picture this is the flat dark tower and hills. | `vk/image.rs` `gpu_deswizzle_ok` | not for a decoded image: it is deswizzled and decoded on the CPU (`decode_parts_of`) |
| **3. The prewarm built pipelines no draw can use.** The key file's keys carry no vertex layout and no blend state; on MoltenVK both are inside each pipeline, so every key was built without a vertex layout, refused by Metal (the 267 lines, 16 s of compiles at the start) and could match no draw anyway. Not a cause of the black. On the Mac's native build the same keys were skipped only because their shaders are not on disk. | `lib.rs` `prewarm`, `vk/pipe.rs` `disk_keys_buildable` | not run where the vertex input or the blend trio is not dynamic state; one log line says so |

**Proof here.** After the three: `build/play/20261212-111053-bc-decode` (`NXGFX_BC=decode`) against
`build/play/20261212-110146-bc-off` (the same build without it), both sheets read: the title with its logo and
"Press L + R to start", the file select, "Is this OK?", the castle, the airship, the same route at the same
seconds. Pixel by pixel (`scratchpad/tools/cmp.py`, the harness's PNG reader): the still screen `02-after_start`
(file select) differs in 0.14% of its pixels by more than 8 of 255, mean difference 0.07; `03-menu_1` 0.9% (Mario
is animated); the others are moving scenes. No red line, no Metal assertion in the 60 s with decode on: on a Mac
with decode forced, any block-format view of a decoded image stops the run, so none is left on this route.
Tests: `a_view_of_a_decoded_image_never_names_a_block_format`,
`disk_keys_are_built_ahead_only_where_vertex_input_and_blend_are_dynamic`; graphics 403 passed (398 at the base),
`--features gpu-tests --test bcdec` 3 passed. **Not proved:** the iPad's picture, and that no mvk BC line is left
there (the Mac has BC formats: a stray format *query* would not show here; the only places found that hand a BC
format to the device were these views).

**The on-screen pad's size (the owner, from the iPad: it works, it is too big).** Its unit was a tenth of the
screen's short side: a face button 123 points across on the iPad, 59 on an iPhone. Now in points, the same on
every device: a face button 64 points, the stick's base 136, times `NXRS_IOS_PAD_SIZE` percent (50 to 200), less
only where the safe area cannot hold it; `NXRS_IOS_PAD_OPACITY` percent (10 to 100); both in `Documents/env.txt`
until the gear menu sets them (`nxrs_ios_pad_set_look`). Both clusters sit in the bottom corners of the safe area,
the shoulders above them, minus and plus beside them at the bottom. Read: `build/ios/pad-iphone.png` (iPhone 17
Pro) and `build/ios/pad-ipad.png` (iPad (A16): the simulator shows the landscape app scaled into its portrait
screen, so the picture's points are 0.7 of real ones).

**Slip.** `rustfmt` on `src/graphics/src/lib.rs` formatted every module it names (70 files). The 65 untouched
ones were restored with `git checkout`, `vk/image.rs` and `vk/pipe.rs` restored and edited again, the module order
in `lib.rs` put back by hand; the commit's diff holds only the intended lines. A crate root is not given to
`rustfmt`.

## 8h. The iPad after §8g: out of memory, not formats (2026-12-12)

**The lead's run of `a36881e`** (`…/ipad-docs/r5/run.log`, `captures/shot-0040.png`, `shot-0070.png`, read): no BC
line and no view line left, some model textures there (Toad's head), most models, the furniture and the near
pillars black, the title's background gone. The log names it, and it is not a format:

- `[mvk-error] VK_ERROR_OUT_OF_DEVICE_MEMORY: vkAllocateMemory(): Could not allocate VkDeviceMemory of size
  268435456 bytes`, first at 12.7 s, 319,145 lines by the end; then the engine's own consequences, each a kind of
  black: `allocation pool (… bytes): Out of memory` (a memory pool with no buffer: `uniform bank … is in no memory
  pool: zeros bound`, lights and material colours zero), `a draw with no render target bound … skipped` (12.8 a
  frame: the title's background), `its slot names texture ser…, which has no image now … a zero stand-in is bound`.
- The memory lines: `room to the app's memory limit` 2844 MB at the start, 1046 MB at 10 s, 341 MB at 20 s, 254 MB
  at 70 s. With less than 256 MiB left, a 256 MiB block cannot be had, and every allocation that needed a new
  block failed, a 4 KiB pool included. The run before (r4) had 112 MB left and only looked better because its
  textures were not decoded.

| Where the memory went | Seen | Correction |
|---|---|---|
| **MoltenVK's pipeline cache.** Its content is the generated Metal source of every pipeline's shaders: `pipeline-cache.bin: 246938680 bytes loaded` in r4, `418750519` in r5 (127 MB on this Mac after five short runs of 172 pipelines), held by the driver for the life of the cache. And it saved nothing: with 419 MB loaded, r5 still spent 26.5 s making 197 pipelines (the time is Metal's compile, which Metal caches itself). | r4, r5 logs | On iOS the driver's cache is not used: no file read or written (an older one is removed), pipelines made without a cache object (`vk/pcache.rs` `on`; `NXGFX_PCACHE=1` / `=0` either way) |
| **Blocks of 256 MiB.** The allocator asks the device for 256 MiB at a time (and image arenas the same): the last quarter gigabyte of room is unusable, and the failure is total. | the mvk line's size | Where memory is small (`vk::small_memory`: iOS, or `NXGFX_SMALL_MEM=1`): every texture and buffer has device memory of its own, of its size (`image_scheme`, `buffer_scheme`), and image arenas are not used. Smaller blocks were tried first and did nothing: gpu-allocator 0.27.0 ignores the sizes it is given (`Allocator::new` stores `AllocationSizes::default()`), so `NXGFX_VK_BLOCK_MB` has no effect on any host either (reported, not changed) |
| **Spare chunks.** 32 staging chunks (256 MB) kept after the big uploads, up to 4 scratch chunks (256 MB). | `staging 32 = 256 MB` | 12 and 1 where memory is small (4 staging chunks made 130 new ones a second: the submissions in flight pass about that many among themselves) |
| **BC4 and BC5 decoded into four bytes a texel.** `uploading texture ser96 (1024x1024x63 format 0x49, 31 MB) took 1.19 s`: a 63-layer BC4 array, 252 MB as RGBA8. | r5 log | BC4 is decoded into `R8`, BC5 into `R8G8` (signed where the format is): 63 MB for that array. Sampling gives the same (r, 0, 0, 1) and (r, g, 0, 1) as the block formats, so nothing else changes (`bcdec::decode_packed`) |

**Added for the next device log** (the lead's request): one line per NVN format the device lacks and what its
images are made as, at the first texture of the format (`format substituted: NVN 0x49 BC4_UNORM_BLOCK … its images
are R8_UNORM (decoded on the CPU at upload)`; the depth fallbacks too), and the memory line now says how many
blocks the allocator holds and the largest. This title's formats, from the Mac run with decode on: BC3 0x44, BC4
0x49, BC1 0x42, BC5 0x4b, BC7 0x4d, BC5 signed 0x4c.

**The A14's format table against this title, from the two device logs:** the only refusals in r4 were the five BC
formats (`format … is not supported by the device` never appears for another; a refusal is always a red line), and
r5 has none. Depth: r4 has no `no render target` line at all, so the title's depth targets (NVN `0x34` and `0x32`
in r5's lines) were made there before memory ran out (24-bit depth falls to the device's 32-bit float on every
Metal device, the Mac included). So no format is left unanswered; a "pretend to be an A14" switch for formats would add
nothing the decode switch does not already give, and was not built. What the Mac could not show is the memory
limit, and `NXGFX_SMALL_MEM=1 NXGFX_PCACHE=0 NXGFX_BC=decode` now runs the Mac build with the device's sizes.

**Proof here** (the macOS build of §8g's folder with those three switches, `build/play/20261212-115617-ios-like`,
82 s, sheet read: title, file select, "Is this OK?", the castle, the airship, the tree, the acorns, all textured
and lit, no red line but the exit's): the allocator holds `503 MB in blocks (856 blocks, the largest 64 MB), 503 MB
allocated`, where the same route without the switches holds `896 MB in blocks` for 549 MB allocated
(`20261212-110146-bc-off`) and with decode alone 896 MB for 453; staging 12 chunks kept, 16 made in all (with 4
kept: 9,936 made in 76 s, `20261212-113118-ios-like`); the last pacing lines 60.0, 59.3, 56.8, 60.0 FPS. Two runs
of this configuration give the same still screen to the pixel; against the run without the switches the file
select differs in 1.3% of its pixels, all of them the pulsing cursor brackets and the drifting clouds (crops
read). Tests: `the_cache_is_not_used_on_ios_unless_asked_for`, `small_memory_is_ios_or_the_switch`, BC4 and BC5
packed in `bc4_and_bc5_ramps_and_the_level_layout`, the view test with `R8` and `R8G8` images; graphics 405
passed, `--features gpu-tests --test bcdec` 3 passed.

**Controllers and the whole pad, in the same build** (docs/47 P5; §8e's first form is gone):

- *`src/os/src/input/gc_apple.rs` and `gc_apple.m`*: Apple's GameController framework behind the surface the
  input thread reads XInput's users through (`xinput::state` / `rumble` on Apple targets), for macOS and iOS:
  four slots, a controller keeps its slot while connected, values taken in the framework's handler on a queue
  of the shim's; buttons by position; home; rumble through CoreHaptics (the low motor on the left handle, the
  high one on the right, one continuous event each whose intensity follows the game's). So slots, the button
  layout, press-to-join, merge and the rumble settings are the ones every host has, and the Mac build has
  controllers. Not built: motion (the axes' signs need a pad to check against), lights, adaptive triggers.
  The game's link names GameController and CoreHaptics on both (`cc.rs`, `ios.rs`). Tests (pure mapping):
  `face_buttons_keep_their_positions`, `every_other_button_reaches_its_place`,
  `triggers_and_sticks_are_scaled_and_held_to_their_range`,
  `an_empty_slot_is_xinputs_not_connected_and_a_pad_without_haptics_is_quiet`; os 232 passed (228 at the base).
  **No controller was connected to this Mac** (`nxinput list`: four empty users, backend
  `GameController.framework`): nothing of it is proved on hardware, on either system.
- *The on-screen pad* (`front/adapter/ios_pad.m`, rewritten): both sticks, the D-pad (one region: a finger
  sliding over it changes direction, diagonals included), A B X Y, L ZL ZR R, minus and plus, in the bottom
  corners; it no longer reads controllers, only counts them to hide its controls. *The gear* (top centre,
  always there): a menu made again at every open with Frame Rate (the macOS menu's rows and setter,
  `menu_macos::items` / `pick`, now built on iOS too), On-Screen Pad (show, size Small / Normal / Large /
  Larger, opacity 100 / 70 / 40 / 20%, kept in the app's defaults; `Documents/env.txt` still wins at start),
  and Quit. No FPS counter row: the engine has no FPS overlay to switch, and a row that does nothing is not
  shown. Read: `build/ios/pad-iphone.png`, `build/ios/pad-ipad.png` (probe app, both simulators). **Not
  proved:** a tap on the gear (the simulator cannot be tapped from here), the D-pad and right stick under a
  finger.

**Not proved:** that the iPad now stays inside its limit. The game's own memory is most of the footprint and is
not this layer's to shrink; the next log's `room to the app's memory limit` lines and `memory:` line say how much
is left. If it is still short: the sharp upscale's three 24 MB images (`upscale` ini key), the 475 pool mirrors
(154 MB), and the 1.33x of mip chains decoded whole are the next places.

## 8i. The lost device at 18 s (r6), and the rest of P5 and P7 to P10 (2026-12-12)

**The lead's run of `f49ffbe`** (`…/ipad-docs/r6/run.log`, 591 lines): memory held (room 1270 MB at 10.5 s, no
allocation failure, the 399 MB cache file removed), the GPU's time a frame as in r4 for the same scenes, and then
at 18 s, just past frame 600: `Lost VkDevice after MTLCommandBuffer … execution failed (code 9): Invalid Resource`.

- **Not reproduced here.** The Mac configuration of §8h ran clean again under Metal's API validation
  (`MTL_DEBUG_LAYER=1`, `build/play/20261212-122021-mtl-debug`, 70 s, "Metal API Validation Enabled", no assertion).
  No Vulkan validation layer is installed on this Mac.
- **What the game does at that frame** (the Mac log of the same route, frame 650): the first scene change after
  the logos; images of the old scene go (`texture pool: 1 slot(s) of an image that goes now name the zero
  stand-in`), memory pools are finalized, the next scene's textures arrive.
- **The cause as reasoned, not proved.** `f49ffbe` gave every *buffer* device memory of its own. A buffer in an
  allocator block outlives its `free`: the block's one Metal buffer stays while anything else is in it, so a
  binding that still names the freed range (a slot of the update-after-bind stage sets that no draw reads any
  more) names a live object. A buffer of its own is gone at its free, and with MoltenVK's Metal 3 argument buffers
  Metal refuses a whole command buffer whose argument buffer names a dead resource: Invalid Resource. Images are
  not in question the same way: an image's Metal texture always was its own, in r4 and r5 too, and their release
  is deferred past their last use. r4 and r5, with buffers in blocks, went through the same scene change.
- **Correction:** buffers keep their blocks; only images have memory of their own where memory is small
  (`vk::own_memory`). The Mac figures for it (`build/play/20261212-122750-ios-like`, 82 s, on route, no red line,
  the file select equal to the earlier run's but for 0.05% of its pixels): `945 MB in blocks (702 blocks, the
  largest 256 MB), 503 MB allocated`: the textures' 305 MB exact, and 640 MB of blocks for 198 MB of buffers.
  **That slack is the price of this correction** and is back inside the iPad's limit: r6 had 1270 MB of room at
  10.5 s with buffers of their own, so about 830 MB is expected now. If that proves too little, the next form is
  buffers of their own that are never handed back but kept for reuse by size, so a stale binding still names a
  live buffer. The engine's stale bindings themselves are not hunted down here (they are harmless with blocks on
  every host, as they always were); reported.
- **If the device is lost again**, the four changes of §8h are each switchable from `Documents/env.txt`, to be
  tried one at a time in this order (each line alone, the others at their defaults):

  | Run | `Documents/env.txt` | Puts back |
  |---|---|---|
  | 1 | `NXGFX_OWN_MEM=none` | images in 256 MiB blocks too (r5's allocation; may run out of memory again later, but says whether own memory is the cause) |
  | 2 | `NXGFX_BC_PACK=0` | BC4 and BC5 as RGBA8 |
  | 3 | `NXGFX_SMALL_MEM=0` | everything of small memory: blocks, arenas, 32 staging and 4 scratch spares |
  | 4 | `NXGFX_PCACHE=1` | the driver's pipeline cache (in memory and on disk) |

  `NXGFX_OWN_MEM=all` is `f49ffbe`'s behaviour, to confirm the cause if run 0 (no line) stays up.

**The rest of P5** (in the same build):

- *Audio session, background, thermal state* (`front/adapter/ios_app.m`, `window_macos.rs` `ios_app`): category
  Playback, a 5 ms buffer asked for, activated before the game's sound opens; an interruption's end activates it
  again and the engine opens its output again (`media::sink::reopen_output`). The game is **held** while the app
  is not active or is in the background (`hold_wanted`): its clock stands (`clock::set_hold`), it stops at its
  next present (`nvn::window::set_held`: nothing is drawn in the background, where iOS ends an app that uses
  the GPU), its sound is silent. This is the web build's pause, used as it is. The thermal state is logged at
  start and at each change (critical in red); nothing is throttled on it. Safe area: the pad lays itself out
  inside it; the picture is the window's (letterboxed by the present as on every host). Idle timer: off.
  *Proved in the simulator* (`build/ios/probe-lifecycle.log`): `audio session: Playback, 48000 Hz, I/O buffer 2.7
  ms (5 ms asked)`, `thermal state: nominal`, `app: no longer active: the game is held …`, `app: active again: the
  game runs again` around a trip to Settings and back. *Not proved:* a game held and resumed on a device (the
  probe has no guest), an interruption, sound after one. Known and left: while held, the audio renderer still
  renders (silently), so music is further along than the picture on return.
  Tests: `the_game_is_held_unless_the_app_is_active_and_in_front`,
  `thermal_states_are_named_and_only_critical_is_red` (front 20 passed).

**P6 to P10:**

- `--sign <sha1>` without `--target ios` (or with `web`, `ios-sim`) is refused before anything is built, exit 2,
  one line (`ios::sign_goes_with`; seen: `nxrs-build: error: --sign … without --target ios: …`). Contract updated.
- Tests of the title build path and the icon: `a_titles_app_names_its_id_its_libraries_and_what_was_built` (the
  bundle id from the title id, `Frameworks/<module>.dylib`, `build.json` for a device, a simulator and a signed
  build), `the_icon_keys_name_the_files_add_icon_writes` (the plist keys with and without an icon; on macOS
  `add_icon` on a picture gives 120 and 152 pixel PNGs and the finished bundle's plist lints),
  `sign_with_an_identity_is_for_a_device_build_only`. The pipeline now takes these from `ios.rs`
  (`title_bundle_id`, `CODE_FOLDER`, `library_paths`). nxrs-cli 77 passed (74 before).
- Harness: `play.py --ios-sim <device> --exe <the ios-sim build's .app>` (`scripts/play_sim.py`): install,
  launch through `simctl launch --console-pty` with the game's variables as `SIMCTL_CHILD_*`, the app's PID from
  the simulator's `launchctl list`, then everything as for a macOS game (the control socket is
  `/tmp/nxrs_ctl_<pid>`, metrics and pictures in the run folder). One run: `build/play/20261212-121247-sim`
  (NSMBU, iPhone 17 Pro): log captured, `--metrics=1` and the run folder's metrics files, `gfx` / `counters` /
  `press` answered over the socket, the stop at `nvnDeviceInitialize` in the anomaly table, the app gone
  afterwards. `scripts.test_play`: 24 tests (3 new).
- CI: job `apple` in `.github/workflows/ci.yml`, only on `workflow_dispatch` with the `apple` box ticked:
  `cargo check` of front, runtime and the build tool for macOS, of front and runtime for both iOS triples, the
  build tool's iOS tests, the controller mapping and the hold tests. The file parses and each command ran here;
  **it has not run on a hosted runner** (its Xcode and Homebrew are not known from here).
- Docs: docs/47 has a status table at its head; README's iOS section says what has and has not been seen on a
  device; the contract has the `--sign` refusal; `env_switches.tsv` has the new switches by hand (the table's own
  `--check` fails with 81 problems at the base, not touched).

## 8j. Frame rate and memory on the iPad, measured (2026-12-12, a third agent)

**Order changed by the owner mid-wave:** he played `afefd19` on the iPad, levels load, "the frame rate makes it
unplayable". Frame rate first, memory second. The lead's script signs with the owner's personal identity, installs
and runs (`…/scratchpad/device-run.sh <label> <seconds> [env line]…`); a relaunch-only copy without signing or
install is `…/scratchpad/t3/device-rerun.sh`. Runs are in `…/scratchpad/ipad-docs/perf1` … (`run.log`, `captures/`).

**Tools added for a device, all in the log** (a device returns nothing else):

| Line | Switch | What it says |
|---|---|---|
| `threads:` every 5 s | always on iOS; `NXRS_MEMORY_LINE=1` on macOS | each thread's CPU a second, its share on performance cores (`proc_pidinfo` per-thread counters, a private flavor: "unknown" where refused), its priority |
| `memory …; footprint …` every 10 s | the same | the footprint and the kernel's parts of it: anonymous in memory, compressed, the rest (what the GPU's driver holds), file pages outside it |
| `hostsample:` every 10 s | `NXRS_SAMPLE=1` or thread-name prefixes | where a thread's time goes by module and function, on a core and waiting (`runtime/src/hostsample.rs`). The CPU profiler (`profile=1`) cannot say this for a 32-bit title: its code is in module libraries and every sample reads as the last SVC |
| | `NXRS_OPTIONS="key=value …"` | ini options for one run from the environment (`Documents/env.txt`) |
| | `NXRS_KEYS=…` (existed) | timed input: the route a device run plays. `15:L+R,21:A*9/4,60:A*10/8,150:Right~2*30/8,153:A*30/8,155:Right+A~0.8*30/8,157:Right+A~0.8*30/8` is the harness's route (A only until the world map) |

**The first account (perf1, before any change; route reached Acorn Plains-1 at about 255 s, pictures read).**
Frames a second: title 58-60, file select 52-54, the opening 32-42, the flight 33-36, the course 25-35 (p95 38 ms).
In the course: the guest's main thread 700-850 ms of CPU a second, 97% on performance cores, priority 31: about 24 ms
a frame, where the same thread on this Mac (M5) needs 6.8 ms. The replay thread 280-340 ms/s; GPU 23 ms a frame in
two submissions. **Not the cause:** core type or priority (every busy thread but the five translate lanes ran on
performance cores), heat (nominal), tracing.

**Cause 1: the 32-bit run loop** (`runtime/src/a32/run.rs`). Every entry into generated code asked three
`HashMap`s and the code table with the standard keyed hash and read the clock for the stall watch. The sampler on the
iPad (perf2): of the main thread's 91% on a core, `mach_absolute_time` 27%, hashing 18%, the loop itself 13%, the
game's own code (`main.dylib`) 16%. On the Mac the same shape (clock 18 of 49). **Correction:** one table by
address with a multiplicative hash (`a32::code::AddrMap`), asked once per entry; the stall watch reads the clock
once in 64 entries (`STALL_EVERY`), SVCs and host calls only mark themselves. Behaviour is the same on every host;
32-bit titles get faster on all of them. Mac, same course, same seconds: the main thread 395 → 246 ms/s, on a core
49% → 27% (`build/play/…-samp2` and `…-fix1`, both on route). iPad: the title a steady 60.00 with p95 18.4 ms
(perf3), the main thread in the opening 400-540 ms/s where it was 730-890 (perf4).

**A freeze the owner saw (perf3), and what it is.** The blind route of perf1 pressed Right and A; with the menus
now faster it chose a two-player mode, whose controller prompt iOS cannot show (`hid: controller applet: 2 players
wanted … prompt: no dialog shown on this display`): the game waits for ever. Not the run loop. It is the P5 item
"dialogs on iOS", not built, now with a known failure.

**Memory is the second limit, and it ended perf4.** Room to the limit in perf1's course: 255-315 MB. perf4 (the
A-only route) had 268 MB left at 110 s and was ended by the system at 158 s, at the load of the world map (no line,
`alive: 0`: docs/47 C2.3's memory kill). The footprint's parts on the device at 150 s: 2586 MB = anonymous in memory
230 + compressed 1285 + the rest 1070 (graphics tag 1143). So the guest's touched pages, compressed, are half of
it.

**Correction: the guest's memory in files (docs/47 A3, P11; `runtime/src/guestfile.rs`).** Built as nxnative's
`DM_GUEST_FILE` (`dm/host/hle_svc.c`): the 4 GiB window of a 32-bit title as unlinked sparse files of 1 GiB mapped
shared over the reservation; protection class C on iOS; a failure of any step leaves the window anonymous with a
red line; what the game gives back is punched out (whole host pages) and reads 0 at its next commit (a punched page
is checked there, since a page the GPU holds wired keeps its bytes); a thread watches the disk every second and
stops the game (exit 87) under `NXRS_GUEST_FILE_MIN_FREE` (2G), counting the dirty pages still to be written and
the space the system can purge; one line every 10 s. Switches: `NXRS_GUEST_FILE`, `_CHUNK`, `_DIR`, `_MIN_FREE`,
`_PUNCH`. **Two departures from nxnative, both said here:** the rule is `guest + 1.5 GB of the engine's own >
room` where theirs is `guest > room` (their host keeps little beside the guest; with their rule this title on this
iPad would stay anonymous and die), and their `DM_GUEST_FILE_SCAN` diagnostic and alias-region sweep are not built
(the first is a diagnostic, the second belongs to a region this lane does not have). 64-bit titles: not wired
(their layout on a device does not exist yet).

| Footprint by part | Before (anonymous) | After (in files) | How measured |
|---|---|---|---|
| **Mac**, file select, 81 s: total | 2643 MB | 1675 MB | `footprint -p`, the macOS test build with `NXGFX_BC=decode NXGFX_SMALL_MEM=1 NXGFX_PCACHE=0` (`…/t3/mac1`, `…/t3/gf1`) |
| guest window (Untagged) | 1068 | 2 (1086 MB of file pages, outside) | same |
| graphics (unmapped + IOAccelerator) | 1062 | 1132 | same |
| engine heap (Malloc) | 476 | 505 | same |
| **Mac**, in the course, 186 s: total | 3049 | about 1870 | same |
| guest window | 1169 | 2 (1120 outside) | same |
| graphics | 1155 | 1156 | same |
| engine heap | 684 | 682 | same |
| **iPad**, 150 s: footprint | 2586 (perf4) | 1560 (perf5) | the app's own `memory` line (`task_info`) |
| anonymous in memory + compressed | 230 + 1285 | about 380 + 250 | same |
| the rest (the GPU's) | 1070 | about 990 | same |
| **iPad**, room to the limit | 268 at 110 s, ended at 158 s | 1240-1390 through 300 s | `os_proc_available_memory` |

The price on the iPad over 300 s (perf5): 1.17 GB on disk, 1.3 GB of logical writes, about 110,000 page-ins. Not
measured: the flush stalls nxnative describes (no frame-time line isolates them), a longer session, a full disk.
**What is left to cut** (not done): the engine heap, of which 155 MB is 221 allocations of 737,280 bytes (owner
not found: `heap --showSizes` names sizes only; `MallocStackLogging` would name it), and the allocator's slack
(1039 MB in blocks for 600 MB allocated in perf4; §8i's next form).

**Cause 2: the GPU, and the game waits for it.** With cause 1 gone the main thread needs about 8 ms a frame and
then sits in `nvnSyncWait` on its own frame's fence (`the game waited 10-17 ms a frame (sync)`): the game's frame is
its CPU time plus the GPU's, one after the other. GPU time a frame on the A14, the same route, two submissions:

| Run | Picture | Upscale | GPU ms a frame | Frames a second after the title |
|---|---|---|---|---|
| perf5 | 1920x1080 | sharp | 22.6 (map), 14.8 (opening) | 25-35 |
| perf6 | 1920x1080 | linear | 16.2 (map), 8.9 (opening) | 35-48 |
| perf7 | 1280x720 (`docked=0`) | linear | 10.3 | 44-51 |
| perf8, the last build at its defaults (files on, linear) | 1920x1080 | linear | 9.0-9.8 (opening), 10.6-16.4 (flight, map) | 33-58, mostly 35-48; room to the limit 1475-1735 MB; no red line |
| perf9, the same in handheld (`NXRS_OPTIONS=docked=0`) | 1280x720 | linear | 9.4-9.5 (opening), 11.3 (flight, map) | 42-51; room 1750-2000 MB |
| this Mac (M5) | 1920x1080 | none (small window) | 3-5 | 56-60 |

**Correction (part):** on iOS the upscale is the linear one unless asked (`vk/upscale.rs` `sharp_choice`;
`upscale=sharp` or `NXGFX_UPSCALE=sharp`): 6.4 ms of GPU time a frame and 72 MB. **Not corrected: 60 is not
reached.** The measured floor on this iPad is 44-51 frames a second in handheld mode and 35-48 docked. What stands
in the way, as far as measured: the frame is serial (about 8 ms of game, then about 10 ms of GPU at 720p), and the
"GPU time" has a part that does not depend on the picture's size: in the opening it is 9.0-9.8 ms at 1080p (perf8)
and 9.4-9.5 ms at 720p (perf9), always in exactly two submissions of about 4.5-5 ms each, where this Mac has 1.0 to
1.6 submissions of 2.5-3 ms. The figure is the time from a submission to the notice of its completion, so it holds
whatever Metal adds between the two on this device. **Reasoned, not proved, two candidates:** (a) a fixed latency
per submission (Metal's scheduling and completion callback on the A14, or the second submission queued behind the
first), which the game's wait on its own frame's fence then pays every frame; (b) the 43 render passes a frame for
118 draws, which a tile-based GPU pays for at each pass's load and store (this would grow with the picture, and the
map's 16.4 ms at 1080p against 11.3 at 720p says part of it does). Next steps, in order: why the device has two
submissions a frame and what the second one is (`vk/queue.rs`, the present's copy); the time inside one
submission by Metal's own `GPUStartTime` / `GPUEndTime` against the wall time (MoltenVK exposes neither: a
`MTLCommandBuffer` handler through `VK_EXT_metal_objects`, or MoltenVK's performance statistics); how many of the
43 passes are one target ended and begun again by the engine; the game code at `-O2` (the web build's choice) for
the 8 ms. Whether handheld is the right default on an A14 is the owner's choice (one line:
`NXRS_OPTIONS=docked=0`, or `docked=0` in the ini): it gives 42-51 where docked gives 35-48.

## 8k. Cause 2 measured and cut down, and the rest of the plan's rows (2026-12-12, a fourth agent)

**A route that does not drift.** `NXRS_KEYS` takes two more tokens (`os/src/input/script.rs`): `on:<text>` starts
the steps after it at the moment the game opens a file whose path holds the text, and `seconds:!command` runs a
control command (`_` for spaces). The course route is keyed on `Model/MarioOffsetDataW1.bin` (the world map's load)
and `Course/1-1.sarc` (the course's): `15:L+R,21:A*9/4,60:A*40/8,on:MarioOffsetDataW1,2:A*12/8,30:Right~2*40/8,
33:A*40/8,on:Course/1-1.sarc,20:!shot_stand.png,26:Right+A~0.8*8/1,35:!shot_hops.png`. **The stretch** is Mario
standing at the start of Acorn Plains-1 from 13.5 to 20 s after the course's file is opened (a Goomba reaches him
at about 21 s at today's speed, later when the game runs slower); `…/scratchpad/p4/course20.py <run.log>` reads it
from the log (`course.py` is the first form, 15 to 26 s: see the correction under the table). With a save that has file 1 the course is
entered 70 s after the start, with a new save (the opening plays) later. Correction to §8j: perf8 did enter the
course (its pictures at 240, 300 and 325 s), at 37-40 frames a second.

**The account (before any change; runs p4-diag1, p4-base-docked, p4-base-hh).** Tools: the pass dump
(`NXGFX_DUMP_AT_S`) now says what ended each pass and, per submission, the GPU's clock from pass to pass and the
wall time from the hand-over to the notice of completion; the chain trace (`NXGFX_CHAIN_TRACE`) notes the parts of
a submission; MoltenVK's own statistics (`MVK_CONFIG_PERFORMANCE_TRACKING=1`, `…_LOGGING_STYLE=0`,
`…_LOGGING_FRAME_COUNT=600` in `env.txt`).

1. *Not a latency per submission.* The two submissions a frame are the game's stream and the present. The present
   is 0.02-0.8 ms of GPU. MoltenVK's "Execute a MTLCommandBuffer on GPU" reads 18.7-19.4 ms for the course frame, as
   the engine's timestamps do: the A14's GPU is busy 16-18 ms on this frame at 1920x1080.
2. *The frame is a chain.* The game's draw thread hands the frame over; the replay thread needs 7-8 ms before the
   GPU has anything (pool sync 1.7-2.8 ms, translation 3 ms, 1.7-2.2 ms inside `vkQueueSubmit2`, which is MoltenVK
   encoding Metal commands); the GPU runs 16 ms; the game's main thread, which waits in `nvnSyncWait` on that
   frame's own fence, wakes, and 1.3-2.3 ms later the next frame is handed over. The game's own 8-10 ms of work a
   frame runs beside the replay and is not on the path. Signalling the fence before the GPU is done would be a
   forced completion (docs/31 §4): not done.
3. *Where the GPU's 16 ms go* (73 passes): 39 passes of 48x48 light probes, about 4 ms (two of them 1.0-1.6 ms each,
   every frame: the game's shaders); five or six passes that held nothing but a clear at 1920x1080, 0.6-1.1 ms each
   (a drawn clear touches every tile, and a tile-based GPU loads and stores every attachment of a touched tile);
   15 passes ended only by an inline uniform update, about 0.1 ms each; the scene and the full-screen post passes,
   0.6-1.4 ms each.
4. *No write watch on macOS and iOS* (`vk/mem.rs`: Windows and Linux only): every pool sync compares 22 MB of
   mirrors with their snapshots, 1.7 ms a frame of the replay thread, on the chain. Not corrected (below).

**Corrections, each measured on the same stretch.**

| Step | What | Shared or iOS | Docked 1080p | Handheld 720p |
|---|---|---|---|---|
| baseline (`2c32fd5`) | | | 35.6 fps, GPU 16.2 ms (p4-base-docked) | 46.4 fps, GPU 10.7 ms (p4-base-hh) |
| clears as load values (`NXGFX_CLEAR_LOAD`, `vk/exec.rs`) | a clear asked for while no pass is open is kept until the pass begins and becomes its attachment's load value; with no draw after it, a pass holding the cleared attachment alone. 7 clears a frame, all 7 load values, in 5 passes of their own | shared code, on by default on iOS only | 42.3 fps, GPU 13.6 ms (p4-f1-docked) | 50.5 fps, GPU 10.1 ms (p4-f1-hh; 50.1 in a second run, p4-f2c-hh) |
| the first quarter of the frame to the GPU early (`NXGFX_KICK`, `NXGFX_KICK_AT`, `vk/queue.rs`) | the stream is cut at the first target change after a quarter of its draws; that part is submitted before the rest is translated | shared code, on by default on iOS only | 43.6, 43.6 and 46.8 fps in three runs (p4-f2b-docked, p4-f3-docked, p4-q-docked-linear); world map 48 -> 56.5 | 57.4, 54.3 and 52.9 fps in three runs (p4-f2b-hh, p4-f3-hh, p4-q-hh-linear); world map 49.5 -> 55-58 |

**The window, corrected.** The figures in this table are over 13.5 to 20 s after the course's file is opened
(`…/p4/course20.py`), where every run has the same 141-143 draws and 75-77 passes a frame. The notes sent to the
lead during the work used 15 to 26 s; once the game ran faster the Goomba reached Mario inside that window
(the pictures at +21 s show it), and the faster runs' figures were mixed with the frames of his fall: they read
lower for handheld (48-51) than the stretch itself gives.

**The owner's two questions, with pictures** (`…/scratchpad/p4/owner-modes/`: four pictures of the iPad's window,
four of the game's own picture, `table.md`, one run each on the same build):

| Mode | Course, frames a second | GPU ms a frame | World map |
|---|---|---|---|
| docked 1080p, linear upscale (the default) | 46.8 | 14.3 | 56.5 |
| handheld 720p, linear | 52.9 | 10.8 | 58.3 |
| docked, sharp upscale | 39.9 | 19.0 | 43.1 |
| handheld, sharp | 49.3 | 14.9 | 44.4 |

**The floor, split** (course, from the per-pass times of p4-diag1 and the per-submission times of p4-f3-hh;
estimates to about half a millisecond). Docked, of 14.3 ms of GPU: the game's own work at 1920x1080 about 12 ms
(light probes 4, scene and post passes 8); the engine's about 2.3 ms (the 15 passes split by uniform updates 1.5,
the present with its upscale 0.5-0.8). Handheld, of 10.8 ms: the game's about 8.5 ms (probes 4, scene and post
4.5), the engine's the same 2.3. Around the GPU, all the engine's: 2.8 ms before the GPU starts (pool sync 1.4,
of which the byte compare for want of a write watch is nearly all; the first part's translation and encoding
1.4), about 1 ms of latency a submission; and the game's 1.3 ms between waking and the next hand-over. 60 needs
a 16.7 ms frame: handheld stands at 17.4-18.9, docked at 21.4-22.9.

Tried and not kept: MoltenVK's prefill of Metal command buffers by `env.txt` (38.6 against 37.5, inside the run
to run spread; nothing in the build sets it); the cut after a third of the draws (the rest then fell under
`NXGFX_TRANSLATE_MIN` and was translated on the replay thread alone: handheld no better than without it, by the
first window 45.0 against 48.1, where a quarter gave 50.6).

**Mac check** (the `nsmbu` scenario on the macOS test build with `NXGFX_CLEAR_LOAD=1 NXGFX_KICK=1` forced on; both
are off there by default, so the default path is the code as before): on route at every checked shot, sheets
read (`build/play/20261212-145721-p4-cl2`, `…-151058-p4-k2`).

**Dialogs on iOS** (`os/src/desk_ios.rs`, `desk_ios.m`). One UIKit alert at a time over the game's view: asked
for from a game thread, shown and answered on the main thread, polled. `message` (OK), `entry` (a text field, OK,
Cancel), and `Question` for the prompt window of `ui.rs` (the controller prompt, the Home prompt, the user
picker), which iOS now runs as the Linux desktop does. The freeze of §8j reproduced by route on the build before
(`15:L+R,30:A,32:Right~2,34.5:Right+A~0.8` with three new files: `controller applet: 2 players wanted`, `no
dialog shown`, no frame after 32.5 s; p4-dlg-before2), then with the alert (p4-dlg-after): `alert 1: "2 players
wanted" … (OK, Cancel)`, the picture of the window with the alert over the game (`captures/prompt-ui.png`, by the
new control command `uishot`), `alert cancel` (the command that answers as a tap), `closed as the player would
(canceled)`, and 60 frames a second at "How many people are playing?" again.

**A save file lost on the way (said plainly).** The first form of that route was the third agent's perf3 keys,
which press L+R a second time inside the file select. perf3 ran with three new files; today file 1 existed, L is
Delete there, and the keys deleted file 1 on the iPad (p4-dlg-before). The pictures of the day show it held no
cleared course; there was no copy. Since then `…/p4/save-pull.sh <label>` copies `Documents/games` before a new
route, and no route presses L or R in the file select.

**The rest of the rows.** Controller motion through GameController (`nxrs_gc_motion`; the axes follow the
framework's documented frame, unproven without a pad). Logs and captures kept out of backups (the app's `main`;
three lines in the log of every start). The FPS Counter row of the gear menu. The probe's lines for the 64-bit
layout (`probe: layout: …`: the executable's and the shared cache's addresses, every base from 4 to 64 GiB where a
5 GiB window can be reserved, the address space that can be held at once). The DROP rows of `docs/PORT_PLAN.md`
and `--bundle-prefix` in the contract. `relink` for iOS is not built: docs/47 leaves it to the macOS fix.

## 8l. The write watch for Apple systems, and the uniform-update passes raised (2026-12-12, a fifth agent)

**The watch (`runtime/src/macos.rs`, shared by macOS and iOS; `NXRS_WRITE_WATCH`).** Page protection and the
fault handler, as §8f designed it, with these rules, each held by a unit test:

- The marks are two bits of the page-state bytes (`PSTATE`), one byte a 4 KiB guest page; a 16 KiB host page is
  *armed* (protected to read) when all four of its guest pages are committed read-write. A store faults; the hook
  (`watch_fault`, SIGBUS on arm64 Darwin) marks the four guest pages written and opens the host page. A reset
  clears the marks of the guest pages asked about and protects the host page again. Two pools that share a host
  page each keep their own marks (hazard 2).
- A read-write page that is not armed reads as written (hazard 4), and so does every page of a host page of mixed
  states (its real protection is what the last change of a neighbour left: `set_prot` widens to the host page).
  A host page whose four guest pages are alike and not read-write (not committed, no access, read-only) cannot be
  stored into as it stands; its pages are answered only when marked. Without this rule a pool's untouched
  lazy-heap pages were answered at every sync (3,670 pages a frame in NSMBU).
- Every change of a page's state marks it, and `commit`, `decommit`, `protect` and `release` first take the watch
  off the host pages they touch, under the watch's lock (hazard 3). One spin lock orders the handler, the resets
  and the protection changes; its holders touch no guest memory.
- A system call's own store into a protected page fails with EFAULT (hazard 1, shown by a test on anonymous
  memory and on a shared file mapping, which is what the guest's memory is on iOS): `mem::open_for_write` marks
  and opens a range first, and `os::mem::prepare`, the existing "before an OS call writes guest memory" call,
  runs it. No read-like system call in the tree takes a guest pointer today (file and socket reads go through a
  host buffer); a reset between the opening and the call protects the pages again, so a caller that ever does
  must retry on EFAULT.
- A page written at three resets in a row turns *hot*: left open and answered as written for sixty resets, then
  watched again (`NXRS_WRITE_WATCH_HOT`). A store into a watched page costs 2.9 us on the M5 (the ignored test
  `measure_a_watched_store_and_a_reset`); a page rewritten every frame is cheaper read than faulted.
- The comparison mode the lead asked for: `NXRS_WRITE_WATCH=check` keeps a copy of every page a reset answers and
  compares the pages it did not answer with their copy at one reset in eight (`checkall`: at every reset); a
  difference is a missed write, logged in red and counted in the pools line. It runs under the watch's lock.

Also corrected, both the ledger's open item: `Fault::write` and `exec` are read from the exception syndrome in
the signal context (a test faults a page by read and by write and reads the flag and SIGBUS), and
`os/src/wwatch.rs`'s hook takes SIGBUS on Apple hosts, translates the fault's host address to the guest's, asks
the page state at the host address and widens its ranges to host pages (it never saw a write on a Mac).

**What the watch switches on in the graphics layer, and what was held back.** A watched pool takes the paths
Windows and Linux take (`vk/mem.rs` `p.watched`). Two of them were never reached on Apple and are now off there by
rule, as before the watch: lazy write-back (`vk/lazy.rs`: it makes single 4 KiB pages inaccessible, a 16 KiB host
page would take three neighbours along, and its hook tests SIGSEGV) and hot copies (`vk/hotcopy.rs`, imports of
guest pages: `NXGFX_HOT_COPY=1` turns them on; with the watch NSMBU imported two pools and drew right, nothing
measured). Sealing was Windows-only already.

**A trap in the Mac runs (an hour lost to it).** The Mac's display went off (screen locked) at 16:28. From then
on every run of the test build dropped to about 40 frames a second with 50-120 ms stalls and went off route, watch
on or off; I took it for the watch's cost and told the lead so before finding it. Mac runs are now wrapped in
`caffeinate -d -u` (the lock screen stays, the display is on): 52 frames a second in the scenario's window where
the fourth agent's runs with an unlocked screen had 56.

**Results, Mac** (the `nsmbu` scenario on the macOS test build, display awake, the same build):

| Run | Route | Scenario window | Pool sync a frame, opening / map and course |
|---|---|---|---|
| watch off (`p5-off2`) | on route | 52.4 fps | 1.08 ms / 1.52 ms |
| watch on (`p5-w9`, sheet read) | on route | 52.1 fps | 0.32 ms / 0.82 ms |
| comparison mode (`p5-wchk2`, `-wchk3`, `p5-chk4`) | on route to the map; the course shots come late (the compare slows the game) | not valid | 0 missed writes in each, 22,000-52,000 pages compared a frame |

The watch run: 367 faults a frame on average (most 821), 1,930 pages answered, 464 of them hot or mixed. A stack
sample of a watch run has the fault handler in at most 1.3% of any thread's samples.

**Results, iPad** (the course stretch of §8k, the route with the file-3 guard, `…/scratchpad/ipad-docs/<label>`).
Comparison mode, docked (`p5-chk-docked`): 0 missed writes over the run to the course and the hops, the picture
right (`captures/stand.png`), 253 faults a frame on average (most 814). Then three runs each with the watch on:

| | Before (§8k's three runs) | Watch on | Pool sync in the stretch | Faults a frame |
|---|---|---|---|---|
| docked 1080p | 43.6, 43.6, 46.8 fps | 46.3, 44.4, 42.9 fps (`p5-w-docked1..3`) | 2.39 ms -> 1.22, 1.31, 1.38 | 186-190 |
| handheld 720p | 57.4, 54.3, 52.9 fps | 55.9, 56.2, 54.2 fps (`p5-w-hh1..3`) | 1.86 ms -> 1.20, 1.19, 1.31 | 204-206 |

**What it bought: 0.6 to 1.1 ms of the replay thread a frame, and no frame rate.** Both means are inside the
run-to-run spread (docked 44.7 before, 44.5 after; handheld 54.9 and 55.4). The pool sync did not go to nothing as
§8k expected: about 1.2 ms is left with the watch (the walk over 327 pools, the hashing of the answered pages),
and the game stores into about 200 host pages of its pools every frame. The frame is still the GPU's: 14.3-14.5 ms
docked, 9.9-10.0 ms handheld by the engine's timestamps, with 143 draws in 76 passes. **60 is not reached.** The
watch is the default on iOS on these results (`WATCH_DEFAULT`) and off on macOS, whose comparison runs had no
missed write but did not keep the scenario's timed route through the course.

**The chain and the split after this round** (handheld; docked in brackets): pool sync 1.2 ms (1.3); the first
quarter translated and encoded about 1.4 ms; the GPU 9.9-10.0 ms (14.3-14.5), of which the game's own work about
8.5 (12) and the engine's about 1.5-2.3 (the 15 passes split by uniform updates 1.5, the present 0.5-0.8); about
1 ms of latency a submission; the game's 1.3 ms. Frame 17.8-18.4 ms handheld (21.6-23.3 docked) against 16.7. The
next millisecond, by size: the uniform-update passes (1.5 ms of GPU, the work package in the handover), the
latency of three submissions a frame, the first part's translation and encoding. Docked needs 5 ms, more than the
engine's whole share: at 1080p the game's own GPU work on this chip is about 12 ms beside a chain of about 5, so
60 docked is not reachable by engine work found so far; that is the owner's handheld decision.

**The uniform-update passes: built as designed, no gain in NSMBU, raised with the lead.** `NXGFX_UB_INPASS`
(`vk/exec.rs`): an update made in an open pass is kept (`QState::inpass`), the draws after it bind its staged bytes
where a uniform binding lies wholly inside the update (`ubo_info`), the copies into the pool are made when the
pass ends (`flush_inpass`); a draw that could read the range through the pool's buffer ends the pass first
(`inpass_conflict`: a binding not inside the update, a storage, vertex or index buffer over it, an indirect draw,
transform feedback); set keys and patches carry the kept updates' generation; a segment is not cut at an update.
Measured (`p5-ub1` to `-ub3`): still 15 updates a frame ending a pass, 75 passes, because NSMBU binds a whole
64 KiB uniform buffer and updates 0x40 bytes of it at +0x10 before each draw: the binding is never inside the
update. The rule is in the source, off on every host. The form that fits is the handover's work package.


## 8m. The course frame as a table, and three things it ruled out (2026-12-12, a sixth agent)

**The brief:** see the frame once, pass by pass, then fix the largest cause. The owner chose the engine's own log
over Apple's profiler. **Nothing in this round made the game faster.** What it leaves is the table, the switch that
writes it, and three causes measured away.

**The switch (kept, every host):** `NXGFX_FRAME_LOG=<s>[,<s>...]` (`vk/framelog.rs`; `docs/env_switches.tsv`). At
each moment one frame goes to the log as `[vk] frame log <frame>: pass <n> ...` lines: render area, draws (how many
use depth, vertices times instances), GPU ms, the work and the records (by opcode) since the pass before, what
ended it, `resumes pass` / `resumed by pass`, and per attachment the texture, format, size, samples, load/store and
where it is next attached or sampled; then `summary:` lines and the frame's submissions. It is the pass dump of
§8k without pictures; on Apple hosts it also turns on MoltenVK's statistics. The times are the dump's: one
timestamp after each pass, which MoltenVK takes with an empty pass of its own, so a pass's floor reads 0.02-0.03 ms.
Reader for several runs side by side: `…/scratchpad/p7/cmp.py <label>...`.

**The table** (Acorn Plains-1 standing, the build of `a7d8db8` plus the log; docked `p7-r-docked`, handheld
`p7-a-hh-off`, in `…/scratchpad/ipad-docs/<label>/run.log`; every pass asks load and store of every attachment):

| Group | Passes | Docked 1080p, ms | Handheld 720p, ms | What it is |
|---|---|---|---|---|
| Light probes, 48x48, one 3-vertex draw each, one colour target, no depth | 38 (0-37) | 2.8-4.0 | 3.6-4.3 | 34 of them 0.02-0.03 ms; **1.0-1.4 ms on pass 3 and on pass 9**, 0.2 on 0 and 6, sometimes 0.4-0.8 on 15 |
| Full-screen passes of one draw (3 or 6 vertices) | 9 (39, 40, 45, 48, 50, 51, 52, 53, 57) | 7.0 | 3.65 | post-processing: 0.5-1.35 ms each docked |
| Clear-only passes (§8k's kept clears whose targets changed before a draw) | 5 (43, 44, 46, 49, 56) | 1.3 | 0.6 | one 1080p colour target cleared and stored 0.26-0.30 ms, depth alone 0.11, two colours and depth 0.56 |
| Scene geometry | 2 (38: 41 draws, 47: 16-18 draws) | 1.3 | 0.8 | |
| Shadow 2048x512, 300x150, the HUD's 18 draws | 4 | 0.4 | 0.35 | |
| All | 58 | 12.9-14.0 | 9.0-9.7 | |

**What the table says.** (1) The full-screen passes follow the pixels: 2.25 times fewer pixels, half the time or
less (pass 40 0.76 -> 0.29, 50 1.35 -> 0.69, 53 1.07 -> 0.49); pass 57 keeps its 1080p target in handheld and still
halves (0.72 -> 0.34: the picture drawn into it is 720p), and the three 720p passes on one target are cheaper when
their source is 720p. Targets add up (the clear passes above): about 0.13 ms per megapixel of colour stored, about
30 GB a second, which is memory speed. On this work the A14 is not several times a Switch. (2) Nothing large rides
with the probes: the costly ones are identical to the cheap ones in target, size, shaders (two, no loop, two or three
samples), vertices, uniforms' kind and the records before them (one set-render-targets, one indexed draw).

**Tried, each one pair on the iPad, each taken out again:**

| Attempt | What | Result |
|---|---|---|
| Depth that rides along | a look-ahead over the records to the pass's end; depth not stored where no draw writes it, not loaded either where none reads it (`VK_KHR_load_store_op_none`) | applied to passes 40, 52, 55 (the log said load/none, none/none); those passes the same to 0.02 ms; handheld GPU 9.58 -> 9.59 ms, 58.1 -> 56.8 fps; docked 14.29 -> 13.33 ms, 44.9 -> 50.8 fps, all of it in the probe stalls of those two runs (three later docked runs with it on: 45.2, 45.3, 44.8). Mac picture check on route (`build/play/…-p7-a2`, sheet read). No gain |
| Colour loaded and then overwritten | as a guess (unblended full-mask first draw, no tests, full viewport): load "don't care" | applied to 45, 48, 51, 52, 53, 57; every pass the same to 0.06 ms (`p7-g-docked`, `p7-g-hh`). No gain: on this GPU the load of a tile that is overwritten costs nothing measurable |
| GPU waking up | 24 empty 8x8 passes submitted when the replay takes up the frame, 2.6 ms before the real work (MoltenVK counted the fourth command buffer a frame) | probe stalls unchanged at passes 3 and 9 (1.07, 1.35 ms; `p7-w-docked-24`) |
| The read-back of CPU-readable targets | `NXGFX_RT_READBACK=0` for one run | stalls unchanged (`p7-x-docked-norb`) |

So the avoidable part of the full-screen passes is not load or depth traffic: what they cost is the store and the
shading and reading of their sources, which the game asks for.

**The probe stalls: 2 to 3 ms a frame, cause unknown.** They sit on the same two passes in every frame of every run,
docked and handheld, with the early hand-over or (§8k's dumps) without; their size varies from frame to frame
(0.7-1.5 ms each). Ruled out: the pass's own work, anything the game records between passes, the engine's read-back,
an idle GPU in the simple form above, the resolution. Not looked at: what the driver and the GPU do between two
passes (the engine's log ends at the command buffer). In handheld they are the largest single item, and the frame
there is 17.2-17.8 ms against 16.7: they alone stand between handheld and 60.

**Frame rate now, as before the round** (course stretch, single runs): docked 44.8-45.3 (one run 50.8), handheld
56.2-58.1.

## 8f. Handover (2026-12-12): what is built, what is next, what the plan does not say

**State (rewritten by the fifth agent; §8l is the story since the fourth handover).** The NSMBU device output
under `nxrs-ios/` is built from this branch's last code commit and is the build on the iPad 10th generation (A14,
4 GB), with the write watch on by default. In Acorn Plains-1, standing at the start (§8k's stretch): **43-46
frames a second docked, 54-56 handheld**, as before this round (§8l's table: the watch took 0.6-1.1 ms off the
pool sync and nothing off the frame). **60 is not reached.** The chain and the split are at the end of §8l's
results. The device is run through the lead's scripts (the owner's authorisation; the identity is in the scripts,
never in the repository, and the scripts are run, not printed); `…/scratchpad/p4/` holds the fourth agent's
scripts (`build.sh`, `mac.sh`, `course20.py`, `save-pull.sh`), `…/scratchpad/p5/` this one's (`route3s.txt`,
`perf6.sh`, `macsum.sh`). **Rules learned the hard way:** a copy of the device's save before every new route
(`save-pull.sh`), no L or R in the file select, routes that are not about saves use file 3, one background task
at a time, repository files only through the editor tools, and **a Mac run is only valid with the display awake**
(`caffeinate -d -u -t <seconds> &` around it; `pmset -g log | grep 'Display is turned'` says when it went off: a
locked, dark Mac runs the test build at 40 frames a second with stalls, whatever the build).

**After the sixth agent (§8m; this paragraph is its handover).** The source at the branch's head is `a7d8db8` plus
the verbose frame log (`NXGFX_FRAME_LOG`), nothing else: the three attempts of §8m are out of the source. **The
build on the iPad is an intermediate one of that round**: the frame log, the depth look-ahead on by default (it
changes no picture: Mac check and the device's `stand.png` read; it gains nothing) and two experiments that are off
unless their switch is in `env.txt` (`NXGFX_LOAD_GUESS`, `NXGFX_GPU_WAKE`). It plays as `a7d8db8` does (45 docked, 56-58
handheld in the stretch); the next install from the branch replaces it. Not done: 60 in either mode; no Mac
harness run after the removals (the last Mac check, `p7-a2`, was of the build with the depth look-ahead on; what
remains in the source beside `a7d8db8` only logs); the cross-target checks for Linux and Windows finish at the head.
Scripts of the round: `…/scratchpad/p7/` (`cmp.py`, `pair-a.sh`, `pair-b.sh`, `waitfor.sh`). **Remaining
candidates, by size:** (1) the probe stalls, 2-3 ms a frame in both modes, cause unknown: the one question that
needs a look inside the GPU (what runs between probe pass 2 and 3 of the frame's first submission); the owner
declined Apple's profiler for this round. (2) The five clear-only passes, 1.3 ms docked and 0.6 handheld, about
two thirds removable: carry a kept clear to the pass that next attaches the texture (passes 43, 44 -> 47), drop the
clear that is cleared again before any use (46 -> 49) and the depth nothing reads; it needs proof that no draw in
between samples the texture, which the engine does not have cheaply (textures are bound by handle). (3) Nothing
further in the full-screen passes without changing what the game asks for.

**The fifth agent's brief and what of it was not done** (the owner's rule: said plainly). Done: the write watch
for macOS and iOS with its unit tests, its comparison mode and the two `wwatch.rs` corrections; its Mac and iPad
proof and measurement; the course stretch three runs docked and handheld; the file-3 guard in the route
(`19:Right,19.6:Right` before the first A, and `20.4:!shot_file.png` to show which file is chosen); the pad's
placement checked against the plan (below); `cargo check --workspace --all-targets` for Linux and Windows.
**Not done:** 60 frames a second; the uniform-update passes in a form that gains anything (raised with the lead,
who made it the work package below); the 737,280-byte allocations and the allocator's slack; the 30-minute
looping session on the device; a nearly full disk. The guard is proven: `captures/file.png` of `p5-w-hh3` shows the
cursor on file 3, which has a save (files 1 and 2 read NEW), so the course is entered 70 s after the start.
**Not proven:** the watch through a long session, a second title, or a 64-bit macOS title; the comparison mode with the Mac scenario on route to its end.

**The pad over the picture (the lead's question; proposed, not changed).** docs/47 says only "a UIKit overlay
... one layout first" and cites nxnative, whose front end in landscape centres the picture and draws the
controls over it (`dm/ios/Sources/front_ios.m`, its first lines), as ours does; the plan is silent on bars. On
the iPad 10th generation in landscape (1180x820 points) the 16:9 picture is 664 points high with a 78-point bar
above and below; a cluster with its shoulder row is 7.2 units, 307 points at the default size, so it cannot sit
in a bar. Proposal: (1) on a screen less wide than 16:9, put the picture at the top, so one 156-point bar is
under it and the lower half of both clusters (the stick, the D-pad, B and the lower face buttons) is off the
picture; (2) make the idle look fainter, as nxnative's is (its idle fill is white at 0.14 and its outline at
0.38, ours a grey at 0.35-0.45 with a 0.6 outline and 0.85 text); the Opacity row of the gear menu already
scales it. Neither is built: the owner's choice.

**Work package: the uniform-update passes, the form that fits NSMBU (owed, the lead's order; about 1.5 ms of GPU
a frame on the A14).** The pattern: one uniform buffer of 64 KiB bound whole (`BIND_UBO` at one address, size
0x10000), and before each of 15 draws a frame an `UPDATE_UB` of 0x40 bytes at +0x10 while the pass is open. Each
draw must read the whole block with that draw's bytes in it, so a staged copy of the update alone cannot stand
for the binding (what `NXGFX_UB_INPASS` does today; its conflict rule ends the pass and its log line names the
binding and the update).

1. *What to build.* For each update met in an open pass, a scratch copy of the block as the draw after it must
   see it: the pool's range with every inline update of this submission up to and including this one laid over
   it. The copies cannot be recorded inside the pass (no buffer copy in a rendering instance), so they are made
   before it: either in the submission's upload commands, which run before `sub.main` (pool's buffer -> scratch,
   then the updates' staged bytes over it, a chain: scratch i is scratch i-1 plus update i, and every update to
   that block after the chain starts, in a pass or not, makes a new scratch, since the upload commands all run
   before any draw), or by looking ahead from the record that begins the pass to its end and recording the
   copies in `sub.main` just before `begin_pass`. The draws then bind the scratch for that binding
   (`ubo_info`, where `inpass_staged` is asked today); the updates still reach the pool's buffer when the pass
   ends (`flush_inpass`, `note_gpu_write`: the write-back to guest memory depends on it).
2. *The declared block size.* The engine binds `ub_bound(n, …)`, the binding's size rounded up, not what the
   shader declares; with it each copy is 64 KiB (15 a frame is 1 MB of GPU copies, and every update of the block
   after the chain starts adds one). The block's size from the shader's reflection (`Module::res` has the bank
   only) makes it a few hundred bytes. Needed before this is cheap enough to be a gain.
3. *What it touches.* The upload ordering: the pool sync's uploads are recorded at `begin_submit`, before
   translation, so a copy recorded during translation sees them; an upload recorded later for the same range
   (`sync_range` at a buffer-to-texture copy, the pre-pass copy at `vk/mem.rs` `take` under `gate::pre_lock`)
   would land after the copy and is not in it: such a range must end the pass as today. The parallel lanes: each
   segment ends its pass at its end and starts with no kept update (`fork_state`), a lane's upload commands go
   through the shared upload buffer's lock in a parallel run, and the order of two lanes' copies there is not the
   stream's order: the chain must be per segment, starting from the pool's buffer plus `ub_upd` (which
   `fork_state` carries: every update of the stream before the segment), or the stream kept in one piece where a
   block's chain would cross a cut. `is_cut` already stops cutting at an update while the switch is on.
4. *Hazards.* A GPU write into the block's range in the same submission by anything but an inline update
   (transform feedback, a compute store, a buffer copy): the scratch lacks it, end the pass. A second binding of
   part of the block, a storage / vertex / index buffer over it: `inpass_conflict` as it stands. The set caches:
   `SetKey::inl` already keys a set by the kept updates' generation and `patch_classes_x` remakes every uniform
   slot. Reading the block from guest memory instead of the pool's buffer is wrong: the replay runs after the
   game has gone on, and guest memory may hold the next frame's bytes.
5. *How to prove it.* Unit tests of the chain's contents (update inside, at the edge, two updates of one block,
   an update outside a pass between two inside). On the Mac with `NXGFX_UB_INPASS=1` (display awake): the
   `nsmbu` scenario on route, sheets read, and in the course the lines `replay up to frame …` going from
   `99 uniform updates (15.0 ending a pass)` and 75-76 passes to 0 ending and about 61 passes, with the pass
   dump (`NXGFX_DUMP_AT_S`) no longer naming "uniform update" as what ended a pass. On the iPad: the course
   stretch three runs docked and handheld against this round's table, GPU ms a frame down by about 1.5, pictures
   `stand.png` and `hops.png` read.

**The 64-bit layout, from the probe on the iPad** (`NXRS_IOS_PROBE=1`, three starts: p4-probe1, 2, 3; no
extended-addressing entitlement). The same every time: the largest single reservation 5 GiB (6 and more refused);
6 GiB held at once in 1 GiB pieces; the shared library cache at `0x19aa7c000`-`0x29e900000` (4.06 GiB); the
executable at `0x100000000` plus a slide that differs (`0x454000`, `0x16c000`, `0x4e8000`); every fixed region of
the desktop 64-bit layout refused (module window at `0x70_0000_0000`, kernel region, host functions, the 16 TiB
block, the alias region); of the bases 4 to 64 GiB a 5 GiB window can be reserved at exactly one, **12 GiB
(`0x3_0000_0000`)**, which is where the 32-bit backed map already sits. What it implies: docs/47 §B2 option 1 has
one candidate base on this device class, the window can be 5 GiB at most, and that leaves 1 GiB of address space
for the host stacks, Metal's mappings and the heap, which a 32-bit title with a 4 GiB window already shares; a
64-bit title's compact map (256 MiB stack, the heap, the alias region, the modules, the kernel and host-function
regions right above them) has to fit 5 GiB at that base, or the build needs the extended-addressing entitlement
(option 2), which a personal-account signature may not grant. Next: size one 64-bit title's compact map against
5 GiB before any code.

**Routes and labels of the fourth agent** (`Documents/env.txt` lines; `…/scratchpad/ipad-docs/<label>/`). The
course route (file 1; a new route should press `19:Right,19.6:Right` before the first A to use file 3):
`NXRS_KEYS=15:L+R,21:A*9/4,60:A*40/8,on:MarioOffsetDataW1,2:A*12/8,30:Right~2*40/8,33:A*40/8,on:Course/1-1.sarc,
20:!shot_stand.png,26:Right+A~0.8*8/1,35:!shot_hops.png` (`…/p4/route.txt`), 112 s with a save that has the file,
330 s when the opening plays; handheld `NXRS_OPTIONS=docked=0`; sharp `NXRS_OPTIONS=upscale=sharp`. The prompt
route (only with three new files): `15:L+R,30:A,32:Right~2,34.5:Right+A~0.8,42:!uishot_prompt-ui.png,
46:!alert_cancel,50:!uishot_after-ui.png`. Labels: `p4-diag1` (per-pass GPU times, MoltenVK's statistics),
`p4-base-docked` / `-hh` (baseline), `p4-e1-prefill`, `p4-f1-*` (clears), `p4-f2-*` (hand-over after a third),
`p4-f2b-*` (after a quarter), `p4-f2c-hh` (handheld, no hand-over), `p4-f3-*` (the build with the quarter as
default; `-hh` has pass dumps in its window), `p4-dlg-before` (the run that deleted file 1), `p4-dlg-before2`,
`p4-dlg-after`, `p4-probe1..3`, `p4-q-*` (the owner's question: docked and handheld, linear and sharp).

**How to see a picture without the device.** A macOS build of this branch in a folder of its own
(`<title>/nxrs-ios-mactest/<name>`, `nxrs-build build … --outdir`; never `nxrs/`; a full build again relinks in
35 s, `relink` does not know this layout), run by the harness with `--env NXGFX_BC=decode --env NXGFX_SMALL_MEM=1
--env NXGFX_PCACHE=0`: the device's code paths on the Mac's GPU. The first run after each rebuild starts slowly
(the system checks the new binary) and goes off-route: run it twice. It does not show a device's memory limit or
what the A14's Metal refuses.

**Next, in order.**

1. **Frame rate:** the uniform-update work package above (1.5 ms of GPU), then the course stretch again docked
   and handheld (`…/p5/route3s.txt`, `course20.py`), then the latency of the three submissions a frame and the
   first part's translation and encoding. Docked at 60 is the owner's handheld decision (§8l).
2. The loose ends, none touched this round: the 155 MB of 737,280-byte allocations in the engine's heap
   (`MallocStackLogging=1` on the Mac build, `heap <pid> -addresses all` for one of that size, `malloc_history`
   for its stack), the allocator's slack (§8i's next form), a 30-minute session on the device with a looping route
   (memory room, disk, stalls, thermal state, frame rate over time; a route that keeps walking after
   `on:Course/1-1.sarc` loops through deaths and the map), a nearly full disk (on the Mac: a small disk image as
   `NXRS_GUEST_FILE_DIR` with `NXRS_GUEST_FILE=1`, to see the stop with exit 87; on the device only the start-up
   refusal can be shown, by `NXRS_GUEST_FILE_MIN_FREE` above what is free).
2a. The watch: the comparison mode through the Mac scenario on route to its end (a keyed route as the device's,
   or `NXRS_WRITE_WATCH_CHECK_EVERY=64`), then the macOS default; lazy write-back and hot copies on Apple hosts
   are off by rule and would each need building for 16 KiB host pages (§8l).
3. On the device, what is built and unproven: a finger on an alert, the text prompt, the gear menu and its FPS
   Counter row under a finger, the D-pad and the right stick, a controller (buttons, rumble, motion), the hold on
   the way to the home screen and back, sound after an interruption.
4. The 64-bit device layout from the probe's lines (§8k's device runs), then a second program.
5. The Mac check of the default path after the last change (the `nsmbu` scenario on the macOS test build with no
   switch).
6. The owner's decision on the bundle id (§8d's table): the prefix is now one option (`nxrs-build build
   --bundle-prefix <prefix>`, `NXRS_IOS_BUNDLE_PREFIX`, default `com.nxrs`, `ios::BUNDLE_PREFIX`); then the
   launcher's part of it.
6. For the lead: the macOS title builds link their own engine, so macOS gets controllers only when its titles are
   relinked from this branch; the `apple` CI job has never run on a hosted runner.

**What the plan does not say, learned on the way.**

- The simulator cannot hold the renderer (descriptor limits, docs/47 C2.6): it is for everything before
  `nvnDeviceInitialize`, the probe, the pad's look, packaging. A picture needs a device or the "iPad app on Mac"
  wrapper (§8c).
- A 32-bit title's code is module libraries, not one image: they live in `<app>/Frameworks`, signed one by one
  before the app.
- An iOS process has about 6 GiB of address space without the extended-addressing entitlement, and the 32-bit
  map takes 4 of it: every large reservation counts (the host stacks did, §8c). The A14 iPad ran without either
  memory or addressing entitlement.
- The device floor is lower than nxnative's: an A14 runs the renderer through MoltenVK; what it lacks is BC, which
  is now decoded on the CPU.
- The Darwin fault handler took its pc from the wrong place; host faults were unreported on macOS too until §8b.
- GPU tests (`--features gpu-tests`) do not build on macOS as a whole (`tests/common` has no macOS guest-memory
  helper); `tests/bcdec.rs` avoids that module and runs.
- Two test files are timing-sensitive under a loaded machine and pass alone: the launcher's `ui_ios`
  (`never_use_hides_an_identity_until_use_again`) and the os crate's rumble settings tests (three failed once
  while a title build ran).
- macOS regression: nothing here changes what a macOS game does except the fault handler's pc source and, only
  under `NXGFX_BC=decode`, the BC path. The native NSMBU build links its own engine, so the `nsmbu` harness
  scenario proves nothing about this branch until the title is relinked from it, which this wave may not do: the
  lead's to schedule, with Sonic.

**docs/47, item by item** (built = in this branch; proven = where):

| Item | State | Proven where / why not |
|---|---|---|
| P0 toolchain | built | both Rust targets installed; every build since |
| P1 engine compiles for iOS | built | both triples build; macOS tests at base counts; Linux and Windows `cargo check`; CI green on Linux at `152a65a` (Windows was still running when last read) |
| P2 layout: simulator and 32-bit device | built | simulator: the macOS layout; device: the backed map at `0x300000000` on the iPad (the lead's log) |
| P2 probe | built | simulator; in the title's app by `NXRS_IOS_PROBE`; the deliberate fault's report in `run.log`. §8k: run on the iPad three times with the lines for the 64-bit layout (the handover has the numbers) |
| P2 64-bit device layout (`IOS_FIRST_BASE`, compact map) | not built | the probe's lines from the iPad now exist (the handover): one base where a 5 GiB window fits, 12 GiB, 6 GiB of address space in all; a 64-bit title's compact map has to be sized against that before any code (docs/47 §B2 option 1, else the entitlement of option 2); a 64-bit title is refused by name until then |
| P3 MoltenVK | built | simulator (instance, device, swapchain); the Mac as an iPad app and the iPad (the lead's runs: frames, 147 draws) |
| P4 codecs | built | archives reproducible, linked; no movie has been played on iOS |
| P5 window, lifecycle | built | winit; landscape; the game held while the app is not active or in the background (§8i). Proven: the simulator's log around a trip to Settings (the probe: no guest). Not proven: a game held and resumed on a device |
| P5 safe area, idle timer, thermal state | built | the pad inside the safe area (simulator pictures); the idle timer off; the thermal state in the log (simulator: nominal). Nothing is throttled on heat |
| P5 touch pad | built | §8h: both sticks, D-pad, every button, sized in points, size and opacity settings. Proven: simulator pictures on a phone and an iPad; the owner's touches on the first form. Not proven: the D-pad and right stick under a finger. Not built: other layouts (2D / tap), motion |
| P5 controllers | built | §8h: `gc_apple.rs` / `.m`, macOS and iOS, four slots, rumble through CoreHaptics; mapping tested. §8k: motion (`nxrs_gc_motion`: the framework's acceleration with gravity and its rotation rate into the player's motion stream, sensors switched on where the pad wants that). Not proven on any hardware (no controller on this Mac or the iPad): buttons, rumble, and for motion the axes' signs, which are taken from the framework's documented frame and need a pad to check. Not built: lights, adaptive triggers, the device's own motion (Core Motion) for the on-screen pad |
| P5 settings (gear menu) | built | §8h: Frame Rate, pad show / size / opacity, Quit. Not proven: a tap on it (the simulator cannot be tapped from here). §8k: the FPS Counter row (a label at the top left with the game's frames a second, the figure a desktop's title bar shows; kept in the app's defaults, `NXRS_IOS_FPS`, the control command `fpscounter`) |
| P5 audio session | built | §8i: Playback, 5 ms asked, interruptions end in a reopened output. Proven: the session's line in the simulator. Not proven: an interruption |
| P5 dialogs, text prompt | built | §8k: `desk_ios.rs` / `.m`, one UIKit alert at a time (message, question with Cancel, text field), asked from the game's threads and shown on the main one; the prompt window of `ui.rs` uses it as the Linux desktop's. Proven on the iPad: the two-player controller prompt reproduced frozen with a route (p4-dlg-before2), then shown and answered Cancel, the game back at 60 (p4-dlg-after, `prompt-ui.png`). Not proven: a finger on the buttons (the route answers through the control command `alert`), the text prompt (no title here opens the keyboard), a message box |
| P5 ExecuteProgram | not built | no process can be spawned on iOS; P11 |
| P6 `--target ios`, `ios-sim` | built (32-bit titles) | NSMBU for both; inspected `.ipa`; the lead's installs |
| P6 `--sign` | built | every refusal tested, the one for any target but `ios` included (§8i); the success path not run by an agent (the lead signs by hand) |
| P6 `relink` for iOS | not built | docs/47 itself (§C, P6, "corrected at review") leaves it out of the first version and puts it with the macOS `relink` fix in the lead's ledger: a full `--target ios` build reuses every object (18-19 s here, measured again in §8k). Raised with the lead by the fourth agent instead of built |
| P6 icon | built | files and plist keys in the bundle, held by a test (§8i); that the home screen shows it is not confirmed |
| P7 files | built | simulator: bundle untouched by a run; log, settings, save, trace in `Documents`, caches in `Library/Caches`. §8k: kept out of backups: `Documents/captures`, `run.log`, `run.prev.log` (the app's `main` marks them at every start and the log says what the system answers: three "is kept out of backups" lines on the iPad, p4-dlg-after); the guest's memory files are in the app's `tmp` and the caches in `Library/Caches`, which no backup takes; the save and the settings stay in backups |
| P8 harness | built (simulator) | `play.py --ios-sim` (§8i), one run of NSMBU in the simulator read. A device has no route but `NXRS_SHOTS` and `run.log` |
| P9 CI | built, not run | job `apple`, `workflow_dispatch` only (§8i); every command ran here, the job never on a hosted runner |
| P10 docs | built | contract, DECISIONS §12, README, env switches, this document, a status table at the head of docs/47; §8k: the DROP rows of `docs/PORT_PLAN.md` revised (five rows), `--bundle-prefix` in the contract |
| C2.1 textures | superseded and built | BC decoded on the CPU (§8d, §8g, §8h: BC4 into R8, BC5 into R8G8). Proven: the Mac with decode forced. Not proven: the iPad's picture. Native ASTC pass-through not built (ASTC still decodes to RGBA8) |
| Memory on a 4 GB device (not in the plan) | built | §8h, §8i: no driver pipeline cache, images with memory of their own, fewer spares; §8j: the guest's memory in files, the linear upscale. Proven on the iPad: 300 s with 1.5-1.7 GB of room (perf8), the device kept (r7, perf1-9). Without the files the same route was ended at 158 s (perf4) |
| Frame rate on an A14 (not in the plan) | part | §8j: the 32-bit run loop's clock and hashing gone (the main thread 24 → 8 ms a frame), the sharp upscale off on iOS. §8k: clears as load values and the frame's first quarter handed to the GPU early. Proven on the iPad, Acorn Plains-1 standing: 35.6 → 44-47 docked, 46.4 → 53-57 handheld; the world map 56-58. **60 not reached**: the frame is the replay's start (2.8 ms), the GPU's 12-16 ms and 1.3 ms of the game, one after the other. §8l: the write watch for Apple systems (page protection; on by default on iOS after a comparison run with no missed write on the iPad): the course's pool sync 2.4 -> 1.3 ms docked, 1.9 -> 1.2 handheld, the frame rate unchanged (43-46 docked, 54-56 handheld, three runs each). The uniform-update passes: the rule of the design is built behind `NXGFX_UB_INPASS` and gains nothing in NSMBU; the form that does is the handover's work package, not built |
| C2.2 shaders | as measured | `--shaders-from` imported the two run-time shaders; a shader first met on iOS has no translator |
| C2.3 diagnosing a device failure | built | fault report fixed and seen in the simulator; memory line every 10 s (seen in the iPad log); `.ips` route seen in the simulator |
| C2.4 licences | built | `legal/` in every bundle, tested |
| C2.5 memory lines | built | iPad log: `room to the app's memory limit 2845 MB`; since §8j with the footprint's parts, and a `threads:` line every 5 s |
| C2.6 simulator limit | documented | |
| §D1 signing | superseded | the lead signs; no identity in the documents |
| P11 64-bit titles | not built | as P2 above; the translator-level alternative is weeks |
| P11 second program (Sonic) | not built | needs record-exit-reopen or an in-process restart |
| P11 RomFS outside the `.ipa` | not built | the 2.47 GB `.ipa` installed on the iPad as it is (I8's first measurement) |
| P11 guest memory in files | built (32-bit titles) | §8j: `runtime/src/guestfile.rs`, on by rule on iOS. Proven: the Mac's footprint by part, the iPad's room (perf5, perf8, perf9). Not proven: a long session, the flush stalls, a nearly full disk on a device. Not built: nxnative's scan diagnostic; 64-bit titles |
| P11 launcher Build > iOS | built by wave IOS-SIGN-UX | its tab shows with this engine (`build/ios/launcher-ios-settings.png`); the Build > iOS window itself not captured against the real engine |
| P11 pre-game settings, layouts, motion, haptics, TV-out, cloud saves | not built | after correctness |

## 8a. Option 2, as first prepared (superseded: see §8c and §8d)

**State.** Written before any signed run. The lead then signed and ran the app himself (§8c); the commands are
kept for the order of the steps only. The team and identity they first named are not to be used (docs/47 §D1):
the identity is the lead's choice, by its SHA-1, and none is written here.

```sh
# 1. this Mac's provisioning id (read-only)
system_profiler SPHardwareDataType | grep 'Provisioning UDID'
# 2. a development profile for the bundle id (or a wildcard one) of the chosen team that names this Mac
security cms -D -i <profile> | plutil -extract Entitlements xml1 -o ent.plist -
# 3. sign in order with the chosen identity BY ITS SHA-1, never by name (or: nxrs-build build … --sign <SHA-1>)
codesign --force --sign <SHA-1> "$APP/Frameworks/main.dylib"
codesign --force --sign <SHA-1> "$APP/Frameworks/sdk.dylib"
cp <profile> "$APP/embedded.mobileprovision"
codesign --force --sign <SHA-1> --entitlements ent.plist "$APP"
codesign --verify --deep --strict "$APP" && codesign -dv "$APP" 2>&1 | grep TeamIdentifier   # the chosen team's
# 4. launch on an Apple-silicon Mac: from the wrapper layout of §8c
```

What it would show that nothing so far does: the engine's device coming up through MoltenVK in an iOS process on a
real GPU, and NSMBU's picture from the exact file a device gets. What it would not: a device's address space.

## 9. The choices put to the lead after M0 (kept for the record)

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
