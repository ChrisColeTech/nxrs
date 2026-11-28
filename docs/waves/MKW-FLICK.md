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

## Results

### The hypothesis above was wrong (first-store split built, flicker unchanged)

Built as planned (`01438a8`): `spvfix::first_store` now also splits `2ce9071c2f22d74f`, `5fea9b7ddb30e8a8`,
`0823b08c2027a38d` and `3aa955bf42b91d65` (11 MKW programs, both parts `spirv-val` clean; 12,935 indirect splits in
`fl-fix-span1`). The flicker did not move: `20261128-125149-fl-fix-span1` had 16 green spikes and 24 dips in 110
presents (baseline `-122819-fl-base-span1`: 13 and 6 in 107), with bushes by the road on and off every other present.
The split is kept as a correctness fix (the race is in the program; nxnative measured half a rebuild lost on Apple
GPUs), its visible share on NVIDIA unproven, as MKW-TEXLIFE's.

### The cause: indirect draws' base instance (found with `NXGFX_INDIRECT_LOG`)

A diagnostic (`indlog.rs`, `NXGFX_INDIRECT_LOG=<from>-<to>`) logs every indirect draw's and dispatch's arguments as the
GPU reads them (read back after the clamp), every direct draw, mesh draw and dispatch, and with
`NXGFX_INDIRECT_LOG_WATCH` a program's storage headers. Runs `-130204-fl-diag-indlog`, `-131214-fl-diag-watch`,
`-132347-fl-diag-direct` (span shots of the same seconds):

- The culling's inputs are the same every frame (`e04783bda5a52269`: list count 741, 12 groups, the same list words,
  its output zeroed before it), the camera banks move smoothly. No indirect count and no direct draw's count follows
  the frames where objects appear (counts against green spikes / dips: no draw kind matches more than 2 of 11).
- What does follow them: **the shrub colour draw** (`def3f05b1930ac56`, the shader MKW-RENDER named) **always has 68
  instances, but its record's `firstInstance` alternates between 13 and 50-56** (`-132347-fl-diag-direct`, presents
  10141-10148: 13 in 10141 / 43 / 45 / 46, 50-56 in 10142 / 44 / 47 / 48, the frames with more shrubs). The culling
  allocates each kind's place in the shared instance list on the GPU, in no fixed order.
- The vertex shader reads its instance as `InstanceIndex - BaseInstance + c0[0x644]` (`vp_c0[100].y`). NVN's
  indirect draw macros write the record's base instance into c0 0x644 (eden-nx2 `macro.cpp`); nxrs builds c0 on the
  CPU (`exec::c0_bytes`) with the draw's CPU-side base instance, **0 for an indirect draw**. So every indirect
  scenery draw read the first instances of the shared list, whatever kinds the GPU had put there that frame: shrubs
  drawn at cactus or rock places, cacti and bushes in one frame and gone the next. 139 MKW vertex shaders read the word
  (65 with a `BaseInstance` variable, 74 without).
