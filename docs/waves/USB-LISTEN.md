# USB-LISTEN · portable NSMBU audio on iPad

USB4a, `USB-LISTEN` from `bff206d`. Plan and expected files:

* Check lock state and both existing apps for activity. Preserve portable
  save and logs under `build/play/usb-listen` before installing the lead's
  signed `dd-speed` launcher in place. Launch only the portable title.
* Capture over 120 s of device diagnostics, stop only the new test PID,
  compare saves and restore any test changes. Compare 60–120 s with
  `ipad-first/speed-status-dec13.log`: presents, block and catch-up rates,
  time breakdown, overflow, dry entries, slowdown and queue where present.
* Expect this document only unless a new audio regression is demonstrated.
  If so, correct `src/os/src/services/audren.rs` or `src/os/src/media/sink.rs`
  with regression tests, release tests and iOS front cross-build.
  Timing cannot establish audible quality or gameplay route.

## Hardware verification · 2026-12-13

`build/play/usb-listen/` contains the install, launch and stop JSON, live
`run.log` through 162 s and **`after/title/run.log` through exit at 171.55 s**.
Preserve this folder privately (includes saves). Both existing logs static
before installation: native 06:53, mobile 07:00. Installed signed launcher
in place, launched `-play` at 07:12:49; log confirms Portable Test original
NSOs. Only signalled test PID 9213 (SIGTERM, code 0). Native PID 9184
disappeared during the test; cause unknown, native log still 06:53.
`diff -qr before/title/save after/title/save` and INI comparison clean,
including user1 and user1.work; no restore needed.

Same logged settings and CoreAudio 48 kHz stereo F32, slowdown enabled.
No scripted input, other active game observed or known competing iPad
workload. Device logs only: no sheets, route check or listening evidence.
Indicative launch-relative comparison to `speed-status-dec13.log`:

| 60–120 s | USB-SPEED | merged |
| --- | ---: | ---: |
| Frame numbers at/before edges | 492 → 1446 | 560 → 1487 |
| Presents/s | 15.90 | 15.45 |
| Estimated 5 ms blocks/s (need 200) | 79.6 | 98.9 |
| Estimated catch-ups/s | 10.65 | 2.00 |
| Mean GPU / replay idle ms¹ | 15.89 / 56.75 | 15.98 / 58.57 |

¹ Mean of 60-frame summaries ending in window (16 / 15). Frame timestamps
rounded to 0.01 s. Audio estimates linearly interpolate cumulative counts
between 2,000-block reports (zero at renderer open for first baseline edge).
Exact whole periods inside window: baseline 60.260–110.651 s, 4,000 blocks,
511 catch-ups (79.38 / 10.14 per s); merged 67.064–107.787 s, 4,000 blocks,
85 catch-ups (98.22 / 2.09 per s). Baseline render means 5.68 / 5.36 ms;
no baseline sink or overflow counts. No FPS gain demonstrated.

Merged periods: mean/max ms per block, processor wait includes scheduler
checkpoint and reacquisition. Queue in stereo frames, dry entries cumulative.

| End s | Wall s for 10 s PCM | Wait (contended) | SDK lock | Generate + unlock | DSP | Capture + publish | Queue | Dry |
| --- | ---: | --- | --- | --- | --- | --- | ---: | ---: |
| 48.783 | 27.602 from open | 5.51/1054.52 (494) | .27/467.35 | .19/1 | 3.69/10.20 | .01/.16 | 603 | 20 |
| 67.064 | 18.281 | .35/57 (23) | 0/.43 | .25/.67 | 4.44/8.32 | 0/.06 | 994 | 21 |
| 87.326 | 20.262 | .96/55.99 (51) | 0/.01 | .27/.67 | 4.74/8.62 | 0/.01 | 1527 | 21 |
| 107.787 | 20.461 | .66/55.79 (39) | 0/.01 | .27/.67 | 4.77/8.96 | 0/.03 | 1364 | 21 |
| 128.804 | 21.017 | .93/58.08 (56) | .02/34.85 | .28/.71 | 4.82/23.27 | 0/.03 | 384 | 21 |
| 159.923 | 31.119 | 2.87/1988.15 (56) | 0/.72 | .27/1.10 | 4.87/21.25 | 0/.03 | 1188 | 34 |

Zero FIFO overflows through 12,000 blocks (last report). At most one new
dry entry in 60–120 s; none from 67.064 to 128.804 s, but played and slowed
both rose 61.7 s. DSP alone uses ~95% of budget; render excluding processor
wait already averages 5.02 / 5.05 ms in the two complete periods. Production
interval averages 10.18 ms, far beyond render and wait combined. Timings
can overlap across producers; the balance cannot be assigned to any one
lock. Next trace between playback iterations, guest scheduling and DSP.

The last 13 dry entries coincide by period with frames 1884–1888 taking
1.57–2.05 s each (1885: 2042.3 ms replay idle, GPU 5.9 ms). Similar stalls
in baseline (0.57 FPS at 156.19 s vs 155.47 s). Exit: 13,368 blocks (66.84 s
source), 563 catch-ups; 150.3 s device output, 28,178 callbacks (~256 frames
each), limiter 0. Sink 130.3 s played (112.5 non-silent), 129.8 s slowed,
34 underruns. Played counts interpolated output, not source progress.
Persistent starvation, no newly demonstrated audio regression. No source
change. USB4a remains open for real-time speed and audible verification.
