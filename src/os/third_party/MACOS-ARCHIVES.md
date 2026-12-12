# The macOS codec archives

Static arm64 libraries for macOS 12.0 and later, linked into the engine by `src/os/build.rs` the way the Windows
archives beside them are (`opus/libopus.a`, `vpx/libvpx.a`, `dav1d/libdav1d.a` are the Windows x86-64 ones and are not
touched). A build on a Mac needs no other step, no Homebrew and no network. The licences are the ones already in each
folder and in `LICENSES/` (`libopus.txt`, `libvpx.txt`, `dav1d.txt`).

| Archive | Source | Version | Bytes | SHA-256 |
|---|---|---|---|---|
| `opus/macos-arm64/libopus.a` | `https://downloads.xiph.org/releases/opus/opus-1.5.2.tar.gz` | 1.5.2 | 752392 | `e2c620e0bd3aed6ef2c7e61a9b3ecc0f069a96e1448d6605a2e07f8d387eb78f` |
| `vpx/macos-arm64/libvpx.a` | `https://chromium.googlesource.com/webm/libvpx`, tag `v1.14.0` | 1.14.0 | 701064 | `8f691219048ee4ecbbdad58e2725fa26a836667139026610c2589667c47cb166` |
| `dav1d/macos-arm64/libdav1d.a` | `https://code.videolan.org/videolan/dav1d/-/archive/1.5.1/dav1d-1.5.1.tar.gz` | 1.5.1 | 1022824 | `029d55ec5fd8456a210306fb447d76736378e020492c2aa9db4684afc57a31ae` |

2476280 bytes in all. The versions are those of `scripts/build/linux-deps.sh` (the Linux release) and of the Windows
archives' libopus and libvpx.

## How they were built

`bash scripts/build/macos-deps.sh codecs` on 2026-12-11, on macOS 27.2.1 (Apple silicon) with Apple clang 17.0.0
(clang-1700.3.19.1), the macOS 26.0 SDK, meson and ninja from Homebrew (build tools only: nothing of Homebrew is in
the archives). The script is the record; in short:

- Environment for all three: `MACOSX_DEPLOYMENT_TARGET=12.0`, `CC=clang`, `CFLAGS="-arch arm64
  -mmacosx-version-min=12.0"`, `ZERO_AR_DATE=1` (archives without timestamps), the fixed work folder
  `/tmp/nxrs-macos-codecs` (libvpx keeps its configure line, with the prefix, in `vpx_config.c`).
- opus: `./configure --enable-static --disable-shared --with-pic --disable-doc --disable-extra-programs`.
- libvpx: `./configure --target=arm64-darwin21-gcc --enable-static --disable-shared --enable-pic
  --disable-vp8-encoder --disable-vp9-encoder --disable-examples --disable-tools --disable-docs
  --disable-unit-tests` (the VP8 and VP9 decoders only; NEON).
- dav1d: `meson setup build --buildtype=release --default-library=static -Db_staticpic=true -Denable_tools=false
  -Denable_tests=false`.

Checked: every object is arm64 with `minos 12.0` (`otool -l`: 143, 122 and 71 objects); the archives reference
nothing outside libSystem (`nm -u`); two runs of the script on this machine give the same three SHA-256.

## Rebuilding

`bash scripts/build/macos-deps.sh codecs` writes the three archives here and prints their sizes, SHA-256 and minimum
macOS; update the table when they change. Another compiler or SDK version gives other bytes.
