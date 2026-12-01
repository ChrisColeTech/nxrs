# MKW-2 — Mario Kart World off the Grand Prix path: Free Roam flat ground (M9), Battle / Free Roam / Knockout frame rate and freezes (M10)

Owner: one delegated agent. Lead: main session. Opened 2026-11-30, worktree `D:\Projects\RecompLauncherEngine-MKW-2`,
branch `MKW-2` (base `gameplay-harness` `6c4f402`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart
World, GPU 0. Deadline ~8 h. The owner is away: questions are settled per §6 and recorded under "Decisions".

## Plan (written before code)

1. **Build and baseline.** Build this worktree's `dist` (`scripts\build\build.ps1 -KeepCache`), relink MKW from it
   (P: free space checked first), then one diagnostic baseline per mode worked on (`mkw-roam`, `mkw-battle`, `mkw-ko`)
   with `--diag` and the frame CSV.
2. **M9, Free Roam flat ground.** A scenario that holds the view where the ground near the kart goes flat
   (`hand1` 72-75, `base-mkw-roam` 13, 42-48: read those shots and the route that reached them). Trace there:
   `NXGFX_COPY_TRACE=1`, the tex trace, the stand-in lines near the shot. Candidate from MKW-CHECK §4: the
   ASTC-kept-as-RGBA8 -> BC7 array copies done as blits (36 in `diag-copytrace-mkw-roam`). Fix in source with a
   test; before/after shots at the same spot, and a moving Free Roam run.
3. **M10, Battle freezes.** `mkw-battle --diag pipeline`: which pipelines are looked up for the first time in the
   arena, and why they were not compiled ahead or read from the cache (prewarm list, pipeline cache, GPL parts).
   Fix so first use does not stall; verify no multi-second frames.
4. **M10, Free Roam / Knockout frame rate.** Per-stage times from the frame CSV against Grand Prix's; what bounds
   the frame (streaming uploads, pool sync, draw counts); fix what is in reach.
5. **Regression** across `mkw`, `mkw-vs`, `mkw-ko`, `mkw-menus`, `mkw-roam`: every sheet and `report.md` read.

Expected files: `src/graphics/src/vk/exec.rs`, `image.rs`, `astc*.rs` (the copy path), the pipeline prewarm / cache
files under `src/graphics/src/vk/`, `scripts/scenarios.toml` (a held Free Roam scenario), `docs/env_switches.tsv`,
this document.

## Decisions (§6, owner away)

- **"The same spot" in Free Roam.** Free Roam starts where the title's demo kart is when Plus is pressed, and the
  title's place is random (the sand desert, ice, the red-rock road, a forest ... in `base-mkw-roam`,
  `diag-copytrace`, `fix-mkw-roam`, the seed scans below). `NXRS_PATCH_MKW_SEED=1` + `NXRS_MKW_SEED=6` (mkw-recomp's
  seed set, already in the engine, off by default) gives the same region in four runs of five (a forest path by a
  cliff); the place inside it still moves with the boot's length, as the demo drives on while the title waits.
  `NXOS_FIXED_TIME` changes nothing here. Scenario `mkw-roam-hold` uses seed 6. Source: runs `seedscan-*`,
  `fixtime-a/b`, `base-roam-hold`, `fix-roam-hold`. No harness change (a wait for the title) was made for it.
- **The Battle baseline of MKW-CHECK is not used.** It ran with P: (the game's folder: pipeline cache, key file,
  compile marker, ASTC pack, the game's own files) at 0-55 MB free; its 7.8 s "texture upload" was one 256x256 ASTC
  texture whose pack read took 7.79 s (`ASTC pack ... 233 levels read, 7790.33 ms reading`), its 4.6 s "pipeline
  lookup" made one pipeline in 0.7 ms. A new baseline is taken with 80 GB free.

## M9: what the flat ground is (diagnosis)

The terrain's colour comes from baked textures per world cell, streamed into the three sparse 8192x8192x68 arrays
(`ser33391` BC7, `ser33393` BC6H, `ser33395` BC7; one layer a cell). `NXOS_FS_TRACE=1` names them:
`Tex/RBake_Scene_World_Game03_X<col>_Z<row>_{d0,d1,Bounce_d0}_t0[.min].bntx.zs`. The game keeps a 4x4 window of cells
around the camera: each cell's `.min` textures (1024x1024 and 512x512, copied into levels 3-10 of its layer) and, for
the inner 2x2 cells only, the full ones (8192x8192 and 4096x4096, copied into levels 0-2). `fstrace-roam-hold`:
at boot X06-09 x Z01-04 (`.min`) and X07-08 x Z02-03 (full); at 102.0 s the window moves one row (4 `.min` for Z05,
full for X07/X08 Z04); at 153.3 s one column (4 `.min` for X10, full for X09 Z03/Z04). A cell with only its `.min`
texture is 1024 texels across the whole cell: seen from the kart that is flat colour with soft bands, no ripples or
stones, which is the reported picture (`fix-roam-hold` 36-38 at 154-157 s, sharp cobbles at 158 s; `hand1` 72-75).
A cell outside the window samples level 11 of layer 0 (MKW-ATLAS's "not in the atlas" entry).

So the ground is flat while the kart is on a cell whose full textures are not in yet. The engine's part of a move
(the files' opens to the last copy recorded) takes under a second (153.30 s -> 154.2 s); what remains to be found is
why the picture stays flat for seconds around it (next: the game's cell grid polled against the copies' times).

The RGBA8 -> BC7 copies are a separate, real fault on the same path: a cell whose `.min` texture is under 256 on a
side (ASTC kept as RGBA8) was never written into the BC7 arrays (a blit cannot write a block-compressed image).
mkw-recomp fixes the same thing the same way (`vk_texture_astc_copy`). Fixed here (`copy_astc_into_bc7`), 16-36
copies a run now encoded; no picture found yet that shows it (the cells are small edge ones).

## Runs

(GPU 0. Other load on the machine: three psxrs agents building and running on GPU 1 throughout; a LAUNCH-ENGINES
launcher open.)

| run (`build/play/`) | build | what | result |
|---|---|---|---|
| `20261130-182948-seed1-roam` | base (`6c4f402`) | `mkw-roam`, seed 1, copy trace, 125 s | the red-rock highway; 32 RGBA8 -> BC7 copies |
| `-183219-seedscan-2` ... `-184722-seedscan-9`, `-183500-seedscan-1` | base | title place per seed (90 s each) | 2 grass field, 3 tunnel, 4 road, 5 deck, 6 sand desert, 7 harbour road, 8 red rock, 9 plaza |
| `-184920-base-roam-hold` | base | `mkw-roam-hold` (seed 6), copy trace | forest path, held by a cliff wall; 49.9 / 33.0 over [125, 165] |
| `-185300-fixtime-a`, `-185437-fixtime-b` | base | seed 6 + `NXOS_FIXED_TIME` | the forest again, two places |
| `-185908-fix-roam-hold` | + copy encode | `mkw-roam-hold`, copy trace | same wall, 16 copies encoded, no difference in the held view; flat ground 154-157 s, sharp at 158 s; 31.7 / 2.0 (machine loaded) |
| `-190502-fstrace-roam-hold` | + copy encode | + `NXOS_FS_TRACE=1` | the cell files and the window's moves (above); 29.4 / 23.4 |
