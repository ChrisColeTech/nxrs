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

**Cause.** The texture pool (bindless slots) is read by OoT's shaders through a per-submission snapshot of the pool's
descriptor buffer (`Tables::snapshot`, made in `exec::bind_sets` after `prepare_pool_images`). A texture registered
lazily (`reg_tex`: every frame's new shadow-map object, a new texture object over the same storage) has its slot name
the zero stand-in until its image is made (`materialize` / `materialize_all`, then `reg_tex_now` writes the real view).
`materialize_all` takes every waiting registration in one batch under `lazy::make_lock` and makes them one by one. Its
fast path returned at once when nothing waited (`lazy::waiting() == 0`), and `take_all` sets that count to 0 as soon as
a batch takes the registrations. So when lane A's segment made the frame's batch, lane B's segment (another part of the
same stream, at the same time) found nothing waiting, went straight on and snapshotted the pool while A was still
making the images: the new shadow-map object's slot still named the zero stand-in, and B's draws (the lighting of some
of the house) sampled a shadow map of zeros. Unshadowed sun on every upward-facing surface, Link's own shadow (another
map) intact; the next frame's snapshot was right again. OOT-FLASH fixed the same race for a bound use (`materialize`
waits for a running batch) but not for the pool snapshot. Serial translation never overlaps a batch with a snapshot.

**Fix** (`vk/image.rs`): `lazy::settle()` — whether registrations wait, and when none does but a batch is being made
(`making()`), wait for it (`make_lock`) before returning; `materialize_all` asks it instead of `waiting() == 0`, so
`bind_sets`' snapshot after `prepare_pool_images` has every slot taken so far naming its image. The waiting count's
stores are Release and its load Acquire, so a lane that sees the count at 0 also sees the batch's `MAKERS` raise. No
draw is skipped and nothing is hidden. Test `image::lazy::tests::nothing_waiting_still_waits_for_a_batch_being_made`
(another thread's batch took everything; `settle` returns only after it is made; the old `waiting() == 0` return
would not wait).

Diagnostic kept: `NXGFX_PASS_RING=1` (a 16x9 texel grid of every pass's colour and depth targets and every texture
copy's destination, written per fault capture to `fault-NN-passes.txt`).

## Files expected

`src/graphics/src/vk/exec.rs` (the pass texel ring beside `passdump`, the set ring), `src/graphics/src/vk/shot/fault.rs`
(writing the rings out at a capture), then the files of the cause (likely `vk/mem.rs`, `vk/upskip.rs`, `vk/queue.rs`
or the set cache in `vk/exec.rs`), `docs/env_switches.tsv` (rows for new switches), `scripts/scenarios.toml` only if a
longer standing scenario is needed, this document.
