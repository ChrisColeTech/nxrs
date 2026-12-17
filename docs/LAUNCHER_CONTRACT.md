# Launcher contract

How the nxrs launcher (`nxrs.exe`, formerly RecompLauncher) drives the engine's build tool, `nxrs-build.exe`. v1 is
the legacy launcher's command line, run through Python; nxrs-build answers it unchanged. v2 is what the launcher does
for every game: it runs nxrs-build itself, without Python (implemented on both sides, 2026-11-19).

## v1 (the legacy launcher's command line)

### How the launcher starts the engine

The launcher runs `<python> -u <engine>\recomp_cli.py <args>` (working directory: the engine folder; stdout and
stderr merged; environment `PYTHONUTF8=1`, `PYTHONUNBUFFERED=1`, `NXRS_PROD_KEYS=<keys>`, its tool folders on `PATH`).
`recomp_cli.py` imports `switchrecomp` from beside itself and returns `switchrecomp.main()`. For nxrs, that module is
the shim `src/cli/launcher/switchrecomp.py` (the file name is the one `recomp_cli.py` imports): it runs `nxrs-build.exe` (`NXRS_BUILD`, `NXRS_EXE`, beside it, or
`bin\nxrs-build.exe`) with the same arguments and returns its exit code. Cancel kills the tree (`taskkill /PID <python>
/T /F`), nxrs-build with it. The launcher no longer needs this path (it speaks v2); it stays for tools that drive
the shim.

An engine folder the legacy launcher accepts (`Toolchain::problem()`) holds the shim, a Python, a file at
one of its gcc paths (`gcc\bin\gcc.exe`, …) and `bin\runtime_win64_win32.exe`. nxrs uses neither of the last two:
`--cc` and `--runtime` are ignored. A release puts the bundled clang and the loader there to satisfy the check.

### The three invocations

| What | Arguments (`buildmanager.cpp`, `library.cpp`) | nxrs |
|---|---|---|
| Build | `<source> --outdir <buildDir> -o <outputName> --target win64 --backend win32 --cc <gcc> --jobs <n> -O <0-3> --runtime <exe> [--no-update \| --update <pkg>]` | builds; `--target --backend --cc -O --runtime` (and `--native --chunk`) are said as ignored in one line |
| Update probe | `<source> --update-info <pkg>...` | `UPDATE` lines |
| DLC | `--sync-dlc [<pkg>...] --datadir <buildDir>\<name>_data` | the translator's DLC API |

Also accepted: `--install-dlc`, `--remove-dlc`, `--list-dlc`, `--datadir` / `--outdir -o`, `--no-build`,
`--no-shaders`, `-q`, `--build-runtime` (checks `nxrt.lib` and clang, builds nothing). `--interp-only` and `--target
linux` fail (no interpreter, Windows only). nxrs adds `--keys` and `--contract`.

### What the launcher reads

| Kind | Exactly |
|---|---|
| Build success | exit 0 **and** `<buildDir>\<name>.exe`, `<name>_code.dll`, `<name>_data\` all exist (`Game::hasBuild`) |
| Progress (`parseLine`) | `(?:C generated:\|compiled)\s+(\d+)/(\d+)`, lines starting `Analyzing`, `Linking`, `RomFS:` |
| Package DLC | a line starting `DLC: this package also holds add-on content` (the launcher then adds the package to the game's DLC) |
| Update probe | `UPDATE\t<abs path>\t<title id, 16 lowercase hex>\t<version>\t<display>` per accepted package, `UPDATE error: <reason>` per refused one; exit 1 if any was refused |
| DLC | each `DLC error: <reason>` line is one refused package; exit ≠ 0 fails the step |
| Built game | `<name>_data\romfs.source` (the record of the extracted RomFS: the text the old in-place marker had, so line 2 of `SWRNSP1`/`SWRNSP2` or line 1 with a `marker romfs.nup` row is the package, an `SWRNSP2` `update <path>` row the applied update; then `marker`, `extracted`, `stamp` rows), else, for a build made before 2026-11-26, `romfs.nsp` / `romfs.nup` read the same way; `control.nacp` (+0x3060 display version), `dlc.manifest` |
| Errors | anything on stderr is shown; the exit code decides |

Lines end in CRLF (Python's text mode); the launcher trims them. Exit codes: 0 done, 1 failed, 2 bad arguments.

### Output layout

```
<outdir>\<name>.exe              loader (loads <name>_code.dll beside it)
<outdir>\<name>_code.dll         the game's code + the runtime (nxrt.lib, static)
<outdir>\<name>_data\            exefs\, romfs\ (the game's RomFS extracted: decrypted, the update applied) or
                                 romfs.bin (its image, when its names cannot be files in a Windows folder),
                                 romfs.source, control.nacp, icon, dlc.manifest + dlc\<id>\romfs\
<outdir>\<name>_data\save, sdmc, cheats    the player's files (the game writes them; kept on Remove, below)
<outdir>\mods\                   the player's mods
<outdir>\<name>.ini              written when missing; the launcher then writes the game's settings into it
<outdir>\<name>_build[_v<N>|_base]\gen, obj   generated C and objects, kept for rebuilds
<outdir>\<name>_build[_v<N>|_base]\nxrs.link.json   what the last full build linked (`relink`, v2 below)
```

`<outdir>` defaults to `<the input's folder>\nxrs\<name>` (the launcher always passes it: the same folder, or
`<Build location>\nxrs\<name>` when Settings > Build location is set).

**macOS multi-program builds (SXSG-PACK).** A full desktop build with multiple programs
publishes one `<name>.app`. `Contents/MacOS/<name>` is the public entry; sibling
`<name>_p<index>` loaders are private. Both use adjacent `_code.dylib` modules.
Managed ExecuteProgram and relaunch spawn the public `CFBundleExecutable` so
Launch Services retains the bundle identity. After validating the target record
the parent passes a decimal `NXRS_HANDOFF_INDEX` on the inherited lock handoff.
The loader consumes it before boot and selects that stem's resources, external
settings, mods and module. It is not a public launcher option.
`Contents/Resources/programs.json` format 1 lists ascending indices starting at zero,
`application`, `name`, 32-hex `generation`, and each program's `id`, `main`, `saveOwner`,
`loader`, `code`, `data`, cache family and hashes. Derive names and check NPDM, generation
and file presence before use. `<stem>_data` is in Resources; no writes inside the app.
The selected `<output>/.nxrs/<generation>/<cache>` holds private `romfs.source`, link,
layout, object and resource records. Do not discover staging or recovery as builds, or
delete or move output containing them. No new library keys. Watch both loaders by path
and recheck before Stop. The engine locks output and the application home during
play/build; it alone publishes by atomic exchange. Keep displaced bundles for recovery.
Settings live under `<data root>/games/<program id>/<stem>.ini`; DLC under the
application's `content`, saves under the validated owner's `save`. A non-self save
owner needs both NACP and NPDM access, and import stops on conflicting state.

