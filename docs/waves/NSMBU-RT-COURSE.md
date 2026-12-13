# NSMBU-RT-COURSE — internal portable A14

Branch `NSMBU-RT-COURSE`, base `8440520`. NSMBU only. Investigation ≤1 h,
implementation and verification ≤3 h. No Mac game, native install or external drive.

1. Check both app processes and title ownership before device work. If either
   is occupied, release the slot and require a fresh assignment and process check.
   Use this tree's release `front` for a Debug mobile link, explicit `NXRS_SOURCE`,
   own `target/` and `build/dd`, read-only mobile, existing personal provisioning.
   Verify link path, signature and installed identity separately.
2. Before install or play, inventory and hash-verify backups of both originals,
   settings, logs and saves including working state. Use `NXRS_TEST_ROUTE`
   with a fresh temporary save; check actual transactional path, internal source,
   mode and dimensions. Compare originals after each exit. Preserve evidence
   under `build/play/`; never overwrite intervening progress.
3. Calibrate Handheld `nsmbu.device_menu` with metrics, wait accounting and
   bounded file markers. Compare scheduled input to guest reads and pictures.
   Visible timely responses would refute a readiness miss. Inspect every shot,
   title/file/map/course/hop checks and anomaly timeline from
   `python3 -B scripts/play_device.py nsmbu <copied-title-folder> --route device_menu`.
   Reject incomplete or off-route runs. Keep relative movement and checks fixed.
4. Compare matched Docked and Handheld diagnostic baselines to normal corrected
   runs. Separate CPU spent processing DSP from elapsed waits and reacquisition;
   correct the first measured cause. Report frame tails, GPU/replay, DSP against
   5 ms, queue drift, independent cursor consumption, slowdown, dry events and
   callback misses. Targets: sustained 60 Hz, 200 ordered blocks/s, 48,000
   source frames/s. Listening needs separate human evidence.

Expected files, subject to measurements and overlap coordination: this record,
`scripts/{scenarios.toml,play_device.py,test_play.py}`, `src/front/src/test_route.rs`,
`src/os/src/{input,services/audren.rs,sched.rs}` or `src/runtime/src/a32/portable/`
and focused tests. Run release suites for changed crates and `scripts.test_play`.

## Additional deliverable: reusable post-intro save

Keep separate from the empty-save baseline. Check the archived SAVE-HOME
scratch Quick Save against its post-relaunch copy and captures. Preserve
the verified master read-only under the lead's `nxrs/build/saves/NSMBU-RT-COURSE/`
in a unique directory. Restore only to new scratch directories, never load
the master. For device reuse, plan a launch-only fixed scratch seed under
the app's temporary directory in `src/front/src/test_route.rs`, with tests
for isolation, missing files and unsafe paths. Verify by independent cold
launches, inspect menus, course entry and movement; time separately.

## First preflight

`devicectl` listed the paired iPad as available, but its process list contained
both native NSMBU and NxrsMobile before any launch by this wave. Neither belongs
to this wave. Slot released without install, launch, process interruption or
container changes. Owner closure and a fresh exclusive slot are required.
No prior `handheld-launch.json`, `device-report.json` or `device-sheet.png`
found under Projects. Historical Docked 15.56 Hz and 94.06 render records/s
are context only. No matched data for a scheduler or DSP change.

Restart notes from source at `8440520` and mobile `3fff1e4`:

- `App/Play.swift` writes the INI before boot and records session state,
  including `Library/Application Support/nxrs/{library,session}.json` and last game
  in defaults. Inventory settings and bookmarks as well as both save trees.
  `-play` takes the library game ID. Verify resolved `Documents/Portable Test`
  in the hosted log; a Debug build alone does not select the internal package.
- `hosted.rs` clears `NXOS_SAVE`. Pass `NXRS_TEST_ROUTE` in the launch
  environment using the exact TOML `nsmbu.device_menu.route`; `prepare()` must
  succeed before `boot32_game` chooses the temporary root. Verify the actual
  `fs: save: -> .../tmp/nxrs-route-<pid>/user1` line. Do not rely on the
  Swift diagnostic switch list for route injection.
