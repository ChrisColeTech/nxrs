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
