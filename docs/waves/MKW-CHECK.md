# MKW-CHECK — Mario Kart World off the happy path

Owner: one delegated agent. Lead: main session. Opened 2026-11-30 ~14:50, worktree
`D:\Projects\RecompLauncherEngine-MKW-CHECK`, branch `MKW-CHECK` (base `5a2fe7d`; no source change since the library
build's `5abd18e`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart World, GPU 0.

Brief: the owner says MKW's issues are "still there". Changed at ~15:00 (owner): every MKW scenario took one path
(title, Grand Prix 50cc, Mario Bros. Circuit) and every fix was verified only there; add scenarios off it, run them,
list the problems per mode, fix the most visible.

## Scenarios (`scripts/scenarios.toml`)

All start from a frozen copy of the owner's save of 2026-11-30 14:57 (`build/saves/mkw-1130`, Pauline, Mach Rocket;
the live save is untouched) and wait 85 s (the title came at 48-80 s), then B (main menu), A (mode menu):

| scenario | route | shots |
|---|---|---|
| `mkw-ko` | Knockout Tour, Golden Rally | menus, intro, ~80 s of driving every 1 s |
| `mkw-roam` | Free Roam from the main menu | ~80 s of driving every 1 s, its pause menu |
| `mkw-vs` | VS Race, the second course | menus, ~80 s every 1 s |
| `mkw-tt` | Time Trials, the third course | menus, ~80 s every 1 s |
| `mkw-battle` | Balloon Battle, the first arena | rules, items, arenas, ~80 s every 1 s |
| `mkw-gp150` | Grand Prix, another cup, 150cc | cups, classes, ~80 s every 1 s |
| `mkw-menus` | the main menu's three icons, Online Play, a Knockout Tour paused three times 30 s apart | every screen |
| `mkw-hand` | boot and wait 28 min | for routes found by hand over the control pipe |

The menus' timing varies run to run (loads at 85 s land on different screens; the game's cursor memory), so routes
drift: `base2-mkw-ko` and `-vs` stopped at the kart select. No route checks were recorded yet: no run of these is
both on its route and right (the ones on route show the defect below).

`mkw-menus` sets `NXOS_CTRL_PROMPT=0`: Multiplayer / Wireless Play open the host's controller prompt ("2 players
wanted, 1 joined"), which scripted presses cannot answer, and the game waits on it (`-151615-base-mkw-menus` 09-34).

## Problems found (library build, GPU 0)

Runs in `build/play/` of this worktree: `20261130-145749-hand1` (by hand), `-151310-base-mkw-roam`,
`-151615-base-mkw-menus`, `-152039-base-mkw-ko`, `-152406-base-mkw-vs`, `-152739-base-mkw-tt`, `-153204-base-mkw-battle`,
`-153808-base-mkw-gp150`, `-154255-base2-mkw-ko`, `-154704-base2-mkw-vs`, `-155112-base2-mkw-tt`,
`-155517-base2-mkw-menus`, `-160125-diag-copytrace-mkw-roam` (`NXGFX_COPY_TRACE=1`).

