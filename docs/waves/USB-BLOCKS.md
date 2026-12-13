# USB-BLOCKS · checked portable A32 execution

USB4, branch USB-BLOCKS from `9c93008`. CPU only; lead owns device integration.
Read-only evidence: `speed-status-dec13.log` frame 14640 replay idle 58.70 ms,
busy 6.67 ms, zero queue/fence wait. `20261212-201125-usb-final/report.md`
5/5 on route, 141 gate events. Guest production is slow; neither log gives an
instruction profile. Prior iPad median 15.86 FPS vs target 60.

## Plan before code

* Measure the existing scalar dispatch loop and extend runtime fixtures to cover
  a working set larger than the 8192-entry direct-mapped cache, VFP and checked
  transfers. Compare identical release work against the base, count refetches,
  and check full state, memory and stops against single stepping.
* In `src/runtime/src/a32/portable/{mod,decode,mapped}.rs`, a cache module and
  tests, try demand-decoded sequential blocks shared across immutable text,
  reducing lookup and eviction cost. Investigate cached VFP and checked mapped
  access costs (`scalar/vector/fp.rs`, `a32/run.rs` if needed). Keep only
  measured gains. No generated code, cached data permissions or title logic.
* Verify exact slice budgets, arbitrary resumes, takeovers, branches, service
  exits, faults and live permission changes. Run `cargo test --release -p runtime`
  and `cargo build --release -p front --lib --target aarch64-apple-ios`.
  No title, GPU, simulator or device use; fixture timings are not FPS.
