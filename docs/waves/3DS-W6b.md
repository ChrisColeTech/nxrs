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

(filled at the end)
