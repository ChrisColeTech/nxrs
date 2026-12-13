# 48 — The nxrs mobile launcher (iPad and iPhone): findings, the decision to make, and the plan (2026-12-12)

> **Superseded for new work:** [Standalone player and games on USB](48A-STANDALONE-PLAYER.md).
> This document records the original investigation and format-1 contract. Temporary code copies
> and an engine in every game folder do not meet the owner's requirement.

Wave IOS-LAUNCHER, branch `IOS-LAUNCHER`, base `afefd19` (IOS-IPA). **Plan only: this document changes no
source.** It is the nxrs side's record and holds the contract between the two repositories (§4).

**§1 is a gate for the whole launcher.** Owner, 2026-12-12: "if we cant figure out how to read games from the
drive, im not sure it makes sense to create the launcher. you might as well force users to use the native
apps". So: §1 answers whether a game can run from the drive, §1.4 gives the no-launcher path the same weight
as the launcher, and §9 is the decision table. **Sections 3 to 6's launcher parts are a sized design, to be
executed (and its screens detailed further) only if the owner chooses a launcher variant after the gate.**
Nothing here is accepted until he has chosen.

**The gate's state today: UNDECIDED on paper, NO in expectation.** Game *data* runs from the drive (measured).
Game *code* does not, on the owner's exFAT drive (measured), and no rule or document found suggests another
route; three probes (X1 to X3, §7) close the last openings, of which only X1 (an APFS-formatted drive) has any
chance. If X1 fails the answer is: **no, native code cannot be run from external storage on iPadOS.**

Owner's words this plan answers: "we need a swiftui app that looks like the desktop launcher without the engine
functionality"; "we need to figure out how to make our new nxrs mobile launcher run the games from the flash
drive"; "the swift ui launcher will be in a separate repo to keep this one 100% rust"; "i dont think we have any
engine compatibility rules"; and, on copying game code to the iPad, "that defeats the purpose of external
storage", "youre creating a glorified file copier which is not what i asked for".

Marks used on every claim about iOS: **measured** (on the owner's iPad today, or on this Mac / its simulator
today, said which), **documented** (Apple's or a library's text or source, cited), **assumed** (needs the device
probe named beside it). Words: *drive* = the owner's 522 GB exFAT USB-C flash drive; *container* = the app's
own storage on the iPad; *code libraries* = a title's compiled code (`main.dylib`, `sdk.dylib`) and the engine;
*data* = everything else of a game (RomFS, shaders, exefs: 2.7 GB for NSMBU).

**To be copied into the new repository as its own plan once it exists (path A only):** §1.3 and §1.6 (the choice made), §4 (the
contract, as a copy that names this file as the original), §5 (the app), the M packages of §6, §7's probes
P1 to P8, and the M rows of §8. Sections 2, 3 and the N packages stay here.

Contents: 1 the gate: running from the drive, and the paths with and without a launcher · 2 the desktop
launcher as it is · 3 the launcher's architecture · 4 the contract between the repositories · 5 the SwiftUI app ·
6 work packages (launcher, and the no-launcher path) · 7 device probes · 8 risks and questions · 9 the decision
table · Appendix: checks run for this plan.

---

## 1. The gate: can a game run from the drive with nothing written to the iPad?

### 1.1 The answer

**A game's data can stay on the drive and be read from there; its code cannot be run from there, by any route
found: iPadOS runs native code only from the app itself or from the app's own storage.** Of NSMBU's 3.1 GB,
2.7 GB (87%) never leaves the drive; about 389 MB of code has to pass through the iPad to run. Whether those
389 MB are kept or thrown away after each session is a choice (§1.3), and so is not doing this at all (§1.4).

What "pass through" means physically: to run code the system maps a file's pages into memory. Even if iPadOS
allowed mapping from the drive, every code page would still be read off the drive at each start (measured on
this drive: 24 MB/s when read by page fault, 54 MB/s when read in order). So "running from the drive" and
"reading the code into the iPad at each start and discarding it afterwards" cost the same wait; the second is
the one iPadOS permits.

### 1.2 Every route looked at

