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

## Files expected

`src/graphics/src/vk/exec.rs` (the pass texel ring beside `passdump`, the set ring), `src/graphics/src/vk/shot/fault.rs`
(writing the rings out at a capture), then the files of the cause (likely `vk/mem.rs`, `vk/upskip.rs`, `vk/queue.rs`
or the set cache in `vk/exec.rs`), `docs/env_switches.tsv` (rows for new switches), `scripts/scenarios.toml` only if a
longer standing scenario is needed, this document.
