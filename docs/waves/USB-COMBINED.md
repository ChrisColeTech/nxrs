# USB-COMBINED · iPad portable NSMBU, USB4/4a

Plan from `51c92db`, before code:

* Check native and portable activity first, preserve portable logs, INI and saves in
  `build/play/usb-combined`. Use only the lead's installed signed launcher. If the
  owner already started portable, collect its log only. Stop only our own PID.
* Compare launch-relative 60–120 s with USB-LISTEN `after/title/run.log`:
  presents, GPU/replay idle, renderer cadence and DSP, sink counters, memory
  and errors. Check saves after exit and restore any test changes.
* Expect this document only. If evidence demonstrates a new regression,
  investigate `src/runtime/src/a32/portable/`, `src/os/src/services/audren.rs`
  or `src/os/src/media/sink.rs` as implicated; test changed crates in release
  and cross-build the iOS front library. No listening or visual route claim.

## Device and method · 2026-12-13

`build/play/usb-combined/` is private evidence (contains saves). At preflight,
native PID 9236's log still ended with suspension/background at 06:53.
No portable PID; portable log ended at 07:15 and the entire backed-up title
state matched USB-LISTEN. No installation. `launch.json`: 07:37:05, PID
9275, `-play` portable NSMBU. Log confirms original NSOs, same settings
and CoreAudio 48 kHz stereo F32 with slowdown. No input or known concurrent
active game. The build identity relies on the lead's 07:35:15 install.

Compare `usb-listen/after/title/run.log` to `usb-combined/after/title/run.log`.
Times relative to launch. Use adjacent logged frame numbers at each edge
(timestamps rounded to 0.01 s); average 60-frame summaries ending in window.
Interpolate cumulative block and catch-up counts between 2,000-block reports.
`audren.rs` render excludes processor wait; that wait includes a scheduler
checkpoint and possible core reacquisition. `sink.rs` counts entries into dry
state and output frames played at rate below 0.999, not their pitch or the
amount of source audio advanced. `scripts.play_events.parse` checks log events;
no device screenshots, sheets, route checks or listening.

## Result

Captured `measured.log` live through 133.762 s. `stop.json`: SIGTERM to
9275 only, code 0 at 139.507 s in final log. Both PIDs absent afterward;
native log still stamped 06:53, reason for native PID disappearance unknown
(also seen in USB-LISTEN). `diff -qr before/title/save after/title/save`
and INI `cmp` clean, including user1 and user1.work; no restore needed.
Device released. See `baseline.txt` and `combined.txt` beside the captures.

| 60–120 s | USB-LISTEN | Combined |
| --- | ---: | ---: |
| Last logged frames at/before edges | 560 → 1487 | 718 → 1736 |
| Presents/s, interpolated edges | 15.45 | 16.98 |
| GPU ms (15 / 17 summaries) | 15.98 | 16.03 |
| Replay busy / idle ms | 6.18 / 58.57 | 5.72 / 53.13 |
| Queue / fence publication wait ms | 0 / 0 | 0 / 0 |
| Estimated 5 ms blocks/s (need 200) | 98.9 | 128.9 |
| Estimated catch-ups/s | 2.00 | 2.46 |
| DSP ms, complete periods only | 4.76 | 4.31 |
| Footprint MB near 60 → 120 s | 1893 → 1911 | 1933 → 1950 |
| Resident / peak footprint / room MB near 120 s | 688 / 1911 / 955 | 392 / 1951 / 916 |

Combined frame brackets 718–720 and 1736–1740; using just last logs
gives 16.97 FPS. Matched frames 600→1860, before long stalls: 82.53 →
73.70 s (15.27 → 17.10 FPS), GPU 16.14 → 15.98 ms, idle 59.42 → 52.84 ms,
149.8 → 150.9 draws/frame. Indicative improvement, still far from 60 FPS.
Extra footprint (~40 MB) is consistent with shared decoded pages but these
logs cannot isolate cache bytes. Last sample at 130.074 s: peak 1965 MB,
room 920 MB. No portable reset or device loss.

Combined's final interpolation uses exit totals (13,629 blocks, 566 catch-ups)
after 117.309 s, so includes later stalls in the slope for the last 2.691 s.
Exact periods wholly inside the window: USB-LISTEN 67.064–107.787 s,
4,000 blocks / 85 catch-ups (98.22 / 2.09 per s); combined 70.398–117.309 s,
6,000 / 115 (127.90 / 2.45 per s). Catch-ups increased per second but
fell from 2.13% to 1.92% of blocks. Combined periods:

| End s | Wall s for 10 s PCM | Wait ms | Render ms | DSP mean/max ms | Queue frames |
| --- | ---: | ---: | ---: | ---: | ---: |
| 84.973 | 14.575 | .44 | 4.40 | 4.20/7.64 | 1392 |
| 101.008 | 16.035 | .68 | 4.60 | 4.38/9.75 | 1784 |
| 117.309 | 16.301 | .66 | 4.57 | 4.36/10.48 | 1271 |

No FIFO overflow through 12,000 blocks in either log. USB-LISTEN dry count
21 throughout 67.064–128.804 s (at most one new in window); played and
slowed both rose 61.7 s. Combined 21 throughout 56.854–117.309 s, played
+60.5 s, slowed +60.4 s. Eight more dry entries by exit, exact timing
unknown (0–8 inside window). That last interval includes five 1.46–1.86 s
frames around 1880–1886, similar to baseline 1884–1888. Frame 1881 spent
1852.8 ms idle. Exit 29 underruns, 103.5 s played / 101.6 slowed, 120.7 s
CoreAudio output, limiter 0; baseline 34, 130.3 / 129.8, 150.3 s, limiter 0.
Different durations preclude a direct comparison of totals.

Same single startup red (sampler pool 4096 vs 640), Metal primitive restart
warning and unimplemented SVC 0x5f. No logged faults, skipped draws, dropped
work or held-back writes. Gate give-ups plus retranslations 86 → 82 over
three 600-frame reports (64 → 48 ending in window, **two vs one** reports).

No demonstrated new failure to correct. USB4/4a remain open: replay waits
for the game, and even with DSP now under budget, 7.82 ms/block elapsed
vs 4.52 ms render and 0.59 ms processor wait. Producers can overlap.
Next measure `render_main` between `render_once` calls (release wait, guest
execution, scheduling, append) alongside a guest instruction profile and
listening on a matched route. No runtime changes or crate builds this wave.