1. **Character and kart select without their grids (M3 back) and menus without their button plates.** The character
   select shows Pauline's model and name banner but no portrait grid; the kart select the kart model but no kart grid
   (`base2-mkw-ko` 04-07, 15-94; `base2-mkw-vs` 11-58; `base2-mkw-tt` 06-08). The pause menus and dialogs shown again
   later lose their red/blue plates (bare "Resume Free Roam" text, no selection mark: `hand1/x/97`, `x/105`; Battle's
   pause and quit dialog `x/143-144`; photo mode's Yes/No `x/99-100`). Log: 23-101 a run of `texture ID N ... its slot
   names texture serN, whose image went (a placeholder: released, its image gone): a zero stand-in is bound` (portrait
   serials ser35029, ser35041 next to MKW-RENDER's ser35026; pause plates IDs 29845-29849, 29900-29905, 29945-29948).
   Happy-path runs pass these screens before the images age out, so they never showed it.
2. **Free Roam: the ground near the kart flat for seconds**: olive-green in shadow, flat yellow in sun, no dune
   ripples, while farther sand and the minimap are textured (`hand1/x/72-75`; `base-mkw-roam` 13, 42-48). The game
   does stream terrain materials while roaming (copy trace: 186 copies into the 8192x8192x68 arrays at 120-130 s,
   layers 20+, which races never use), and 36 of the run's copies go from an ASTC texture kept as RGBA8 into a BC7
   array (`ser37928 R8G8B8A8_SRGB 324x246 -> ser33391 BC7_SRGB level 3 layer 2`, ...), which `COPY_T2T` blits;
   `vkCmdBlitImage` cannot write a block-compressed image, so those levels are never filled. MKW-ATLAS's fix of that
   path (`f3a44c8`) was taken out as it did not change the shrubs. Not yet tied to the flat ground.
3. **FPS off the happy path**: Free Roam 41.9 / 33.3 (`base-mkw-roam` [80, 170]; 37-45 FPS, p99 126-155 ms in
   `hand1`); Battle 18.5 with 2-15 s frames, several of them 4-5 s of "pipeline lookups" (first-use pipelines in the
   arena); Knockout 56.3 / 55.0, VS 56.0-56.2 / 53.5-54.0, Time Trials 50.8 / 39.0 (`base2`). The machine was shared
   (another session's nxrs-build, total CPU ~85%), so indicative only.
4. **Black screenshots with only the HUD timer** (`hand1/x/132`, `base-mkw-battle` 61-62, `base-mkw-tt` 61, 86,
   `base2-mkw-tt` 22, 34, `base-mkw-gp150` 59). The black-flash fault detector (which reads the presented frame in the
   present's own submission, `shot::copy_presented`) fired at none of them; `fullres` reads the texture through a
   separate one-off submission before the present is queued (`queue.rs` `present_frame`). Suspected a screenshot
   artefact, not on screen; not proven.

Seen right: Knockout's drive through Desert Hills (`hand1/x/09-44`), Time Trials on Toad Factory and the beach course,
Battle arena driving, VS / Grand Prix 150cc intros, grids and racing on snow, the cup, class, arena, rules and item
screens, the settings panel, the stamp / world-map / technique screens, Free Roam's water, grass and snow.

## Cause and fix of 1 (`c0bc10e`)

MKW-RENDER's `remake_released` makes the image of a released texture again for a bound use of a slot still naming
it, keeps it `remade::KEEP` (60) frames, then releases it (parked). The parked list evicts it a few frames later and
`scrub_slots` marks its pool slots as placeholders, naming the zero stand-in. `exec::tex_view_uncached` handles a
placeholder slot first (the MKW-TEXLIFE branch, 2026-11-24/28), binding the stand-in, and never reaches
`remake_released`: a screen shown again once its images aged out stays without them. Not a regression; a gap between
MKW-RENDER's fix and the eviction.

Fix: a placeholder slot whose released object's registration is kept (`Images::released`) and whose image comes
from guest storage (`from_storage`: not a GPU-drawn render target, whose content went with the image) is made again
through `remake_released` (its `note_tex` clears the placeholder mark), under `NXGFX_RELEASED_SLOT_USE` as before; a
parallel segment off the gate's frontier gives up and is translated again in order. Rule `scrubbed_slot_remake`,
test `a_scrubbed_slot_of_a_storage_texture_is_made_again`.

## Relink

The first relink from this worktree's `dist` (16:06) failed: drive P: (the library) had 0 bytes free (`os error 112`
after translation); it had set MKW's `buildIncomplete` in `%LOCALAPPDATA%\nxrs\library.json`, which was put back to
`false` by hand (one field). With the owner's go-ahead the old build (exe, dll, pdb, 307 MB) was moved off P:, the
relink went through at 16:12 (`1449fc6` code: both fixes), and the moved copy was deleted. P: has ~55 MB free: the
game's own pipeline-cache save already failed for space at 15:58 (a 0-byte `pipeline-cache.bin.tmp`).

## Verified (after `1449fc6`, GPU 0)

| | before (library build of 11-29) | after |
|---|---|---|
| placeholder stand-ins a run | `base2-mkw-ko` 101, `base2-mkw-vs` 62, `base2-mkw-tt` 23, `base2-mkw-menus` 30 | `fix-mkw-vs` 0, `fix-mkw-ko` 0, `fix-mkw-menus` 0 |
| character select | no portrait grid (`base2-mkw-vs` 11-20, `base2-mkw-ko` 04-07) | full grid, model, banner, bracket (`fix-mkw-vs` 15-18, `fix-mkw-ko` 04, `fix-mkw-menus` 32) |
| kart select | no kart grid (`base2-mkw-vs` 21-58) | kart grid (`fix-mkw-vs` 19-58, `fix-mkw-ko` 05, `fix-mkw-menus` 33-34) |
| a pause shown late | bare text, no plates (`hand1/x/97`, `x/105`, `x/143-144`) | plates and selection (`fix-mkw-menus` 31, ~300 s) |

`fix-mkw-ko` ran its whole route (menus, Golden Rally, intro, 24-kart grid, the race through Desert Hills with its
HUD, 43-94); its `drive_end` became `mkw-ko`'s route reference. FPS 41.6 / 30.3 over [167, 267] (the race; the
`base2` run's 56.3 sat on the kart menu, not comparable). `fix-mkw-vs` 55.8 / 52.0 (kart menu again: route drift).
`fix-mkw-roam` (the red-rock desert, a lake, the dunes): ripples on the sand throughout (61-86), the pause with its
plates (87-88), 52.5 / 45.7 over [117, 207] (base 41.9 / 33.3 in another region and under load: not comparable).

The ASTC-as-RGBA8 to BC7 copy encode (`1449fc6`, MKW-ATLAS's `f3a44c8` copy part) was in the relinked build but
fired 0 times in `fix-mkw-roam` (no such material streamed in that region), so nothing in game shows it: taken out
again (`7cd8acd`). The library build of 16:12 still has it (inactive there); the lead's rebuild after the merge drops
it. Next: a held Free Roam view where the flat ground appears (`hand1` 72-75, `base-mkw-roam` 13, 42-48) with
`NXGFX_COPY_TRACE=1`, to see whether those cells are among the 36 RGBA8 -> BC7 copies, then the encode verified there.

## Left open

- Free Roam's flat ground: not tied to a cause; not seen in `fix-mkw-roam` (another region).
- Battle's 2-15 s stalls (first-use pipeline lookups) and Free Roam's 37-45 FPS: measured under load, not worked on.
- Black screenshots with only the HUD timer: suspected `fullres` readback order, unproven.
- Route drift of the off-path scenarios (menu presses landing on loads); only `mkw-ko` has a reference.
- P: has ~55 MB free.
