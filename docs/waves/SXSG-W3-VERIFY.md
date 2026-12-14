# SXSG-W3-VERIFY — Mac successor lifecycle

Base `8440520`, branch `SXSG-W3-VERIFY`, both SXSG programs, Mac GPU 0.
130 GiB free at intake. No local build/play history. Investigation ≤1 h,
implementation and verification ≤3 h.

1. Freeze installed output including all four hidden generations and both
   real homes; verify an independent APFS backup of the signed app and saves.
   Use copied state only in isolated external homes. Audit signed selection,
   original source identity, objects and resource hashes before and after.
2. Establish protected render diagnostic baselines on both frozen routes.
   Run isolated `play_stop_and_reopen` through the final Cargo verdict.
   Distinguish socket readiness, actual lock results, bundle registration,
   repeated successor status, reopened tracking, Stop and settings persistence.
3. Exercise stale/overlapping PID Stop in fixtures, signed reverse dispatch,
   exclusion and interruption recovery. Correct only reproduced defects.
   Verify ordinary Launch Services activation separately.
4. Run launcher tests and clippy, release affected suites and Python harness.
   Compare normal protected routes to complete diagnostic windows and historical
   numbers. Inspect every sheet, route check, near-shot and anomaly table,
   audio, writes, process exit and final inventories. Preserve build/play.

Expected files: this record, `scripts/{play_programs,test_play_programs}.py`
for installed managed snapshot support if needed, `src/launcher/tests/programs_mac.rs`,
`src/launcher/src/{flows/play,services/platform/macos_process}.rs` and process
tests if the Stop race reproduces. Use existing CLI publication/OS fixtures.
Coordinate any shared changes first. No W4 or device work.

Owner addition: retain genuine game-written P0 save trees for Sonic and Shadow,
separate masters under `/Users/chris/Projects/nxrs/build/saves/SXSG-W3-VERIFY/`
in a new unique directory. After full exit restore each into fresh scratch,
attempt Continue, verify movement, document timing and any persistence limits.
Preserve startup routes. Additional expected files: gameplay replay inputs and
isolated Continue scenarios if reproducible.

## Second agent plan (13 Dec 18:45, deadline 21:45)

Found on review: the installed generation was built at 12:28, before the 15:57
merge. Every run to 18:39 therefore executed the pre-merge (`f2fec87`) engine.
Relink has no managed layout yet (W4), so without touching the installed app:

1. Build the engine from this tree. APFS-clone the installed app into
   `build/w3/merged/`, relink both programs' kept objects in a flat scratch
   folder, put the two dylibs into the clone and sign it. Loader sources and
   translator headers are unchanged since `f2fec87`.
2. On the merged clone run `sonic-mac`, `shadow-mac` (new baselines), the
   launcher smoke, Launch Services activation and audio checks.
3. Save masters: Sonic from the earlier Green Hill completion
   (`20261213-181613`); Shadow by playing to its first game-written progress.
   Full exit, fresh scratch restore, Continue, movement, for each.
4. Launcher tests, clippy, release tests, then the report.

## Second agent results (13 Dec, merged engine)

Verified app: `build/w3/merged/`, an APFS clone of generation `...df599db8a0d0`
with both code dylibs relinked from `e78dfb6`'s base engine (kept objects,
loaders and data unchanged). The installed app was not touched.

- `sonic-mac` `20261213-184827-w3m-sonic`: 43/43, 0 to 1, movies, Green Hill,
  1 underrun (pre-merge baseline 15). One shot off route, FPS invalid.
  Rerun `20261213-195733-w3m-sonic2`: 43/43, 6/6 checks, 29.8 FPS (5% low
  22.0; pre-merge 26.9 / 18.9), 2 underruns.
- `shadow-mac` `20261213-191521-w3m-shadow`: 37/37, 5/5 checks, 22.2 FPS
  (pre-merge 21.1), 16 underruns (pre-merge 10).
- `programs_mac::play_stop_and_reopen` passed (247.75 s), `w3/w3m-smoke.log`.
- Sonic save: master under `nxrs/build/saves/SXSG-W3-VERIFY/...df599db8a0d0/sonic`
  (`gene_NX` b13f7dc0..., written by the game after Green Hill act 1).
  Fresh scratch restore, `20261213-185607-w3m-load-sonic`: slot 1 at 15:27,
  White Space loads and the camera follows input. Sonic's model is not drawn
  in the hub, only his shadow (also in the pre-merge runs).
- Return to Game Select (1 to 0) does not work: the second program calls its
  own `exit()` (main+0x1d72e48, beside its `ExecuteProgram(0)` call). The 64
  byte parameter from program 0 is all zeros, but supplying
  `--TL=1 --VL=1 --DLC0` by hand (French is applied) still exits, so the
  parameter is not shown to be the cause. Same before the merge.
- Launch Services (`open -n`, `w3/activate/check.log`): first program and
  successor each took key focus at 0.2 s, one registration per PID, quit and
  reopen clean. The owner was using the Mac and Chrome took focus back, so
  steady foreground, Dock count and audible quality are still unconfirmed.
