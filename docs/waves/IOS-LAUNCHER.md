# IOS-LAUNCHER — the mobile launcher (executing docs/48, path A)

Worktree `/Users/chris/Projects/nxrs-ios-launcher`, branch `IOS-LAUNCHER`, base `afefd19` (IOS-IPA), plan
`docs/48-IOS-LAUNCHER-PLAN.md` at `2ff793c`. The app is a separate local repository,
`/Users/chris/Projects/nxrs-mobile` (Swift; no remote; the name is provisional). The owner chose the launcher
(3A: each game folder carries its engine as `code/engine.dylib`).

## 1. Order of work, as the lead set it (2026-12-12, twice changed)

1. The launcher app in the simulator: M1, M2, M4, M5, with fixture game folders and the stub engine.
2. The play path: N2, N1, the rest of M3, then N4, N5, M6.
3. A bounded check, at a pause in step 1: can the engine start inside a running UIKit app at all (§3).
4. **No iPad:** the device is the IOS-IPA agent's until the lead says otherwise. Nothing is installed, launched,
   copied or probed there, and the device lock is not taken. Every device step is listed in §5, in order.

## 2. Packages and probes

| # | State | Proven where | Not built / not proven, and why |
|---|---|---|---|
| N1 hosted start | **started, compiles, never run** (§3) | Mac: `cargo test --release -p front` 25 passed (20 at the base: 4 of the path rules in `hosted.rs`, 1 of the notices); `cargo build --release -p front -p runtime --target aarch64-apple-ios-sim` finishes and the archive defines `nxfront_hosted_start`, `nxrs_mobile_interface`, `nxrs_mobile_stop` | Not run anywhere: no engine library has been linked from it and no host has called it. The device triple, Linux and Windows checks not yet run after the change. `docs/DECISIONS.md` §12 not written |
| N2 folder output, `ios-resign`, `ios-host` | not started | | step 2 |
| N4 desktop launcher | not started | | step 2 |
| N5 harness, CI, docs | not started | | step 2 |
| M1 to M6 | see the app repository's `docs/STATUS.md` and §4 here | | |
| P1, P2, P4 to P8, X1 to X3 | not run | | all need the iPad (§5); X1 also a spare APFS stick |

## 3. N1 as it stands (stopped at a commit when the order changed)

Built, none of it run:

- `src/front/src/hosted.rs`: `nxfront_hosted_start(host, kind)` (what an engine library's exported
  `nxrs_mobile_start` will call from its entry file, with what the library holds: 32 a 32-bit title, 0 the
  probe), `nxrs_mobile_interface`, `nxrs_mobile_stop`; the structure of docs/48 §4.3 (104 bytes; a longer one is
  read, a shorter refused); the run's folders set as the process's environment after the host's switches
  (`NXRS_DATA`, `NXRT_EXEFS`, `NXRS_INI`, `NXRS_DATA_DIR`, `NXRS_NAME`, and three new names: `NXRS_CODE_DIR`,
  `NXRS_FILES_DIR`, `NXRS_CACHE_DIR`); the log opened at `log_file` with the previous kept as `<stem>.prev.log`;
  refusals 1 to 6 (structure, interface, twice, a missing field, not the main thread, the engine).
- `src/front/src/window_macos.rs`: `attach_view` (the second half of `make_window`, now shared) and
  `hosted_window` (no `EventLoop`): the touches and the size from a view of the engine's own inside the host's,
  active / inactive from the application's notices.
- `src/front/adapter/ios_view.m` (`NxrsHostView`, `nxrs_ios_host_view`), `ios_app.m`
  (`nxrs_ios_app_active_install`, `nxrs_ios_main_async`, `nxrs_ios_run_forever`).
- `src/front/src/lib.rs`: the module table from `NXRS_CODE_DIR` when set, the "beside the game" folder from
  `NXRS_FILES_DIR`; `end_process` and `window::quit_with` report to the host instead of ending the process.
- `src/os/src/nvn/mod.rs`: the cache folder from `NXRS_CACHE_DIR` when set.
- `src/runtime/src/process.rs`, `rt.rs`: `process::end(code, why)` with a settable ender, used by guest
  ExitProcess, `rt::fatal` and `rt::guest_fatal`.

**Which ends reach `ended`** (docs/48 §8.2): Quit in the pad's menu, `nxrs_mobile_stop`, Home held, the timed
exit, the exit deadline's watchdog (all through `front::quit`); the guest's ExitProcess; `rt::fatal` and
`rt::guest_fatal`. **Which do not:** a host fault (the signal handler writes its report and the process dies),
the system ending the app for memory, and the engine's other direct `process::exit` calls (40 sites in runtime,
os, front and graphics were counted, not classified).

Next for N1: link an engine library by hand (docs/48 Appendix 1's line plus an entry file exporting
`nxrs_mobile_start`), call it from a throwaway UIKit app in the simulator with the probe kind, read the log and a
screenshot. That is also the bounded check of §1.3.

## 4. The app repository

See `/Users/chris/Projects/nxrs-mobile/docs/STATUS.md`.

## 5. Device steps deferred, in the order to run them when the iPad is free

(Filled in as packages reach them.)

1. X2, X3 with the existing test app (`…/scratchpad/lp`), the drive plugged in, the folder picked.
2. P1 (a) to (e), P2, P4, P5, P6, P7, P8 from the launcher's Diagnostics screen.

## 6. Slips

- `src/runtime/src/process.rs` and `src/runtime/src/rt.rs` were first edited by a Python script, and
  `src/front/adapter/ios_view.m` and `ios_app.m` by shell appends, against docs/31 §4 (editor tools only). The
  diffs were read afterwards and hold only the intended lines. Everything since is by the editor tools.
