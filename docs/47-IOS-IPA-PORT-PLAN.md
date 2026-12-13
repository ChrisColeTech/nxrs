# 47 — A native iOS .ipa from nxrs: how nxnative does it, and the plan (2026-12-11)

Owner, 2026-12-11: "use an agent to do a deepdive on nxnative, and see how they are compiling native
ipa. then write up a plan in nxrs docs to port/reimplement the functionality. then review the plan for
completeness, and use the same agent to execute the plan". This document is phase 1 of wave IOS-IPA: the
findings and the plan. It changes no source. Base: `5ddbac7` (`main` = `macos`). nxnative is the frozen
export at `/Users/chris/Projects/nxnative-main` (no `.git`, so no commit history could be read; every
nxnative claim below is a `path:line` in that tree). nxrs paths are relative to this repository.

**Summary.** nxnative does not recompile a game for iOS. It runs the game's own ARM64 code: an offline
rewriter patches the few instructions Apple's kernel forbids, the patched module images are assembled
into the app's executable as sections of its one signed `__TEXT` segment, and at start the loader
`vm_remap`s those signed pages to the layout the module expects. The host (Horizon services, NVN on
Metal) is C and Objective-C compiled by Xcode from a generated project; shaders are translated on the Mac
into Metal libraries; the result is zipped, unsigned, into `Payload/DmIOS.app`, and the player's
sideloading tool signs it. nxrs is a different machine (ARM64 translated to C, compiled to native code,
NVN on Vulkan), so what ports is the packaging, the iOS rules nxnative learned (address space, memory,
entitlements, files, lifecycle) and the shape of the front end, not the code path. The first milestone
is small: the engine's static libraries built for `aarch64-apple-ios-sim`, linked into a UIKit app
that shows a frame in the iOS Simulator on this Mac, and the same link for `aarch64-apple-ios` packed as
an unsigned `.ipa` whose layout a test checks (§F).

**Status of each package (2026-12-12; the evidence and the item-by-item table are `docs/waves/IOS-IPA.md` §8f).**
The text below is the plan as written on 2026-12-11; where the work departed from it, this table and the wave
document are right.

