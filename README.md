<p align="center">
  <a href="https://nxrs.app"><img src="docs/images/readme/banner.png" alt="nxrs" width="100%"></a>
</p>

<p align="center">Turn your Switch games into native PC games, or into web games that run in your browser.</p>

<p align="center">
  <a href="https://github.com/ChrisColeTech/nxrs/releases/latest"><img src="https://img.shields.io/badge/Download-latest-b5f36b" alt="Download"></a>
  <a href="https://nxrs.app"><img src="https://img.shields.io/badge/Website-nxrs.app-b5f36b" alt="Website"></a>
  <a href="https://github.com/ChrisColeTech/nxrs/actions/workflows/ci.yml"><img src="https://github.com/ChrisColeTech/nxrs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a>
</p>

<p align="center">
  <a href="#install">Install</a> •
  <a href="#getting-started">Getting started</a> •
  <a href="#build-from-source">Build from source</a> •
  <a href="#credits">Credits</a>
</p>

<p align="center">
  <img src="docs/images/readme/hero.gif" alt="nxrs building Mario Kart 8 Deluxe natively and for the web, then playing both to its title screen" width="100%">
</p>

> [!IMPORTANT]
> No games, keys or firmware are included. Use your own legally obtained dumps and keys.

## Key features

- **Recompiled, not emulated.** Each game is translated to native code ahead of time.
- **Native or web.** Build a Windows or Linux program, or a WebAssembly build.
- **Bring your own games.** NSP, NUP, XCI or game folders, with updates and DLC.
- **Built in Rust,** from the translator to the runtime.

## Install

Download for Windows or Linux, unpack it anywhere and run nxrs. There is nothing else to install: the tools nxrs
builds games with come in the download.

| OS | Download |
|---|---|
| **Windows&nbsp;10&nbsp;/&nbsp;11** | [x64&nbsp;(.zip)](https://github.com/ChrisColeTech/nxrs/releases/latest/download/nxrs-windows-x64.zip) |
| **Linux** | [x64&nbsp;(.tar.gz)](https://github.com/ChrisColeTech/nxrs/releases/latest/download/nxrs-linux-x64.tar.gz) |

You need a 64-bit PC (a CPU with AVX2) with a Vulkan graphics card. Run `nxrs.exe` on Windows, `nxrs/nxrs` on
Linux. **Settings > Engine** checks your PC.

## Getting started

1. **Add game** and choose an NSP, NUP, XCI or game folder.
2. For NSP games, install your keys once: **Keys > Install keys** and pick your `prod.keys`.
3. Press **Build**. The first build of a game takes a few minutes.
4. Press **Play**.

Add updates and DLC, and choose which version to build, from the game's menu.

## Build from source

With [Rust](https://rustup.rs/), the [Vulkan SDK](https://vulkan.lunarg.com/), LLVM and the Visual Studio Build Tools:

```powershell
git clone https://github.com/ChrisColeTech/nxrs
cd nxrs
scripts/build/build.ps1 -Run
```

This builds the app into `dist/nxrs` and starts it.

### An iOS build (experimental)

**One title has run on one device, and its picture there is not yet confirmed right.** What exists (docs/47,
docs/waves/IOS-IPA.md): on an Apple-silicon Mac with Xcode and its iOS platform, a 32-bit or 64-bit title builds as an iOS
app, packed as an `.ipa`. New Super Mario Bros. U Deluxe starts and runs with sound on an iPad (10th generation,
A14, 4 GB); the runs so far showed missing textures, then models gone black as the app ran out of memory, and the
corrections for both have not been seen on the device yet. In the iOS simulator a title starts and stops where the
renderer needs a real GPU. The experimental 64-bit app uses a fixed guest address range. Super Mario Odyssey
reached graphics initialization in the simulator; device startup is unverified (docs/waves/IOS-A64.md).

The app has an on-screen pad (both sticks, the D-pad, every button; its gear is the menu: Frame Rate, the pad's
size and opacity, Quit) and takes controllers through Apple's GameController framework, as the macOS build now
does. It is held while it is not in front.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release -p nxrs-cli -p front -p runtime
cargo build --release -p front --target aarch64-apple-ios --target aarch64-apple-ios-sim
target/release/nxrs-build build <game>.nsp --target ios --shaders-from <the native build's data folder>
```

The result is `<the game's folder>/nxrs-ios/<name>/<name>.ipa`, unsigned: install it with a sideloading tool, which
signs it with your Apple ID (`--sign <SHA-1>` signs with an identity from `nxrs-build ios-identities` instead, and
needs a development profile for it; `--sign` with any other target is refused). Device floor: iOS 17; the renderer
comes up on an A14, where the GPU has no BC texture formats (they are decoded on the CPU) and a 4 GB device's
memory limit for an app, about 2.8 GB, is what a title has to fit. The app's log, settings and save are in its
Documents folder (the Files app); switches go into `Documents/env.txt`, one `NAME=VALUE` a line
(`NXRS_SHOTS=20,40` writes pictures at those seconds into `Documents/captures`). `nxrs-build ios-probe --target ios` builds a small probe app that writes a device's address space, memory
limit and GPU into its `Documents/run.log`: the first thing to run on a new device.

**The second form: a game folder for nxrs mobile** (docs/48, docs/waves/IOS-LAUNCHER.md; built, run in the
simulator, not yet on a device). `--ios-layout folder` writes `<name>.nxrsgame` instead of an app: the game's
data, its code as libraries and its own engine as `code/engine.dylib`, with `game.json` and a `checksums.sha256`
of every file. It is played by nxrs mobile, a separate launcher app for iPad and iPhone that holds no engine and
reads game folders from a folder you choose (a USB drive, for one), so a game is not installed one by one.

```sh
target/release/nxrs-build build <game>.nsp --target ios --ios-layout folder --sign <SHA-1> --shaders-from <native data>
```

A game folder is always signed (`--sign none` is refused): a device loads its code only when the team that signed
the launcher signed the code too. `nxrs-build ios-resign <folder> --sign <SHA-1>` signs a folder again without
rebuilding. In the desktop launcher, Build > iOS asks which form to make, and Settings > iOS names the games drive
a folder is copied to and has **Sign again**. `nxrs-build ios-host --target ios-sim` builds a minimal host app
that runs one game folder: the reference for the contract (docs/LAUNCHER_CONTRACT.md, "iOS game folders").

## Credits

Built on mkw-recomp, LAS Recomp, totk-pc-recomp, nxnative, Ryujinx and others; see [LICENSES](LICENSES/). HD rumble
uses Three-Dola's RenHDrum 0.5.0 (MIT OR Apache-2.0, used under MIT; `src/os/third_party/renhdrum/`). nxrs is MIT
licensed and not affiliated with Nintendo.

Games, compatibility and more at [nxrs.app](https://nxrs.app).
