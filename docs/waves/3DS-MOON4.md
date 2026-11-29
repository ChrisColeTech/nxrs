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

C-37 is fixed. Moon now plays its opening past the professor's introduction, the name entry ("So, you go by
...?"), Kukui with Rockruff, and into the 3D opening cutscene (Aether Paradise, Lillie, the moonlit field, the
player's new house). It runs 90/90 steps with no jump to 0. On a fresh save there is no Game Freak logo or title
before this: the boot goes straight to the language choice and then this opening, which is not finished by the end
of the scenario (315 s).

### C-37: the cause (diagnosis)

1. **The pinned contradiction resolved.** With SeqEditor interpreted, the jump went away, which looked like a
   translation defect. Bisecting by function (`RUNTIME3DS_INTERP_CRO=SeqEditor:lo-hi`) showed that both copies of the
   step loop (`0x218`, `0x3B0`) "cured" it. The trace showed why: the interpreted `blx r3` at `0x454` changed
   nothing (r0-r3 and lr the same at `0x458`). The interpreter ran ARM `blx rm` as a no-op, so the listener was
   never called (C-38). After fixing that, **all four CROs interpreted still jump to 0**: not a translation defect.
2. **The last code before the jump** (`RUNTIME3DS_RING`, `20261128-210802-moon3ds`): SeqEditor `0x3B0` calls the
   listener `0x30000c60` (vtable `0x6d5594`, slot 2 = SequencePlayer `0x193EC`) with (sequence `0x30043fa0`, event
   at sp). The event's type is `0x5D` and `[event+4]` is 0, so `0x1979C..0x197B8` loads `r3 = [0x803fe14 + 0x5D*4]`,
   pops its frame, sets r0 = the sequence and r1 = `[listener+0xc]` (`0x300003bc`) and does `bx r3`. lr stays
   SeqEditor's `0x6b2458`, which explains MOON3's "tail jump".
3. **The null pointer:** `table[0x5D]` at `0x803ff88`, in SequencePlayer's .data buffer (`0x803fe10`), slot
   .data+`0x178`, file `0x2B654`.
4. **Who should fill it:** internal relocation ABS32, symbol segment 0 (code), addend `0xC47C` -> `0x6c25fc`.
   Azahar (and our port) applies .data relocations in the module image's old .data (file `0x2B4DC`). The title then
   copies .data from there into its .data buffer. SequencePlayer's fix is `0x29000`, so the old .data lies in the
   cropped tail, which LoadCRO hands back to the title. On the hardware the module and the title's buffer are one
   memory (an alias), so the title finds the relocated words in its buffer. `map_copy` makes them two memories,
   and the crop unmapped the module's tail ("the buffer's tail was never touched"). The title therefore copied
   the file's raw words, which are 0 for every relocated slot (129 internal relocations target this .data).

### Built