- Use `NXRS_CONTROLLER_TRACE=1` for `hid: the game read player 1` changes
  (L+R `00c0`, A `0001`, Right `4000`, Right+A `4001`, releases `0000`),
  alongside `NXOS_FS_TRACE=mark:content:/Model/MarioOffsetDataW1.bin,content:/Course/1-1.sarc`,
  `NXRS_METRICS=1` and `NXRS_WAIT_ACCT=1`. Check title 1950, file 4500,
  map 16850, course 18720 and hop 19160, including intervening movement.
  `play_device.py` checks scheduled pad events, not guest reads. The ten-second
  wait reports describe whole threads; the 2,000-render DSP times include
  descheduling. Neither alone gives CPU time inside guest DSP. Compare only
  complete in-course periods and distinguish 400-append reports from renders.

## Save recovered and protected; cold gameplay pending

Master: `/Users/chris/Projects/nxrs/build/saves/NSMBU-RT-COURSE/Acorn-Plains-Quick-Save-1.0.2.6HPpdaKe/master/`.
The parent holds `README.md`, `SHA256SUMS` and eight scaled captures.
`nxrs/build/save-home-evidence/base-rebuild1.log` confirms 1.0.2 (v131072).
Recovered the archived SAVE-HOME test, not a live save. All eight files
match `nxrs/build/backup/20261211-save-home-known-save/{save,home-known-save-after-rebuild}`
and pass the manifest. Master made read-only. `user1/rp_savedata.dat` and
`user1.work/rp_savedata.dat` are 49,780 bytes each, SHA-256
`b1243a2cf449ff30e19c694d982fa602dc63c1ae7ba12d287f1c11bdffea55bb`.
Both fresh `build/play/course/restore-{1,2}/rp_savedata.dat` copies match.

Inspected `nxrs/build/save-home-evidence/b1-baseline/` captures 06–12.
Map 184.32 s: Mario ×05 at the node immediately left of 1-1. Plus, Down,
A, Right, A → Quick save complete at 219.85 s. One-use warning explicit.
A → file 1 with balloon, A → one player highlighted. Full exit 250.667 s.
Historical `c3/02-select.png`: after rebuild L+R 18.681 s → slot 1 visible
24.78 s. These are Mac archive times, not device or minimum times. Shortest
known route starts L+R, A on slot 1, one player; verify subsequent prompts
then Right, A from map. No observed restored movement or time to course yet.

`606d6fd`: for this separate calibration only, stage a disposable copy of
the committed file as the only file at `tmp/nxrs-route-seed/rp_savedata.dat`
in the mobile app container. Require an absent staging directory before
transfer and hash-check the readback. `NXRS_TEST_ROUTE` example:
`seed-user1,1950:shot,2000:L+R:9,4500:shot,4600:A:8,5000:shot,5100:end`.
The prefix requests a new transaction from the fixed temporary input.
Unprefixed launches ignore it. Never reuse the transaction's working copy.
Do not score these pictures against the empty-slot baseline.

`build/play/course/`: `front-tests.log` 31 before, `seed-tests.log` 32
after, `scripts.test_play` 33 pass. New test exercises two restores,
consumption isolation, occupied destination, absent/empty/ambiguous seed
and symlinks; not run red before implementation. `seed-cross.log` and
`seed-link.log`: release `front`, own `NXRS_SOURCE` and archive, mobile
`3fff1e4` Debug iPhoneOS26.0 in `build/dd-seed`. Linker trace resolves
this tree's `target/aarch64-apple-ios/release/libnxfront.a` (SHA-256
`9b3f94fff958469c68bee5fd368c72627095b041d543e7f019ba84f37d6dadb5`).
Strict deep signature, exact existing configured mobile profile and seed
marker verified. Debug dylib UUID `CC2587E3-3283-3D0C-9C24-F524E912AA03`.
Local only. No install, game launch, live data access or hardware result.

Follow-up (host only): recheck recovered logs against CSV and shot clocks,
inspect the original `device_load` and prior calibration separately, and
exercise the actual launch parser and transaction preparation twice with
an opt-in disposable fixture in `src/front/src/test_route.rs`. Document
future device commands here. No device, simulator or GPU work.
