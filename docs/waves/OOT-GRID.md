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
- Game runs: waiting for the lead's go-ahead (GPU 1) and the lead's decision on an OoT build from this branch.

## Files expected

- `src/graphics/src/vk/present.rs` (destination function, picture-size notice to the window)
- `src/front/src/window.rs` (fit the default window to the picture)
- `docs/images/grid of death.png` (the owner's capture, evidence)
- `docs/waves/OOT-GRID.md`, a row update in `docs/32-REMAINING-WORK-PLAN.md` is the lead's
