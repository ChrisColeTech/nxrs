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

## 13 December, wave restart: host preparation while the iPad is held

Odyssey has the iPad first. No install, launch or device query until the
lead releases it. No Mac game.

1. Installed-vs-linked identity. The app container API cannot read an
   installed binary back and the engine logs no revision, so a run log
   cannot prove which link ran. Log the Mach-O UUID of the image holding
   the engine at the hosted start (`src/front/src/identity.rs`, one line in
   `hosted.rs`), Apple only, with a host test against the test executable's
   own header. After a link, record git SHA, archive SHA-256 and the
   `NxrsMobile.debug.dylib` UUID (`dwarfdump --uuid`). A device run counts
   only if its log prints that UUID.
2. Rerun release `front` tests, the opt-in restore fixture and
   `scripts.test_play` at the tip.
3. Release `front` for `aarch64-apple-ios` from this tree, Debug mobile
   link into a new `build/dd-wave2`, personal team only, strict deep
   signature check. `nxrs-mobile` is read only.
4. Recheck the master save manifest and the disposable seed hash. Device
   order once released: backup, identity, `device_menu` Handheld
   calibration (five landmarks), Docked, course route, then the seeded save.
   The iOS write watch is on by default and never ran in the merged tree on
   a device: any crash or corrupt picture is first attributed with
   `NXRS_WRITE_WATCH=0`.
5. No throughput or audio source change before the course is measured on
   this tree; the ranked candidates are in
   `nxrs/docs/NSMBU-HANDOFF-2026-12-13.md`.

### Host preparation result and the order on release

Logs in `build/play/course/wave2/`. Source `031a898`; later doc-only
commits leave the link unchanged. Release `front` 34 pass, 1 opt-in
ignored; restore fixture passes (two fresh restores of 49,780 bytes);
`scripts.test_play` 33 pass; the parser accepts the exact `device_menu`
(105 events) and `device` (68) strings. Master manifest 8/8, seed hash
`b1243a2c…`. `NxrsMobile.app` under `build/dd-wave2`, mobile `3fff1e4`
unchanged, team 68UXRFWBF2, strict deep signature passes.

* `libnxfront.a` SHA-256 `cb18559aec6878cecffa0ceee9d674b7f0e0be3591bef46342ab9385031062b0`
* `NxrsMobile.debug.dylib` SHA-256 `cc9738c6924539e0767566e520fe23aca4d4b16b50f4a0865a8f58d4b8815347`
* **Run log must print** `hosted: engine image UUID E25915EA-DE03-39EA-9632-9EF9F28B9FC3`

After the lead's release, `D` = the assigned device, `B`, `domain` as below,
from this worktree. Check the process list first
(`xcrun devicectl device info processes --device "$D"`); a running nxrs or
native title that this wave did not start means stop and report.

```sh
B=com.chriscoletech.nxrs.mobile
domain=(--device "$D" --domain-type appDataContainer --domain-identifier "$B")
BK=$(mktemp -d "$PWD/build/play/course/backup.XXXXXXXX")
for p in Documents/games Library tmp; do
  xcrun devicectl device copy from "${domain[@]}" --source "$p" --destination "$BK/$p"
done
find "$BK" -type f -exec shasum -a 256 {} + > "$BK.sha256"
APP="$PWD/build/dd-wave2/Build/Products/Debug-iphoneos/NxrsMobile.app"
xcrun devicectl device install app --device "$D" --json-output "$BK.install.json" "$APP"
```

Then, once per mode (`M=0` Handheld first, `M=1` Docked), each into a new
`OUT`:

```sh
G='0100ea80032ea000.New Super Mario Bros U Deluxe 0100EA80032EA000v0'
R=$(python3 -I -c 'import sys,tomllib;print(tomllib.load(open(sys.argv[1],"rb"))["nsmbu"]["device_menu"]["route"])' scripts/scenarios.toml)
OUT=$(mktemp -d "$PWD/build/play/course/menu-$M.XXXXXXXX")
DEVICECTL_CHILD_NXRS_TEST_ROUTE="$R" DEVICECTL_CHILD_NXRS_OPTIONS=docked=$M \
DEVICECTL_CHILD_NXRS_METRICS=1 DEVICECTL_CHILD_NXRS_WAIT_ACCT=1 \
DEVICECTL_CHILD_NXRS_CONTROLLER_TRACE=1 \
DEVICECTL_CHILD_NXOS_FS_TRACE='mark:content:/Model/MarioOffsetDataW1.bin,content:/Course/1-1.sarc' \
xcrun devicectl device process launch --device "$D" --console --json-output "$OUT/launch.json" "$B" -- -play "$G"
xcrun devicectl device copy from "${domain[@]}" --source Documents/games/0100ea80032ea000 --destination "$OUT/title"
python3 -B scripts/play_device.py nsmbu "$OUT/title" --route device_menu
```

