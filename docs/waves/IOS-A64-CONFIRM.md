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

## Persistent gameplay checkpoint (owner addition)

Keep the full empty-save startup regression separate from the short route.
After allocation, advance through Start and opening cutscenes into player
control and use the game's save or autosave. Fully exit before extracting
committed data (`src/os/src/services/fs.rs`: `user1`, not `user1.work`,
`.new` or `.old`). Preserve a verified, read-only master with a hash inventory
in a unique directory under `/Users/chris/Projects/nxrs/build/saves/IOS-A64-CONFIRM/`
outside this worktree. If unavailable, stage under wave `build/saves/` for
lead transfer. Use only copies for subsequent launches.

Restore a verified copy into a fresh isolated tmp save root. Cold launch,
select Continue, capture the loaded scene and movement, and check the master
again. Record the shortest demonstrated route, unavoidable menus and timings,
title version, save location, logs and captures. If blocked, identify the
last verified milestone and pursue the nearest persistent gameplay checkpoint.
Reserved `odyssey-v0-8440520.BtTDTckw/` at the designated destination.

## Host checks

Release CLI and `front --target aarch64-apple-ios` built. `scripts.test_play`
33 passed (python3 -B, `py` unavailable; unclosed-file ResourceWarning).
Release `front` 31 passed. The concurrent CLI run failed only
`mac_publish::tests::interruption_on_each_side_of_commit` with a lock conflict
on its `sxsg-cut-verified` fixture. Full CLI rerun with `--test-threads=1`
101 passed, 5 ignored. OS 265 passed; runtime 139 passed, 2 ignored.
See `tests.log`, `tests-cli-serial.log`, `tests-os-runtime.log`; counts
exclude nested subprocess repeats. No behavior changes or new tests.

Ran IOS-A64's exact original v0 NSP command with the worktree release CLI.
Version 1.0.0, main `3ca12dfaaf9c82da064d1698df79cda1`, title-only profile
match. `relink.log`: 125 units reused, 27,210 shaders reused with zero failures.
The CLI IPA is ad hoc. Signed the configured Payload separately with the
original personal identity, byte-identical provisioning profile and matching
mobile entitlements. Deep strict verification passed. Executable UUID
`6F4B53F1-34F6-35CD-BF72-EB37DC0BBFDA`, previously
`264E3432-1A66-3A5D-92B8-707EA2B87D65`. See `engine.sha256` and `signed.sha256`.
`unzip -tq` passed.

## Physical preflight — blocked, slot released

2026-12-13 17:24 local: read-only `devicectl device info` found an existing
SuperMarioOdyssey process (9984) at the installed 1.0.0 bundle path, as well
as NSMBU (9884) and NxrsMobile (9983). None belongs to this wave. The process
listing gives no foreground or ownership verdict. No install, launch, process
change or container access. See `preflight-{processes,odyssey,lock}.json`.
Resume only after owner confirmation that Odyssey has been closed and the
device is free, lead reallocation, and fresh preflight. Never reuse these PIDs.

## Host follow-up plan before code

Read-only `nxrs/build/play/lead-device-20261213-1831/odyssey/`: all ten
pictures reviewed (`recovered.png`). Guide at 9–15 s, Start with A Confirm
at 20–43 s. The recovered `run.log` is not that run: missing font at 4.364,
zero presents at 43.738, SIGTERM at 46.961. IDs 0x1ff, styles 0x7, FullKey
on ID 0; INI docked. Both `user1` and `user1.work` empty.

`npad_states_and_players` covers keyboard A down, `test_run_opens_no_controller`
peeks scripted A. Neither checks scripted release in guest memory. Add one
isolated test in `src/os/src/services/hid.rs`: run the actual NXRS_KEYS
worker with a short A tap, synchronize after release and read consecutive
FullKey reports through the service ABI. Check connection, latch and release
without timing-dependent sleeps. Run focused and full release OS tests.
No production changes or device access for this follow-up.

### Result and hardware route

`b612844`, test-only. `NXRS_CONTROLLER_TRACE=1 cargo test --release -p os --lib
scripted_a_tap_reaches_fullkey_once -- --nocapture` passed first run.
`fullkey.log`: `NXRS_KEYS` worker issued `0:A~0`, then signalled the test
after release. Two `states_fullkey` calls with count 1 read ID 0, connected,
buttons `0x0001` then `0x0000` at OS 0.008 s. This tests a tap shorter than
the polling interval, including the latch, without a real controller or
manually injecting a report. The test calls the service, not game code.
Full release OS 265 unit + 1 integration passed (`tests-os-fullkey.log`),
harness 33 passed, iOS cross-build passed. The rebuilt archive differs
bytewise (`engine-after-test.sha256`); the signed app still matches
`signed.sha256` and was linked against `engine.sha256` before this test.

The signed executable contains both FullKey getters, NXRS_KEYS, controller
trace, capture, timing, INI, files and save overrides. `start_workers` starts
input before the front thread; `input::start` registers and starts the
script. Native A64 boot uses `NXOS_SAVE` directly. `NXRS_TEST_ROUTE` is not
needed. This is a host-checked path, not evidence of a device launch.

