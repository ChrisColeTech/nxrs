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

**No title has run on an iOS device yet.** What exists (docs/47, docs/waves/IOS-IPA.md): on an Apple-silicon Mac
with Xcode and its iOS platform, a 32-bit title builds as an iOS app, packed as an `.ipa`; in the iOS simulator it
starts and stops where the renderer needs a real GPU. 64-bit titles are not built for iOS.

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release -p nxrs-cli -p front -p runtime
cargo build --release -p front --target aarch64-apple-ios --target aarch64-apple-ios-sim
target/release/nxrs-build build <game>.nsp --target ios --shaders-from <the native build's data folder>
```

The result is `<the game's folder>/nxrs-ios/<name>/<name>.ipa`, unsigned: install it with a sideloading tool, which
signs it with your Apple ID (`--sign <SHA-1>` signs with an identity from `nxrs-build ios-identities` instead, and
needs a development profile for it). Expected device floor, not yet shown on one: an iPhone with an A17 Pro or
newer, an iPad with an M1 or newer, iOS 17. The app's log, settings and save are in its Documents folder (the Files
app). `nxrs-build ios-probe --target ios` builds a small probe app that writes a device's address space, memory
limit and GPU into its `Documents/run.log`: the first thing to run on a new device.

## Credits

Built on mkw-recomp, LAS Recomp, totk-pc-recomp, nxnative, Ryujinx and others; see [LICENSES](LICENSES/). HD rumble
uses Three-Dola's RenHDrum 0.5.0 (MIT OR Apache-2.0, used under MIT; `src/os/third_party/renhdrum/`). nxrs is MIT
licensed and not affiliated with Nintendo.

Games, compatibility and more at [nxrs.app](https://nxrs.app).
