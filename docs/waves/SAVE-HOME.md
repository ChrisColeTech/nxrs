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
is removed, each by one rename (same folder tree, same volume): from `Contents/MacOS/<name>_data`: `save`,
`save.moved-*` (and their `.txt`), `sdmc`, `cheats`; and `Contents/MacOS/<name>.ini`. A rename that fails stops the
build with the previous bundle still in place. So a save still inside a build that is rebuilt before it ever ran with
this engine (Sonic's today) is carried into the new bundle and migrated at the game's next start, and a 3DS title's
save survives too.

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
`src/os/src/boot.rs` and `src/front/src/lib.rs` (call it), `src/cli/src/pipeline.rs` (`package_macos` carry-over, a
test), `src/launcher/src/flows/open.rs` + a small service and constants (the save folder), `scripts/play.py`,
`scripts/test_play.py`, `docs/LAUNCHER_CONTRACT.md`, `docs/INTERFACES.md`, this file. Not touched: `src/os/build.rs`,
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
