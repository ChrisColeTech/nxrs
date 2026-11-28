# 3DS-W5c - Into Green Hill: the loading-card white wash, the geometry shader, fragment lighting

Plan: `docs/36-3DS-PORT-PLAN.md` §5, §8 W5 row. Base: `docs/waves/3DS-W5b.md` (stops at the
"Green Hill ACT 1 / Now loading..." card washed to ~85% white, run41). Brief: owner via the lead,
2026-11-28. Base `8b9c007`, worktree `D:\Projects\RecompLauncherEngine-3DS-W5c`, branch `3DS-W5c`.
Title: Sonic Generations. GPU: `NXGFX_GPU=1`. Evidence: `D:\Projects\RecompLauncherEngine\build\DS\W5c\`.

**Status: stopped by the lead on 2026-11-28, before any code.** The owner wants a harness wave
first (play.py scenarios, a real game exe with its window, the control pipe, report.md). W5c
restarts on top of that harness. This document holds what was read and found so far.

## Plan (as it stood)

1. Settle draw-versus-loading with timestamped evidence: the host log has no times, and the gpu3ds
   log keeps only its first 4000 lines (`lib.rs` `Inner::say`), so it ends partway through the
   loading card. Add opt-in timestamps and a per-second draw description (target, TEV stages and
   constants, blend, colour mask, textures, vertex count, GS config registers, the missing parts).
2. Fragment lighting in `shader/tev.rs`: the LUTs (`0x1C5` index, `0x1C8-0x1CF` data) into the
   data buffer; primary and secondary fragment colour (TEV sources 1/2, now `vec4(0.0)`).
3. The geometry shader. **naga has no geometry stage** (`naga::ShaderStage` is Vertex, Fragment
   and Compute only), so a Vulkan GS through the current compiler is impossible. Plan: GS draws run
   the VS and GS on the CPU (a Rust PICA interpreter with the same semantics as `shader/pica.rs`,
   EMIT/SETEMIT into the 3-vertex buffer), and their outputs go to the GPU through a synthesized
   pass-through PICA program (`MOV o_i, v_i` for each register in the output mask, then END) that
   uses the existing VS path and semantic map. Modes per Citra `geometry_pipeline.cpp`: point
   (inputs = `vs_outmap_total_a + 1` compacted VS outputs per vertex, collected into the GS
   input registers through `0x28B/0x28C`), fixed and variable primitive (VS outputs written into
   float uniforms). Log which mode Sonic uses first, and build that mode first.
4. Unit tests: GS translation including EMIT/SETEMIT, lighting LUT math.

## Findings so far (run41 of W5b, read; no new runs made)

- **Sheets** (`build\DS\W5b\run41\sheet-4..7.png`): menu, then a white frame, a black frame,
  "Green Hill ACT 1" with a black centre panel and "Now loading...", and within about 4 s both
  screens wash to ~85% white with the card showing through at ~15%. It holds unchanged on every
  later shot to the end (330 s). "Now loading..." disappears under the wash.
- **The washed frames are drawn, not absent.** In the gpu3ds log tail every frame is one
  command list with **one draw** into the top target `0x18370800` (240x400 RGBA8), a display
  transfer to the top LCD, one draw for the bottom (`0x18383400` -> `0x18300000`), then a
  **texture copy of the top target** `0x18370800 -> 0x183ce400` (0x5dc00 bytes) and a 2x2
  downscale chain 256x512 -> 128x256 -> 64x128 (`flags 0x2000020`). So the loading screen redraws
  a captured image with a single quad per screen each frame, and the wash comes from that draw's
  state (TEV/blend/texture/alpha), a capture feedback, or both. Pure feedback would drift to full
  white, but the wash holds at a steady level, which points at the draw's own constants or alpha.
  That draw's state was not yet dumped: it is the first diagnostic to run.
- **Loading is still going on.** The os3ds log (unbounded, in order) shows `File(1)` Read
  (0x0802) calls up to its last lines, so RomFS reads continue during the wash. The rate could not
  be measured without timestamps. Threads at the end: 0/4/5/6 at `0x2a7b28` (arbiter), 1/2/3 at
  `0x2e0e54`, 7 at `0x28e42c`.
- **gpu3ds today** (read in full): the GS is flagged as missing (`gx.rs` `assemble`, topology 3 or
  `0x229` bits 8-9) and the draw still runs through the VS alone. Lighting is flagged (`0x08F`
  bit 0) and TEV sources 1/2 read 0. Blend factor/equation enums match Vulkan's order. The TEV
  combiner buffer timing matches Citra's generator.

## Not done

No code, no tests, no runs. The GS, fragment lighting, the draw dump and the timestamps are all
still owed. The first step on restart is to dump the loading screen's one draw per screen (TEV,
constants, blend, texture address = `0x183ce400`?) while the wash is up.
