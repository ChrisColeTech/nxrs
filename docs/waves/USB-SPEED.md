# USB-SPEED · portable A32 hot path

USB4, branch USB-SPEED from `074f683`. CPU only. No game, device, drive,
simulator or GPU assigned. Lead owns gameplay verification.

## Plan before implementation

* Inspect `src/runtime/src/a32/portable/{mod,decode,scalar,mapped}.rs`
  and `a32/run.rs`. Cache hits for Extended still classify raw instructions;
  check dispatch and checked scalar access overhead. Prefer compact decoded
  operations, retaining immutable text, per-thread caching, takeover checks,
  precise faults and live permission checks. No JIT.
* Add narrow dispatch fixture and differential coverage under `portable/`
  (tests.rs or sibling). Measure identical work before and after in release;
  discard changes without demonstrated benefit. No timing assertions.
* Run runtime release suite, cross-build release front --lib for iOS.

Baseline read: `nxrs-ios-launcher/build/play/20261212-201125-usb-final`
report, both sheets and metrics. Title through course, jumps and two coins;
5/5 on route, 141 gate events (59 near file select, 40 near end), no reds.
20 FPS at 615.6 s, 593 underruns over 38 rows at 580–618.2 s. USB-BOOT
records 10,725 total and frame 11466 idle 68.1 ms vs GPU 6.2 ms.
`nxrs-mobile/build/usb-player-evidence/ipad-first/first-minute.log`:
368 catch-ups at 55.698 s, frame 491 idle 110.6 ms vs GPU 13.8 ms.
These identify guest delays, not the fraction attributable to dispatch.
