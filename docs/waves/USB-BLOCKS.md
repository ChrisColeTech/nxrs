# USB-BLOCKS · checked portable A32 execution

USB4, branch USB-BLOCKS from `9c93008`. CPU only; lead owns device integration.
Read-only evidence: `speed-status-dec13.log` frame 14640 replay idle 58.70 ms,
busy 6.67 ms, zero queue/fence wait. Prior `20261212-201125-usb-final` report
and both sheets: title through course and hops, two coins, 5/5 on route,
141 gate events (59 near file select, 40 near course end), no red lines.
Guest production is slow; neither log gives an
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

## Diagnosis and correction

* `1c5e394` adds release fixtures before changing execution. The old 8192-slot
  per-thread cache refetched every word on a cyclic walk of 64 KiB of code.
  On hits the interpreter still indexed by PC, wrote r15 and tested the slice
  budget each instruction. Scalar VFP trips through classification on every hit.
* `8c91423` moves decoded data into the process's immutable text mapping.
  A sparse two-level directory selects a 4 KiB guest page. Each reached word is
  published once with `OnceLock`; no speculative next-word fetch, no executable
  allocation. Follow contiguous operations and chain same-page targets, checking
  alignment and restarting lookup on page exit. The immutable special set is
  checked on miss; explicit entry to a taken-over original is never published.
  Memory tradeoff on arm64: about 12 KiB per reached code page, plus 16 KiB
  root and 16 KiB per reached 4 MiB region, shared by all threads. Lifetime is
  the mapping's; no eviction. Check device memory headroom in integration.
* `48e9193` decodes single VLDR/VSTR and single-precision arithmetic, keeping
  the existing checked word access and floating-point calculation. Differential
  tests caught different NaN signs on aliased `1e4ffaef` with the calculation
  inlined into two callers. Both now call the same out-of-line routine. Tests
  cover 840 cases including NaNs, aliases, skipped predicates and faults.
* `7b5cca3` adds a macOS child-process fixture using the actual A32 backing,
  page tables and hosted dispatch. `520ac46` folds immutable table coverage
  into spare bits of each live atomic permission byte at installation. In-page
  accesses need one permission lookup, still checking lending, heap limit or
  stack/TLS backing and retaining atomic accesses. Crossing a page still uses
  `run::mapped` for the whole span.
* `af011b7` limits each sequential run by page end and remaining budget, keeps
  PC local and publishes it for raw instructions, host entry, faults and exits.
  Exact 16,384-instruction scheduling quantum including predicated skips.
  No change to OS scheduling or the public Program instruction set.

## Runtime evidence

`NXRS_TEST_A32_TIMING=1 cargo test --release -p runtime --lib -- cached_blocks
cached_scalar_loop backed_dispatch --test-threads=1 --nocapture` (omit the last
filter on the original runtime). Seven invocations of the built test executable
per version, median dispatch ms for 1024 × 16384 guest instructions **per row**.
Shared arm64 Mac; no other work by this wave during samples. Concurrent builds
and indexing made intermediate measurements noisy. Final samples had light
desktop activity. No timing threshold in tests.

| Window fixture | `1c5e394` | `af011b7` | Reduction |
| --- | ---: | ---: | ---: |
| USB-SPEED mixed scalar | 23.82 | 22.71 | 5% |
| 16 short integer blocks | 31.16 | 18.22 | 42% |
| 2048 short integer blocks | 73.05 | 24.12 | 67% |
| 16 VFP + memory blocks | 61.25 | 23.88 | 61% |

The 2048-block walk uses the same body and branch stride as the small one.
Fetch count 16,777,216 → 16,384. The first three slices of each match raw
stepping in all state and bytes. Final scalar r4=164019163, bytes
[41,111,198,234,219]; both integer cases r4=1837853576, FP output 52.0.
The prior wave's absolute timing is not the baseline for these runs.

| Apple backed load/store loop | `7b5cca3` | `af011b7` | Reduction |
| --- | ---: | ---: | ---: |
| Heap | 49.39 | 31.15 | 37% |
| Stack | 59.38 | 40.73 | 31% |
| Writable module data | 61.07 | 27.36 | 55% |

These alternate the test binaries from before the memory and local-PC changes
and after both. The backed baseline **already has** shared pages and VFP.
Each ends with r1=2097152 and r4=267386880. Also checked denied writes after
revocation, no partial store across a loan, heap shrink and read-only code.

`cargo test --release -p runtime`: 111 library + 2 low4g + 1 ABI + 1 doc
passed, existing idle-machine timer ignored. Additional tests cover concurrent
reuse across a directory boundary, warm takeover and original entry, PC reads,
link and return, raw PC writes, unsupported words, misalignment and all
static/live/loan permission combinations. The old cache fails the large-loop
fetch-count invariant; the original scalar execution passed the state checks.
`git diff --check 9c93008` clean.

`cargo build --release -p front --lib --target aarch64-apple-ios` passed.
`target/aarch64-apple-ios/release/libnxfront.a` arm64, `_nxfront_hosted_start`
present, SHA-256 `73559fe8bfb6338854d853bae57c7052d500f0ece8ccbb870a497f5fcbae13e3`.

No gameplay result. The fixtures do not establish the game's instruction mix,
frame rate, audio quality or share of replay idle due to interpretation.
Lead to check on-device gameplay, replay idle, memory and FPS against 15.86
and the 60 FPS goal.
