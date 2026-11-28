# 3DS-W4 - Graphics (native): PICA200 command lists on Vulkan, both screens presented

Plan: `docs/36-3DS-PORT-PLAN.md` §5 (graphics), §6 (dual screen), §8 W4 row, §9 (`src/gpu3ds`,
`front::ds`), §10 R5/R6. Base evidence: `docs/waves/3DS-W3.md` (the main thread waits on
`ArbitrateAddress` at `0x2A7B24` for GX command-list / display-transfer completion). Brief: owner via
the lead, 2026-11-28. Base `895705e`, worktree `D:\Projects\RecompLauncherEngine-3DS-W4`, branch
`3DS-W4`. Title: Sonic Generations only. GPU: `NXGFX_GPU=1` (the second RTX 5090), never GPU 0.

## Goal

First correct pixels on Vulkan: `gpu3ds` executes the GX command lists (PICA200 register writes and
draws), PICA vertex shaders and the TEV combiners become SPIR-V, draws render into guest render
targets, display transfers / texture copies run, and both LCD framebuffers are presented in the
`front::ds` layout. The os3ds GX/register gap refusals are replaced by the real path, the real
P3D/PPF interrupts are raised, and the report says whether the title then reads the HID ring.

## Design (decisions, with reasons)

- **Guest memory is the truth.** Render targets live in guest memory (as on the hardware): a pass
  (a run of draws into one colour/depth address pair) uploads the colour buffer from guest memory
  (detile + format convert), draws, and writes it back (tile + convert) when the pass ends (target
  change, end of command list). Memory fills, display transfers and texture copies are then plain
  CPU work on guest memory and see the rendered pixels. Depth lives in a host image keyed by its
  address, cleared when a memory fill covers it (no depth read-back: a gap line if a title samples
  it).
