# 3DS-W5c - Into Green Hill: the loading-card white wash, the geometry shader, fragment lighting

Plan: `docs/36-3DS-PORT-PLAN.md` §5, §8 W5 row. Base: `docs/waves/3DS-W5b.md` (stops at the
"Green Hill ACT 1 / Now loading..." card washed to ~85% white, run41). Brief: owner via the lead,
2026-11-28. Base `8b9c007`, worktree `D:\Projects\RecompLauncherEngine-3DS-W5c`, branch `3DS-W5c`.
Title: Sonic Generations. GPU: `NXGFX_GPU=1`. Evidence: `D:\Projects\RecompLauncherEngine\build\DS\W5c\`.

**Status: restarted 2026-11-28 on gameplay-harness `2977472` (3DS-RUN merged).** The first
attempt (below, "Plan (as it stood)" and "Findings so far") stopped before code for the harness
wave. The restart tests only through the real exe and `scripts/play.py sonic3ds --env NXGFX_GPU=1`
(baseline `D:\Projects\RecompLauncherEngine\build\play\20261128-133121-sonic3ds`: 7.0 FPS of 60,
Green Hill timer running, top 3D stage black, 383,569 `missing-stage` draws).

## Restart plan

1. **Diagnostics first** (gpu3ds notes, forwarded by front3ds' feed as `3ds gpu:` lines): one
   line per new draw shape (target, topology, GS mode and its registers, lighting on/off, TEV
   stages with constants, combiner buffer, blend, colour mask, textures) and one per new GS mode.
   These name the GS mode Sonic uses and dump the loading card's draw state.
2. **The geometry shader on the CPU**, all three PICA modes (Citra/Azahar `geometry_pipeline.cpp`:
   point = VS outputs into the GS input registers; variable primitive = the vertex count from the
   index stream then VS outputs into float uniforms from c1; fixed primitive = VS outputs into float
   uniforms from `start_index`). Why the CPU: naga (the in-process GLSL -> SPIR-V compiler) has no
   geometry stage, the web target has none either (docs/35 §4.4), and the PICA GS's EMIT/SETEMIT
   with variable output counts maps directly onto a Rust interpreter. A GS draw runs the VS and the
   GS in `shader/interp.rs` (the same semantics as `shader/pica.rs`'s GLSL), assembles the emitted
   vertices (SETEMIT winding swaps a triangle, `primitive_assembly.cpp`), and draws them through a
   synthesized pass-through PICA program (`MOV o_i, v_i`, END) on the existing vertex path and
   semantic map. Registers per Azahar: `0x229` use_gs (bits 0-1 == 2), variable_primitive (bit 31),
   `0x24A` VS outputs - 1, `0x252` gs_config, `0x254` main vertex count - 1, GS unit `0x280-0x2AD`
   (`0x289` input count / input_to_uniform / mode). b15 is set after each GS invocation.
   Topology 3 ("shader") without a GS is a triangle list, not a gap.
3. **Fragment lighting** in `shader/tev.rs` (Azahar `regs_lighting.h` + the GLSL generator's
   lighting): 8 light sources (colours, position f16, spot direction 1.1.11, distance attenuation
   bias/scale f20, directional/two-sided/geometric factors), the light slot permutation `0x1D9`,
   config0/config1, the 24 LUTs (`0x1C5` index/type, `0x1C8-0x1CF` data: value 0.0.12, difference
   0.0.11 + sign) with abs/input/scale selection, LUT support per lighting config, bump/tangent
   maps, the Fresnel alpha on the last slot, clamp highlights; primary/secondary colour into TEV
   sources 1/2. LUT tables go to the data buffer once per pass per distinct table, their offsets in
   the draw's fragment block. Fog (mode 5, the 128-entry fog LUT) the same way; gas and shadows
   stay named gaps.
4. **The loading-card wash**: read the card's draw lines from (1) and fix what they show.
5. **Green Hill steps** in `[sonic3ds]`: run right, jump, spin dash (press/replay), shots; route
   checks once the stage draws.
6. **FPS**: report.md against the baseline; then the biggest structural cost if time remains.

Tests: the interpreter (arithmetic, flow, EMIT/SETEMIT into a triangle with winding), each GS mode's
buffering, the LUT entry decode and lookup math, the light-colour / f16 / f20 decodes, the
generated GLSL compiling through naga for lit and GS pass-through keys.

Expected files: `src/gpu3ds/src/{gx.rs,lib.rs,regs.rs,vertex.rs,vk.rs}`,
`src/gpu3ds/src/shader/{mod.rs,pica.rs,tev.rs,interp.rs,light.rs}`, `src/gpu3ds/src/gs.rs`,
`src/gpu3ds/tests/*.rs`, `src/front3ds/src/{lib.rs,feed.rs}`, `scripts/scenarios.toml`,
`scripts/checkpoints.json`, this document.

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

## Not done (first attempt)

No code, no tests, no runs in the first attempt; the restart below did the work.

## Outcome (restart, 2026-11-28)

### Built

- **Geometry shader on the CPU** (`gs.rs`, `shader/interp.rs`): the PICA interpreter (same semantics
  as the GLSL translation, the GLSL loop's control stack and step bound, EMIT with Azahar's two
  output banks, SETEMIT), the three modes, the primitive assembler with SETEMIT winding, b15 after
  each invocation, and the pass-through program the emitted vertices are drawn with. **Sonic uses
  point mode**: `0x229 = 2`, `0x24A = 7` (8 VS outputs), `0x252 = 0`, GS unit `0x289 = 0x08000007`
  (8 inputs, GS mode), `0x244 = 1` (exclusive), one invocation per vertex (its dust/smoke and
  sprite particles: "1 runs, 4 emits, 2 triangles" per quad). Why the CPU: naga has no geometry
  stage and neither has the web target; the GS draws are small (6-vertex quads), so the
  interpretation costs below 1 ms a list. Topology 3 without a GS is a list (Azahar), not a gap.
- **Fragment lighting** (`shader/light.rs`, `tev.rs`): per Azahar's generator (sources, slots,
  LUT inputs/abs/scales, per-config LUT support, bump/tangent maps, Fresnel on the last slot,
  geometric factors, clamped highlights, distance/spot attenuation); primary/secondary colour are
  TEV sources 1 and 2. LUT tables go to the data buffer once per pass per distinct table, their
  offsets patched into the draw's fragment block. **Fog** (mode 5, 128-entry LUT, flip) the same
  way. Shadowed lighting and gas stay named gaps (Sonic hits neither: 0 in every run).
  Sonic lights with config 0, one directional light, D0 + RR LUTs.
- **PICA depth as Azahar's Vulkan path**: z/w = `-gl_FragCoord.z` (gpu3ds had the sign flipped) and
  W-buffering when `0x06D` bit 0 is clear (Sonic's stage: W-buffered, scale -1e-4).
- **The stage textures** (the cause of the black stage once lighting existed): a downscaling
  display transfer's output-size register is the size *before* the downscale (Azahar
  `output_width >> horizontal_scale`). gpu3ds wrote the unscaled size, so Sonic's per-frame 2x2
  capture chain (`0x183ce400`, 256x512 -> ...) wrote 4x its output and wiped the stage textures
  DMA'd right after it in VRAM (`0x18478400..`; notes showed every VRAM texture averaging
  `020202`, the all-zero ETC1 block, while the DMA log showed the data arriving).
- **Speed**: textures decoded once per content (address/format/size + content hash) and their
  Vulkan images kept across passes (both were redone for every draw/pass); vertex programs
  translated only over the instructions reachable from the entry and keyed on them (titles upload
  the whole 512-word memory; the switch over every word cost the driver ~2 s per pipeline and
  multi-second guest stalls during the Green Hill load).
- **Diagnostics** (`3ds gpu:` lines via the feed, own lock): one line per new draw shape (target,
  topology, GS mode and registers, lighting with light 0's constants and tables, TEV stages and
  constants, buffer, blend, masks, depth mode, textures with average colour), slow lists
  (>= 250 ms), slow pipelines (>= 50 ms), slow GS draws; os3ds DMA lines count non-zero bytes.
- **Scenario**: `[sonic3ds]` adds a scripted run (`scripts/inputs/sonic3ds_run.txt`: run right,
  jump, stop, spin dash, boost) with six shots, and a `green_hill` route check.

### The loading-card wash

Not reproduced on this base: the "Green Hill ACT 1 / Now loading..." card draws clean in every run
(baseline and all of this wave's, `07-play_game.png`). Its draws are dumped by the notes (one
quad per screen, tex0 the captured top target). The display-transfer overrun above wrote past the
capture chain every frame; it is the likely cause of W5b's wash, not proven (W5b's harness is gone).

### Verified (`play.py sonic3ds --env NXGFX_GPU=1 --faults`; other sessions' work on the machine)

| run | what | FPS mean / 5% low | missing-stage |
|---|---|---|---|
| `D:\Projects\RecompLauncherEngine\build\play\20261128-133121-sonic3ds` | baseline | 7.0 / 2.0 | 383,569 |
| `20261128-140346-sonic3ds` | GS + lighting, first | hung at 80 s (see gaps) | 0 |
| `20261128-141118-sonic3ds` | + texture caches | 14.8 / 0.0 | 0 |
| `20261128-142359-sonic3ds` | + reachable VS, depth | 14.2 / 0.0 | 0 |
| `20261128-143756-sonic3ds` | + transfer fix (final) | **17.9 / 14.9** (min 12.2) | **0** |

(runs under this worktree's `build\play\`). Final run: completed 29/29 steps, route checks title,
menu and green_hill on route, no anomalies past the boot-time apt/cecd gaps.

Sheets read (final run): logos, title, menu as before; the loading card clean; Green Hill drawn:
checkered terrain and pillars, palms, sunflowers and flowers, rocks, rings, the item box,
Motobug / Chopper / crab badniks, Sonic, dust particles (GS). Input: running right moves the
camera and the START->GOAL marker; the jump collects rings (0 -> 2); the spin dash shot shows
Sonic as the ball with dust; by the end Sonic holds 9 rings and the marker is about a quarter in.
**Not right**: the sky is black (no sky/backdrop draw shows); the near ground in front of the
camera is thin in some shots (may be the stage, unchecked); the earlier-runs'
dark lighting was the zero textures, the lit result itself is unverified against hardware.

### Gaps and next

- The sky: find which draw (or missing feature: cube/projection textures, a proctex, a
  render-to-texture) should paint it; the notes list every draw shape of the stage.
- First-ever pipeline builds of the 467-word skinning program still take ~1.3-1.5 s in the driver
  (the NVIDIA disk cache hides them on later runs: 0 slow pipelines in the final run). Next: a
  structured translation (no pc switch) or graphics pipeline libraries.
- Two runs with multi-second GPU stalls ended with every guest thread waiting
  (`20261128-140346`, `20261128-140813`): an os3ds sync race exposed by long GX calls; gone with the
  stalls, not fixed.
- FPS 17.9 of 60: every pass still uploads the colour target from guest memory and reads it back
  synchronously; the next structural step is keeping targets on the GPU between passes and reading
  back only for transfers/LCD.
