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
