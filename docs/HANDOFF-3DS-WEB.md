# Handoff: 3DS and web tracks (2026-11-28, 3DS/web lead session -> next session)

Read with `AGENTS.md`, `docs/31-DELEGATION-PROTOCOL.md` (binding), `docs/36-3DS-PORT-PLAN.md` (3DS plan),
`docs/37-CIA-DECRYPT-PORT-PLAN.md` (.cia decrypt), `docs/35-WEB-TARGET-PLAN.md` (web plan). The issue list is
`docs/32-REMAINING-WORK-PLAN.md`, section **"Web and 3DS issue list"** (rows W*, D*, R*): every open item is a row
there, with its source, status and owner wave. The Switch work is a separate session's (`docs/HANDOFF.md`, the
"Switch issue list" in docs/32); don't take Switch items.

## Repo

- `D:\Projects\RecompLauncherEngine`, branch `gameplay-harness`. Pushed to GitHub up to `fc765b6`; everything since
  (3DS-W4..W6b, MOON..MOON4, CIAFIX, WEB-W10d..W10g, WEB-FIXES, ledger) is **local only**. Push only when the owner
  asks; CI must be green after a push (fix it if not).
- The main checkout's `target/release` holds a current `nxrs-build.exe`, `nxfront.lib`, `nxfront3ds.lib` and the
  launcher `nxrs.exe`. Rebuild after merges: `cargo build --release -p nxrs-cli -p front -p front3ds` and
  `cd src/launcher; cargo build --release`.
- **docs/32 is edited by two sessions in the same tree.** Before committing it, `git diff` the file and stage only
  your own hunks.
- Worktrees and branches were cleaned at handoff: only `main`, `gameplay-harness` (and MOON5's while it ran)
  remain; the merged `ci-fix` remote branch is deleted. When `git worktree remove` reports "Permission denied", the
  folder is left empty: `rmdir` it after checking it holds no junction.

## Where things stand

| Title | Path | State |
|---|---|---|
| Sonic Generations (3DS) | native exe, `play.py sonic3ds` | logos, title, menu, Green Hill drawn (sky, sea, enemies), scripted run with lives intact, **55.6 / 43 FPS of 60** on GPU 0 (`build/play/20261128-222553-final-route`) |
| Pokémon Moon (.cia) | native exe, `play.py moon3ds` | decrypts (built-in keys, docs/37), builds, language choice, name entry, the 3D opening, then **first gameplay**: up from the bed, the room, the TV, Kukui and Mom; **29.6–29.9 FPS of 30** (`build/play/20261128-224735-moon3ds-menu`). Open: D31 (gray Gladion), D32 (no save yet, so no logo/title scenario), D36, D37 |
| Mario Kart 8 Deluxe (web) | Chrome, launcher Play | title → Single Player → race, H.264 movies via WebCodecs, 0 WebGPU errors to 300 s, **~34–37 FPS of 60** (native 59.9); device loss twice (W18) |
| Anime Girls (web) | Chrome | 59.2 FPS (W12) |

## How 3DS titles are built and tested (same as Switch)

- `nxrs-build build <game>.3ds|.cia` links `<name>.exe` + `<name>_code.dll` against `nxfront3ds.lib`; the library's
  entry points at it. Relink after an engine change through the launcher:
  `target\release\nxrs.exe --select-title "<library title>" --build` with env `NXRS_BUILD`, `NXRS_TOOLCHAIN=msvc`,
  `NXRS_ENGINE3DS_LIB` pointing at the builds. Run it from **pwsh** (Windows PowerShell 5 mangles the é in
  "Pokémon Moon"). Check the build log's time after a relink.
- Test only with `py scripts/play.py sonic3ds|moon3ds --env NXGFX_GPU=0 [--faults]`; read report.md and the sheets.
  `boot3ds_os` is a developer probe, not the test path. Copy agents' `build/play/<run>` folders into the main checkout
  **before** removing their worktree (one evidence run, D31's, was lost that way).
- Library titles: "Sonic Generations (USA) Decrypted", "Pokémon Moon".

## GPUs (owner's direction)

- Two RTX 5090s. Native game waves: `NXGFX_GPU=0`. The Chrome web wave: GPU 1 (`--use-adapter-luid=0,113326`).
  Games run concurrently; nobody waits on anybody. Only rule kept from the 2026-11-27 crash: **one game Chrome at a
  time**, no `NXGFX_PRESENT_LEAN=0`, captures ≥ 20 s apart. That crash (GPU 0 hang + machine lock during Chrome
  WebGPU runs) was never root-caused; an investigation that reproduces it is the owner's call (it may freeze the PC).
- Builds: below-normal priority, don't start two heavy builds of your own at once.

## What the owner expects of the lead (learned the hard way this session)

- Answer the question asked, directly, in plain words. No hedging, no long recaps of old events.
- Keep every track moving from the issue list without asking "want me to start it?" (web sat idle a day once).
  Ask only for genuine owner decisions.
- Briefs name exact titles and tasks; no open-ended "pick a game".
- Check recorded owner rules before briefing (memory/AGENTS); don't re-impose rules the owner removed
  (e.g. one-game-at-a-time).
- Use both GPUs; spread work.
- Player-facing wording must say what a control does ("Next screen layout", not "Screens").

## Next waves (in order; start them)

1. **Moon**: past the living room toward the first real save point (D32: then a `moon3ds-saved` scenario for the
   logo/title), D31 (gray Gladion), D36, D37.
2. **Web MK8D** (W6, W18): a quiet 300 s FPS run of the merged build and a chain-trace run; diagnose the device loss
   (W18); then Chrome's GPU process time and the largest command buffer's translation.
3. **Sonic** (D4): texture copy + downscale chain on the GPU, toward 60.
4. **3DS plan**: W6 pipeline polish (profiles, a second 3DS title), W7 web 3DS, W7b web split screens, W8 validation.
5. Small: D34 (log window focus/keys), W19 (runtime test hang), W7/W8–W10 web red lines.

## Shared code: translator3ds is also the Switch 32-bit translator

The Switch session's AARCH32 plan (`docs/waves/AARCH32-PLAN.md`, first wave A32-W1) reuses `src/translator3ds` for
32-bit Switch programs (NSMBU Deluxe). Agreed 2026-11-28:
- every Switch-specific behaviour sits behind a target flag;
- a test keeps the 3DS titles' generated C (Sonic, Moon, compared as a whole set of files) byte-identical with the flag
  off, run in both sessions' waves;
- the ARMv8-only decode bugs they found (MOVW as MRS, NEON loads/stores as pld, D16-D31 masked, LDA/STL as
  LDREX/STREX) are fixed only under the flag.

While A32 waves run, 3DS waves stay out of `translator3ds/src/discover.rs` and `codegen/arm.rs`.

## Owner decisions pending

- The GPU-hang root-cause investigation (risk of freezing the PC).
- Push when asked.
- Repo social preview image: upload `docs/images/readme/social-preview.png` in Settings (no API).
