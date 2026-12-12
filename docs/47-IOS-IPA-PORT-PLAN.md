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
- **Verified here:** both targets build; `cargo test` on macOS still passes for every changed crate.
  **Not here:** that the code runs on a device.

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
  CoreVideo, CoreMedia, GameController, CoreHaptics; the exact list is what the link asks for. `relink`
  works from the kept objects as on other targets.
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

`security find-identity -v -p codesigning` now lists two identities (Appendix A, command 5). Their
certificate subjects, read with `openssl x509 -noout -subject`:

| Identity (common name) | SHA-1 | Team (OU), organisation (O) | Use |
|---|---|---|---|
| `Apple Development: chris.cole@signetjewelers.com (CRGA2VS9GJ)` | `516AE0C294B2C3D7DB03E23D917E956316AABF41` | `38TMCKFV3V`, Chris Cole: the owner's personal team | **The only one this port may use** (owner's decision) |
| `Apple Development: Chris Cole (V75B5T9CZV)` | begins `3545D1E1`, ends `0D57B9C5` | `56Y8E48KTM`, Sterling Jewelers, Inc.: a company's | **Never** |

The names mislead: the personal team's identity carries a company e-mail address and the company's
carries the owner's name. So every signing command names the identity by its SHA-1
(`codesign --sign 516AE0C2…`), never by `Apple Development` or by a name prefix, and passes the team
`38TMCKFV3V` explicitly wherever a tool could choose one (`DEVELOPMENT_TEAM=38TMCKFV3V`). The 40
provisioning profiles on this disk all belong to the company teams `56Y8E48KTM` and `2ALXA5F289`
(Appendix A, command 13); none is for the personal team, and none of them is to be used. Phase 2 adds a
test that the signing helper refuses any identity whose certificate's OU is not `38TMCKFV3V`.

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
for the owner's device: `scripts/ios/sign.sh <app> <profile>` embeds the personal team's profile as
`embedded.mobileprovision`, signs with the SHA-1 above and the profile's own entitlements, and verifies
with `codesign --verify` and by reading the team back. The profile for a free team can only be made by
Xcode with the device attached (a one-file stub project with the same bundle id and
`DEVELOPMENT_TEAM=38TMCKFV3V`, automatic signing); it is then reused until it expires. Install is
`xcrun devicectl device install app`. None of this can be exercised until a device is attached.

## E. Risks and questions

### Risks

| # | Risk | Effect | Mitigation | State |
|---|---|---|---|---|
| I1 | 64-bit titles need a guest window at a build-time address; a device may not have a free 5 GB range at a fixed place | No 64-bit title on a device without the entitlement or a translator change | The probe (P2); 32-bit first; options 1-3 in §B2 | Open, unmeasurable here |
| I2 | The 4 GiB backed map plus code, Metal and the system do not fit a device's address space | NSMBU does not start on a device | nxnative's 6 GB figure leaves 2 GB; the backed map could shrink to the regions the title uses | Open |
| I3 | Jetsam kills a title whose pool exceeds the app limit | Crash without a log line | Increased-memory entitlement in the ad-hoc signature; log `os_proc_available_memory()` at start; guest-in-files later (P11) | Open |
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
- **Q2. Signing route: answered by the owner (2026-12-11), see §D1.** The personal team `38TMCKFV3V`
  only, by SHA-1; never team `56Y8E48KTM`. It is taken to be a free team, so the plan assumes 7-day
  profiles and neither memory nor addressing entitlement. What remains for the owner: attach the device
  once so Xcode can register it and make the profile; and, only if §D1's two conditions arise, decide on
  a paid membership. **Recommendation:** no membership now; decide after the probe's `run.log`.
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

**Milestones, each provable on its own:**

- **M0 (2-4 days: P0, P1, the link half of P3, a stub of P5).** `libnxfront.a` for both iOS triples; a
  UIKit app with no game that starts the front end, creates the MoltenVK device and swapchain and shows a
  cleared frame in the simulator, saved by `simctl io screenshot`; the same objects linked for
  `aarch64-apple-ios` and packed as an unsigned probe `.ipa` whose layout and entitlements a unit test
  reads back. Proves: the toolchain, the cfg sweep, MoltenVK linked statically, the bundle and zip. Needs
  no title and no owner input beyond Q3.
- **M1.** The first title built with `--target ios-sim`, booted in the simulator through `play.py`, sheets
  read.
- **M2.** The same title as an unsigned `.ipa` from `--target ios`; the probe build to the owner.
- **M3 (owner).** The probe's `run.log` from a device; then the title on the device.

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
