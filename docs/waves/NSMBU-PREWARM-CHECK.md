# NSMBU-PREWARM-CHECK: NSMBU on the iPad with the pipeline prewarm

Branch `NSMBU-PREWARM-CHECK`, base `77fc42d` (ODYSSEY-SPEED merged). NSMBU only, iPad A14
(`A58B697F`). Verification only; a fix only if the cause is plain and small. No Mac game.
Deadline 90 minutes from 23:05 EST, 13 December; iPad at most 60 minutes of it.

## Question

`77fc42d` builds the recorded pipelines on MoltenVK before the first frame. NSMBU in the mobile
app now does the same and has never run with it. Does it still play, with no device loss, the
right course route, and frame rate and audio no worse than after NSMBU-SPEED2?

| Baseline (NSMBU-SPEED2, final build) | Handheld | Docked |
|---|---|---|
| FPS | 30.9 to 31.4 | 25.3 to 25.7 |
| audio blocks/s (of 200) | 200 | 198.6 to 199.9 |

## Found before the first run: the mobile app's NSMBU has nothing to prewarm

The premise that NSMBU now prewarms in the mobile app does not hold, by the code at `77fc42d`:

* the hosted start of a portable title removes `NXGFX_CACHE` ("desktop overrides cannot ... attach
  an on-disk pipeline cache", `src/front/src/hosted.rs`), and the app passes `/dev/null` as the
  cache folder (`nxrs-mobile/App/Play.swift`);
* a portable start marks the data read-only, so `attach_caches` is not called (`src/os/src/nvn/mod.rs`,
  `boot32.rs`);
* with no folder `note_key` writes no key file and `prewarm` returns at once
  (`src/graphics/src/vk/pipe.rs`).

So there is no "first launch that records keys". The launches below are a regression check of the
build; the change that reaches this title is only that the empty prewarm is now called before the
first frame, and that `prewarm_profile` is now called too (it returns at once without
`VK_EXT_graphics_pipeline_library`).

## Plan

1. Release `front` for `aarch64-apple-ios` from this tree, Debug mobile link with own Derived
   Data, team 68UXRFWBF2. `nxrs-mobile` is read only. Record the debug dylib UUID.
2. Release tests of `graphics` (the changed crate).
3. Back up `Documents/games`, `Library`, `tmp`; record the pipeline key file's state; update in place.
4. Seeded `nsmbu.device_seed` route, Handheld: one first launch (records the keys with their static
   state), then at least three later launches. Docked: at least one later launch. Each run: engine
   UUID, prewarm report line, device-loss search, route sheet read, FPS, blocks/s, time to first
   frame and frames over 0.5 s.
5. Compare the device's saves, INI and library with the backup afterwards.

Expected files: this record only.

## Result (13 December, 23:08 to 23:31 EST)

No device loss, correct route and no regression in six launches. **This is not a test of the
prewarm**: every log prints `NXRS_CACHE_DIR=/dev/null` and
`PrewarmReport { keys: 0, built: 0, ..., secs: 0.0 }`, and no `pipeline-keys.bin` exists in the
app's `Library` afterwards.

Build: engine `77fc42d`, image `FE319C74-EE37-3C73-9C4C-588E683861B2`, `libnxfront.a` SHA-256
`346fae08…`, mobile `3fff1e4` unchanged, team 68UXRFWBF2, strict deep signature passes, updated in
place. Release `graphics` tests 424 pass, 9 GPU tests ignored. Evidence under
`nxrs/build/play/nsmbu-prewarm-check/`. Route `nsmbu.device_seed`, presents 5840 to 6281.

| Run, in order | FPS | p50 / p95 / p99 ms | blocks/s | window slowed | frames over 0.5 s: total / largest |
|---|---|---|---|---|---|
| hh1 | 32.42 | 30.2 / 33.3 / 36.2 | 200.03 | 0 | 6.37 / 2.30 s |
| docked1 | 25.28 | 38.8 / 44.7 / 51.3 | 199.84 | 4.8% | 6.58 / 2.37 s |
| hh2 | 31.72 | 30.9 / 34.3 / 36.7 | 200.00 | 0 | 6.50 / 2.36 s |
| docked2 | 25.73 | 38.1 / 41.7 / 46.0 | 200.08 | 0 | 7.26 / 2.40 s |
| hh3 | 30.81 | 31.8 / 35.6 / 40.0 | 200.04 | 0 | 6.79 / 2.39 s |
| hh4 | 31.05 | 31.4 / 35.1 / 37.2 | 200.02 | 0 | 7.21 / 2.41 s |
| baseline (NSMBU-SPEED2 final, two each) | Handheld 31.40, 30.91; Docked 25.33, 25.66 | | 198.63 to 200.00 | Docked 0 to 12.8% | 6.38 to 7.26 / 2.30 to 2.41 s |

* First present at guest 11.13 to 11.27 s in all six; baseline 11.14 to 11.29 s. No start-up
  delay and no stall change.
* 0 audio underruns, 0 skipped draws, `play_device.py` reports no errors, all six sheets read: same
  file, map, course, positions, coins and pipe as the baseline sheet.
* Safari, LoadProbe, native Odyssey and native NSMBU were running at the start: data of the last
  three copied (`native-backup/`), all four closed. They were back in the process list after `hh4`
  and were left running.
* Afterwards the save tree, INI and staged seed match the pre-run backup; `library.json` differs
  only in `lastPlayed` and `lastSessionSeconds`.

Open: whether the mobile app's portable titles should have a pipeline cache at all. Turning it on
is a change in the engine's hosted start and in `nxrs-mobile`, and NSMBU would then need this check
again.
