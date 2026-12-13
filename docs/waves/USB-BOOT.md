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

## Visible output

* `195158-usb-resample`: a 60 s initial wait, 2,202 presents in the capture,
  all seven pictures black. Title/file select off route (0.937/0.913); 27 gate
  events, none near the pictures, no red lines. This ruled out just waiting
  longer. The scalar VFP negative accumulate selected the opposite product
  sign from `translator3ds/src/codegen/vfp.rs` for both VNMLS and VNMLA.
* `db78867` corrects both signs. `195540-usb-fp` (60 s first wait; frame 1417
  passes in `usb-passes`) visibly shows the title, Story Mode's three new
  files, then Mario selection. Route distances 0.107/0.005. 81 gate events,
  none near shots, no reds. Harness time limit 73 s. No performance claim.
* `195719-usb-route`: title and file select on route (0.027/0.003), then
  Mario confirmation. 90 gate events including 71 near file select. At
  123.6 s the audio thread stopped at `0x011c3b6c`, `f2e202c1`
  (`VMLAL.S32 q8,d18,d1[0]`, ApplyBiquadFilter). 84 pipeline stop messages
  during shutdown. Added indexed widening multiplies and tested both lanes.
* `usb-boot-16599`: repeat of the headless route through `nnMain`, MountRom,
  display, layer, then the deliberate NVN stop. The Mac graph runs use the
  same loader with the graphics front end.

For frame-paced troubleshooting runs the scenario is `nsmbu` with the same
input order, buttons, shot names and references. An in-memory wrapper around
`play.Run.run_steps` replaces waits and settles of at least 4 s by waiting
for the corresponding number of presents (60 per scenario second from
`frames-*.csv`, target recorded as `wait_for_frame` in `steps.jsonl`).
Short presses and settles remain wall-clock. The fixed [172,185] window no
longer identifies the course. No scripts or reference files changed.
