# IOS-FIRST — Odyssey on the iPad (8a51e5a)

Plan before code: preserve the installed app's Documents and collect guest stacks,
waits and service traces first. Resolve the blocking frames against the normal
NSP build and test the causal correction. Check the shader and font warnings
against the execution path. Expected files: this wave, OS services or runtime
synchronisation as indicated by stacks, graphics shader storage if implicated,
and tests. No ledger edits.

Use only the original Super Mario Odyssey v0 NSP recorded in IOS-A64. Release-test
changed crates, cross-build the iOS front end, rebuild with nxrs-build, re-sign
using the supplied matching profile, install over the app, inspect device logs,
threads, memory and NXRS_SHOTS, restore the original environment and preserve saves.

## Installed build

Evidence relative to `build/play/ios-first/`. Backed up `original/Documents`;
no env.txt, empty save directories. Used launch environment variables only.
Lead's log: 1542 SVCs, zero submits and presents after 33.695 s. `trace.log` and
`trace/threads.txt` (installed build, host and SVC traces): zero frames in 23 s,
187 MB footprint, 289 MB peak at the 10 s sample. Main thread LR `0x4008bab34`
at both 15 and 45 s (original dump). In the NSP build's `main_0051.c`, the
back edge sleeps 100,000,000 ns while the call returning to `0x4008bab3c`
doesn't return 1. PLT `0x400bf0aa8` loads GOT `0x401e4e410`; the main NSO's
relocation identifies `nn::pl::GetSharedFontLoadState`, followed by address
and size. The trace stops at the state getter. The host tried Windows paths
on iOS and had no bytes. Use the existing Hind fallback after player fonts,
with the OFL notice already in legal/. Keep state based on actual slot data.

## Verification on the physical A14 GPU

`cargo test --release -p os`: 242 unit + 1 integration passed. New asset test
checks TrueType signature and bounds of cmap, glyf, loca and head; added with
the fix, not run red. The failure before the change was on hardware.
Built release nxrs-cli and `front --target aarch64-apple-ios`, then used the
IOS-A64 build command on the exact original v0 NSP (27,210 shaders reused).
Signed the Payload app with the supplied matching profile and entitlements,
verified `codesign --verify --strict`, installed over the existing app.
The CLI IPA remains unsigned. See `tests-os.log`, `cross-font.log`,
`build-font.log`, `install-font.log`.

`devicectl` console launches with timed exit, `NXRS_SHOTS` and separate
`NXOS_SAVE` roots under app tmp. Both exited 0, zero distinct service gaps.

* `font.log`, host trace: 19,692 bytes of Hind, then both address and size
  getters. First present 4.746 s, 2,433 frames in 48 s; peak footprint 863 MB.
  Read `font.jpg`: 6 s black, 12 s controller guide, 20/30/43 s Start menu.
* `normal.log`, no tracing: first present 4.832 s; 1,625 submits and presents
  by 33.156 s vs zero at 33.695 s before. 2,073 frames in 40 s. Final sample:
  920 MB resident, 753 MB footprint (859 MB peak), 2,113 MB room. Read
  `normal.jpg`: 5 s black, 9/15 s controller guide, 24/36 s Start menu with
  readable choices and animated cursor. Original 1600x900 pictures in
  `{font,normal}/captures/` (the latter also holds the earlier shots).

Normal run: 28 red lines through graphics 6.66 s: sampler capacity, two live
shader EPERMs, one stage header mismatch and 24 unknown stages. The warnings
persist across the fix; none stopped presentation. No further red lines near
the menu shots. No physical device route checks in play.py. No gameplay,
input, audio or full font coverage claim. Final `normal/games` identical to
`original/Documents/games` by recursive diff; env.txt still absent.
