# MKW-FLICK — Mario Kart World objects drawn in exactly one frame (scenery flicker)

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-mkwflick`,
branch `mkwflick` (base `gameplay-harness` `895c4b4`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart
World only, GPU 1 (`--env NXGFX_GPU=1`). Deadline 5 h.

Starting point: `docs/waves/MKW-TEXLIFE.md` "Unproven" (one-frame scenery pops in `20261128-112438-base-span`, pond
shrubs in present 8880, and `-120448-fix-span3`, ridge cacti in 14315; main checkout's `build/play/`).

## What the evidence shows (read before any code)

- The span frames (TEXLIFE scratch, every present of 284-298 s) show far more than one pop per span. Over the ridge
  (`fix-span3`, presents 14310-14320) the cactus by the Squid sign is drawn in 14312, 14315, 14318 and 14320 and missing
  in the frames between; the cactus by the Luigi sign is drawn 14307-14313 and then gone. Shrubs by the pond
  (`base-span` 8874-8885) come and go the same way. The `pops.py` block rule (10x10 blocks of a 640-wide frame)
  catches only the largest of them.
- A cheaper count: green pixels per present (cacti and shrubs are the only green in the desert), one-frame spikes and
  dips of more than 15 %. `fix-span3`: 6 spikes and 6 dips in 73 presents. Kept in the scratchpad as `green.py` /
  `spikes.py`; used as the flicker count of this wave beside the pictures.
- nxnative (`dm/games/0400C3F00006E000/README.md`, "Vanishing scenery"; `docs/reference/shaders.md`, "A store only a
  dispatch's first invocation makes") names MKW's scenery-list programs: **`2ce9071c2f22d74f`, `5fea9b7ddb30e8a8`
  (64x1) and `0823b08c2027a38d` (8x8)**, whose lists the culling program `e04783bda5a52269` reads through an
  **indirect** dispatch. None of the three is among the seven programs MKW-TEXLIFE's `spvfix::first_store` splits
  (`811ae21f81975fcb`, `c5e9da99764f162e`, `9d65b36d2c14177f`, `a52144763f3f4d33`, `4e584bc1f755b0ed`,
  `58e8019eed2841fc`, `72dceb17d1742e6f`; run logs list only those as split).
- Why the recogniser misses them (nxrs's SPIR-V, `spirv-dis` of the build's `shaders/spv/`):
  - their test is `-lid.x == wg.x << 6` (`OpNot` + 1 against a shift), not `wg.x * 64 + lid.x == 0`;
  - `0823b08c2027a38d` tests `wg.z == 0 && -lid.x == wg.x << 3 && -lid.y == wg.y << 3` (a conjunction, three axes);
  - `2ce9071c2f22d74f` / `5fea9b7ddb30e8a8` store a value set under the same guard (`cp_s0[2] = cp_s0[3] = 1`, the
    culling dispatch's y and z), not a literal constant; `first_store_find` gives up at the first such store.
  - The reset: `cp_s0[0] = 0` (the list count, `OpAtomicIAdd` later), `cp_s0[1] = 0` (`OpAtomicUMax` later).

## Hypothesis

(c) of the brief, in a program the first split does not reach: the scenery-list rebuilds race their own counter reset,
so a rebuild loses entries at random; the culling then draws from a short list until the next rebuild, a few frames
later. That is objects drawn in one frame (the frame after a good rebuild) and missing in the frames around it.
**Disproof:** after the three programs are split (their logs say so and the split counter rises), the span runs over
the same dense stretches show the same count of one-frame green spikes / dips and the same pictures. Then (a), (b),
(d) of the brief are next: the indirect counts and arguments of the scenery draws compared between two consecutive
presents with a pass dump.

## Plan

1. `spvfix::first_store` (no behaviour change for the seven programs it splits today):
   - the test recognised as a conjunction of per-axis zero tests: global index `wg * size + lid` (or with a shift),
     `-lid == wg * size` (`OpSNegate`, or `OpNot` + 1), `GlobalInvocationId`, `(idx.x | idx.y) == 0`, and `wg == 0`
     for an axis one invocation wide; every axis with more than one invocation must be tested. The form becomes the
     mask of the tested axes;
   - a guarded store of any value the preamble computes (part 1 runs the same preamble in the same first workgroup, so
     the value is the one the dispatch's first invocation would store).
2. `exec::dispatch_guest`: the split for every dispatch of such a program: a direct one runs part 1 over one workgroup
   on the tested axes and the dispatch's own count on the others; an indirect one runs part 1 from the same (clamped)
   record (its other workgroups fail the test and return at once), a barrier, then part 2 as the dispatch. Counted
   (direct, indirect).
3. Tests: fixtures shaped as `2ce9071c2f22d74f` and `0823b08c2027a38d` that the current recogniser rejects (fail
   before), split after; the existing tests unchanged; `first_store_folder` over the build's SPIR-V with `spirv-val`.
4. Runs (GPU 1): baseline (library build of the base) span runs over the dense stretches + `mkw`; after: two span runs,
   `mkw-pop --faults`, `mkw`; flicker counts, FPS, peak memory.

## Files expected

- `src/graphics/src/vk/spvfix.rs` (recogniser, tests)
- `src/graphics/src/vk/exec.rs` (split for indirect and any shape; counters)
- `src/graphics/src/vk/shader.rs` (form as a mask, log line)
- `src/graphics/src/vk/image.rs` only if the census line carries the new counter
- `docs/env_switches.tsv` only if a switch's text changes
- this document
