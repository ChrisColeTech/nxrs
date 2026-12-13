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
