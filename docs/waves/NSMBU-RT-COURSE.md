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
