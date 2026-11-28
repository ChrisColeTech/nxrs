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

| `-125108-serrec-faults` | `PAR_STREAMS=4` + `PAR_SERIALIZE=records` (each record atomic across lanes) | **0** | 45.5 | the race is inside one record's work |
| `-125519-serdraws-faults` | `PAR_STREAMS=4` + `PAR_SERIALIZE=draws` | **0** | 48.7 | inside a draw record's work, outside its sets |

**Cause.** A draw begins its pass (`begin_pass`) by attaching each render target (`attach_view_layers`). That called
`target_image` (images' lock: `ensure_target`, `prepare_image`, `tex_gpu_written`; lock released) and then took the
lock again to look the target up once more (`target_serial`, `by_serial`) and make its view. OoT makes a new texture
object over each render target's storage every frame, and inside one parallel run the objects of two frames take the
one image from each other (the run ring: `2:serA->serB` and `4:serB->serA` in the same run). When another lane's
segment took the image over between the two lock holds, and that segment was earlier in the stream (so
`gate::taken_later` did not redirect), the second lookup found no image and `attach_view_layers` returned None:
`begin_pass` put a null attachment in that slot and the pass ran without it, silently, for that frame. The lost target
in the flash frames is a 2560x1440 `0x3f` (and `0x34`) target of the main scene's lighting; its pass's output missing
for one frame is the white house. The serial path never interleaves another segment between the two holds.

**Proof run** `20261128-130249-oldattach-faults` (the old path kept behind `NXGFX_ATTACH_ONE_LOCK=0`, which logs each
miss): every white flash is preceded by a miss of a 2560x1440 `0x3f` target in the present before (flash 2769 / miss
after present 2768; 2830 / 2829; 3246 / 3245; 4419 / 4418; 4489 / 4488; 4547 / 4546; 4749 / 4748: 7 of 7); not every
miss shows (other targets, other passes). That run's FPS is void (11.0, stopped at the time limit; the machine was
loaded and every miss was logged).

**Fix** (`48fc335`, `vk/exec.rs`): `target_set_up` (what `target_image` did, under a lock the caller holds) returns the
serial whose image the write goes to; `attach_view_layers` sets the target up and takes its view under one hold of the
images' lock, from that serial. No draw or pass is skipped; the attachment is the image the set-up prepared.
`NXGFX_ATTACH_ONE_LOCK=0` restores the old path (with the miss log). No unit test: the race needs two translation
lanes, the images and a device; the proof is the runs.

Diagnostics kept (off by default): `NXGFX_PASS_RING`, `NXGFX_RUN_RING`, `NXGFX_PAR_STREAMS`, `NXGFX_PAR_SERIALIZE`,
`NXGFX_IMG_EVENTS`, sampled-view / attachment lines in the `NXGFX_WATCH_ADDR` life log.

## Report (agent, protocol §5)

Branch `ootflash2` (base `c534656`); the fix is `48fc335`, the rest diagnostics (off by default) and this doc. Two
earlier candidate fixes were built, measured and taken out (`2478d79` render conditions, out in `b019554`; `010f5f4`
lazy batch, out in `78fc74c`), and one diagnostic switch that could not discriminate (`NXGFX_GATE_TAKEOVER`, out in
`dbfc542`).

### 1. Built

- **Fault A: fixed** (`48fc335`). Cause: a pass's render target was set up under one hold of the images' lock and
  looked up again under a second; between them another translation lane could take the image over (the per-frame
  texture objects over one storage pass it back and forth inside a parallel run), and the pass ran without that
  attachment for a frame, silently. Fix: set-up and view under one hold.
- Diagnosis path: the runs above (threads 0 / 1 clean, the third segmented stream, simultaneous vs ordered, not set
  building, inside one draw record), then the old path's miss log lining up 7 of 7 with the flashes.
- Taken out by the removal rule: render conditions from queued counters; `materialize_all` waiting for another lane's
  lazy batch before the pool snapshot (a real race by reading, but not this fault: 5 flashes with it).

### 2. Tests

`cargo test --release -p graphics` on the final tree (`ce27381`): lib 329 passed, 6 ignored; every other target passes.
No unit test for the fix (it needs two lanes, the images and a device); the old-path run and the fixed runs are the
evidence. The tests added with the two taken-out corrections went out with them.