Read `device-sheet.png` and the report before any number. After both, compare
the originals with `$BK` again.

### Device session, 13 December evening

The empty-save `device_menu` run on Handheld reached Acorn Plains-1 but is
INVALID: the file-select shot showed the intro movie, and the course
arrived before the route's anchor, so Mario stood idle and was lost. Add
`nsmbu.device_seed` (launched with the `seed-user1,` prefix): the restored
Quick Save, the same course-relative inputs as `device_menu`, and the four
references that still apply (title, map, course, hop_1). The empty-save
routes and their five checks are unchanged.

**Throughput candidate.** Indicative Handheld course (seeded, stretch
before the loss): 23.5 FPS, GPU 10.7 ms, replay 4.0 ms of a 41.9 ms
frame; 169 audio blocks/s of 200; threads `0x1001` and `0x100b` each near
a full core of interpreted A32. The deficit is interpreter speed. The
release profile is Cargo's default (no LTO, 16 codegen units). Try
`lto = "fat"`, `codegen-units = 1` in the root `Cargo.toml`: no behaviour
change. Keep it only if the same seeded route on the same iPad moves frame
time or blocks/s beyond run spread; otherwise take it out.

**Result: no gain, removed.** Same route, Handheld, same iPad, median
frame ms baseline / LTO: title 34.5 / 36.3, file and player select 37.2 /
38.3, "Is this OK" 39.8 / 40.1, idle map 117.3 / 120.1; audio 200 and 199
blocks/s in the same menu stretches on both. The LTO run missed its course
anchors (its black loading screen presents faster), so the course was not
measured with it. `Cargo.toml` is as before and the committed build is
back on the iPad.

### Measured course runs (build `031a898`, image `E25915EA…`)

Seeded route, presents 5840–6281, checks pass, sheets read, positions
identical in both modes: file 1 restored, Continue, map, Acorn Plains-1,
movement past the tree, four coins, the cliff and the pipe.

| | Handheld `seed-hh.9JiDdBJA` | Docked `seed-docked.c2OE6hSG` |
|---|---|---|
| FPS | 22.93 | 20.24 |
| frame ms p50 / p95 / p99 | 42.7 / 46.7 / 56.6 | 48.1 / 52.9 / 58.9 |
| GPU mean ms | 10.95 | 13.33 |
| replay p50 ms | 4.15 | 4.14 |
| audio blocks/s (of 200) | 167.3 | 147.5 |
| source frames/s (of 48,000) | 40,160 | 35,404 |
| dry / late / over budget | 0 / 0 / 0 | 0 / 0 / 0 |
| underruns, whole run | 0 | 0 |
| sound slowed, whole run | 80 of 270 s | 122 of 326 s |

Menus before the course reach 200 blocks/s; in the course every played
frame is slowed.

### Next candidate (sampled course run `sample-hh.*`, not a timing)

`NXRS_A32_SAMPLE=1`, instruction counts, not time. Audio renderer
`0x100b`: 138,622 of 1,013,642 sampled ops go through the extended path,
led by NEON integer forms `f26220b0`, `f2e20974`, `f2e04ca1`, `f26118a0`
and NEON load/store `f460278f`, `f440278f`, `f440278d`, `f461278d`,
`f442278f`, `f462278f`; 57% of its ops sit in straight runs of 8 or more.
Main `0x1001`: 142,234 of 1,003,516 extended, led by `e79f0000` (load
relative to pc) and `eef1fa10` (FP flags to CPSR). Cached forms for the
renderer's NEON set, then block execution of its long runs, are the next
things to measure.

### Other apps seen on the iPad (host clock, EST)