- **GLSL text -> SPIR-V in process with naga** (`glsl-in` + `spv-out`; naga 30 is already the web
  lane's dependency). The plan names "the glslang lane"; that lane is a build-time executable
  (`graphics/build.rs`), unusable at run time when shaders are only known from the command list.
  naga is the same compiler family the web lane already ships and needs no external tool.
- **PICA shader -> GLSL as a structured interpreter of the program**: every instruction becomes a
  `case` of a `switch (pc)` inside a bounded loop, with the PICA call stack (IF/CALL/LOOP frames:
  final address, return address, repeat count, increment) kept in local arrays. That handles every
  control-flow shape the hardware allows (nested IF/CALL/LOOP/JMP/BREAKC) without a structuriser,
  and is exact per instruction. Uniforms (96 float, 4 int, 16 bool) and the vertex inputs come
  from one storage buffer; offsets are push constants.
- **Vertices are gathered on the CPU** (the 12 loaders, their formats, the fixed attributes, the
  index buffer, list/strip/fan expanded to a triangle list) into vec4 input registers; the GPU runs
  the translated vertex shader over them. One shader per program/config hash.
- **TEV -> one fragment shader per combiner configuration** (6 stages, sources, operands,
  operations, scales, the delayed combiner buffer exactly as Citra models it), alpha test, depth
  scale/offset written to `gl_FragDepth`. Constants come from the buffer, not the key.
- **Vulkan 1.3 dynamic rendering** (no render passes), dynamic viewport/scissor/cull/depth/stencil
  state; pipelines keyed by shaders + blend + write mask. Colour targets are RGBA8 on the host
  whatever the guest format (converted on upload/write-back). Synchronous per pass (submit + wait):
  correctness first.
- **Device choice:** `NXGFX_GPU=<index>` picks the physical device (the graphics crate's variable);
  the harness refuses to run without it so GPU 0 is never used by accident.
- **Present:** the LCD framebuffer state comes from the GSP shared framebuffer info (applied on
  VBlank when its update flag is set), `SetBufferSwap` and the PDC registers written through
  `WriteHWRegs`; the screens are read out of guest memory (rotated 90°, the LCD's scan order),
  composed with `front::ds::layout` (stacked default) and written as PNG (read-back, never a screen
  grab), plus a contact sheet.
- **Geometry shaders, fragment lighting, fog, procedural textures, shadow, gas, custom border
  colours** are not built in this wave; a draw that needs one is executed with the part named in
  the gap ledger (never a silent skip), so the sheets can be read against the ledger.

## Expected files

| File | What |
|---|---|
| `src/gpu3ds/Cargo.toml` | the crate (ash, naga glsl-in/spv-out) |
| `src/gpu3ds/src/lib.rs` | `Gpu`: the `Guest` memory trait (physical addresses), GX entry points, interrupts out |
| `src/gpu3ds/src/regs.rs` | register ids, float24, field decode |
| `src/gpu3ds/src/gx.rs` | command-list parse (header, masks, consecutive writes, jumps), shader/uniform uploads, draw assembly |
| `src/gpu3ds/src/vertex.rs` | the 12 loaders, formats, fixed attributes, index buffer, topology expansion |
| `src/gpu3ds/src/shader/{mod.rs,pica.rs,tev.rs}` | PICA VS -> GLSL; TEV -> fragment GLSL; GLSL -> SPIR-V (naga) |
| `src/gpu3ds/src/tex.rs` | morton tiling, the 14 texture formats + ETC1/ETC1A4, colour-buffer formats |
| `src/gpu3ds/src/transfer.rs` | display transfer, texture copy (CPU, guest memory) |
| `src/gpu3ds/src/vk.rs` | the native Vulkan executor |
| `src/gpu3ds/src/lcd.rs` | LCD framebuffer state + screen read-out |
| `src/gpu3ds/tests/*.rs` | register decode, command-list parse, shader translation (naga-validated), TEV, texture decode |
| `src/front/src/ds/{mod.rs,layout.rs}` | the two-screen layout (stacked / side by side / single) and composition |
| `src/os3ds/src/services/gsp.rs` | GX commands 1/3/4 and WriteHWRegs/ReadHWRegs/SetBufferSwap through gpu3ds; P3D/PPF interrupts |
| `src/os3ds/src/bin/boot3ds_os.rs` | `--gpu`, frame captures to PNG + contact sheet |
| `Cargo.toml` (root) | member `src/gpu3ds` |

## Pinned facts (sources)

Sources: 3dbrew `GPU/Internal Registers`, `GPU/Shader Instruction Set`, `GPU/External Registers`,
`GSP Shared Memory`, `GX Shared Memory`; Citra/Azahar `video_core/regs_*.h`, `command_processor`,
`shader_interpreter`, `texture_decode`, `gpu.cpp` (display transfer). Values used by the code:

- **Command list:** pairs (value, header); header bits 0-15 register, 16-19 byte-enable mask,
  20-27 extra words, 31 consecutive; each command padded to 8 bytes. `0x010` raises P3D;
  `0x22E`/`0x22F` draw / draw indexed; `0x238-0x23D` command-buffer size/address/jump channels.
- **Vertex input:** `0x200` base (phys/8), `0x201-0x202` 12 x (format 2 bits, size-1 2 bits),
  fixed mask bits 48-59, count-1 bits 60-63; loaders at `0x203+3i` (offset, components 0-11 or
  12-15 = 4..16-byte padding, stride bits 16-23 / count bits 28-31 of the third word); index
  `0x227` (offset, bit 31 = u16), count `0x228`, first vertex `0x22A`; fixed attributes `0x232`
  index, `0x233-0x235` four float24 (w first); topology `0x25E` bits 8-9.
- **VS unit** (GS at `-0x30`): bools `0x2B0`, ints `0x2B1-0x2B4`, input count `0x2B9`, entry
  `0x2BA`, input map `0x2BB-0x2BC`, output mask `0x2BD`, float uniform index `0x2C0` (bit 31 =
  f32), data `0x2C1-0x2C8` (f24: 3 words w,z,y,x; f32: 4 words w..x), code `0x2CB`/`0x2CC-0x2D3`,
  opdesc `0x2D5`/`0x2D6-0x2DD`. Output semantics `0x050-0x056` (position 0-3, quat 4-7, colour
  8-11, tc0 12-13, tc1 14-15, tc0.w 16, view 18-20, tc2 22-23), count `0x04F`.
- **Shader ISA:** opcode bits 26-31; format 1 (desc 0-6, src2 7-11, src1 12-18, idx 19-20, dst
  21-25), inverted (src1 14-18, src2 7-13), CMP (cmpy 21-23, cmpx 24-26), flow (num 0-7, dst
  10-21, condop 22-23, refy 24, refx 25; bool id 22-25; int id 22-23), MAD/MADI (desc 0-4, src3
  5-9 / 5-11, src2 10-16 / 12-16, src1 17-21, idx 22-23, dst 24-28); opdesc: mask bits 0-3 (x =
  bit 3), negate 4/13/22, selectors 5-12/14-21/23-30 (x in the top pair).
- **Rasteriser:** cull `0x040`, viewport half-sizes f24 `0x041`/`0x043`, depth scale/offset f24
  `0x04D`/`0x04E`, scissor `0x065-0x067`, viewport corner `0x068`, w-buffer `0x06D`.
- **Textures:** units at `0x081`/`0x091`/`0x099` (border, size height 0-10 / width 16-26, params:
  mag bit 1, min bit 2, wrap t 8-10, wrap s 12-14; address +4 phys/8), formats `0x08E`/`0x096`/
  `0x09E`; enable bits `0x080` 0-2; formats 0 RGBA8 .. 13 ETC1A4; 8x8 morton tiles, row 0 of
  memory = the top (t = 1).
- **TEV:** stages at `0x0C0, 0x0C8, 0x0D0, 0x0D8, 0x0F0, 0x0F8` (sources, operands, ops, const,
  scale); buffer config `0x0E0` (update rgb bits 8-11, alpha 12-15), buffer colour `0x0FD`.
- **Output merger:** `0x100` (bit 8 blend vs logic op), `0x101` blend eq/factors (Vulkan enum
  order), `0x103` blend colour, `0x104` alpha test, `0x105-0x106` stencil, `0x107` depth test /
  colour mask / depth write; framebuffer: depth format `0x116`, colour format `0x117` bits 16-18,
  depth address `0x11C`, colour address `0x11D`, size `0x11E` (width 0-10, height-1 12-21).
- **GX commands** (GSP shared memory +0x800): 1 process command list (address, size), 3 display
  transfer (in, out, in dims, out dims, flags), 4 texture copy (in, out, size, in width/gap, out
  width/gap, flags). Interrupts: PSC0 0, PSC1 1, VBlank 2/3, PPF 4, P3D 5, DMA 6.
- **Display transfer flags:** bit 0 flip, 1 input linear, 2 crop, 3 texture copy, 5 don't swizzle,
  8-10 input format, 12-14 output format, 24-25 scaling. LCD/transfer formats: 0 RGBA8, 1 RGB8,
  2 RGB565, 3 RGB5A1, 4 RGBA4 (not the PICA colour-buffer order).
- **LCD:** framebuffer info at GSP shared `+0x200` (top) / `+0x240` (bottom): byte 0 index, byte 1
  update flag, two 0x1C entries from +4 (active, left address, right address, stride, format,
  select, attribute). PDC0 `0x400400`, PDC1 `0x400500`: +0x68 left A, +0x6C left B, +0x70 format,
  +0x78 select, +0x90 stride. Top screen 400x240 (stored 240 wide), bottom 320x240.
- **Address map:** VRAM phys `0x18000000` = virtual `0x1F000000`; FCRAM phys `0x20000000` =
  linear virtual `0x14000000`.

## Plan

1. This doc; crate skeleton; regs + float24 + command-list parser + tests.
2. Vertex gather, PICA shader translation, TEV, texture decode, with tests (naga-validated GLSL).
3. Vulkan executor (device by `NXGFX_GPU`), passes, write-back; display transfer / texture copy.
4. os3ds wiring (GX 1/3/4, register writes, SetBufferSwap, VBlank framebuffer info), interrupts.
5. `front::ds` layout + composition; harness captures + sheet; boot Sonic on GPU 1; read frames.
6. Outcome below, checkpoint commits throughout.

## Outcome

### Built

- **`src/gpu3ds`** (new crate, the files of the table above except `web.rs`, which is W7's):
  the command processor (pairs, byte masks, extra words, consecutive writes, the two jump
  channels, P3D on `0x010`), shader-unit uploads (code, descriptors, f24/f32 uniforms, fixed
  attributes), vertex gather (12 loaders, 4 formats, padding components, fixed attributes, u8/u16
  indices, list/strip/fan), the vertex program -> GLSL (every instruction of the ISA including
  the MAD/MADI, CMP, inverted and flow forms; the PICA control stack as local arrays), TEV ->
  fragment GLSL (all operations and modifiers, scales, delayed combiner buffer, alpha test,
  depth scale/offset), naga GLSL -> SPIR-V, the 14 texture formats + ETC1/ETC1A4, colour-buffer
  encode/decode, display transfer (tiled/linear both ways, format conversion, flip, 2x1/2x2
  scaling, crop) and texture copy, the LCD read-out, and the Vulkan 1.3 executor (dynamic
  rendering, dynamic depth/stencil/cull/viewport/scissor/blend constants, pipelines keyed by
  shaders + blend + write mask, guest-memory render targets per pass, depth cleared by fills).
- **`src/os3ds`** (gsp): GX 1 process command list (P3D per finalize), GX 3 display transfer
  and GX 4 texture copy (PPF), memory fills told to the GPU (depth clears), `WriteHWRegs` /
  `WithMask` / `RegRepeat` / `ReadHWRegs` into gpu3ds's external register file (the PDC
  framebuffer registers set the LCDs), `SetBufferSwap`, and the GSP's VBlank application of the
  shared framebuffer info. Virtual <-> physical for VRAM and the linear heap. Without a GPU in the
  run, the old gap refusals stay (the W3 tests run that way).
- **`src/front/src/ds`**: the two-screen layout (stacked default, side by side, top, bottom;
  letterboxed viewports; composition). The headless harness compiles the same file (`#[path]`)
  instead of linking the front end's Switch engine.
- **Harness** (`boot3ds_os`): `--gpu` (refuses to start without `NXGFX_GPU`), `--shots <ms>`:
  both LCDs read back from guest memory every N ms, composed in the `front::ds` layout, written to
  `frames/frame-<ms>.png`, contact sheet `sheet-1.png`; the boot log gains a `gpu3ds` section.
- **runtime3ds (a blocking defect, named):** the interpreter did not run the ARMv6 parallel
  add/subtract family; Sonic's `strcmp` at `0x323BB0` uses `UQSUB8` (`0x323BC0`), so once the GX
  completion arrived the main thread re-entered the interpreter at `0x323BC0` 110,000+ times
  with unchanged registers (the miss is `Step::Unsupported`, the run loop retries). Added the whole
  family (S/Q/SH/U/UQ/UH x ADD16/ASX/SAX/SUB16/ADD8/SUB8, GE bits) and `SEL`
  (`interp/arm.rs`).

### Tests

- `cargo test --release -p gpu3ds`: 15 CPU tests (`tests/pica.rs`): float24 + packed uniforms;
  header decode/masks/framebuffer size; a command list uploading code, descriptor, an f24 uniform
  through consecutive writes, a byte-masked write and P3D; the jump channel replacing the list; a
  draw gathering float attributes through loader + input map; strip/fan expansion; a vertex
  program translated and compiled to SPIR-V (magic checked); every ALU opcode + IFU/LOOP/CALLU/
  JMPU/BREAKC/CMP/MAD/MADI compiled; TEV modulate + alpha test + buffer update (text and SPIR-V);
  every TEV operation/modifier/source compiled; morton + RGB565/RGBA8/IA8/A4; ETC1 individual,
  negated and differential blocks; colour-buffer round trip for all 5 formats; display transfer
  (tiled RGBA8 -> linear RGB8) and texture copy with gaps; the LCD read-out orientation. The TEV
  "never" alpha test failed first (naga rejects code after a bare `discard`) and was fixed in
  `tev.rs`.
- `tests/vulkan.rs` (opt-in: `GPU3DS_VK_TEST=1 NXGFX_GPU=1`): a PICA command list (vertex program,
  3 attributes, 1 loader, TEV, an RGB565 texture, an RGBA8 target in VRAM) draws a vertex-coloured
  triangle and a textured one on the RTX 5090 device 1; the pixels read back from guest memory are
  checked: blue lower-left, red where t is near 1 (texture top rows), green where t is near 0.
  Passed first run (0.47 s); the target is `build/DS/W4/vk-triangles.png` (read: correct).
- runtime3ds `interp::arm::tests`: `UQSUB8` on strcmp's operands, UADD8/SSUB16 GE bits, QADD8
  saturation, UHADD16, SASX. `cargo test --release -p runtime3ds -p os3ds -p gpu3ds`: all pass
  (runtime3ds 52, os3ds 23, gpu3ds 15 + 1 opt-in).
- `cargo test --release -p front --lib ds::`: the layout tests (stacked default/centring,
  letterbox and side by side, composition).

### Verified - the Sonic boot on GPU 1

`build/DS/W4/sonic/boot.log` (+ `frames/`, `sheet-1.png`, `gaps.txt`), same DLL and input as
W3, `NXGFX_GPU=1`, 20 s.

- **The W3 wait is gone.** The main thread no longer parks at `0x2A7B24`: the GX command list
  runs (`command list 0x20306b20 (0x7480 bytes): 0 draws, 1 P3D`), the display transfer runs
  (`0x185f8000 128x128 fmt 4 -> 0x20316d20`, PPF), 68 `WriteHWRegs`/`WithMask` set the PDC
  registers (both LCDs at `0x18300000`, RGBA8), the title turns the LCDs on
  (`gsp: SetLcdForceBlack 0`), loads its data from RomFS, creates its worker threads (8 threads
  ran) and initialises the DSP.
- **The boundary is the DSP (W5).** `dsp::DSP` `LoadComponent` is accepted, then
  `WriteProcessPipe` (0x000D), `0x0007` and `ReadPipeIfPossible` (0x0010) are refused (no DSP
  firmware runs). The title then builds its audio structures from the pipe answer it never got
  (`0x39E8C8` loop), signals the handle stored in them (`svc SignalEvent handle 0x1ff6cff2 thread 0
  at 0x39e954` -> `0xF8C007F4`) and reports a fatal error (`err:f Throw: type 0, result
  0xf8c007f4`). Thread 0 parks at `0x32D91C`. Answering the pipe without a running DSP would be a
  faked service result (plan R4, the real-I/O rule), so it stays W5's.
- **Frames:** 20 captures, `sheet-1.png` read: every frame is black on both screens. That is the
  truth of the run: the title issued no draw (draws assembled 0) before the fatal error, and the
  LCD framebuffer at `0x18300000` was never written. No menu pixels exist yet.
- **Input:** the HID ring was published 1,191 times and all 5 script steps applied, but the title
  stops before any loop that reads the pad: **unproven** (as in W3).
- **Observed, not diagnosed:** around the DSP calls, thread 3 (the title's GSP interrupt thread,
  whose P3D/PPF branch `0x46DD30` is not in the recompiled set: 23 new hints in
  `discovered.tsv`) starts re-entering the interpreter at `0x46DD30` (4.8M misses at that one
  site in the run, registers unchanged per entry, thread budget 0 at the end). That branch then
  takes the title's lock at `0x46DD44` (`ldrex`/`strex`); a lock left held by the faulted main
  thread would explain a spin, but no probe shows it yet. It matters again after W5; the
  next run should rebuild the DLL with the hints so the branch is recompiled.

### Gaps (remaining)

- **DSP pipe/firmware (W5)**: the next blocker of the boot (above).
- Not built in gpu3ds, named per draw in the ledger when a title asks for them: geometry shaders,
  fragment lighting, fog/gas, procedural texture (unit 3), cube/shadow textures, exclusive
  scissor, logic ops other than copy, custom border colours, depth read-back (a title sampling a
  depth buffer), immediate-mode vertex submission (fixed attribute index 15).
- The window present: the screens reach PNGs through `front::ds::layout`; a windowed swapchain
  present of the two rects is not wired (the 3DS build is not linked into a game exe until W6).
- `front/src/ds/touch.rs` (pointer -> touch) not built.
- Performance: one synchronous submit per pass, guest memory through byte reads.
- AppletUtility 0x7/0x4 (W3's two lines).

### Next

W5's DSP (the plan's teakra-class interpreter or the HLE audio pipe with real output), then this
wave's Sonic boot again with `--gpu`: the first draws will go through the path the Vulkan test
proves.
