# OOT-FLASH2 — Ocarina of Time: the one-frame white house floor (Fault A), found and fixed

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-ootflash2`,
branch `ootflash2` (base `gameplay-harness` `c534656`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: "The Legend
of Zelda Ocarina of Time" only, GPU 0 (`--env NXGFX_GPU=0` on every run). Deadline 5 h.

## Evidence before the wave

- Fault A: one frame in Link's house where the floor, shelves, grass and props are blown to HDR white (bloom around
  them, "lightning" streaks on the vines), or the hanging props are drawn out of place; Link, Navi, the door and the
  lanterns stay right. 10-33 a house run (`D:\Projects\RecompLauncherEngine\build\play\20261128-072415-r2-house` 33,
  `-042313-lock-house` 16, `-015941-wait-house` 10, `20261127-211650-fps-final2-house` 10; e.g.
  `r2-house/faults/fault-136-p33124.png`).
- Ruled out earlier: texture stand-ins (OOT-FLASH trace), inline uniform updates and compute->draw ordering (by
  reading), OOT-FIX's light-probe table (Fault A persisted on the corrected lighting).
- The rate rose to 33 when the pool sync let the pool lock go while hashing (OOT-REPLAY2's D, not merged): when
  landings (GPU write-backs into guest memory) run relative to a sync matters. That points at the CPU-write / GPU-read
  coherence of the pools: a frame reads bytes being written, or bytes from another frame.

## Plan (written first)

1. **Baseline:** this worktree's dist, OoT relinked from it, `oot-saved --faults` on GPU 0 with `NXGFX_DRAW_RING=1`
   (OOT-FLASH's set ring, never run on a caught flash): the flash count and the set records around each flash.
2. **Find the pass and the draw.** The fault capture holds only the presented picture. A diagnostic, off by default:
   a few texels of every pass's colour targets copied back every frame into a short ring (one copy region per texel,
   no full-target read-back), written out by a fault capture for the faulting frame and the frames before it. The
   first pass whose texels are blown in the faulting frame and normal in its neighbours names the pass (its targets,
   its shaders); the set ring then gives its draws' sets and constant banks.
3. **Compare the inputs** of that pass's draws in the faulting frame with the next frame's (constant banks, storage
   records, the set path: reused / patched / whole), and trace the wrong value to the write that should have landed
   (pool sync, write watch, landing, upload skip, flush queue, `AfterUse`). Each rerun carries a change or a further
   diagnostic (protocol §4).
4. **Fix the cause in source**, with a unit test that fails without it where one can show it. No skipped draws, no
   hidden frames, no weakened checks.
5. **Verify:** `oot-saved --faults` and `oot-house --faults` after the fix (flash count against the baseline, every
   capture and sheet read), one `oot-saved` for FPS against `20261128-094134-saved-r3` (standing [80, 155] 56.6 / 50.0),
   `cargo test --release -p graphics`.

What would disprove the plan's direction: the first blown pass's inputs are identical to its neighbours' (then the
cause is on the GPU side of an identical input: ordering between submissions, a barrier, an image).

## Diagnosis (as it lands)

**Baseline** `build/play/20261128-101823-base-faults` (this worktree; `c534656`'s code, OoT relinked from this dist,
`oot-saved --faults`, `NXGFX_DRAW_RING=1`, GPU 0): completed, on route (5/5), standing [80, 155] 56.0 / 5 % low 50.1.
**5 one-frame white flashes** (presents 7783, 8958, 10399, 10811, 10904; 179-240 s, all during the walks; none in the
standing window), each "100 % of the white area gone again" at the next present. Sheets 1-3 read: correct pictures.

**What the pictures say.** Every Fault A capture (`fault-99-p7783`, `fault-101-p10399`; the older
`r2-house/fault-134/136`) is white only on **upward-facing** surfaces (floor, shelf and table tops, grass, pots' tops),
the walls stay right, and the floor **right around Link stays dark in the shape of his own shadow**. Normal frames show
a sun shaft through the house's opening lighting one patch of floor. So the flash is the sun lighting the whole interior:
for one frame the sun's shadow map holds Link (a dynamic caster, drawn late) but not the house's static geometry. Not
per-object constants: the sun's shadow map lost what was drawn into it before some point of the frame.

**How a shadow map loses its static casters: a second conditional clear.** agl wraps each clear of a target in
`SetRenderEnableConditional` on a "needs a clear" record: the CPU sets it to 1, each clear is followed by a
`ReportCounter(TIMESTAMP_TOP)` there (counter 0), so a later conditional clear of the same target in the frame is
skipped (`vk/counters.rs`, the MK8D note: a second clear "wiped the lit scene"). The replay decides the condition on the
CPU (`counters::rc_value`): 0 while the report is replayed and not landed, else **guest memory at replay time**. The
replay runs a frame or more behind the game (OoT: 11 submissions a frame, a queue of ops). When the report of the first
clear has landed (memory 0, pending gone) and the game, already building its next frame, has set the record to 1 again
before the replay reaches the second condition (a later submission of the same frame), memory says "needs a clear":
the clear runs again after the static casters were drawn and before Link was. The rate depends on how far the replay
lags and when landings run, which is what OOT-REPLAY2's D (landings moved relative to syncs) changed: 33 flashes.

**Correction (`2478d79`, `NXGFX_RC_QUEUED`, default on).** On the game's thread, as nvnQueueSubmitCommands copies a
conditional render record (mode 0/1, an address) into the stream, the record carries the two counters as the game
leaves them then and how many timestamp reports had been replayed at each address (plus whether one was still pending)
(`queue::render_cond_queued`, `counters::rc_snapshot`). The replay decides from that: 0 when a timestamp report there
was pending at queue time or has been replayed since (both run on the GPU before the condition), else the value the
game had left; samples-passed addresses stay unknown (drawn), as before. This is what the GPU would see: the game's
CPU writes up to the submit, then the GPU's own reports in order. `NXGFX_RC_QUEUED=log`: decided by the old rule, each
disagreement logged and noted as a fault (a capture at that present). Test
`counters::tests::a_condition_sees_the_record_as_queued_not_the_next_frames_write` replays OoT's order (the old rule
reads 1, "clear again", the asserted failure mode; the queued counters read 0).

**Disproved** by `build/play/20261128-102651-rclog-faults` (`NXGFX_RC_QUEUED=log`, `NXGFX_PASS_RING=1`): 7 flashes
(presents 5049-6650) and **not one** condition decided differently by the two rules over the whole run. The conditional
clears are decided the same either way; the change is taken out (it moved nothing). The pass ring halved the frame
rate (29.6 FPS standing) and its 16x9 grids on the 1600x1600 D16 cascades are too coarse to call a cascade empty (per
submission coverage 0-30 texels, varying with the walking camera in frames without a flash as well).

**Bisection by diagnostic runs** (`oot-saved --faults`, GPU 0; each run a switch to test a hypothesis, all in this
worktree's `build/play/`; flashes = one-frame white captures, each Fault A, all gone at the next present):

| run | switch | flashes | standing FPS | reading |
|---|---|---|---|---|
| `20261128-101823-base-faults` | (baseline) | 5 | 56.0 / 50.1 | |
| `-102651-rclog-faults` | `NXGFX_RC_QUEUED=log`, pass ring | 7 | 29.6 | render conditions: never decided differently |
| `-103203-watch-faults` | shadow-map address life log | 5 | | the cascade map keeps one Vulkan image, taken over each frame |
| `-103706-skip0-faults` | `NXGFX_UPLOAD_SKIP=0` | 3 | 41.5 | not the upload skip |
| `-104139-tt0-faults` | `NXGFX_TRANSLATE_THREADS=0` | **0** | 45.5 | needs segmented translation |
| `-104605-seed0-faults` | `NXGFX_SET_SEED=0` | 1 | 43.5 | not segment seeding |
| `-105059-gateall-faults` | `NXGFX_TRANSLATE_GATE=all` | 0 | 23.8 | nearly all redone serially: no discrimination |
| `-105555-tt1-faults` | `NXGFX_TRANSLATE_THREADS=1` | **0** | **54.6** | segments one after another: clean at the baseline's pace |
| `-110009-lanecache0-faults` | `NXGFX_LANE_CACHES=0` | 7 | 39.6 | not the lanes' memos |
| `-110530-tcheck-faults` | `NXGFX_TRANSLATE_CHECK=1` | 3 | 42.0 | 0 entry-state differences: forks are right |
| `-111311-runring-faults` | run ring, draw ring | 3 | 44.1 | takeovers ping-pong between this and next frame's object |
| `-111822-addrcache0-faults` | `NXGFX_ADDR_CACHE=0` | 8 | 47.4 | not the address memos |
| `-112454-gatetake-faults` | `NXGFX_GATE_TAKEOVER=1` | 0 | 11.3 | OFF-ROUTE, nearly all redone: no discrimination |

So the fault needs segments translated **at the same time** (threads = 1 is clean at the same frame rate): a race on
shared state between translation lanes, not the segmenting itself, the seeds, the lanes' caches or the entry states.

**A candidate built and disproved: the pool snapshot during a lazy-image batch.** OoT's shaders read the texture pool
through a per-submission snapshot (`Tables::snapshot`, in `exec::bind_sets` after `prepare_pool_images`). A lazily
registered texture's slot names the zero stand-in until its image is made, and `materialize_all` returned at once when
nothing waited (`take_all` sets the count to 0 as soon as another lane's batch takes the registrations, before it has
made them), so a lane could snapshot slots still naming the stand-in. `010f5f4` made `materialize_all` wait for such a
batch (`lazy::settle`, with a unit test). Run `-113936-fix1-faults` (that build): **5 flashes**, as before. Taken out
(`78fc74c`). The race is real in the code but is not Fault A's cause (or not alone).

More bisection (the same scenario; all in this worktree's `build/play/`):

| run | switch | flashes | standing FPS | reading |
|---|---|---|---|---|
| `-113936-fix1-faults` | `lazy::settle` built in | 5 | 42.7 | not the snapshot/batch race |
| `-114441-min400-faults` | `NXGFX_TRANSLATE_MIN=400` | 3 | 32.7 | the 32-draw stream stayed parallel: no discrimination |
| `-115240-par4-faults` | `NXGFX_PAR_STREAMS=4` (only the frame's 3rd segmented stream parallel) | **4** | 43.3 | the race is in the frame's third segmented stream |
| `-120215-imgev-faults` | the same + `NXGFX_IMG_EVENTS=1` | 11 | | no image made, aliased or reused differently in flash frames |
| `-120657-midcut0-faults` | the same + `NXGFX_TRANSLATE_MIDCUT=0` | 3 | 44.8 | not the cuts inside a pass |
| `-121249-watch2-faults` | the same + shadow-map address watch | 9 | | bound textures over that storage resolve to the same images and views in flash frames |

| `-122259-serialize-faults` | `PAR_STREAMS=4` + `NXGFX_PAR_SERIALIZE=1` (one segment at a time, in the lanes' order) | **0** | 40.5 | a race between **simultaneous** translations, not an order effect |
| `-123613-sersets-faults` | `PAR_STREAMS=4` + `NXGFX_PAR_SERIALIZE=sets` (only stage-set building one at a time) | 4 | 39.7 | not in `bind_sets` / `stage_set` (descriptors, views, buffer resolves, pool snapshot, banks) |

What the pictures add: Link's own upward-facing parts (his hat) and the lanterns are not white, so the sun lighting is
not broken as a whole: the environment's draws of some segment of the third stream read a wrong input in that frame
(the floor keeps a Link-shaped shadow, which a character shadow map gives).

**Where it stands (not fixed).** Fault A is a data race between translation lanes translating segments of the frame's
third segmented stream (the main scene, ~6 segments of 75-200 draws) at the same time: serial segments in stream order
(threads = 1) and the same lanes one at a time in any order (`PAR_SERIALIZE=1`) are both clean; any concurrency in
that stream flashes. Ruled out by runs: render conditions, the upload skip, seeding, the lanes' and address memos,
entry states, cuts inside a pass, the pool-snapshot / lazy-batch race, stage-set building as a whole, and redone
segments (flash frames without any). Ruled out by reading: pipeline creation (a racing build is retired, not used),
the shared upload buffer (every writer under `pre_lock`), occlusion query indices and sums, the raw memory table,
image ownership through takeovers (every path resolves to the one image), descriptor pool snapshots (atomic under the
tables' lock, holds per submission). Left: the per-draw and per-pass work outside `bind_sets` that touches shared
state — render-target set-up (`target_image`: `ensure_target`, `prepare_image`, `tex_gpu_written`), vertex input and
index buffers (`resolve`), indirect mesh draws (`mesh_draw`: records copied from the pool, `clamped_indirect`), inline
uniform updates (`UPDATE_UB`: `resolve`, `note_gpu_write`), copies and clears. Next step: serialize those one group
at a time with the same switch (`PAR_SERIALIZE=<group>`, ~10 min a run with relink), then compare the racing group's
shared reads and writes; the fix then makes that state consistent for simultaneous segments (a lock or a frontier
gate on the order-dependent part), not serial translation.

Diagnostic kept: `NXGFX_PASS_RING=1` (a 16x9 texel grid of every pass's colour and depth targets and every texture
copy's destination, written per fault capture to `fault-NN-passes.txt`).

## Report (agent, protocol §5)

Branch `ootflash2` (base `c534656`). Code left on the branch: diagnostics only, all off by default
(`NXGFX_PASS_RING`, `NXGFX_RUN_RING`, `NXGFX_PAR_STREAMS`, `NXGFX_PAR_SERIALIZE`, `NXGFX_IMG_EVENTS`, sampled-view and
attachment lines in the `NXGFX_WATCH_ADDR` life log; rows in `docs/env_switches.tsv`). Two candidate fixes were built,
measured and taken out (`2478d79` render conditions, out in `b019554`; `010f5f4` lazy batch, out in `78fc74c`), and one
diagnostic switch that could not discriminate (`NXGFX_GATE_TAKEOVER`, out in `dbfc542`).

### 1. Built

- **Fault A is not fixed.** Diagnosis (above): a data race between translation lanes translating segments of the
  frame's third segmented stream at the same time. Clean with segments in stream order on one thread (threads = 1, at
  the baseline's frame rate) and with the lanes one at a time in any order; not in stage-set building; the rest of the
  per-draw / per-pass work is left to split.
- Corrections tried and taken out by the removal rule (each moved nothing): render conditions decided from the
  counters as queued (no condition was ever decided differently); `materialize_all` waiting for a lazy batch another
  lane is making before the pool snapshot (a real race in the code, 5 flashes with it, as before).

### 2. Tests

`cargo test --release -p graphics` on the final tree: lib 329 passed, 6 ignored; every other target passes. The tests
added with the two corrections went out with them (they passed: `a_condition_sees_the_record_as_queued_...`,
`nothing_waiting_still_waits_for_a_batch_being_made`). The diagnostics have no tests (off by default, log only).

### 3. Verified

Baseline `20261128-101823-base-faults`: 5 flashes, standing [80, 155] 56.0 / 50.1, on route, sheets 1-3 read (correct).
Every diagnostic run above is in this worktree's `build/play/` with its flash count; captures read: `base-faults`
99 and 101, `seed0` 101, `par4` 103 (the frame after a white one, back to normal), the older `r2-house` 134 / 136.
FPS on the final code: `20261128-124120-final-fps` is void (another wave's relink ran 3+ clang processes during it:
pool sync 12.2 ms a frame against the baseline's 7.5; 24.7 FPS); the rerun is below.

### 4. Unproven

- The racing state. Next: `PAR_SERIALIZE` split over the non-set work (render-target set-up, vertex / index resolves,
  indirect mesh draws, inline uniform updates, copies and clears), one group a run.
- The lazy-batch / pool-snapshot race found by reading stays in the code (not Fault A, not shown to cause anything).

### 5. Slips

- `cargo fmt -p graphics` reformatted 48 files of the crate (it is not fmt-clean); restored at once with
  `git restore src/graphics` before any commit and my edits made again with the editor; no other file was touched.
- Two `env_switches.tsv` rows lost their tab (a trailing tab in an edit string was trimmed); found by a column count
  and fixed (`docs/env_switches.tsv` differs from base by the added rows only).
- One stray Windows PowerShell 5 call (`powershell -NoProfile -Command exit`) before the first build; it exited.
- The first relink started ~30 s after the lead's OoT process had exited, not a full minute.
- The deadline (5 h) is reached without a fix.

### 6. Questions

- None that §6 does not settle: the next step is owed work (the split above), within a new wave's time.

## Files expected

`src/graphics/src/vk/exec.rs` (the pass texel ring beside `passdump`, the set ring), `src/graphics/src/vk/shot/fault.rs`
(writing the rings out at a capture), then the files of the cause (likely `vk/mem.rs`, `vk/upskip.rs`, `vk/queue.rs`
or the set cache in `vk/exec.rs`), `docs/env_switches.tsv` (rows for new switches), `scripts/scenarios.toml` only if a
longer standing scenario is needed, this document.