### 3. Verified (GPU 0; OoT relinked from this worktree's dist at each step; all runs in this worktree's `build/play/`)

| run | build | white flashes (Fault A) | route | standing / house window FPS |
|---|---|---|---|---|
| `20261128-101823-base-faults` | base `c534656` + inert diagnostics | **5** (179-240 s) | 5/5 | [80, 155] 56.0 / 50.1 |
| `20261128-130249-oldattach-faults` | fix built, `NXGFX_ATTACH_ONE_LOCK=0` (old path, miss log) | 7, each one present after a logged miss | - | void (11.0, loaded, stopped at the limit) |
| `20261128-130722-fix2-saved-faults` | fix (`48fc335`) | **0** | 5/5 | [80, 155] 55.2 / 48.0 |
| `20261128-131123-fix2-house-faults` | fix | **0** in the house (385-700 s; 30 house shots correct) | 5/5 | [610, 690] 31.0 / 18.2 (machine at 100 % CPU: another wave's 4 compilers; replay 14.5 ms against `r2-house`'s 10.6 at the same point) |

Earlier house runs had 10-33 (`r2-house` 33, `lock-house` 16, `wait-house` 10, `fps-final2-house` 10); `oot-saved`
runs with all streams parallel on this wave's builds had 3-11. The house run's captures: the opening's two white-light
frames (162 s, as in every house run) and the dark load / waking cutscene (335 s, 376 s); none in the house. Sheets read:
`fix2-saved-faults` 1-3 (title, load list, the load's black, Link standing in his house, the walks: correct),
`fix2-house-faults` 2-3 (d10-d30 and last: correct, no white or displaced props). Captures read: `base-faults` 99 and
101, `seed0` 101, `par4` 103, `oldattach` 69 (a miss on a 1280x720 target that does not show), the older `r2-house`
134 / 136. The fix's `oot-saved --faults` against the baseline's with the same switches: 55.2 / 48.0 vs 56.0 / 50.1
(the copy of every present that `--faults` makes is in both).

FPS (`oot-saved`, no `--faults`), against `20261128-094134-saved-r3` (56.6 / 50.0): `20261128-132932-fix2-fps2` **54.3 /
49.0**, on route 5/5. Indicative: another wave's compiles ran through its window (machine 63-80 % CPU, 3-14 compiler
processes; pool sync 7.8 ms a frame against the baseline's 7.5). An earlier try, `20261128-132340-fix2-fps` (43.6 /
32.0), ran at 100 % CPU with nine compilers and is void, as is `20261128-124120-final-fps` (24.7, a relink of
another wave). The fix itself only keeps the images' lock across one view lookup per attachment.

### 4. Unproven

- The lazy-batch / pool-snapshot race found by reading stays in the code (not shown to cause anything).
- The per-primitive pixel-shader variant key (`shader.rs` `per_primitive`: the location set folded into one byte) can
  collide for different location sets; not shown to matter, noted for the lead.
- The displaced-props form of Fault A was not caught in these runs; it is expected to be the same lost attachment on
  another pass, not shown.

### 5. Slips

- `cargo fmt -p graphics` reformatted 48 files of the crate (it is not fmt-clean); restored at once with
  `git restore src/graphics` before any commit and my edits made again with the editor; no other file was touched.
- `env_switches.tsv` rows lost their tab three times (a trailing tab in an edit string was trimmed); each found by a
  column count and fixed (the file differs from base by the added rows only).
- One stray Windows PowerShell 5 call (`powershell -NoProfile -Command exit`) before the first build; it exited.
- The first relink started ~30 s after the lead's OoT process had exited, not a full minute.

### 6. Questions

- None.

## Files expected

`src/graphics/src/vk/exec.rs` (the pass texel ring beside `passdump`, the set ring), `src/graphics/src/vk/shot/fault.rs`
(writing the rings out at a capture), then the files of the cause (likely `vk/mem.rs`, `vk/upskip.rs`, `vk/queue.rs`
or the set cache in `vk/exec.rs`), `docs/env_switches.tsv` (rows for new switches), `scripts/scenarios.toml` only if a
longer standing scenario is needed, this document.
