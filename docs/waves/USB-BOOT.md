# USB-BOOT · first portable NSO boot

USB1, base `5f42157`. Baseline: USB-A32 executes fixtures only. The verified
Mac NSMBU folder has original NSOs and a native table; its first two fields
are the portable layout. The earlier device intro card does not prove gameplay.

Plan and expected files:

1. `src/os/src/{bin/,}boot32.rs`: explicit portable boot, strict program table
   and a developer mode reading the existing table without loading libraries.
   Keep logs and disposable saves in `build/play`, inputs read-only.
2. `src/runtime/src/a32/{run,code,mod}.rs`, `portable/`: dispatch relocated
   executable ranges with checked guest memory, lazy decode, the same kernel
   threads, SVC and host callbacks. Report unsupported PC and instruction.
   Extend ARM coverage against actual Mac boot stops and add regression tests.
3. `src/front/src/{lib,hosted}.rs`: kind 33 with interface 1 and program/
   directly, preserve native. Check save and cache routing in os/front.
4. Release tests per crate, iOS front cross-build, Mac GPU 0 NSMBU runs
   only. Inspect play scenarios and any sheets, route and anomalies; retain
   headless evidence where graphics are unavailable. No benchmark.
