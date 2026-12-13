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

## Execution evidence (Mac, GPU 0)

`ed9c378` starts the original `main` and `sdk` with no library lookup. Developer
runner: `NXGFX_GPU=0 target/release/nxos-boot32 --portable <folder.nxrsgame>`.
Existing `code/a32.tsv` is accepted in this runner and the desktop portable
front end; the third field is discarded. Hosted `nxfront_hosted_start(h,33)`
requires the two-column table in `h->code_dir` (`program/`), host interface 1.
`c8f58eb` adds the front path; `f29855d` declares the entry in the C header.

All evidence paths below are under `build/play`. `usb-boot-96462` reached
`nnosInitialize` then stopped on BFC in `TinyMt::Initialize`. `usb-boot-96776`
reached callback A then hit a heap write: the OS, not runtime Space, holds
the SVC heap size. The subsequent runs stopped at VMOV, SMLABB and SMMLA.
`8873b23` / `usb-boot-98802`: 163719 relocations, both callbacks, both DT_INITs
returned, nnMain, MountRom, VI, nvnBootstrapLoader("nvnDeviceInitialize"),
the normal headless boundary. `trace.log` and `boot32.log` include the calls.

Graphical runner: `PYTHONDONTWRITEBYTECODE=1 python3 scripts/play.py nsmbu
--exe "$PWD/target/release/nxfront-portable" --env NXGFX_GPU=0
--env "NXRS_PORTABLE_GAME=<absolute folder.nxrsgame>"`. Each run uses its own
harness save. No native game or device runs. The first attempts stopped at
VSEL (`193845-usb-boot`) and VMIN (`193932-usb-vsel`). `194047-usb-vector`
read RomFS but spent seconds in guest loops with a Mach read on every stack
access. `42e19a8` uses the backing's 4K page state and tracks the OS heap,
permission changes and loans. `194231-usb-pages` reached queue submission;
`194411-usb-neon` first present, black title shot, UXTB16 stop. `194528-usb-cache`
first audio DSP multiply stop, `194648-usb-wide` saturation, `194753-usb-mix`
SSAT, `194904-usb-sat` VTBL, `195023-usb-table` VLD4. `a67f476` covers these.
All timestamps here have prefix `20261212-`. Reports and available sheets
read: no matching route yet, black screenshots where present. The normal
15 s input missed the title; follow-up starts the same scenario later.
