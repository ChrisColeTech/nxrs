# 3DS-RUN - 3DS titles run and are tested the way Switch titles are

Plan: `docs/36-3DS-PORT-PLAN.md` §6, §7 (the build spec), §9. Base: `gameplay-harness` `6ebff06`
(3DS-W5c paused for this wave). Brief: owner via the lead, 2026-11-28. Worktree
`D:\Projects\RecompLauncherEngine-3DS-RUN`, branch `3DS-RUN`. Title: Sonic Generations (3DS).
GPU: `NXGFX_GPU=1` for every game run.

## Why

Every 3DS wave so far ran `boot3ds_os`, a headless test binary: no game exe, no window, no
`play.py`. The owner's directive: follow the Switch test strategy. A 3DS title is built by
`nxrs-build` into the library's build folder, runs in its own window, and is driven by
`scripts/play.py` through the control pipe, leaving `run.log`, metrics/frames CSVs and `report.md`.

## Plan

1. This doc.
2. **The engine library** `nxfront3ds.lib`: one Rust staticlib crate `src/front3ds` (lib name
   `nxfront3ds`) over `front` (window, ini, keyboard, control pipe server, metrics, exit), `os3ds`,
   `runtime3ds`, `gpu3ds`. One crate because two Rust staticlibs cannot share one link (each
   carries std). Its entry `nxfront3ds_main(argc, argv)` is what the generated main calls.
   - the code tables come from the code DLL itself (`runtime3ds::dispatch::Library::open_self`:
     the module that holds the generated `recomp_*` exports, which is the same DLL);
   - the boot (image, regions, Host, Process3ds) moves out of `boot3ds_os` into `os3ds::launch`
     so the harness and the game share it;
   - presenting: both LCDs read back from guest memory on each guest buffer swap, composed in
     the `front::ds` layout at the window's client size and blitted with GDI into the `front`
     window. The rendering stays on `NXGFX_GPU`; the display GPU gets no device.
   - input: player 1 (`nxos::input::peek_player1`: keyboard, XInput/HID pads, the `press`
     command and the replay file) mapped to the 3DS PAD each frame; `touch x y` on the bottom
     screen; the mouse's left button on the bottom screen is a touch.
   - control pipe: `front`'s server and registry; 3DS handlers for `fullres`, `shot`, `touch`,
     `threads`, `gfx`, `gaps`; `press`, `status`, `counters`, `quit` as they are.
   - log: `[3ds t]` lines on stderr; once a second the new gap lines (`gap:`), interpreter
     fallbacks (`interpreter:`), guest faults and the gpu3ds missing-stage totals.
   - metrics: presents counted in `nxos::nvn` (`note_external_present`) so `front::metrics`'
     per-second rows and `status` work as for Switch; one frames-CSV row per present.
3. **nxrs-build** (§7): the 3DS branch compiles the generated C with clang at the 3DS flag set
   (`-O2 -ffp-contract=off -fno-math-errno -w`), links `<name>_code.dll` with `nxfront3ds.lib`
   (`find_engine3ds`, `NXRS_ENGINE3DS_LIB`) and the generated `nxrs_game_main`, and the same
   loader `<name>.exe`; the same progress lines as Switch.
4. **Library**: Sonic 3DS is not in the owner's library (W1 built into `build\DS\W1`). It is
   added through the launcher's own CLI (`nxrs --smoke-build <dump>`, the non-interactive add +
   build), which gives it the default build folder `<dump folder>\nxrs\<name>`.
5. **Harness**: `[sonic3ds]` in `scenarios.toml`; `play_events` learns the 3DS kinds (gap,
   interp, missing-stage); a run, sheets read, a checkpoint of title and menu.
6. Launcher Play on a copy of the library (`NXRS_DATA_DIR`), PrintWindow capture.
7. Outcome below; checkpoint commits throughout.

## Expected files

| File | What |
|---|---|
| `src/front3ds/{Cargo.toml,src/*.rs}` | new crate: the 3DS game entry, present, input, ctl, anomalies |
| `Cargo.toml` | workspace member |
| `src/os3ds/src/launch.rs` | the boot setup shared by the game and `boot3ds_os` |
| `src/os3ds/src/bin/boot3ds_os.rs` | uses `launch` |
| `src/runtime3ds/src/dispatch.rs` | `Library::open_self` |
| `src/runtime3ds/src/lib.rs` | live gap/fault accessors |
| `src/os/src/nvn/mod.rs` | `note_external_present` (counts a non-NVN present) |
| `src/cli/src/{pipeline.rs,cc.rs}` | the 3DS compile + link |
| `scripts/{scenarios.toml,play_events.py,test_play.py}` | the scenario, the 3DS anomaly kinds |
| `AGENTS.md`, `docs/36-3DS-PORT-PLAN.md` | harness section, §7 status |

## Pinned facts

- A Rust `staticlib` bundles std and every dependency; two of them in one link collide, so the
  3DS engine is one staticlib crate (rustc book, "Linkage": staticlib).
- The generated C exports `recomp_abi`, `recomp_entries`, `recomp_entry_count`,
  `recomp_modules`, `recomp_module_count`, `recomp_generation`, `recomp_origins`,
  `recomp_natives` with `RECOMP_EXPORT` (`__declspec(dllexport)`, recomp.h:158); a module's own
  exports are found with `GetModuleHandleExW(FROM_ADDRESS)` + `GetProcAddress` (Win32 docs).
- The staged data folder: `exefs/code` (decompressed, segments back to back),
  `exefs/exheader.bin` (raw; code-set infos at 0x10/0x20/0x30, bss at 0x3C, program id at
  0x200 = ARM11 local caps, 3dbrew `NCCH/Extended Header`), `romfs/`, `romfs.source` (line 1 the
  dump). The SDK's SelfNCCH RomFS file is the dump's IVFC level-3 image (`fs.rs`), so the exe
  reads the dump named there.
- HID PAD bits (3dbrew `HID Shared Memory`): A 0, B 1, Select 2, Start 3, Right 4, Left 5, Up 6,
  Down 7, R 8, L 9, X 10, Y 11. Switch player-1 bits (`nxos::input::script::KEY_NAMES`): A 0,
  B 1, X 2, Y 3, LS 4, RS 5, L 6, R 7, ZL 8, ZR 9, Plus 10, Minus 11, Left 12, Up 13, Right 14,
  Down 15. Circle pad = left stick; the HID circle range is +-0x9C.
- Touch: bottom screen 320x240.

## Outcome

(written at the end)
