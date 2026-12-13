# USB-AUDIO · portable audio production and playback

USB4, branch USB-AUDIO from `9c93008`. CPU only. Lead owns all gameplay,
device and listening checks. No fresh runs or standalone benchmark.

## Plan before implementation

* `src/os/src/services/audren.rs`: check forced core handoffs on uncontended
  renderer/update paths and catch-up publication order. Preserve SDK update
  exclusion, guest DSP execution and bounded pacing. Break down elapsed
  time for the lead's next run where the old timer cannot distinguish waits.
* `src/os/src/media/sink.rs`: reproduce dry transitions using 240-frame
  arrivals and CoreAudio callback bursts. Check reserve tracking, sample
  continuity, release timing and latency under normal and late production.
* Inline deterministic regressions or adjacent test modules. Release `os`
  tests and release `front --lib` cross-build for aarch64-apple-ios.

Existing `nxrs-ios-launcher/build/play/20261212-201125-usb-final`: read both
sheets, report, metrics and audio log. Title through course, jumps and two
coins, 5/5 on route, 141 gates (59 near file select, 40 near end), no reds.
593 underruns and 1,264,915 slowed frames in 38 rows at 580–618.2 s.
68,835 renders (11,766 catch-ups), 604.2 s device output, 401.2 s played,
10,725 underruns. `nxrs-mobile/build/usb-player-evidence/ipad-first/`
first-minute, session, gear-session and pre-speed logs show 48 kHz output,
368 catch-ups at 55.698 s in the first minute and occasional >46 ms blocks.
All predate USB-SPEED. No attribution of observed delays to a particular
lock or operation from these aggregate measurements.

## Diagnosis and correction

* At 48 kHz, 56,644 callbacks in 604.2 s imply about 512 frames/callback.
  The resampler pulls multiples of 240, so one callback can fetch 720.
  A quarter of a falling high-water mark used to leave as little as 240
  frames of reserve, with a rate filter taking ~2,000 frames to respond.
  `d3ec3f9` gives in-process SDK renderers a 35 ms minimum **response
  threshold**, inside the existing 50 ms prime, and 10 ms attack / 30 ms
  recovery. No change to real-time tag releases, block limits, limiter,
  AudioOut or slowdown-off. Rate still falls with sustained underproduction.
* `b2b2b95`: Update could win the DSP after the playback thread checked
  the catch-up FIFO. Playback then returned its newer PCM first. Publish
  under the shared processor lock; on overlap return the FIFO head and
  put the new block at the tail. All guest command generation and DSP run.
* `b38cb9c`: `without_core` always releases and reacquires a virtual core.
  Formerly even an idle DSP acquired the mutex **before** waiting to regain
  its core. Checkpoint for other waiters before trying the mutex, block off
  core only on contention, and only enter the catch-up capacity wait if full.
  The existing four-block FIFO can still overflow after its 50 ms safety
  timeout or competing producers. Its losses now have a separate counter.

## CPU evidence

`cargo test --release -p os --lib renderer_callback_reserve -- --nocapture`
uses ordered opposite-channel ramps, real sink append/pull, 512-frame
callbacks and whole mixer chunks. First 200 blocks at the stated cadence,
then 5 ms, 400 callbacks total. These are synthetic arrival schedules,
not a replay of the game's unknown per-block timings.

| 240-frame block cadence | Dry entries | Peak queued frames | Final rate |
| --- | ---: | ---: | ---: |
| 5 ms | 0 | 2639 | 1.0000 |
| 7.375 ms | 0 | 2592 | 0.9993 |
| 15 ms | 0 | 2628 | 1.0000 |
| 19.875 ms | 0 | 2635 | 0.9999 |
| 5 ms with one 46 ms block | 0 | 2639 | 1.0000 |

7.375 ms approximates 14.765 s for 2,000 blocks ending at 613.396 s on
Mac. The original sink failed here with **35** dry entries. Smooth playback
cost 109,920 slowed output frames vs 69,143 previously (gaps excluded).
At 5 ms, zero slowed frames before and after. Peak in every case under
55 ms. The assertions also check monotonic progress, interpolation step
and stereo symmetry. `catch_up_during_execute_keeps_dsp_order` failed
with the old publication logic extracted unchanged (block 3 before 1);
now 1,2,3. Tests added with the fix check idle mutex ownership, timing
window reset and separation of processor wait, and bounded FIFO overflow.

`cargo test --release -p os`: 239 library tests and one integration test
passed. Existing `sdk4_device_sink_32bit` is cfg-excluded on Apple; the
SDK4 DeviceSink, upsampling, sample order and release clock tests ran.
`git diff --check 9c93008` clean. `rustfmt --check` reports the same
three pre-existing differences in audren.rs as the base.

`cargo build --release -p front --lib --target aarch64-apple-ios` passed.
`target/aarch64-apple-ios/release/libnxfront.a` is arm64, exports
`_nxfront_hosted_start`, contains the new overflow log, SHA-256
`8693495092e202aa6404bb47e61122ec76d48f08e8bdbccc0f12b30e180f610f`.

## Handoff

The old Mac run produced only 344.175 s of 5 ms blocks over 604.2 s.
The iPad session's second period took 23.773 s for 10 s of blocks,
mean measured render 5.30 ms, max 46.08 ms. Old logs omit processor
wait, work outside rendering and sink dry timing; USB-SPEED also intervened.
No proof of the contribution of any one cause to the owner's sound.
Compare consecutive 2,000-frame lines in the lead's integrated device log:
elapsed vs 10 s, processor wait (includes scheduler checkpoint/reacquire),
SDK lock, generation through unlock, DSP including setup, capture/publication,
catch-ups and overflows, cumulative underruns/slowed seconds and instantaneous
queue. Check listening and game speed in the same playable stretch. If
rendering itself averages above 5 ms, the sink cannot restore real-time pitch.
