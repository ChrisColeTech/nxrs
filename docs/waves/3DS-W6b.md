# 3DS-W6b - Screens (native): the player picks the 3DS screen layout, the bottom screen in its own window

Brief: the lead, 2026-11-28 (issue D10). Base `gameplay-harness` `a23e40f`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W6b`, branch `3DS-W6b`. Title: Sonic Generations (3DS). GPU: `NXGFX_GPU=1`.
Spec: `docs/36-3DS-PORT-PLAN.md` §6.1, §8 W6b row, §9 file rows, §10 R11-R15; design and citations
`docs/waves/3DS-SPLIT.md`. Owner questions Q1-Q4 unanswered: built to the design's recommendations, which the
lead accepted (F9 / Shift+F9, F7 stays the recorder; closing the screen window re-merges, closing the main window
quits; owned window; no Window Management API).

## Plan

1. This doc.
2. `front::ds::layout`: `Layout` (stacked, side, top, bottom, split), `parse`/`name`, `Surface`, `windows(layout)`,
   `next`/`prev` with `split` left out where no second window can be made. Pure, tested.
3. `front::ds::screens` (new): the live layout of a 3DS title: enabled by front3ds before the window opens, read
   from the ini's `ds_layout`, changed by F9 / Shift+F9, the F1 page, ctl `layout`, a live ini edit; the layout
   before `split` kept for the re-merge; each change logged `F9: screens <name>` (or the source) and written back.
4. `front::screen_window` (new, Windows): the owned "screen window" (`NxrsScreenWindow`), created and destroyed on
   the window thread through `WM_APP_SCREENS`; keys forwarded to the main window procedure (one key handler);
   placement `ds_screen_window = x y w h` kept on `WM_EXITSIZEMOVE` and before destroy, reused only if
   `MonitorFromRect(.., MONITOR_DEFAULTTONULL)` finds a monitor; `WM_DPICHANGED` takes the suggested rectangle;
   fullscreen of its own (`ds_screen_fullscreen`); close re-merges.
5. `front::window`: `focused()` = the foreground is either game window; `WM_KILLFOCUS` keeps the held keys when the
   focus goes to the other game window; F9 / Shift+F9 for 3DS titles; F11 / Alt+Enter act on the window in front;
   `WM_APP_SCREENS`.
6. `front::help`: F9 in the hotkey table and a fifth option "Screens" (3DS titles only); Linux zenity form too.
7. `front::ctl`: `shot` writes `<name>-screen.png` beside the main picture when split.
8. `front3ds::present`: the layout from `screens::current()`, one blit per surface of `layout::windows`, the fault
   captures and `fullres` stay stacked; touch from whichever game window the cursor is over (`touch_at` per
   surface); ctl `layout <name>`.
9. `src/config/src/options.rs`: `[Display]` `ds_layout`, `ds_screen_window`, `ds_screen_fullscreen`.
10. Linux (`window_linux.rs`): F9 / Shift+F9 cycles the single-window layouts; `split` out of the cycle (no second
    winit window: it could not be verified here).
11. Launcher: a 3DS-only "Screens" row in Properties > Runtime, read from and written to the game's ini with
    `ini_file::write_key`; words in `constants/words_settings.rs`. No contract change.
12. Verify: Sonic 3DS relinked (`--select-title .. --build`, this worktree's nxrs-build and nxfront3ds.lib by env,
    `NXRS_TOOLCHAIN=msvc`); PrintWindow captures of each layout >= 20 s apart (both windows when split); a touch
    from the split window in the log; close re-merge; placement across a restart; `play.py sonic3ds` default
    layout; one Switch scenario; `-p os -p front -p graphics -p runtime --lib`; launcher test/clippy/fmt and a
    Properties capture on a library copy.

## Expected files

| File | What |
|---|---|
| `src/front/src/ds/layout.rs` | `Layout`, `Surface`, `windows`, `next`/`prev` |
| `src/front/src/ds/screens.rs`, `ds/mod.rs` | the live layout state |
| `src/front/src/screen_window.rs`, `lib.rs` | the screen window (Windows) |
| `src/front/src/window.rs` | focus, keys, F9, F11 per window, `WM_APP_SCREENS` |
| `src/front/src/window_linux.rs` | F9 / Shift+F9 |
| `src/front/src/help.rs` | F9 row, "Screens" option |
| `src/front/src/ctl.rs`, `capture.rs` | `shot` of the screen window |
| `src/front3ds/src/{present.rs,ctl.rs,lib.rs}` | per-surface present and touch, ctl `layout` |
| `src/config/src/options.rs` | the three keys |
| `src/launcher/src/{ui/windows/properties_tabs.rs,flows/properties*.rs,services/ini_file.rs,model/ini_text.rs,constants/words_settings.rs}` | the Screens row |

## Pinned facts

- Owned windows: "always above its owner in the z-order", "hidden when its owner is minimized", "destroyed when
  its owner is destroyed"; an owned window has no taskbar button of its own (Win32 "Window Features", owned
  windows). Created by passing the owner as `hWndParent` without `WS_CHILD`.
- `WM_KILLFOCUS` `wParam` is the window receiving the keyboard focus (may be NULL).
- `WM_DPICHANGED` `lParam` is a `RECT*` of the suggested size and position in the new DPI.
- `MonitorFromRect(.., MONITOR_DEFAULTTONULL)` returns NULL when the rectangle meets no display monitor.
- This machine has one monitor (`Screen.AllScreens`: `\\.\DISPLAY5`, primary; 3840x2160 at 300 %), so the
  two-monitor fullscreen check cannot be run here.
- `nxconfig::on_change` listeners run under the listener lock: a listener must not call `nxconfig::set`.

## Outcome

### Built

- `front::ds::layout`: `Layout` (stacked, side, top, bottom, split; `parse`, `name`, `label`, `step(±1, split)`:
  the F9 cycle, `split` skipped where no second window exists), `Surface` (Main, Screen), `windows(layout)`.
- `front::ds::screens` (new): the live layout. front3ds calls `enable()` before `start` (the ini's `ds_layout`;
  `split` refused with a log line where unsupported); `set(layout, who)` logs `<who>: screens <name>`, writes the
  ini and posts `WM_APP_SCREENS`; `cycle` (F9 / Shift+F9 / F1); `merge()` (screen window closed: back to the layout
  before split); an `nxconfig::on_change` listener follows a live ini edit (`settings file: screens <name>`).
- `front::screen_window` (new, Windows): the owned `NxrsScreenWindow`, made/destroyed on the window thread
  (`WM_APP_SCREENS`, **`WM_APP + 4`**: `+ 3` is graphics' `WM_APP_PICTURE`, caught by the unreachable-pattern
  warning); shown without activation; keys and focus messages forwarded to the game window's procedure; placement
  kept on `WM_EXITSIZEMOVE` and before destroy (`ds_screen_window`), reused only if `MonitorFromRect(..,
  MONITOR_DEFAULTTONULL)` finds a monitor, else at the game's screen scale beside the game window (or centred on
  another monitor when there is one); `WM_DPICHANGED` takes the suggested rectangle; its own borderless
  fullscreen (`ds_screen_fullscreen`); `WM_CLOSE` re-merges.
- `front::window`: `focused()` = the foreground is either game window; `WM_KILLFOCUS` keeps `keys::HELD` when the
  focus goes to the other game window; F9 / Shift+F9 (3DS only); F11 / Alt+Enter act on the window in front (the
  fullscreen code shared as `borderless(h, on, placement)`); F1 opens over the game window from either.
- `front::help`: a fifth option "Screens" and an F9 row for 3DS titles (page 694 px tall then; Switch unchanged at
  620); the Linux zenity form gets the Screens combo.
- `front::ctl` `shot`: with the split, also `<name>-screen.png` (PrintWindow of the screen window; `capture::
  grab_print_of(hwnd)`).
- `front::window_linux`: F9 / Shift+F9 cycle the four single-window layouts (`screens::SPLIT` is false off Windows:
  `split` is out of the cycle and refused from the ini).
- `front3ds::present`: each surface of `layout::windows(current)` gets its composition of the same frame in one
  pass; fault captures and `fullres` compose `CAPTURE = Stacked` whatever the layout; the mouse touch comes from
  whichever game window is under the cursor (`WindowFromPoint`), so the activating click counts; one log line per
  touch start (`3ds touch: down at x,y from the screen window`).
- `front3ds::ctl`: `layout [name]`; `pad` (the pad state the HID service reads now: buttons, circle pad, touch).
- `config::options`: `[Display]` `ds_layout` (default stacked), `ds_screen_window`, `ds_screen_fullscreen`
  ("3DS titles only"; `docs/settings.md` regenerated by its test).
- Launcher: Properties > Runtime "Screens" select for entries whose source is a 3DS dump (read from the INI's
  `ds_layout`, written on Apply with `ini_file::write_key`); words in `constants/words_settings.rs`. No contract
  change.

### Tests

- front (17): `layouts_parse_and_cycle_with_split_only_where_it_exists`, `split_is_two_surfaces_the_rest_one`,
  `ini_values_are_accepted_or_stacked_with_a_note`, `the_layout_before_split_is_kept_for_the_merge`,
  `a_kept_place_is_four_numbers_with_a_size`, `a_new_screen_window_takes_the_games_scale_within_the_work_area` +
  the existing ones. config (4): `ranges` checks the three keys. front3ds (13): `pad_and_layout_replies`.
- `cargo test --release -p os -p front -p graphics -p runtime -p config -p front3ds --lib`: 4 + 17 + 13 + 355 + 183
  + 54 passed, 0 failed.
- Launcher: `tests/ui_screens.rs` (a 3DS title has the row, reads `side` from the INI, Apply writes `split` and
  keeps the other lines; a Switch title has none); `cargo test` all suites pass; `cargo clippy --all-targets -- -D
  warnings` clean; `cargo fmt` applied.

### Verified (Sonic 3DS relinked from this worktree: nxrs-build + nxfront3ds.lib by env, `NXRS_TOOLCHAIN=msvc`; `NXGFX_GPU=1`)

Driver `build/w6b-evidence/drive.py` (scratch copy; save copies per run; `NXRS_NO_ACTIVATE=1`), captures with
PrintWindow, evidence in `build/w6b-evidence/p1..p3`:

- **Layouts**, ctl `layout`, 20 s apart (p1, read): stacked 400x480 shape centred; side by side (top 400 + bottom
  320 wide); top only; bottom only; split: game window top screen, `NxrsScreenWindow` "... - bottom screen -
  nxrs", owner = the game window, 960x720 client (scale 3) beside it, the same title frame in both. The title-bar
  FPS stayed ~60 in every layout.
- **Close re-merges** (p1): `WM_CLOSE` to the screen window → `screen window closed: screens bottom` (the layout
  before split), the window gone (one window listed), the moved place `300 250 996 823` kept; `layout split` again
  opened it at `300,250 (the kept place)`.
- **Restart keeps placement** (p2): the ini left at `ds_layout=split`, `ds_screen_window=300 250 996 823`; the
  next start logged `screens: split (ds_layout)` and `screen window: open, 960x720 client at 300,250 (the kept
  place)`. p3: the place edited to `9000 9000 ..` (no monitor) → `the kept place ... is on no monitor now: the
  default place`, opened beside the game window.
- **Keys across windows and the touch** (p2): game window brought in front, X (= A) held: ctl `pad` `buttons
  0x0001`; a left click on the screen window (checked with `WindowFromPoint` first) made it the foreground (True)
  and was a touch: `pad` `buttons 0x0001 ... touch 80,193`, log `3ds touch: down at 80,180 from the screen
  window`; after release `touch none`, A still `0x0001` until the key went up (`0x0000`). The pad state is what
  `os3ds` HID reads (`host.input.now`). The title then showed the main menu (the press reached the game).
- **F11 per window** (p2): F11 with the screen window in front: it alone went borderless 0,0-3840x2160 on its
  monitor (`screen window: fullscreen`), the game window unchanged; F11 again restored 300,250.
- **ctl `shot` when split** (p2, p3): `ctl-shot.png` (2737x1539) and `ctl-shot-screen.png` (960x720).
- **Monitor setup**: `Screen.AllScreens` = one monitor (`\\.\DISPLAY5`, primary, 3840x2160 at 300 %): the
  two-monitor fullscreen capture cannot be taken here.
- **Harness, default layout**: `py scripts/play.py sonic3ds --env NXGFX_GPU=1` → `build/play/20261128-195805-
  sonic3ds`: completed, 29/29 steps, normal exit; route checks title 0.002, menu_later 0.0, green_hill 0.008 (all
  on route); FPS mean 28.0 (5 % low 22.0; machine shared with MOON3/web waves); sheets read: logos, title, Start
  → main menu held through 72 s, Play Game, Green Hill with HUD, run/jump/spin dash/boost, lives 02 throughout; all
  shots 400x480 stacked. Two earlier runs (`...-194223`, `...-194841`) went OFF-ROUTE at `06-menu_later`: the
  title left the menu for Green Hill at ~31-35 s with no scripted input (`CFL_OldDB.dat` created, the stage loaded;
  no `3ds touch`, no ctl press). The same build then held the menu in three driver runs (with and without the
  harness's env; `pad` 0x0000 every 0.5 s) and in a 70 s harness run (`...-195642`) and this full run; a USB
  DualSense is attached to the shared desk machine, which I take as the source (not proven).
- **Launcher** (library copy, `NXRS_DATA_DIR`; this worktree's `nxrs.exe`; PrintWindow; closed by PID):
  `props-3ds.png`: Sonic's Properties > Runtime with "Screens  ⓘ  Stacked — top over bottom" between Controller
  layout and Graphics backend; `props-switch.png`: Beach Bounce's Runtime without it.
- **Switch regression**: Beach Bounce relinked with this worktree's nxrs-build / nxfront.lib (`with nxfront.lib
  (nxfront_main)`), `py scripts/play.py beach-bounce --env NXGFX_GPU=1` → `build/play/20261128-200221-beach-bounce`: completed, 47/47 steps, normal exit, FPS mean 59.6 (5 % low
  58.9, target 60), no anomalies, no red lines; sheet read: title menu (Play/Load/Options/Gallery), then the novel
  advancing (Grandma Umi, Tomoyo, Yuuki at the shop). The Switch front shows no Screens option and no F9.

### Unproven / gaps

- **Two monitors**: this machine has one; per-monitor fullscreen of both windows at once, the "another monitor"
  default placement and `WM_DPICHANGED` on a monitor move are built but not seen.
- **Linux**: F9 / Shift+F9 and the zenity Screens combo are written but not compiled or run (no WSL on this
  machine: `WSL_E_WSL_OPTIONAL_COMPONENT_REQUIRED`); `split` is out of the Linux cycle (no second winit window).
- F9 itself was not pressed through a real keyboard in the runs (layouts were driven by ctl `layout`, which calls
  the same `screens::set`); F11 and the X key were real key events through the screen window.
- The F1 page's Screens option was not captured.
- Interactive drag of the screen window (`WM_EXITSIZEMOVE`) was not done by hand; the place was moved with
  `SetWindowPos` and kept by the close path (`keep_place` before destroy), the same function.
- The stray A press in two harness runs (above) is not explained beyond the attached DualSense.

### Slips

- My first phase-1 driver clicked twice at screen positions while the game windows were behind the owner's
  Chrome; the clicks went to Chrome. The driver now checks `WindowFromPoint` before any click, brings the game
  window in front only for the test (about 4 s) and gives the foreground back.
- Sonic's ini was edited once by the editor tool (the off-monitor place) and restored from its backup afterwards;
  allowed by the brief (the title's own ini).
