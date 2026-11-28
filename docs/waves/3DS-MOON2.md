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

(filled in as the work lands)
