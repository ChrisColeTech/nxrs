# MKW-TEXLIFE — Mario Kart World's textures popping in and out (texture lifetime)

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-mkwtexlife`,
branch `mkwtexlife` (base `gameplay-harness` `eee7231`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart
World only, GPU 1 (`--env NXGFX_GPU=1`). Deadline 5 h.

Starting point: `docs/waves/MKW-AUDIT.md` P1-P3 (mkw-recomp `0c1732a` compared; audit runs
`build/play/20261128-104517-audit-pop1`, `-105124-audit-span2` in the main checkout).

## Hypotheses (from the audit, before any code)

1. **P1, a released texture becomes a silent zero stand-in.** A released image is parked 8 frames (`image.rs`
   `PARK_FRAMES`), then destroyed; `scrub_slots` marks every slot still naming it a placeholder, and
   `exec::tex_view_uncached` returns the zero stand-in for a placeholder slot before `materialize` and the MKW-RENDER
   remake path (`remake_released`), without the stand-in log. **Disproof:** placeholder binds logged as stand-ins
   count zero in `mkw-pop`'s race.
2. **P2, GPU-drawn textures lose their contents after the same 8 frames.** `NXGFX_TEX_WB` is off by default, so a
   destroyed GPU-written image's storage never got its texels; a re-initialisation over the same storage and
   description is "made new" from stale storage (or cleared). **Disproof:** a counter of images made new over the
   identity of a GPU-written image destroyed shortly before stays at zero in the race.
3. **P3, scenery dropped frame to frame** (mkw-recomp `00ae28b`): four compute programs reset an append counter from
   the dispatch's first invocation only. **Disproof:** none of MKW's compute programs in nxrs's translation has the
   first-invocation guarded store ahead of atomics, or the four are never dispatched in the race.

## Plan

1. Measurement (counters, no behaviour change):
   - `exec.rs`: a placeholder bind logs the stand-in line the harness counts (`... a zero stand-in is bound`, fault
     capture included) and counts in a new census counter.
   - `image.rs`: census counters for (a) placeholder binds, (b) GPU-written images destroyed, (c) images made new over
     the identity (storage + description) of a GPU-written image destroyed within the last 600 frames.
2. Baseline on GPU 1 with the counters in: `mkw-pop --faults` and `mkw` (rebuild dist, relink MKW, wait on the PID).
3. Fixes, each only where its counter is non-zero:
   - P1: a bound use of a placeholder slot whose registration is still in `Images::released` goes through
     `remake_released` (as mkw-recomp's `slot_resolve` makes the entry again at any lookup); the stand-in only when
     nothing can be made.
   - P1/P2: released images kept by a byte and count budget instead of 8 frames; GPU-written ones kept until a newer
     image is written over their storage (mkw-recomp `92fe818`), bounded, with the VRAM-pressure eviction intact.
   - P3: map the four programs among nxrs's MKW compute shaders; if the race exists in nxrs's SPIR-V, split their
     dispatches (first workgroup alone with the guarded store, barrier, then the rest), cross-checked.
4. After: the same two runs, sheets read, consecutive-frame capture over the dense-scenery stretch (~285-300 s) if
   needed, pops counted with the audit's `pops.py` rule (scratch copy only).

## Files expected

- `src/graphics/src/vk/exec.rs` (placeholder path, stand-in log, first-store dispatch split if P3 holds)
- `src/graphics/src/vk/image.rs` (counters, park budget, GPU-written keep)
- `src/graphics/src/vk/tables.rs` (only if the placeholder mark needs a change)
- `src/shaders/` (`spvfix`) for P3, if the race exists
- this document

## Results

### Measured (baseline build `8bfa7f1`: counters only; relinked 11:10)

The census line (every 600 frames) now ends with `texture lifetime: placeholder binds N (zero stand-in), pool slots
scrubbed N, GPU-written images destroyed N, made new over a GPU-written image destroyed within 600 frames N;
first-invocation resets dispatched first N`, and a placeholder bind writes the harness's stand-in line.

| run (`build/play/`, worktree) | placeholder binds | GPU-written destroyed | made new over one | notes |
|---|---|---|---|---|
| `20261128-111259-base-pop` (`mkw-pop --faults`) | 0 (whole run) | 38 | 3 (all before 82 s, menus) | race window [245, 290]: +0 / +5 / +0 |
| `20261128-112438-base-span` (span 284-298) | 0 | 32 | 2 (before 69 s) | - |
| `20261128-114616-fix-mkw` (after) | 0 | 39 | 3 | - |

- **P1 ruled out for bound uses:** no bound use of a placeholder slot in any run (0 of 0; the stand-in count is the
  known boot ID 0 only). The remake-before-placeholder change was written, then taken out again (nothing to fix).
  Not covered by the count: a shader that indexes the pool itself reads a scrubbed slot without `tex_view`; the new
  `pool slots scrubbed` count says how many slots were pointed at the stand-in (4,682 in `-114616-fix-mkw`), not
  how many were read.
- **P2 ruled out in the race:** 0 images made new over a GPU-written image destroyed within 600 frames in any race
  window; the 2-3 events are UI render targets in the menus. No park-budget change made.
- **P3 real:** the race exists in nxrs's SPIR-V (`811ae21f81975fcb`: `if (!((idx.x | idx.y) != 0)) cp_s0[k] = 0`
  before `OpAtomicIAdd` on `cp_s0`). Baseline consecutive presents over the desert (`-112438-base-span`, 111 frames)
  have one one-frame pop by the `pops.py` rule, present 8880: **roadside shrubs by the pond drawn in 8880 and missing
  in 8879 and 8881** (objects, not textures).

### Built

- `spvfix::first_store` (P3): finds, in straight-line preamble code of a compute entry point, storage-buffer stores of
  a constant guarded by the exact first-invocation test (`wg.x * LX + lid.x == 0`, form 1, workgroups one high and
  deep; `(idx.x | idx.y) == 0`, form 2, one deep), followed through the translator's function variables, before any
  atomic, barrier, loop, call or other memory write. Part 1 returns right after the last guarded store (a selection on
  a constant true, so the module stays structured); part 2 branches on a constant false around them. Seven MKW
  programs match: `811ae21f81975fcb`, `c5e9da99764f162e` (8x4, form 2), `9d65b36d2c14177f`, `a52144763f3f4d33`
  (32x1), `4e584bc1f755b0ed`, `58e8019eed2841fc`, `72dceb17d1742e6f` (form 1); both parts of all seven pass
  `spirv-val --target-env vulkan1.3`.
- `Shaders::first_store_parts` (variant kind 6) and `exec::dispatch_guest`: a direct dispatch of such a program
  whose shape the form covers runs part 1 as one workgroup, a full barrier, then part 2 with the dispatch's counts
  (sets and push constants stay: one pipeline layout). `NXGFX_FIRST_STORE=0` off. About 2 splits a frame in the race.
- Counters (kept: they are how P1 and P2 were measured, and the stand-in line is now in every report):
  `texlife::*`, `exec::note_stand_in` (the stand-in log shared by both paths), `FIRST_STORE_SPLITS`.
- Not built: the P1 remake-before-placeholder (written, measured unused, taken out) and the P2 park budget (nothing
  to fix: 0 in the race).

### Tests (`cargo test --release -p graphics --lib`: 334 passed, 7 ignored)

- `spvfix::first_store_tests::the_first_invocation_reset_is_split_off`: a module shaped as `811ae21f81975fcb`
  (function variables, the 8x4 test, a guarded assignment, the guarded reset, an atomic): form 2; part 1 has the
  constants and a return after the reset's merge; part 2 branches on false around the reset only.
- `...::other_programs_are_left_alone`: a shift that does not match the workgroup height, a workgroup two deep, and a
  store block's variable read later are not split.
- `...::first_store_folder` (ignored, opt-in): both parts of every matching module of a folder, for `spirv-val`.
- `image::texlife::a_new_image_over_a_destroyed_gpu_written_one_is_counted_within_the_window`.
- The split has no test that fails without it at the dispatch level (it needs a device); the SPIR-V tests fail
  without `first_store`.

### Verified (GPU 1; worktree `build/play/`)

| run | build | FPS / 5 % low (window) | route | notes |
|---|---|---|---|---|
| `20261128-111259-base-pop` | baseline | 47.8 / 35.5 | on | `--faults`; peak 18,562 MB |
| `20261128-111841-base-mkw` | baseline | 55.3 / 40.9 | on | peak 18,285 MB |
| `20261128-112438-base-span` | baseline | (span: PNG per present) | on | 111 presents, 1 pop: shrubs only in 8880 |
| `20261128-113259-fix-span` | P3 | invalid | off | ran over two other sessions' full game builds; starved, killed |
| `20261128-114002-fix-span2` | P3 | invalid | **off** (Free Roam) | title 6 s late, the A presses took Free Roam; 97 presents, 3 rule hits, all camera / item motion |
| `20261128-114616-fix-mkw` | P3 | 45.2 / 7.1 | on | machine loaded (OoT game on GPU 0, cargo test builds): slow frames 128-240 ms with replay 17 ms, GPU 4-5 ms a frame as baseline |
| `20261128-115245-fix-mkw2` | P3 | **52.8 / 42.5** | on | peak 19,335 MB; sheets correct |
| `20261128-115903-fix-pop` | P3 | **46.4 / 36.0** | on | `--faults`; captures: the opening's white flashes and boot ID 0 as baseline, 4 at the clean exit; peak 18,366 MB |
| `20261128-120448-fix-span3` | P3 | (span) | grid on | 73 presents, 1 pop: **two ridge cacti drawn only in 14315** |

- FPS against the baseline: `mkw` 52.8 / 42.5 vs 55.3 / 40.9; `mkw-pop` 46.4 / 36.0 vs 47.8 / 35.5. GPU ms and replay
  ms a frame unchanged; the split costs two one-workgroup dispatches and two barriers a frame. Target 60 not met
  (unchanged by this wave).
- **The visible scenery pop is not gone.** Both the baseline pop (8880) and the after-fix pop (14315) are the same
  pattern: roadside objects drawn in one present and absent in the presents on both sides. So the remaining
  mechanism is not the first-store race alone; frames where the objects are missing are the norm in those stretches,
  and one frame has them.

## Unproven / next

- Whether the first-store split removes any visible loss: one pop in 111 presents before, one in 73 after, at
  different places; not enough to say. The program-level race is real and fixed; its visible share is unknown.
- The remaining one-frame scenery pop: next step is to find the draws of those objects (pass dump of 14314 vs 14315,
  their indirect draw counts and the buffers the scenery programs append to) and whether the count a draw uses comes
  from this frame's list or a stale one (async replay, write-back timing).
- Pool-indexed reads of scrubbed slots (counted, not read-checked).