None of these were started or closed by this wave. PID 10509 (native
NSMBU) before the install at 19:23, gone after it. 10808 (native NSMBU)
beside launch 10812 at 19:55; that launch wrote no `run.log` for eight
minutes and was replaced (cause not established). 10881 (NSMBU) and 10886
(Odyssey) appeared within 40 s of the launch at 20:09:36 and stayed: same
PIDs after the install, a 2-minute quiet watch, and at 10, 60 and 180 s
after the 20:17:38 launch, which added only its own 10982. Their own
`Documents/run.log` were last written at 6:53 and 7:46 that morning, so no
engine code ran in them; an iPadOS prewarm would look like this, unproven.
The route sets the pad inside the game's process and cannot touch the home
screen. The Handheld baseline ran with neither present; the Docked baseline
ran with both resident. After the reinstall and the 20:23:09 launch (PID
11032) both showed new PIDs, Odyssey 11045 and NSMBU 11046, their logs
still unchanged. Left running.

After all runs the launcher's save tree and INI match the pre-install
backup byte for byte, `library.json` differs only in `lastPlayed` and
`lastSessionSeconds`, and the staged seed still hashes to `b1243a2c…`.
Left on the device: `tmp/nxrs-route-seed` and this session's
`tmp/nxrs-route-<pid>` scratch saves.

## Save recovered and protected (cold gameplay measured above)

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

## Recovered evidence — 13 December, host-only follow-up

Read-only source `../nxrs/build/play/lead-device-20261213-1831/portable/`.
Only selected evidence under `build/play/course/` below. No save or settings
copied from the device backup. No provenance for an installed engine SHA in
these captures. All times are seconds; CSV `guest_s`, graphics and front
clocks have different origins. Match by present, not equality of timestamps.

* `9854/run.log` equals the lead's `mobile.log` (SHA-256
  `0f3f8d5246c9323f7cd3e9ff5f810449f1843a8cd897a925716aa9f394159ff6`).
  Lines 11–13, 219, 285–287: Handheld, internal Portable Test, metrics and frames
  `1797169629` (08:47:09 local), temporary `nxrs-route-9854/user1`.
  15,680 contiguous frames; final metrics row 723.0 s at 15,680; route end
  723.010. All 18 logged captures are 1280×720, present target or +1.
  File times minus epoch and screenshot time: −0.14…+0.79 s (whole-second
  dates); logged shot minus CSV guest clock +0.295…+0.434 s.
* `python3 -B scripts/play_device.py nsmbu build/play/course/9854 --route device_load`
  correctly returns **INVALID**. Only `device_load` matches all 28 presses
  and 28 releases; every target exact. Not `device_menu`. Inspected
  `device-sheet.png` and `device-report.json`: title passes (.151); black
  file (.913), black map (.971), flyover instead of course (.562) and
  hop (.690). 171 gate events (give-ups plus retranslations), one startup
  sampler red; only shot 2600 has nearby events, 74 gates. No skipped draws
  in the intended window. No gameplay FPS from this run.
* `9850/run.prev.log` is separate, `1797169390` (08:43:10), scratch PID
  9850, 4,200 contiguous rows, exit 146.672. `9850/calibration.png`:
  retained six shots within −0.22…+0.42 s of expected file time. Black
  1241, title 1901, black 2340, three fresh slots at 3000/3592/4100.
  Excluded 850/1600/2600 overwritten by 9854. 70 gates, one startup red,
  12 gates near 1900 only among retained shots. L+R 2000→2009 at
  74.287→74.691; file visible at 100.58. Same press in 9854 at
  95.257→95.643, still black at 134.14. Different instrumentation/build
  history: evidence for variable readiness, not a controlled speed comparison.
* `9854` lines 222–223, 284–286, 7428: input enabled at .062, Handheld
  npad 0x20; 16,155 `GetNpadStates` calls, **zero button-change trace
  records**. No proof which poll saw a particular action. First A
  3270→3278 (135.475→135.825) is entirely in the 39-draw transition
  3240–3338. CSV 3339: 2,333.363 ms, 40 new pipelines, 404 draws.
  Next A 3510 at 147.642. Nine A presses through 5328, still Mario OK
  at 5592; no further A until 8015 (304.494). Intro at 11850/12851.
  Right 13900→13945 (545.359→547.674) likewise wholly inside 39-draw
  13851–13979, bracketed by black shots. CSV 13980: 2,916.304 ms,
  42 new pipelines, 744 draws; log lines 4919–20 report slow frame
  13979 and 2,827.1 ms fence wait at 13980. A 13990 at 552.874.
  Flyover still visible through 15660. These actions were delivered too
  early for the expected *visible* scenes. Draw counts are not triggers.

