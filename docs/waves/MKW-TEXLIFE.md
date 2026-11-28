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

(filled in as work lands)