- mkw-recomp fixed the same in its translator (`sm86/translate/glsl/core.py` `const`: a VS's c0 0x644 is
  `gl_BaseInstance`; "139 VS add it to InstanceId; on indirect draws the trees' VS read the first instances' matrices
  and materials"). Ryujinx has the same rewrite (`DrawParametersReplace`), off in nxrs's translation.

### Built

- `spvfix::draw_params` (`71db4d4`): in a vertex shader, a load of c0's word 0x644 becomes a load of the
  `BaseInstance` built-in (equal to c0's value for a direct draw: `cmd_draw*`'s `firstInstance` is the same
  `base_instance`); a module without the variable gets it (DrawParameters capability, Input int pointer, interface).
  Applied in `Shaders::build` before reflection; `NXGFX_DRAW_PARAMS=0` off. 139 MKW vertex shaders, 213 reads, all
  rewritten modules `spirv-val --target-env vulkan1.3` clean. MKW reads no base vertex (c0 0x640).
- `NXGFX_INDIRECT_LOG` / `_FILE` / `_WATCH` (diagnostic, kept: the way this was found), rows in `env_switches.tsv`
  (plus `NXGFX_FIRST_STORE`, missing since MKW-TEXLIFE).

### Tests (`cargo test --release -p graphics --lib`: 339 passed, 8 ignored)

- `spvfix::draw_params_tests::the_driver_banks_base_instance_reads_the_draws_own`: the shrub shader's shape; the c0
  0x644 load becomes `OpLoad BaseInstance` + bitcast, c0 0x640 stays.
- `...::a_module_without_base_instance_gets_one`: variable, decoration, interface entry and capability added.
- `...::other_banks_and_stages_are_left_alone`: another bank, a fragment shader.
- `...::draw_params_folder` (ignored, opt-in): every vertex module of a folder, for `spirv-val`.
- `spvfix::first_store_tests::the_scenery_lists_reset_is_split_off` (the 64x1 negated-index form with a value set
  under the test; the 8x8 three-axis conjunction; without the y test not split), `exec::first_store_groups_tests`.
- New passes, so no failing-before state of the tests themselves; the before/after is in the runs.

### Verified (GPU 1, worktree `build/play/`)

Flicker count: green pixels per present (the desert's only green is shrubs and cacti), one-present spikes over +15 %
and dips under -13 % against both neighbours (scratchpad `green.py` / `spikes.py`), read with the pictures.

| run | build | what | spikes / dips (presents) | FPS / 5 % low (window) | peak MB | route |
|---|---|---|---|---|---|---|
| `20261128-122819-fl-base-span1` | base | span 284-298 | **13 / 6** (107) | (span) | 19,395 | on |
| `20261128-123921-fl-base-mkw` | base | `mkw` | - | 45.4 / 32.4 | 18,343 | 3/3 on |
| `20261128-125149-fl-fix-span1` | first-store only | span 284-298 | 16 / 24 (110) | (span) | 18,892 | on |
| `20261128-134257-fl-fix2-span1` | both fixes | span 284-298 | **0 / 1** (94) | (span) | 18,942 | grid on; timed out 2 steps short (span frames) |
| `20261128-135030-fl-fix2-span2` | both fixes | span 270-284 | **1 / 0** (92) | (span) | | 2/2 on |
| `20261128-140139-fl-fix2-mkw` | both fixes | `mkw` | - | **55.2 / 47.5** | | 3/3 on |
| `20261128-135606-fl-fix2-pop` | both fixes | `mkw-pop --faults` | - | invalid: three OoT runs of other waves on the machine | | 2/2 on |
| `20261128-140751-fl-fix2-pop2` | both fixes | `mkw-pop --faults` | - | **47.6 / 34.7** (TEXLIFE: 47.8 / 35.5 base, 46.4 / 36.0 after) | 20,526 | 2/2 on |

Run peaks: `mkw` 18,343 (base) -> 18,893 MB; spans 19,395 (base) -> 18,942 / 18,876; `mkw-pop --faults` 20,526 (no own
base run of it; TEXLIFE's 18,366-18,562, the audit's 20,140). The machine was shared throughout (OoT and 3DS waves'
runs and builds); `fl-base-mkw` ran beside an OoT run and cargo builds, so the `mkw` gain is not attributed.

`fl-fix2-pop2` read: sheets on route, the fault captures are the known set (timestamp-query red line, boot ID 0
stand-in, opening and course-intro white areas that stay: `fault-05-p5109` is the intro flyover's sunlit roof). New in
both after-fix `--faults` runs: one burst of gate give-ups in the period ending ~219 s (the race intro; 2,227 asks at
`image.rs` `tex_gpu_written`, against ~60 in other periods and in TEXLIFE's runs), none in the race window; not in the
after-fix `mkw` run. Not explained (see Unproven).

## Unproven / next

- At full speed: the spans run at ~5-8 FPS (a PNG per present); the count was not taken at the game's own speed.
- The gate burst at the race intro in `--faults` runs (above): whether the correct instances make images new there
  (other textures now drawn), or the fault copies; a `mkw-pop` without `--faults` on this build would separate them.
- The first-store split's visible share on NVIDIA (kept as a correctness fix, as MKW-TEXLIFE's).
- Other titles: the rewrite applies to every Switch 2 vertex shader that reads c0 0x644 (mkw-recomp does the same);
  only MKW was run. Base vertex (c0 0x640) and draw index (0x648) are still read from the CPU's c0 (0 / unset); MKW
  reads neither.
- Task / mesh shaders reading c0 0x644 are not rewritten (mkw-recomp leaves them too).

TEXLIFE's spans for comparison (same rule): `-120448-fix-span3` 6 / 6 in 73; `-112438-base-span` (the pond, little
green) 0 / 2 in 111.

Pictures: before, the shrub on the cliff edge by the Red Shell sign is drawn in presents 10240, 10243, 10246 only
(`fl-base-span1`), the Squid-sign cactus in 14312, 14315, 14318 only (`fix-span3`); after, the same stretch
(`fl-fix2-span1`, 13095-13188) shows the cacti in every present and no shrubs coming and going. There are fewer shrubs
on the sand slopes than before: the extra ones were other kinds' instances drawn with the shrub mesh (mkw-recomp: "trees
out of place").
