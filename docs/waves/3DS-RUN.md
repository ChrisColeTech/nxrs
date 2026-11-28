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

### Built

1. **`nxfront3ds.lib`** (`src/front3ds`, lib `nxfront3ds`, rlib + staticlib): `nxfront3ds_main` runs
   `nxfront::setup` + `nxfront::start` (the ini, `<name>.log`, the window, keyboard and pads, the
   control pipe, metrics, the graceful exit), then boots the title from `<name>_data`
   (`exefs/code`, `exefs/exheader.bin`, `romfs/`, the dump named in `romfs.source` for the
   SelfNCCH RomFS image) on gpu3ds (`NXGFX_GPU`, else the first discrete GPU, as gpu3ds chose
   before) and runtime3ds. `NXOS_SAVE` is the save root (else `<data>\save`).
   - `present.rs`: on each guest buffer swap both LCDs are read back, counted as a present
     (`nxos::nvn::note_external_present`, so `status`, the title-bar FPS and `metrics-*.csv` work
     unchanged), given a `frames-*.csv` row (`present,seconds,frame_ms`), composed stacked and
     blitted with GDI into the front end's window. Player 1 (`peek_player1`: keyboard, pads,
     `press`, the replay) goes to HID every 4 ms (`pad.rs`: Plus = Start, Minus = Select, left
     stick = circle pad); the mouse's left button on the bottom screen and the pipe's `touch` are
     the touch. `NXGFX_FAULT_SHOTS`: the frame and the one before at each new gap, guest fault or
     all-white/all-black frame (max 40).
   - `ctl.rs`: `fullres` (both screens 400x480, now), `touch x y [s]` (bottom screen), `threads`,
     `gfx`, `gaps`; `status`, `shot` (window), `press`, `counters`, `quit` are the front end's.
   - `feed`: once a second the new gap lines (`3ds gap:`), new guest faults (`3ds guest fault:`),
     the os3ds/runtime3ds log (IPC and GX-fill lines left out), a totals line, engine counters
     (`ds_*`), and `<data>\discovered.tsv` (interpreter starts merged with earlier runs') for
     the next build.
2. **`os3ds::launch`**: the image/region mapping, the program id, `romfs.source`'s dump and the
   RomFS range, shared by the game and `boot3ds_os` (whose private copies are gone).
3. **runtime3ds**: `Library::open_self` (the tables from the DLL holding an address), live
   `gaps`/`log_since`/`thread_count`. **os**: `nvn::note_external_present` (shared code; no Switch
   title relinked: no Switch path calls it). **os3ds**: `Host::log_since`.
4. **nxrs-build** (§7): `build_3ds` compiles the generated C at `cc::GEN3DS_FLAGS` (one object
   per file, content-keyed), writes `nxrs_main3ds.c` (`nxrs_game_main` -> `nxfront3ds_main`),
   links `<name>_code.dll` with `cc::find_engine3ds` (`NXRS_ENGINE3DS_LIB`, else
   `nxfront3ds.lib` beside nxrs-build) and the unchanged loader; the Switch build's
   `Compiling` / `compiled n/m` / `Linking` lines and `@progress compile/link`. Switch link code
   untouched. Note: `msvc_ready()` still keys on `nxfront.lib` beside nxrs-build, so a tree
   must have both libraries (a release does).
5. **Harness**: `play_events` reads `3ds screenshot:` / `3ds fault capture` lines and the kinds
   `gap`, `gap-answers`, `interp`, `missing-stage`; `[sonic3ds]` scenario + title/menu
   references in `checkpoints.json`.
6. **`boot3ds_os` kept** as a developer tool (probes, `NXRS3DS_WATCH`/`DUMP`, headless
   captures); not the way 3DS titles are tested.

### Library (what changed in `%LOCALAPPDATA%\nxrs`)

Sonic 3DS was not in the library. One entry added by the launcher's own add + build path
(`dist\nxrs\nxrs.exe --library <the real library.json> --build-output <its default folder>
--smoke-build <dump>`; plain `--smoke-build` refuses without both), then built with
`--select-title "Sonic Generations (USA) Decrypted" --build`, `NXRS_BUILD` pointing at this
worktree's nxrs-build (env only; no setting changed). Entry: title "Sonic Generations (USA)
Decrypted", buildDir `P:\Games\Nintendo\DUMPS\Sonic Generations (3ds)\nxrs\Sonic Generations USA
Decrypted` (the launcher's default layout). Nothing else changed by this wave.

### Verified (`NXGFX_GPU=1`, machine shared with another session's Switch waves)

```
py scripts/play.py sonic3ds --env NXGFX_GPU=1 --faults
```

Run `build/play/20261128-133121-sonic3ds` (build with the hints from run `...-132235-sonic3ds-hints`):

```
# sonic3ds: completed
- ran 239.2 s, steps 22/22
- exit: normal exit
- FPS in [60, 280] s: mean 7.0, 5% low 2.0, min 0.0 (target 60); 2571 frames
| `02-title.png` | the title screen ... | 0.0 | on route |
| `06-menu_later.png` | the main menu ... | 0.0 | on route |
| capture | 6 | ... | gap | 8 | ... | gap-answers | 14 | ... | missing-stage | 383569 |
```

Sheet read: SEGA/Sonic Team logos (8 s), title (22 s), window shot, Start -> main menu (27-72 s),
Play Game -> "Green Hill ACT 1 / Now loading..." (78 s), then **Green Hill running**: the HUD
timer counts (0:05 at 118 s, 0:16, 0:27) and the bottom screen's START->GOAL bar with Sonic's
icon, but the top screen's stage is black (the geometry-shader and fragment-lighting draws gpu3ds
lacks: 383k in the window; W5c). Before the hints build (`...-131852-sonic3ds`) the title stopped
swapping after the loading card with 2920 interpreter starts (5 sites); with them, 0. The title
reaches its screens far sooner than under the W5b harness (title 20 s vs 65 s). Audio: 108 s
played, 0 underruns (`...-131852`).

Launcher Play: `dist\nxrs\nxrs.exe --select-title "Sonic Generations (USA) Decrypted"
--show-window play` with `NXRS_DATA_DIR` = a copy of the library: no web build, so Play started
the native exe (PID 23824, parent the launcher 27724) from the build folder; PrintWindow at 25 s:
`build/play/launcher-play/game-0.png` (title screen, "Sonic Generations USA Decrypted - nxrs |
27.8 FPS"). Both closed by PID. No launcher change.

### Unproven / gaps

- FPS 7 in gameplay (target 60), the black 3D stage: gpu3ds GS + fragment lighting (W5c).
- The front end's `start` also brings up the Switch graphics' Vulkan device (on `NXGFX_GPU`,
  idle); harmless, a waste to remove later.
- `ds_layout` setting, `find3ds` profiles, the web lane: not built (docs/36 §7 status).
- `press` takes the Switch names (Plus/Minus); no `Start`/`Select` aliases.
