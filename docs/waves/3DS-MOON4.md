# 3DS-MOON4 - Pokémon Moon past its opening crash (D26 / C-37) toward the Game Freak logo and title

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON4`, branch `3DS-MOON4`, base
`34a1ee6` (gameplay-harness). Title: Pokémon Moon (`moon3ds`, library entry "Pokémon Moon", build folder
`P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\nxrs\Pokemon Moon`). GPU: `NXGFX_GPU=1`. Base wave: `3DS-MOON3.md`;
issue rows D26, D27, D23 (`32-REMAINING-WORK-PLAN.md`), C-37 onward (`3DS-CIA.md`). Sonic is not run here.
Baseline: MOON3's final run `D:\Projects\RecompLauncherEngine\build\play\20261128-201534-moon3ds` (30.45 FPS over
[10, 65] s, the stop at 68 s).

## Pinned facts (read before any code)

- SeqEditor (module m094, at `0x6b2000`) function `0x3B0` is a sequence-step loop over `this = r4`:
  `[r4]` = the sequence data, `[r4+4]` = the cursor into it, `[r4+0xc]` = the frame, `[r4+0x20]` = a listener
  object. Each pass: `bl 0x7F0` (next event into `sp`), then `r0 = [r4+0x20]; r1 = [r0]; r3 = [r1+8]; r1 = r4;
  r2 = sp; blx r3` (0x43C..0x454), then the cursor moves on (0x458..0x46C, `bne 0x410`).
- At the jump to 0 (`20261128-202124-moon3ds`): r0 `0x30043fa0`, r1 `0x300003bc`, r2 = sp, r3 = 0, lr
  `0x6b2458`. r2 = sp and r3 = 0 match this `blx` itself (not a tail jump inside the callee: MOON3's lead is
  disproved by the registers).
- But the objects are the wrong way round for that call. `0x30043fa0` has the layout of the sequence object
  (`[0]` = `0x30043ff4`, the `"SESD"` data; `[4]` = `0x300440f0`, a cursor 0xFC into it; `[0xc]` = `0x4d1`, a
  frame), and `0x300003bc` is a C++ object (vtable `0x6d4c9c` in SequencePlayer's rodata). So the listener
  slot `[r4+0x20]` held the sequence object (or the sequence object pointer was used as a listener). The vtable's
  slot 2 (`0x6d4ca4` -> SequencePlayer `+0x16ac`, internal relocation type 2, addend `0x152c` in segment 0) is a
  getter `ldr r0, [r0, #0xa0]; bx lr`: its relocation is right.
- The dump's `[0x300003bc + 0x20]` reads 1, not `0x30043fa0`, so the dump and the loaded value disagree: either
  r4 at 0x43C was not `0x300003bc`, or memory changed. Not settled by reading: needs an instruction trace.
- Ruled out (MOON3): CRO linking (all imports resolved), skipped relocations (0), the one uncompiled exe start.
- D27: Moon's `discovered.tsv` holds 65 addresses of C-37's walk (`0x0`, `0x4000`, ...). The translator already
  drops hints outside the exe's text (`hints::apply_hints` retains `text.contains`), but the runtime records them
  and `prof::merge_hints` keeps an earlier file's lines forever.

## Plan

1. **Diagnostic: SeqEditor's code through the interpreter with a trace.** `RUNTIME3DS_INTERP_CRO=<names>` makes
   the named CROs' recompiled functions stale when placed (`Library::force_stale` on the module's unit), so the
   interpreter runs them; `RUNTIME3DS_TRACE=<lo>-<hi>` prints each interpreted instruction with registers. One run
   answers two questions: does the jump to 0 survive interpretation (data/service/loader cause) or go away (a
   translated-code defect, D23's question), and exactly which instruction loaded which pointer from where.
2. Follow the trace to the writer of the wrong listener / sequence pointer (a watched write if needed), find who
   should have filled it, fix the cause in source, with a test.
3. **D27.** The recorder keeps only starts inside the exe's mapped code (`Kind::Exe`); the merge drops an earlier
   file's lines that fail the same check; a test each. The translator's existing drop gets a test of a hint below
   the text.
4. Relink, run `moon3ds`, read the sheets; push on to the logo/title/opening, each new gap a C-row; route checks
   for new screens.

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/services/ldr_ro.rs` | `RUNTIME3DS_INTERP_CRO` at placement (diagnostic) |
| `src/runtime3ds/src/{run.rs,lib.rs,prof.rs,mem.rs}` | the null-jump evidence, D27 recording filter |
| `src/front3ds/src/lib.rs` | D27 merge filter (minimal) |
| `src/translator3ds/src/hints.rs` | D27 test |
| whatever C-37's cause is in (`services/*`, `cro.rs`, `translator3ds/codegen`) | the fix |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | moon3ds only |
| `docs/waves/3DS-CIA.md` | C-37 onward |
| this document | plan and outcome |

## Outcome

(in progress)