| item | change |
|---|---|
| C-37 | `ldr_ro::crop`: LoadCRO's crop writes the module's tail back to the title's buffer before unmapping (the alias the hardware has) |
| C-38 | `interp/arm.rs`: BX/BLX(2) matched on bits[7:4] in {0001, 0011}; `blx rm` links and jumps |
| D27 | `prof::is_hint`: only a start in the exe's code (`State::Code`) is recorded (`note_interp`); `merge_hints` drops an earlier file's lines that fail the same check; front3ds merges once per run even with nothing interpreted |
| diagnostics | `RUNTIME3DS_INTERP_CRO=<name>[:lo-hi],...` (a CRO's functions to the interpreter at placement), `RUNTIME3DS_RING=1` (the last 96 interpreted instructions, printed at a jump below the exe), a wider null-jump line (r4-r8, sp and their words) |
| scenario | moon3ds types a name on the keyboard (touches), confirms it, and goes on through the opening; route checks `opening_1`, `name_entry`, `after_name` (and `language`/`confirm` re-taken from the same run) |

### Tests

- os3ds `ldr_ro::tests::the_cropped_tail_goes_back_to_the_buffer_with_the_modules_bytes`: fails without the
  write-back (`left: 0, right: 0x6c25fc`), passes with it.
- runtime3ds `interp::tests::blx_register_links_and_jumps`: fails before (`Next`, no link), passes after.
- runtime3ds `prof::tests::only_starts_in_the_exes_code_are_hints` (new API; low memory, exe data and CRO code
  refused, an earlier file's garbage dropped); `merging_drops_an_even_line_with_a_thumb_twin` adapted.
- translator3ds `hints::tests::a_hint_outside_every_func_starts_one` gains D27's case: starts below, past and
  outside the text seed nothing.
- `cargo test --release -p runtime3ds -p os3ds -p translator3ds -p front3ds -p gpu3ds`: all pass;
  `py -m unittest scripts.test_play`: OK. No shared crate changed.

### Runs (this worktree's `build\play\`, GPU 1)

| run | engine / env | result |
|---|---|---|
| `20261128-204443` | SeqEditor interpreted + trace | no jump (the C-38 no-op; the listener never called) |
| `204826`, `205019`, `205147` | `0x3B0`, `0x7F0`, `0x7F0-0xC90` interpreted | the jump (from `0x218`'s call site when `0x3B0` is interpreted) |
| `205315`, `205445` | `0x180-0x7F0`; `0x218`+`0x3B0` | no jump (the C-38 no-op) |
| `205724`, `205938` | SequencePlayer handler traced, SeqEditor compiled / interpreted | handler entered 111 times / never: exposed C-38 |
| `210512` | + C-38 fix, all four CROs interpreted | **the jump stays**: not a translation defect |
| `210802` | + `RUNTIME3DS_RING` | the path to `table[0x5D]` |
| `211437` (full) | + C-37 fix | 88/88, no jump; Kukui at 105 s, the name entry at 147 s; the old scenario then confirms an empty name |
| `212133` (full) | + name typing | 90/90: name accepted, Kukui + Rockruff, the 3D opening |
| `212855` (full, final) | + D27 | 90/90, 26.6 FPS over [60, 400] s (5% low 20, min 15) while 3D cutscenes run; `discovered.tsv` 1372 -> 58 lines at 0.33 s (all exe starts); route references taken |

The 30.4 FPS baseline window was the 2D language screens; this window is mostly the 3D opening, so the
numbers are not comparable. Nothing else ran on GPU 1 as far as I know. No other wave's activity is known.

### Sheets read

- `211437`: language choice, confirm, saved (as before); 105 s Kukui with a Poké Ball, "Such mysterious
  creatures!"; 147-323 s the name entry ("Your name?", keyboard), later "You can't enter that name." (empty name).
- `212133` / `212855`: the same up to 105 s; 150 s "Your name?" with the keyboard; 153 s "Sssuuubbb" typed (each
  touch typed three times: C-40); 157 s "So, you go by Sssuuubbb?" Yes/No; 178 s Kukui with Rockruff and the
  player's portrait, "Can't wait to see you in person then, cousin!". `212133` 220-313 s: Aether Paradise at
  night, Lillie running (rainbow shimmer), a white flash, the moonlit field. `212855` 220 s: Aether employees in
  daylight, one figure a flat gray silhouette (C-42, suspected); 261 s Faba close-up; 303 s the moonlit field;
  313 s the player's new house at night. Bottom screen black during the cutscene.

### Unproven / next

- C-40 (a touch typing three times), C-41 (nwm::UDS), C-42 (gray silhouette, one shot), C-39 (bad-word archive
  not served; not blocking).
- Game Freak logo and title screen: not on this boot path. A second boot from the saved game would show them, but
  the scenario runs on a copy of the save, so that needs a scenario that saves first (the opening ends in a save).
- D23 (hints in CROs): no CRO code is interpreted in a normal run (0 interpreter entries in `212133`). D27 now keeps
  CRO starts out of the hints file. Seeding CROs would need module-relative hints.
