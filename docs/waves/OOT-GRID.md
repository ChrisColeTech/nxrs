# OOT-GRID — Ocarina of Time: the fine grid over the picture (issue O3, owner-reported)

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-ootgrid`,
branch `ootgrid` (base `gameplay-harness` `2977472`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Ocarina of
Time, shared: OOT-FPS3 owns it on GPU 0 and relinks it; this wave never relinks it and runs it only on GPU 1 after the
lead's go-ahead. Deadline 4 h.

## Evidence first (offline, before any code)

The owner's capture is `docs/images/grid of death.png` (2643x1569 window capture: frame and title bar, client area
2636x1483 at (3, 85), "56.0 FPS", Link standing in his house). The harness's own run of the same view is
`D:\Projects\RecompLauncherEngine\build\play\20261128-130722-fix2-saved-faults\17-s1.png` (the `fullres` read-back,
2560x1440). Measured with scratch tools (outside the repo):

1. **The one-pixel checker in Link's hair and the grass is in the game's own frame.** The fullres read-back shows it
   too, stronger than the window capture (local 2x2 checker amplitude over the hair: 0.95 fullres, 0.42 window).
   The harness's shots did not "miss" it; nobody had zoomed into them. It has no fixed phase over the frame (per-phase
   means of the high-pass residual are ~0 for periods 2, 3, 4, 6), so it is picture content (fine hair strands, grass
   blades at the pixel pitch), not a per-pixel bias of a pass.
2. **The grid is a lattice that only the window capture has.** The local checker amplitude averaged per column of the
   owner's capture has one dominant period, **34.67 px** (212x the median spectrum), and per row **34.47 px** (141x).
   The fullres read-back has no peak there (largest 24x, at unrelated periods). A map of the local checker amplitude
   shows a regular lattice of ~35 px cells over all detailed areas in the window capture and none in the fullres.
3. **Those periods are exactly the beat of the present's resampling.** The window's default client area is
   2637x1483 (the largest 16:9 in three quarters of the work area, `src/front/src/window.rs`; 31 of the logged runs
   on this machine opened at 2637x1483, the rest at 2712x1525 / 2730x1535 / 2740x1541), so the 2560x1440 picture is
   upscaled by 1.030. Detail at the source's pixel pitch (the hair/grass checker) lands on output pixels whose
   position slides by 0.03 px per pixel: every ~34.7 output pixels it is in step (full contrast), half way it falls
   between two pixels and is blended away. Envelope period `s / (s - 1)` for scale `s`: 2637/2560 -> 34.7 px,
   1483/1440 -> 34.5 px, the measured 34.67 / 34.47. Any resampler does this at a scale just above 1 (a Nyquist
   pattern `(-1)^x` resampled to `cos(pi x / s)` is the same pattern times `cos(pi x (1 - 1/s))`); the sharp
   upscale (`shaders/upscale.comp`, CAS then bilinear) makes it more visible by sharpening the source first.

So candidate (d) holds (the window not matching the picture's size, non-integer scaling makes moire), made visible by
(a)'s sharpening; (b) TAA jitter does not explain a lattice whose period is set by the window size; (c) tearing would
not give a fixed spatial period in a still capture.

## Plan

- **Fix in the present (`src/graphics/src/vk/present.rs`):** the letterboxed destination is computed by a pure
  function. When the fitted scale is just above a whole number `k` (within 1/8 of `k`: the beat would be coarser than
  ~9 output pixels per `k`), the picture is shown at exactly `k` times its size, centred, so each source pixel maps to a
  whole block of window pixels and there is no beat. Scales further from a whole number keep the sharp upscale (their
  alias is a fine uniform texture, not a lattice). A window smaller than the picture keeps the linear downscale.
- **Fix the default window (`src/front/src/window.rs` + a message from the present):** the window opens before the
  game's picture size is known; on the first present (and when the picture size changes) the present tells the
  window the picture size, and a window still at the size nxrs chose (not resized, maximised or fullscreen by the
  player) sets its client area to the largest whole multiple of the picture that fits where the default did
  (2560x1440 here), so the default window shows the picture 1:1 with no border.
- **Tests:** the destination function (1:1 at 2637x1483, exactly 2x at a slightly larger than 2x window, the sharp
  path's sizes unchanged at 1.5x, letterbox for other aspects, downscale unchanged); the window fit function.
- **Verification:** window captures (`shot window`) of Link in his house with the `oot-saved` scenario on GPU 1 after
  the lead's go-ahead, before (base dist) and after (this branch's dist), same view; zoomed crops and the column/row
  period measurement showing the 34.7 px lattice gone. OoT is not relinked: the window and present live in the front
  library and the graphics crate, which the title links; whether a run can use this branch's code without a relink is
  asked of the lead.

## Progress

- `d53bcfe`: `present::destination` (whole-multiple snap, 4 tests) and `WM_APP_PICTURE`; `window::fit_client` /
  `fit_to_picture` (1 test; a player-sized, maximised or fullscreen window is never refitted). `cargo test --release
  -p graphics` (lib 338 passed) and `-p front` (10 passed) green.
- `da13d72`: scenario `oot-grid` (fullres s1/s2, window w1-w3 of Link in his house, 110 s).
- `207a7e0`, `9badd76`: the control pipe's `shot` is the window capture again (below), with a test.

## Outcome

**A second cause of "no shot ever showed it":** graphics' `register_controls` registered its own ctl `shot` (the
game's picture read back), at NVN's start, after the front end's window-capture `shot`, replacing it. Every harness
`shot window` was the fullres read-back (run (1) below: w1-w3 2560x1440, logged by `[vk] screenshot: present ...`).
Graphics' `shot` is removed (the read-back stays as the front end's `fullres`); front test
`ctl::tests::shot_is_the_window_capture_after_graphics_registers` (fails with the old registration).

**Runs** (GPU 1, lead's go-ahead, OoT idle; this worktree's `build/play/`; `build/saves` here is a junction to the main
checkout's, read only):
- (1) `20261128-135847-grid-before`: library build = OOT-FPS3's `ootfps3` v1 (`c542a2d`; no presentation change),
  client 2637x1483. Its window shots were read-backs (the fault above), so the "before" window capture is the owner's
  (same view, same 2637x1483 client; lead agreed).
- (2) `20261128-140943-grid-after`: OoT relinked by the lead from this branch's dist (`9badd76`). Log: window
  2637x1483, `present: the game's picture is 2560x1440` at 7.7 s, `window: 2560x1440 client, fitted to the game's
  2560x1440 picture` at 8.3 s; w1-w3 real window grabs (front, PrintWindow, ~1 s each). Sheet read: title, Load list,
  Link standing in his house in s1/s2/w1-w3.

**Measurement** (local 2x2 checker amplitude per column/row, strongest period, peak / spectrum median; the 30-40 px
band's peak):

| | columns | rows | 30-40 px band (cols / rows) |
|---|---|---|---|
| before: owner's capture (client) | **34.67 px, 211.7x** | **34.47 px, 140.8x** | 211.7 / 140.8 |
| after: `06-w1.png` (window) | 94.8 px, 24.1x (content) | 130.8 px, 41.4x (content) | **8.0 / 6.6** |
| fullres read-back `17-s1.png` (reference) | 182.8 px, 24.3x | 130.8 px, 32.1x | - |

The lattice is gone; the window's spectrum is now the game picture's own (the same content periods as the fullres).
Evidence images: `docs/images/oot-grid/` (`before-/after-/fullres-lattice-map.png`: white where the one-pixel
alternation is strong, the ~35 px cells only in the before; `before-/after-hair-8x.png`, `-grass-8x.png`).

**What stays:** the one-pixel alternation in Link's hair and the grass is in the game's own frame (fullres read-back,
both runs; window 1:1 now shows it exactly as rendered). Whether it is the title's intended look (fine strands at
the pixel pitch, or a dither its own reconstruction should resolve) is not proven: no reference footage was compared.

**Other scales** (the present's CAS+bilinear upscale simulated in numpy on the real house frame; high-pass envelope
period, peak / median; unscaled frame 13.6 / 22.6): 1.03x 34.7 px 65x (the owner's grid), 2.06x 34 px 44x (both now
snapped); 1.5x (3840x2160 fullscreen), 1.75x, 2.0x: none (20-27x). **1.13-1.4x leaves a fine weave**: 1.124x 9.1 px 80x,
1.2x 6 px 76x, 1.25x 5 px 90x, 1.333x 4 px 104x (bilinear's blur changes with each output pixel's phase). Lanczos-3 in
the same simulation: 24x, 18x, 29x, 34x. Finding, not built: a windowed-sinc (Lanczos-2/3) step in place of the
bilinear one in `shaders/upscale.comp` for windows 13-40 % larger than the picture.

## Report (agent, protocol §5)

### 1. Built
- Diagnosis: the grid is the beat of the present's 1.030x resample (default 2637x1483 window over 2560x1440): the
  measured 34.67 / 34.47 px periods equal `s / (s - 1)`. The harness missed it because its "window" shots were
  read-backs (graphics' `shot` replaced the front end's).
- `present::destination`: within 1/8 above a whole multiple, the picture is shown at exactly that multiple, centred
  (black borders, never cropped); otherwise fitted as before; smaller windows still scale down linearly.
- `WM_APP_PICTURE` + `window::fit_client` / `fit_to_picture`: a window still at nxrs's size takes the largest whole
  multiple of the game's picture that fits its default box (2560x1440 here); player-sized (`WM_EXITSIZEMOVE`),
  maximised and fullscreen windows are left alone; refitted on leaving fullscreen.
- Graphics' duplicate `shot` control removed.
### 2. Tests
- graphics `vk::present::tests` (4): 2637x1483 -> 1:1 at (38, 21); just above 2x -> exactly 2x; 1.2x/1.5x fitted;
  letterbox for other aspects, scaled down below 1x. The first two fail with the old fitted scale (2636x1482).
  `cargo test --release -p graphics`: lib 338 passed, 7 ignored, other targets pass.
- front `window::tests::the_default_window_fits_a_whole_multiple_of_the_picture`,
  `ctl::tests::shot_is_the_window_capture_after_graphics_registers` (fails with graphics' old `shot`).
  `cargo test --release -p front`: 11 passed. `py -m unittest scripts.test_play`: 13 OK (scenario `oot-grid`).
### 3. Verified
Runs (1) and (2) above; lattice 211.7x / 140.8x -> 8.0x / 6.6x in the 30-40 px band; window fitted to 2560x1440.
### 4. Unproven
- The owner's own check (status: fixed, not verified). The owner should look at Link's hair, the lit grass and the
  walls in a default window: the ~35 px grid of lines should be gone; the picture is now 1:1. The fine one-pixel
  alternation inside the hair remains (it is in the game's frame).
- Whether that hair/grass alternation is the title's intended look (needs reference footage).
- Windows 13-40 % larger than the picture (weave, finding above); Linux windows are not fitted (present snap only).
### 5. Slips
- None of §4's editing rules broken. Evidence PNGs copied into `docs/images/oot-grid/` with `cp` (images, not
  source). `build/saves` junction in this worktree (read only; remove with `rmdir`, not a recursive delete).
### 6. Questions
- None.

Side findings (issue-list rows for the lead): harness `shot window` was a fullres read-back in every run before
`207a7e0` (seen, fixed here); bilinear weave at 1.13-1.4x window scales (suspected, simulated); OoT hair/grass one-pixel
alternation in the game's own frame (seen, cause open).

## Files expected

- `src/graphics/src/vk/present.rs` (destination function, picture-size notice to the window)
- `src/front/src/window.rs` (fit the default window to the picture)
- `docs/images/grid of death.png` (the owner's capture, evidence)
- `docs/waves/OOT-GRID.md`, a row update in `docs/32-REMAINING-WORK-PLAN.md` is the lead's
