# FPS-MENU — a "Frame Rate" menu in the macOS game window, applied while the game runs

Wave agent's document. Base `a5cc4d1` on `macos`, worktree `/Users/chris/Projects/nxrs-fps-menu`, branch `FPS-MENU`.
Title owned: New Super Mario Bros. U Deluxe (`0100EA80032EA000`, base + update 1.0.2), a 60 fps 32-bit title with no
profile entry for a rate and (to be confirmed by the baseline's log) no rate mechanism.

## Goal

On macOS the game window's menu bar gets a **Frame Rate** menu as nxnative's (`dm/host/front_mac.m:880-905`): `Native`,
`30 fps`, `60 fps` (and `120 fps` only where the profile's `fps_max` is 120), a check on the rate in effect, shown for
every Switch title, and a pick applies at once, with no restart. A control command `fps <n>` calls the same setter, so
`scripts/play.py` drives it; `status` reports the target in effect.

Owner decisions (2026-12-11, from the brief, not reopened): a native menu bar for this menu; no new keyboard
shortcuts, F4 as it is; shown for every game without gating on a rate mechanism; a pick applies in real time.

## What nxrs has today (read, with the lines)

- **Game-rate layer.** `os/src/fpslock.rs`: `target()` (`NXOS_FPS_TARGET`, else the profile's `fps_target`, within
  `fps_max`); `find()` caches the target in its `State` and returns no state at all when the target is 0, so the
  limiters can never be written later; `tick()` writes the limiter fields each present and never puts one back.
  `os/src/fstep.rs::present` re-reads `fpslock::target()` each present already (target 0: the state page's float 0,
  the hold handed back to the profile's interval). Both are called from `os/src/nvn/mod.rs::note_present`.
- **Display layer.** The `.ini` key `fps_limit` through `nxconfig::fps_limit_hz()`: graphics reads it at every acquire
  (`vk/present.rs::pace_period`: 0 = no pacing wait, above 60 a shorter slot, else 1/60 s a present-interval unit) and
  at every present (`show`: at 30, a present less than 1/30 s − 2 ms after the last shown one is not shown, so at most
  30 images a second reach the window while the game keeps its 60 Hz steps). F4 flips the key between 1 and 0 and
  writes the `.ini`. Nothing here touches the swap chain: its present mode is MAILBOX (FIFO only with `forced_vsync`),
  and it is rebuilt only on a resize or a `forced_vsync` change (`present.rs:570`).
- **Window.** winit 0.30 on the main thread (`front/src/window_macos.rs::run_main`), winit's default app menu, one
  Objective-C shim (`front/adapter/metal_layer.m`, compiled by `front/build.rs`). The 3DS lane (`front3ds`) uses the
  same window with `NO_SWITCH_GRAPHICS`.
- **Control.** Commands are registered in `nxconfig::ctl` by any crate; the front end's `status` is in
  `front/src/ctl.rs`. A harness step that is not `wait` / `shot` / `replay` is sent to the control channel as is, so
  `fps 30` needs no harness change.
- **nxnative's present cap, for comparison** (`dm/gfx/nvn/hle_nvn.c:2411`): a title with neither a frame-step page nor
  an engine limiter gets **no** cap from the target ("the game's own present interval stays"), because nxnative's cap
  changes how long the game's frames last, which changes a fixed-step game's speed. nxrs differs here on purpose: its
  `fps_limit=30` machinery drops shown images and leaves the game's steps alone, so a cap that changes no speed exists
  for every title. That is what makes each item real on a title with no mechanism.

## The design

### 1. The live target (`os/src/fps.rs`, new)

`fps::set_target(n)`, `fps::live_target()`: an atomic, −1 = none (the start-up target stands), 0 = Native, 30, 60,
120. Any other value is refused with a red line and changes nothing; 120 without the profile's `fps_max 120` becomes
60 with a red line (nxnative `loader.c:423-438`). `fpslock::target()` returns the live target when it is 0 or more,
else exactly what it returns today, so every consumer that already asks each present follows: `fstep::present` as it
is, and `fpslock::tick`, which now re-reads the target each present and keeps its found places when the target is 0
(it writes nothing then, as today).

### 2. Native restores what the host changed (`fpslock`)

Each limiter place keeps the value it held before the host's first write of it (a snapshot per place, taken at the
write, as nxnative `hle_fpslock.c:310-325`). At target 0 every snapshot is written back through the place's address
**as resolved now** (the pointer chased again, never a remembered address) and dropped; a later target snapshots
again. Places: the build rows (all kinds, each copy), NieR's interval mode / interval / resolution floor, the generic
target field, Unity's vSyncCount, Unreal's fixed rate, Frostbite's ForceSimRate / MaxSimFps.

### 3. The rule for the display, and for a title with no rate mechanism

A title **has a rate mechanism** when `fpslock` found at least one limiter place in its main or the build has
frame-step patches (`fstep::on()`); this is known from the first present on.

| Pick | Title with a mechanism | Title with none (NSMBU) |
|---|---|---|
| `Native` (0) | limiters restored, frame step off (the game's own timing); the display follows the `.ini`'s `fps_limit` | the display follows the `.ini`'s `fps_limit` (60 by default): nothing of the host's is in force |
| `30 fps` | limiters / frame step at 30: the game itself runs 30 | **display cap 30**: at most 30 images a second are shown; the game keeps its own steps and speed (the `fps_limit=30` machinery) |
| `60 fps` | limiters / frame step at 60: the game itself runs 60 | **display cap 60**: 1/60 s slots, every image shown. A 60 fps game shows 60; a game that runs 30 by itself still shows 30 (the trade-off the owner accepted: nothing visible changes there) |
| `120 fps` (only with `fps_max 120`) | limiters at 120, exactly as `NXOS_FPS_TARGET=120` at start | as `60 fps` (the display is never run faster than the game steps: a 1/120 s slot would double a fixed-step game's speed) |

- **The display cap in force** is `nxconfig::fps_cap_hz()`: the live display cap when one is set (30 or 60), else the
  `.ini`'s `fps_limit` exactly as today. Graphics' pacing and its shown-image rule read that one function; with no
  live cap it is `fps_limit_hz()` itself.
- **The live display cap is set only on a title without a mechanism** and only by a live target of 30 / 60 / 120. On
  a title with a mechanism the game follows the target itself and the display is left to `fps_limit` as today.
- **The live target and `fps_limit` / F4: the newest choice wins.** While a live display cap is in force it replaces
  the `.ini`'s `fps_limit` (also an `fps_limit=0`, "unlimited": picking `60 fps` or `30 fps` puts the pacing back).
  When `fps_limit` is changed after the pick (F4, the control command `set fps_limit`, the file edited), the live
  target goes back to Native on a title without a mechanism, so F4's result is what shows and the menu's check moves
  to Native. F4 itself is unchanged: it flips the `.ini`'s own value (not the cap in force) between 60 and unlimited
  and says so. On a title with a mechanism F4 and the live target do not meet (as `NXOS_FPS_TARGET` and F4 today).
- **The check mark** is on the target in effect: the live target when set; else the start-up target (`NXOS_FPS_TARGET`
  / the profile's `fps_target`) on a title with a mechanism; else Native (a start-up target on a title with no
  mechanism does nothing today and is not shown as if it did).
- **Never a faked rate, never a silent speed change.** The window title's FPS stays the game's own presents a second
  (60 for NSMBU under the 30 cap: that is the game's rate; the cap in force is in the title's state slot, in `status`
  and in the log). A new counter of images actually shown (`status`: `shown <n>`) is what the verification measures.
- The `.ini` key `fps_target` (frame skip / frame generation) is a different thing and is not touched: frame skip,
  when the user has it on, still decides which images are shown before the cap is looked at (`show`).
- **Persistence:** per run only. Nothing is written to the `.ini`; no new `.ini` key, no new environment switch.

### 4. The menu (macOS only)

`front/adapter/menu.m` (new, beside `metal_layer.m`; `build.rs` compiles both): `nxrs_fps_menu_install()` appends a
`Frame Rate` item with a submenu to `NSApp.mainMenu` on the main thread, its delegate rebuilding the items in
`menuNeedsUpdate:` from two Rust callbacks (`nxrs_fps_menu_items`, `nxrs_fps_menu_pick`). The choice-to-target
mapping, the titles and the check are plain Rust (`os/src/fps.rs::menu_items`), unit-tested. Installed from
`window_macos.rs` once the window exists (`resumed`), when winit's own menu is in place; if `NSApp.mainMenu` is nil
there, the shim makes the bar. No key equivalents. Not installed for a 3DS title (`NO_SWITCH_GRAPHICS`): none of the
rate machinery exists in that lane, and a control that does nothing is not shown.

### 5. The control command

`fps [n|native]` (registered by os, platform-neutral): no argument reports; `0` / `native`, `30`, `60`, `120` call
`fps::set_target`. `status` gains `fps_target <n>` (the target in effect), `fps_cap <hz>` (the display cap in force)
and `shown <n>` (images shown so far).

## Where this differs from nxnative, and why

1. A title with no mechanism gets a real `30 fps` (and `60 fps` overrides an `.ini` limit) through the display cap;
   nxnative applies no cap there. Reason above: nxrs's cap drops images, it does not stretch frames.
2. The snapshots are per place and written back through the address resolved at that moment — the same rule as
   nxnative's rows, applied to every kind of place.
3. nxnative's 120 path (`fps_high`) has no counterpart in nxrs; `120 fps` does what `NXOS_FPS_TARGET=120` does at
   start. Whether that reaches 120 shown images needs a title with `fps_max 120` and a display limit above 60; not
   owned by this wave (see Unproven in the report).

## What would show the design is wrong (measured first)

1. The cap cannot change live on MoltenVK without rebuilding the swap chain. *By reading:* the cap is the acquire's
   pacing wait and the shown-image rule, both read per frame; the swap chain is not involved. *By running:* `run fps_limit 30`
   then `run fps_limit 1` through the control channel on the unmodified base, frame times across each switch.
2. The game stalls while the menu is open (AppKit's tracking loop holds the main thread). The guest and the
   presents run on worker threads; to be measured with the menu held open.
3. `NSApp.mainMenu` does not exist yet where the menu is installed. To be logged at `resumed`.

## Files expected to change

- `src/os/src/fps.rs` (new), `src/os/src/lib.rs`, `src/os/src/fpslock.rs`, `src/os/src/nvn/mod.rs`
- `src/config/src/lib.rs` (the live display cap beside `fps_limit_hz`)
- `src/graphics/src/vk/present.rs` (reads the cap in force; the shown-image counter)
- `src/front/adapter/menu.m` (new), `src/front/build.rs`, `src/front/src/window_macos.rs`, `src/front/src/ctl.rs`
- `scripts/scenarios.toml` (a scenario that switches the rate mid-course)
- `docs/INTERFACES.md`, `docs/43-MACOS-PORT-PLAN-PART-2.md` (R11 / L-M5), this document
- Not touched: `src/runtime/src/mem.rs`, `macos.rs`, the ledger, the Windows / Linux windows.

## Baseline and verification plan

- Baseline: one `nsmbu` run on the unmodified base (the app as built from the merged A32-TARGETS code), expected
  83/83 on route at about 60 FPS (reference `nxrs/build/play/20261211-080334-final3`).
- Early measurement 1 on the same base build (`run fps_limit 30` / `1` mid-run).
- After the work: a scenario `nsmbu-fps` (the nsmbu route into Acorn Plains-1, then `fps 30`, `fps 0`, `fps 60`, `fps 0`
  in the course with `status` before and after each stretch): images shown a second from `status`, the game's presents
  a second, the course timer in the shots against wall time, the frame-time rows across each switch, the anomaly table
  and the route checks against the baseline.
- The menu itself: the built app started by hand, the menu bar inspected (accessibility / screenshot), an item
  clicked, the game's frame counter read while the menu is open, fullscreen.

## Log

- 2026-12-11 11:15 — read the protocol, the guides, docs/43 (L-M5, R11), nxnative's menu, setter, limiter restore and
  present cap, and nxrs's fpslock / fstep / present / window / control code. The full build of the base in the
  worktree: 51 s, clean. This document written before any code.
- 11:19 — **baseline** `build/play/20261211-111859-base` (the title's app as built from the merged A32-TARGETS code,
  warm pipeline caches): completed 83/83, on route at all 5 checks, FPS in [172, 185] s mean 54.7 (5 % low 33.2),
  0 red lines, gate 315. Sheets read: the course's timer 397 / 396 / 395 / 390 / 384 at 176 / 177 / 178 / 182 / 186 s.
  Its log has no `fps lock` or `frame step` line: no rate mechanism, as assumed.
- 11:25 — the implementation (see "As built"). **A slip:** `cargo fmt -p os -p front -p config -p graphics`
  reformatted 100 files of those crates (they are not rustfmt-clean); the 90 that are not this wave's were restored
  with `git checkout`, and the formatter's unrelated hunks in the wave's own files were put back by hand with the
  editor (one is left: `window_macos.rs` gained its final newline). Nothing of it is in a commit. After that only
  `rustfmt --check` on single files was used.
- 11:28 — the title rebuilt from the worktree (`nxrs-build build … --update …`, 26 s); `.ini` and save backed up to
  `build/backup/20261211-112843-pre-build/` and restored, `diff -rq` clean (so at each later build: `113849`,
  `115326`, `115749`).
- 11:32 — **`20261211-113153-fps1`** (`nsmbu-fps`, the first run after the rebuild): 106/106, on route 5/5, 0 red
  lines, pictures right. Early measurement 3: `menu: Frame Rate added to the menu bar` (winit's main menu was there
  at `resumed`). Measurement 1: each switch took effect at the next present (`fps toggle:` lines 7 to 11 ms after
  the command) with no swap-chain rebuild and no long frame at the switch. **Found:** under `fps 30` only 19.9
  images a second were shown while the game presented 50.9: `fps_limit=30`'s rule (an image at least 1/30 s − 2 ms
  after the last shown one) shows fewer than 30 when the frames come unevenly, and this run's frames did (median
  11.7 ms with 25 to 70 ms frames between; see the next entry). Fixed for the live cap: `due_30`, a 1/30 s clock
  that keeps its phase (`graphics/vk/present.rs`); the ini's own rule is left as it was (see Proposals).
- 11:40 — `20261211-114027-fps2` (`nsmbu-fps`, again the first run after a rebuild): 106/106, on route, 0 red
  lines; under `fps 30` 28.1 shown of 51.6 presents a second. Both first-after-rebuild runs have the uneven frames
  from about 80 to 100 s on, before any switch (replay spikes of 28 to 56 ms, short frames after them; presents
  51 a second against the baseline's 56 to 57). The two later runs on the same build do not have it, and neither
  has `final` below, which is also a first run after a rebuild, so the rebuild's lost pipeline caches alone do not
  explain it; wave SONIC-P1 was running its title on the same GPU during the morning and I did not record when.
  Cause not established; these two runs are not compared with the baseline for frame times.
- 11:44 — **`20261211-114413-menu1`** (`nsmbu-fps-menu`: every switch the menu's own row through AppKit): 101/101,
  on route 5/5, 0 red lines, gate as the baseline's kind. `menu` at 15 s: `bar: [app menu] [Frame Rate]`, rows
  `Native` (checked), `30 fps`, `60 fps`; after each `menu click` the check is on the clicked row. Stretches
  (from `status`): no toggle 79.6 to 99.7 s 59.2 presents and 59.2 shown a second; `30 fps` 165.2 to 186.0 s 55.6
  presents and 28.0 shown; Native 56.0 / 56.0; `60 fps` 57.2 / 57.1; Native 54.9 / 55.0. Frame times of the 46
  presents around each switch: 14 to 20 ms, no long frame (one 63 ms frame 24 presents after `30 fps`, of the kind
  the baseline has there). By guest seconds against the baseline, the same: 160 to 181 s 56.6 presents a second
  (baseline 56.3), median 16.63 ms (16.61), frames over 25 ms 15 (16). Sheets read: the course's timer 397 / 396 /
  395 / 390 / 385 at 176 / 177 / 178 / 182 / 186 s under the 30 cap, the baseline's 397 / 396 / 395 / 390 / 384:
  the game's speed is unchanged.
- 11:48 — **`20261211-114805-fps3`** (`nsmbu-fps`, warm): 106/106, on route 5/5, 0 red lines. No toggle 58.9 / 58.9;
  `fps 30` 56.0 presents and 28.2 shown a second; `fps 0` 56.1 / 56.1; `fps 60` 53.1 / 53.1 (a 362 ms frame 18
  presents after the switch: Mario's death and the course's reload, which the baseline has there too, 355 ms);
  `fps 0` 57.1 / 57.1. After the last shot `fps 30`, then `run fps_limit 0`: `fps toggle: 30 fps -> Native: the
  ini's fps_limit changed after the pick` and 7 to 9 ms frames (unlimited, as F4 gives), then `run fps_limit 1`:
  16 ms frames again, `fps_target 0`, `fps_cap 60`. Gate 1329 against the baseline's 315: 630 of them in the last
  period, the 2 s unlimited stretch this scenario ends with.
- 11:50 — the menu by hand (`build/play/20261211-menu-hand/`): **this session has neither screen-recording nor
  accessibility permission** (`screencapture`: "could not create image from display"; System Events: "not allowed
  assistive access"), so no picture of the menu bar and no mouse click. What stands in: `menu` reads the main menu
  and the rows from AppKit, `menu click` sends a row's action as a click does, and `menu hold <s>` (added for
  this) pops the menu up on the main thread, where AppKit asks the delegate for the rows and runs its menu
  tracking loop, and closes it after the time. First try (`hand-1-menu-stuck-open.txt`): the pop-up was started
  from a main-queue block, which kept the main queue's later blocks (the timer's close, `menu`, `menu click`)
  waiting, so the menu stayed open for the remaining 90 s of the run: the game presented 60 a second through all of
  it, windowed and after `fullscreen 1`, and quit cleanly. Fixed (a run-loop block), second try (`hand.txt`):
  6 s open windowed, 60 presents each second; `menu` answered while it was open; `menu click 30`: +181 presents
  and +90 shown in 3.0 s; `fullscreen 1`, the rows unchanged, `menu click native` took effect there, the menu
  open 4 s in fullscreen, 60 presents a second.
- 12:00 — **`20261211-120029-final`** (plain `nsmbu` on the final build, no toggle: the −1 path): 83/83, on route
  5/5, 0 red lines, gate 252 (baseline 315), FPS in the window mean 56.0 (baseline 54.7), no `fps toggle` line;
  160 to 210 s by guest seconds 57.5 presents a second (baseline 56.8), frames over 25 ms 29 (37). The title's
  `.ini` and save are byte-identical to the first backup (`diff -rq`).

## As built

- `src/os/src/fps.rs` (new): `set_target`, `live_target`, `accept` (the setter's rule), `effective`,
  `display_cap_of` / `display_step` / `present` (the display rule, each present), `menu_items_of` / `menu_items`,
  `parse` / `command` / `register_controls` (the control command `fps`).
- `src/os/src/fpslock.rs`: `target()` = the live target, else `startup_target()` (the old `target`); `find` keeps
  the places at target 0; `Place` / `Saved` (the snapshots); `Mem` / `rows_tick` (the rows' write and restore over
  the guest's memory or a test's); `restore_special`; `engine()`.
- `src/os/src/profile.rs`: `try_get` (the menu can ask before the boot without settling the profile at defaults).
- `src/config/src/lib.rs`: `set_fps_cap_live`, `fps_cap_live`, `fps_cap_hz`.
- `src/graphics/src/vk/present.rs`: the pacing and the shown-image rule read `fps_cap_hz()`; `due_30` for the
  live 30 cap. The images shown were already counted (`presented()`); no new counter.
- `src/front`: `adapter/menu.m`, `src/menu_macos.rs`, `build.rs` (both shims), `window_macos.rs` (installed at
  `resumed`, a Switch title only), `ctl.rs` (`status` fields, `fps`, `menu`), `lib.rs` (the title says
  `showing <n> fps` while the toggle's cap is in force).
- `scripts`: `play.py` / `play_report.py` (`route = "<scenario>"`: a scenario held to another's references),
  `scenarios.toml` (`nsmbu-fps`, `nsmbu-fps-menu`), `test_play.py`.
- Different from the plan: the first measurement was taken with the built setter, not with `run fps_limit` on the
  base (the code was ready by then and gives the shown count the base's `status` lacks); `menu` grew `hold`.

## Proposals (not done here)

1. `fps_limit=30` in the `.ini` uses the spacing rule that showed 20 images a second on uneven frames; `due_30`
   could serve it too. Left alone because it changes behaviour on Windows and Linux with no live target set.
2. 120: nxrs has no counterpart of nxnative's 120 path; `120 fps` (shown only with `fps_max 120`) writes the limiters
   as `NXOS_FPS_TARGET=120` does, and the display still paces 1/60 s slots unless `fps_limit` is 120 or more.
   Whether the row then shows 120 needs a run of one of the six `fps_max 120` titles; until then the row is
   unverified.
