# The iOS archives

Static arm64 libraries linked into the engine when it is built for iOS (docs/47 P3, P4): the three codecs here,
as the macOS ones beside them are (`MACOS-ARCHIVES.md`), and MoltenVK under `src/graphics/third_party/moltenvk`.
`ios-arm64` is for a device (`aarch64-apple-ios`), `ios-arm64-sim` for the simulator on an Apple-silicon Mac
(`aarch64-apple-ios-sim`). A build needs no other step and no network. Licences: `LICENSES/libopus.txt`,
`libvpx.txt`, `dav1d.txt`, `MoltenVK.txt`.

## Codecs (`src/os/build.rs`)

| Archive | Version | Bytes | SHA-256 |
|---|---|---|---|
| `opus/ios-arm64/libopus.a` | 1.5.2 | 621064 | `9d14d90884da5cf005edd1cbb6157b2abbded449cb4d2c1bde9532593d083916` |
| `vpx/ios-arm64/libvpx.a` | v1.14.0 | 699088 | `f175fcade534dfb0b4fa5785682aa7c51419259c49db09bffa08ebd4e148905c` |
| `dav1d/ios-arm64/libdav1d.a` | 1.5.1 | 1022824 | `9a6112611f912981b3114754917c2728e7222e17a4cebbc2a347abd1e422d7ea` |
| `opus/ios-arm64-sim/libopus.a` | 1.5.2 | 614104 | `25fde996607f89d0fadf2f275d80be0abb31d0f7c0f2e6890ac6f00b125390eb` |
| `vpx/ios-arm64-sim/libvpx.a` | v1.14.0 | 698440 | `a324ec5a159ac7ff4faef11170021a950e68576d52b1952f25a890d3b44ca5da` |
| `dav1d/ios-arm64-sim/libdav1d.a` | 1.5.1 | 1021968 | `ccc329551d3bacc4b657a46ff4a8a1f4979eec40dbd36b0abf36a3c84dfe989a` |

Sources and versions are those of the macOS archives (`scripts/build/macos-deps.sh`). Built by `bash
scripts/build/ios-deps.sh codecs` on 2026-12-11, macOS 27.2.1 (Apple silicon), Xcode 26.0.1's clang with the
iPhoneOS 26.0 and iPhoneSimulator 26.0 SDKs, meson and ninja from Homebrew (build tools only). The script is the
record; in short:

- Every compile: `-target arm64-apple-ios17.0` (device) or `arm64-apple-ios17.0-simulator`, `-isysroot` of the SDK,
  `-mcpu=apple-m1`, `ZERO_AR_DATE=1`, the fixed work folder `/tmp/nxrs-ios-codecs/<folder>`.
- `-mcpu=apple-m1` is the oldest supported chip (an M1 iPad; iPhones from the A17 Pro). dav1d adds every CPU feature
  its compile target promises to what it detects at run time, so a newer target runs instructions an M1 lacks
  (nxnative's finding: `dm/ios/tests/test_cpu_target.py`, SIGILL in the AV1 decoder).
- opus: `./configure --host=aarch64-apple-darwin --enable-static --disable-shared --with-pic --disable-doc
  --disable-extra-programs`.
- libvpx: `./configure --target=arm64-darwin21-gcc` (the macOS archives' target: arm64 NEON, Mach-O assembler
  syntax) with the iOS flags again as `--extra-cflags`, `--disable-runtime-cpu-detect`, the VP8 and VP9 decoders only.
- dav1d: `meson setup build --cross-file <generated>` (system `darwin`, subsystem `ios`, the same flags),
  `--default-library=static -Db_staticpic=true -Denable_tools=false -Denable_tests=false`.

Checked: every object is arm64, platform 2 (iOS) or 7 (simulator), `minos 17.0` (`otool -l`: 143, 122 and 71 objects
per build); two runs of the script on this machine gave the same six files byte for byte.

## MoltenVK (`src/graphics/build.rs`)

| Archive | Version | Bytes | SHA-256 |
|---|---|---|---|
| `src/graphics/third_party/moltenvk/ios-arm64/libMoltenVK.a` | 1.4.2 | 7132224 | `245e7e05926c55ae97ace1b1822190139d87bda5aaefbcfd2f5156e1287f448b` |
| `src/graphics/third_party/moltenvk/ios-arm64-sim/libMoltenVK.a` | 1.4.2 | 7096968 | `7010ece7184ec13f7e4da30a3b5eeae633834c2a02db8d186abf32ee08a73761` |

Not built here: Khronos's official release v1.4.2 (published 2026-07-24), the version the macOS port was measured on
(docs/43 R1). `bash scripts/build/ios-deps.sh moltenvk` downloads and checks:

| Release asset | Bytes | SHA-256 | Taken from it |
|---|---|---|---|
| `https://github.com/KhronosGroup/MoltenVK/releases/download/v1.4.2/MoltenVK-ios.tar` | 34535424 | `b5d947b1660e6e9fed40b9cd2387e160aaab9e80b775c0cef7e14059405178c1` | `MoltenVK/MoltenVK/static/MoltenVK.xcframework/ios-arm64/libMoltenVK.a`, unchanged; `MoltenVK/LICENSE` as `LICENSES/MoltenVK.txt` |
| `…/MoltenVK-all.tar` | 180474368 | `562a15a29bc358446a56a4091c5f7e08f604184187c1d34f712148b61ef17276` | `…/ios-arm64_x86_64-simulator/libMoltenVK.a`, its arm64 slice (`lipo -thin arm64`: rustc bundles a thin archive; the iOS tar has no simulator slice) |

The SHA-256 of both assets are the digests GitHub's release API reports for them. Each archive is one object,
arm64, platform 2 or 7, `minos 15.0`. MoltenVK is C++ and uses Metal, IOSurface, QuartzCore, UIKit, CoreGraphics
and Foundation: a game's link names `-lc++` and those frameworks (`src/cli/src/cc.rs`).

## Rebuilding

`bash scripts/build/ios-deps.sh codecs` and `bash scripts/build/ios-deps.sh moltenvk` write the archives in place
and print each one's size, SHA-256, platform and minimum iOS; update the tables when they change.
