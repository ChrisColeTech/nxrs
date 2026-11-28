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
- Azahar `pica_to_vk.h`: `CullMode(mode, flip_viewport)` culls FRONT when the viewport is flipped,
  BACK otherwise; `FrontFace` is CCW for keep-all/keep-CW, CW for keep-CCW. Azahar's GLSL negates
  `vtx_pos.y` when flipped and applies `SanitizeVertex` (z/w in (0, 1e-6) -> 0, in (-1.00001, -1)
  -> -w) before `gl_Position = (x, y, -z, w)`; `depthClampEnable = false`.

## Outcome

### Built

1. **GPU-resident colour targets** (`resident.rs`, `vk.rs`, `lib.rs`). Cause of the old cost: every
   pass decoded + uploaded the colour target from guest memory, submitted, waited and read it back
   (W5c). Now a target is a host image owned by a guest range (`resident::Table`: dirty / stale /
   pending clear / guest-byte hash), passes record into one of four batch slots (command buffer,
   fence, descriptor pool, its share of the data and staging buffers) submitted at the end of each
   command list without a wait, and a read-back runs only where the guest needs the bytes: display
   transfer / texture copy input (and a partial overwrite of their output), GX DMA source and
   destination, a texture or vertex read during a command list (draws now go to the executor as they
   are assembled, through a coherent guest view), the LCD scan-out (`Gpu::read_screens`), GSP
   InvalidateDataCache, another target drawn over the range (Sonic's bottom target lies inside the
   top one), eviction. A whole-target memory fill becomes a pending clear (no read-back, no upload);
   a CPU write no hook saw is caught by the per-list guest-byte hash (the guest wins). In gameplay:
   0 uploads, ~130 read-backs/s, all of them transfer inputs (the LCD and capture transfers).
2. **Next structural wins**: descriptor sets cached per batch by (views, samplers) (~1,700 written,
   ~7,700 reused a second); pipeline/descriptor binds skipped when unchanged; vertex attributes read
   once per draw range instead of per vertex and attribute; textures read + hashed once per command
   list; display-transfer pixel loop specialised per format pair; four batch slots instead of two
   (waits 90 -> 25 ms/s). The front end no longer gives its window to the Switch graphics
   (`nxfront::NO_SWITCH_GRAPHICS`, set only by front3ds), so the idle Switch Vulkan device is gone.
   The GDI present runs on its own thread and was not a measurable cost (not changed).