- Shadow save: **not obtained.** A driven session
  (`20261213-193523-w3m-shadow-progress`, 17 min) stayed in the ARK prologue
  stage; the game writes only `system/systemdata` at New Game (hash equal to
  the existing one) and the story menu offers no Continue from it. Shadow's
  model is not visible, so jumps over the side-view gap could not be steered.
  Next: a person with a controller finishes the prologue once on a copied home.
- Scratch restore route for Sonic: title, A, A, Sonic title, A, Down to
  Continue (preselected), A, slot 1, A; about 235 s from launch to the hub.

## Send-back (13 Dec, 20:07 on)

**Return to Game Select, fixed (`0b5b530`).** `Sonic::CApplicationPS3+0x1b` is
set only when `nn::account::PopOpenUsers` returns a user; `+0x1c` defaults to 1.
`PushOpenUsers` did nothing and `PopOpenUsers` answered none, so program 1
called `exit()` instead of `ExecuteProgram(0)`. The users now cross to the
successor in `NXRS_OPEN_USERS`. Game proof, one process chain
(`20261213-201358-w3r-roundtrip`): title, Sonic, Return to Game Select
(`exec: program 1 -> program 0`, `--skiplogo --TL=0 --VL=0`), Shadow, New Game,
ARK with rings and timer.

**Invisible skinned characters, not fixed.** Measured in White Space
(`cap-hub*` dumps, APFS diag clone, since removed):

- The character draws (VS `71a90c`, `831d62`, `a63d70`; vertex-input variants of
  `187343a39afdd569`, `ac7d9e34b9e31fb6`, `419dbf2feaa6a1b1`) are issued with
  full vertex and index buffers, a finite world matrix and finite bones.
- No fragment reaches the target with depth, stencil and culling off, with
  either depth clip range, or with the pixel shader forced to magenta (the same
  patch turns Sonic magenta on his title).
- With the vertex shader patched to output the model position, the silhouette
  appears in White Space. So draws and vertex fetch work and the shader's
  transform yields no rasterizable position there (clamped x/w, y/w: nothing).
- Position reads attributes, bones `c4`, world `c6`, `c3[16..23]` and
  `c3[56].x`. The character's `c3` block has NaN in vec4 0 and 2, which this
  slice does not read. Next step: capture `c3[16..23]`, `c3[56]` and the
  intermediate skinned position at a failing draw (compute or CPU evaluation).

- At guest speed 0.05 the hub draw's `c3` view and projection are finite and
  put the character in front of the camera (view about (0, -1.6, -10)), in the
  same form as the title's. `NXRS_WRITE_WATCH=0 NXGFX_HOT_COPY=0` changes
  nothing.

**Shadow save, blocked** on the above.

**Shadow underruns.** `shadow-mac` on the merged engine: 16 (19:15), 48
(`20261213-212239-w3r-shadow`, 19.1 FPS), 45 (`20261213-213401-w3r-shadow2`,
21.5 FPS); pre-merge 10 (17:40). All runs 37/37 on route. Load average was 9 to
12 for the last two, with another wave compiling and building, so the increase
cannot be assigned to the merge or to load.

## Intake and fixture results

Installed `000000000000000018f0df599db8a0d0`, no publication required.
Strict deep signature valid. `build/backup/installed` APFS clone verified by
mode, name, length and SHA-256 (25,922 entries / 20,407,305,910 bytes).
P0 backup `build/backup/01005ea01c0fc000`, 8 entries / 5744 bytes, both
systemdata SHA-256 `32946f1242f8…`; P1 and both real caches absent. Restored
the copied save, two legacy INIs, pipeline keys and compatible caches from
the first rollback to `build/backup/seed` for isolated copies. No library.
`build/backup/inventory.json` from `play_programs.inventory` covers 137,983
output entries (113,262,116,365 logical bytes), four generations, real homes,
caches and seed. `audit_generation` passed including objects, 12970/12769
resources and 6064/4893 shader keys. Original US v0 `sxsg_source_programs`
passed including both main IDs, A64 NPDMs, owner and RomFS counts.

`build/play/w3/red.log`: between polls the exited leader's stored PID
left a same-group successor alive to normal exit (expected SIGTERM).
Managed Stop now checks the tracked PID and individual matching loaders
in the same group. The fixture covers overlap and a separate group using
the identical executable. Two full launcher runs also caught a transient
same-path PID (52288 vs 52287 and 52757 vs 52756). Recheck candidates at
scan end before discarding alternate matches. `launcher-green.log`: 170
passed, 1 ignored. Clippy all targets `-D warnings`, fmt check clean.
Release CLI 97 + 4 including signed 1→0, lock and interruption fixtures,
OS 264, harness 40 passed (existing ResourceWarning).

Second handoff: `reverse-red.log` reproduced another stale PID when the
cached loader was itself the successor (not its group leader). Retain the
observed group alongside live PIDs on launch, open and polling in
`flows/{play,start,state,tick}.rs`. Recheck group and executable, never
signal a group. Extended subprocess fixture green for stale 0→1, overlap
and stale 1→0. Debug suite and clippy passed (`*-final.log`).
