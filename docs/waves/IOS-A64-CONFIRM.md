# IOS-A64-CONFIRM — Odyssey native A14, base 8440520

Plan before code: verify the existing Start path. The historical Start pictures do
not show a failed A. Trace player 1 through input and HID to the actual guest read;
bit 0 down then up with screen advancement refutes a basic confirm failure. Follow
the next prompt through movement, audio and scratch save/restart. Check actual
draw consumers before attributing any visual fault to registration warnings.

Expected tracked files: this record; only if reproduced, the responsible source
and regression tests (candidates `src/os/src/{input,services/hid.rs}` or
`src/front/{adapter/ios_pad.m,src/window_macos.rs}`), coordinating shared edits.
Keep fixtures and evidence under `build/play/ios-a64-confirm/`.

1. Check space and existing outputs, protect and verify backups before changes.
   Build release CLI and device front, run release suites and harness checks.
   Use IOS-A64's original v0 NSP and configured output; verify personal signing.
2. Wait for explicit second-slot release. Preserve installed app, Documents,
   settings and saves. Use timed launch environment only, isolated `NXOS_SAVE`,
   `NXRS_CONTROLLER_TRACE`, `NXRS_SHOTS` and deliberate spaced inputs.
3. Read captures and logs around each step, check anomalies, first present
   (historical 4.832 s), frame tails and peak footprint (historical 859 MB).
   Verify restoration. Correct only a demonstrated cause and recheck on hardware.

## Host preparation

Historical `nxrs-ios-launcher` checkout absent; comparisons use the archived
IOS-FIRST account. Initial shared disk free: 130 GiB. APFS-cloned the entire
configured `nxrs-ios/SuperMarioOdyssey` output into `original-output` in the
evidence directory. Recursive byte comparison and strict backup signature
verification passed. The signing certificate matches an available identity;
the old Payload entitlements match the personal mobile Odyssey plist.

`baseline.json` uses the native app's Documents working directory
(`src/cli/src/ios.rs`); first seed a new sibling tmp subdirectory with the
backed-up INI. Use console stderr, redirect captures, frame CSV, audio and save
there, and check for `env.txt` overrides before launch. The CSV requires a
fresh path. The first A at 27 s lasts 450 ms; inspect 25/29/32/35 s before
interpreting the second A at 37 s. Input and shot clocks start separately;
use logged guest and capture times. `script::press` sets and clears SCRIPT;
HID `player_input` merges it with KEYS/PADS. `fill` traces button changes
after style selection, before writing buttons and direction bits. Axes alone
do not trigger that trace. Scripted confirmation cannot verify UIKit hit
testing or physical controller mapping. No Odyssey scenario in `play.py`.