### Distinguishing workers and audio

* During file transition `0x1005` had 50% CPU and 501.5 ms/s core wait
  (3.1 ms max, 130 s report), then 45% and 372 ms/s (2.9 max, 140 s).
  `0x1011` had 18% CPU, 816.2 ms/s core wait, 41 acquisitions/s, 22.7 ms
  max at 150 s. Not the historic multi-second FIFO starvation. The 29.49 s
  condition wait ending in the 140 s report is not runnable time.
* Flyover only, 690/700/710/720 s reports (6826–7257): main `0x1001`
  waits 495.1/471.1/474.7/465.8 ms/s on `0x3dfb9c130`, always woken
  by `0x1013`. That priority-46 core-0 worker spends 693.5/652.3/653.3/661.9
  ms/s waiting for a core, ~1% CPU. `0x1012` wakes a much shorter
  31–34 ms/s wait. Metrics 680–720 s: 20.393 s aggregate address waits.
  `kernel.rs:1017–1035,1341–1345` brackets blocking SVCs outside the
  core; `sched.rs:413–461` donates to an overdue lower priority waiter.
  The ~20 ms core waits are consistent with that threshold but do not
  identify the holder. Join wake→eligible→owner→signal on the **course**
  before changing priority; the two threads' waits cannot be added.
* CSV 15220→15660, **flyover**, 440 intervals: frame mean/p50/p95/p99/max
  100.197/105.944/111.899/187.440/334.812 ms; 337 over 100 ms, 34 pipelines,
  all five >180 ms intervals had new pipelines. GPU mean 11.460, replay
  median 3.465 ms. Not a substitute for course measurements.
* `play_device.audio` on that same invalid stretch: 15239→15657,
  678.682→720.684, 13 complete 400-append periods. 5,200 appends
  (143 FIFO, 0 empty), 123.804/s, 29,712.87 source frames/s, queue
  1410→1392. Derived 29,713.30 taken/s, **not** independent consumption.
  All 2,016,000 played frames slowed. 7,875 callbacks, 41.999997 device s,
  156,932 µs callback work, zero reported late/over-budget/gaps/dry.
  Mean 8.077 ms/append: 8.065 processor including .238 mutex/release,
  .002 checkpoint and <.001 resume; zero tag waits. Last two full
  2,000-render periods DSP 7.80/7.72 ms vs 5 ms, processor wait .51/.48.
  Renderer `0x100b` core 2 at 96–97% CPU and .5–.6 ms/s core waits:
  prioritize DSP execution over renderer core reacquisition **in this scene**.
  Not directly timed DSP CPU. Exit: 703.3 s output, 686.8 slowed, 0 underruns.
  Title-only 49.124→92.967 reproduces 164.222 appends/s and 39,413.36
  source/s; different mix. Neither proves sound quality.
* `7175/frames-1797167175.csv` matches the reviewed historical Docked
  epoch and 10520→10961 (875.6306→903.9749), 441 intervals, 15.559 Hz,
  p50/95/99/max 56.197/93.910/96.634/185.890 ms, GPU mean 17.067,
  replay 2.601. No matching run log here. Same-named 10520/10960
  images are 08:41 Handheld replacements, not 08:06–08:21 evidence.
  Do not join them or 9854 telemetry to this CSV. Historical 94.06/s
  is render records only. No new baseline or switch-off comparison.

## Host proof and future seeded command (not run on device)

`18d0f45` shares `prepare_at` between iOS and the release host test.
`build/play/route-fixture/nxrs-route-seed/` is a disposable copy from
`build/play/course/restore-1`, not device data. From this worktree:

```sh
R='seed-user1,1950:shot,2000:L+R:9,3240:shot,3900:shot,4500:shot,4600:A:8,5000:shot,5100:end'
NXRS_TEST_ROUTE="$R" cargo test --locked --release -p front --lib test_route::restore_local_route_fixture_twice -- --ignored --exact --nocapture
```