3. **The sky** - diagnosis: a CPU vertex probe in the draw notes (first vertices and, for the whole
   draw, vertices behind the eye, w range, z/w range) named the sky dome (shape `3a52c7ed69a119f2`,
   336 vertices, ETC1 64x64 blue texture, z/w -0.99999..-0.9999, so not clipped by the far plane);
   the debug-only `GPU3DS_DEBUG_MARK=<shape>` drew it magenta without depth/cull/blend (it covered
   the sky area: the geometry rasterises) and `<shape>:nodepth` left it black (not depth). Cause:
   **culling inverted**. Our vertex stage negates y (Azahar's flipped-viewport case), but the cull
   mapping was Azahar's unflipped one, so the faces the title keeps were culled: the dome seen from
   inside never drew, and neither did the near ground (W5c's "thin ground"). Fix: `vk::cull_mode`
   (keep-CW -> FRONT, keep-CCW -> BACK with the front face CCW). Also added Azahar's SanitizeVertex
   (reference behaviour; it was not the sky's cause).
4. **The stall deadlock** - cause: the GSP interrupt relay queue. A GX command list that holds its
   guest thread for seconds (a first pipeline build, 1.3-1.5 s each) holds the core, so the title's
   interrupt thread cannot drain the queue while the frame clock keeps pushing VBlank0/1 every 16 ms;
   after ~0.4 s all 0x34 entries are VBlanks, `push_interrupt` set the missed flag and **dropped the
   list's P3D**, and the thread waiting for it (thread 0 on arbiter 0x1001 at 0x2a7b28) never woke;
   the rest then waited on it. A second race: the frame-clock thread wrote the queue header without
   the core while the title pops it with LDREX/STREX (a host write does not break the generated
   STREX's reservation), so an increment could be lost. Fix (`hle.rs`): a VBlank already pending is
   not queued again, a full queue drops its oldest VBlank to make room for any other interrupt, and
   the frame clock takes the core (priority -1, ahead of every guest thread) for its queue writes.
5. **First-run stutter**: a structured vertex-program translation (`pica.rs`: IF/ELSE, CALL inlined,
   LOOP as `for`, BREAK(C), forward JMP as a skipped block, a JMP out of its region as an "escape"
   tail function, `return` at END), the switch form kept for what does not nest. All of Sonic's
   7-103-word programs now translate structured (cold first pipeline 50-120 ms). The four 462-471-word
   skinning programs still fall back to the switch: their tail escapes to code that escapes to
   itself (recursion GLSL cannot express), and their cold first pipeline is still 1.2-1.5 s.

### Tests

- gpu3ds `tests/resident.rs` (6, new): a new target uploads then keeps and owns its range (guest
  read inside / outside), a CPU write wins at the next list, transfer/copy/DMA writes make it stale,
  whole fills clear and partial fills stale, aliasing targets (Sonic's top/bottom) hand the bytes over
  with a read-back, transfer/texture-copy ranges, the hash sees one byte.
- gpu3ds `tests/pica.rs` (20): the structured form of the IF/LOOP/CALLU/JMPU/BREAKC program compiles
  (naga) with no switch; `a_program_that_does_not_nest_keeps_the_switch` (backward JMP, stray BREAK,
  an IF leaving its call region; escape tails as functions incl. one called inside a loop; an
  inlined CALL); SanitizeVertex text; the switch-form tests now call `switch_glsl`.
- gpu3ds lib (13): `culling_follows_the_flipped_viewport` (new).
- gpu3ds `tests/vulkan.rs` (opt-in, `GPU3DS_VK_TEST=1 NXGFX_GPU=1`, run on GPU 1): the target is
  not in guest memory after the list (no read-back), `sync_read` brings the right pixels: pass.
- os3ds `tests/devices.rs` (8): `a_long_gx_stall_cannot_crowd_the_p3d_out_of_the_interrupt_queue`
  and `the_frame_clock_writes_the_interrupt_queue_only_on_the_core` (new): **both fail on the old
  `hle.rs`** (checked with the file stashed) and pass now.
- `cargo test --release -p gpu3ds -p os3ds`: all pass; shared crates touched (`front`):
  `cargo test --release -p os -p front -p graphics -p runtime --lib`: 11 + 345 + 183 + 54 passed.

### Verified (`py scripts/play.py sonic3ds --env NXGFX_GPU=1 [--faults]`, this worktree's `build\play\`)

Machine: shared; WEB-W10e's MKW build (nxrs-build, CPU) ran during the first runs, and its Chrome
on GPU 1 came and went (every run waited until it had been gone 60 s); no other game ran.

| run | step | FPS mean / 5% low (min) | notes |
|---|---|---|---|
| `D:\Projects\RecompLauncherEngine\build\play\20261128-143756-sonic3ds` | baseline (W5c) | 17.9 / 14.9 (12.2) | sky black |
| `20261128-170557-sonic3ds` | resident targets, batches, descriptor reuse, deadlock fix | 24.1 / 19.0 (18.0) | 3 on route |
| `20261128-171626-sonic3ds` | + vertex span reads, per-list texture reads, transfer loop, no Switch device | 28.2 / 23.9 (21.0) | 3 on route |
| `20261128-172649-sonic3ds` | + SanitizeVertex (new SPIR-V for every program: a cold driver cache) | 24.2 / 0.0 | stalls of 1.8-10.9 s from cold skinning pipelines, **no deadlock** |
| `20261128-173806-sonic3ds` | + four slots (cache warm again) | 29.3 / 24.0 (24.0) | 3 on route |
| `20261128-174339-sonic3ds`, `-175033-` | diagnostics: `GPU3DS_DEBUG_MARK` magenta / nodepth | - | sky geometry present; not depth |
| `20261128-175630-sonic3ds` | + culling fix (final) | **28.6 / 24.0 (23.0)** | sky, ground, sea drawn; 3 on route |
| `20261128-180144-sonic3ds` | final + `GPU3DS_DEBUG_STALL=5000:2500` (deadlock reproduction) | 21.3 / 0.0 | 28 forced 2.5 s GX stalls, frames to the end (229.8 s), 29/29 steps: **no deadlock** |

Final profile, one gameplay second: lists 765 (323 ms; assembly 156 ms: vertices 89, textures 12),
passes 340 (keep 261, clear 79, upload 0; record 78 ms), submits 472, waits 236 (37 ms), read-backs
132 (49.5 MB, 42 ms, all transfer inputs), transfers + copies 291 (154 ms). The guest thread spends
~0.55 s of each second in GX calls; the rest is the title's own CPU work.

Sheets of the final run read: logos, title, menu, the loading card; Green Hill **with the blue sky
and clouds, the sea, the checkered walls and the near grass ground**, palms, sunflowers, totems,
Motobug, rings, Sonic. Not right / open: at 185 s a white frame and the "Green Hill ACT 1" card
again - Sonic loses lives on the scripted run in this build (02 -> 01 -> 00; the scripted inputs
are wall-clock and the frame rate moved; not diagnosed); the green_hill route reference was black
sky, so the checkpoints were re-taken from `20261128-175630-sonic3ds` (title, menu, green_hill).

### Gaps and next

- FPS 28.6 of 60. Next costs: draw assembly (vertex gather ~90 ms/s), the CPU display transfers and
  their read-backs (~200 ms/s; a GPU-side transfer for resident inputs would remove both), command
  recording (~80 ms/s).
- The four skinning programs keep the switch form (recursive escape); a cold driver cache still
  costs 1.2-1.5 s per such pipeline (now without a deadlock). Next: a pipeline compiled on a worker
  with the draw waiting only for its own pipeline, or graphics pipeline libraries.
- The lives lost on the scripted route (above).
- CPU reads of a GPU-resident range that no GSP call announces are not trapped; the guest-byte hash
  catches CPU writes, InvalidateDataCache catches announced reads.
