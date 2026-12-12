# IOS-LAUNCHER — the mobile launcher (executing docs/48, path A)

Worktree `/Users/chris/Projects/nxrs-ios-launcher`, branch `IOS-LAUNCHER`, base `afefd19` (IOS-IPA), plan
`docs/48-IOS-LAUNCHER-PLAN.md` at `2ff793c`. The app is a separate local repository,
`/Users/chris/Projects/nxrs-mobile` (Swift; no remote; the name is provisional). The owner chose the launcher
(3A: each game folder carries its engine as `code/engine.dylib`).

**Nothing in this wave has run on the iPad.** The device was the IOS-IPA agent's for the whole of this work
(the lead's instruction): no install, launch, copy or probe, and the device lock was never taken. Every claim
below is the Mac's or the simulator's, and every device step owed is in §6, in order.

## 1. Order of work, as the lead set it (2026-12-12)

1. The launcher app in the simulator: M1, M2, M4, M5, with fixture game folders and the stub engine.
2. The play path: N2 (brought forward for the owner's drive), N1, the rest of M3, then N4, N5, M6.
3. The hosted start is planned work, not a question: inside the launcher the engine does not use winit; a layer
   of our own hands it a view and the app's notices. 3B (restart into the game) is not pursued unless that
   cannot work. It works in the simulator (§3).
4. The owner's flash drive, mounted on the Mac at `/Volumes/NO NAME`, folder `nxrs`: the launcher's real
   library source in the simulator, and where NSMBU's device game folder is written (§4).

## 2. Packages and probes

Proof places: Mac, simulator. "Not on a device" applies to every row and is not repeated.

| # | State | Proven where | Not built / not proven, and why |
|---|---|---|---|
| **N1** hosted start | built | Mac: `cargo test --release -p front` 25 passed (20 at the base: 4 of the path rules in `hosted.rs`, 1 of the notices). Simulator, **inside the SwiftUI launcher**: the probe game folder read in, `engine.dylib` loaded from the app's temporary folder, `nxrs_mobile_start` called with the launcher's view, the picture and the gear in that view on an iPhone 17 Pro and an iPad (A16) (`nxrs-mobile/build/shots/n1-probe-iphone.png`, `n1-probe-ipad.png`, read; log lines `window: hosted, in the host's view (no event loop of the engine's)`, `window: 2622x1206 client (hosted; …; the app is active)`, `probe: a present of its own: frame 299 presented`). The picture is the probe's bare present, as in IOS-IPA §7: the simulator cannot hold the renderer **And a title:** NSMBU's `ios-sim` folder through the launcher on the iPhone 17 Pro simulator (`run.log` of the app's container, read): `hosted: interface 1, the caller's structure 104 bytes`, both modules loaded from the app's `tmp/code/<id>/code` (`a32: main: 290467 code entries`, `sdk: 160063`, `loaded main 0x200000+0xcd1000, sdk 0x1000000+0x941000`), `nn::init::Start`, `fs: RomFS from folder …/<name>.nxrsgame/data/romfs`, then the simulator's known stop at 0.28 s, `[RED] nvnDeviceInitialize: no Vulkan device: the shared pipeline layout … exceeds this device's descriptor limits` (IOS-IPA §8's line). Written: `Documents/games/0100ea80032ea000/` (`<name>.ini`, `run.log`, `save/`, `threads.txt`, `trace32.log`), `Library/Caches/nxrs/0100ea80032ea000/` (`astc_bc7.pack`, `.idx`, `shader-variants.tsv`); nothing in the game folder changed during the run (`find -newer`: 0 files) | Not proven: `ended` from the real engine (Quit in the gear menu: the simulator cannot be tapped from a shell; a UI test could). Linux and Windows `cargo check` not run after the change. `docs/DECISIONS.md` §12 not written. The device triple builds. The per-game `.ipa` path was not run again after `attach_view` was split out of `make_window` |
| **N2** folder output | built in part | Mac: `cargo test --release -p nxrs-cli` 81 passed (77 at the base: game.json read back with hashes and no dot file counted; a device folder refused without an identity; the entry file; `ios-resign`'s refusals with a fingerprint no certificate has). `ios-probe --target ios-sim --ios-layout folder`: `engine.dylib` 52.3 MB exporting exactly the three names, ad-hoc signed. `build … --target ios --ios-layout folder --sign <sha1>` for NSMBU: 311 s, the folder of §4 | **Not built:** the reference host (`ios-host`); `build.json`/contract text in `docs/LAUNCHER_CONTRACT.md`; DLC names in `game.json` (`dlc` is always `[]`); `checksums.sha256` is written by hand for the drive copy, not by the builder (§4, §8 Q2). `ios-resign`'s success path has not been run. NSMBU's `ios-sim` folder is built (`<title>/nxrs-ios-folder-sim/<name>/`) and runs (N1's row) |
| **N4** desktop launcher | not started | | |
| **N5** harness, CI, docs | not started | | `env_switches.tsv` lacks `NXRS_CODE_DIR`, `NXRS_FILES_DIR`, `NXRS_CACHE_DIR` |
| **M1** repository, theme, library, picking | built, less Diagnostics and CI | Mac: `swift test` in `Packages/NxrsKit`. Simulator: `nxrs-mobile/build/shots/m1-ipad-dark.png`, `m1-iphone-dark.png` (read, beside `docs/images/launch-about/main-wide.png` and `docs/images/readme/library.png`: the same top row, commands strip, cards, canvas, status bar) | **Not built:** S8 Diagnostics (the probes P1 to P8 as a screen), `.github/workflows/ci.yml`, `scripts/build.sh`, `docs/PLAN.md` / `docs/CONTRACT.md` copies, the app icon. The light pictures were taken, not read. The folder picker and the bookmark cannot be driven in the simulator from a shell: built, not exercised |
| **M2** NxrsKit, real data, S2, S7 | built | Mac: 19 unit tests (every status from a folder with that fault, the scan's depth and dot files, the library file and the unreadable-file rule, merge and the removed list, filter and sort, the contrast rule, read-in, hash mismatch, cancel, the install record, the ini writer, save copy, whole-game copy). Simulator: the fixture library with each status's card and badge (`nxrs-mobile/build/shots/library-fixtures-ipad-dark.png`, read), the list view and the filter panel in pictures (made, not read) | **The simulator UI tests are written and have never run** (§7 step 2): every status, the filter, the empty states, Details. Artwork cache built, no test of its own |
| **M3** play | built | Mac: the unit tests above. Simulator: nxrs's probe folder and NSMBU's simulator folder through the whole path (N1's row); the library with NSMBU's real card, cover and canvas: `nxrs-mobile/build/shots/nsmbu-sim-library-iphone.png` (read) | The stub-engine UI test (Play, tap, the app ends, "ended normally" at the next start) is written, its run not confirmed. The Loading sheet was not caught in a picture (386 MB from the Mac's disk is read in under 3 s). That the engine honours the two keys the app writes into the `.ini` is read from its parser (`src/config/src/lib.rs`: both sides of `=` trimmed), not shown by a run with a non-default value. Memory lines against IOS-IPA's: device |
| **M4** Properties, Settings, saves | built, shown, not driven | Mac: unit tests of save copy both ways with backups and of the whole-game copy. Simulator: every page in a picture, iPad and iPhone, dark and light (`nxrs-mobile/build/shots/props-0…3-*.png`, `settings-0…4-*.png`, made by `scripts/shots.sh`). Read: `props-3-ipad-dark.png` (Storage: the rail at the left with the accent bar, Groups with tile and info mark, label and field rows, Apply bottom right, as `docs/images/dialogs/props-2.png`) and `settings-2-iphone-light.png` (Appearance in light, the rail as icon tabs) | **Not proven:** that each page applies and persists (no UI test of them yet), artwork picking, Copy to iPad, save copy from the screens, Remove, Show log: all built, none exercised by a tap. The other 34 pictures were made, not read. Storage has no "Verify game files" (§8 Q2) |
| **M5** controller, iPhone, accessibility | not started | | The layouts adapt (two columns on a phone, rail as tabs), light mode and the five accents are wired, every control has a label; none of it is audited. `ControllerNav` is not written |
| **M6** CI, release, README | not started | | |
| X2, X3, P1, P2, P4 to P8 | not run | | the iPad (§6) |
| X1 | not run | | the iPad and a spare APFS stick |

## 3. N1: the hosted start

- `src/front/src/hosted.rs`: `nxfront_hosted_start(host, kind)` (what an engine library's exported
  `nxrs_mobile_start` calls from its entry file, with what the library holds: 32 a 32-bit title, 0 the probe),
  `nxrs_mobile_interface`, `nxrs_mobile_stop`; the structure of docs/48 §4.3 (104 bytes; a longer one is read, a
  shorter refused); the run's folders set as the process's environment after the host's switches (`NXRS_DATA`,
  `NXRT_EXEFS`, `NXRS_INI`, `NXRS_DATA_DIR`, `NXRS_NAME`, and three new names: `NXRS_CODE_DIR`,
  `NXRS_FILES_DIR`, `NXRS_CACHE_DIR`); the log opened at `log_file` with the previous kept as
  `<stem>.prev.log`; refusals 1 to 6 (structure, interface, twice, a missing field, not the main thread, the
  engine).
- `src/front/src/window_macos.rs`: `attach_view` (the second half of `make_window`, shared) and `hosted_window`
  (no `EventLoop`): the touches and the size from a view of the engine's own inside the host's, active /
  inactive from the application's notices.
- `src/front/adapter/ios_view.m` (`NxrsHostView`, `nxrs_ios_host_view`), `ios_app.m`
  (`nxrs_ios_app_active_install`, `nxrs_ios_main_async`, `nxrs_ios_run_forever`).
- `src/front/src/lib.rs`: the module table from `NXRS_CODE_DIR` when set, the "beside the game" folder from
  `NXRS_FILES_DIR`; `end_process` and `window::quit_with` report to the host instead of ending the process.
- `src/os/src/nvn/mod.rs`: the cache folder from `NXRS_CACHE_DIR` when set.
- `src/runtime/src/process.rs`, `rt.rs`: `process::end(code, why)` with a settable ender.

**Which ends reach `ended`** (docs/48 §8.2): Quit in the pad's menu, `nxrs_mobile_stop`, Home held, the timed
exit, the exit deadline's watchdog (all through `front::quit`); the guest's ExitProcess; `rt::fatal` and
`rt::guest_fatal`. **Which do not:** a host fault (the signal handler writes its report and the process dies),
the system ending the app for memory, and the engine's other direct `process::exit` calls (40 sites in runtime,
os, front and graphics were counted, not classified).

**The view's size.** The engine reads the view's size when it starts; the app starts it once its game view
lies landscape (`GameViewController.startWhenLandscape`). Started before the turn, the probe's bare present
kept its first size (seen once on the iPad simulator, corrected in the app).

**A library in that role instead of our own layer** (the lead's side question, not investigated further):
none found that fits better. winit's iOS backend is the one that owns `UIApplicationMain`; SDL3 can be given
an existing `UIWindow` only by also owning the app's main; the layer here is about 150 lines over the view shim
the engine already had.

## 4. The game folder on the owner's drive

Built on the Mac's disk by `nxrs-build build <base .nsp> --update <update .nsp> --target ios --ios-layout
folder --sign <the identity of signing.env> --outdir "<title>/nxrs-ios-folder/<name>" --shaders-from <the native
build's data>` (311 s: translate 14, data 6, compile 290, link 0.2, shaders 9), then copied to
`/Volumes/NO NAME/nxrs/<name>.nxrsgame` under a `.part` name and renamed.

| | |
|---|---|
| Layout | `game.json`, `cover.jpg` (the title's own icon), `code/` (`a32.tsv`, `engine.dylib`, `main.dylib`, `sdk.dylib`), `data/`, `legal/`, `checksums.sha256` |
| Sizes | 3.0 GB in 11,724 files. Code 386.5 MB after `strip -x`: engine 52.4 MB (66.6 before), main 234.8 (237.8), sdk 99.3 (99.8): **the strippable share is 17.7 MB of 404, 4%**, nearly all of it the engine's (docs/48 §8.2's open point). Data 2.82 GB, 11,699 files |
| Signing | each library signed with the identity by itself, the team read back by `codesign -dv`; `game.json` `signing` names the team and the certificate's end (2027-12-12). No profile involved |
| `game.json` | format 1, interface 1, `platform` `ios`, `arch` `a32`, `minimumOS` 17.0, the four code files with sizes and SHA-256 after signing, `data` bytes and count, `update` "1.0.2 (v131072)", `dlc` `[]` |
| The copy to the drive | `ditto --norsrc --noextattr --noacl`: **267 s for 3.0 GB, 11.3 MB/s** from this Mac (the iPad wrote the same drive at 17.6 MB/s for one large file; here 11,700 small files). `dot_clean -m` afterwards |
| Verified on the drive | Every file read back against `checksums.sha256`: 0 mismatches, 137 s (about 22 MB/s); `codesign --verify` passes on the drive's copies of the three libraries (a library's signature is inside the file and survives exFAT: measured); no `._*` or `.DS_Store` left; 11,725 files. It occupies 4.4 GB on the drive for 3.0 GB of content (exFAT's cluster size on 11,700 small files). Log: `build/logs/drive-copy.log` |

`checksums.sha256` (SHA-256 of every file, `shasum` format, paths relative to the folder) is not in docs/48
§4.2. It was added for this copy at the lead's request, by hand; the app does not read it yet (§8 Q2).

In the simulator this folder shows as "Built for a device" (right: the simulator runs only `ios-sim`
folders). A simulator folder of the same title on the Mac's disk is §7 step 1.

**Not exercised by using the drive through the Mac:** the folder picker, the bookmark and its loss, the
drive's read speed on the iPad, the rule that code cannot be run from the drive (the simulator checks no
signatures and has no such sandbox), a drive pulled in mid-game.

## 5. The app repository

`/Users/chris/Projects/nxrs-mobile`, its own `docs/STATUS.md` (build commands, launch arguments, what is where).
Everything named in §2 is committed there. `scripts/shots.sh` retakes every picture (58 files in
`build/shots/`, which is not in git).

## 6. Device steps deferred, in the order to run them when the iPad is free

Each needs the lock of `signing.env`; the owner's hands where said.

1. Build and install the launcher on the iPad (`Config/Local.xcconfig` with the team; Xcode's automatic signing
   must register the explicit bundle id `<prefix>.nxrs.mobile`). Check `codesign -dv` shows the team first.
2. **P2 in effect:** the probe game folder built for a device (`ios-probe --target ios --ios-layout folder
   --sign <sha1>`), copied into the app's `Documents`, picked as the games folder (owner: tap the picker):
   does a 52 MB `engine.dylib` signed by the same team load from the temporary folder (the default mode) and
   from `Documents/Games` (Keep on this iPad)? If `tmp` refuses and `Documents` loads, the default mode must
   read into a hidden folder of `Documents`.
3. The probe's picture in the launcher on the device: this is the first time the hosted start meets a real GPU
   and a real rotation. Then Quit in the gear menu: does `ended` end the app, and does the next start say
   "ended normally"?
4. Owner: move the drive to the iPad, pick `nxrs` on it. P1 (a) to (e) by hand (the Diagnostics screen is not
   built): resolved after relaunch; after unplug and replug; after quit, replug, open; after a restart.
5. **NSMBU from the drive through the launcher:** the read-in time for 386 MB (docs/48 expects about 7 s), the
   three libraries loading, the game's picture, the memory lines of `run.log` against IOS-IPA's (P4 in effect:
   `room to the app's memory limit` at the start against 2845 MB), and whether the 4 GiB map is still had (P5).
6. P6 (reading through a session: home screen and back, lock and unlock, the drive pulled at the end), P7
   (what ending the app looks like), P8 (entitlements of the explicit app id).
7. A save copied to the drive and taken back (M4's device proof); a controller only (M5's).
8. X2, X3 with the test app `…/scratchpad/lp`; X1 when there is a spare APFS stick.

## 7. Handover: the exact next steps

0. Done: the drive copy is verified (§4) and the lead was told the drive may be unplugged.
1. Done: NSMBU's simulator folder runs through the launcher (§2, N1's row). To repeat: the app with
   `-gamesFolder "<title>/nxrs-ios-folder-sim/<name>" -play "0100ea80032ea000.<name>"`, then
   `Documents/games/0100ea80032ea000/run.log` of the app's container (`xcrun simctl get_app_container`).
2. **The UI tests have never passed.** `xcodebuild … CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO
   DEVELOPMENT_TEAM= test` twice ended with "The test runner hung before establishing connection" on the iPad
   (A16) simulator, before any test ran (with `CODE_SIGNING_ALLOWED=NO` the same). A third run on freshly
   booted simulators hung the same way (`nxrs-mobile/build/ui.log`). So no test in `UITests/LibraryUITests.swift`
   has run: expect to correct identifiers once the runner connects (try from Xcode itself, or another
   simulator; the app alone launches and runs in both simulators).
3. M4: UI tests that each Properties and Settings page applies and persists, and the remaining pictures read
   beside `docs/images/dialogs/props-0.png` … `props-5.png` and `settings-0.png` … `settings-4.png`.
4. Then in the plan's order: S8 Diagnostics and the rest of M1; M5; N2's reference host and contract text;
   N4; N5; M6. `cargo check --workspace --all-targets` for Linux and Windows (CI-GREEN's method) before the
   nxrs branch is offered for merge; the per-game `.ipa` path was not rebuilt after `attach_view` was split out
   of `make_window`: one `ios-probe --target ios-sim` run in the simulator settles it.
5. The lead merges IOS-IPA into this branch when that wave lands (both change `window_macos.rs` and
   `ios_app.m`).

## 8. Questions for the lead

- **Q1. "Returns to the list when the game ends".** The brief's slice says so; docs/48 §4.3 says the host ends
  the process when the engine reports the end, and the next start shows the library at that game with "ended
  normally". The plan's form is what is built (the engine cannot be unloaded or started twice). If the owner
  wants the library back without opening the app again, that is P7's question and a design change.
- **Q2. `checksums.sha256` in a game folder.** Wanted by the lead for the drive. It is outside docs/48 §4.2.
  Recommendation: make it part of format 1 as an optional file the builder writes (old readers ignore it), and
  give the app a "Verify game files" row in Properties > Storage; until then it is a file beside the contract.
- **Q3. Remove from library.** On the iPad the scan is the discovery, so a removed game whose folder is still
  in the games folder would come back at the next scan. Built: the library remembers removed ids and Settings >
  Library has "Show removed games (n)". That row is not in docs/48 §5.2.

## 9. Slips

- `src/runtime/src/process.rs` and `src/runtime/src/rt.rs` were first edited by a Python script, and
  `src/front/adapter/ios_view.m` and `ios_app.m` by shell appends, against docs/31 §4 (editor tools only). The
  diffs were read afterwards and hold only the intended lines. Everything since is by the editor tools.
- The lead's script `…/scratchpad/device-run.sh` was printed while looking for how signing is done; it holds
  the team and the identity in clear. Neither was written anywhere by this wave.
- A build log's tail printed the certificate's holder name into this agent's output once; the team id was
  masked. Nothing of it is in a repository.
