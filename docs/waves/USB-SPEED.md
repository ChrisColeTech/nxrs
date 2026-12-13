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

## Correction and CPU evidence

`f3c2d9c` adds the fixture on the original runtime. `0f8584e` inlines the
step into dispatch and stores decoded operations instead of Extended raw
words for MOVW/MOVT, MOV/LSL, ADD with LSL, register SUB/EOR/CMP and
offset LDRB/STRB. PC, writeback and other variants still use the previous
paths. Text and takeover sets are immutable; only decoded instructions are
cached, never addresses, permission decisions or values. Byte operations
use the existing checked load/store functions.

`NXRS_TEST_A32_TIMING=1 cargo test --release -p runtime --lib cached_scalar_loop -- --nocapture`
uses 1,024 slices of 16,384 instructions. Five successive invocations of
the built test executable on the shared Mac, dispatch time only (ms):

| Version | Samples | Median |
| --- | --- | ---: |
| f3c2d9c | 74.27, 72.82, 76.08, 73.34, 74.31 | 74.27 |
| 0f8584e | 39.14, 36.07, 52.63, 32.20, 39.03 | 39.03 |

Both ended at r4=164019163 and bytes [41,111,198,234,219]. This mixed
integer loop uses Window, not the mapped game or its instruction mix.
Machine load unknown; no other work by this wave during the samples.
The median reduction of 47% applies only to this fixture.

`cargo test --release -p runtime`: 104 library, 2 low4g, 1 ABI and 1 doc
passed, one existing idle-machine test ignored. The first three slices
match independent scalar stepping including all state and memory before
and after. New form tests compare 720 cases including predicates, aliasing,
flags and precise faults. `a5dc1d3` checks warm byte ops with Mapped
permissions over a Window after another thread revokes write then read;
no refetch, correct fault PC/address and no denied write. Existing tests
cover takeovers, service boundaries, exclusives, spans, loans and resize.

`cargo build --release -p front --lib --target aarch64-apple-ios` passed.
`target/aarch64-apple-ios/release/libnxfront.a` arm64, `_nxfront_hosted_start`
present, SHA-256 `e722a6b53fea78dc6f0fd371e7f2dda251566d046cfa954f284c511cdfe12418`.
No game runs. Lead to verify gameplay, guest wait, audio and catch-ups on
hardware. Effect on USB4 unknown until then.
