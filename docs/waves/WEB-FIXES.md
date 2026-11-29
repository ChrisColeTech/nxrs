# WEB-FIXES - four small web and test issues (W13, W14, W15, W17)

Ledger rows: `docs/32-REMAINING-WORK-PLAN.md` issue list, W13 (owner), W14, W15, W17 (seen). Branch `web-fixes` from
`gameplay-harness` `4ed4f88`. No game runs, no browser.

## Plan

| Issue | Cause found in source | Fix | Expected files |
|---|---|---|---|
| W13 Native/Web dialog says "runs in Chrome" | `words_target::BUILD_TEXT` ("the version that runs in Chrome"), `NO_BROWSER` ("install Chrome"), `--build-web` help ("(Chrome)") | browser-neutral words; the browser lookup itself (Chromium-based default, else Chrome by path) is real and stays, so the "no browser" reason still says a Chromium-based one is needed | `src/launcher/src/constants/words_target.rs`, `src/launcher/src/cli/flags.rs` |
| W14 data cache empties on every rebuild | `webpack::version` hashes paths, sizes and **modification times**; every build rewrites `control.nacp` and the icon (`Game::write_data_with`, `std::fs::write` unconditionally) and `html-document/` (removed and rewritten), so the mtimes and the version change with no data change; the I/O worker drops its OPFS store on another version | the version hashes each file's content (SHA-256) with its path and size; mtimes play no part | `src/cli/src/webpack.rs` |
| W15 `input::touch_tests::touch_press_latch_and_release` flaky | (os crate, not the launcher) the test reads `Instant::now()` inside `set_finger`/`touches_now`; its second read must come within the 60 ms latch of the press. A thread preempted for 60 ms on a busy machine sees the release already (End) and fails "a quick click is latched". No other test touches the touch globals (both touch tests hold `LOCK`) | the clock is passed in: `set_finger_at` / `touches_at(now)`, the public functions pass `Instant::now()`; the tests give exact instants, no sleeps | `src/os/src/input/mod.rs` |
| W17 `vk::counters::tests::idle_time_between_a_frames_submissions_is_left_out` flaky | the test's GPU times are the wall clock: a 7 ms spin, then `idle` must be in [5, 6) ms; any preemption over 1 ms past the spin (or between `now()` and `part`'s own `guest_ns()`, which moves the clock offset) fails it | the test's guest clock is a fake (the existing `TEST_CLOCK` hook); GPU times are chosen; idle is asserted exactly (5 ms) and the report difference exactly (GPU time minus idle) | `src/graphics/src/vk/counters.rs` (test only) |

## Results (2026-11-28)

| Issue | Commit | Fix | Test and evidence |
|---|---|---|---|
| W13 | `5dbda4e` | `constants/words_target.rs:10-12` BUILD_TEXT: "Web builds the browser version into its web folder"; `:20-21` NO_BROWSER: "No Chromium-based browser found (Chrome, Edge, Brave and others)." (the launcher really opens a Chromium-based browser: `services/browser.rs`, docs/35 W5); `cli/flags.rs:52` `--build-web` help "(the browser version)". PLAY_TEXT already names the browser the launcher found. README: no Chrome claim (its line 5 says "in your browser") | `tests/ui_target.rs` `build_asks_and_web_builds`: the dialog shows "builds the browser version" and no label contains "Chrome" (the old text had "runs in Chrome"). Launcher `cargo test` all ok, clippy `-D warnings` clean, `cargo fmt` |
| W14 | `a0bef86` | `src/cli/src/webpack.rs` `digest` (SHA-256 of the file's bytes, first 8 bytes) replaces the modification time in `files()`; `version()` unchanged over (path, size, digest). Cost: one extra read of the data (SHA-256, SHA-NI) beside the compression pass, which reads the large files anyway | `webpack::tests::version_follows_contents_not_times`: two builds of the same data give one version; the files rewritten with the same bytes and their times moved a day give the same version; one byte changed (same size) and a file added each give another. **On the old code it fails** ("rewritten with the same bytes": `56b988fa114489e6` vs `36245ef56174c82c`). `-p nxrs-cli --bins` 53/53 |
| W15 | `ac27a0b` | `src/os/src/input/mod.rs` `set_finger_at` / `touches_at(now)`; `set_finger` and `touches_now` pass `Instant::now()` (no behaviour change). The test was in the os crate (`os::input::touch_tests`), not the launcher | both touch tests use exact instants (press, release 1 ms later, reads at 2 ms, latch - 1 ms, latch; held past the latch then released; the wall-clock entry points once, read at now + latch), no sleeps. 20/20 sequential runs; 160 concurrent copies of the binary (32 at a time with the counters test) 0 failures; `-p os --lib` 183 ok |
| W17 | `ed67189` | `src/graphics/src/vk/counters.rs` test only: the test's guest clock through the existing `TEST_CLOCK` hook (a static the test sets), `CLOCK.have` cleared so no other test's offset carries in, the GPU times chosen (2 ms, 5 ms idle, 2 ms) | asserts idle == 5 ms exactly and the report difference == GPU time minus idle within 2 ns (NVN's 1.6 ns tick), then a new frame's idle 0. 20/20 sequential, `-p graphics --lib` 5/5 full runs, 160 concurrent copies 0 failures |

Engine: `cargo test -p graphics -p os -p front -p runtime --lib` 17 + 356 + 183 + 54 ok; `-p nxrs-cli --bins` 53 ok.
All cargo commands below normal priority; no game, browser or web rebuild run.

**Not shown:** W15 and W17's old tests were not reproduced failing (they failed once each in a loaded full run;
the causes are read from the code: a 60 ms and a 1 ms wall-clock window). W14 not shown on a real rebuild of a
game (the unit test drives `webpack::write`, the function the web build calls); the first rebuild of each web game
after this change gets a new version once (the version's formula changed), later rebuilds keep it.
