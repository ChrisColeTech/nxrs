# Standalone iPad player and games on USB

2026-12-12 · Replacement plan for docs/48, path A. **Proposal, not a working build.**

Install one signed nxrs app. Pick the drive's `nxrs` folder in Files. Tap a game to play.
Add another compatible game on the Mac, reconnect, refresh and play it with the **same installed app**.
No install, signing, extraction or temporary game files on the iPad. Without the drive, the player opens
and shows the library as offline. It cannot play the game.

## What has to change

The equivalent of a video decoder is the engine **plus a way to execute a game's instructions as data**.
Today the Mac turns those instructions into native iOS libraries. Moving only `engine.dylib` into the
app would still leave NSMBU's `main.dylib` and `sdk.dylib` (about 322 MB) to stage at every launch.
Bundling them with the player would require a new app for every library change. Neither meets the goal.

The exFAT test in [48 §1.2](48-IOS-LAUNCHER-PLAN.md) could read data but the iPad sandbox refused
executable mapping. Design for ordinary reads, without a debugger, JIT or a change of drive format.
Use RAM for working memory and bounded read buffers. Keep only saves, preferences, library metadata
and bounded diagnostics locally. No disk-backed game cache, including repacked textures or shaders.
Ship any required prepared assets on the drive. Treat the selected folder as read-only.

**Main unknown: speed and correctness on the owner's iPad.** NSMBU is a 32-bit ARM (A32) title.
`src/runtime/src/interp/mod.rs` has an interpreter-only path for A64; it does not solve A32.
`src/runtime/src/a32/run.rs` explicitly stops at unhandled INTERPRET sites. The hosted iOS path
currently supports a probe and A32 native modules. This is new runtime work, not an Xcode setting.
The previous native result (~38 fps, docs/48 §1.2) already leaves little room for overhead.

## Two independent build products

| Producer | Output | When |
|---|---|---|
| nxrs engine build → `nxrs-mobile` Xcode target | One signed `NxrsMobile.ipa` containing the Swift UI, hosted engine, renderer, system services and generic instruction handlers | Player updates only; build with no game inputs |
| `nxrs-build` on the Mac → desktop launcher export | One portable `<title>.nxrsgame/` per title, no Apple identity or provisioning | Add or update a game |

Proposed user command, **not implemented**: `nxrs-build build <source> --target ios --ios-layout portable`.
Use the configured build folder. Expose **Export for standalone player** only after device proof.
Keep the existing per-game app build for comparison. Do not reinterpret format 1 as portable.

```text
nxrs/<title>.nxrsgame/
  game.json          format 2, stable title ID, name, guest ISA, program version, required features
  cover.jpg          optional
  program/           module map, entry points, relocations and non-native instruction records
  data/              RomFS, required ExeFS data, prepared graphics assets, updates and DLC
  legal/
  checksums.sha256   complete file inventory except itself
```

The Mac should reuse the translator's decoding and address analysis to emit compact operations,
operands and guest branch targets instead of C compiled into Mach-O. The installed player interprets
those records using built-in handlers. Start with basic blocks; fuse frequent sequences only if
measurements justify it. Include a defined path for indirect targets missed by static analysis
(decode guest bytes as data or reject unsupported targets explicitly). No host pointers in the
format. Version the operations independently of the folder. Validate paths, sizes, indices, guest
memory accesses and jump targets; checksums detect corruption, not trustworthiness.

## Implementation order and stop conditions

1. **Prove the hard part first (nxrs).** Trace the A32 module registration, dispatch and service
   callbacks used by `src/front/src/hosted.rs`. Select a representative hot NSMBU workload from
   the native baseline, including memory, branches, SIMD and host calls. Export a small instruction
   fixture and run it through a statically linked release player on the iPad. Compare registers,
   memory results and callback order with native execution. Measure time and peak memory on the
   same device, without a debugger. Use the workload's actual calls per frame to estimate cost.
   If this subset alone exceeds the frame budget, optimize and remeasure before building out the
   format or UI. A menu, simulator run or A64 demo cannot pass this test.
2. **Prove one game end to end.** In `src/cli/src/pipeline.rs` branch before native module
   compilation; add a separate portable writer beside `ios_folder.rs`. Implement the remaining
   A32 operations, loader, thread entry, exceptions and guest↔host callbacks needed by NSMBU.
   Add a portable start to `src/front/src/hosted.rs` and the `nxrs_mobile.h` bridge. Link the
   engine archive and dependencies once into the Swift target via `project.yml`, with matching
   device/simulator builds. `App/Host/EngineHost.swift` calls the linked entry directly.
   Use a minimal drive picker and start path for this proof. Inspect the IPA for title content
   and the export for native libraries. Test actual gameplay before polishing the library.
3. **Measure playability.** Run the same level, inputs and duration on the native baseline and
   portable player. Record cold launch, frame times (median and p95), game speed, audio underruns,
   peak memory, drive reads and app-container writes. Proposed initial floor: sustained 30 fps
   (33.3 ms/frame) for ten minutes with correct game timing, responsive controls and stable audio.
   A game that runs in slow motion fails even at 30 fps. If it misses, report the measured gap
   and bottleneck. Do not silently switch to local staging or a title-specific IPA.
4. **Finish the player and exporter.** In `Packages/NxrsKit` scan manifests and covers only;
   hold security-scoped access from open through teardown. Read assets on demand, with bounded
   prefetch. Route saves by stable ID and disable writes such as `discovered.tsv` under game data.
   Replace code-copy, keep-code, signing and Copy to iPad controls with Play, Refresh and Verify.
   Explain old folders as “Re-export on Mac”; distinguish unsupported versions from damaged files.
   On disconnect or read failure stop safely, preserve the last good save and offer reconnect.
   Replace process exit on Quit with session teardown; reset threads, renderer and global state
   before releasing the drive. Update both contracts, generated docs, CI and packaging scripts.
5. **Acceptance on hardware.** Install once, then export a second compatible title. Start A,
   quit to the library, start B, return to A and resume a save. Repeat after cold restart,
   disconnect during play and reconnect. Check missing, truncated and corrupt packages.
   Trace file writes during play as well as comparing storage before and after: deleting a
   temporary copy at quit would hide it. Verify no title payload in the app, tmp, Documents or
   Caches, no writes to the game folder, and no app rebuild or Mac connection to play B.

## Drive recovery is separate

The existing USB copy is incomplete and the medium returned bad data. Use known-good media for
proof. Re-export from the verified Mac source, not the partial USB folder. Write a new `.part`
directory, require a readable nonempty inventory matching the Mac's file list, remount and hash
every file against the Mac original before publishing under a new name. Preserve existing folders
and saves. On any mismatch stop and retain the Mac source. A repaired format-1 copy would still
require staging; it is not the deliverable.

## Hardware preflight · 2026-12-12

The 10th-generation iPad (iPad13,18, iPadOS 18.6) was paired over USB with Developer Mode enabled.
`devicectl` read the installed native game's diagnostics. Its existing 19:04–19:07 run is **not a
gameplay baseline**: `run.log` records `hops.png` at present 4554 (104.56 s), but the image shows
the Acorn Plains-1 intro card after the scripted inputs. For the comparison, wait for a verified
playable frame before starting the input sequence and check movement in successive captures.
The Mac's existing format-1 device export passed `shasum -a 256 -c checksums.sha256` (11,725 entries).
Read-only comparison against that Mac inventory on the reconnected USB drive: 4,817 matched,
6,908 missing, zero mismatches or read errors. This confirms the partial copy, not write reliability.