| Package | Status |
|---|---|
| P0 toolchain | done |
| P1 engine compiles for iOS | done (both triples) |
| P2 memory layout, probe | done for 32-bit titles and the simulator; the 64-bit device layout is not built (needs a device's probe lines; a 64-bit title is refused by name) |
| P3 MoltenVK | done; runs on an A14 iPad |
| P4 codecs | done (linked; no movie played on iOS yet) |
| P5 front end | built: winit window, landscape, on-screen pad (both sticks, D-pad, gear menu with Frame Rate, pad settings, Quit), controllers through `gc_apple` (macOS too), audio session, hold in the background, thermal state in the log, idle timer; since wave doc §8k: alerts and the text prompt (`desk_ios`: the controller prompt shown and answered on the iPad), the gear menu's FPS Counter row, controller motion through GameController (unproven without a pad). Not built: the device's own motion for the on-screen pad, TV-out |
| P6 `--target ios` / `ios-sim`, `--sign` | done for 32-bit titles; `relink` for iOS not built (a full build reuses every object, 19 s) |
| P7 files | done; logs and captures are kept out of backups (wave doc §8k) |
| P8 harness | simulator mode built (`play.py --ios-sim`, `scripts/play_sim.py`); a device run is steered by `NXRS_KEYS` in `Documents/env.txt`, since §8k keyed on the files the game opens (`on:<text>`) and with control commands (`seconds:!command`: shots, `uishot`, `alert`), and read from `Documents/run.log` |
| P9 CI | job `apple` in `ci.yml`, on request only; not yet run on a hosted runner |
| P10 docs | done (the DROP rows of `docs/PORT_PLAN.md` revised 2026-12-12) |
| P11 | guest memory in files: built for 32-bit titles and proven on the iPad (wave doc §8j). Not started: 64-bit titles, a second program, RomFS outside the `.ipa` |
| The mobile launcher (docs/48, wave IOS-LAUNCHER) | built and run in the simulator, nothing yet on a device: the game folder form (`--ios-layout folder`, `ios-resign`, `checksums.sha256`), the hosted start (the engine inside a host's view, no winit), the reference host (`ios-host`), the desktop launcher's Build > iOS form and Games drive, `play.py --ios-sim --host --folder`; the app itself is the separate repository `nxrs-mobile`. State and the device steps owed: `docs/waves/IOS-LAUNCHER.md` |
| C2.1 textures | superseded: BC is decoded on the CPU where the device lacks it (§8d, §8g, §8h); ASTC pass-through not built |
| Device floor | lower than stated here: an A14 with 4 GB runs the renderer and holds a session with the guest's memory in files; its frame rate is the open item (35-51 frames a second in play, wave doc §8j) |

Words used: **device** = a real iPhone or iPad; **simulator** = Xcode's iOS Simulator on this Mac;
**sideloading** = installing an app outside the App Store with a tool that signs it with the player's own
Apple ID; **entitlement** = a signed permission in the app's signature; **backed map** = nxrs's 32-bit
guest space placed in one host window at an offset (`src/runtime/src/a32/mod.rs:24-34`).

## A. How nxnative builds the .ipa

### A1. The pipeline, end to end

| Step | What happens | Evidence |
|---|---|---|
| Input | The player's NSP/XCI folder and `prod.keys`; one script, `scripts/build_ipa_from_nsp.py`, extracts, rewrites, builds shaders and calls `build_ipa.sh` | `README.md:68-84`, `docs/development.md:425-437` |
| Game code | Not recompiled. `dm/tools/patch_nso.py` rewrites the instructions that cannot run under Apple's kernel (uses of `x18`, SVCs, the TLS register) into a patch area; the output is `<module>.patched.bin` + `.fixups.tsv` | `AGENTS.md:3` (nxnative), `docs/reference/rewriter.md:81-85`, `dm/ios/tools/build_ipa.sh:67-69` |
| Embedding | `gen_embed.py` writes `Gen/embed.S`: each module's original text and patch area as `.incbin` sections of `__TEXT`, the rest (ro, data, bss) as a read-write segment `__DM<name>W`, every piece 16 KiB aligned; it prints the `-segprot` link flags | `dm/ios/tools/gen_embed.py:1-8,38-50` |
| Why in the executable | "iOS does not allow code loaded at run time to execute, and Apple allows an executable only one segment with execute permission" | `dm/host/loader.c:820-824`, `gen_embed.py:1` |
| Loading | The loader reserves one range (`vm_allocate`) and `vm_remap`s the code sections there without copying (they stay the signed pages, r-x) and the W segment copy-on-write, so the image is byte-identical to the original layout | `dm/host/loader.c:826-831,880-887` |
| Host sources | `gen_build.py` runs the Mac host's Makefile dry (`make -n -B dmhost MSL_SDK=iphoneos`), symlinks every source except `*_mac` files into `Gen/src`, and writes header paths, `-D` flags and the frameworks that exist in the iOS SDK into `Gen/dm.xcconfig` | `dm/ios/tools/gen_build.py:1-6,12-13,38-49` |
| Project | xcodegen turns `dm/ios/project.yml` into `DmIOS.xcodeproj`; sources are `Sources/` (UIKit, Swift), `Gen/embed.S`, `Gen/src`, and `main.c` compiled with `-Dmain=dm_main` | `dm/ios/project.yml:14-24`, `build_ipa.sh:191` |
| Compiler and flags | Xcode's clang for `generic/platform=iOS`, Release, deployment target iOS 26.0 (their renderer uses Metal 4), `-mcpu=apple-m1`, `gnu11`, ARC, Swift 5, bitcode off, both device families | `project.yml:5-6,80-88`, `build_ipa.sh:212-215` |
| Why `-mcpu=apple-m1` | The oldest supported chip. A newer target made dav1d run I8MM instructions an M1 iPad lacks (SIGILL); the host assembly needs LSE atomics, which M1 has | `project.yml:83`, `dm/ios/tests/test_cpu_target.py:1-6` |
| Linking | Static: host, libvpx, dav1d and the embedded game all in the one executable `DmIOS`. A front end may instead put the modules in a framework it `dlopen`s from its signed bundle (`dm_set_game_image_header`) | `project.yml:17-24`, `dm/host/Makefile:27,37`, `docs/frontends.md:110` |
| Entry point | `main` in `Sources/main.m`: prepares the environment (`boot_env`), then `UIApplicationMain`; the host's `dm_main` runs on a thread with a 64 MiB stack once the window exists | `dm/ios/Sources/main.m:231-243,270-273` |
| Run-time code (nn::jit games) | None on iOS: the game's JIT output is captured on the Mac and shipped as another `__TEXT` section | `dm/host/hle_jit.c:7-8`, `gen_embed.py:15-16,69-70` |
| Bundle | `Payload/DmIOS.app/`: the executable, `Info.plist`, the compiled asset catalog (icon), `dm/` (rewriter tables, shader tables, `launcher.json`, `control.nacp`, fonts), `msl/<chain>` (shader libraries), `romfs.img` or `romfs/`, `aoc/` (DLC), `pso/` (pipeline archive), `html/`, `jit/` | `build_ipa.sh:118-130,163-167,239-266` |
| Info.plist | Display name and version from the game's control data; bundle ID `org.nxnative.<title id>`; `UILaunchScreen` = empty dict (no storyboard); `UIFileSharingEnabled`, `LSSupportsOpeningDocumentsInPlace`; landscape on phones, all four on iPad; status bar hidden; `LSSupportsGameMode`; `GCSupportsControllerUserInteraction` + `GCSupportedGameControllers` (ExtendedGamepad); `CADisableMinimumFrameDurationOnPhone`; a scene manifest with a second scene for an external display | `project.yml:31-64`, `build_ipa.sh:45` |
| Icon | The game's own 256x256 `icon.jpg` scaled by `sips` to one 1024x1024 PNG in an asset catalog; Xcode's `actool` makes the sizes | `build_ipa.sh:168-179` |
| Shaders | Translated offline on the Mac to MSL and compiled with `xcrun -sdk iphoneos metal` / `metallib` (deployment 18.0, relaxed math, `-O1`); the device compiles no shader source | `dm/gfx/README.md:3`, `dm/ios/tools/ios_metal.py:10-13` |
| Game data | In the bundle by default. `DM_COPY_ROMFS=NO` (`--romfs separate`) leaves the RomFS out; the app then takes `Documents/romfs.img`, pushed once over USB, checked against an identity line `romfs.id` in the bundle | `build_ipa.sh:8,253-261`, `main.m:56-84`, `docs/development.md:643-652` |
| Zip | `pack_ipa.py` writes the zip straight from the source folders (no `Payload/` copy): Unix modes, symlinks, zip64, deflate level 6, already-compressed files stored; it skips `_CodeSignature` and `embedded.mobileprovision` | `dm/ios/tools/pack_ipa.py:1-12`, `build_ipa.sh:239-240,275` |

### A2. Signing and installing

- **The .ipa is unsigned.** xcodebuild runs with `CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO
  CODE_SIGN_IDENTITY=` and a placeholder team `0000000000` (`build_ipa.sh:45,212-213`). "iOS builds are
  unsigned IPAs that the user sideloads and tests ... Do not sign or install builds on the user's devices"
  (nxnative `AGENTS.md:31`).
- **Entitlements ride in an ad-hoc signature of the executable only.** An unsigned build has no signature
  for a sideloading tool to copy entitlements from, so the script runs `codesign --force --sign -
  --entitlements <plist> <executable>`; the tool replaces the signature and keeps the entitlements
  (`build_ipa.sh:225-237`; tested by `dm/ios/tests/test_ipa_unsigned.py:89-101`).
- **The one entitlement they ask for** is `com.apple.developer.kernel.increased-memory-limit`
  (`build_ipa.sh:231-232`). `DM_ENTITLEMENTS=` empty gives none, "for an account that cannot provision
  it" (`docs/development.md:633`). They do **not** use extended virtual addressing, `get-task-allow` or
  any JIT entitlement: the design avoids needing them (§A3).
- **Install routes documented:** a sideloading tool "such as AltStore, Sideloadly or LiveContainer"
  (`README.md:90`); or, with an Apple developer account, `--prepare-xcode` generates a per-game Xcode
  project that Xcode signs and installs (Automatic signing, the player picks the team; Developer Mode on
  the device) (`docs/development.md:617-631`, `build_ipa.sh:48-58,202-208`).
- **Install limits they hit:** a large game's package "can exceed what iOS extracts" (`build_ipa.sh:8`);
  AltServer cannot install a single file of 2 GiB or more (`docs/reference/packing.md:138-143`); some
  tools give a reinstalled app a new data folder, losing the save (`docs/playing.md:7`).

### A3. Memory and address space on iOS

| Fact | Evidence |
|---|---|
| Without the extended-virtual-addressing entitlement a process gets "a single 6 GB reservation succeeds and 7 GB fails"; with Metal's own needs, "5 GB is the total proven on a phone" | `docs/reference/memory.md:22,101` |
| So the guest block is one `mmap(NULL, …)` reservation wherever the kernel puts it, partitioned heap / stacks / alias; the alias region on iOS is the profile's `mem_alias` (about 4.4 GB), on the Mac the Switch's 64 GB | `dm/host/hle_svc.c:310-318`, `memory.md:10-11`, `dm/games/README.md:229` |
| Nothing is at a fixed address: the game's code is position-dependent only relative to itself, and the loader maps each module wherever `vm_allocate` returns | `dm/host/loader.c:880` |
| Games that expect 64 GB of alias space need per-SDK cuts (node area 1 GB → 62 MB, 1 GB alignment → 32 MB), allocator caps and engine-specific cuts to fit the phone | `memory.md:135-146,235-242,256-258` |
| Jetsam (the per-app memory limit): they read `os_proc_available_memory()` at start and, when the game's pool is larger than the room, put the guest's memory in unlinked sparse files mapped shared, because file pages do not count in the footprint iOS kills on | `dm/host/hle_svc.c:63-70,267-272` |
| 16 KiB pages: every embedded piece is 16 KiB aligned because `vm_remap` takes whole pages | `gen_embed.py:24-25,38` |
| W^X: no writable-executable memory at all on iOS; `MAP_JIT` and `pthread_jit_write_protect_np` are Mac-only branches | `dm/host/hle_jit.c:242-246,360-365` |
| The simulator cannot run their builds ("The iOS Simulator cannot run the game's code"; the resource phase refuses a simulator) | `docs/development.md:628`, `dm/ios/tools/stage_resources.sh:7` |

What this means for each nxrs region is in §B2.

### A4. Graphics

Metal directly: `dm/gfx/nvn` implements NVN on Metal ("every NVN call the game makes lands here, is
recorded as a command, and is replayed as Metal commands", `dm/gfx/README.md:3`); no Vulkan loader and no
MoltenVK anywhere in the tree (searched: `MoltenVK` has no hit under `dm/`). Metal and QuartzCore are
system frameworks, so nothing graphics-related is embedded. The surface is a `UIView` whose
`layerClass` is `CAMetalLayer` (`dm/ios/Sources/front_ios.m:35-39`), sized in pixels from the window's
screen scale (`:55-60`). Shader differences from their Mac build: iOS libraries are built with the
iphoneos Metal compiler (`ios_metal.py:12-13`); an optional pipeline archive is compiled on the Mac per
GPU architecture so the phone does not build thousands of pipelines at first start (`build_ipa.sh:137-157`).
Devices need BC texture compression: the app checks `MTLDevice.supportsBCTextureCompression` and says
"needs an iPhone 15 Pro or newer (A17 Pro chip or later) or an iPad with an M1 chip or later"
(`main.m:105-117`, `README.md:44-47`).

### A5. Front end

| Part | nxnative | Evidence |
|---|---|---|
| App lifecycle | `UIApplicationMain` with an app delegate and a scene delegate; scene events 0-3 go to `front_ios_focus_event` | `main.m:246-273` |
| Background | On entering background: idle timer back on, focus lost, audio suspended, guest clock frozen, GPU work suspended ("submitting GPU work in background gets the process killed"), cloud save flushed inside a background task | `front_ios.m:535-556` |
| View | A Metal view of the picture's shape with a full-screen touch-pad view over it; picture centred in landscape, above the controls in portrait; safe-area insets respected | `front_ios.m:1-4,197` |
| Touch controls | `DmGamepad`, a `UIView` handling `touchesBegan/Moved/Ended`, two virtual sticks, layouts 2D / 3D / Tap, touches no control takes go to the game's touch screen; haptic tick per press | `dm/ios/Sources/DmGamepad.m:136,150-166,432-479`, `dm/games/README.md:259` |
| Physical pads | GameController framework, `extendedGamepad` profiles with value-changed handlers, connect/disconnect notifications, Home/Share system gestures disabled; the touch pad hides while one is connected | `DmGamepad.m:226-227,594,607-609`, `docs/development.md:13` |
| Motion | Core Motion for shake and gyro | `DmGamepad.m:52-55` |
| Audio | `AVAudioSession` category Playback, preferred I/O buffer 5 ms, set before the game opens audio; interruption and media-services-reset observers | `front_ios.m:503-529` |
| Orientation | Landscape only on iPhone, all four on iPad | `project.yml:38-45` |
| Screen stays on | `idleTimerDisabled = YES` while active | `front_ios.m:178,556` |
| Settings | A SwiftUI settings screen before the game, drawn from `dm/launcher.json` (each row sets an environment variable; choices kept in UserDefaults), and an in-game menu behind a gear button on the pad (console mode, picture, frame-rate counter, pad layout). This is what replaces a menu bar | `dm/ios/Sources/Launcher.swift:1-4`, `GameMenu.swift:1-4`, `docs/settings.md:254` |
| Text input | The software keyboard service shows a UIKit prompt | `front_ios.m:456` |
| Second program (ExecuteProgram) | No process can be spawned: the app records the program in `Documents/program.bin`, schedules a notification that reopens the app, and exits; the next start reads the record | `main.m:193-197`, `front_ios.m:431` |
| External display | A second scene puts the picture on a TV, the phone keeps the pad | `project.yml:62-64`, `front_ios.m:238,297` |
| Heat | Thermal state and low-power mode are read and logged for pacing | `front_ios.m:310-314` |

### A6. Files

Everything the player or the app writes is in the app's `Documents` folder, visible in the Files app
because of `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace` (`project.yml:36-37`):

| Path in `Documents` | What | Evidence |
|---|---|---|
| `save/`, `temp/`, `system/` | The save, scratch, Mii data | `main.m:132,179-181` |
| `log.txt`, `log.prev.txt` | stderr redirected; the previous run kept | `main.m:138-141` |
| `env.txt` | One `KEY=VALUE` per line: the only way to pass switches to a sideloaded app | `main.m:142,156-168` |
| `romfs.img`, `romfs/`, `aoc/` | Game files pushed separately, preferred over the bundle's | `main.m:56-99` |
| `program.bin` | The ExecuteProgram record | `main.m:193-197` |

Game files and scratch are excluded from device backups (`NSURLIsExcludedFromBackupKey`, `main.m:133-137`);
the process `chdir`s to `Documents` (`main.m:187`); the guest-memory files go to `NSTemporaryDirectory()`
(`main.m:182`). A save gets in or out through the Files app, or through an iCloud Drive folder the player
picks, kept as a security-scoped bookmark that a re-signed build cannot resolve
(`dm/ios/Sources/CloudSaves.h:1-9`, `docs/frontends.md:63`).

### A7. Per title vs generic; what has run on iOS

Generic: the app shell, the host, the packer. Per title: the profile `dm/games/<title id>/` (memory
partition keys `mem_reserve`/`mem_alias`/`mem_stack`/`app_pool`, pad layout, shader tables, rewriter
patches) and everything derived from the game's files. A game is listed as playable when "tested on the
Mac or the iPhone (a Mac gameplay test is enough to count)" (nxnative `AGENTS.md:3`), so the games table
does not say which titles ran on a phone; 150 of the game notes mention the iPhone (Appendix A, command
9). Limits they state: iPhone A17 Pro or later, iPad M1 or later, iOS 26 (`README.md:44-45`); Switch 2
titles untested on iPhone (`README.md:98`); cheats write data only on iOS, "the app's code pages are
signed" (`docs/frontends.md:102`); no amiibo, geometry shaders do not translate (`docs/development.md:15`).

### A8. Toolchain and accounts

Xcode with the iOS platform and its Metal toolchain, Homebrew's `xcodegen`, `zstd`, `glslang`, Python
3.12 with a few modules (`README.md:57-67`). No Apple account is needed to build the unsigned `.ipa`; the
sideloading tool needs the player's Apple ID; the Xcode route needs "an Apple developer account"
(`docs/development.md:617`). Their CI compiles every host source for the iPhone SDK without a project
(`dm/ios/tools/compile_check.py:1-7,31`, `.github/workflows/tests.yml:245-246`) and builds the real
project unsigned with synthetic modules (`dm/ios/tools/build_smoke.py:1-8`, `tests.yml:254-267`). A
simulator XCTest harness covers only layout and touch code with stubbed host state
(`dm/ios/tests/duo/README.md:1-7`).

### A9. Not found in nxnative

- No signing with an identity, no provisioning profile handling, no install step (`AGENTS.md:31` forbids it).
- No extended-virtual-addressing, `get-task-allow` or JIT entitlement; no TrollStore route.
- No MoltenVK or Vulkan loader; no Vulkan path that could be reused by nxrs's renderer.
- No simulator build of a game.
- No statement of which titles were tested on a device, and no device memory-limit table.
- No git history in this export.

Not read (out of time, not needed for the plan's decisions): the bodies of `DmGamepad.m` beyond the
lines cited, `Launcher*.swift`, `pack_ipa.py` past its header, `scripts/build_ipa_from_nsp.py`,
`scripts/push_romfs.sh`, the duo tests, and `dm/gfx` internals.

## B. What nxrs has today, and what carries over

### B1. Component by component

| nxrs component (file) | Verdict | Reason |
|---|---|---|
| Translator, generated C (`src/translator`) | Reusable as is | Target-independent C; the web target already moves the module base (`WEB_FIRST_BASE`, `src/translator/src/loader/layout.rs:14`, chosen at `src/cli/src/pipeline.rs:1843-1847`) |
| Compiler flags (`src/cli/src/cc.rs:44,54,281-296`) | Needs an iOS arm | The target is picked by `cfg!(target_os)` of the host, except web; iOS is a cross target like web: triple `arm64-apple-ios<min>` (and `-simulator`), `-isysroot` of the iphoneos SDK, `-mcpu=apple-m1` kept |
| Link (`link_dylib`, `cc.rs:1117-1160`; loader `STUB_C_MACOS`, `cc.rs:1372-1401`) | Must be redesigned | macOS links `<name>_code.dylib` and a loader that `dlopen`s it. On iOS a dylib must be inside the signed bundle and re-signed by the install tool; one static executable is simpler and is what nxnative does (§A1). The frameworks list (`cc.rs:1044-1072`) names AppKit, IOKit and Carbon, which iOS lacks |
| Packaging (`package_macos`, `pipeline.rs:2408-2484`; `carry.rs`) | Needs an iOS arm | A flat `<name>.app` (no `Contents/MacOS`), another Info.plist, a `Payload/` zip. The carry-over of player files from the previous bundle does not apply: nothing the player owns is in an iOS bundle |
| Zip writer (`src/cli/src/webzip.rs`) | Reusable with additions | The web target already writes zips; an `.ipa` also needs Unix modes (the executable bit) and zip64 for big data (`pack_ipa.py:3-6`) |
| Engine lookup (`find_engine`, `cc.rs:641-643`) | Needs an iOS arm | Today: `libnxfront.a` beside nxrs-build (or `gnu\` for llvm-mingw); iOS needs `ios/` and `ios-sim/` beside it |
| Platform cfgs | Needs an iOS arm | 199 `target_os = "macos"` sites in 67 files (Appendix A, command 10): runtime 65, os 53, cli 32, graphics 24, front 16, 3DS crates 9. On iOS `target_os` is `"ios"`, so each site is either Darwin-common (widen) or desktop-only (iOS arm or stub) |
| Runtime memory (`src/runtime/src/macos.rs`, `mem.rs`) | Mach layer reusable; layout must be redesigned for devices | `mach_vm_map`/`protect`/`region` link against the iOS SDK (Appendix A, command 6) and the 16 KiB host page is already handled (`macos.rs:392-394`). The fixed addresses are the problem: §B2 |
| Faults, fibers, profiler (`src/runtime/src/fault.rs`, `fiber.rs`, `macos.rs:627-705`) | Needs an iOS arm (expected small) | `sigaction` + `thread_get_state` exist on iOS; not proven until compiled |
| No executable memory | Reusable as is | The engine maps nothing executable outside Windows (`grep PROT_EXEC|MAP_JIT` finds only Windows code); translated code is ordinary signed code, guest JIT goes to the interpreter (docs/DECISIONS.md §2) |
| Window (`src/front/src/window_macos.rs`) | Needs an iOS arm | winit on the main thread, guest on a 16 MiB worker (`window_macos.rs:6-9,702-725`, `src/front/src/lib.rs:651`). The lockfile's winit 0.30.13 has an iOS backend (`platform_impl/ios`, Appendix A, command 11); keys F1-F11 and Esc have no meaning on a phone |
| Metal layer shim (`src/front/adapter/metal_layer.m`, `src/front/build.rs:13`) | Needs an iOS arm | AppKit `NSView`; iOS needs the `UIView`/`CAMetalLayer` form (`front_ios.m:35-60`). `build.rs` compiles shims only when the target is macOS and with `--sdk macosx` |
| Menu (`src/front/adapter/menu.m`, `menu_macos.rs`) | Must be redesigned | The Frame Rate menu lives in the macOS menu bar (ledger A11); iOS has none |
| Dialogs (`src/os/src/desk_macos.rs:24,72`) | Must be redesigned | They run `osascript` and `open`; iOS cannot spawn a process |
| Second program (`src/os/src/services/oe.rs:429-430`) | Must be redesigned | ExecuteProgram spawns the successor's loader. Sonic X Shadow Generations is such a title (ledger A8) |
| Run-time shader translation (`src/shaders/src/xlate.rs:23`, `src/graphics/src/vk/shader.rs:2012`, `storemu.rs:833`) | Not available; use the web's route | These spawn the translator. The web build has the same limit and imports a native build's translated shaders (`--shaders-from`, `src/cli/src/main.rs:472-475`) |
| Pads (`src/os/src/input`) | New backend | macOS has none yet: "the macOS GameController backend is not written yet" (`winmm.rs:137-138`), raw HID "before the IOHID backend" (`hidio.rs:506-519`). A GameController backend serves both macOS and iOS |
| Touch (`touch x y` on the control pipe) | Reusable underneath | The engine already takes touch points; iOS needs real touches and an on-screen pad feeding them |
| Audio (cpal 0.18.2) | Reusable, plus a session | cpal has iOS dependencies in its manifest (Appendix A, command 11); iOS also needs the `AVAudioSession` setup of `front_ios.m:503-510` |
| Movies: H.264/AAC (`src/os/src/media/macos.rs`) | Reusable under an Apple cfg | VideoToolbox and AudioToolbox exist on iOS; not proven until compiled |
| Codec archives (`src/os/third_party/*/macos-arm64`, `src/os/build.rs:27,66-85`, `scripts/build/macos-deps.sh`) | Need iOS archives | The committed archives are macOS objects (`minos 12.0`, `MACOS-ARCHIVES.md`); iOS and the simulator need their own |
| Vulkan loader (`src/graphics/src/vk/device.rs:214-238`) | Must be redesigned | It `dlopen`s `libvulkan.dylib` from the system or Homebrew. iOS has neither; MoltenVK must be linked in and its `vkGetInstanceProcAddr` handed to ash directly |
| Renderer on MoltenVK (`device.rs:425-430`, docs/43 R1) | Reusable, unproven on iOS | The macOS port already runs on MoltenVK 1.4.2 with its portability subset; the iOS GPU family and limits differ and are unmeasured |
| Save home (`src/os/src/savehome.rs:1-15`) | Needs an iOS arm | macOS puts saves in `~/Library/Application Support/nxrs/games/<id>/save`; on iOS the per-user home is the app's `Documents` |
| Writers into the data folder (`.ini`, logs, captures, pipeline caches, sdmc, cheats) | Must be redesigned | An iOS bundle is read-only and signed; everything written must go to `Documents` or `Library/Caches`. The set of writers has to be audited |
| Control channel (`src/front/src/ctl.rs:6-8,23`; `scripts/play.py:10-11`) | Reusable in the simulator, not on a device | An AF_UNIX socket `/tmp/nxrs_ctl_<pid>`; a simulator process can bind one there (Appendix A, command 8) |
| Launcher (`src/launcher`) | Out of scope for the first version | It reaches the engine only through nxrs-build; a "Build > iOS" entry is a later, separate change |
| CI (`.github/workflows/ci.yml`) | New job | No macOS job exists at all (ledger A13) |
| `docs/PORT_PLAN.md:549,644,646,672` | To be revised | They mark nxnative's `dm/ios` and its packaging as DROP; the owner's request of 2026-12-11 supersedes that for packaging |

### B2. The address space: which nxrs regions can exist on iOS

Measured on this Mac (Appendix A, command 7): a process in the **simulator** has the Mac's address
space. Every fixed reservation the macOS layout makes succeeded there, and the two that macOS refuses
were refused the same way. A **device** was not available; the device column is nxnative's evidence
(§A3) and is marked unproven where nxnative does not settle it.

| nxrs region | macOS today | Simulator (measured) | Device |
|---|---|---|---|
| Module window, fixed at `0x70_0000_0000` (`layout.rs:7`) | fixed | ok | **No**: 448 GiB is far above what nxnative found reservable (6 GB in one piece). 64-bit titles need another base (below) |
| Kernel region, fixed at `0x0FFF_0000_0000` (`mem.rs:50`), host functions at `0x0FFF_1000_0000` (`hostfn.rs:26`) | fixed | ok | **No**, same reason. The compact map already puts them right above the modules (`mem.rs:137-143`) |
| Stack + heap block (12 GiB) and alias region (64 GiB) from 16 TiB (`mem.rs:56-67,724-741`) | fixed search | ok | **No**: 76 GiB of address space does not exist. The compact map's sizes (`mem.rs:72-78`: 256 MiB stack, heap of the pool, alias from 256 MiB) are the shape that fits |
| 32-bit backed map: one 4 GiB window wherever the kernel puts it (`a32/mod.rs:111`), kernel and host-function regions inside it (`a32/mod.rs:130-134`) | anywhere | ok (4, 6 and 8 GiB "anywhere" all succeeded) | **Probably yes, unproven**: one 4 GiB reservation is inside nxnative's 6 GB; no address is fixed. This is why a 32-bit title is the first device target |
| Anything below 4 GiB | refused (docs/43 R15) | refused | refused (the executable's `__PAGEZERO` is 4 GiB in an iOS link too, Appendix A, command 6) |

**The open design point for 64-bit titles on a device.** In nxrs a 64-bit guest address is a host
address and the modules' addresses are constants in the generated C, so the guest window must sit at an
address chosen at build time. nxnative never needs that (its code is position-relative, §A3). Three
ways, in order of cost:

1. *A fixed compact window low in the address space* (a new `IOS_FIRST_BASE`, the compact map
   `mem.rs:72-83` sized to about 5 GB). Works only if that range is free at every start on a device,
   which iOS's randomised layout may not allow; nothing in nxnative tells us. Cheap to try once a device
   probe exists.
2. *The same window with the extended-virtual-addressing entitlement*, placed high where nothing else
   maps. Needs a signing route that can grant the entitlement (§E, Q2).
3. *A based 64-bit lane*: generated code adds a base the way the 32-bit lane's page tables carry
   `BACKING`. A translator change measured in weeks, with a run-time cost; only if 1 and 2 fail.

The plan therefore brings a 32-bit title to a device first and settles the 64-bit layout with a probe
app on the owner's device (package P2) before any 64-bit work is sized.

## C. The plan

Order: P0 → P1 → (P3, P4 in parallel with P5) → P6 → P7 → P8 → P9 → P10; P2's probe ships with the
first `.ipa`. Each package names what it follows in nxnative and where it departs. "Here" means this
Mac: it has signing identities (§D1) but no device, and phase 1 signs nothing.

### P0 — Toolchain (hours)

- **Goal:** the two Rust targets present; a scratch link of a UIKit "hello" for both triples.
- **Needs installed:** `rustup target add aarch64-apple-ios aarch64-apple-ios-sim` (both are offered by
  rustup, neither is installed: Appendix A, command 1). Nothing from Homebrew: Xcode 26.0.1 has the iOS
  26.0 SDK and simulator runtime; `xcodegen` is present but the plan does not use it.
- **Departure:** nxnative builds through xcodegen + xcodebuild + Swift. nxrs keeps its own driver
  (clang called by `nxrs-build`, Objective-C shims, no Swift, no Xcode project): fewer tools, the same
  shape as the macOS build, and `relink` keeps working.
- **Verified here:** the commands run. **Not here:** nothing.

### P1 — The engine compiles for iOS (2-3 days)

- **Goal:** `cargo build --release -p front -p runtime --target aarch64-apple-ios` and `--target
  aarch64-apple-ios-sim` produce `libnxfront.a` / `libnxrt.a`; the macOS, Linux and Windows builds are
  unchanged.
- **Files:** the 67 files with `target_os = "macos"` (Appendix A, command 10); `Cargo.toml` of runtime,
  os, graphics, front (their `cfg(target_os = "macos")` dependency tables); `src/front/build.rs` and
  `src/os/build.rs` (SDK by target, not always `macosx`).
- **Method:** classify each site once, in the wave doc: *Darwin-common* (Mach memory, signals, fibers,
  thread policy, time, VideoToolbox) becomes `any(target_os = "macos", target_os = "ios")`;
  *desktop-only* (AppKit window and menu, `osascript`, IOKit power, Carbon, spawning a successor,
  recording) gets an iOS arm or an honest "not on iOS" answer. No behaviour is faked.
- **Follows:** nxnative's split by file name (`*_mac` sources stay out of iOS, `gen_build.py:38`) and its
  CI compile check (`compile_check.py`).
- **Verified here:** both targets build; `cargo test` on macOS still passes for every changed crate
  against the counts at the base commit. **Windows and Linux stay green:** before each commit that widens
  cfgs, `cargo check --workspace --all-targets --target x86_64-unknown-linux-gnu` and `--target
  x86_64-pc-windows-msvc` on this Mac, the C build scripts given a compiler, archiver and pkg-config
  files that build nothing (wave CI-GREEN's method, `docs/waves/CI-GREEN.md` §4; both targets are
  installed, Appendix A, command 1); and the GitHub `CI` run on the branch at each milestone, pushed by
  the lead. **Not here:** that the code runs on a device.

### P2 — Memory layout for iOS, and a device probe (2 days; device results need the owner)

- **Goal:** (a) simulator: the macOS layout, unchanged (measured to fit). (b) device, 32-bit titles: the
  backed map as on macOS. (c) device, 64-bit titles: the compact map behind a build-time base
  `IOS_FIRST_BASE`, off until the probe says which address range is free. (d) a probe screen in the app
  (`NXRS_IOS_PROBE=1` in `Documents/env.txt`, or a bare probe `.ipa`) that writes to `Documents/run.log`:
  page size, the largest single reservation, which fixed ranges reserve, `os_proc_available_memory()`,
  the Metal device and its BC/ASTC support.
- **Files:** `src/runtime/src/mem.rs`, `hostfn.rs`, `a32/mod.rs`, `src/translator/src/loader/layout.rs`
  (a third first base beside `FIRST_BASE` and `WEB_FIRST_BASE`), `src/cli/src/pipeline.rs:1843-1847`.
- **Follows:** nxnative's sizes (one block of at most about 5 GB, `memory.md:22`) and its reading of
  `os_proc_available_memory()` (`hle_svc.c:269-272`). **Departs:** nxnative needs no fixed address;
  nxrs's 64-bit lane does (§B2).
- **Verified here:** unit tests of the layout arithmetic (as `mem.rs` has for the compact map); the probe
  runs in the simulator. **Not here:** every device number. This package's device half is done when the
  owner returns one `run.log`.

### P3 — MoltenVK for iOS (1 day)

- **Goal:** the renderer starts on iOS with MoltenVK linked into the executable.
- **Files:** `src/graphics/src/vk/device.rs:214-238` (an iOS arm that builds the `ash::Entry` from the
  linked `vkGetInstanceProcAddr` instead of `Entry::load`), `src/graphics/build.rs`, a new
  `src/graphics/third_party/moltenvk/{ios-arm64,ios-arm64-sim}/libMoltenVK.a` with
  `IOS-ARCHIVES.md` (source, version, SHA-256, how built) on the pattern of
  `src/os/third_party/MACOS-ARCHIVES.md`, `LICENSES/MoltenVK.txt`, `scripts/build/ios-deps.sh moltenvk`.
- **Version:** 1.4.2, the one the macOS port was measured on (`/opt/homebrew/Cellar/molten-vk/1.4.2`;
  docs/43 R1). The Homebrew copy is macOS only, so the iOS static library comes from Khronos's release
  or a source build; the script records which. This needs a download, which the wave doc will name
  before it happens.
- **Departs from nxnative:** it draws with Metal directly (§A4). Rewriting nxrs's NVN layer on Metal
  would be months and would fork the renderer; MoltenVK keeps one renderer on every platform. The cost
  is MoltenVK's limits on iOS GPUs, unmeasured.
- **Verified here:** link for both triples; instance, device and swapchain creation in the simulator.
  The simulator's GPU reports no BC texture support (Appendix A, command 7), so a title's BC textures
  may not draw there; whether nxrs's Vulkan path copes without the feature is not known and is the first
  thing the simulator run shows. **Not here:** device GPU features, limits and speed.

### P4 — Codec archives for iOS (half a day)

- **Goal:** opus, libvpx (VP8/VP9 decode) and dav1d as static archives for `arm64-apple-ios` and the
  simulator, linked by `src/os/build.rs` as the macOS ones are.
- **Files:** `scripts/build/ios-deps.sh codecs` (from `macos-deps.sh`: same versions, iphoneos and
  iphonesimulator SDKs, `-mcpu=apple-m1`), `src/os/third_party/{opus,vpx,dav1d}/{ios-arm64,ios-arm64-sim}/`,
  `IOS-ARCHIVES.md`, `src/os/build.rs` (an `ios()` arm).
- **Follows:** nxnative ships the same decoders in its iOS app (`dm/host/Makefile:27,37`) and its lesson
  that dav1d trusts the compile target's CPU features (`test_cpu_target.py:1-6`): the archives are built
  for the oldest supported chip, and a test asserts the flag.
- **Verified here:** `otool -l` shows platform iOS on every object; the engine links; meson and ninja
  are already installed (Appendix A, command 3). **Not here:** a movie playing on a device.

### P5 — The UIKit front end (4-6 days)

- **Goal:** a game window, input, sound and a settings surface on iOS.
- **Files:** new `src/front/src/window_ios.rs`, `src/front/adapter/ios_view.m` (UIView + CAMetalLayer,
  safe area, idle timer, thermal state), `ios_pad.m` (the on-screen pad and the gear menu),
  `ios_audio.m` (AVAudioSession), `src/front/build.rs`; new `src/os/src/input/gc_apple.rs` (GameController
  pads, for macOS too) with its shim; `src/os/src/desk_ios.rs` (alerts, text prompt); `src/front/src/lib.rs`
  (entry and worker threads); `src/os/src/services/oe.rs` (ExecuteProgram: refused with a clear log line
  in the first version, see P11).

| Part | Plan | nxnative evidence | Departure |
|---|---|---|---|
| Event loop | winit's iOS backend on the main thread, guest on the worker, as `window_macos.rs` | `main.m:270-273` calls `UIApplicationMain` itself | winit owns `UIApplicationMain`; no scene manifest, so no TV-out scene in the first version. If winit's lifecycle proves too thin, fall back to an own shim shaped like `main.m:246-268` |
| Background | On suspend: freeze the guest clock, stop presenting, pause audio; resume in reverse | `front_ios.m:549-556` | none |
| Surface | `CAMetalLayer`-backed UIView, drawable size in pixels, picture fitted with bars | `front_ios.m:35-60,197` | none |
| Touch pad | A UIKit overlay: left stick, A/B/X/Y, shoulders, −/+, a gear; other touches go to the game's touch screen; hidden while a pad is connected | `DmGamepad.m:136,432-479`, `docs/development.md:13` | one layout first; their 2D/3D/Tap layouts and motion later |
| Pads | `GCController.extendedGamepad` | `DmGamepad.m:226-227,607-609` | written once for macOS and iOS (macOS has no pad backend today) |
| Audio | cpal + session category Playback, 5 ms buffer, interruption handling | `front_ios.m:503-529` | none |
| Settings | The gear opens a menu: Frame Rate (Native / 30 / 60, 120 where the profile allows: the macOS menu's items, ledger A11), FPS counter, Quit; the `.ini` in `Documents` stays the full settings file | `GameMenu.swift:1-4`, `Launcher.swift:1-4` | no pre-game settings screen and no Swift: every control shown works, the rest stays in the `.ini` |
| Orientation | Landscape on iPhone, all on iPad | `project.yml:38-45` | none |

- **First task, inside M0: winit or an own shell (decided then, not later).** A spike answers risk I5
  from winit 0.30.13's iOS source and a running stub: does it deliver background and foreground events;
  does it expose safe-area insets; can its view's layer be a `CAMetalLayer` (or can a Metal-layer
  subview be added and sized); does an overlay `UIView` for the pad receive touches beside winit's own
  touch events. Four yes: winit. Any no that a small shim cannot cover: an own `UIApplicationMain` shell
  shaped like `main.m:246-273`, and `window_ios.rs` is written against it. The answer and its evidence go
  into `docs/waves/IOS-IPA.md` before anything is built on it.
- **Verified here:** in the simulator: the app starts, shows frames (`xcrun simctl io <device> screenshot`
  writes a PNG without the Mac's screen, Appendix A, command 8), touches reach the pad (control-pipe
  `touch`), rotation and backgrounding do not kill it. **Not here:** real touches, real pads, audio
  latency, heat, the home-indicator and notch geometry of a real phone.

### P6 — `nxrs-build --target ios` (2-3 days)

- **CLI:** `--target` gains `ios` and `ios-sim` beside `web` (`src/cli/src/main.rs:469-471`). As for
  web, the native build is not touched: output goes to `<base>/nxrs-ios/<name>/` (web uses
  `nxrs-web/<name>`, docs/LAUNCHER_CONTRACT.md "Web builds"). `--shaders-from <native data folder>`
  imports run-time-translated shaders, as for web.
- **Compile:** `cc.rs` gains `TARGET_IOS` = `arm64-apple-ios17.0` and `TARGET_IOS_SIM` =
  `arm64-apple-ios17.0-simulator`, `-isysroot` from `xcrun --sdk iphoneos|iphonesimulator
  --show-sdk-path`, `MARCH_MACOS` kept. Deployment target 17.0 is a proposal: nxnative's 26.0 comes from
  Metal 4 (`project.yml:6`), which nxrs does not use; the floor is whatever MoltenVK and the device floor
  (A17 Pro / M1, both shipped with or run iOS 17) allow, to be confirmed when P3's archive is built.
- **Link:** one executable: the game's objects, `libnxfront.a` for the triple (found in `ios/` or
  `ios-sim/` beside nxrs-build), MoltenVK, a small `main` that sets the data folder to the bundle's and
  calls `nxrs_game_main`. No dylib and no loader stub. Frameworks: UIKit, Metal, QuartzCore, Foundation,
  CoreFoundation, CoreGraphics, IOSurface, AudioToolbox, AVFoundation (AVFAudio), VideoToolbox,
  CoreVideo, CoreMedia, GameController, CoreHaptics; the exact list is what the link asks for.
- **`relink` (corrected at review):** not offered for iOS in the first version. On macOS `nxrs-build
  relink` still refuses (ledger A6, "Still open": it does not find the data folder inside the `.app`),
  so "as on other targets" was wrong. An iOS rebuild is a full `--target ios` run whose compile is
  answered from the objects kept under their content keys, so only the link and the packaging repeat;
  the data is written once into `nxrs-ios/<name>/` and not re-extracted when unchanged. A real `relink`
  for iOS belongs with the macOS fix, in the lead's ledger.
- **A 32-bit title's code (found at review).** A 32-bit title is not one code library: each guest module
  is a library of its own in the data folder (`code32/main.dylib` 238 MB and `sdk.dylib` 100 MB for
  NSMBU), listed in `a32.tsv` and opened with `dlopen` at run time (`src/cli/src/pipeline.rs:1202-1207,
  1333-1336`, `src/runtime/src/a32/code.rs:160-178`). Every module exports the same names (`recomp_abi`,
  `recomp_entries`, …, and its functions), so they cannot simply be linked into one executable. Plan:
  the engine and the entry file are the static executable; the module libraries stay dynamic libraries
  inside the bundle, built for the iOS triple, each signed (ad-hoc in the unsigned `.ipa`, re-signed by
  whatever signs the app). `dlopen` of signed code inside the app's own bundle is allowed on a device
  (nxnative names the same route for front ends, `docs/frontends.md:110`); the simulator has no such
  rule. Fallback if a device or an install tool refuses them: compile each module with its exported
  names prefixed and link them all statically (a recompile of the title, no engine change beyond the
  lookup). Risk I11.
- **Bundle (`package_ios`):** `Payload/<Name>.app/` with the executable, `Info.plist`, the icon,
  `<name>_data/` (exefs, RomFS, shaders) and the stub `.ini`. Info.plist keys follow `project.yml:31-64`:
  `CFBundleExecutable`, `CFBundleIdentifier` (`com.nxrs.<title id>`, overridable), display name and
  version from the title's control data, `MinimumOSVersion`, `UIDeviceFamily` [1, 2],
  `UIRequiredDeviceCapabilities` [arm64, metal], `UILaunchScreen` {}, the orientation lists,
  `UIFileSharingEnabled`, `LSSupportsOpeningDocumentsInPlace`, `UIStatusBarHidden`,
  `LSSupportsGameMode`, `GCSupportsControllerUserInteraction`, `CADisableMinimumFrameDurationOnPhone`,
  `DTPlatformName`. Icon: the title's icon through `xcrun actool` into `Assets.car` (what Xcode does for
  nxnative, `build_ipa.sh:168-179`); no icon when the title has none.
- **Zip:** `<name>.ipa` written by the CLI's own zip code (`webzip.rs` extended: Unix modes, zip64,
  stored entries for already-compressed data), following `pack_ipa.py:1-6`.
- **Signing:** none with an identity. The device executable gets an ad-hoc signature carrying
  `com.apple.developer.kernel.increased-memory-limit` (`codesign --force --sign - --entitlements`), the
  same call `package_macos` already makes (`pipeline.rs:2466-2470`) and for nxnative's reason
  (`build_ipa.sh:225-237`); `--ios-entitlements <plist>` or `none` overrides. A link for the device is
  otherwise "not signed at all" (Appendix A, command 6). The simulator build is ad-hoc signed and
  installed as the bare `.app`.
- **Result file:** `build.json` beside the `.ipa` (contract, target, bundle id, executable, data,
  entitlements, sizes), as the web target writes one.
- **Verified here:** unit tests with a stand-in app (layout, modes, plist keys, entitlements read back
  with `codesign -d --entitlements`, on the pattern of `test_ipa_unsigned.py`); a real title built for
  both targets when the lead names one; `unzip -l` of the result. **Not here:** that an install tool
  accepts the `.ipa`.

### P7 — Files on iOS (1 day)

- **Goal:** nothing is written inside the bundle.
- **Layout** (home = the app container; follows §A6):

| What | Where | Why |
|---|---|---|
| Save | `Documents/games/<title id>/save` (savehome's shape, `savehome.rs:6-10`, with `Documents` as the home) | Files-app visible; each program of a multi-program title keeps its own |
| `<name>.ini`, `env.txt`, `cheats/`, `sdmc/`, `captures/` | `Documents/` | The player edits or collects them in the Files app; `env.txt` is the only way to pass switches to a sideloaded app (`main.m:142`) |
| `run.log`, `run.prev.log`, metrics | `Documents/` | nxnative: "diagnostics come back as the app's `Documents/log.txt`" (`AGENTS.md:31`) |
| Pipeline and shader caches | `Library/Caches/` | Rebuildable; iOS may purge it; not in backups |
| Guest scratch | `tmp/` | |

- **Files:** `src/os/src/savehome.rs`, `src/front/src/lib.rs` (log, ini, env file), whichever modules
  write under `NXRS_DATA` (found by an audit that is part of this package), a shim for the container
  paths.
- **Verified here:** in the simulator the bundle's modification times do not change over a run and the
  files appear under the app's data container (`xcrun simctl get_app_container <device> <bundle id>
  data`); unit tests of the path rules. **Not here:** the Files app on a device; an install tool that
  gives a reinstall a new container (`docs/playing.md:7`).

### P8 — Harness (half a day to 1 day)

- **Simulator:** `scripts/play.py` gains a way to run an `ios-sim` build: `xcrun simctl install` and
  `launch` (variables passed as `SIMCTL_CHILD_<NAME>`, which reaches the child: Appendix A, command 8),
  the control socket at `/tmp/nxrs_ctl_<pid>` as on macOS (a spawned simulator process could bind there;
  an installed app still has to be shown to), screenshots through the engine's own capture command, the
  run folder as today. So scenarios, sheets and route checks work for simulator runs.
- **Device:** not from this session. With a signing identity and a paired device `xcrun devicectl` can
  install and launch, but the control socket is not reachable; a device run comes back as
  `Documents/run.log` and captures, collected by the owner. No harness support is planned until a device
  route exists.
- **Verified here:** `py -m unittest scripts.test_play` and one simulator run. **Not here:** device runs.

### P9 — CI (hours)

- A macOS job (the first one in `ci.yml`): `cargo check` for `aarch64-apple-darwin`, `aarch64-apple-ios`
  and `aarch64-apple-ios-sim` on `front` and `runtime`, and the CLI's packaging unit tests. Compile-only,
  no signing, no simulator. Follows `tests.yml:245-246` (their iPhone-SDK compile check).
- **Cost:** hosted macOS runners are billed at a higher rate than Linux ones, so the job does not run on
  every push: it runs on `workflow_dispatch` and on pushes that touch the iOS paths (`src/front/adapter/**`,
  `src/front/src/window_ios.rs`, the iOS archives, `scripts/build/ios-deps.sh`, the CLI's iOS files).
  Whether it runs on every push is the owner's decision later.
- **Verified:** on the feature branch after the lead pushes. **Not here:** the hosted runner's Xcode
  version is not known from this machine.

### P10 — Docs (hours)

`docs/waves/IOS-IPA.md` (phase 2's wave doc), `docs/LAUNCHER_CONTRACT.md` (`--target ios`, output
layout, `build.json`), `docs/DECISIONS.md` §12 (static link, MoltenVK not Metal, winit, the file
layout), `docs/PORT_PLAN.md:549,644,646,672` (the DROP rows), `docs/env_switches.tsv`, `docs/settings.md`,
`README.md` (how to build and sideload; the device floor). The ledger is the lead's.

### P11 — Later, each its own package once the first title runs on a device

| Item | Why later | nxnative reference |
|---|---|---|
| 64-bit titles on a device | Waits for the probe (§B2) | `memory.md:22,101` |
| Second program without a process (Sonic X Shadow Generations) | Needs record-exit-reopen or an in-process restart | `main.m:193-197` |
| RomFS outside the `.ipa` | Big titles exceed what install tools take | `build_ipa.sh:8`, `packing.md:138-143` |
| Guest memory in files when the pool exceeds the limit | Only measurable on a device | `hle_svc.c:63-70` |
| Launcher: Build > iOS | The CLI must be stable first | — |
| Pre-game settings screen, pad layouts, motion, haptics, TV-out, cloud saves | Product polish after correctness | `Launcher.swift`, `DmGamepad.m`, `CloudSaves.h` |

## C2. Points added at the lead's review (2026-12-11)

### C2.1 Textures: what the engine needs from the Vulkan device

Read from `src/graphics/src/tex/format.rs` and `src/graphics/src/vk/image.rs`:

- **The game's ASTC textures are never given to the device as ASTC.** Their Vulkan format is
  `R8G8B8A8` (`format.rs:96-103`): a compute pass decodes the blocks on the GPU ("decoded on the GPU",
  `format.rs:24`). A level of 256x256 or more is then encoded again to **BC7** when the device has BC7
  (`image.rs:2638-2656`), because BC7 takes a quarter of RGBA8's memory; the encoded blocks are kept in
  `<data>/astc_bc7.pack` so a texture is encoded once, ever (`src/graphics/src/tex/astc_cache.rs:1-11`).
  That is why the pack exists on macOS: desktop GPUs and Apple silicon Macs have BC, and the engine was
  built for GPUs without ASTC.
- **Without BC7** the same code leaves the texture RGBA8 (`image.rs:2638-2656`: the switch to BC7 is
  conditional on `format_features(BC7_UNORM_BLOCK)`). Nothing fails; the texture costs four times the
  memory and the pack is not used. `NXGFX_ASTC=rgba8` forces this on any device (`image.rs:2596,2643`).
- **The game's own BC textures (BC1-BC7) are passed through** in their format (`format.rs:174-189`). When
  the device does not support a format, image creation logs `[RED] format … (NVN 0x…) is not supported by
  the device` once and makes no image (`image.rs:2674-2680`): the draw samples nothing or a stand-in.
  There is no software BC decoder in the native path (the web target's device reports BC as a feature
  flag, `src/graphics/src/web/icd.rs:328,407`).
- **On iOS:** a device of the supported floor (A17 Pro, M1) has both BC and ASTC, so the path is the
  macOS one unchanged. The pack is then not harmful, only wasteful: ASTC is native there, so decoding to
  RGBA8 and encoding to BC7 spends GPU time, and the pack spends disk, to reach a format no smaller than
  the one the game shipped. Passing ASTC through natively is the right end state for iOS, a later
  package (P11), not a correctness need. The pack must move out of the bundle in any case (P7:
  `Library/Caches`).
- **In the simulator** (GPU without BC, Appendix A, command 7): ASTC textures stay RGBA8 and draw; the
  game's BC textures get the red line and no image. **What M1 does:** it first counts, from the first
  simulator run's log, how many of NSMBU's textures are BC (the red lines name each NVN format once). If
  the title screen draws correctly without them, nothing more. If not, M1 adds the missing piece where it
  belongs, a CPU decode of BC1-BC7 to RGBA8 at upload for a device without the format (the general fix:
  it also serves any device below the floor), not a simulator-only stand-in; if that does not fit the
  milestone, the report gives the count, the formats and the shots as the exact reason.

### C2.2 Shaders of the first title, measured

- **Ahead of time:** NSMBU's native build has 4,797 SPIR-V modules in `<data>/shaders/spv` (counted in
  the native data folder).
- **At run time:** two. `build/play/20261211-165149-nsmbu/run.log` (main checkout) has `live shader
  d79a1aad09d1bfb9 translated in 0.05 s` and `live shader 494d94d8f9efbd70 translated in 0.05 s`, both at
  0.21 s; they were kept in `<data>/shaders/live/`, and the next run (`20261211-165526-nsmbu`) has no
  such line. The live translator runs the build's translator in a child process
  (`src/graphics/src/vk/live.rs:1-3`, `src/shaders/src/xlate.rs:23`), which iOS cannot do.
- **So** the iOS build takes `--shaders-from <native data folder>`, which imports a native build's
  run-time translations (`src/cli/src/main.rs:472-475`, `src/cli/src/shaderimport.rs`); those two are
  then in the bundle. A shader met for the first time on iOS has no translator: the engine says so in
  the log (`live shader …` red line) and the draw waits its 3 s and is skipped (`live.rs:5-8`). For
  NSMBU the import depends on how far the native build was played.
- **Where MoltenVK's work happens on iOS:** in the process, at run time. `vkCreateShaderModule` /
  pipeline creation convert SPIR-V to Metal Shading Language with the SPIRV-Cross inside MoltenVK, and
  Metal compiles that source on the device (general knowledge of MoltenVK, Appendix B; it is the macOS
  path too, where the log shows `a pipeline made at its draw took 259 ms`). Compiling Metal source at
  run time is ordinary API use on iOS, not run-time code generation by the app. nxnative avoids the cost
  with libraries compiled on the Mac (§A4); nxrs's first version pays it at first sight of each pipeline.
- **The pipeline cache:** the engine's `pipeline-cache.bin` and `pipeline-keys.bin` are in the data
  folder today (seen in the native build). On iOS they go to `Library/Caches/` (P7): rebuildable, and
  the bundle is read-only. Metal keeps its own compiled-shader cache per app in the system's caches.

### C2.3 Diagnosing a failure on a device

A sideloaded app has no console. What it leaves, and how it comes back:

| Failure | What is left | How the owner gets it |
|---|---|---|
| A fault in the engine or translated code | The engine's fault report: signal, address, registers, a host backtrace, the guest thread (`src/runtime/src/fault.rs:331-394`, `macos.rs:627-705`), written to the log before the process ends. On iOS the log is `Documents/run.log`, the previous run kept as `run.prev.log` (P7) | Files app: On My iPhone › the app's folder; or Finder's file sharing with the device attached |
| A fault the handler cannot report (a crash inside the handler, a stack overflow, an abort in a system library) | An `.ips` crash report made by iOS | Settings › Privacy & Security › Analytics & Improvements › Analytics Data, the entry named after the app, shared from there; or Xcode › Window › Devices and Simulators › View Device Logs with the device attached |
| Jetsam (killed for memory) | **No line in the game's log** and no crash report of the app; iOS writes a `JetsamEvent-<date>.ips` in the same Analytics Data list, naming the process and its pages | As above. So the engine writes a memory line every 10 s: resident size and `os_proc_available_memory()`. The last such line before the log stops is the evidence |
| The watchdog (the app took too long to start or to leave the foreground) | An `.ips` whose termination reason names the watchdog | As above. nxnative met it deleting 300,000 files at start (`main.m:66-67`): no long work on the main thread before the first frame |
| A black or wrong picture | `run.log`'s red lines and the engine's own captures in `Documents/captures/` | Files app |

General knowledge (Appendix B): the Settings path and the `JetsamEvent` reports. The probe build
exercises the first row on purpose (`NXRS_IOS_PROBE=fault` in `Documents/env.txt`), so the route is known
to work before a game depends on it.

### C2.4 Licences in the app

A release already carries the third parties' notices in `legal/` (`dist/nxrs/legal`; the Linux package
fills its own `legal/` from `LICENSES/`, `scripts/build/linux-deps.sh:73,114-116`). An iOS app links
into its executable: MoltenVK (Apache-2.0, with SPIRV-Cross and the other components it bundles), opus,
libvpx, dav1d, and the Rust crates whose notices are already in `LICENSES/` (cpal, lewton, renhdrum and
the rest). `package_ios` writes `<Name>.app/legal/` with the engine's `LICENSE` and every file of
`LICENSES/` that applies to an iOS build, plus the new `LICENSES/MoltenVK.txt` (its licence and its own
third-party notice file, from the release P3 downloads). M0's layout test asserts the folder and the
four statically linked libraries' files.

### C2.5 Memory lines

On iOS the engine logs, every 10 s and at start, the resident size and `os_proc_available_memory()`
(P2 owns the call; the line is the macOS memory watchdog's sample, `src/runtime/src/macos.rs:14-15`, with
the second figure added). This is the figure I3's decision rule and C2.3's jetsam row read.

### C2.6 The simulator's GPU cannot hold the renderer (found in M0, 2026-12-11)

Measured with the probe app in the iOS 26.0 simulator (`docs/waves/IOS-IPA.md` §7; log
`build/ios/probe/m0-run.log`):

- **What the renderer needs.** Every pipeline shares one layout: 6 stage sets of 176 bindings each
  (`src/graphics/src/vk/layout.rs:25,38`) and a pool set of at least 256 textures and 64 samplers. Before any
  layout is made the engine adds up what that asks of the device and compares it with the device's
  update-after-bind limits (`layout.rs:231` `fit`, the limits read at `layout.rs:350-375`, the call at
  `layout.rs:433`), and refuses the device by name when it does not fit (`layout.rs:299`), because a layout
  past a device's limits is undefined behaviour.
- **What the simulator's device reports** (MoltenVK 1.4.2 on "Apple iOS simulator GPU", GPU family Apple 2):

| Limit (update-after-bind) | The layout needs | The simulator allows |
|---|---|---|
| samplers per stage | 384 | 16 |
| uniform buffers per stage | 160 | 31 |
| storage buffers per stage | 160 | 31 |
| sampled images per stage | 912 | 31 |
| storage images per stage | 672 | 31 |
| resources per stage | 1912 | 62 |
| samplers per set | 448 | 80 |
| sampled images per set | 992 | 155 |

- **So** `Gpu::get` fails in the simulator before the first frame, for every NVN title. It is not a matter of
  BC textures (§C2.1), and there is no "present with stand-ins": the device object the renderer hangs from does
  not exist. The numbers are the layout's structure, not sizes to turn down. M1 was therefore redefined by the
  lead: a title starts in the simulator and stops at this check, with the reason logged.
- **What a supported device is expected to report, unproven.** On this Mac's GPU the same MoltenVK reports
  500000 samplers and 1000000 resources per stage (docs/43 R16; `layout.rs:725-728`), because Metal there has
  argument buffers of tier 2 (`MTLArgumentBuffersTier2`: arrays of textures and samplers inside an argument
  buffer, which is what lets MoltenVK lift the per-stage counts); the simulator's Metal device has tier 1.
  From general knowledge (Appendix B) every Apple GPU from the A13 on has tier 2, so an A17 Pro iPhone and an
  M1 iPad should report the Mac's limits. Nothing here shows it: the probe's first run on a device does (its
  log says "the Vulkan device is up", or prints this refusal with the device's numbers).
- **One correction came out of it.** `vkCreateDevice` itself was refused first: the engine asked for the
  `descriptorIndexing` umbrella bit unconditionally, which MoltenVK reports false where the whole extension is
  not there. It is now asked for only where reported (`src/graphics/src/vk/device.rs`, at the Vulkan 1.2
  feature list); the four features the engine needs are still required one by one.

## D. Verification: what can be proven here, and what cannot

| Claim | Provable on this machine | How |
|---|---|---|
| The engine compiles and links for `aarch64-apple-ios` | Yes, after `rustup target add` | `cargo build --target …`; `otool -l` shows platform 2 (iOS) |
| The generated C of a title compiles and links for iOS | Yes, with a title the lead assigns | `nxrs-build … --target ios` |
| An unsigned `.ipa` with the right layout | Yes | zip listing, plist read back, `codesign -d --entitlements` on the executable |
| The app starts and draws in the simulator | Likely yes | iOS 26.0 simulator runtime and 11 device types are installed (Appendix A, command 4); a simulator process has the Mac's address space, so the macOS layout fits (command 7); the framebuffer can be saved without the screen (command 8) |
| A title's pictures are right in the simulator | Unknown | The simulator GPU has no BC texture support (command 7); MoltenVK on the simulator GPU is unmeasured |
| Performance | No | The simulator's GPU path is not a phone's |
| The device address space, memory limit, GPU features | No | Needs the probe on the owner's device |
| A development-signed app for the owner's device | Not yet | The identity exists (§D1), but a profile for the personal team needs a registered device, and none is attached |
| An install tool accepts the unsigned `.ipa`; the entitlement survives | No | Needs the owner's device |
| Touch, pads, audio latency, heat, backgrounding on real hardware | No | Needs a device |

The simulator is worth more to nxrs than to nxnative, whose builds cannot run there at all (§A3): nxrs's
code is compiled C, which builds for the simulator triple like any other. But the simulator proves the
front end, the packaging and the harness route, never the device's address space. The plan does not call
anything "works on iOS" on simulator evidence.

**What needs the owner:** a device (A17 Pro iPhone or M1 iPad or later, by nxnative's floor), attached
and trusted once so a profile can be made for it; one install of the probe build and its `run.log` back;
the choice of first title; a paid membership only if §D1's table says the title needs it.

### D1. Signing on this Mac (coordinator's update, 2026-12-11; checked read-only, nothing was signed)

**Superseded (owner, 2026-12-12).** This section first named one of the two identities then in the keychain as
"the owner's personal team" and the only one to use. The owner has since said that team belongs to his work
e-mail's Apple account and **must not be used again**; the first signed runs (docs/waves/IOS-IPA.md §8a-8c)
were made under it and are superseded. Device runs are signed under **the owner's personal-account team, chosen
by the lead**: a paid team with a wildcard development profile. No team id or fingerprint is written here, in
source or in tests any more; which identity signs is the launcher's setting and `--sign <sha1>` on the command
line (docs/LAUNCHER_CONTRACT.md, iOS builds).

What stays true of that first look: a certificate's common name can mislead about whose team it is (one carried
another account's e-mail address, the other a person's name over a company's team), so an identity is only ever
named by its SHA-1 and judged by its certificate's team (OU, O), never by `Apple Development` or a name prefix;
and no provisioning profile already on a disk is taken for granted (the 40 on this one belonged to other teams,
Appendix A, command 13). The idea of a test that refuses every team but one hard-coded id is dropped: the
refusal of a wrong team is the owner's setting, not source.

The table below was written for a free team. The team now used is a paid one, which can be granted the
increased-memory and extended-addressing capabilities; whether its wildcard profile carries them has not been
looked at, and nothing built so far needs them (the first title ran on an iPad without either).

**Entitlements the port needs, and a free personal team.** The team is taken to be a free one. The
"free team" column is general knowledge, not something this Mac can show without a device (Appendix B);
the first profile Xcode makes for the device settles it, and its entitlements are read back with
`security cms -D`.

| Entitlement | What for | Free personal team | Without it |
|---|---|---|---|
| `application-identifier`, `com.apple.developer.team-identifier`, `get-task-allow` | Any development-signed app; `get-task-allow` lets a debugger attach | Yes: in every development profile | — |
| `com.apple.developer.kernel.increased-memory-limit` | A higher per-app memory limit (nxnative asks for it, `build_ipa.sh:231-232`) | Believed no: a capability of the paid programme | The app still runs (nxnative: "an account that cannot provision it", `development.md:633`); a title whose memory passes the default limit is killed (risk I3). NSMBU's 0.9-2.9 GB on macOS (ledger A3) may or may not fit: the probe's `os_proc_available_memory()` says |
| `com.apple.developer.kernel.extended-virtual-addressing` | A larger address space: §B2's option 2 for 64-bit titles | Believed no, same reason | Nothing in the first version uses it. The 32-bit backed map needs one 4 GiB reservation, inside nxnative's 6 GB figure for an app without it. 64-bit titles are left with option 1 (a fixed window that happens to be free) or option 3 (a translator change) |
| JIT, dynamic code signing | — | not needed | nxrs maps no executable memory (§B1) |

So: **the first title (32-bit) needs no paid membership.** A paid membership (99 USD a year) becomes
necessary only if (a) a title is killed for memory under the default limit, or (b) the probe shows no
fixed window is free for 64-bit titles and the translator change is not wanted. A sideloading tool does
not change this: it signs with the same free team.

**What a free team costs in practice** (general knowledge, Appendix B): profiles last 7 days, so the app
must be re-signed and reinstalled weekly; a profile exists only for a device Xcode has registered, so the
device must be attached once; a small number of app IDs per week and installed apps per device; the
bundle id must be unique to the team (`com.nxrs.<title id>` may need a suffix). A reinstall with the
same bundle id and team keeps `Documents` (the save); a different signature may not (`docs/playing.md:7`).

**The signing step in the plan (phase 2, only when the lead says so).** `nxrs-build --target ios` keeps
producing the unsigned `.ipa` with the ad-hoc entitlement carrier (P6). A separate, explicit step signs
for the owner's device. (As built: `nxrs-build build --target ios --sign <sha1>`, `src/cli/src/ios.rs`
`sign_app`: the chosen team's profile, a wildcard one included, embedded as `embedded.mobileprovision`, the
libraries then the app signed with that identity and the profile's entitlements, verified with `codesign
--verify` and by reading the team back. Signing, installing and launching on a device are the lead's.)

## E. Risks and questions

### Risks

| # | Risk | Effect | Mitigation | State |
|---|---|---|---|---|
| I1 | 64-bit titles need a guest window at a build-time address; a device may not have a free 5 GB range at a fixed place | No 64-bit title on a device without the entitlement or a translator change | The probe (P2); 32-bit first; options 1-3 in §B2 | Open, unmeasurable here |
| I2 | The 4 GiB backed map plus code, Metal and the system do not fit a device's address space | NSMBU does not start on a device | nxnative's 6 GB figure leaves 2 GB; the backed map could shrink to the regions the title uses | Open |
| I3 | Jetsam kills a title whose memory passes the app limit. NSMBU on macOS peaks at 2.8-2.9 GB resident, one run 3.8 GB (ledger A3, not investigated). nxnative gives no device limit table (§A9); its figures are address space (6 GB in one piece, 5 GB proven, `memory.md:22`), and its answer to the limit is the entitlement plus guest memory in files (`hle_svc.c:63-70`) | Killed with no line in the game's log | The probe reports `os_proc_available_memory()` at start, with and without the entitlement where the team can have it. Decision rule: under about 3 GB of room, NSMBU is not expected to hold a session and the A3 growth must be found first or the entitlement (a paid team, §D1) obtained; 4 GB or more, go ahead. The engine logs the figure every 10 s (§C2.5) so the last line before a kill says how close it was | Open |
| I11 | A device or install tool refuses the 32-bit modules' dynamic libraries inside the bundle | NSMBU's code does not load | The static fallback of P6 | Open, unmeasurable here |
| I4 | MoltenVK on iOS GPUs lacks something the renderer requires (`device.rs:425-430`) | No rendering | Same static fallbacks as macOS (docs/43 R1); measure on the simulator first, then the device | Open |
| I5 | winit's iOS lifecycle is too thin (background, safe area, no scenes) | Kills in background, wrong geometry | Own shims for what is missing; fall back to an own `UIApplicationMain` shell shaped like `main.m` | Open |
| I6 | Titles that translate shaders at run time cannot do so on iOS | Missing shaders | `--shaders-from` a native build, as web | Known limit |
| I7 | ExecuteProgram titles | Sonic X Shadow Generations stops at the game select | P11 | Known limit, first version |
| I8 | `.ipa` size: a title's data inside the zip; install tools' limits | Install fails for big titles | P11 (RomFS outside); nxrs's data folder is many files, so AltServer's 2 GiB single-file limit is less likely than nxnative's | Open |
| I9 | Something in the engine writes into the data folder at run time | Fails on a device (read-only bundle) while passing in the simulator, where the bundle is writable | P7's audit; a simulator check that the bundle is unchanged after a run | Open |
| I10 | 199 cfg sites widened wrongly change macOS behaviour | macOS regressions | Classification table reviewed in the wave doc; macOS tests re-run per crate | Open |

### Questions for the owner

Each was taken through protocol §6; what was checked is named.

- **Q1. Which title first?** Checked: the brief (NSMBU 32-bit with the backed map, Sonic X Shadow
  Generations 64-bit and large), the layout facts in §B2, ledger A1-A3 and A8-A9. **Recommendation:
  NSMBU.** It is the only shape with no fixed host address, its one 4 GiB reservation is inside what
  nxnative proved on a phone, and it is a single program. Sonic needs the 64-bit layout answer (I1), the
  second-program handoff (I7) and the most memory. Its open macOS items (ledger A2 hang, A3 memory
  growth) would come along and are not iOS work.
- **Q2. Signing route: answered by the owner, see §D1 (superseded 2026-12-12).** The owner's
  personal-account team, chosen by the lead, by SHA-1: a paid team with a wildcard profile. The first answer
  named another team, which is not to be used again.
- **Q3. May phase 2 run `rustup target add aarch64-apple-ios aarch64-apple-ios-sim` and download
  MoltenVK's iOS release (or its sources) into the worktree's `build/`?** Checked: the brief forbids
  Homebrew installs and Apple accounts, and is silent on rustup targets and source downloads; both are
  needed before any iOS compile (P0, P3). **Recommendation: yes;** neither touches Homebrew or an
  account, and the archive's source and SHA-256 are recorded like the codec archives.
- **Q4. Is a simulator build (`--target ios-sim`) wanted as a kept product, or only as this wave's test
  vehicle?** Checked: no document asks for it. **Recommendation:** keep it: it is the only iOS run the
  harness and CI can ever do without a device, and it costs one extra set of archives.

## F. Size and the first milestone

| Package | Size | Depends on |
|---|---|---|
| P0 toolchain | hours | Q3 |
| P1 engine compiles for iOS | 2-3 days | P0 |
| P2 layout + probe | 2 days (+ the owner's device run) | P1 |
| P3 MoltenVK | 1 day | P0, Q3 |
| P4 codecs | half a day | P0 |
| P5 UIKit front end | 4-6 days | P1 |
| P6 `--target ios` and packaging | 2-3 days | P1, P3, P4 |
| P7 files | 1 day | P5 |
| P8 harness | half to 1 day | P5, P6 |
| P9 CI | hours | P1, P6 |
| P10 docs | hours | all |

About three weeks of agent work to a first title in the simulator and as an unsigned `.ipa`; device
bring-up after that depends on what the probe and the first install show.

**Milestones, each with the checks that prove it** (`<sim>` = a booted simulator's id; paths are in the
worktree unless said):

**M0 — the engine on iOS without a game** (P0, P1, P3's link, P4, the spike and a stub of P5, the
packaging half of P6). Needs no title.

| Acceptance | Proved by |
|---|---|
| The engine's static libraries exist for both triples | `cargo build --release -p front -p runtime --target aarch64-apple-ios` and `--target aarch64-apple-ios-sim`; `otool -l` on one object of each `libnxfront.a` shows platform 2 (iOS) and 7 (simulator) |
| Other platforms unharmed | macOS `cargo test --release -p <each changed crate>` at the base's counts; the Linux and Windows `cargo check` of P1; `cargo build --release -p nxrs-cli -p front -p runtime` for the host |
| A UIKit app shows a frame drawn through MoltenVK in the simulator | `nxrs-build ios-probe --target ios-sim` (the probe app: the front end, the Vulkan device and swapchain, a cleared and labelled frame, the P2 report); `xcrun simctl install <sim> <app>`, `xcrun simctl launch <sim> <bundle id>`, `xcrun simctl io <sim> screenshot m0.png`; the PNG read and named in the report; the app's `Documents/run.log` shows the MoltenVK device line and the probe's lines |
| The same link for a device, as an unsigned probe `.ipa` | `nxrs-build ios-probe --target ios`; `unzip -l` shows `Payload/<Name>.app/` with the executable (mode 755), `Info.plist`, `legal/`; `otool -l` platform 2; `codesign -d --entitlements -` on the executable shows the increased-memory entitlement under an ad-hoc signature; `plutil -p` shows the keys of P6 |
| A test reads the same back | `cargo test --release -p nxrs-cli ios` (layout, modes, plist, entitlements, with a stand-in executable) |
| winit or own shell decided | the spike's table in `docs/waves/IOS-IPA.md` |

**M1 — NSMBU in the simulator** (P2 for the simulator, P5, P6 for a title, P7, P8).

| Acceptance | Proved by |
|---|---|
| NSMBU builds for the simulator, the native build untouched | `nxrs-build build <package folder> --target ios-sim --shaders-from <native data folder>` into `<title folder>/nxrs-ios/<name>/`; the native build's files' modification times unchanged |
| It reaches its title screen in the simulator, **or** the report gives the exact reason it cannot | a `play.py` run of an `nsmbu` simulator scenario (or by hand: `simctl install`, `launch`, control-socket `shot`); the sheets read; the title-screen shot named. If the picture is wrong, the log line that says why (§C2.1: which formats the simulator's device lacks; §C2.2: shaders) and the frame count reached; if MoltenVK cannot draw in the simulator at all, M1 becomes "boots to its first present" and the report says so |
| Nothing is written into the bundle | the bundle's files' modification times before and after the run; the save, `.ini`, log and caches under `simctl get_app_container <sim> <bundle id> data` |
| The harness's own tests | `python3 -m unittest scripts.test_play` |

**M2 — NSMBU and the probe as unsigned device `.ipa`s** (P6 for the device, P10).

| Acceptance | Proved by |
|---|---|
| `<name>.ipa` from `--target ios` | the M0 checks on the title's `.ipa` (`unzip -l`, `otool -l` on the executable and on each `code32` library, `codesign -d --entitlements -`, `plutil -p`), its size, and `build.json` |
| The probe `.ipa` beside it, and the steps for the owner | `docs/waves/IOS-IPA.md`: how to sign with the personal team (§D1), install, and return `Documents/run.log` |
| CI | the lead pushes the branch; the `CI` run green on Windows and Linux; the macOS job run once by hand |

**M3 (owner).** The probe's `run.log` from a device; then the title on the device.

## Appendix A — Commands run on this machine (2026-12-11)

Scratch files are in the worktree's `build/ios-probe/` (ignored by git, not committed).

| # | Command | Relevant output |
|---|---|---|
| 1 | `rustup target list --installed`; `rustup target list \| grep apple-ios`; `rustc --version` | installed: `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`; offered, not installed: `aarch64-apple-ios`, `aarch64-apple-ios-sim` (and macabi, x86_64); `rustc 1.100.1` |
| 2 | `xcodebuild -version`; `xcodebuild -showsdks` | `Xcode 26.0.1`, `Build version 17A400`; `iOS 26.0 -sdk iphoneos26.0`, `Simulator - iOS 26.0 -sdk iphonesimulator26.0` |
| 3 | `command -v xcodegen meson ninja cmake ios-deploy ideviceinstaller` | all in `/opt/homebrew/bin` except `ideviceinstaller` (none) |
| 4 | `xcrun simctl list runtimes`; `xcrun simctl list devices available` | `iOS 26.0 (26.0.1 - 23A8464)` available; iOS 17.4 and 17.5 "unavailable"; 11 devices under iOS 26.0, among them `iPhone 17 Pro` and `iPad Pro 11-inch (M4)` |
| 5 | `security find-identity -v -p codesigning`; `xcrun devicectl list devices`; `sw_vers` | at the start of the phase `0 valid identities found`; after the coordinator's update `2 valid identities found` (§D1); `No devices found.` both times; macOS 27.2.1 (26B131) |
| 6 | `xcrun --sdk iphoneos clang -target arm64-apple-ios26.0 -mcpu=apple-m1 -fobjc-arc vaprobe.m -framework Foundation -framework Metal`; `otool -l`; `codesign -dv` | links (with `mach_vm_map` / `mach_vm_deallocate` declared by hand: the SDK's `<mach/mach_vm.h>` is `#error mach_vm.h unsupported.`, the symbols resolve); `platform 2`, `minos 26.0`; `__PAGEZERO vmsize 0x0000000100000000`; `code object is not signed at all` |
| 7 | The same probe for `arm64-apple-ios26.0-simulator`, run with `xcrun simctl spawn <iPhone 17 Pro> vaprobe-sim` (and natively on macOS) | simulator: page 16384; fixed reservations ok at `0x7000000000` (1 GiB), `0xfff00000000` (256 MiB), `0xfff10000000`, `0x100000000000` (12 GiB), `0x100400000000` (64 GiB); REFUSED at `0x1d0000000` (kr 3) and `0x80000000` (kr 1); anywhere 4, 6, 8, 76 GiB ok; `metal device: Apple iOS simulator GPU, BC textures 0, ASTC 1`. macOS: the same pattern; `Apple M5, BC textures 1` |
| 8 | `xcrun simctl io <device> screenshot shot.png`; `SIMCTL_CHILD_NXPROBE=hello xcrun simctl spawn <device> /usr/bin/env`; a spawned binary binding an AF_UNIX socket | `PNG image data, 1206 x 2622`; `NXPROBE=hello`, `HOME=…/CoreSimulator/Devices/<id>/data`; `bind /tmp/nxrs_ctl_probe_<pid>: ok` |
| 9 | `grep -c -i iphone dm/games/*/README.md` (nxnative), counted non-zero | 150 notes |
| 10 | `grep -r 'target_os = "macos"' src/<crate>` per crate | runtime 65 sites in 14 files, os 53 in 27, cli 32 in 5, graphics 24 in 11, front 16 in 8, front3ds 5 in 2, runtime3ds 4 in 1 |
| 11 | `ls ~/.cargo/registry/src/*/winit-0.30.13/src/platform_impl`; `grep ios …/cpal-0.18.2/Cargo.toml`; `grep -A6 '\[features\]' …/ash-0.38.0+1.3.281/Cargo.toml` | winit: `android ios linux macos …`; cpal: dependency tables for `target_os = "ios"`; ash: default feature `loaded` (the run-time loader the iOS arm must not use) |
| 12 | `ls /opt/homebrew/lib/libMoltenVK* /opt/homebrew/lib/libvulkan*`; `brew list --versions` | `molten-vk 1.4.2`, `vulkan-loader 1.4.363.0`, macOS builds only; no `MoltenVK.xcframework` on the disk (`mdfind`) |

| 13 | `security find-certificate -a -c "Apple Development" -p \| openssl x509 -noout -subject -enddate`; `security cms -D -i <each .mobileprovision>` read for `TeamIdentifier`, `Name`, `ExpirationDate` | the two subjects of §D1, both valid to December 2027; 40 profiles in `~/Library/Developer/Xcode/UserData/Provisioning Profiles` and `~/Library/MobileDevice/Provisioning Profiles`: teams `56Y8E48KTM` and `2ALXA5F289` only, none `38TMCKFV3V`, none naming a memory or addressing entitlement |

## Appendix B — Statements from general knowledge, not verified in this phase

They are marked where used and each is checked by the package that depends on it: that the personal team
is a free one, which entitlements a free team can be granted, the 7-day expiry and the app-id and device
limits, and that only Xcode with the device attached can make its profile (§D1); that Khronos publishes an iOS static MoltenVK
and its minimum iOS version (P3); what winit's iOS backend does at suspend and with safe areas (P5, I5);
that `xcrun actool` can compile an icon catalog outside an Xcode project (P6; the fallback is the
legacy `CFBundleIconFiles` PNGs); that an installed simulator app, not only a spawned process, can bind
the control socket in `/tmp` (P8).
