# 3DS-W5d - Sonic Generations 3DS toward 60 FPS, the sky, the stall deadlock, the first-run stutter

Brief: owner via the lead, 2026-11-28. Base gameplay-harness `08e4f40`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W5d`, branch `3DS-W5d`. Title: Sonic Generations (3DS). GPU:
`NXGFX_GPU=1`. Base wave: `docs/waves/3DS-W5c.md` (its "Gaps and next"). Baseline run:
`D:\Projects\RecompLauncherEngine\build\play\20261128-143756-sonic3ds` (17.9 / 14.9 FPS of 60,
missing-stage 0, 3 route checks on route, sky black).

## Plan

1. **Diagnostics first**: a once-a-second `3ds gpu profile:` line (command lists, passes, submits,
   waits, colour uploads, read-backs and their bytes, ms in parse / record / wait / read-back /
   encode / transfers), forwarded by the front end's feed; a debug-only stall knob
   (`GPU3DS_DEBUG_STALL`, see 3) to reproduce the deadlock.
2. **GPU-resident render targets** (`vk.rs`): a colour target is a host image kept across passes
   and command lists, keyed by (address, format, size). Its state: whether the GPU holds bytes
   newer than guest memory (dirty), the content hash of the guest bytes at the last sync, and a
   pending clear. A pass no longer uploads (unless the guest bytes changed under it) and no longer
   reads back; passes are recorded into one open batch (command buffer + its share of the data,
   staging and descriptor pools) and submitted at the end of a command list without a wait. A
   **flush** (record a copy into the read-back buffer, submit, wait, encode into guest memory) runs
   only where the guest needs the bytes: a display transfer or texture copy reading the range, a
   GX DMA reading it, a texture sampled from it, the LCD scan-out, a memory fill partly over it,
   GSP FlushDataCache / InvalidateDataCache over the range (the guest CPU's own sync points: a CPU
   read of GPU output is preceded by an invalidate), and at the end of each command list's batch
   if a range is not owned. A write into an owned range by a fill (whole cover: a pending clear,
   no read-back), a transfer, a copy or a DMA drops or refreshes the GPU copy. Sources: Azahar
   `rasterizer_cache` (surfaces flushed on CPU/transfer access, invalidated on write).
3. **The stall deadlock** (runs `140346`, `140813`): read the hung runs' threads; reproduce with
   a debug delay in the GX path; fix the os3ds cause; regression test.
4. **Then** profile again and take the next structural wins: descriptor-set caching,
   the GDI present path, the idle Switch Vulkan device the front end creates at start.
5. **The sky**: read every draw shape of the stage from `3ds gpu:` lines; find the draw or the
   feature that paints the sky; fix it.
6. **First-run stutter**: the 467-word skinning program costs the driver 1.3-1.5 s when its
   pipeline is first built. Structured translation: programs whose control flow nests (IF/ELSE,
   CALL, LOOP, BREAK(C), forward JMP inside a region) become straight GLSL (if/else, inlined
   calls, for loops, `return` at END); the `switch (pc)` interpreter stays for the rest.
7. Before/after per step from `play.py sonic3ds --env NXGFX_GPU=1` runs on the same route.

## Expected files

| File | What |
|---|---|
| `src/gpu3ds/src/vk.rs` | resident targets, batches, flushes, profile counters, descriptor reuse |
| `src/gpu3ds/src/lib.rs` | coherency hooks (`flush_range`, `invalidate_range`), profile line |
| `src/gpu3ds/src/resident.rs` | the ownership table (pure, unit-tested) |
| `src/gpu3ds/src/shader/pica.rs` | the structured translation |
| `src/gpu3ds/tests/*.rs` | tests: ownership, flush on read/write, transfer read-back, structured GLSL |
| `src/os3ds/src/services/gsp.rs`, `src/os3ds/src/hle.rs` | GX DMA/fill/cache-op hooks, the interrupt-queue fix |
| `src/front3ds/src/{lib.rs,present.rs}` | the profile feed, the LCD flush, the present path |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | only if the route needs it |
| this document | plan, pinned facts, outcome |

## Pinned facts

- Baseline frame (W5b run41 log + W5c notes): one colour target `0x18370800` (240x400 RGBA8, depth
  `0x18119400`) for both screens; per frame: command lists into it, a display transfer to the top
  LCD, the bottom screen drawn into `0x18383400`, its display transfer, then a texture copy of the
  top target (0x5dc00 bytes) and a 2x2 downscale chain (the stage's capture).
- Hung runs: `20261128-140813` ends with every guest thread parked (0 and 4-7 on arbiter 0x1001 at
  `0x2a7b28`, 3 on its GSP event 0x1013, the rest on events), the last frame 1588 ms long
  (`frames-*.csv`); `140346` the same shape with two threads still runnable.
- GSP interrupt relay queue (3dbrew `GSP Shared Memory`): header byte 0 first index, byte 1 count,
  byte 2 missed flag, 0x34 one-byte entries from +0xC; the title pops it with LDREX/STREX on the
  header word (the generated STREX succeeds on its own reservation; a host write does not clear it).
- naga has no geometry stage; the VS translation is GLSL -> SPIR-V through naga in process.