1. On reallocation repeat preflight and verify backups. Seed fresh tmp
   settings from the verified current INI. Use `baseline.json` for empty-save
   startup, capturing Start before A and the next screen before another A.
   Follow the observed prompts, not a presumed menu. Let cinematics finish
   unless a skip prompt is confirmed. Use timed `NXRS_KEYS` or `on:<file>`
   only after observing the corresponding file open. Capture first control,
   normal movement and a real save. The first-commit log is not evidence
   of progress; check committed bytes after exit and actual reload.
2. Verify full process exit, pull the isolated save, hash and protect committed
   files. Round-trip a new copy through a distinct tmp root and compare bytes
   before launching. `continue-candidate.json` is an **unrun** timing sketch:
   verify Continue is selected, calibrate from cold-load pictures, then move
   right and left with brief A+stick chords followed by stick-only holds.
   This exposes axis signs on button transitions. Require matching movement
   pictures, fresh PID, scratch mount and unchanged master and original saves.
   Both launch JSONs checked for distinct scratch roots. No verified skip,
   cold-load duration or gameplay checkpoint yet.

## Device phase (lead allocation, 18:44 local, iPad first, 75 minutes)

Plan before new code. Odyssey no longer runs on the iPad; the lead's copy of
the app container saves is empty directories, so copy Documents again
(`device-phase/documents-before`, hashed). Update the installed app in place
with the verified personal Payload (team 68UXRFWBF2). Launch by
`devicectl ... process launch --console` with the variables of
`baseline.json` and a fresh tmp save root. One deliberate A down/up first:
if the guest reads bit 0 and the screen advances, input needs no change.
Then follow the observed prompts with `NXRS_KEYS`; fix only the cause of a
demonstrated block (known candidates: live shader writes into the signed
bundle and the absent `dmsh_xlate`, samplers, stalls). Then save, exit,
restore a copy to a second tmp root, Continue, move. Release by 19:59.

### Device results (18:45 to 19:15, iPad released)

Evidence: `build/play/ios-a64-confirm/device-phase/` (run1 to run5: console
logs, captures, sheets, frame CSV, audio dump, pulled saves).

- **Input needed no change** (run2): the guest read `0x0001` then `0x0000`,
  Start faded to "In the skies above Peach's castle...".
- run1 wrote nothing: a tmp folder made by `devicectl copy to` is not
  writable by the app. Let the app make its own scratch folders.
