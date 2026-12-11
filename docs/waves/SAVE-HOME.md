# SAVE-HOME — the save leaves the build folder on macOS (2026-12-11)

Owner, 2026-12-11: "move the save folder out of the build folder: see how nxnative does it and port/reimplement the
feature for nxrs." Ledger row A6. Base `3efc84b` (`macos`), worktree `/Users/chris/Projects/nxrs-save-home`, branch
`SAVE-HOME`. Title: New Super Mario Bros. U Deluxe only.

## 1. What nxnative does (evidence, `/Users/chris/Projects/nxnative-main`)

| Question | Answer | Where |
|---|---|---|
| Save root on the Mac | `~/Library/Application Support/nxnative/<title ID>/save` (the folder `<title ID>` is also `DM_ROOT` and the working folder; `temp/`, `pso_user.tsv`, `cheats/`, `env.txt`, `save-backups` live beside the save) | `dm/mac/launcher.c:184-190,201,209,219`; `docs/development.md:609`; `docs/settings.md:248`; `docs/frontends.md:55,95` |
| Save root on iOS | `Documents/save` of the app's container | `dm/ios/Sources/main.m:179` |
| Keying | the title ID alone (`DMTitleID` of the app's `Info.plist`, upper case, written by `pack_app.py`); no user in the path: one user (`MountSaveData` ignores the Uid); the device save is `<DM_SAVE>_device` | `dm/mac/launcher.c:173,186`; `dm/mac/pack_app.py:127`; `dm/host/hle_fs.c:905-925` |
| Several programs of one application | one app, one Application Support folder: every program's row has `cwd=@S@` and inherits `DM_SAVE`, so the programs share one save, as on the console | `dm/mac/pack_app.py:332-343`; `dm/mac/launcher.c:150-157,218`; `dm/host/hle_oe.c:162-163` |
| Other per-user state there | the settings a player sets (`env.txt`; the choices of the settings window are in the defaults store `org.nxnative.<title ID>`), the run-time pipeline list, temp files; the log is `~/Library/Logs/nxnative/<title ID>.log` | `dm/mac/launcher.c:186-198`; `docs/frontends.md:73` |
| Does a rebuild or reinstall touch it | no: the app bundle holds only game files and defaults (`Resources/dm/env.txt`) | `dm/mac/launcher.c:4-6` |
| Are old in-build saves migrated | no migration code exists (the developer run keeps `DM_SAVE=<build>/run/save`, the app never read it) | `docs/development.md:484`; no match for a migration in `dm/mac` |
| Override | `DM_SAVE` in the launch environment or an `env.txt` wins (`setenv(..., 0)`) | `dm/mac/launcher.c:197-201` |
| Commit | `clonefile` into `<save>.work`, `renamex_np(RENAME_SWAP)`: both beside the save, same volume; APFS only | `dm/host/hle_fs.c:34-36,211-218,984-985` |
| How the user finds it | documented paths (`docs/playing.md:52`, `docs/settings.md:248`) | |

## 2. What nxrs does today (base `3efc84b`)

- **The save root** is `NXOS_SAVE` when set, else `<data folder>/save`, decided in three places:
  `src/os/src/boot.rs:231` (64-bit boot), `src/front/src/lib.rs:729` (32-bit boot, NSMBU's), and the developer tool
  `src/os/src/bin/boot32.rs:49`; 3DS titles: `src/front3ds/src/lib.rs:169`. The data folder is the first argument,
  `NXOS_DATA` / `NXRS_DATA`, else `<exe folder>/<name>_data` (`src/front/src/lib.rs:487-490`).
- **Inside the save root** (all through `services::fs::save_dir()`): `user<N>` (account saves, 1..8;
  `fs.rs:1299`), their transaction folders `user<N>.work` / `.new` / `.old` beside them (`fs.rs:213-215`: a commit is
  renames inside the save root, so it stays on one volume wherever the root is), `user<N>.registered` markers
  (`account.rs:36`), `device`, `cache<N>` + `cache<N>.size`, `temp`, `system/<id>` and `system/mii-standin`. The user
  is a subfolder, not part of the root.
- **Several programs** (`<name>_p<N>`): each program is its own loader with its own data folder
  (`<name>_p<N>_data`, `fs.rs:937-950`) and so its own `save`; on macOS its own `<name>_p<N>.app` (`oe.rs:308-331`).
  Program N's `exefs/main.npdm` carries the program id title id + N. The Sonic backup
  (`nxrs/build/backup/20261211-pre-acceptance`) holds a save only for program 0 (`_data/save/user1`, `user1.work`).
- **Other files written at run time.** Beside the loader: `<name>.ini` (`NXRS_INI` overrides; written when missing,
  rewritten by the game and by the launcher), `<name>.log` when detached, `threads.txt`, `metrics-*.csv`,
  `profile.txt`. In the data folder: `pipeline-cache.bin`, `pipeline-keys.bin`, `shader-variants.tsv`, `shaders/live`,
  `astc_bc7.*`, `trace32.log`, `discovered.tsv` (caches and diagnostics: build output or rebuilt at need), and the
  player's `sdmc/` (`fsp.rs:35`) and `cheats/` (`cheats.rs:828`). The launcher contract names exactly `save`, `sdmc`,
  `cheats` (data folder) and `mods` (build folder) as the player's files (`docs/LAUNCHER_CONTRACT.md:57-58,223-230`).
- **`nxrs-build` on macOS** builds flat into `<outdir>` (`<name>`, `<name>_code.dylib`, `<name>_data`,
  `<name>.ini`) and then `package_macos` (`src/cli/src/pipeline.rs:2412-2482`) moves those four into
  `<name>.app.tmp/Contents/MacOS`, signs it, **removes the previous `<name>.app` whole** and renames the new one in.
  The flat `<name>_data` and `.ini` no longer exist when the next build starts, so every rebuild extracts the RomFS
  again, writes a stub `.ini` ("written when missing"), and the old bundle's `save`, `sdmc`, `cheats`, `.ini`,
  pipeline cache and translated shaders go with the old bundle. On Windows and Linux the build folder is flat and
  nothing of this happens. `nxrs-build relink --outdir <build folder>` looks for `<outdir>/<name>_data`
  (`src/cli/src/relink.rs:254`), which on macOS is inside the `.app`: it refuses.
- **The launcher** (`src/launcher`): its data folder is `NXRS_DATA_DIR`, else `dirs::data_local_dir()/nxrs`
  (macOS: `~/Library/Application Support/nxrs`; `services/data_dir.rs`), holding `library.json`, the keys and
  `saves/<title id>/` (the *kept* player files of a game removed with its build: `data/save`, `p<N>/save`, `sdmc`,
  `cheats`, `mods`; put back into the build after the next build; `services/kept_saves.rs`). "Open save folder" opens
  `<data folder>/save` (`flows/open.rs:14-15`). Nothing else reads a save. `Game::run_dir()` is
  `<name>.app/Contents/MacOS` on macOS (`model/game.rs:90-99`). This Mac has no launcher data folder yet.
- **The harness** copies `<exe folder>/<exe stem>_data/save` into the run folder and passes it as `NXOS_SAVE`
  (`scripts/play.py:478-487`); `--real-save` passes nothing.

## 3. Design

### 3.1 The place and the keying (macOS only)

```
NXOS_SAVE                                              when set: the save root, exactly (tests, the harness); no migration
<home>/games/<program id>/save                         otherwise, on macOS
<home> = NXRS_DATA_DIR when set, else $HOME/Library/Application Support/nxrs
<program id> = 16 lowercase hex digits from <data folder>/exefs/main.npdm (ACI0 +0x10)
```

- **As nxnative:** Application Support, a folder per title id, `save` inside it, an environment override that wins.
- **Where it differs, and why.** (1) The base is the *launcher's* data folder (`NXRS_DATA_DIR` or
  `~/Library/Application Support/nxrs`), which already holds the library and the kept saves, and which
  `nxrs-build` already reads for the 3DS seed file; the games get the subfolder `games/` so title ids do not sit
  among `library.json`, `keys`, `saves`. (2) Lower-case hex, as the launcher's `kept_saves::title_id` writes it.
  (3) **Programs of one application keep separate saves**, as nxrs has them today: the key is the *program's* id
  (title id + N from its own `main.npdm`), so program 1's save is `games/<title id + 1>/save`. nxnative and the
  console share one save between the programs; nxrs never has, and sharing them now would mix two existing save
  folders. Reported as a question, not changed here. (4) Users stay subfolders of the root (`user1`..`user8`),
  where nxnative has a single user.
- **Two builds of the same title** (another version, another output name, another build folder) share the save, as on
  the console and in nxnative: the key is the id, not the name.
- **No id** (a build without `exefs/main.npdm`: an NRO, a dumped folder without one, a 3DS title) or no `$HOME`: the
  save stays `<data folder>/save` as before, and the log says so. 3DS titles (`front3ds`) are not changed in this
  wave; the build's carry-over (3.3) keeps their saves across a rebuild.
- **Windows and Linux: unchanged, byte for byte** (`cfg!(target_os = "macos")` decides; the logic itself is plain
  Rust and unit-tested with a root given by the test).
- **Commit stays atomic:** the `.work` / `.new` / `.old` folders are siblings inside the save root, so every rename
  is within `~/Library/Application Support` (or wherever the root is).

### 3.2 Migration of a save inside the build (engine, at start, before the first mount)

`old` = `<data folder>/save`, `new` = the home's `save`. A folder "has a save" when it holds at least one regular
file at any depth. Never run when `NXOS_SAVE` is set.

| # | Found | Done | Log |
|---|---|---|---|
| 1 | `old` has no save | nothing; `new` is used (created by the first mount) | the place only |
| 2 | `old` has a save, `new` has none | `old` is copied to `<home>/save.incoming-<pid>`, verified (same relative paths, same file count, same bytes, compared file by file), any empty `new` folder tree is removed (directories only, `remove_dir`), the copy is renamed to `new` (one rename, same folder), and only then `old` is retired: renamed to `<data folder>/save.moved-<stamp>` with `save.moved-<stamp>.txt` beside it saying where it went and how to undo | `save: moved … (N files, B bytes)` |
| 3 | both have a save, identical (paths, sizes, bytes) | `old` is retired as in 2; nothing is copied | `save: … is the same as …` |
| 4 | both have a save and differ | nothing is copied, renamed or removed; `new` is used; `old` stays where it is | `[RED] save: two saves …` with both paths, file counts, bytes and the first differing file, at every start until the player resolves it |
| 5 | the copy or its verification fails | the incomplete `save.incoming-*` is removed (the engine's own copy), `old` is not touched and **is used for this run** | `[RED] save: could not move …: <reason>` |

Retiring by a rename inside the data folder deletes nothing, cannot fail halfway, and is undone by renaming the
folder back (the `.txt` says so). A leftover `save.incoming-*` of a run that died mid-copy is the engine's own
partial copy of a save that still exists in the build; it is removed before the next attempt.

### 3.3 `nxrs-build` on macOS stops destroying the player's files

`package_macos` carries the player's files from the previous bundle into the new one **before** the previous bundle
is removed, each by one rename (the bundles are siblings: same volume): from `Contents/MacOS/<name>_data`: `save`,
`sdmc`, `cheats` and anything kept beside them under their name and a dot (`save.moved-*` and its `.txt`); and
`Contents/MacOS/<name>.ini`, which takes the place of the new bundle's stub. As built (`src/cli/src/carry.rs`,
`swap_in`): the previous bundle steps aside as `<name>.app.old`, the signed `<name>.app.tmp` becomes `<name>.app`,
the player's files are renamed across, and only then `<name>.app.old` (build output alone by now) is removed. A
folder the new bundle already holds with files in it is not replaced: the previous one comes in beside it as
`<folder>.previous-build-<n>` (and is carried by later rebuilds too). A build killed between those steps leaves the
player's files in `<name>.app` or `<name>.app.old`; the next build finishes the swap first (`finish_interrupted`:
without a `<name>.app` the previous build comes back whole). A rename that fails stops the build with everything
not yet carried still in `<name>.app.old`. So a save still inside a build that is rebuilt before it ever ran with
this engine (Sonic's today) is carried into the new bundle and migrated at the game's next start, and a 3DS title's
save survives too. The build prints `Kept from the previous build: …`.

### 3.4 The `.ini` decision: it stays beside the game; the build preserves it

nxnative keeps the player's settings outside the bundle (`env.txt`, the defaults store) and defaults inside it. nxrs's
`.ini` is one file that is user-edited, watched for live reload, written by the game (F-keys, the Frame Rate menu)
and by the launcher at `Game::ini_path()`, and documented everywhere as "beside the game"; on Windows and Linux a
rebuild keeps it because the build only writes it when missing. Moving it would change the launcher (`ini_path`, the
"Open INI" action, its tests), the harness and the contract for one platform, and make two builds of one title share
settings. The defect is only that macOS's packaging replaces it: `package_macos` now takes the previous bundle's
`.ini` in place of the stub (3.3), which gives macOS the rule the other platforms already have.

### 3.5 Launcher and harness

- **Launcher** (macOS only; `library.json` untouched): "Open save folder" opens the home's save folder of the
  selected game when it exists, else `<data folder>/save` as before. Remove with "Also delete the build" already
  takes only what is inside the build: a save in the home is not inside it and is left; a save still inside the
  build (not migrated yet, or branch 4's) is moved to `saves/<title id>` as before, put back after the next build,
  and migrated by the engine at the next start. Moving a build moves no save. No other launcher code reads a save.
- **Harness** (`scripts/play.py`): the real save to copy is the home's (`NXRS_DATA_DIR` or Application Support,
  `games/<program id>/save`) on macOS when it has files, else the build's `<name>_data/save`; the run still gets
  `NXOS_SAVE=<run folder>/save`. `--real-save` is unchanged (no `NXOS_SAVE`; the engine then uses the home).

## 4. Files expected to change

`src/os/src/savehome.rs` (new: the place, the id, the migration, tests), `src/os/src/lib.rs` (the module line),
`src/os/src/boot.rs` and `src/front/src/lib.rs` (call it), `src/cli/src/carry.rs` (new: the carry-over and the swap,
tests), `src/cli/src/main.rs` (the module line), `src/cli/src/pipeline.rs` (`package_macos` calls it),
`src/launcher/src/services/save_home.rs` + `save_home_tests.rs` (new), `services/mod.rs`, `flows/open.rs`,
`constants/engine.rs`, `scripts/play.py`, `scripts/test_play.py`, `docs/LAUNCHER_CONTRACT.md`,
`docs/INTERFACES.md`, this file. (As built: exactly these.) Not touched: `src/os/build.rs`,
`src/os/src/media`, `src/os/third_party`, `scripts/build`, `src/cli/src/cc.rs` (MAC-MOVIES), `src/front3ds`,
`src/os/src/bin/boot32.rs` (a developer tool), `nxrs-build relink` (A6's relink part: reported, 6).

## 5. Baseline (base `3efc84b`)

The state found, before anything was run (the brief said the title had no save; it has one):

```
…/New Super Mario Bros U Deluxe 0100EA80032EA000v0.app/Contents/MacOS/…_data/save   (all dated Dec 11 10:08)
  user1/rp_savedata.dat        49780  sha256 ccd7881a…1063636
  user1.work/rp_savedata.dat   49780  sha256 ccd7881a…1063636
  system/mii-standin/          6 files (4 x 9307, 2 x 85515)
…/Contents/MacOS/New Super Mario Bros U Deluxe 0100EA80032EA000v0.ini   10097 bytes, sha256 0339a27d…b2dc33
   (the same bytes as nxrs/build/backup/20261211-a32-targets/…ini)
```

Backed up to `build/backup/20261211-save-home-start/` (the `.ini`, `threads.txt`, `save/`), hashes in the log below.

## 6. Log

- 2026-12-11 12:50 — read docs/31, AGENTS, the style guide, A6, the contract; studied nxnative and nxrs (sections 1-2).
  Backed up the title's `.ini` and save. Engine built at the base (`cargo build --release -p nxrs-cli -p front -p
  front3ds -p runtime`, 1 m 27 s).
- 12:55 — **baseline, the loss** (base engine, `build/save-home-evidence/base-rebuild1.log`): `nxrs-build build <base
  nsp> --outdir <folder> -o <name> --update <update nsp>`; after it the bundle's `Contents/MacOS` holds the loader,
  the dylib, `<name>_data` (`a32.tsv code32 control.nacp exefs icon_AmericanEnglish.dat romfs romfs.source shaders`:
  **no `save`**) and a 192-byte stub `.ini` (`; … - settings`, `[Display]`, `language=1`). The save of section 5 and
  the 10097-byte `.ini` were gone (both are in the backup).
- 12:58 — **baseline, where a save lands** (`build/save-home-evidence/b1-baseline`): the base build started by hand
  (no `NXOS_SAVE`, `--fullscreen=0`, the harness's quiet-input environment, driven over the control socket). The
  first start after a rebuild sat 2.5 min in `_dyld_start` with `syspolicyd` at 230 % CPU before the first log line
  (side finding 3). The log: `fs: save: -> …app/Contents/MacOS/…_data/save/user1`. Driven to the world map, then
  Plus, Down, A (Quick Save), Right, A: the file select shows file 1 used (`11.png`), and
  `…_data/save/user1/rp_savedata.dat` is sha256 `b1243a2c…` (a fresh file is `ccd7881a…`, which is also what the
  title had at the start: an untouched save). This save, inside a build made the old way, is the "known save" of
  the steps below (`build/backup/20261211-save-home-known-save/save`).
- 13:10 — implemented (section 3; commits `a308658`, `ed59f4d`, `949abf9`). Engine and build tool rebuilt.
- 13:11 — **the build keeps the player's files** (`new-rebuild1.log`): the owner's `.ini` put back into the old
  bundle (sha256 `0339a27d…`), then a rebuild with the new `nxrs-build`: `Kept from the previous build: <name>.ini,
  <name>_data/save`; after it the bundle's `.ini` is `0339a27d…` (10097 bytes) and `<name>_data/save` holds the
  known save, all 8 files with the hashes of before (`rp_savedata.dat` `b1243a2c…`).
- 13:12 — **migration, branch 2** (`m2`): the new build started by hand. Log: `save: moved out of the build:
  …_data/save -> /Users/chris/Library/Application Support/nxrs/games/0100ea80032ea000/save (8 files, 307818 bytes,
  compared byte for byte); the build's copy is kept as …_data/save.moved-20261211-181212`, then `fs: save: ->
  …/games/0100ea80032ea000/save/user1 (transactional save)`. The home's 8 files and the retired folder's 8 files
  have the same hashes as the known save; `save.moved-20261211-181212.txt` says where it went and how to undo. The
  file select shows file 1 used (`m2/02-select.png`).

  ```
  ~/Library/Application Support/nxrs/games/0100ea80032ea000/save
    user1/rp_savedata.dat        49780  b1243a2c…
    user1.work/rp_savedata.dat   49780  b1243a2c…
    system/mii-standin/          NXTexture{Low,Mid}{Linear,SRGB}.dat 4 x 9307 (6914b1d8…), Shape{High,Mid}.dat 2 x 85515 (46d7b19e…)
  …app/Contents/MacOS/<name>_data/
    save.moved-20261211-181212/  the same 8 files, the same hashes
    save.moved-20261211-181212.txt
  ```
- 13:13 — **a save is created in the new place** (`c2`): the home's folder set aside, no save anywhere; start. Log:
  `save: …/games/0100ea80032ea000/save`, `fs: commit save: …/save/user1 (first commit of this save)`; the folder
  holds the 8 files of a fresh save (`rp_savedata.dat` `ccd7881a…`); nothing named `save` appears in the build.
- 13:14 — **migration, branch 4, two saves that differ** (`c4b`): the known save copied into the build as
  `<name>_data/save`, the fresh one in the home. Log: `[RED] save: two saves that differ: …_data/save (8 files,
  307818 bytes) and …/games/0100ea80032ea000/save (8 files, 307818 bytes); the first difference:
  user1/rp_savedata.dat has other bytes in …; Using …/games/0100ea80032ea000/save; the one in the build is left as
  it is`. After the run the home's file is still `ccd7881a…`, the build's `b1243a2c…`, nothing renamed; the file
  select shows three NEW! files (the home's save is the one played).
- 13:14 — **migration, branch 3, the same save in both** (`c4c`): the known save put into the home too. Log: `save:
  …_data/save is the same as …/games/0100ea80032ea000/save (8 files, 307818 bytes); using the latter; the build's
  copy is kept as …_data/save.moved-20261211-181447`. File 1 used on the file select.
- 13:16 — **a rebuild leaves the save** (`new-rebuild2.log`, `c3`, `home-before-rebuild.txt` =
  `home-after-rebuild.txt`): sha256 of the home's 8 files before the rebuild, the rebuild (`Kept from the previous
  build: <name>.ini, <name>_data/save.moved-20261211-181212, …181212.txt, …181447, …181447.txt`; 26 s), the same 8
  hashes after it and again after the next start; the `.ini` is still `0339a27d…`; the start's log says `save:
  …/games/0100ea80032ea000/save` and the file select shows file 1 used (`c3/02-select.png`).
- 13:18 — **the harness** (`build/play/20261211-131857-nsmbu`): the title's own save (the one found at the start,
  `rp_savedata.dat` `ccd7881a…`, put into the home with its dates) hashed, `play.py nsmbu --exe <the .app's
  loader>`; `run.json`: `"save_from": "/Users/chris/Library/Application Support/nxrs/games/0100ea80032ea000/save"`,
  `NXOS_SAVE=<run>/save`; the log mounts `<run>/save/user1`; after the run the home's 8 hashes and modification
  times are unchanged (the run's copy changed: `e1249693…`). 83/83 steps, normal exit, but **OFF-ROUTE**
  (`09-map`, `11-course`, `14-hop_1`): sheet 1 shows the game about 10 s behind the route from the opening on (the
  map's fly-in at 165 s). It was the first long run after a rebuild (the pipeline cache starts empty: `0 bytes
  loaded`) and the launcher was compiling beside it; not a save matter. Run again:
- 13:23 — **the harness, again** (`build/play/20261211-132331-nsmbu`): 83/83, normal exit, every route check on
  route (0.038, 0.003, 0.014, 0.007, 0.026), FPS in the window 54.7 mean (the reference
  `nxrs/build/play/20261211-122353-nsmbu`: 54.5), no red lines, `gate` the only anomaly kind as in the reference;
  both sheets read: the title, three NEW! files, Mario / OK, the opening, the flight, the Acorn Plains map with
  x05, Acorn Plains-1 from its start, the hops (a life lost at the Waddlewing, back in from the map). Memory: run
  peak 3768 MB (reference 2948; ledger A3's subject, not looked into here; MAC-MOVIES was running Sonic). The home's
  8 hashes and modification times unchanged after it.
- 13:28 — **the title at the end**: the bundle built by this branch's `nxrs-build` (`a308658`'s engine);
  `<name>.ini` sha256 `0339a27d…` (the owner's, as found); no save inside the build; the save found at the start
  (dated Dec 11 10:08, `rp_savedata.dat` `ccd7881a…`, an untouched save: the same bytes as a fresh one) is in
  `~/Library/Application Support/nxrs/games/0100ea80032ea000/save`, compared byte for byte with the backup. The
  saves made for the tests (the Quick Save one, the retired `save.moved-*` folders) were moved out of the build
  and the home into `build/backup/20261211-save-home-known-save/`; nothing was deleted.
- Branch 1 (nothing in the build) is the 13:13 and 13:16 starts. Branch 5 (a move that fails) is shown by unit
  tests only (section 7): a home that cannot be written is not something to stage in `~/Library`.

## 7. Tests (all new; none existed before)

| Test | Asserts | Run |
|---|---|---|
| os `savehome::tests::the_program_id_comes_from_the_npdm` | the id from `main.npdm`; none for a missing, short or non-NPDM file | `cargo test --release -p os`: 220 passed (207 at the base + 13) |
| `…the_home_is_the_data_folder_or_application_support` | `NXRS_DATA_DIR` wins, else `$HOME/Library/Application Support/nxrs`, none without either; `games/<16 hex>/save` | |
| `…the_place_by_platform_override_and_id` | `NXOS_SAVE` wins on every platform; not macOS: `<data>/save` whatever else is set; macOS: the home; no id or no home: the build's, with the reason | |
| `…programs_have_their_own_save_and_builds_of_a_title_share_one` | program 1 (`title id + 1`) has its own folder; another build of the same title (other name, other folder) the same one | |
| `…no_save_in_the_build_moves_nothing` | branch 1: a missing or file-less `save` changes nothing on either side | |
| `…a_save_in_the_build_moves_to_an_empty_home` | branch 2: every file and empty folder in the home with its bytes, the build's folder whole under `save.moved-<stamp>`, the note, no `incoming` left, a second start does nothing | |
| `…an_empty_home_and_an_unfinished_copy_give_way` | branch 2 with a home of empty folders and a stale `save.incoming-*` | |
| `…the_same_save_in_both_retires_the_builds` | branch 3: nothing copied, the home untouched, the build's renamed aside | |
| `…two_saves_that_differ_are_both_kept` | branch 4: both byte-identical to before after two starts, nothing renamed, no note; the difference named for other bytes, another size, a file on one side only | |
| `…a_failed_move_leaves_the_builds_save_in_use` | branch 5: the build's save untouched and returned as the folder in use; no partial copy | |
| `…a_save_with_a_link_is_not_moved` | a symlink in the save: not followed, nothing moved | |
| `…a_retired_folder_is_never_replaced` | a second retirement in the same second takes `-2` | |
| `…the_stamp_is_a_utc_date` | the date arithmetic (1970, a leap day, today) | |
| cli `carry::tests::the_players_files_go_into_the_new_bundle` | `.ini`, `save`, `save.moved-*` + `.txt`, `sdmc`, `cheats` carried with their bytes; caches, RomFS, the loader not | `cargo test --release -p nxrs-cli`: 62 passed (57 + 5), 3 ignored as before |
| `…a_rebuild_keeps_the_players_files` | `swap_in`: a first build moves in; a rebuild ends with the new bundle holding the player's files and no `.old` / `.tmp` | |
| `…an_interrupted_swap_loses_nothing` | killed between the renames, or before the carry: the next build finishes it | |
| `…nothing_to_carry_is_not_an_error` | no previous bundle, or one without player files: nothing carried, the stub stays | |
| `…a_folder_of_the_new_bundle_is_not_replaced` | an empty folder gives way; one with files stays and the previous comes in as `save.previous-build-1`, which the next rebuild carries too | |
| launcher `save_home_tests::the_save_folder_is_outside_the_build_on_macos` | not macOS: the build's; macOS: the folder outside once it exists, keyed by the lower-case id; the build's before that and without an id | `cargo test` in `src/launcher`: 133 passed (131 + 2); `cargo clippy --all-targets -- -D warnings` clean |
| `…deleting_a_build_leaves_the_save_outside_it` | `kept_saves::keep` + `delete_build`: the build is gone, the save outside it is as it was, a save still inside is kept in `saves/<title id>` | |
| harness `Saves.test_the_program_id_is_the_npdms` | the id as the engine reads it | `python3 -m unittest scripts.test_play`: 21 OK (16 + 5) |
| `Saves.test_windows_and_linux_copy_the_builds_save` | not macOS: `<name>_data/save` even when a home exists | |
| `Saves.test_macos_copies_the_per_user_save` | macOS: the home; a save only in the build: that one; empty folders in the home do not count; both: the home | |
| `Saves.test_macos_default_home_and_no_id` | `~/Library/Application Support/nxrs/games/<id>/save` by default; no home or no id: the build's | |
| `Saves.test_a_run_gets_a_copy_and_the_real_save_is_not_written` | the run's folder is a copy; writing it leaves the real save's bytes and file list; no real save: an empty folder | |

`cargo test --release -p front`: 18 passed (as at the base; the crate's change is one call).

## 8. Side findings (not fixed) and what the same move takes elsewhere

1. **`nxrs-build relink` on macOS** (the rest of A6) still refuses: `find_record` looks for `<outdir>/<name>_data`
   (`src/cli/src/relink.rs:254`), which is inside the `.app`, and the link step writes `<name>.exe` /
   `_code.dll` names. It needs the bundle's `Contents/MacOS` as its folder, the dylib linked there and the bundle
   signed again; the save and the `.ini` are no longer at stake (it replaces no bundle).
2. **A macOS rebuild still throws away build output that is expensive to remake**: the data folder is staged flat
   and moved into the new bundle, so the RomFS is extracted again every time (`data 5.6 s` here, minutes for a
   large title), and `pipeline-cache.bin` (502 MB for NSMBU), `pipeline-keys.bin`, `shaders/live`, `astc_bc7.*` and
   installed DLC go with the old bundle; the first run after a rebuild compiles everything again (the 13:18 run
   went off route on it). Proposal: `package_macos` moves the previous bundle's whole data folder back beside the
   build before the build starts, as the flat layout has it, so `romfs.source` and the caches are found; then
   nothing in `carry.rs` is needed but the `.ini`.
3. **The first start after a rebuild can sit minutes before the first log line** (2.5 min once here, `sample`:
   the main thread in `_dyld_start`, `syspolicyd` at 230 % CPU): macOS assesses the new bundle, which holds the
   2.7 GB data folder. Later starts of the same bundle took seconds. Packaging (F19) territory.
4. **Cheats compiled in at build time** (`src/cli/src/cheats.rs`) are read from the flat `<name>_data/cheats`,
   which on macOS never exists at build time (the folder is in the bundle): a macOS build compiles no cheat in
   (read from the code, `pipeline.rs:1923`; not run). Finding 2's proposal fixes it too.
5. **The brief said the title had no save; it had one** (dated 10:08, inside the bundle, an untouched save). It was
   backed up before the first build and is now in the home.
6. **3DS titles and builds without `main.npdm`** keep their save in the build (carried across rebuilds by 3.3).
   The 3DS program id (`exefs/exheader.bin`) would key them the same way; `front3ds/src/lib.rs:169` is the place.
7. `src/os/src/bin/boot32.rs` (the headless developer boot) still uses `<dir>/save`.

**Windows and Linux.** The same move is small in code: `savehome::resolve` passes `cfg!(target_os = "macos")` as
`per_user`; the home root would be the launcher's data folder there too (`%LOCALAPPDATA%\nxrs`,
`~/.local/share/nxrs`), the launcher's `save_home::folder` and `play.py`'s `real_save` take the same flag, and
`kept_saves` stops moving `save` (it would already be outside). What it costs is not code: every existing install's
save would move at the next start (the migration is the one tested here, but on machines nobody can watch), a build
folder would stop being self-contained (today a built game can be copied to another PC with its progress), and
nothing there destroys a save today, since a rebuild writes into the flat folder and Remove keeps the player's
files. Recommendation: leave Windows and Linux as they are; revisit only if the owner wants one place on every
system (then behind a release note, with the in-build folder kept as the fallback it already is).