| # | Route | State | Evidence |
|---|---|---|---|
| R1 | `dlopen` of a signed library on the exFAT drive (picked folder, security-scoped access) | **Dead: measured** | The owner's iPad, today: `file system sandbox blocked mmap()` (`…/scratchpad/lp/result2.txt`). The same library copied into the app's `Documents` loaded (`result.txt`). The refusal is the sandbox's, before any signature is looked at |
| R2 | The same on an **APFS** (or HFS+) formatted external drive | **Not settled: assumed dead; probe X1** | The exFAT volume is served by a user-space file system (`lifs`, mounted under `…/LiveFiles/com.apple.filesystems.userfsd/`, measured). Whether an APFS volume is mounted by the kernel elsewhere is not known here. The refusal text names the sandbox, not the file system, and the access a picked folder grants is for reading and writing; nothing documented says it ever includes mapping code. Expectation: the same refusal. Cheap to settle, so it is probed, not argued |
| R3 | Mapping the file on the drive executable directly (`mmap` with `PROT_EXEC`), or through a symbolic link placed in the container | **Assumed dead; probe X2** | The same sandbox check as R1 (the loader's own `mmap` is what was blocked); a link is resolved to the real path first. Two lines in the test app settle it |
| R4 | Reading the file into memory and making that memory executable | **Dead: documented; probe X3 confirms** | iOS enforces code signing on every executable page: pages must come from a signed file the system has validated, or from a `MAP_JIT` region, which needs the `dynamic-codesigning` entitlement. That entitlement is not one a developer team can have (it is Apple's own, and since iOS 17.4 browser engines in the EU under a separate agreement). nxnative states the same rule from its own work: "iOS does not allow code loaded at run time to execute" (`dm/host/loader.c:820-824`), "W^X: no writable-executable memory at all on iOS; `MAP_JIT` … Mac-only" (`dm/host/hle_jit.c:242-246`). `com.apple.security.cs.allow-jit` is a macOS entitlement |
| R5 | The same with a debugger attached (a development build has `get-task-allow`; a debugged process is exempt from the page check: what "JIT enablers" use) | **Dead as a product: general knowledge; probe X3 shows it** | It needs a debugger attached at every start: the Mac with Xcode, or a third-party tool on the device that poses as one through a loopback connection (such tools exist for iPadOS 18 and have broken with system updates). Then it needs a loader of our own that places a library's code in memory by hand, because `dlopen` from the drive is still stopped by R1's sandbox check. And it still reads all 389 MB off the drive at every start. The owner's goal is no Mac per game; this needs a helper per launch, to save nothing |
| R5b | A network share (SMB) or another file provider instead of USB | **Assumed dead; covered by X1's reading** | The Files app reaches these through the same user-space mechanism and hands the app the same read/write access; nothing suggests code may be mapped from them. Not probed separately: if X1 (a kernel file system on a local disk) is refused, a remote one will be |
| R6 | Entitlements a paid team can have | **Dead: documented** | Increased memory limit, extended virtual addressing, and the usual capabilities: none concerns where code may be loaded from. Loading from the container needs none (measured) |
| R7 | On-demand resources, Background Assets, a File Provider | **Dead: documented** | All deliver files into storage on the device (and on-demand resources exclude executable code by Apple's rule); a File Provider hands the app the same read/write access as R1. None is a way to map code from elsewhere |
| R8 | Installing apps on external storage | **Dead** | iPadOS has no such feature (macOS has one for large App Store apps) |
| R9 | Not native code: the engine's web build (`game.wasm`) in a web view, which has its own compiler | **Dead: measured elsewhere in this repository** | docs/35: needs memory64, WebGPU and cross-origin isolation; the desktop page holds about 9.4 GB of shared memory (W8b) and game code costs about 1.9 times native CPU time (W8d). A 4 GB iPad whose native build runs at about 38 frames a second (docs/waves/IOS-IPA.md §8d) has neither the memory nor the speed. It would also read the whole module off the drive at each start |
| R10 | Not native code: an interpreter for the game's original ARM code (which is data, and could stay on the drive) | **Dead** | nxrs has no whole-title interpreter (docs/DECISIONS.md §2), and one would be many times slower than code that is already below full speed on this iPad |

Nothing else was found. The picture that fits both measurements (a library in `Documents` loads; the same
library on the drive is refused by "the file system sandbox") is that an app's sandbox lets code be mapped
only from the app and its own container, and that picking a folder grants reading and writing there and
nothing more. If that is the rule, the file system on the drive does not matter and X1 will fail too.

**Outcome of the gate:**

| | |
|---|---|
| **GO** (a route exists) | Only if X1 loads the library from an APFS or HFS+ stick. The route would then be: the drive reformatted (not readable on Windows any more), code loaded in place by the launcher (§3.5) |
| **UNDECIDED** (today) | Decided by X1; X2 and X3 are run with it to close R3 and R4 by measurement. One session with the existing test app (`…/scratchpad/lp`) and a spare stick |
| **NO** (expected) | X1 refused as exFAT was. Then no launcher and no app can run native code from the drive, and the question becomes which of §1.3 and §1.4 is worth having; §9 lays them side by side |

**The probes X1 to X3 are written in §7 so the lead can run them before the owner decides.** They use the
existing test app, not the product.

### 1.3 If code must pass through the iPad: the smallest form

For NSMBU as built today: `main.dylib` 227 MB, `sdk.dylib` 95 MB, the engine as a library 66.5 MB (linked for
this plan, Appendix): **389 MB**, read at the measured 54 MB/s: **about 7 seconds**.

| | Read at every start, kept nowhere ("Load from drive") | Kept after the first start ("Keep code on iPad") |
|---|---|---|
| What the owner does | Plug in the drive, open nxrs, tap Play | The same |
| What he waits for | "Loading New Super Mario Bros. U Deluxe" with a bar, about 7 s, every start; then the game's own start | About 7 s the first time; afterwards no wait: the launcher compares the drive's `game.json` (a few KB) with its record of what it holds and starts at once |
| What is on the iPad while playing | 389 MB in the app's temporary folder | 389 MB in the app's storage |
| What is on the iPad afterwards | Nothing of the game's code: removed when the game ends, or at the next start of nxrs if the game or the system ended the app abruptly | 389 MB per game played, until removed (one tap per game, or "Remove all") |
| The drive is needed | Always | Always (the data is there) |
| iPad storage needed | 389 MB free while playing | 389 MB per kept game |

Either way the save (a few MB) is on the iPad by default: §4.5 says why (17.6 MB/s writes, and a drive pulled
during a save) and how it is copied to the drive.

Can the 389 MB shrink?

- *Compression on the drive* does not reduce what lands on the iPad. It would shorten the read (code usually
  compresses to a third; about 3 s instead of 7, estimated, not measured). Not planned: it helps only the
  "Load from drive" mode and can be added without changing the format's meaning (a `compression` field).
- *Stripping symbols:* how much of the 227 MB is symbol tables was not measured (the build's files were not
  found by search from here and are not this wave's to touch). Package N2 measures it (`size -m`) and strips
  what the loader does not need; the module tables the engine reads (`recomp_abi`, `recomp_entries`, …) stay.
- *Sharing `sdk.dylib` across titles:* no. It is the SDK code linked into each game, translated at that game's
  addresses; two titles share it only if they shipped the identical SDK build.
- *Sharing the engine across titles:* possible (it is the same 66.5 MB for every 32-bit title of one
  nxrs-build) but it would make games depend on an engine they did not ship with; §3.3 keeps the engine in the
  game folder for that reason.
- *Reading only the pages a session needs:* no: a library is loaded as a file.

### 1.4 The paths, with and without a launcher

Letters are used in §9's table. **A** is the launcher of §1.3 (data on the drive, code read in); **B** a
launcher that stores games on the iPad; **C**, **C+** and **D** have no launcher: a game is an app, as today.

**D. No launcher: a small app per game, its data on the drive.** This is the no-launcher path that still uses
the drive, and it rests on what was measured: an app reads data from the drive well; it only cannot run code
from it.
1. On the Mac, in the desktop launcher: Build > iOS. The build is split: the app holds the code (engine 67 MB
   and module libraries 322 MB for NSMBU: about 390 MB instead of 3.2 GB), the data (2.7 GB) is written to the
   drive as `<name>.nxrsdata/`.
2. Still on the Mac: **Install on iPad**, one click, the iPad on the cable or on the same Wi-Fi (Apple's
   `devicectl`, which Xcode installs; its `device install app` is documented in its own help, read today).
   **Install all** does every built game in one go. Wait: 390 MB per game; the time is not measured (probe D1).
3. On the iPad: the game is an icon on the home screen. First start with the drive plugged in: the game asks
   once for its folder on the drive (the system's picker; each app must ask for itself, because each app has
   its own permissions); after that it starts directly, with no loading wait for code.
4. Without the drive the game shows "Connect the drive that holds <title>" and waits.
5. Once a year (profile renewal): **Install all** again; saves stay (same app id).
6. Saves: on the iPad, in each app; the desktop launcher fetches and sends them over the same connection
   (`devicectl device copy from / to`, domain `appDataContainer`: in its help, read today).

Gives: the drive holds 87% of every game; no launcher to build or keep; the home screen is the library; no
wait for code at a start; all of it is Rust and the shims nxrs already has. Costs: about 390 MB per game stay
on the iPad for as long as the game is installed (the same megabytes A reads in, but permanent); the Mac is
needed once per game (a click, not a cable ritual, if Wi-Fi install proves usable); one folder question per
game; every game app is reinstalled yearly (one click for all).

What D needs:
- *`nxrs-build`*: `--ios-data drive` on `build --target ios`: the app without `<name>_data` except what the
  start needs before the drive is found (`control.nacp`, the icon, `a32.tsv`); `<name>.nxrsdata/` beside it
  with a `data.json` (`format`, title id, name, version, a build stamp) so an app recognises its own data and
  refuses another build's; `build.json` names both. `ios-devices` (lists paired devices as JSON) and
  `ios-install <app> --device <id>` around `devicectl`, with progress lines; `ios-save get|put`.
- *The engine*: today the data folder is fixed before anything starts (`STUB_C` sets `NXRS_DATA` to the
  bundle's folder; `front::setup` reads it). With external data the app must first find the folder: resolve
  its saved bookmark, start access, check `data.json`; when there is no bookmark or it fails, show the folder
  picker and the "connect the drive" message in the game's own window before the boot (the boot already waits
  for the window on Apple systems: `nxfront32_main`'s worker). That needs the UIKit alert and picker the iOS
  target still lacks (`desk_ios.rs` answers "no dialog" today), added to `adapter/ios_app.m`, and the data
  path made late-bound in `src/front/src/lib.rs`. The file layer itself needs nothing: it opens paths, and
  paths on the drive were measured to work with plain `open`, `read` and `mmap`. What to watch is
  measured-but-different speed (1.5 ms a random read against the internal storage's microseconds) and a
  drive pulled in mid-game (probe P6 applies as it does to A).
- *The desktop launcher*: Build > iOS gains "data on a drive" with the drive's folder, Install on iPad,
  Install all, the device picker, Fetch save / Send save.

**C+. No launcher, no drive: today's apps made easy.** C with only the last bullet's install and save
buttons. Every game is whole on the iPad.

**B. A launcher that stores games on the iPad; the drive carries them over and keeps backups.**
1. On the Mac: build the game; it is written to the drive.
2. On the iPad: plug in the drive, open nxrs, tap the game, tap "Copy to iPad". Wait: 3.1 GB at 54 MB/s, about
   1 minute for NSMBU; a 16 GB game about 5 minutes.
3. Unplug the drive. Play any time without it. Starts have no wait.
4. To make room: "Remove from iPad"; the game stays on the drive.
Gives: no drive hanging off the iPad while playing, no risk from a pulled drive, the fastest loading. Costs:
the iPad's storage holds every game being played (the reason the owner bought the drive).

**C. One app per game, as today (the `.ipa` path of docs/47).**
1. On the Mac: build and sign each game's `.ipa` (2.47 GB for NSMBU).
2. Attach the iPad to the Mac and install each one (minutes per game; the time was not recorded).
3. Play from the home screen. Every game is entirely on the iPad. Reinstall every game when the development
   profile is renewed (a year).
Gives: what exists now; the home screen is the library. Costs: the Mac for every game, all storage on the
iPad, no use for the drive, no launcher.

**A. A launcher; data on the drive, code read in (§1.3).** The only path in which a new game needs no step on
the Mac beyond building it onto the drive, and the only one that can leave nothing of a game on the iPad.

### 1.5 What separates A from D, plainly

Both keep the data on the drive. Both put the same 389 MB of code through the iPad, because nothing else is
possible (§1.2). The differences:

| | A (launcher) | D (small app per game) |
|---|---|---|
| New game reaches the iPad | by the drive alone | by an install from the Mac (one click) |
| Code on the iPad | none kept by default (7 s at each start), or kept by choice | kept while installed |
| Folder permission | asked once | asked once per game |
| Yearly renewal | one app reinstalled; games signed again on the Mac only if iPadOS then refuses them | every game reinstalled (one click for all) |
| Where games are listed | the launcher's library, in the desktop's look | the home screen |
| To build | a Swift app in a new repository (about 18 days) and a new way for the engine to start inside it (about 12 days in nxrs), unproven on a device | about 11 days in nxrs, on ground the per-game app already stands on |
| Risk | the launcher's memory in the game's process on a 4 GB iPad (P4, P5); a start path the engine has never run | small: the app is today's app with its data elsewhere |

### 1.6 Recommendation

**If X1 is refused (expected): build D first.** It gives the owner the drive holding the games for about a
third of the work, with no new architecture, and everything it builds (the data folder on the drive, finding
the drive, install and saves from the desktop launcher) is also what a launcher would need or what makes the
apps pleasant without one. A is then a later choice made with D in hand: its only gains over D are "no Mac
step per game" and "nothing kept on the iPad", and the owner can judge whether those are worth a second
repository once he has played from the drive.

**If X1 succeeds: A**, since then code really runs from the drive and only a launcher can use that.

If the owner wants the launcher regardless: A with "Load from drive" as the default and "Keep code on iPad"
as a setting, as planned in §3 to §6. B is offered inside A as a per-game "Copy to iPad" and is not
recommended alone (it gives up the drive). C needs nothing; C+ is contained in D.

Sections 3 to 5 plan A. §6 has the packages for A and for D. **If the owner chooses D, C+ or C, the new
repository is not created and §3 to §5 are kept as the record of a design not taken.**

---

## 2. The desktop launcher as it is

Sources read: `src/launcher/PLAN.md` (the parity specification, §1 feature rows D-, G-, E-, B-, P-, L-, U-, S-,
I-, W-, X-), `src/launcher/src` (layers `constants` → `model` → `services` → `flows` → `ui`),
`docs/LAUNCHER_CONTRACT.md`, and the pictures below (looked at).

### 2.1 Screens (the look the mobile app must have)

| Screen | Picture | What is in it |
|---|---|---|
| Main window | `docs/images/launch-about/main-wide.png`, `main-narrow.png`, `docs/images/readme/library.png` | Top row 36 pt: the accent app glyph, the menus File / Game / Keys / View / Help, the wordmark NXRS centred (mono bold 12, letter spacing 1.2). Commands strip 67 pt: **Add game** (folder-plus icon over its label, with a drop-down arrow) at the left, **Search & Filter** (magnifier over its label) at the right. The gallery: cards on a canvas showing the selected game's artwork dimmed (opacity 0.32 dark, 0.20 light) with a top-to-bottom fade. Build output panel (not for mobile). Status bar 28 pt: "19 games", the selection line "title · status · format · vX · renderer", the engine badge ("Engine ready" / "Setup needed"), a Settings button with a gear |
| A card | the same pictures; `docs/images/popovers/filters.png` for the empty-art form | Width 130 to 240 pt (default 180), height `width × 0.64 + 78`. The cover cropped to fill, corners 5; the title in semibold white over the cover's dark lower edge, bottom left, up to two lines; a 2 pt accent outline when selected; a round badge top right (a pencil-like tool for "needs build", `!` for a problem). Under the cover a row of two raised buttons 30 pt high: the primary (icon and word: ▶ Play in the accent, or Build dimmed, Stop, Cancel build) and a square one with a sliders icon (Properties). Without art: a gamepad outline and "Add artwork" |
| Search & Filter | `docs/images/popovers/filters.png` | A panel under its button, 362 pt wide, header with the title and a boxed ✕: Search field ("Type a game title…"), Status, Source, Sort by (drop-downs), Library view (Gallery / List, two segments), Card size (slider), "3 of 3 games shown", Clear filters |
| Properties | `docs/images/dialogs/props-0.png` … `props-5.png` | A child window "<title> — Properties" with the boxed ✕; a rail on the left (icon and word per page, the chosen one in the accent with a 3 pt accent bar and a tinted row): General, Build, Runtime, Artwork, DLC, Updates. Pages are Groups: a tile with the page's icon, a heading, an info mark; Rows of label (with info mark) and field. One filled accent button, **Apply**, bottom right |
| Settings | `docs/images/dialogs/settings-0.png` … `settings-5.png`, `settings-5-expired.png` | The same scaffold, "nxrs — Settings": Engine, Build defaults, Controller, Appearance, Play, and iOS (on a Mac whose engine builds for iOS) |
| Questions and messages | `docs/images/dialogs/play.png`, `build.png`, `build-ios.png`, `build-ios-ask.png`, `remove-built.png`, `remove-unbuilt.png`, `close-build.png`, `error-add.png`, `error-import.png`, `error-library.png`, `about.png` | A small child window: header and ✕, a tile with `?` or `!`, a heading, a line or two, a tick box where there is one, and the verb as the button (Remove filled; Native / Web equal) |
| DLC, Updates windows | `docs/images/dialogs/dlc.png`, `updates.png` | Lists with Add and Remove (not for mobile) |
| Engine badge popup | `docs/images/popovers/tool.png` | The problem text, health text, Open Settings |

Colours (`src/launcher/src/constants/theme.rs`, exact): canvas `#111312` / `#e8ebe9` (dark / light), surface
`#1c1f1d` / `#f5f6f5`, raised `#292e2b` / `#ffffff`, field `#151916` / `#ffffff`, text `#f1f5f2` / `#202622`,
muted `#b5c0b8` / `#505e54`, border `#49594e` / `#a2aea5`, hover `#354138` / `#e0e7e2`, text on the accent
`#10180b` / `#ffffff`; accents lime `#b5f36b` / `#38711b` (default), mint `#78e4ba` / `#006b50`, violet
`#c6adff` / `#6741c0`, rose `#ff9cbd` / `#ab2456`, cyan `#77dbf2` / `#006b88`; selection tint = surface blended
13% (dark) or 10% (light) toward the accent; error text `#ff7a7a`, problem badge `#e06c60`. Sizes
(`constants/layout.rs`): body 13, small 11, buttons radius 5 with a 1 pt border. The grammar (`AGENTS.md`):
ghost buttons by default, one filled primary per surface, last; one boxed icon button for every close;
explanations behind info marks; no control that does nothing.

### 2.2 Data

- `library.json` (PLAN.md D-01 to D-07): schema 1. Top level: `outputRoot`, `keysPath`, `nxrsBuild`, `jobs`,
  `viewMode`, `coverWidth` (130..240), `showBackground`, `colorMode` (dark / light), `accentColor`,
  `buttonLayout`, `pauseOnFocusLoss`, `muteOnFocusLoss`, `docked`, `askUser`, window placement, `iosSigning`.
  Per game (`model/game.rs`): `id`, `title`, `source`, `buildDir`, `outputName`, `cover`, `background`,
  `renderer`, `engine`, `buttonLayout`, `screenMode`, `workers`, `optimization`, `builtSource`, `updates[]`,
  `dlc[]`, `updateChoice`, `builtUpdate`, `buildIncomplete`, `lastPlayed`, `lastBuilt`, `hintsBuilt`,
  `savesOffered`, `webBuild`, `titleId`, and unknown keys kept.
- Per-game settings file `<name>.ini` (docs/settings.md), written by the engine complete with comments at
  every start; the launcher writes single keys into it keeping every other line (I-01): `[Graphics] renderer`,
  `[Controls] button_layout`, `pause_on_focus_loss`, `mute_on_focus_loss`, `ask_user`, `[Display] docked`.
- Saves: on Windows and Linux `<name>_data/save`; on macOS `~/Library/Application Support/nxrs/games/<program
  id>/save` (`src/os/src/savehome.rs`); on iOS today `Documents/games/<program id>/save` (the same rule with
  `NXRS_DATA_DIR` = `Documents`). Remove from library keeps a build's saves in `<data folder>/saves/<title id>`.
- Artwork: local picture files only, nothing fetched; the cover defaults to the title's own icon
  (`icon_AmericanEnglish.dat`, a JPEG) copied into the launcher's artwork folder.

### 2.3 Every function, for mobile

"No (build)" = it is building, the toolchain or the engine tool: the Mac's work. "No (desktop)" = it has no
meaning on iPadOS.

| Desktop function (PLAN.md row) | Mobile | Reason / what it becomes |
|---|---|---|
| Library file, load, atomic save, refusal to overwrite an unreadable file (D-01, D-03, D-07) | **Yes, own file** | The app's own `library.json` in its container (§5.3); the desktop file is not read: it names Mac paths |
| Legacy migrations, Qt backup (D-02, D-06, G-08) | No (desktop) | Nothing to migrate |
| Add game from a package or folder, source checks, output names (G-01, G-02, W-03, X-01 Add) | **Changed** | "Add game" becomes choosing the drive folder; games are the game folders found there (§4.2). No packages, no keys |
| Import a native build, discover builds (D-08, D-09, G-06, W-14) | **Changed** | The scan of the chosen folder is the discovery |
| Format labels, display version (G-03, G-04) | **Yes** | From `game.json`: "iOS game folder · 32-bit", the version |
| Has-a-build rule, update pending, rebuild for full speed (G-05, G-10, P-06) | **Changed** | Status comes from the folder's validation and where its parts are (§5.2 statuses) |
| Engine lookup, contract, doctor, health, badge (E-01 to E-13) | No (build) | There is no engine tool on the device. The badge's place in the status bar shows the drive: "Drive connected" / "Drive not connected" |
| .NET, Python (E-04, E-05, E-07) | No (build) | |
| Build, progress, log, cancel, close-during-build (B-01 to B-09, W-13 build output panel, Ctrl+B) | No (build) | The primary button never says Build. The panel's place is not used |
| Play guards and start (P-01, P-04) | **Changed** | Play loads the code libraries and starts the game's engine in the app's own process (§3) |
| DLC check before Play (P-02) | No (build) | DLC is installed into the data on the Mac before the folder is written |
| Running detection, Stop (P-05, P-07) | No (desktop) | The game is the app itself; it ends from its own gear menu (Quit) |
| Enter / double-click (P-08) | **Yes** | Tap a card: select; tap its primary button, or controller A: the primary action |
| DLC window and page (L-01 to L-06) | No (build) | Shown read-only on the game page ("DLC: 2 packages") from `game.json` |
| Updates window and page, probe (U-01 to U-06) | No (build) | The built version is shown; choosing an update is a rebuild on the Mac |
| Save copy between engines (S-01, P-03) | No | One engine |
| Settings file keys (I-01 to I-04) | **Yes, fewer** | `docked` (Screen mode) and `button_layout`, default and per game, written with the same keep-every-line rule. Not `pause_on_focus_loss` / `mute_on_focus_loss`: on iOS a game not in front is always held and silent (IOS-IPA §8i). Not `ask_user`: iOS has no dialog for it yet (`desk_ios.rs`), and a control that does nothing is not shown |
| Title bar, menus (W-01, W-02, W-15 shortcuts, W-16, W-17) | **Changed** | The top row keeps the glyph and wordmark; the menus' entries that survive live in the two command buttons, the card's buttons, a long-press menu and Settings |
| Commands strip (W-03) | **Yes** | Add games (menu: Choose drive folder…, Scan again), Search & Filter |
| Gallery, cards, statuses, badge (W-04, W-06) | **Yes** | §5.2 |
| List view (W-05) | **Yes** | Columns Name, Status, Version, Last played, Location; on iPhone a plain list of rows |
| Context menu on a game (W-07) | **Changed** | Long-press: Play, Properties, Copy to iPad / Remove from iPad, Show log, Remove from library… |
| Selection and its line (W-08), background canvas (W-09), empty states (W-10) | **Yes** | The same; the empty state explains choosing the drive folder |
| Search & Filter (W-11) | **Yes** | Status (All / Ready / Drive not connected / Cannot run), Location (All / On the drive / On this iPad), Sort (Name, Last played, Status), Gallery / List, Card size |
| Status bar (W-12) | **Yes** | Game count, selection line, drive badge, Settings |
| Theme: dark / light, five accents (W-18), app icon (W-19) | **Yes** | The same tokens |
| Artwork loading and cache (W-20) | **Yes** | The folder's cover and background, or pictures the user picks; downscaled, cached |
| Accessibility names (W-21) | **Yes** | The same names ("<title>, <status>", "Play <title>", "Properties for <title>") |
| Demo mode (W-22) | **Yes** | A launch argument and a Diagnostics switch: six fake games; used by tests and screenshots |
| Properties: General | **Yes, read-mostly** | Display name (editable), Version, Title ID, Format, Status, Location; no Source |
| Properties: Build | No (build) | |
| Properties: Runtime | **Yes** | Screen mode, Controller layout ("Use default — X"), Graphics backend (fixed "Vulkan"), Settings file (share / open) |
| Properties: Artwork | **Yes** | Cover and background through the system's picture and file pickers |
| Properties: DLC, Updates | No (build) | |
| (new) Properties: Storage | **New** | Where the game's parts are and their sizes; Copy to iPad / Remove from iPad; the save: size, Copy to drive, Take from drive |
| Settings: Engine, Build defaults | No (build) | Replaced by **Library**: the drive folder, Scan again, Keep code on iPad, storage used |
| Settings: Controller, Appearance, Play | **Yes** | Play has Screen mode only |
| Settings: iOS (signing identity) | No (build) | Signing is the Mac's |
| Install keys, keys folder (X-04) | No (build) | |
| Remove from library with "also delete the build" (X-05) | **Changed** | Removes the entry and what the iPad holds of it; tick box "Also delete the save on this iPad", unticked. The drive's folder is never deleted |
| About, messages, questions (X-06) | **Yes** | The same scaffold |
| Open build folder / save folder / logs (X-07) | **Changed** | Show log (the last run's `run.log` in a viewer with Share); the save folder is visible in the Files app |
| Command line (§1.12), `--screenshot` | No (desktop) | Launch arguments for tests only (§5.6) |
| Web builds and server, psxrs, 3DS cards, relink | No (build) | |

**"Without the engine functionality", stated:** the mobile app has no recompiler, no `nxrs-build`, no
toolchain, no keys, no signing, no builds, no DLC or update handling, and (by §3.3) no engine either: the
engine that runs a game is a file in that game's folder. The mobile app is the library, the settings and the
Play button.

---

## 3. Architecture of the launcher (path A; executed only if the owner chooses it)

### 3.1 Facts the decision rests on

| Fact | Mark |
|---|---|
| An app loads and runs a library from its own `Documents` when the library is signed with the same team's development certificate; ad-hoc signed and unsigned libraries are refused | measured (iPad; `lp/result.txt`) |
| Nothing on the drive can be loaded as code (§1.2) | measured for exFAT |
| Data on the drive, through a folder picked once: sequential read 54 MB/s; 2000 random 64 KB reads at 1.54 ms (worst 10.7 ms); `mmap` of a data file works; write 17.6 MB/s. All with plain `open` / `read` / `mmap` calls (`lp/Sources/main.m`), which is what the engine's file layer uses | measured (iPad) |
| A bookmark to the picked folder can be made; whether it resolves after the drive is unplugged, replugged and the app relaunched | assumed: probe P1 |
| A 32-bit title's iOS executable holds nothing of the title: it is the app's `main` (`ios.rs` `STUB_C`), a two-line entry file (`cc::main32_c`) and the engine library; the title's code is `Frameworks/<module>.dylib`, found through `a32.tsv` by paths relative to the table's folder (`src/os/src/boot32.rs:312-313`), each checked against the engine's `RECOMP_ABI` (8) when loaded (`src/runtime/src/a32/code.rs:91-93`) | verified in source |
| The module libraries depend on nothing but `libSystem` (IOS-IPA §8 M2, `otool -L`) | verified by that wave |
| The engine's static library links as a dynamic library for the device and the simulator with no change: 66.5 MB, 0.2 s, exports limited to the entry names; it carries the Objective-C classes of the shims (`NxrsMetalView`, `NxrsPadView`) and MoltenVK's | measured (this Mac; Appendix) |
| That library, placed in an app's `Documents` and loaded by `dlopen` in a running SwiftUI app: 13 ms, the classes registered, about 1 MB more footprint before anything starts | measured (simulator, which checks no signatures; Appendix) |
| The same on a device, with the device's signature check on a 66 MB and a 227 MB library read from the drive | assumed: probe P2 |
| winit, which is the engine's window and run loop on iOS, refuses to start in a process whose UIKit application already runs: `EventLoop cannot be run after a call to UIApplicationMain on iOS` | measured (simulator; Appendix) and in its source (`winit-0.30.13/src/platform_impl/ios/event_loop.rs:276-284`) |
| What the engine takes from winit on iOS is little: the view it draws in, active / inactive, touches, the size, and a way to run something on the main thread. Input polling, pacing and the guest are the engine's own threads (`src/front/src/lib.rs:368`); background, heat and audio already come from `adapter/ios_app.m`, not winit | verified in source |
| A second engine library loaded in the same process: the Objective-C runtime reports every class "implemented in both … may cause spurious casting failures and mysterious crashes"; and each engine reserves a 4 GiB guest map of the roughly 6 GiB there is | measured (simulator) / IOS-IPA §8c |
| The engine ends a game by ending the process (`Task::Quit`, `std::process::exit`); nothing of it can be unloaded (`dlopen` handles are never closed, statics hold the game) | verified in source |
| The iPad had 2845 MB of room to its memory limit at a game's start and ran short later (IOS-IPA §8h) | measured by that wave |
| A SwiftUI grid of 24 cards without pictures: 23 MB footprint | measured (simulator; indicative only) |
| Room to the memory limit, and whether 4 GiB can still be reserved, in an app that has shown a SwiftUI library first | assumed: probes P4, P5 |
| An app cannot start itself again after it ends; there is no public call for it | general knowledge; probe P7 looks at what the owner would see |
| Apps built with the SDK that follows iOS 26 must use the scene life cycle or will not launch | documented: Apple TN3187 "Migrating to the UIKit scene-based life cycle" (cited from memory; the page did not load in this session, to be re-read at execution). winit 0.30.13 has no scene support (IOS-IPA §6) |

### 3.2 The options

**Option 1 — one app, the engine in its process, an engine shared by all games.** The launcher ships an engine
(a framework built from nxrs); a game folder holds the title's module libraries and data.
- Apple's rules: the module libraries read into the container and signed by the app's team (measured to load).
- Engine: must run inside an app it did not start (the hosted start of §3.3: the same work as in option 3A).
- Mac side: nxrs publishes an engine framework for the device and the simulator; the launcher embeds it.
- Experience: as §1.3.
- Against: a game then runs on an engine other than the one it was built and tested with. Today that never
  happens (every build links its own engine), and the module ABI number alone (`RECOMP_ABI`) does not describe
  everything a build assumes (shader keys, the data folder's layout, profiles). It would need compatibility
  rules that do not exist, and every engine fix would need a launcher release. It also puts the engine in the
  launcher, which the owner's "without the engine functionality" excludes. **Not chosen.** It would be forced
  only if a device refused to load a 66 MB engine library from the container (probe P2), and only then would
  version rules be defined.

**Option 2 — the launcher lists separately installed game apps and opens them by URL.**
- It does not remove the per-game install from the Mac, which is the goal. It also cannot be a real library:
  an app may only ask about URL schemes listed in its own `Info.plist` at build time (documented:
  `LSApplicationQueriesSchemes`, at most 50), so the launcher would have to be rebuilt to learn of a game.
  **Does not meet the goal.**

**Option 3A — one app, no engine in it; each game folder carries its own engine library (recommended).**
The owner's property kept: a build never meets another engine.
- Apple's rules: all of a game's code libraries (engine and modules) are read into the container and must be
  signed by the launcher's team (measured for a small library; P2 for these sizes).
- Engine: `nxrs-build` emits the engine as `engine.dylib` instead of an executable (measured: it links), with
  a hosted start that uses a view the launcher gives it instead of winit's own application (§3.3).
- Mac side: a new output form of `--target ios`, the game folder (§4.2), signed with the chosen identity.
- Experience: as §1.3. One game per run of the app: Quit in the game's gear menu closes the app; opening nxrs
  again shows the library at that game.
- Costs: 66.5 MB per game on the drive (2% of NSMBU's 3.1 GB) and in each read; the hosted start (new engine
  code, N1); the launcher's own memory stays in the game's process (P4).

**Option 3B — as 3A, but the app restarts into the game.** The launcher records "start game X" and ends; at
its next start the app's `main` sees the record before any UIKit and enters the game's engine exactly as
today's per-game app does (winit and all), in a process that never loaded SwiftUI.
- Gives: no new engine window code and no launcher memory in the game.
- Costs: the owner taps Play, the app closes, and he must tap the nxrs icon again to get the game, at every
  start (P7 checks whether anything better than that exists; none is known). It also keeps the engine on
  winit's scene-less start, which TN3187 puts an end date on.
- **Kept as the fallback** if P4 or P5 shows the launcher's presence costs the game memory or address space it
  cannot spare. The folder format and the contract are the same; only who calls which entry differs.

**Others, ruled out by evidence.** *An app extension* as the game process: extension code is part of the
installed app and signed with it; it cannot be supplied later from a folder, and extensions have lower memory
limits than apps (general knowledge), where the game already runs short. *An engine app per architecture* plus
game folders: it is option 1 with a second icon. *Install on demand from the Mac* (devicectl): it is option C
of §1.4.

### 3.3 The recommended design (3A) in detail

**Who owns what at run time.** The launcher is an ordinary SwiftUI app: it owns the application, the scene and
the windows. To play, it replaces its window's content with one bare view controller (landscape, full screen,
status bar and home indicator hidden as the game's `Info.plist` asks today), frees its picture cache, loads
`engine.dylib` and calls the one entry of §4.3 with that controller's view. From then on the engine owns what
is inside the view (its Metal-layer view, the on-screen pad and gear menu, the game's touches), the audio
session, the idle timer and its threads; the launcher draws nothing. When the game ends the engine calls the
launcher's `ended`, and the launcher ends the process.

**What the hosted start replaces in the engine** (all inside `src/front`; the winit path stays for the
per-game `.ipa` and for macOS):

| winit gave | Hosted |
|---|---|
| `UIApplicationMain`, the window, the view controller, the view | The launcher's view (the entry's `view`) |
| `resumed` / `suspended` (active / inactive) | Observers for did-become-active and will-resign-active beside the background observers `adapter/ios_app.m` already has |
| `WindowEvent::Touch` | A touch-forwarding view under the pad (the Metal view sits in it), calling the same code `window_macos.rs:889` runs |
| `WindowEvent::Resized` | The view's layout callback → `nxrs_metal_layer_resize` |
| `EventLoopProxy` tasks (title, quit) | A dispatch to the main queue; Quit calls `ended` instead of `exit` |
| The process's `main` (`STUB_C`: log file, `env.txt`, paths) | The entry's fields (§4.3) |

**One game per process life** (measured reasons in §3.1). Return to the launcher = the app is opened again; it
starts in the library with that game selected and a line under it: "Last session: ended normally, 42 min" or
"stopped unexpectedly: Show log" (from a marker the launcher writes before the start and the engine's `ended`
clears).

**The launcher's memory before the game.** Before the start it drops its SwiftUI hierarchy and caches; what
remains (the frameworks' own state) is what P4 measures against the 2845 MB a bare game app had. Budget set
here: the launcher may cost the game at most 60 MB of room; more than that, or a failed 4 GiB reservation
(P5), switches the plan to 3B.

**Signatures over time.** The launcher is a development build under the owner's team (a profile valid one
year). Code libraries are signed on the Mac with the same team's development certificate. What is known: same
team loads today (measured). What is not: whether, after the certificate that signed a library has expired or
been replaced, the library still loads in a launcher signed with the new one (same team). No probe can show
it today. So the design does not depend on it: `nxrs-build ios-resign <game folder> --sign <sha1>` (N2) signs a
folder's code libraries again in seconds without rebuilding, the desktop launcher offers it for every folder
of a destination ("Sign again"), and the mobile app says exactly "This game's code was refused by iPadOS
(signature). Sign it again on the Mac." when a load fails that way (the loader's error text names the
signature, as in `lp/result.txt`).

**64-bit titles.** `nxrs-build --target ios` refuses them today (no device memory layout: docs/47 §B2, P11).
The folder format already covers them (the title's code is linked into its `engine.dylib`; `arch` says
`a64`), and the launcher, being one app with an explicit app id, is where the extended-virtual-addressing
entitlement of docs/47 §B2 option 2 can be asked for once (probe P8). **Building them is not in this plan**: it
needs that layout work first, which is its own wave; nothing here blocks it.

### 3.4 What the owner experiences (design 3A, "Load from drive" as the default)

First time: install nxrs on the iPad once from the Mac (Xcode). Open it: "Choose where your games are";
the system's folder picker; pick the drive (or a folder on it). The library fills with the games found.
Every time: plug in the drive, open nxrs, tap a game's Play, wait about 7 s for NSMBU ("Loading…"), play.
Quit in the game's gear menu: the app closes. Adding a game: on the Mac, Build > iOS writes the game folder to
the drive (§6 N4); on the iPad it appears at the next scan (automatic when the app comes to the front). Once a
year: install the renewed launcher from the Mac; if games are then refused, "Sign again" on the Mac.

### 3.5 If probe X1 shows an APFS drive can map code

Then "Load from drive" loads the code libraries in place: no read-in, no temporary files, and the bar is
replaced by the loader's own page-in. The launcher tries in-place loading first on any volume that is not
exFAT-through-`lifs` and falls back to reading in; the folder format, the entry and everything else are
unchanged. The owner would then have to reformat the drive as APFS (it would no longer be readable on
Windows).

---

## 4. The contract between the two repositories

nxrs (Rust) writes game folders and the engine inside them. The mobile repository (Swift) reads game folders
and calls one entry. **That is the whole surface**: the folder (§4.2), the entry (§4.3), and three file formats
nxrs owns that the app touches (§4.4). There is no engine-version rule, because no folder ever meets an engine
but its own.

### 4.1 Numbers

- `format` (in `game.json`): the folder layout and the metadata's meaning. Now **1**.
- `interface` (in `game.json` and answered by the engine library): the entry of §4.3. Now **1**.
- The app runs a folder only when it knows both numbers; otherwise the card says "Needs a newer nxrs mobile
  (folder format 2)" or "… (engine interface 2)". An app never guesses. nxrs raises a number only when an old
  reader would be wrong; additions old readers can ignore (new optional `game.json` keys, new trailing fields
  of the host structure, which carries its own size) do not raise it.
- The original of this section lives here; the mobile repository keeps a copy and the C header.

### 4.2 The game folder (owned by nxrs)

```text
<outputName>.nxrsgame/
  game.json                 the metadata (below)
  cover.jpg                 the title's own icon (the control data's JPEG), when it has one
  background.jpg            optional; written by the desktop launcher from the library entry's background
  code/                     everything that is code; the only part that passes through the iPad
    engine.dylib            the engine (and, for a 64-bit title, the title's code)
    main.dylib, sdk.dylib   a 32-bit title's modules, one library each
    a32.tsv                 the 32-bit module table; library paths relative to this folder
  data/                     what <name>_data holds today: exefs/, romfs/, shaders/, control.nacp,
                            shader-variants.tsv, pipeline-keys.bin, dlc.manifest and DLC data when installed
  legal/                    the notices an iOS build carries today
```

`game.json`:

```json
{
  "format": 1,
  "interface": 1,
  "title": "New Super Mario Bros. U Deluxe",
  "titleId": "0100ea80032ea000",
  "version": "1.0.2",
  "name": "<outputName>",
  "platform": "ios",
  "arch": "a32",
  "minimumOS": "17.0",
  "built": "2026-12-12T18:04:11Z",
  "builder": "nxrs-build <version> (<commit>)",
  "entry": "code/engine.dylib",
  "code": [
    {"path": "code/engine.dylib", "bytes": 66486288, "sha256": "<64 hex>"},
    {"path": "code/main.dylib", "bytes": 0, "sha256": "…"},
    {"path": "code/sdk.dylib", "bytes": 0, "sha256": "…"},
    {"path": "code/a32.tsv", "bytes": 0, "sha256": "…"}
  ],
  "data": {"path": "data", "bytes": 0, "files": 0},
  "signing": {"teamId": "<the certificate's team>", "teamName": "…", "notAfter": "2027-…Z"},
  "update": "1.0.2 (v131072)",
  "dlc": ["<title id> <version>"],
  "artwork": {"cover": "cover.jpg", "background": null}
}
```

Rules:

- `platform`: `ios` (a device) or `ios-sim` (the simulator; ad-hoc signed; for tests). An app refuses the
  other one by name.
- `code` lists every file the app must bring into the container, with sizes and SHA-256 taken **after**
  signing. `builder` and `built` are for the log and the game page; nothing compares them.
- `signing` is `null` for `ios-sim`. `teamId` is compared with the app's own team before anything is read in.
- Files beginning with `.` anywhere in the folder are not part of it (a Mac writes `._*` and `.DS_Store` on
  exFAT). Names inside `data/` keep the case the engine asks for; exFAT does not distinguish case, as the
  Mac's APFS does not.
- A code library's signature is inside the file, so it survives exFAT (which has no extended attributes).
  (assumed for the path drive → container → load: probe P2.)
- Nothing in the folder is written by the app, ever. The drive can be read-only.
- **How it is produced** (N2): `nxrs-build build <package> --target ios --ios-layout folder --sign <sha1>
  [--outdir <dir>] [--shaders-from <native data>]`. Default place `<input folder>/nxrs-ios/<name>/
  <name>.nxrsgame`, beside the `.ipa` form's `Payload/`; they share `<name>_build/` (objects reused: a second
  form of the same title costs the link and the copy of the data). `--sign none` is refused for the device
  folder with the reason (unsigned and ad-hoc libraries do not load: measured); `--target ios-sim
  --ios-layout folder` signs ad-hoc. No provisioning profile is involved: only the libraries are signed.
  `build.json` gains `"layout": "folder"`, `"folder"`, and the `game.json` path.
- **How it is validated by the app** (M2), in this order, each failure a status with its sentence (§5.2):
  `game.json` readable and `format` known; `interface` known; `platform` right for this device; `minimumOS`;
  `signing.teamId` equals the app's team; every `code` file present with its size; `data/` present. The
  SHA-256 is checked while the code is read in (the bytes are passing through anyway), and the engine's own
  answer to `nxrs_mobile_interface()` is checked after loading.

### 4.3 The entry (owned by nxrs; `nxrs_mobile.h`, C)

```c
#define NXRS_MOBILE_INTERFACE 1

typedef struct nxrs_mobile_host {
    uint32_t size;                 /* sizeof(nxrs_mobile_host) as the caller compiled it */
    uint32_t interface;            /* NXRS_MOBILE_INTERFACE as the caller compiled it */
    void *view;                    /* UIView *: in a window, full screen, landscape; kept until the process ends */
    const char *data_dir;          /* the folder's data/ (on the drive, or in the container): readable for the whole run */
    const char *code_dir;          /* where the code libraries were brought to: a32.tsv and the modules */
    const char *home_dir;          /* the per-user root: the save is <home_dir>/games/<program id>/save */
    const char *settings_file;     /* the game's .ini (created complete by the engine if missing) */
    const char *log_file;          /* the run's log; the engine keeps the previous one as <name>.prev.log */
    const char *cache_dir;         /* rebuildable files of this title (pipeline keys, shader recipes, the ASTC pack) */
    const char *files_dir;         /* what a desktop build writes beside the game: captures/, threads.txt, traces */
    const char *const *env;        /* "KEY=VALUE" switches for this run (what Documents/env.txt is to a game app) */
    uint32_t env_count;
    void (*ended)(void *context, int32_t code, const char *reason);
    void *context;
} nxrs_mobile_host;

uint32_t nxrs_mobile_interface(void);                   /* the interface this library speaks */
int32_t  nxrs_mobile_start(const nxrs_mobile_host *h);  /* 0: started; else refused, the reason in log_file */
void     nxrs_mobile_stop(void);                        /* ask the game to end, as its menu's Quit does */
```

Rules:

- All three are called on the main thread. `nxrs_mobile_start` is called at most once in a process's life and
  returns promptly; the game runs on the engine's threads. Every string is copied before it returns.
- The engine puts its own views inside `view` (the picture, the on-screen pad, the gear menu), takes the
  touches that land there, sets the audio session and the idle timer, and listens to the application's
  active / background / memory / thermal notices itself. The host shows nothing over `view` while the game
  runs and forwards nothing.
- The host keeps `data_dir` readable (it holds the folder's security-scoped access open for the whole run).
- `ended` is called once, on the main thread, when the game has ended (its menu's Quit, `nxrs_mobile_stop`,
  the guest's own exit, or a fatal error the engine could report). After it the engine must not be started
  again and cannot be unloaded: **the host ends the process.** A fault the engine cannot report ends the
  process without `ended`; the host learns of it at its next start from its own marker.
- Everything else a game can be told goes through `settings_file` (docs/settings.md) or `env` (docs/
  env_switches.tsv). The interface has no settings calls, no input calls and no drawing calls.

### 4.4 File formats the app touches, and who owns them

| File | Owner | What the app does |
|---|---|---|
| `game.json`, the folder layout | nxrs (§4.2) | Reads |
| The game's `.ini` | nxrs (docs/settings.md; the engine rewrites it complete at each start) | Writes two keys before a start, `[Display] docked` and `[Controls] button_layout`, by the desktop launcher's rule I-01 (replace the key's line, else insert after its section, else append the section; every other byte kept). If the file does not exist yet it writes just those sections and keys; the engine completes it |
| The save folder `<home>/games/<program id>/save` | nxrs (`src/os/src/savehome.rs`) | Copies the whole folder out and in (§4.5); never looks inside |
| `run.log` | nxrs | Shows and shares it |
| The app's `library.json` | the mobile repository | Its own. Keys that mean what the desktop's mean use the desktop's names (`id`, `title`, `cover`, `background`, `buttonLayout`, `screenMode`, `lastPlayed`, `titleId`; top level `viewMode`, `coverWidth`, `showBackground`, `colorMode`, `accentColor`, `buttonLayout`, `docked`), so a later exchange between the two stays possible; nothing reads the other's file today |

### 4.5 Saves

- **Where:** on the iPad, `Documents/games/<program id>/save`, the place a per-game iOS app already uses
  (`home_dir` = the app's `Documents`). Reasons: the drive writes at 17.6 MB/s (measured) against a game that
  saves while it runs; a drive pulled during a save would lose it; and a game whose data is on a read-only or
  absent drive still has its save. `Documents` is shown in the Files app (as for the game apps), so a save can
  always be reached by hand.
- **To and from the drive** (Properties > Storage): *Copy save to drive* writes
  `<the chosen library folder>/nxrs-saves/<program id>/save` (the previous copy there renamed to
  `save.<timestamp>` first); *Take save from drive* replaces the iPad's save with that folder, after moving the
  iPad's to `Documents/games/<program id>/save-backups/<timestamp>`. Nothing is merged; nothing is deleted
  without a backup beside it.
- **Compatibility:** the save's content is the engine's and is the same on every host. A Mac build's save is
  `~/Library/Application Support/nxrs/games/<program id>/save`: the same folder shape, so copying that folder
  to the drive's `nxrs-saves/<program id>/save` and taking it on the iPad moves a Mac save across, and back.
  A save from the per-game iOS app is that app's `Documents/games/<program id>/save`, copied in the Files app.
  The desktop launcher gets no button for this in this plan (question Q7).

### 4.6 Compatibility, in full

| Meets | Rule |
|---|---|
| App and folder | `format` and `interface` known to the app, or the folder is not run (§4.1) |
| App and engine library | The library's `nxrs_mobile_interface()` equals the folder's `interface`; the structure's `size` lets either side be the older one within an interface number |
| Engine and the title's code and data | Always built together, in one folder; `RECOMP_ABI` is still checked by the engine as on every host |
| Engine and settings file, save | The engine's own rules (settings versions migrate forward; saves are the game's) |

---

## 5. The SwiftUI app (the new repository; path A)

Status: a design complete enough to size and to start from, written before the gate was set. It is **not**
to be executed, or refined further, until the owner chooses path A; on that choice the agent that opens the
new repository checks each screen against the desktop pictures again and settles what §5.2 leaves to the eye.

### 5.1 Repository

- **Name** (question Q1): `nxrs-mobile` recommended. Licence MIT, as nxrs. Swift 5 mode of the Swift 6
  compiler, iOS / iPadOS 17.0 (the engine's `minos`), iPhone and iPad.
- **Layout:**

```text
nxrs-mobile/
  project.yml                 xcodegen (as nxnative and the lead's test app use; installed on the Mac)
  Config/Shared.xcconfig      bundle id suffix, versions; Local.xcconfig (untracked): DEVELOPMENT_TEAM, BUNDLE_PREFIX
  App/                        the app target: NxrsMobileApp.swift, Info.plist, Assets (app icon, accent sets), entitlements
  Packages/NxrsKit/           a Swift package, no UIKit: Model/ (Game, Library, GameFolder, Validation, Status, Filter,
                              IniText, Settings), Services/ (FolderScan, CodeStore, Hashing, SaveCopy, LibraryFile,
                              Bookmarks), with its unit tests (run by `swift test` on a Mac, seconds)
  App/Views/                  Shell/ (TopBar, CommandsStrip, StatusBar), Library/ (Gallery, Card, ListView, Canvas),
                              Game/ (Properties and its pages), Settings/, Sheets/ (Question, Message, Progress,
                              FilterPanel), Theme/ (Palette, Fonts, ButtonStyles, Rail, Group, Row)
  App/Host/                   EngineHost.swift (dlopen, the entry, ended), GameViewController.swift, nxrs_mobile.h,
                              ControllerNav.swift (GameController → focus moves)
  App/Diagnostics/            the probes of §7 as a screen
  Fixtures/StubEngine/        stub_engine.c: a library speaking interface 1 that draws a colour and ends on a tap;
                              make-fixture.sh builds a complete ios-sim game folder from it
  UITests/                    XCUITest on the simulator
  docs/PLAN.md, docs/CONTRACT.md   the copies named at the head of this document
  scripts/build.sh            xcodegen + xcodebuild (simulator; device with the local team), swift test
  .github/workflows/ci.yml
```

- **It links nothing of nxrs.** `nxrs_mobile.h` is 30 lines copied from §4.3. The engine arrives at run time
  inside a game folder. Development needs no nxrs checkout: the stub engine stands in.
- **Signing and install:** Xcode's automatic signing with the team in `Local.xcconfig`; an explicit bundle id
  `<BUNDLE_PREFIX>.nxrs.mobile` (an explicit id belongs to one team: IOS-IPA §8d; the prefix makes it unique
  per person). Entitlements asked for: increased memory limit; extended virtual addressing if P8 says the team
  can have it. `Info.plist`: `UIFileSharingEnabled`, `LSSupportsOpeningDocumentsInPlace`,
  `UISupportsDocumentBrowser` off, `GCSupportsControllerUserInteraction`, `LSSupportsGameMode`,
  `UIRequiresFullScreen`, all orientations for the launcher (the game's view controller is landscape only), a
  key `NXRSTeamID` = `$(DEVELOPMENT_TEAM)` for the team comparison.
- **CI** (GitHub Actions, macOS runner, on pull requests and pushes to main): `swift test` in `NxrsKit`;
  `xcodegen` and an unsigned simulator build; the UI tests on a simulator behind a manual switch (runner
  minutes), as nxrs's `apple` job is. No signing in CI.
- **Releases:** tags `v<major>.<minor>.<patch>`; the release carries the source and an unsigned `.ipa` built by
  CI (for whoever signs it with their own identity; their game folders must be signed with that same team).
  The owner installs from Xcode. `docs/CONTRACT.md` says which `format` and `interface` numbers the release
  reads.

### 5.2 Screens

Common: the palette and type of §2.1 (system font at the desktop's sizes plus 2 pt for touch: body 15, small
13; all text follows Dynamic Type), buttons at least 44 pt high where touched. Child windows are sheets with
the desktop's header (title left, boxed ✕ right), never the system's navigation bar.

**S1 Library** (mirrors the main window; root screen).
- *Top row* 44 pt: the app glyph in the accent at the left, the wordmark NXRS centred (monospaced bold 12,
  tracking 1.2). No menus.
- *Commands strip* 67 pt: **Add games** at the left (folder-plus icon over the label; tapping opens a menu:
  Choose games folder…, Scan again); **Search & Filter** at the right (magnifier over the label, the count of
  active filters as a small badge).
- *Gallery*: `LazyVGrid`, adaptive columns of the card width (130..240 pt, default 180; iPhone portrait
  default 160 giving two columns), spacing 12. Behind it the canvas: the selected game's background (else
  cover), aspect-fill, opacity 0.32 dark / 0.20 light, a fade to the canvas colour from top to bottom; off
  when Settings says so.
- *Card* (§2.1 exactly): the cover (or the gamepad outline with "No artwork"), the title over its lower edge,
  the accent outline when selected, the badge top right for a status that needs attention; under it the
  primary button and the Properties button. Tap the cover: select. Double-tap, or tap the primary button: the
  primary action. Long-press: the context menu of §2.3. While code is being read in, a 3 pt progress strip
  along the cover's lower edge, as the desktop shows build progress.
- *Statuses* and the primary button:

| Status (list column, selection line, accessibility) | When | Primary button |
|---|---|---|
| Ready to play | Folder valid, data reachable | ▶ Play (accent) |
| Loading… n% | Code being read in | Cancel |
| Drive not connected | Known game, its folder not reachable now | Connect drive (dimmed; tapping explains) |
| On this iPad | Whole game copied to the iPad (shown as a second line; still "Ready to play") | ▶ Play |
| Needs a newer nxrs mobile | `format` or `interface` unknown | Details |
| Built for another team | `signing.teamId` differs | Details ("Sign it on the Mac as <the app's team name>") |
| Built for the simulator / for a device | Wrong `platform` | Details |
| Needs iPadOS <x> | `minimumOS` above the device | Details |
| Incomplete | A listed file missing or of another size; or the hash differs when read | Details (names the file) |
| Refused by iPadOS | The loader refused a library (its text kept) | Details ("Sign it again on the Mac") |

- *List view* (iPad): a table with sortable columns Name, Status, Version, Last played, Location, rows 44 pt;
  iPhone: rows of cover thumbnail, title, status.
- *Status bar* 32 pt: "12 games" (or "5 / 12 games" when filtered); the selection line "title · status ·
  version"; the drive badge ("Drive connected" in the accent tint, "Drive not connected" in the problem
  colour; tapping opens S6); Settings with the gear. On iPhone portrait the selection line is dropped first.
- *Empty states*: no folder chosen: the gamepad outline, "Choose where your games are", one line ("A folder on
  a drive, or on this iPad, holding games built with nxrs on a Mac"), the filled button Choose games folder…;
  folder chosen but empty: "No games in <folder name>" and how one gets there (one sentence naming Build > iOS
  on the Mac); filters hide all: "No games match these filters" and Clear filters.

**S2 Search & Filter** (mirrors `filters.png`): on iPad a popover anchored to its button, 362 pt wide; on
iPhone a sheet at medium height. Fields as §2.3. Live; the ✕ closes.

**S3 Properties** (mirrors `props-*.png`): a sheet "<title> — Properties"; on iPad and iPhone landscape the
rail at the left (General, Runtime, Artwork, Storage) and the page at the right; on iPhone portrait the rail
is a row of four icon tabs under the header. **Apply** filled, bottom right, enabled when something changed;
the ✕ discards.
- *General*: Group "Game": Display name (field). Group "About" (read-only fields): Version, Title ID, Format
  ("iOS game folder · 32-bit"), Status, Built ("2026-12-12 · nxrs-build <version>"), DLC (count, when any),
  Last session ("ended normally, 42 min" / "stopped unexpectedly" with **Show log**).
- *Runtime*: Screen mode ("Use default — Docked" / Docked — sharper / Handheld — lighter); Controller layout
  ("Use default — Switch" / Switch — by position / Xbox — by label); Graphics backend "Vulkan" (read-only);
  Settings file: **Share settings file** (present only once the file exists); Switches: a text field of
  `KEY=VALUE` lines passed as `env`, behind an info mark saying they are for diagnosis.
- *Artwork*: Cover image and Background image, each a thumbnail, **Choose…** (photo library or Files), and
  **Use the game's own** to go back.
- *Storage*: Group "Game files": Location (the folder's path as the user knows it: "<drive name> › nxrs ›
  …"), Data size, Code size; "On this iPad: nothing / code (389 MB) / the whole game (3.1 GB)"; **Copy to
  iPad** or **Remove from iPad** (a question first, naming the size). Group "Save": size and date on the
  iPad; **Copy save to drive**, **Take save from drive** (each a question naming both dates; §4.5).

**S4 Settings** (mirrors `settings-*.png`): a sheet "nxrs — Settings" with the rail: Library, Controller,
Appearance, Play, About.
- *Library*: Games folder (name and volume, **Choose…**), **Scan again**; Game code: "Load from drive at
  every start" / "Keep on this iPad" (the two modes of §1.3, with the info mark giving the trade in one
  sentence); Storage used on this iPad (code kept, whole games, saves) with **Remove all kept code**.
- *Controller*: Button layout (Switch — by position (A right, B bottom) / Xbox — by label).
- *Appearance*: Color mode (Dark / Light), Accent color (five, with swatches), Background ("Show selected game
  artwork behind the gallery").
- *Play*: Screen mode (Docked — sharper / Handheld — lighter).
- *About*: version, the `format` and `interface` numbers it reads, licences (the app's own and "each game
  carries its engine's notices in its folder"), **Diagnostics** (S8).

**S5 Play** (no desktop screen; it replaces the Native / Web question). Tap Play → if code must be read in: a
progress sheet "Loading <title>", a bar, "212 of 389 MB", **Cancel** → the library is replaced by the black
game view → the engine's picture. Failures come back to the library as a message with the status's sentence
and **Show log** where there is one. A second Play cannot happen: the process is the game until it ends.

**S6 Drive** (first run and re-finding). First run is the empty state's button → the system folder picker
(`UIDocumentPickerViewController` for folders) → the app keeps a bookmark and scans. At every start and every
return to the front the app resolves the bookmark: resolved → scan quietly; not resolved → the badge says
"Drive not connected", known games stay in the library dimmed with their cached covers, and tapping the badge
opens a small sheet: what is missing ("<drive name> is not connected"), **Try again**, **Choose folder…**
(needed if iPadOS no longer honours the bookmark: P1 decides how often that is).

**S7 Questions and messages** (mirrors the dialog pictures): one sheet scaffold: header and ✕, the tile with
`?` or `!`, heading, body, an optional tick box, the verb as the one filled button.

**S8 Diagnostics** (Settings > About): the probes P1 to P8 as rows with a Run button each and their results as
text, **Share results**; Demo library on / off. It stays in the product: it is how a device problem is
reported from then on.

### 5.3 Model, state, persistence

- `GameFolder` (from `game.json`), `Validation` (the ordered checks of §4.2 → `Status`), `Game` (library
  entry: `id` = `titleId` + `name`, user's title, artwork choices, `screenMode`, `buttonLayout`, `lastPlayed`,
  the last known folder metadata, where its parts are), `Library` (games, settings), `Filter`. All in
  `NxrsKit`, pure, tested.
- State: one `@Observable` `AppModel` (library, selection, filter, drive state, the running job), owned by the
  app; views read it; every user command is a method on it (the desktop's single dispatcher).
- Files in the container: `Library/Application Support/nxrs/library.json` (atomic write; an unreadable file is
  reported and never overwritten: D-03) and `artwork/` (downscaled covers, so a disconnected drive's games
  still have pictures); `Documents/games/<program id>/` (`save/`, `<name>.ini`, `run.log`, `captures/`:
  visible in Files); `Documents/Games/<name>.nxrsgame/` (whole games copied to the iPad, or just `game.json`
  and `code/` when code is kept: `Documents` is where loading was measured to work); `tmp/code/<titleId>/`
  (the "Load from drive" copy; emptied at every start of the app); `Library/Caches/nxrs/<titleId>/` (the
  engine's `cache_dir`). Kept code and whole games are marked excluded from backup.
- The bookmark of the games folder in `UserDefaults`; the folder's security-scoped access is started when
  resolved and held while the app runs.
- Reading code in: one pass per file, 4 MiB blocks, hashing as it goes, into a `.part` file renamed when the
  hash matches; cancellable; "Keep on this iPad" records `game.json`'s `code` list as the install record, and
  a later start compares the drive's list with the record instead of reading anything.

### 5.4 Controller navigation of the launcher

`ControllerNav` listens to `GCController` (extended gamepads) while the library is in front: D-pad and left
stick move the selection in the grid or list (with repeat after 0.4 s); A (by the Button layout setting): the
primary action; X: Properties; Y: Search & Filter; + (menu): Settings; B: close the open sheet. Inside sheets
the same input moves a visible focus ring between rows and operates the focused control. A row of glyph hints
appears in the status bar while a controller is connected. It stops listening when the game starts (the
engine's `gc_apple` takes the controllers).

### 5.5 Layouts, appearance, accessibility

- iPad, any orientation: as described. iPhone landscape: the same with smaller margins; iPhone portrait: two
  columns, the status bar's selection line dropped, Properties and Settings with icon tabs. The game is always
  landscape.
- Dark and light by the app's own setting (default dark, as the desktop), not the system's; the five accents.
- VoiceOver: the desktop's names (§2.3 W-21); cards are one element with the status in the label and the two
  buttons as its actions; the progress bar announces. Dynamic Type up to the accessibility sizes without
  clipping (card titles go to three lines). Contrast: the tokens are the desktop's, whose contrast test
  (`themeTextContrast`) is ported to `NxrsKit`.

### 5.6 Tests

- **Unit** (`swift test`, on any Mac, seconds): folder validation (every status from a fixture folder), the
  `.ini` key writer (the desktop's I-01 cases ported: CRLF kept, comment kept, key in the wrong section),
  filter and sort, library file round trip and the unreadable-file rule, the install record, save copy with
  backups, theme contrast.
- **Simulator UI tests** (XCUITest, with the stub-engine fixture and `-demo` / `-gamesFolder <path>` launch
  arguments that stand in for the folder picker): first run and empty state; library from a fixture folder;
  filter; Properties apply writes the `.ini` keys; Play reads the code in, the stub engine's colour appears,
  its `ended` closes the app; the next start shows "ended normally"; a folder with a wrong team, format and
  missing file shows its status. Screenshots of every screen in dark and light, iPad and iPhone, are attached
  to the run and compared by eye with the desktop pictures of §2.1.
- **With a real engine, in the simulator**: an `ios-sim` game folder from nxrs (N2) run through the app: the
  engine starts in the launcher's view, the probe folder shows its test picture, a title reaches the
  renderer's device check and stops with the known reason (the simulator's GPU cannot hold the renderer:
  docs/47 C2.6). nxrs's harness (`play.py --ios-sim`) drives this through the engine's control socket (N5).
- **Device**: the lead's, by the probes and by playing; a picture comes back through `NXRS_SHOTS` in the
  game's Switches field and the Files app.

---

## 6. Work packages

Sizes in agent-days. N = nxrs (Rust, plus the Objective-C files the iOS target already has; question Q3),
M = the mobile repository (Swift). Proof place: Mac, simulator, or device (the lead's).

### 6.1 Path A (the launcher)

**Order:** step 0 → (N1, N2 in nxrs) alongside (M1, M2 in the new repository) → M3 (needs N2's simulator
folder for its last proof; the stub engine until then) → M4, M5 → N4, N5, M6. The owner sees something on his
iPad at the end of M1.

| # | What is built | Files | Proof expected | Size | Needs |
|---|---|---|---|---|---|
| **0** | The owner's choice (§9) after the lead runs X1 to X3; if it is A, the repository created by the lead under the chosen name | — | probe results recorded in §7's table | lead | — |
| **M1** | The repository, project and CI skeleton; the theme (palette, fonts, button styles, rail, Group and Row, the sheet scaffold); S1 with the demo library (cards, canvas, status bar, both views); S6's folder picking with the bookmark and a scan that lists folder names only; S8 Diagnostics with probes P1, P2, P4, P5, P6, P7, P8 | all of §5.1's layout except Host | Mac: `swift test`. Simulator: screenshots of S1 (dark, light, iPad, iPhone) beside `main-wide.png`. **Device: the owner opens nxrs on the iPad, sees the library in the desktop's look with demo games, picks his drive and sees its folders listed; the lead runs the probes and shares the results** | 4 | step 0 |
| **N1** | The hosted start: `nxrs_mobile_interface`, `nxrs_mobile_start`, `nxrs_mobile_stop` in a new `src/front/src/hosted.rs` (iOS only); the paths taken from the structure instead of `STUB_C`'s environment (`NXRS_DATA`, `NXRT_EXEFS`, `NXRS_INI`, `NXRS_DATA_DIR`, the log, `files_dir` for `exe_dir`); the module table read from `code_dir` (`boot32::Layout.table` is already separate from `data`); the cache folder from `cache_dir` (`src/os/src/nvn/mod.rs:340-345`); in `window_macos.rs` the iOS window made from a given view without an `EventLoop` (the table of §3.3), sharing `make_window`'s second half; `adapter/ios_view.m`: the touch-forwarding view and the layout callback; `adapter/ios_app.m`: active / inactive observers and the main-queue dispatch | `src/front/src/hosted.rs`, `lib.rs`, `window_macos.rs`, `adapter/ios_view.m`, `ios_app.m`, `build.rs`; `src/os/src/nvn/mod.rs`; `docs/DECISIONS.md` §12 | Mac: unit tests of the path rules and of the hold logic fed by the new observers; `cargo test` of front, os at their counts; Linux and Windows `cargo check` (IOS-IPA's method). Simulator: through N2's reference host | 4 | — |
| **N2** | `--ios-layout app\|folder` on `build --target ios\|ios-sim` and on `ios-probe`: `engine.dylib` linked from the entry file and `libnxfront.a` (the Appendix's link line; exports the three names), the modules and `a32.tsv` into `code/`, the data into `data/`, `cover.jpg`, `legal/`, sizes and SHA-256, `game.json`, signing each library with the identity (`pick_identity` reused; no profile), `--sign none` refused for a device folder; `nxrs-build ios-resign <folder> --sign <sha1>` (signs, rewrites `code` hashes and `signing`); symbol stripping measured and applied (§1.3); **the reference host**: `nxrs-build ios-host --target ios\|ios-sim` writes a minimal UIKit app (generated C and Objective-C in the manner of `STUB_C`) that owns its own application, loads a folder given in `Documents/host.txt` and calls the entry: the proof of the contract that does not depend on the Swift app | `src/cli/src/ios.rs` (split: `ios_folder.rs`, `ios_host.rs`), `pipeline.rs` (`build_a32`), `main.rs`, `cc.rs`; `docs/LAUNCHER_CONTRACT.md` | Mac: tests of the folder (layout, `game.json` read back, hashes, the refusals, resign with a fingerprint no certificate has), nxrs-cli count up. Simulator: `ios-probe` folder in the reference host shows the probe's picture (screenshot read); NSMBU's `ios-sim` folder in the reference host reaches `nvnDeviceInitialize` and logs the known stop, modules loaded from `code/`, save and `.ini` at the given paths, nothing written in the folder. **Device (lead): the signed probe folder on the drive, the reference host signed by the lead: the probe's picture; then NSMBU from the drive** | 4 | N1 |
| **M2** | `NxrsKit`: `GameFolder`, validation and statuses, the scan (one level and two levels deep, dot files skipped), `Library` and its file, artwork cache, filter and sort; S1 on real data; S2; S7 | `Packages/NxrsKit`, `App/Views/Library`, `Sheets` | Mac: the unit tests of §5.6. Simulator UI: library from fixture folders, every status. Device: the owner's drive with one real game folder (from N2) shows its card, cover and "Ready to play" | 3 | M1 |
| **M3** | Play: `CodeStore` (read-in with hashing, both modes, the install record, cleanup at start), `EngineHost` (`dlopen`, interface check, the structure, `ended`, the session marker), `GameViewController`, S5, the stub engine fixture; the `.ini` key writer and its use before a start | `Packages/NxrsKit/Services`, `App/Host`, `Fixtures/StubEngine` | Mac: unit tests (read-in, hash mismatch, cancel, record). Simulator UI: Play with the stub engine end to end; with N2's `ios-sim` probe folder: the probe's picture inside the launcher (screenshot). **Device (lead and owner): NSMBU played from the drive through the launcher**; the memory lines of its `run.log` against IOS-IPA's | 4 | M2, N2 |
| **M4** | S3 Properties (four pages), S4 Settings (five pages), artwork picking, Copy to iPad / Remove from iPad, save copy both ways with backups, Remove from library, Show log, last-session line | `App/Views/Game`, `Settings`, `NxrsKit/Services/SaveCopy` | Mac: unit tests (save copy, backups, storage accounting). Simulator UI: each page applies and persists; screenshots beside `props-*.png`, `settings-*.png`. Device: a save copied to the drive and taken back, the game sees it | 3 | M3 |
| **M5** | Controller navigation (§5.4); iPhone layouts; light mode and accents everywhere; VoiceOver labels, Dynamic Type | `App/Host/ControllerNav.swift`, views | Simulator: UI tests driven by the Mac's controller where one is attached, else by the keyboard's focus keys; accessibility audit (`performAccessibilityAudit`) on every screen; screenshots at the largest text size. Device: the owner navigates and starts a game with a controller only | 2.5 | M4 |
| **N4** | The desktop launcher (Mac): Build > iOS asks which form, **Game folder (for nxrs mobile)** or **App (.ipa)**, remembers it; Settings > iOS gains "Games drive" (a destination folder) and "Sign again" for the folders there; after a folder build the launcher copies `<name>.nxrsgame` to the destination with progress (and the entry's background as `background.jpg`), refusing an unsigned choice with the reason | `src/launcher/src/model/ios_build.rs`, `flows/ios.rs`, `flows/ios_ask.rs`, `constants/ios.rs`, `words_ios.rs`, `ui/windows/settings_ios.rs`, `bin/fake_engine/ios.rs`, tests | Mac: `cargo test` and clippy in `src/launcher`; kittest of the new question and settings rows; a real folder build of NSMBU to a scratch destination. Screenshots of the changed windows | 2.5 | N2 |
| **N5** | `play.py --ios-sim --host <launcher or reference host .app> --folder <game folder>`; the `apple` CI job checks the folder tests and builds the reference host; docs: `LAUNCHER_CONTRACT.md` ("iOS game folders", pointing at §4 here as the original), `README.md` (iOS section: the two forms), `docs/47` status table (a row for this), `env_switches.tsv`, `docs/waves/IOS-LAUNCHER.md` | `scripts/play_sim.py`, `scripts/test_play.py`, `.github/workflows/ci.yml`, docs | Mac: `python3 -m unittest scripts.test_play`; one harness run of the probe folder in the simulator | 1.5 | N2, M3 |
| **M6** | UI tests in CI behind the switch, the release workflow (unsigned `.ipa`, notes), README (install, the drive, signing with the same team as the Mac), `docs/CONTRACT.md` | `.github/workflows`, docs | A tagged test release whose `.ipa` unzips to an app that runs in the simulator | 1.5 | M5 |

Totals for path A: nxrs 12, mobile 18, plus the lead's device time.

### 6.2 Path D (no launcher: a small app per game, its data on the drive), all in nxrs

| # | What is built | Files | Proof expected | Size | Needs |
|---|---|---|---|---|---|
| **D0** | Probe D1 (install times), and P1 and P6 run with the existing test app (they need no launcher: add the two routines to `…/scratchpad/lp`) | — | results in §7's table | lead | step 0 |
| **D1** | `--ios-data drive`: the app without its data folder (keeping `control.nacp`, the icon, `a32.tsv`), `<name>.nxrsdata/` with `data.json`, `build.json` naming both; the `.ipa` of the small app | `src/cli/src/ios.rs`, `pipeline.rs` (`build_a32`), `main.rs`; `docs/LAUNCHER_CONTRACT.md` | Mac: tests of both layouts and of `data.json`; NSMBU built: the app's size, `unzip -tq`, the data folder complete (file count and bytes equal to today's `<name>_data`) | 2 | — |
| **D2** | The engine finds external data: the bookmark kept in the app's defaults, resolved and access started before the boot; `data.json` checked against the app's own stamp; the system folder picker and the "connect the drive" / "this folder holds another build" messages in the game's window (the UIKit alert and picker `desk_ios.rs` lacks, which also gives iOS its missing dialogs); the data path bound after the window is up; caches and saves stay where they are (`Library/Caches`, `Documents`) | `src/front/src/lib.rs`, `window_macos.rs`, `adapter/ios_app.m`, `src/os/src/desk_ios.rs`, `src/cli/src/ios.rs` (`STUB_C`) | Mac: unit tests of the stamp check and the state machine (no bookmark / stale / wrong folder / found). Simulator: the app started with its data in a folder outside the bundle given by a launch variable standing in for the picker, reaching the renderer's device check as today; `play.py --ios-sim`. **Device (lead): NSMBU's small app installed, data on the drive, picked once, played; started again without picking; started without the drive** | 4 | D1 |
| **D3** | `nxrs-build ios-devices`, `ios-install`, `ios-save get\|put` (around `devicectl`, JSON out, progress lines, clear refusals: no device, not paired, Developer Mode off); the desktop launcher: Build > iOS with "data on a drive" and its folder, the copy of `<name>.nxrsdata` to the drive with progress, **Install on iPad**, **Install all**, a device row in Settings > iOS, **Fetch save** / **Send save** in the game's menu (kept under `<data folder>/saves/<title id>/ios/` with the previous copy renamed aside) | `src/cli/src/iosdev.rs` (new), `main.rs`; `src/launcher/src/model/ios_build.rs`, `flows/ios.rs`, `flows/ios_ask.rs`, `flows/saves.rs`, `constants/ios.rs`, `words_ios.rs`, `ui/windows/settings_ios.rs`, `bin/fake_engine/ios.rs` | Mac: tests against recorded `devicectl` JSON and the fake engine; launcher `cargo test`, clippy, kittest of the new rows; screenshots. **Device (lead): one click installs NSMBU over the cable and over Wi-Fi; a save fetched to the Mac and sent back** | 4 | D1 |
| **D4** | Docs: contract ("iOS builds": the data layout, the three verbs), README, docs/47 status rows (P11 "RomFS outside the `.ipa`" becomes this), `env_switches.tsv`, the wave document; the `apple` CI job runs the new tests | docs, `.github/workflows/ci.yml` | the job's commands run on this Mac | 1 | D2, D3 |

Total for path D: 11. **C+** is D3 without the drive parts and D4: about 4.

What D shares with A, so that choosing D first loses nothing: the data folder's content is the game folder's
`data/` (§4.2); the bookmark and "connect the drive" logic are the same problem solved once in the engine;
install and save transfer serve the launcher's own yearly reinstall and §4.5.

**The per-game `.ipa` path: kept whole.** `--target ios` without `--ios-layout` (or with `app`) is today's
output, byte for byte; `--sign`, `ios-probe`, the launcher's Build > iOS (as the App form) and the winit start
stay. It remains the only form for someone who signs with a sideloading tool (an unsigned game folder cannot
load), and it is alternative C. Nothing is removed. One thing changes for it for free: the reference host and
the hosted start give the engine a second, scene-ready way to start, which is where the `.ipa` form can move
when TN3187's deadline arrives (not in this plan).

**Not in this plan, with the reason:** 64-bit titles (no device layout: docs/47 P11); DLC and updates chosen
on the device (they are build inputs); a desktop button for saves on the drive (Q7); compression of code on
the drive (§1.3); exchange of library entries between desktop and mobile (no need shown).

---

## 7. Device probes

The lead builds, signs, installs and runs these; agents do not. Results go into the table at the end of this
section (in the wave document once execution starts).

**Before the owner decides (the existing test app, `…/scratchpad/lp`, with the changes named):**

| # | Question | Build | Do | Reading the result |
|---|---|---|---|---|
| X1 | Can code be mapped from an APFS (or HFS+) external drive? | The test app as it is, plus one line logging `statfs` (`f_fstypename`, `f_mntonname`, `f_flags`) for the picked folder (it prints these for exFAT already) | Format a **spare** USB stick as APFS on the Mac (not the 522 GB drive); copy `signed-same-team.dylib` into `nxrs-probe/` on it; plug it into the iPad; pick it in the app. Repeat with the stick as Mac OS Extended | `loaded, probe_value=4242`: §3.5 applies and the owner has a real choice of reformatting the drive. `file system sandbox blocked mmap()` (expected): R2 is dead. If the stick does not appear in the picker at all: dead, for that format |
| X2 | Does a direct executable `mmap`, or a link from the container, get past the block? | Add: `open` the drive's library and `mmap(PROT_READ\|PROT_EXEC, MAP_PRIVATE)`, log `errno`; `symlink` it into `Documents` and `dlopen` the link | Run on the exFAT drive (and the APFS stick) | Any success: tell the planning agent, §1 changes. Both refused (expected): R3 is dead |
| X3 | Can memory filled from a file be made executable? | Add: read the library into an anonymous mapping; `mprotect(PROT_READ\|PROT_EXEC)`; log the result; and `mmap` with `MAP_JIT` and log the result. Do not jump into it | Run twice: started from the home screen, and started from Xcode with the debugger attached | From the home screen both refused (expected): R4 is dead. With the debugger they may succeed: that is R5, which stays dead for the stated reason; the line is recorded so the question is closed with a measurement |

**For path D (and useful to C+):**

| # | Question | Do | Reading the result |
|---|---|---|---|
| D1 | How long does an install from the Mac take, by cable and by Wi-Fi? | With the lead's signed NSMBU app (3.2 GB) and the same app with its `<name>_data` moved out and signed again (about 390 MB): `time xcrun devicectl device install app --device <id> <app>`, the iPad on the cable; then the cable removed, the iPad on the same Wi-Fi ("Connect via network" ticked in Xcode's Devices window) | Four times. The small app under a minute by Wi-Fi: "Install on iPad" needs no cable and D's per-game step is a click. Wi-Fi refused or many minutes: the step needs the cable, said so in §9. The 3.2 GB figures are C+'s |

P1 (the bookmark) and P6 (reading through a session) below decide D's behaviour as they do A's; for D they
are run with the test app.

**For path A (in the launcher's Diagnostics screen, M1):**

| # | Question | Do | Reading the result |
|---|---|---|---|
| P1 | Does the folder bookmark survive? | Pick the drive; note "bookmark saved". (a) Close and open the app: resolved? (b) Unplug, replug, return to the app: resolved without picking? (c) Unplug, quit the app, replug, open: resolved? (d) Restart the iPad, plug, open. (e) Plug the drive into the other end's port or through a hub | Each line says resolved / stale-but-usable / failed with the error. All resolved: S6's "Choose folder…" is a rarity. (b) or (c) failing: the app must ask for the folder again after every replug; the plan holds but the owner must be told, and S6's sheet becomes the normal path (one tap plus the picker) |
| P2 | Do the real code libraries load after passing drive → container? | Put on the drive NSMBU's `main.dylib` (227 MB), `sdk.dylib` and an `engine.dylib` linked by the Appendix's line, each signed by the lead with the launcher's team. Run: the app reads each into `Documents/Games/probe/` and into `tmp/`, hashing; `dlopen`s each; looks up `recomp_abi` in the modules and `nxfront32_main` in the engine; logs seconds for the read and for each `dlopen` | All loaded from both places: 3A stands, and "Load from drive" may use `tmp/`. Loaded from `Documents` only: both modes use a hidden folder in `Documents`. Engine refused but modules loaded: option 1 comes back (§3.2) and the planning agent is told. Read time much above 7 s: §1.3's figures are corrected before the owner relies on them |
| P4 | What does the launcher's presence cost the game in memory? | Run: logs `os_proc_available_memory()` at start, with the demo library of 24 cards with pictures shown, and after the library is torn down as Play does | Compare the last figure with 2845 MB (a bare game app at start, IOS-IPA §8c; the same entitlements must be in force: note them). Within 60 MB: 3A. More: read the middle figure to see whether the teardown works; if the cost stays, 3B |
| P5 | Is there still address space for a 32-bit game? | Run: after the library was shown, reserve 4 GiB as the engine does (`mach_vm_map`, anywhere), then twenty 32 MiB stacks and 66 + 322 MB of file mappings (the libraries of P2); log each | All succeed: 3A. The 4 GiB reservation fails: 3B (or P8's entitlement, if granted, and then repeat) |
| P6 | Does reading the drive hold up through a session? | Run: opens 200 files of a real `data/romfs` and reads them at random for 10 minutes on a background thread, logging failures. During it: (a) go to the home screen for 30 s and return; (b) lock the iPad for 2 minutes and unlock; (c) at the end pull the drive | (a), (b) without failures after returning: a held game goes on. Failures after returning that clear by reopening files: N1 must reopen (a finding for the engine's file layer; tell the planning agent). (c): the error number and whether the app was ended by the system are recorded: the launcher's message for a pulled drive is written from it |
| P7 | What does ending the app look like, and can the return be shortened? | Run: (a) `exit(0)` from a button: what does iPadOS show, and how long does the next cold start to the library take; (b) schedule a local notification for 1 s later, then `exit(0)`: does a tap on it bring the app back (and is that better than tapping the icon) | (a) is the baseline of 3A's "Quit closes the app" and of 3B's second tap. (b) working cleanly: offered as "Return to library" after Quit; not working or clumsy: the icon is the way, and the plan already says so |
| P8 | Which entitlements does the team grant the launcher's explicit app id? | In Xcode add Increased Memory Limit and Extended Virtual Addressing to the app's capabilities; build to the device; Run: logs the entitlements in force, `os_proc_available_memory()`, and the largest single reservation (6, 8, 12, 16 GiB) | Granted: the launcher asks for them from then on (more room for the game than the game apps under a wildcard profile have; and the first fact the 64-bit layout work needs). Refused by Xcode: recorded; nothing in this plan needs them |

---

## 8. Risks and questions

### 8.1 Risks

| # | Risk | What is done about it |
|---|---|---|
| K1 | **The owner rejects code passing through the iPad** and no probe opens another way | §1 puts the facts and three alternatives before any work; step 0 is his choice |
| K2 | The hosted start (N1) is new engine code on the main thread's boundary; the simulator cannot draw a game, so a real picture needs the device | The reference host (N2) isolates it from the Swift app; the probe folder's picture proves the view, touches and life cycle in the simulator; the first device run is the lead's, early |
| K3 | The launcher's footprint or address-space use pushes the 4 GB iPad over (it already ran short: IOS-IPA §8h) | P4, P5 before M3; the 60 MB budget; fallback 3B with the same folder and entry |
| K4 | Bookmarks to external drives do not survive replugging | P1 in M1; S6 is designed for the bad case |
| K5 | Signed libraries stop loading when certificates change in a year | `ios-resign` and "Sign again" (N2, N4); the app's message names the remedy |
| K6 | A drive pulled or a read failing in mid-game: the game faults | Saves are on the iPad; P6 measures; the next start says "stopped unexpectedly" with the log |
| K7 | exFAT: no case distinction, large clusters, 11,700 small files of a RomFS | Case: the Mac's default file system behaves the same and the title runs there. Space and speed: measured figures (1.54 ms a random read) are those of this drive; a title with far more files is watched in its first run |
| K8 | winit's scene-less start has an end date (TN3187) | The hosted start does not use it; the `.ipa` form can follow later |
| K9 | Loading a library copied to the device is allowed for development-signed apps; a distribution-signed (App Store, TestFlight) app could not do this | Stated: nxrs mobile is installed from Xcode or signed by its user, never distributed through Apple |
| K10 | Two repositories drift | One original of the contract (§4), two numbers, the stub engine and the reference host as executable definitions of each side |

### 8.2 Open points that are not the owner's to settle

- How much of the module libraries is strippable (N2 measures).
- Whether `tmp/` is an allowed place to load code from (P2).
- The engine's `ended` on a fatal error: which errors can still call it (N1 lists them in the wave document).

### 8.3 Questions for the owner, each with a recommendation

| # | Question | Recommendation |
|---|---|---|
| Q0 | After X1 to X3, which path of §9: A (launcher, data on the drive, code read in), D (no launcher, a small app per game, data on the drive), C+ (today's apps with one-click install), B, or C? | X1 refused: **D first**; A reconsidered once D is in use (§1.6). X1 allowed: A |
| Q0b | If A: is "Load from drive at every start" (about 7 s for NSMBU, nothing kept) the right default? | Yes, with "Keep code on iPad" as a setting and "Copy to iPad" per game on request |
| Q1 | The new repository's name | `nxrs-mobile` (MIT, as nxrs) |
| Q2 | If X1 shows an APFS drive can run code in place: reformat the drive as APFS (Windows could no longer read it)? | Decide when X1's result is known; the plan works either way |
| Q3 | Does "100% Rust" for nxrs mean no Swift / SwiftUI app code here, or also that the iOS target's Objective-C should leave? Today on IOS-IPA: `src/front/adapter/ios_view.m`, `ios_pad.m`, `ios_app.m` (the view shim, the on-screen pad and gear menu, the app's notices; 588 lines), `src/os/src/input/gc_apple.m` (controllers, 250 lines), beside the macOS shims `metal_layer.m` and `menu.m`; N1 adds about 80 lines to two of them and N2 generates a small host as `STUB_C` is generated today | **No Swift here; the Objective-C shims stay in the engine.** They are part of each game's engine library and travel with it, which is what keeps the contract at one entry. Moving the pad and gear menu into the Swift app would cost about 6 days, add input and menu calls to the contract (a second thing to keep compatible), and leave the per-game `.ipa` without them. Rewriting the shims in Rust with `objc2` is possible (about 5 days, no user-visible gain) if the owner wants no Objective-C at all |
| Q4 | Quit in a game closes the app; the library is one tap on the icon away (unless P7 finds better). Acceptable? | Yes: it is the only form in which the game gets a process of its own memory, and what the game apps do today |
| Q5 | Saves live on the iPad and are copied to the drive on request (§4.5), not written to the drive as the game plays. Acceptable? | Yes, for the write speed and the pulled-drive risk; revisit if the owner wants one save shared by Mac and iPad without a step |
| Q6 | The launcher's bundle id needs a prefix unique to the person (an explicit id belongs to one team); IOS-IPA §8d's open proposal for game apps is the same matter | `BUNDLE_PREFIX` in the untracked local configuration, default `com.nxrs.<team id in lower case>`; and option A of §8d for the game apps |
| Q7 | Should the desktop launcher get "Send save to drive / Take save from drive" for a game, matching the mobile app? | Not in this plan (the folders are documented and the same shape); add it when the owner has moved a save by hand once and wants the button |
| Q8 | Demo mode and Diagnostics stay visible in the shipped app (Settings > About)? | Yes: they are how the next device problem gets reported |

Questions Q1 to Q8 arise only on path A, except Q3 (which D also touches: D2 adds Objective-C to
`adapter/ios_app.m`) and Q6 (the game apps' bundle ids, which D and C+ install under).

---

## 9. The decision table

NSMBU's figures: 3.1 GB in all, of which code 389 MB (322 MB modules, 67 MB engine) and data 2.7 GB.
"Proven" means on the owner's iPad unless said otherwise.

| | **A** launcher, data on the drive | **D** no launcher, small app per game, data on the drive | **C+** today's apps, one-click install | **C** today's apps as they are | **B** launcher, games on the iPad |
|---|---|---|---|---|---|
| What he gets | A library app in the desktop's look; games appear from the drive | Each game an icon; the drive holds the games' data | Each game an icon; installing is a click | Each game an icon | A library app; the drive is the shelf games are taken from |
| On the iPad per game | Nothing kept (default), or 389 MB kept by choice; the save | 389 MB; the save | 3.1 GB; the save | 3.1 GB; the save | 3.1 GB while kept; the save |
| On the drive per game | 3.1 GB (the whole game folder) | 2.7 GB | nothing | nothing | 3.1 GB |
| What he does per game | Build on the Mac onto the drive. On the iPad: nothing | Build on the Mac; click Install (cable, or Wi-Fi if D1 allows); first start: pick the folder once | Build; click Install | Build; sign; install by hand with the cable | Build onto the drive; on the iPad tap Copy (about 1 min) |
| What he waits for at a start | About 7 s reading code (default), none if code is kept | Nothing | Nothing | Nothing | Nothing |
| Drive needed to play | Yes | Yes | No | No | No |
| Yearly (profile renewal) | Reinstall one app; sign games again only if refused | Install all (one click) | Install all (one click, 3.1 GB each) | Reinstall each by hand | Reinstall one app |
| To build | nxrs 12 days + a Swift repository 18 days | nxrs 11 days | nxrs about 4 days | nothing | as A less the drive reading (about 26 days) |
| Proven today | Data read from the drive; a small same-team library loads from the app's storage; the engine links as a library and loads beside SwiftUI (simulator). **Not proven:** the real libraries on the device (P2), the engine started inside another app (never run), memory with a launcher present (P4, P5), the bookmark (P1) | Data read from the drive with the calls the engine uses; the per-game app itself (runs on the iPad, picture not yet right: IOS-IPA §8f). **Not proven:** the bookmark (P1), reading through a whole session (P6), install times (D1) | The app as in D; `devicectl`'s verbs read in its help. **Not proven:** install times (D1) | The app as in D | As A without the drive risks |
| Main risk | Memory and a new start path on a 4 GB iPad; two repositories | A folder question per game; a pulled drive in mid-game | iPad storage fills | The Mac ritual per game | iPad storage fills; the drive's purpose is lost |

All five rest on the per-game engine reaching a right picture on this iPad, which IOS-IPA has not yet shown
(its §8f: "No device run has yet shown the right picture"). None of them should start before that wave's next
device run.

---

## Appendix — Checks run for this plan (2026-12-12, this Mac; nothing signed with an identity, nothing on the iPad)

All under `build/plan-checks/` of this worktree (not in git). The engine archives were read, not changed, from
the IOS-IPA worktree's `target/` (`libnxfront.a` for both triples, built 12:30 today from that branch).

1. **The engine links as a dynamic library.** `xcrun clang -target arm64-apple-ios17.0[-simulator] -isysroot
   <sdk> -dynamiclib -install_name @rpath/nxrs_engine.dylib -Wl,-u,_nxfront32_main -Wl,-u,_nxfront_probe_main
   -Wl,-exported_symbol,_nxfront32_main -Wl,-exported_symbol,_nxfront_probe_main libnxfront.a -lc++ -lobjc
   -liconv -lresolv` and the 14 frameworks of `ios.rs` `FRAMEWORKS`: both finish in 0.2 s; device library
   66,486,288 bytes (platform 2, `minos 17.0`), simulator 66,950,672 (platform 7); exports exactly the two
   names; depends only on system libraries and frameworks; defines the classes `NxrsMetalView`, `NxrsPadView`,
   `MVKBlockObserver`. (Only warnings: the zstd objects were built for iOS 26.0.)
2. **Loaded inside a running SwiftUI app** (a throwaway app with its own application delegate and a
   `UIHostingController` grid of 24 cards; iPad (A16) simulator, iOS 26.0; `main.swift` there): footprint with
   the grid up 23 MB; the engine library copied to `Documents` and `dlopen`ed in 0.013 s, footprint 24 MB;
   `NxrsPadView` and `NxrsMetalView` registered.
3. **A second engine library in the same process** loads, and the Objective-C runtime prints, for each of the
   three classes, "Class … is implemented in both … This may cause spurious casting failures and mysterious
   crashes" (`console.txt`).
4. **winit in a hosted process:** calling the engine's `nxfront_probe_main` from that app: the front end's own
   start-up lines, `window: run_main entered`, then the panic "`EventLoop` cannot be `run` after a call to
   `UIApplicationMain` on iOS" (`console.txt`; a crash report `Host-2026-12-12-124639.ips`).

The simulator checks no signatures and reports no memory limit: checks 2 and 3 say nothing about a device's
signature rules (P2) or memory (P4). The simulator was shut down and the throwaway app removed afterwards.

Not verified here, and marked so above: everything in §7; Apple's TN3187 and folder-access pages (they did not
load in this session); the read speed of the iPad's own storage; the share of symbols in the module libraries.