- **Blocker 1, address space** (run2, 44.2 s): `VK_ERROR_OUT_OF_DEVICE_MEMORY`
  for 64 MiB and 8 MiB, panic in `queue.rs` `staging memory`, at 1.2 GB
  footprint with 1.8 GB of room. The probe: 6 GiB held at once, then refused;
  the guest window holds 4609 MiB of it. With
  `com.apple.developer.kernel.extended-virtual-addressing` (Xcode automatic
  signing registered it on the personal team's explicit app id; a new profile)
  the same binary played the whole opening (run3, run4; footprint peak
  2615 MB). `ec40d5b`: the CLI asks for it for 64-bit titles.
- **A game-written save** (run4, 225 s: `fs: commit save ... first commit`).
  Master `nxrs/build/saves/IOS-A64-CONFIRM/odyssey-v0-8440520.BtTDTckw/`
  (`user1/`, `SHA256SUMS`, read-only). Title 1.0.0 (v0).
- **Cold Continue** (run5): app exited, master copied into another scratch
  folder, new process: the title offers "Resume"; A loads the scene after the
  opening. Route: A is not needed before the menu; wait for "Resume" (about
  40 s), A (at 75 s here), the scene is up about 25 s later.
- **Movement** (run5 150 to 230 s): with the left stick Mario turns and the
  ground and camera move. The scene is a top-down view over the hat-brim
  ground that does not end by itself (run4: 170 s unchanged); after stick
  input it goes to a blurred, then nearly black, picture that stayed for
  200 s through A presses. Whether that is the game's own wake-up scene drawn
  wrong or a wait is **not established**. No walking on foot has been shown.
- A movie decoder (H.264, 480x272, `PlayGuideMovieRStick.mp4` by its packet
  sizes) starts at that scene and failed: VideoToolbox not wired. Now wired
  (`0e677bd`), host-verified only.
- Not fixed, no visible effect found: the live shader translator still writes
  into the bundle for single-program apps (no `programs.json`) and iOS cannot
  run `dmsh_xlate`; 0 draws skipped in every run. Sampler IDs 4096 against 640.
- Stalls: pipelines made at first use (one frame of 20.7 s making 200, one of
  6.6 s making 124, run3).

### Decoder run and gameplay (20:31 to 20:47, second slot): goal shown

- run6 (relinked app installed in place, fresh process, Resume from the
  master's files): the movie decodes (`1452 packets in, 1398 pictures out,
  1398 of them not black`), and the tutorial it belongs to now appears:
  "R Look Around" with the Joy-Con video. The "scene that does not end" of
  run5 was the game waiting for the right stick with its prompt missing.
- run7: right stick (game 104 s) ends the tutorial; Mario stands in Cap
  Kingdom with the HUD ("L Run, B Jump"), walks and runs on the left stick
  (148 to 184 s) and jumps on B (202, 208 s). `run6/`, `run7/` captures.
- So the Continue route is: Start guide, A at 27 s, "Resume", A at 60 s,
  wait for "Look Around" (about 90 s), right stick 2.5 s, then walk.
- The blurred and black pictures of run5 did not recur; they were not
  diagnosed (run5 drove both sticks into a scene with no prompt shown).
  Flat cloud sheets with a straight edge fill some views (run7 214, 220 s);
  not compared with the console.

- run7 also committed a save in gameplay (game 138 s). It is kept as
  `nxrs/build/saves/IOS-A64-CONFIRM/odyssey-v0-gameplay-22deeef/` (`user1/`,
  `SHA256SUMS`, read-only).
- run8 (that save's files in another scratch folder, new process, no
  replay file): A at 27 s, A on "Resume" at 60 s, the scene is Cap Kingdom
  gameplay with no tutorial; left stick at 98 and 106 s walks and runs, B
  from 111 s jumps. This is the short route. Exit by its own timer.
  Frame intervals in gameplay: median 29.1 ms, p95 32.5 ms (run7: 24.8 /
  29.5): below the game's 60. Footprint peak 2639 MB.
- Device: Documents after run6 matched every hash taken before the first
  run. NxrsMobile, Safari, LoadProbe and NSMBU appeared about 20:41, during
  run7's idle tail, and dropped `devicectl`'s console; the evidence used
  from run7 ends at game 232 s. Released 20:49.

### The request the decoder run answered

Relinked from `0e677bd` and signed by `nxrs-build --sign` (19:24): executable
UUID `0EB51995-530C-32BB-95A9-C98B83BDE35B`, the profile's extended-addressing
and memory entitlements, team 68UXRFWBF2, deep strict verification passed, the
`VTDecompressionSession` imports present. **Not installed and not run**: the
iPad is another wave's. The run is a Resume from the master, then the `movie:`
lines (pictures out, not black) and the scene's pictures.

Release tests at `0e677bd`: `os` 272 and its integration tests passed; CLI 101
(at `ec40d5b`, `--test-threads=1`); harness 33; iOS front cross-build passed.

## Reallocation check and native Mac fallback

18:38 local, `recheck-{processes,apps,lock,details}.json`: the same unowned
Odyssey PID 9984 matches the installed 1.0.0 app path. Full app inventory
including default apps and clips shows no isolated Odyssey install. No app
or container changes. Slot released. The iPad reports 64 GB total storage;
`devicectl` did not expose free bytes and `ideviceinfo` is unavailable.
The matching personal profile includes this device through 2027-12-13 and
grants increased memory and debugging for **exactly** `com.nxrs.t0100000000010000`.
The separate valid personal wildcard profile lacks increased memory.
Changing the prefix would change the app sandbox (HOME, Documents, tmp),
not the guest title, account or save format. No alternate install attempted.

Mac fallback **pending separate Mac allocation**, not iPad evidence:

- 105 GiB host free at check. Actual device data 6.3 GiB, generated build
  ~441 MiB. Budget 20 GiB incremental for native app, objects, engine,
  staging, caches and evidence; recheck free space before starting.
- No Mac `nxrs/` output beside the NSP and no Mac Odyssey user home at
  `~/Library/Application Support/nxrs/games/0100000000010000`. No local
  launcher library override found. Leave `0100000000010000_build/`,
  `nxrs-ios/` and `nxrs-ios-sim/` alone. Build release `front` and `runtime`
  host libraries (absent), then the original IOS-A64 NSP command with
  `-o SuperMarioOdyssey` but **omit** `--target ios --sign none`. Use an
  isolated absolute `NXRS_DATA_DIR` and scratch `NXOS_SAVE` even for build
  (possible NRO capture). CLI `pipeline.rs:2203–2218,2799–2810` gives
  `nxrs/SuperMarioOdyssey/SuperMarioOdyssey.app/Contents/MacOS/SuperMarioOdyssey`
  relative to the NSP folder.
- Run `scripts/play.py smoke --exe <absolute executable> --diag render`
  with assigned GPU, trace and spaced `NXRS_KEYS`, isolated home and INI;
  use harness save copies. Calibrate specific shots and route for the long
  opening and separate cold Continue before judging gameplay.
- Original NACP: 1.0.0, owner `0100000000010000`, user save allowance 16 MiB.
  Both native targets use A64 `os/src/boot.rs` > `NXOS_SAVE`, shared
  `services/account.rs` UID and `services/fs.rs` transactional `user1`
  regular files. No host conversion indicated. Compare build IDs, protect
  committed tree after full exit and reload from a fresh writable copy.
  Only physical Continue and movement can prove iOS transfer.