**macOS single-program and legacy (SAVE-HOME, 2026-12-11).** The loader, the code module, `<name>_data` and `<name>.ini` are inside
`<outdir>/<name>.app/Contents/MacOS`, and every build replaces that bundle. Two rules keep the player's files:

- **The save is outside the build:** `<data folder>/games/<title id>/save`, `<data folder>` being `NXRS_DATA_DIR`
  when set, else `~/Library/Application Support/nxrs` (the launcher's data folder), `<title id>` the 16 lower-case
  hex digits of `exefs/main.npdm` (program N of a multi-program title: title id + N, a folder of its own).
  `NXOS_SAVE` still names another save root for a run. The engine moves a save it finds in `<name>_data/save`
  there at the game's first start, only when that folder holds no file: copied, compared byte for byte, then the
  build's folder renamed `save.moved-<UTC time>` beside a `.txt` note (nothing deleted). Two saves that differ are
  both left where they are; the one outside the build is used and the game's log names both (`[RED] save: two
  saves that differ`). A build without a title id (and every 3DS title) keeps `<name>_data/save`. Windows and
  Linux are unchanged: `<name>_data\save`.
- **A build keeps the rest:** before the previous bundle is removed, its `<name>.ini` and its data folder's
  `save`, `sdmc`, `cheats` (and anything kept beside them as `save.*`, `sdmc.*`, `cheats.*`) are renamed into the
  new bundle (`Kept from the previous build: …`); the new bundle's own stub `.ini` gives way, a non-empty folder of
  the new bundle does not (the previous one comes in as `<folder>.previous-build-<n>`). So `<name>.ini` is
  "written when missing" on macOS too.

The launcher's **Open save folder** opens the folder outside the build when it exists, else `<name>_data/save`.
Remove with *Also delete the build* (below) takes only what is inside the build: the save outside it stays where
it is, with or without the tick.

**A built game carries its own data** (owner, 2026-11-26): the build writes the RomFS into the data folder, so the
game plays with its package (and update and DLC packages) moved or deleted. A rebuild writes it again only when
`romfs.source` changed (another package, update, or package file). Disk use is accepted.

### Output notes

1. Banner `nxrs - use your own copy…`; one `nxrs-build: ignored (…)` line after it.
2. Module lines show the translator's layout (`7000000000`…) and each build id; a `Profile:` line; the translator's
   per-module discovery and C summaries, `C code: … functions`; `patch applied: …` for the profile's build-time
   patches.
3. `C generated: n/m chunks` counts the translator's chunks (124 for MK8D); an unchanged program says
   `(unchanged since the last build)` and is not translated again.
4. `Compiling with clang.exe 21.1.8 (-O1, N at a time)` (mkw-recomp's flag set; `-O` is ignored), plus a
   `compile: k of n units compiled, the rest reused` line and a `time:` line.
5. Shaders: a `shaders:` line (the shader lane's prebuild is called once it is published); no `tools\nxshader\`,
   no `<name>_nvn\` pipeline seed, no `.hints` / `.hints.for` (nxrs has no interpreter fallback).
6. The game's RomFS, from any source (package, update, NUP, dumped folder, NRO), is extracted into `_data\romfs\`
   (`RomFS: extracting …`, `RomFS: N of M MB written` every few seconds, `RomFS: extracted into romfs/ (…)`; with
   `--machine` also `@progress\tdata\t<MB>\t<MB>`), or `RomFS: romfs is current` when `romfs.source` is unchanged.
   Builds made before 2026-11-26 have an in-place marker instead (`romfs.nsp` / `romfs.nup` / `romfs.dir`), which the
   runtime still reads until the game is built again.
7. Add-on content is extracted into `dlc\<id>\romfs\` (`Extracting <id> (… MB)...`, storage `folder` in
   `install.json`), decrypted by nxrs itself (no hactool); an NSZ / XCZ title is unpacked into `romfs.bin`. A title
   installed before as an in-place `romfs.nsp` marker (storage `package`) is extracted at its next `dlc sync`.
8. The first `<name>.ini` carries nxrs's own comment.
9. Argument errors are clap's text (exit 2 as argparse).
10. Without `--outdir`, the default is `nxrs\<name>` beside the input (the launcher's folder).
11. A missing input says `Cannot load the game: <path> does not exist`, before the banner; the launcher checks the
    source before it starts a build. Package errors are lines like `Cannot load the game: <update>: this update is for
    <id>, not for this game (<id>)`.

## v2 (the launcher runs nxrs-build; no Python)

Implemented in the launcher (D:\Projects\RecompLauncher, `src/launcher/library.cpp` + `buildmanager.cpp`) and in
nxrs-build (`src/cli`). Windows and Linux (`nxrs-engine/nxrs-build`, no `.exe`).

### Finding nxrs-build

The launcher looks, in order, at `NXRS_BUILD` (a file or its folder), the path chosen in **Settings > Engine >
nxrs-build** (`library.json` `"nxrsBuild"`, also `nxrs.exe --nxrs-build <exe>`; for development: the engine's
`target\<dir>\release\nxrs-build.exe`), then the release's `nxrs-engine\nxrs-build.exe` beside `nxrs.exe`.

**Version.** `engine.json` beside nxrs-build (a release writes it: `{"contract": 2, "engine": "nxrs", "version":
"<engine commit>"}`) is read for the version Settings > Engine > Status shows, and for nothing else. The launcher
neither reads its contract number nor runs `nxrs-build contract` (LAUNCH-ENGINES, owner 2026-11-30): the launcher
and the engine ship together in `dist\nxrs`, the contract has never changed, and nobody asked for a gate; right
after a fresh engine build the `engine.json` read or the 10 s `contract` probe timed out and was reported as
"contract 0, use a newer nxrs-build", refusing a build that would have worked. nxrs-build still answers
`contract` for scripts.

**Ready to build** (`Toolchain::problem()`): nxrs-build found. The compiler and the engine libraries are
nxrs-build's to find (`nxrs-build doctor`, Settings > Engine > Checks, says what is missing); the build fails with
its reason when one is.

**psxrs-build, the second engine** (LAUNCH-ENGINES with psxrs X10; its contract is psxrs's
`docs/03-LAUNCHER-CONTRACT.md`). Found in this order: `PSXRS_BUILD` (a file or its folder), the path chosen in
**Settings > Engine > psxrs-build** (`library.json` `"psxrsBuild"`, a top-level key this launcher writes only when
one is chosen; also `nxrs.exe --psxrs-build <exe>`), then a release's `psxrs-engine\psxrs-build.exe` beside
`nxrs.exe`. Settings > Engine > Status shows whether it was found, whether it runs and what `psxrs-build doctor`
checks (10 s, off the UI thread); none of it gates nxrs. A source whose container psxrs reads (a `.pkg` starting
`\x7FCNT` or `\x7FFIH`, or a folder holding `eboot.bin` + `sce_sys/param.sfo`, or `app0` + `sce_sys/param.json`) is added with
`"engine": "psxrs"` and its `"titleId"`; its card comes from `psxrs-build info <source> --icon
<temp>\nxrs-cards\<id>.png` (20 s); Build runs `psxrs-build build <source> --outdir <buildDir> -o <outputName>
--jobs <n> --machine` through the same build job (progress, `@result`, build log, cancel); the build is there when
`<outputName>.exe` and `<outputName>_data\lift-image.exe` and `manifest.json` (the lift package) are; Play starts `<outputName>.exe` (psxrs's window around
the run, its own `psxrs.ini` and `run.log`; the launcher writes no INI for it); Web is disabled for these entries
with its reason. Ready to build a psxrs entry: psxrs-build found.

### The invocations

The program is nxrs-build itself; working directory: its folder; stdout and stderr merged; environment as in v1
(`NXRS_PROD_KEYS` included); keys are also passed as `--keys` when the installed file exists.

| What | Arguments (`nxrsBuildArguments`, `nxrsUpdateInfoArguments`, `nxrsDlcSyncArguments`) |
|---|---|
| Build | `build <source> --outdir <buildDir> -o <outputName> --jobs <n> --machine [--no-update \| --update <pkg>] [--keys <prod.keys>]` |
| Relink host | `relink --outdir <buildDir> -o <outputName> --machine` (`model::args::relink`; added 2026-11-30, RELINK); below |

**3DS inputs** (3DS-W1, decrypt CIA-W3): `<source>` also accepts a 3DS dump — `.3ds` (NCSD at 0x100),
`.cia` (0x2020 at 0; the game's executable is content index 0), `.cxi`/`.app` (NCCH at 0) — decrypted
or encrypted. Translated and staged with `--no-build`: `<buildDir>\<name>_data\` gets `exefs\`
(`code` — the decompressed `.code` — and `exheader.bin`), `romfs\` (extracted), `control.smdh` (the
ExeFS `.icon`: SMDH icons + titles; the launcher decodes the 48x48 icon for the card) and
`romfs.source` (line 1 the dump, `marker romfs.ds`, then the `extracted` / `stamp` rows as for Switch;
an encrypted dump adds a `keys` row). Decrypted dumps need no keys; an encrypted dump is decrypted by the
engine with the built-in retail 3DS key set. There is no key-file override: `--keys` remains the Switch
`prod.keys` and is never read as a 3DS key source. A seed-crypto title reads a per-title seed from
`NXRS_3DS_SEEDDB` (else `<data>\keys\seeddb.bin`, `<data>` being `NXRS_DATA_DIR` when set, else
`%LOCALAPPDATA%\nxrs`; the file is the standard `seeddb.bin`: a 0x10-byte header, 0x20-byte records);
seeds are not keys and do not replace the built-in set.
A dump the built-in set cannot open is refused by name (`the built-in 3DS key set cannot decrypt this
title (... SHA-256 mismatch)`). Without `--no-build` the build compiles the C and links `<name>_code.dll`
with `nxfront3ds.lib` (the 3DS engine, beside nxrs-build or `NXRS_ENGINE3DS_LIB`) and the same loader
`<name>.exe` (3DS-RUN), with the Switch build's `Compiling` / `compiled n/m` / `Linking` lines and
`@progress compile` / `link` stages. Play runs `<name>.exe` exactly as for a Switch title.
| Build > Web | the same with `--outdir <webDir>`, then `--shaders-from <buildDir>\<name>_data` (when the game has a build folder) and `--target web` last (`model::args::build_web`); below |
| Build > iOS | the same with `--outdir <iosDir>`, then `--shaders-from <buildDir>\<name>_data` (when the game has a build folder), then `--target ios --sign <sha1>\|none` last (`model::ios_build::args`); iOS builds, below (added 2026-12-11, IOS-SIGN-UX; the target itself is IOS-IPA's) |
| Signing identities (finding the tools, Settings > iOS) | `ios-identities`: one JSON document on stdout, exit 0; iOS builds, below (added 2026-12-11, IOS-SIGN-UX) |
| Update probe | `update-info --game <source> [--keys <prod.keys>] <pkg>...` |
| DLC | `dlc sync --datadir <buildDir>\<name>_data [--keys <prod.keys>] [<pkg>...]` (Play, Install DLC, Remove, after a build) |
| Version | `contract` |
| 3DS card (Add game, 3DS-CIAFIX) | `smdh <source> --out <file>`: the dump's SMDH (ExeFS `icon`: icons + titles), read through the same open as a build (an encrypted dump decrypted with the built-in keys); prints `SMDH\t<file>`, exit 1 with the reason on stderr when the dump cannot be opened or has no icon. The launcher runs it (20 s limit) for a `.3ds/.cia/.cxi/.app` source, writes into `%TEMP%\nxrs-cards\<entry id>.smdh`, takes the English (else first) short title as the entry's title and the SMDH as its cover (copied into the artwork folder when the game is added). An engine without the verb only costs the card. After any build, an entry without a cover takes the data folder's cover (`control.smdh` for 3DS) |
| Switch card (Add game, CARD) | `icon <source> --out <file> [--keys <prod.keys>]`: the package's control icon (the JPEG a build stages: `icon_AmericanEnglish.dat`, else the first `icon_*`), read through the same open as a build (an NSP or XCI with the keys, `NXRS_PROD_KEYS` or the default as for a build; the control files only, nothing translated or extracted: well under a second for an 11 GB NSP); prints `ICON\t<file>`, then `TITLE\t<title>` (control.nacp's first non-empty name, AmericanEnglish first) when it names one; exit 1 with the reason on stderr when the package cannot be opened (no keys) or has no icon. A NUP holds no control section: `carries no control icon`. The launcher runs it (20 s limit) for a `.nsp/.xci/.nup` source, writes into `%TEMP%\nxrs-cards\<entry id>.jpg`, takes the title as the entry's title and the JPEG as its cover (copied into the artwork folder when the game is added); a failure is the console's `Card art:` line. Adding or building an `.nsp/.xci` without installed keys opens Keys > Install keys first (in the window; a command-line verb is refused as before) |
| Run-time shader (the web server) | `shader-xlate <webDir>\<name>_data\shaders`, the request on stdin, the key on stdout (Web builds, below) |
| Pad output (the web server) | `pad-bridge`, the page's pad lines on stdin, its log on stdout and stderr (Web builds, below; added 2026-11-27, WEB-PADBRIDGE) |

Other subcommands (not run by the launcher): `dlc install | remove | list`, `profile`, `doctor`, `translate`.

### What the launcher reads

Everything v1 lists (the progress lines, the `DLC:` package line, `UPDATE` / `UPDATE error:` / `DLC error:` lines,
exit codes 0 / 1 / 2, the output layout and the data folder), plus, with `--machine`:

- `@progress\t<stage>\t<done>\t<total>`, stages `open`, `analyze`, `translate`, `compile`, `link` (the launcher
  shows `shaders` and `data` too if they come). Machine lines are not shown in the build console; the log file keeps
  them.
- One final `@result\tok\t<exe>` or `@result\terror\t<reason>`; the exit code still decides.

### Relink host (`relink`, RELINK, owner 2026-11-30)

After a change to the host (runtime, os, graphics, front end and its window) a built game needs only its link:
`nxrs-build relink --outdir <buildDir> -o <outputName> [--machine] [--cc <clang>] [-q]` links
`<outputName>_code.dll` again from the objects the last full build kept, with the `nxfront.lib` / `nxrt.lib` beside
nxrs-build, and refreshes the loader. No source package, translation or compile; the data folder, INI and saves
are not touched. A full build writes `<outputName>_build[_v<N>|_base]\nxrs.link.json` once it linked (objects in
link order, target, engine library, the key of the generated code's headers); `relink` links the newest one. It
refuses (exit 1, `Cannot relink <name>: …`, also as `@result\terror`) a build without the record (made before
2026-11-30, or 2026-12-01 for a 3DS or 32-bit title, or unfinished), a missing object, another target, and changed
generated-code headers; each needs a full build. A 3DS title links `nxfront3ds.lib`; a 32-bit title's module
libraries (`<name>_data\code32`) hold no engine and stay as they are (a missing one refuses). Its lines are a build's (`Linking …`, `@progress\tlink`, `@result`). Launcher:
**Relink host** in the game's context menu after Build (disabled with its reason as tooltip), run as the build
job with its log, the library entry unchanged; headless `nxrs.exe --select-title <title> --relink`.

A psxrs game has Relink host too (PSXRELINK, 2026-12-01): `psxrs-build relink` with the same arguments, from the
psxrs-build that Settings chose, without the keys (psxrs's `docs/03-LAUNCHER-CONTRACT.md`, section 8). It can run when
the game has a build and that psxrs-build's `contract` (3 s limit, asked after its `doctor`) lists `relink`; nothing
else depends on that answer. A psxrs build has no link record for the launcher to look at: psxrs-build checks the kept
objects itself and says when the game needs a full build. A headless run prints that reason. One that exits 2 (it was
replaced by an older one) is reported as having no relink.

### Engine and the build folder

- Every game builds with nxrs. `library.json`'s game field `"engine"` is written as `"nxrs"`; an entry saved with
  another value or none loads as nxrs and is pointed at an nxrs folder of its own (`<base>\nxrs\<name>`, base = the
  folder above its old build folder, or above `SwitchRecomp Builds`), so it shows as needing a build until it is built
  there; the other engine's build is never touched. `nxrs.exe --engine` accepts only `nxrs`.
- An nxrs build goes to `<source folder>\nxrs\<name>\` (owner, 2026-11-26; `<Build location>\nxrs\<name>` when that
  setting is set); the entry reads what is built there (source and applied update from `romfs.source`).
- **Migration** of the layout before (`<source folder>\SwitchRecomp Builds\<name> [nxrs]`): `nxrs.exe
  --migrate-builds [--select-title <title>] [--library <file>]` (prints a line an entry, exit 1 when one was left),
  or Settings > Build defaults > Old build folders > Move. It runs only when asked, never at start (other tools and
  agents use build folders). Each such folder is renamed to `<source folder>\nxrs\<name>` and its entry's
  `buildDir` updated; a game running or building (process list, or its executable / module open), a folder whose new
  place exists, or a rename that fails is left and reported, and retried next time. `library.json` is copied to
  `library.pre-layout.json` before the first write (and to `library.qt-backup.json` by the Qt rule). A `SwitchRecomp
  Builds` folder is removed only when the moves leave it empty; other engines' builds in it stay.
- **A built game never needs its source to play**: "Source offline" applies only to a build with an in-place marker
  (made before 2026-11-26).
- **Remove from library** asks with a tick box, ticked: *Also delete the build (N GB)*. Ticked, the player's files
  (`<name>_data` and `<name>_p<N>_data`: `save\`, `sdmc\`, `cheats\`; the build's `mods\`) are moved to
  `<launcher data folder>\saves\<title id>\` (`data\…`, `p<N>\…`, `mods\`; the title id from `exefs\main.npdm`, else
  the output name; an older kept folder of the same game is renamed aside, never merged), then the build folder alone
  is deleted (refused while the game runs or builds, when the folder holds the source package or is not a build of the
  game). The package is never deleted. Unticked, no file changes. **Restoring** is the launcher's: after a successful
  build, a kept folder of that game is moved back into the build where the build has no such folder of its own (an
  empty one is replaced), then removed; the engine reads saves only from `<name>_data\save` as before.
- **Import build** / discover: a build whose `<name>_build*\gen\nxrs.gen.key` exists is an nxrs build (the entry gets
  `"engine": "nxrs"`).
- **Play**: no Python, .NET or `tools\nxshader` checks (nxrs translates shaders in the build). The DLC check before
  Play and the INI settings (renderer, button layout) apply.

### Web builds (`--target web`, docs/35 W5)

**One Play, one Build** (owner, 2026-11-27; WEB-W5b). The Game menu, the game's context menu, the card's primary
button, Enter / double-click, Ctrl+B and the Updates window's Build now each have one Play or one Build, and each
opens the Native / Web chooser: a small dialog titled Play or Build, its heading the game, a line per target saying
what it does or why it cannot run now, and two equal buttons, **Native** and **Web**, that act at once (the header
X or Escape dismisses it). Play is enabled when either target can run, Build when either can build (`App::why_not`
is the one rule). Play's reasons: no native build yet; no web build yet; no Chromium browser found; the game is
running or building. Build's: the native build is up to date (Native); another build is running; the source is
missing; nxrs-build cannot build. Native runs the existing build and play; Web the paths below.

A browser build of the same game (Chrome is the target), built by Build > **Web** (`nxrs.exe --select-title
<title> --build-web` headless) into the game's web folder, `<webDir>` =
`<base>\nxrs-web\<outputName>` beside its `<base>\nxrs\<outputName>`. The native build is not touched and the library
entry does not change (no `builtSource`, no INI, no DLC sync). The run's lines, `@progress` and `@result` are a
build's; its log is `<webDir>\<outputName>.build.log`. Success: exit 0 **and** `<webDir>\build.json` and
`<webDir>\game.wasm` exist.

`--shaders-from <data folder>` (WEB-W7): the translated shaders of another build of the title are imported into
the web build's library (every complete record its `shaders\spv\` and `shaders\live\<key>\` hold that the web library
lacks). A title that makes its shaders at run time (Ren'Py, Unity variants) has none for the build to find, and a
browser cannot run the translator, so its web build draws only the shaders its native build's runs translated. A
folder without a library is a line in the log, not a failure.

**Run-time shaders on request** (WEB-W7b). A shader the page's library lacks is asked for with
`POST /<slug>/shader-xlate/<key>` (`<key>`: 16 hex digits; body `u32 LE ctl length | ctl | code`, the blobs the
native live translator is given, at most 4 MiB). The launcher's server runs `nxrs-build shader-xlate <data>\shaders`
(contract v2: the body on stdin, fixed arguments, working directory nxrs-build's folder, 120 s limit) with the
nxrs-build it builds with (Play in browser: the toolchain's; `--serve-web`: `NXRS_BUILD`, the release's
`nxrs-engine\`, beside the launcher). nxrs-build translates it exactly as a native run's live translator does
(`translate_one`: dmsh_xlate, fixes, the profile's facts) into `<data>\shaders\live\<key>\`, prints the key
and exits 0, or prints the reason on stderr and exits 1. Answers: `200` `u32 LE spv length | spv | json` (also when
`live\<key>\spv\` already holds both files: nothing is run); `400` a key that is not 16 hex digits or a body that is
not a request; `404` no such build; `413` a body over 4 MiB, refused unread (connection closed); `422` the
translation failed (nxrs-build's reason, or a key other than the one asked for); `503` no nxrs-build. One
translation per key at a time. Nothing outside the mount's `shaders\live\<key>\` is written, and nothing but
nxrs-build is run. The page also looks in `data/shaders/live/<key>/spv/` before asking (an earlier page's
translation); the next build promotes those records into the library's `spv\`. A static host has no route: the page
says so in a red line and skips the draws, as before. `scripts/web/dev_server.py` has the same route.

**Pad rumble and lights through the launcher** (WEB-PADBRIDGE, contract 2, added 2026-11-27). Chrome cannot rumble
every pad (the DualSense has no `vibrationActuator` on Windows; WebHID needs a permission) and a page cannot set a
pad's lights, so a page the launcher serves sends its pads' output to the launcher, which drives the pads natively:

- The page opens a WebSocket (RFC 6455; text frames) to `/<slug>/pad-bridge` on its own origin and sends one line
  per change and at least every 250 ms: `pad <active> <low 1> <high 1> <low 2> <high 2> <low 3> <high 3> <low 4>
  <high 4>`. `active` is 1 while the game owns input (the page focused and visible, its menu closed: what a native
  run takes from its window's focus), else 0; the levels are the engine's input block words `[56..64)` (0..65535,
  already 0 when not active, the rumble settings applied). Zero at once on menu open, blur, hidden and `pagehide`.
- The launcher's server answers the upgrade `101` (`Sec-WebSocket-Accept`), `400` without a key, `404` for no such
  build, `503` when the mount has no nxrs-build (an imported web game) or it does not start. It runs `nxrs-build
  pad-bridge` (fixed arguments, working directory nxrs-build's folder, stdout and stderr into `<webDir>\pad-bridge.log`,
  written anew each connection), writes each well-formed line to its stdin (others are dropped), answers ping with
  pong, and ends on a close frame, a broken socket or 5 s without a frame: stdin is closed and the bridge has 2 s to
  end before it is killed.
- `nxrs-build pad-bridge` (Windows; elsewhere it says so and exits 1) runs the engine's input layer as a native run's
  input thread does (`src/os/src/input/bridge.rs`): its scan, player slots (the first pad is player 1), player lights
  while `active` (DualSense player LED and lightbar, DualShock 4 lightbar, Nintendo player LEDs), and each player's
  two levels through the native output (DualSense / DualShock 4 output reports, XInput, Nintendo standard rumble).
  It never takes a pad from the browser: devices are opened shared, Sony pads on Bluetooth (whose output would switch
  them to reports the browser cannot read) and Switch 2 pads (a BLE connection) are left alone, HD rumble is off (the
  page carries the two standard levels). No line for 1 s: motors 0 and lights off until the next line. End of stdin:
  motors 0, lights off, devices closed, exit 0. Each output report it writes is in its log with its bytes; a failed
  write is logged with the Windows error.
- Without the route (a static host, `dev_server.py`, a launcher or nxrs-build without the verb) the socket does not
  open or closes, and the page plays rumble itself as before (`vibrationActuator`, WebHID for the DualSense).

```
<webDir>\index.html, boot.js, input.js, saves.js, io-worker.js, audio-worklet.js   the page and its workers
                                 (embedded in nxrs-build: a release needs no source tree; the list is webhost.rs's
                                 HOST_FILES)
<webDir>\game.js, game.wasm      the Emscripten loader and the module (engine + game)
<webDir>\data.json, bootset.json the data manifest and the boot set the page prefetches (webpack.rs)
<webDir>\build.json              what the folder is (below)
<webDir>\<outputName>_data\      the game's data, as a native build's; served, never copied
<webDir>\<outputName>_build\     generated C and objects, kept for rebuilds
```

`build.json` (`format` 1): `{"format", "kind": "nxrs-web", "title", "titleId" (16 hex or null), "engine": {"name",
"contract", "version"}, "entry": "index.html", "data": "<outputName>_data", "files": [{"path", "size", "role"}]}`;
roles `host`, `loader`, `module`, `manifest`, `bootset` (later waves add others; readers ignore roles they do not
know, and refuse a newer `format`).

**Serving.** Any static server that sends `Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` and answers byte ranges exactly (206 + `Content-Range`) can serve the
folder, with `data/<path>` mapped to the data folder `build.json` names. The launcher's own server
(`services/web_serve.rs`, in its process, 127.0.0.1) mounts each web build at `/<slug>/` (the output name in
lower case, `-` between words) on port 8780 (`NXRS_WEB_PORT`; the next of ten when it is taken), one fixed port so
the page's origin, and with it the browser's data cache and saves, stays the same. `nxrs.exe --serve-web <webDir>`
serves one folder without a window; `scripts/web/dev_server.py` (engine development) does the same.

Play > **Web** can run only when the web folder holds a finished web build and a Chromium browser exists:
the default browser when its `http` ProgId is Chrome, Edge, Brave, Chromium, Vivaldi or Opera, else Chrome by path
(App Paths, then Program Files, Program Files (x86), the user's local data; Linux: `google-chrome`,
`chromium` on PATH). It starts the server (once), mounts the build (with the toolchain's nxrs-build for run-time
shaders) and opens its address in a tab; Chrome's
"Install as app" gives it an app window. The server lives as long as the launcher: closing the launcher stops the
game's data streaming.

### iOS builds (`--target ios`, docs/47; the signing choice: IOS-SIGN-UX, 2026-12-11)

The launcher's part of an iOS build is which identity signs it. The owner chooses once (Settings > **iOS**), sees
the choice before every iOS build, and the launcher never picks between identities itself. nxrs-build reads the
keychain and signs; the launcher never does either.

**`nxrs-build ios-identities`** (no arguments; `src/cli/src/iosident.rs`). One JSON document on stdout, exit 0
whenever it can answer, on every host:

```json
{"format": 1, "build": true, "reason": "",
 "identities": [{"sha1": "<40 upper-case hex>", "name": "<certificate common name>",
                 "teamId": "<certificate OU>", "teamName": "<certificate O>",
                 "notBefore": "2026-01-02T03:04:05Z", "notAfter": "2027-01-02T03:04:05Z",
                 "valid": true, "expired": false, "problem": ""}]}
```

- **`build` is the capability signal.** True when this nxrs-build's `build --target` takes `ios` (read from its
  own command definition: the value must be among `--target`'s possible values) and the host is macOS. **The
  launcher shows Settings > iOS and Build's iOS button only when it is true**; an nxrs-build without the verb
  exits 2 (an unknown subcommand), and no answer within 5 s, another exit code or other text all mean the same:
  no iOS. Nothing else depends on the answer.
- `reason`: one sentence when `build` is false (`this nxrs-build has no --target ios`; off macOS `iOS apps are
  built and signed on a Mac`) or the keychain could not be listed; else empty.
- `identities`: every code-signing identity (a certificate with its private key) in the user's keychains, in the
  keychain's order, valid or not; empty off macOS. `sha1` is the certificate's SHA-1 and the only name an identity
  has in this contract. `teamId` and `teamName` are the certificate subject's OU and O, `name` its CN: a
  certificate's name can carry another team's e-mail address or a person's name, so the launcher leads with the
  team. `valid`: the keychain accepts it for code signing now. `expired`: `notAfter` has passed. `problem`: the
  keychain's reason for one it refuses (`CSSMERR_TP_CERT_EXPIRED`), else empty. Readers ignore fields they do not
  know and refuse a newer `format`.
- It only reads: `security find-identity -p codesigning` and `security find-certificate -a -Z -p`, matched by
  SHA-1. No private key is used, nothing is signed, nothing is written, and neither command prompts.

The launcher asks where it looks for its tools (at start, F5, after Settings' Apply, Settings > iOS > Refresh), off
the UI thread.

**Build > iOS** runs the build's invocation with `--outdir <iosDir>`, `<iosDir>` = `<base>/nxrs-ios/<outputName>`
beside the game's `<base>/nxrs/<outputName>`, then `--shaders-from` as for web, then `--target ios --sign <value>`
last. As for web, the native build is not touched and the library entry does not change. The run's lines,
`@progress` and `@result` are a build's; its log is `<iosDir>/<outputName>.build.log`. Success: exit 0 **and**
`<iosDir>/<outputName>.ipa` exists.

**`--sign <sha1>|none`** (with `--target ios`; the launcher always passes it):

- `none`: the unsigned `.ipa` (its executable ad-hoc signed to carry the entitlements, docs/47 P6), for a
  sideloading tool to sign.
- `<sha1>`: the identity's 40 hex digits in either case, never a name or a name's prefix. nxrs-build signs with
  exactly that identity. It fails (exit 1, `@result\terror\t<reason>`) when that identity is not a valid one in the
  keychain, or when anything else signing needs is missing (a provisioning profile for the team and the bundle
  id): it never falls back to another identity, and never to an unsigned build.
- Without `--sign` the build is unsigned, as before the option.
- `--sign <sha1>` with any other target (none, `web`, `ios-sim`) is refused before anything is built: exit code 2
  and one line naming the option and the target (`nxrs-build: error: --sign <sha1> without --target ios: …`). It
  was ignored there before 2026-12-12. `--sign none` goes with every target.

**What the launcher keeps** (`library.json`, a top-level key written only when something is set, as `psxrsBuild`):
`"iosSigning": {"identity": "<SHA-1>" | "none", "hidden": ["<SHA-1>", …]}`. No `identity`: nothing is chosen yet.
`hidden`: identities marked *Never use* (not offered, not asked about; the keychain keeps them).

**What the launcher does with it.** Nothing chosen: the first iOS build asks (one of the offered identities, or
unsigned), saves the answer and builds; it never takes the first identity. Unsigned or a valid identity: a box
says `Signing as <team name> (<team id>)` or `Unsigned`, with **Change signing…** (Settings > iOS) and **Build**.
A saved identity that expired, that the keychain refuses, or that is no longer there: the build does not start and
the message says which; no other identity is used. The same rule is checked again when the build starts.

Not in this version: installing on a device, a device list, re-signing a built `.ipa`, a signing choice per game,
`--target ios-sim` in the launcher, a headless `--build-ios`.

**What the engine writes for `--target ios`** (docs/47 P6, `src/cli/src/ios.rs`). Native apps accept
AArch32 and AArch64 SDK titles. AArch64 links the translated code directly into the executable
(`code_libraries: []`, no `a32.tsv`). The device and simulator use different fixed guest addresses;
the modules must fit in 256 MiB, and the application pool in 3328 MiB. A collision fails at startup.
See `docs/waves/IOS-A64.md` for device verification status. Folder and portable layouts remain AArch32.

```
<iosDir>/<outputName>.ipa             the zip of Payload/ (unsigned, or signed with --sign <sha1>)
<iosDir>/build.json                   what was built (below)
<iosDir>/<outputName>_build/          generated C and objects, kept for the next build
```

The `.ipa` is the deliverable and the **only** copy of the app a device build leaves: `Payload/<outputName>.app/`
(`<outputName>` the one executable, Info.plist, PkgInfo, the icon PNGs, legal/, `Frameworks/<module>.dylib` a 32-bit
title's code, `<outputName>_data/` with a32.tsv, exefs, romfs, shaders, control.nacp) is built in `<iosDir>/Payload/`
and removed once the `.ipa` is written and found whole (its length is the written length, a local header first, the
end-of-central-directory record last) and `build.json` is final (BUILD-CLEANUP2, 2026-12-17). Nothing reads
`Payload/`: the launcher looks for `<outputName>.ipa` only. To install or sign by hand, unzip the `.ipa`
(`unzip -q <name>.ipa -d <scratch>`; it holds the signed app when `--sign <sha1>` was used) and delete the scratch
folder afterwards. `NXRS_KEEP_PAYLOAD=1` keeps `Payload/` for debugging. A build that fails removes nothing of the
previous `.ipa`; a failed zip removes its own `<name>.ipa.part`. The build's result line (`Done: <path>`, `@result`) is
the `.ipa` for a device and the `.app` folder for `--target ios-sim`. The next build writes the app again, RomFS
included: with `Payload/` gone nothing of the data folder is reused, so a rebuild repeats the RomFS extraction (the
generated C and objects in `<outputName>_build/` are still reused).

`build.json`: `{"contract", "target": "ios"|"ios-sim", "triple", "minimum_ios", "bundle_id":
"com.nxrs.t<title id>", "name", "version", "app" (the path of the app on disk, or `Payload/<name>.app`, its path
inside the `.ipa`, when `"app_kept"` is false: the default for a device build), "app_kept", "executable", "data",
"code_libraries": ["Frameworks/…"],
"signature": "ad-hoc (no identity)" | {"identity", "teamId", "teamName", "profile"}, "entitlements", "ipa",
"ipa_bytes"}`. `--target ios-sim` writes `<base>/nxrs-ios-sim/<outputName>/<outputName>.app` (no `Payload`, no
`.ipa`) for `xcrun simctl install`; `--sign` with an identity is refused there. The profile `--sign <sha1>` needs is
looked for where Xcode keeps them (`~/Library/Developer/Xcode/UserData/Provisioning Profiles`,
`~/Library/MobileDevice/Provisioning Profiles`): of the identity's team, for the bundle id (an exact app id before
a wildcard), not expired, naming the certificate. `nxrs-build ios-probe --target ios|ios-sim [--outdir]` builds the
probe app (`com.nxrs.probe`) the same way, without a title.

**`--bundle-prefix <prefix>`** (with `--target ios` or `ios-sim`; added 2026-12-12, IOS-IPA; `ios::bundle_prefix`).
The app's bundle id is `<prefix>.t<title id, 16 hex digits, lower case>`; the prefix is `com.nxrs` unless this
option, or the environment's `NXRS_IOS_BUNDLE_PREFIX` when the option is absent, names another. A prefix is labels
of letters, digits and hyphens joined by dots, at most 100 characters; an empty one is the default; anything else is
a usage error before anything is built (exit code 2, `--bundle-prefix <prefix>: a bundle id's prefix is labels of
letters, digits and hyphens joined by dots (as com.nxrs)`). `build.json`'s `bundle_id` is the id that was written.
A signed build needs a provisioning profile that covers the resulting id (an exact app id, or the team's wildcard),
so a prefix the chosen identity has no profile for fails the build as a missing profile does. An installed app is
known to the device by its bundle id: the same title built under another prefix installs beside the first, with
its own `Documents` (saves, settings), not over it. The probe's id (`com.nxrs.probe`) does not follow the prefix.
The launcher does not pass the option yet (it builds under the default).

### iOS game folders (`--target ios --ios-layout folder`, docs/48; IOS-LAUNCHER, 2026-12-12)

The second form of an iOS build, for the mobile launcher (a separate app, `nxrs-mobile`, which holds no engine): a
folder that carries the game's data, its code as libraries, and **its own engine** as `code/engine.dylib`. The
original of the folder's layout, of `game.json` and of the entry is `docs/48-IOS-LAUNCHER-PLAN.md` §4; this section
is what the desktop launcher and any other host rely on. Two numbers version it, both now **1**: `format` (the
folder's layout and `game.json`'s meaning) and `interface` (the entry). A reader runs a folder only when it knows
both; additions an old reader can ignore (new optional keys, new trailing fields of the host structure, which
carries its own size) do not raise them.

**The invocation.** `build <source> … --target ios|ios-sim --ios-layout folder --sign <sha1> [--outdir <iosDir>]
[--shaders-from <native data>]`. `--ios-layout app` (the default) is the `.ipa` form above, unchanged.

- `--target ios` needs `--sign <sha1>`: a device loads a folder's code only when it is signed by the same team as
  the app that loads it; unsigned and ad-hoc libraries are refused there. `--sign none`, or no `--sign`, is refused
  before anything is built (exit code 2, one line naming the option). No provisioning profile is involved: each
  library is signed by itself and the team is read back.
- `--target ios-sim` signs ad-hoc; `game.json` then has `"signing": null`.
- Success: exit 0 **and** `<iosDir>/<outputName>.nxrsgame/game.json` exists. `<iosDir>/build.json` then has
  `"layout": "folder"`, `"folder"` and `"game_json"` (and no `app`, `ipa` keys). Both forms share
  `<iosDir>/<outputName>_build/`.

```
<iosDir>/<outputName>.nxrsgame/
  game.json           format, interface, title, titleId, version, name, platform (ios | ios-sim), arch (a32),
                      minimumOS, built, builder, entry, code[{path, bytes, sha256}] (after signing), data{path,
                      bytes, files}, signing{teamId, teamName, notAfter} | null, update, dlc["<title id> <version>"],
                      artwork{cover, background}
  cover.jpg           the title's own icon, when it has one
  background.jpg      optional; a launcher may add it (it is not in checksums.sha256 unless written before it)
  code/               engine.dylib (exports nxrs_mobile_interface, nxrs_mobile_start, nxrs_mobile_stop and nothing
                      else), a 32-bit title's module libraries, and their table a32.tsv
  data/               what <outputName>_data holds in every other build
  legal/              the notices an iOS build carries
  checksums.sha256    optional: one `shasum -a 256` line per file of the folder but itself (`<64 hex>  ./<path>`),
                      sorted by path, taken last. `shasum -a 256 -c checksums.sha256` in the folder verifies a
                      copy; the mobile launcher's "Verify game files" reads it. A reader that does not know it
                      ignores it
```

Files whose names begin with `.` are no part of a folder (a Mac writes `._*` and `.DS_Store` on exFAT); the builder
removes them and no reader counts them. Nothing in a folder is ever written by the app that plays it.

**`nxrs-build ios-resign <folder> --sign <sha1>`**: signs a device folder's code libraries again (a renewed
certificate) without rebuilding. `game.json`'s `code` hashes and `signing` are rewritten, the lines of
`checksums.sha256` for the files that changed are rewritten when the folder has that list, and everything else is
kept. Prints `signed <path>` per library, then the `game.json` path; exit 0. Refused with exit 1 and one sentence:
a simulator folder, a folder of another format, an identity the keychain does not have or that is not valid.

**`nxrs-build ios-probe --target ios|ios-sim --ios-layout folder [--sign <sha1>]`** writes
`<outdir>/nxrs-probe.nxrsgame`: an engine library with no game in it (its test picture) and an empty `data/`.

**`nxrs-build ios-host --target ios|ios-sim [--outdir] [--sign <sha1>]`** writes the reference host
(`com.nxrs.host`; `NxrsHost.app`, and for a device `nxrs-host.ipa`, unsigned without `--sign`): one Objective-C
file (`src/front/adapter/ios_host.m`) that links nothing of the engine. It runs the folder named by `-folder <path>`
on its command line, else by the first line of `Documents/host.txt` (further lines, and `-env "A=1;B=2"`, are
switches); reads the folder's code into `tmp/code/<title id>/` (or `Documents/Games/` with `-code documents`),
checking each file's size and SHA-256; loads `engine.dylib`; calls the entry; and writes each step to
`Documents/host.log`. It is the proof of this section that does not depend on the mobile launcher. A device host
(and `ios-probe`) leaves only the `.ipa` (printed as the written path): `Payload/` and the compile scratch are
removed after the `.ipa` is whole, as for a title (`NXRS_KEEP_PAYLOAD=1` keeps them).

**The entry** (`src/front/adapter/nxrs_mobile.h`, the original; a host keeps a copy). A host loads
`code/engine.dylib` from its own storage, checks that `nxrs_mobile_interface()` is the folder's `interface`, fills
`nxrs_mobile_host` (its own size, the interface it compiled, a `UIView` in a window, the folder's `data/`, where the
code was brought to, the per-user root under which the save is `games/<program id>/save`, the settings file, the
log file, a cache folder, a folder for what a desktop build writes beside the game, `KEY=VALUE` switches, and
`ended`) and calls `nxrs_mobile_start` once, on the main thread. The engine puts its own views in the view, runs
on its own threads, and calls `ended` once when the game is over; after that the host ends the process: an engine
is started once in a process's life and is never unloaded. A refusal is a non-zero return with the reason in the
log file: 1 the structure is shorter than interface 1's, 2 another interface, 3 started twice, 4 a field missing,
5 not the main thread, 6 the engine could not start.

**What a host may write for a game**: two keys of its settings file before a start, `[Display] docked` and
`[Controls] button_layout` (replace the key's line, else insert after its section, else append the section; every
other byte kept; the engine completes a missing file). Everything else a game can be told goes through the
switches. The save folder is copied whole, never looked into.

**The desktop launcher** (Build > iOS, Settings > iOS; N4). Build > iOS asks which form, **Game folder (for nxrs
mobile)** or **App (.ipa)**, and remembers the answer (`library.json`, in the `"iosSigning"` object: `"form":
"folder" | "app"`; absent: asked; Settings > iOS > Build as changes it). The folder form needs an identity: with
**Don't sign** chosen it is refused with the reason before anything runs. After a folder build the launcher copies
`<outputName>.nxrsgame` to the **Games drive** folder of Settings > iOS (`"gamesDir"` in the same object; unset:
nothing is copied, and the folder stays in `<iosDir>`), under a `.part` name renamed when complete, with the
entry's background as `background.jpg`, leaving no dot files; a drive that cannot be reached leaves the built
folder where it is and says so. **Sign again** (Settings > iOS) runs `ios-resign` with the chosen identity on
every `*.nxrsgame` of the Games drive folder, and stops at the first one the engine refuses, with what it said.

### Standalone export (`--target ios --ios-layout portable`, docs/48A)

CLI only. `nxrs-build build <source> -o <name> --target ios --ios-layout portable
[--outdir <dir>] [--update <package>] [--portable-dlc <package>]… [--shaders-from <native data>]`.
The default destination is `<input folder>/nxrs-ios-portable/<name>`. Use a fresh destination:
an existing `<name>.nxrsgame` is refused. Only A32 Switch titles with a stable ID are supported.
No compiler, Apple SDK, identity, provisioning or engine archive is needed. Omit `--sign` or use
`--sign none`. Other targets, an identity, `--no-build`, `--interp-only` and `--bundle-prefix`
are usage errors (exit 2). The native forms and `ios-probe` keep their original rules.

Exit 0: `@result` with `--machine` names `<dir>/<name>.nxrsgame`; `<dir>/build.json` records
`contract`, `target`, `layout: "portable"`, `folder`, `game_json`, `name` and `version`.
Inside the game folder:

- `game.json`: format-1 title, data and artwork metadata with `format: 2`, `interface: 2`,
  `platform: "ios"`, `arch: "a32"`, `programVersion: 1`, `entry: "program/a32.tsv"` and
  `requiredFeatures: ["a32-nso"]`. No `code` or `signing`. `update` identifies an applied
  update or is null. `dlc` lists installed add-ons, including embedded ones.
- `program/a32.tsv`: UTF-8, one `<basename><TAB>0x<guest base in hex><LF>` per native-layout
  module. Read the original NSO at `data/exefs/<basename>`. No library column or `code/`.
- `data/`: ExeFS, RomFS, control data, prepared shaders and DLC. `cover.jpg` when available,
  and `legal/` as for format 1.
- `checksums.sha256`: mandatory nonempty SHA-256 list, sorted by relative path, one
  `<64 hex>  ./<path>` line per file except itself. Verify from inside with
  `shasum -a 256 -c checksums.sha256`. A format-1 host cannot launch this folder.

### Release layout (`scripts/package-release.py --nxrs-engine <engine checkout>`)

```
nxrs.exe                         the launcher
nxrs-engine\nxrs-build.exe, engine.json
nxrs-engine\nxfront.lib, nxrt.lib                       MSVC engine (used when Visual Studio + a clang are installed)
nxrs-engine\gnu\libnxfront.a, libnxrt.a, libwindows.0.52.0.a   gnullvm engine
toolchain\llvm-mingw\                                   x86_64 part of llvm-mingw (no Visual Studio needed)
vcruntime140.dll, vcruntime140_1.dll, msvcp140.dll      beside nxrs.exe, nxrs-build.exe and tools\dmsh_xlate.exe
legal\licenses\nxrs-engine\                             the engine's LICENSES\
```

nxrs-build chooses MSVC only when Visual Studio, a clang and `nxfront.lib` are all there (`cc::use_gnu`), else the
bundled llvm-mingw with `gnu\`: a release may ship only the gnullvm set. `.github/workflows/release.yml` builds both
(`scripts/build/build.ps1`), so the zip builds games with nothing installed.

Linux (`nxrs-linux-x64.tar.gz`): `nxrs`, `nxrs-engine/` (`libnxfront.a` with opus, libvpx, dav1d and FFmpeg's H.264 /
AAC decoders inside, `NXRS_CODECS`), and `toolchain/clang/` (LLVM's clang and lld, a glibc sysroot; nxrs-build's
`../toolchain/clang/bin/clang`), all from `scripts/build/linux-deps.sh`. A game links only ALSA and the C library
of the system.

### Not done

Nothing of v2 (2026-11-20). Done since: the launcher runs `doctor` (Settings > Engine, `nxrs --nxrs-doctor`; launcher
2d3ea0d); releases bundle `nxrs-engine/` for Windows and Linux by default (b3cd6a5); nxrs games are Vulkan-only
(b3cd6a5). An arm64 Linux engine bundle is built by the engine's CI (`nxrs-engine-linux-arm64`); the launcher has no
arm64 release.
