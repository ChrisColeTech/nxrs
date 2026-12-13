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
