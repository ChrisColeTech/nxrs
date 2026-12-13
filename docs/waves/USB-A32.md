# USB-A32 · portable CPU feasibility slice

Base `4637681`, branch `USB-A32`, USB1 / docs/48A step 1. CPU fixtures only.
Hosted A32 currently reads `a32.tsv`, uses native entries (`a32/code.rs`) and returns
through `run.rs` to `svc::dispatch`. An INTERPRET miss cannot execute a portable module.

## Plan before implementation

* Expose `src/runtime/src/a32/portable/` from `a32/mod.rs`. Share translator3ds ARM
  control-flow decoding for branches. Lower a strict ARM subset to compact, immutable
  operations grouped in basic blocks. Validate code, control flow and data accesses.
* Keep register, flag and NEON state in safe Rust. Budget every instruction including
  predicated skips. Yield SVC with resumable state for the host. Reject unsupported forms.
* Add sibling fixture and tests under `portable/`: compare a synthetic memory/arithmetic/
  SIMD loop and service sequence with an independent native calculation, including complete
  state and bytes. Exercise invalid inputs, flags, branches, bounds and resumption.
* Run runtime release tests, iOS cross-build and opt-in release timing. Record exact API,
  commands and cost here. A mismatch fails the slice. A real workload exceeding 33.3 ms
  per frame on hardware fails feasibility; desktop throughput alone cannot settle it.
  No title, drive, device, GPU, exporter or hosted integration in this wave.
