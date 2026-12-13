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
* Original plan included opt-in timing. Owner update during implementation: execution
  first, no synthetic benchmark or performance gates. Prioritize a callable checked
  memory interface, release tests, iOS cross-build and first-boot gap list.
  No title, drive, device, GPU, exporter or hosted integration in this wave.

## Result and integration

`314740e` implements the kernel, `07c7e0a` the differential and fault tests, `c201f79`
Switch32 TLS, counter and service coverage. All code lives in runtime. Use the Rust API
`nxrt::a32::portable::{Program, State, Window, Memory, Stop, Error}`:

```rust
let program = Program::decode(code_base, words)?;
let mut cpu = State::default();
cpu.r[15] = entry;
cpu.r[13] = stack_top;
cpu.tls = tls_guest_address;
let mut ram = Window::new(data_base, bytes)?;
let (stop, used) = program.run(&mut cpu, &mut ram, budget)?;
```

* Supply a bounded contiguous ARM instruction region as `&[u32]` converted from
  little-endian bytes. No embedded data. Decode once, share the immutable `Program`
  between threads. `translator3ds/src/arm.rs` supplies branch semantics. The block
  table splits on targets, transfers and SVC and supports mid-block resume. Direct
  targets are checked at decode; BX/BLX register targets and entry at execution.
  Odd, misaligned and out-of-region targets fail. Falling off code fails at next fetch.
* Use one `State` per thread. Set `nxrt::rt::set_tick_hz(nxrt::rt::TICK_HZ_SWITCH1)`
  once before threads for Switch; both counter reads use `rt_ticks`. `Window` borrows
  `&mut [u8]`. For mapped RAM implement `Memory` with permission-checked complete
  copies of each requested span; keep code immutable. Effective addresses wrap as
  u32; a transfer crossing 4 GiB fails. Faults leave r15 at the offending instruction.
* `Stop::Budget` yields to the scheduler. `Stop::Svc(id)` has advanced r15; subtract
  `used` (including skips and SVC) from the caller's remaining budget. Route through
  `nxrt::a32::svc::dispatch(id, &mut cpu.r, &mut handler)` with the real OS handler,
  stop on unknown row or thread exit, otherwise resume the same state. See
  `switch32_thread_and_counter_service` for a working GetSystemTick register round trip.
* Supported: ARM predicates, MOV immediate, ADD immediate/unshifted register,
  SUB/SUBS/CMP immediate, offset word LDR/STR, B/BL/BX/BLX register exchange to ARM,
  SVC, VLD1/VST1.32 even D pairs with optional immediate writeback, VADD.I32 Q,
  TPIDRURO, TPIDRURW, CNTFRQ, CNTPCT and CNTVCT. Other forms fail decode with PC
  and word. These are internal operations, not a serialized package ABI.

## Evidence · macOS CPU only

From the worktree root:

* `cargo check -p runtime --release` passed during kernel implementation.
* `cargo test --release -p runtime a32::portable` passed 10 before the TLS addition.
* `cargo test --release -p runtime` final: library 93 passed, 1 existing idle-machine
  timing test ignored; low4g 2, ABI 1 and doc 1 passed. Three existing unused test
  helper warnings in `loader.rs`. Six new tests plus five shared ARM decoder tests.
  New API, no pre-fix run. Independent Rust transform compared all registers, flags,
  vectors, bytes and service order at 1, 2, 7 and 33 iterations. Additional checks:
  all predicates at signed/unsigned boundaries, zero/single-step budgets, BL/BX and
  self-loop, malformed code and targets, precise scalar/SIMD faults, Switch32 cp15
  fixture prefix and real runtime counter via the SVC ABI.
* `cargo build --release -p runtime --target aarch64-apple-ios` passed
  (`target/aarch64-apple-ios/release/libnxrt.a`). `git diff --check` passed.

## First boot still needs

After title release, capture the actual entry trace and compare against native state.
Wire relocated module ranges, executable/data separation, cross-module targets and
mapped memory into a portable loader. Add missing instructions as encountered (likely
PC-relative loads, stack/multiple transfers, shifts, more ALU, exclusives and VFP),
additional state, exception delivery and any mode changes. Integrate thread startup,
scheduling, service and host callback routing in runtime; the existing native runner
still expects code entries. The front/host and build/export paths need a portable
entry and program data. No device execution, game boot or performance result here.
