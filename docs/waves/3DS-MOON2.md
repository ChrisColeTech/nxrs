# 3DS-MOON2 - Pokémon Moon (.cia) past its boot loop to its logos and title

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON2`, branch `3DS-MOON2`, base `16e6d14`
(gameplay-harness). Title: Pokémon Moon (`moon3ds`, library entry "Pokémon Moon", build folder
`P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\nxrs\Pokemon Moon`). GPU: `NXGFX_GPU=1`. Base wave: `3DS-MOON.md`;
issues: `3DS-CIA.md` (C-18, C-21, C-26 and onward). Sonic belongs to W5d: not run here.

## Pinned facts (read before any code)

- **C-21, Thumb half.** `runtime3ds::Process3ds::note_interp` is called with `ctx.r[15]` (even; the mode lives in
  `ctx.thumb`), and `prof::Recorder::hint` stores `address & !1` anyway. `discovered.tsv` therefore has only even
  addresses (all 56 lines of Moon's file), and the next build takes Thumb starts as ARM: the Moon build has
  `f_00101284`, `f_00103E84`, `f_00103ED0`, `f_002FE2AC` (ARM decodes of Thumb code) and no `t_` entry at the
  odd address the dispatcher looks up. The miss sites (`Recorder::record`) are instruction addresses without the
  mode either.
- **C-21, ARM half.** `0x0051085C` and `0x004D0C20` are not entries: `0x0051085C` is an instruction of
  `f_00510800`, a gap-scan "function" whose first words are ASCII (`0x646F4E67` = "gNod", the constructor's
  string data) that runs on into the real constructor. `hints::apply_hints` keeps a hint only when no found
  function *holds* that instruction (`new_functions`), so a hint inside junk adds nothing, and the dispatcher
  still finds no entry there. `0x004D0C20` is the same shape inside `f_004D0C00`.
- **C-18.** Three things make every unit miss the object cache after a hints rebuild: (1) every unit's key
  hashes **all** generated headers (`units3ds` -> `cc::headers_key`), and a new function adds a prototype to
  `functions.h`; (2) the body indexes `recomp_starts[n]` / `recomp_stale[n]` by the function's ordinal in its
  unit, so one new function shifts every later ordinal; (3) files are cut by a running instruction count and
  named by ordinal (`codeNNN.c`), so every later file's contents and name shift.

## Plan

1. **C-21.** Record interpreter starts with the mode bit (`r15 | thumb`), keep it in the recorder; keep miss
   sites out of the hints (they are instruction sites, not starts, and carry no mode; they stay in the hot set).
   When the runtime merges the hints file, drop an old even line whose odd twin this run recorded (the old files
   carry the mode-less lines). `apply_hints`: a hint becomes a function start unless a found function already
   has it as a **label** (a way in the dispatcher sees) in its mode, not merely as an instruction. Tests in
   translator3ds (the junk-function shape) and runtime3ds (Thumb bit recorded).
2. **C-18.** Code files stable under an inserted function: each file declares the names it uses instead of
   including the unit's `functions.h`; the stale/start index is `recomp_first_<file> + k` (one `extern const`
   per file, defined in `entries.c`), not the unit ordinal; files are cut at content-defined boundaries (a hash
   of the function's entry, between a minimum and a maximum size) and named after their first function; units3ds
   keys each object by the headers that file actually includes; the generator removes C files it no longer
   writes. Test: a synthetic program generated with and without an extra function changes only the file that
   holds it (plus `entries.c` and the headers).
3. One full rebuild (new file names: everything compiles once), `play.py moon3ds`, read report + sheets. Then
   the hints rebuild measured (units compiled, seconds) against C-18's 527/527 (441 s).
4. **C-26** with the interpreter out of `0x51085c`: does `0x5910521` remain? Trace and fix the real defect.
5. Push towards logos/title; each new gap gets a C-row.

## Expected files

| File | What |
|---|---|
| `src/runtime3ds/src/{lib.rs,run.rs,prof.rs}` | hints with the mode bit, merge rule |
| `src/front3ds/src/lib.rs` | the merge through prof's rule |
| `src/translator3ds/src/hints.rs` | label-based ownership |
| `src/translator3ds/src/codegen/mod.rs`, `gen.rs`, `tests/synthetic.rs` | stable chunks |
| `src/cli/src/pipeline.rs` (3DS branch: `units3ds`) | per-file header keys |
| `src/os3ds`, `src/gpu3ds`, `src/runtime3ds/src/interp` | whatever C-26 and later stops prove |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | moon3ds only |
| `docs/waves/3DS-CIA.md` | the C-table |
| this document | plan and outcome |

## Outcome

Moon now boots past C-26 with no interpreter in its path, formats its save data and creates its ExtData itself,
and runs the whole `moon3ds` scenario at its 30 FPS target (88/88 steps, 0 guest faults). What it presents is one
flat gray on both screens: the furthest boundary is now rendering (C-30, open).

### Commits (branch `3DS-MOON2`)

| commit | what |
|---|---|
| `8491490` | C-21 (hints keep the Thumb bit, miss sites out, merge rule, label-based ownership) + C-18 (stable code files, per-file header keys) + this doc's plan |
| `20910c2` | the gen key includes `codegen::LAYOUT` (a changed generator never reuses the last one's C) |
| `27cb602` | C-27 fs GetFormatInfo / FormatSaveData |
| `ede0bfa` | C-28 ExtData format info, CreateExtSaveData / DeleteExtSaveData |
| `1c48d0c` | C-26 the Thumb interpreter's swapped register fields, high `add` flags |
| `16a76e4` | C-29 OpenArchive refuses unformatted save data / missing ExtData |

### C-21: cause and fix

Two causes, both proven on Moon's build. (1) `run.rs` recorded interpreter starts as `r15` (even; the mode is
`ctx.thumb`) and `Recorder::hint` cleared bit 0 again: all 56 lines of `discovered.tsv` were even, and the build
made ARM decodes of Thumb code (`f_00101284`, `f_00103E84`, `f_002FE2AC`, ...) while the odd address the
dispatcher looks up stayed unmapped. (2) `hints::new_functions` called a hint "owned" when any found function
held that instruction: `0x0051085C` was an instruction of `f_00510800`, a gap-scan function whose first word is
`0x646F4E67` ("gNod", the constructor's string data) and which runs on into the constructor, so the hint added
nothing and `0x51085C` had no entry. Fixes: `note_interp(r15 | thumb)`, the recorder keeps bit 0 and writes only
starts (miss sites are mode-less instruction sites; they stay in the hot set), `prof::merge_hints` drops an old
even line once its Thumb twin is recorded (so the old files heal themselves), and a hint is owned only when a
function has it as a **label**. After the first build `0x51085C`/`0x4D0C20` are entries; after one run and one
hints build, the run `20261128-180813-moon3ds` interpreted **0 blocks**.

### C-26: cause and fix

With the Thumb starts recompiled the loop and every guest fault were gone, which put the defect in the Thumb
interpreter; a golden test of the formatter's own code (putc `0x101284`, getc `0x2fe2ac`, the clear loop at
`0x103ea6`) failed. `interp/thumb.rs` swapped the register fields of format 4 (alu: Rm is bits 5:3, Rdn bits 2:0)
and formats 9/10 (ldr/str/ldrb/strb/ldrh/strh immediate: Rn bits 5:3, Rt bits 2:0). putc's `strb r0, [r2]` stored
r2's byte at the address in r0, the character: `0x5910521` is a character value, not a pointer, and the reads at
`0x1000000f` came from the same swap. The earlier golden `cmp r4, r2` checked only Z, which a swap keeps. The
high-register `add` also set NZCV (ARMv6 Thumb ADD (4) leaves them). Interpreted Thumb code anywhere (Sonic
included) now runs right.

### C-18: before and after

| build | units compiled | compile | whole build |
|---|---|---|---|
| before (3DS-MOON, 7 hints) | 527 / 527 | 441 s | ~7.5 min |
| one-time layout change (new file names) | 475 / 475 | 335 s | 5 min 37 s |
| hints build, 56 hints (Thumb bits now) | **6 / 475** | **5.2 s** | **31 s** |
| hints build, 57 hints | **3 / 475** | **4.0 s** | ~30 s |

Causes: every object's key hashed all generated headers (`functions.h` changes with any new function); bodies
indexed the stale/start arrays by the unit-wide ordinal; files were cut by a running count and named by ordinal.
Now each code file declares the names it uses, indexes `recomp_first_<file> + k` (one `const` per file in
`entries.c`), is cut where a function's entry hashes to a cut (2.5k-10k instructions, never across units) and is
named after its first function; `units3ds` keys each object by the headers its file actually includes; stale C
files are removed. What is left: translating still regenerates all C (~24 s).

### Runs (this worktree's `build\play\`)

All on GPU 1, each after no other game and no GPU Chrome had been running for 60 s (other waves' Sonic and OoT
ran between them).

| run | engine | result |
|---|---|---|
| `20261128-180644-moon3ds` (probe, 60 s) | C-21 first build | `0x51085C`/`0x4D0C20` no longer interpreted; the loop over `0x5910521` remains (Thumb starts still ARM in this build), 6.1M interpreted blocks |
| `20261128-180813-moon3ds` | + hints build (Thumb bits) | **0 interpreted blocks, 0 guest faults**; new stop C-27 (`fs 0x0845`, then `err:f Throw`) |
| `20261128-181258-moon3ds` | + C-27 | 2 frames; save data "not formatted"; stop C-28 (ExtData format info) |
| `20261128-182449-moon3ds` | **invalid**: the relink did not run (slips) | old DLL |
| `20261128-182709-moon3ds` | + C-28, C-26 | no fs gap; both archives "not formatted", halt loop `0x3e9fb0`: C-29 |
| `20261128-183350-moon3ds` | + C-29 | **completed**, 88/88 steps, 325 s, **30.4 FPS** (5% low 30.0, min 20.8), 9816 frames; every shot flat gray: C-30 |
| `20261128-184504-moon3ds` (final) | + 57-hint build | **completed**, 88/88, 325 s, 30.3 FPS (5% low 29.8, min 19.0), 9799 frames, **0 interpreted blocks, 0 guest faults** in the whole run, no gap after 1.5 s; sheet-1/2 the same flat gray (C-30) |

report.md of `20261128-183350-moon3ds`:

```
# moon3ds: completed
- ran 325.3 s, steps 88/88
- exit: normal exit
- FPS in [60, 400] s: mean 30.4, 5% low 30.0, min 20.8 (target 30); 9816 frames
| red | 1 | 0 | 0.5 | 0.5 | - | `[RED] audio: no output device (no default output device): ...` |
| gap | 3 | 0 | 1.5 | 1.5 | - | `3ds gap: apt: AppletUtility 0x7 has no applet manager behind it (answered 0)` |
| interp | 8 | 0 | 2.5 | 2.5 | 0 / 8 at 3 s | `frames 16-34: 8 interp` |
```

The fs story in that run.log: `GetFormatInfo 0x4: not formatted`, `OpenArchive ExtData: not created`,
`FormatSaveData 512 blocks, 1 dirs, 1 files`, `CreateExtSaveData media 1 id 0x1648: 15 dirs, 829 files`,
`GetFormatInfo 0x6: 0x0 bytes, 15 dirs, 829 files`, then the save files are created and written.

### Sheets read

- Every earlier run's sheet: black (one or two presents).
- `20261128-183350-moon3ds` sheet-1 and sheet-2 (14 shots, boot through opening 6 and end) and the full-size
  `08-opening_1.png`: both screens one flat gray (the bottom screen's side bars black), the same in every shot.
  No logo, title or menu is visible, though the gfx reply shows 16,964 draws executed in 2,642 passes and 2,643
  display transfers by 45 s. The FPS is the presented rate of those gray frames; no route check applies (nothing
  drawn to check against, so `checkpoints.json` has no moon3ds reference yet).

### How far Moon got

Boot through every service handshake, RomFS, CRS mapping, save data format and ExtData creation, writing its first
save files, then its main loop at 30 FPS for 5 minutes with both screens presenting, at the target frame rate, with
no guest fault, no interpreter in the hot path, and no service gap after 1.5 s. Not visible: anything it draws (C-30).
Whether the presses (Plus, A) advanced anything cannot be told from the gray screens.

### Unproven / next

- **C-30** (owner: the next 3DS GPU wave, after W5d, which owns gpu3ds now): a render-target and texture dump of
  one logo draw; the textures' averages are ~0 (I4/A4/ETC1A4), so first whether their memory is written before the
  decode, then the decode and the quad positions.
- Hints inside CROs are still dropped by `apply_hints` (it seeds the exe only); Moon has not loaded a CRO yet.
- OpenArchive's new refusals change Sonic only for an empty save folder (its existing save counts as formatted);
  Sonic was not run (W5d's title). The interpreter fix changes any interpreted Thumb code in Sonic (for the better).
- Translate still regenerates all C on a hints build (24 s).