`build/play/course/real-seed.log`: restored 49,780 bytes twice, 10 events
each. First scratch 60746 changed by test to simulate consumption. Second
60747 and seed both hash to the master `b1243a2c…`; all eight master
hashes still pass. Not an in-game resume. `recovered-tests.log` 32 pass,
one opt-in test passed separately; harness 33 pass. New test not run red.
`host-verified-{cross,link}.log` supersede prior link: `build/dd-verified/Build/Products/Debug-iphoneos/NxrsMobile.app`,
same existing mobile profile, strict deep signature passed; `-Wl,-t` resolves
this tree's release archive SHA-256 `7f4e18fca292bc8ee64fa5b7d5c363fd1d8c88e7266bd748c7e7585a1074c025`.
Main UUID `2CA83B8F-9DE4-3A8C-B765-6E4267F2565A`, Debug dylib UUID
`643CF4D2-3957-3C3E-AF38-1C613618B2A4`. Local only.

Future physical slot only: check ownership, process list, verified backups
and actual installed identity first. Confirm the game ID against the backed-up
library (`Game.id` = titleId + dot + name). `D` is the newly assigned device
identifier. Use zsh with `R` above. Inspect `tmp` before copying: stop if
the seed name exists, except for verified reuse of this wave's own staged
copy. **Never** use a live save directory. Run one command at a time.

```sh
B=com.chriscoletech.nxrs.mobile
G='0100ea80032ea000.New Super Mario Bros U Deluxe 0100EA80032EA000v0'
S="$PWD/build/play/route-fixture/nxrs-route-seed"
OUT=$(mktemp -d "$PWD/build/play/course/seed-hh.XXXXXXXX")
domain=(--device "$D" --domain-type appDataContainer --domain-identifier "$B")
xcrun devicectl device info files "${domain[@]}" --subdirectory tmp
xcrun devicectl device copy to "${domain[@]}" --source "$S" --destination tmp/nxrs-route-seed
xcrun devicectl device copy from "${domain[@]}" --source tmp/nxrs-route-seed --destination "$OUT/readback"
diff -qr "$S" "$OUT/readback"
shasum -a 256 "$OUT/readback/rp_savedata.dat"
```

Only after exact single-file readback and fresh process check, launch using
the developer environment (not package settings):

```sh
DEVICECTL_CHILD_NXRS_TEST_ROUTE="$R" DEVICECTL_CHILD_NXRS_OPTIONS=docked=0 \
DEVICECTL_CHILD_NXRS_METRICS=1 DEVICECTL_CHILD_NXRS_WAIT_ACCT=1 \
DEVICECTL_CHILD_NXRS_CONTROLLER_TRACE=1 \
DEVICECTL_CHILD_NXOS_FS_TRACE='mark:content:/Model/MarioOffsetDataW1.bin,content:/Course/1-1.sarc' \
xcrun devicectl device process launch --device "$D" --console --json-output "$OUT/launch.json" "$B" -- -play "$G"
T=Documents/games/0100ea80032ea000
xcrun devicectl device copy from "${domain[@]}" --source "$T" --destination "$OUT/title"
```

The whole title folder is needed: `run.log`, `captures/` and the
`frames-*.csv` and `metrics-*.csv` named by the log (the log and captures
alone give no frame accounting). Docked is `docked=1`. The write watch is
on by default on iOS (`runtime/src/macos.rs` `WATCH_DEFAULT`); if a run
crashes or draws corrupt pictures, repeat that run with
`DEVICECTL_CHILD_NXRS_WRITE_WATCH=0` to attribute it, not as a timing control.

Verify launch PID against scratch path, internal source and mode, timestamps,
logged frame CSV, HID changes and visible reactions. Compare all originals
and staging hashes after exit. Initial script checks title, load spread,
slot 1 balloon then player count; it **stops before selecting a player**.
Use new scratch launches to calibrate remaining prompts by sight. Only
after map confirmation translate the unchanged map→course→hop sequence
from `device_menu` to the observed map anchor. Never score seeded file 1
against the baseline's three empty slots. Separate full empty-save runs
use the original unprefixed `device_menu` with its five checks.
