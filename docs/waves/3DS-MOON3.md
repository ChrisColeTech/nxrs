# 3DS-MOON3 - Pokémon Moon (.cia) from flat gray screens to its logos and title (D15 / C-30)

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON3`, branch `3DS-MOON3`, base
`a23e40f` (gameplay-harness). Title: Pokémon Moon (`moon3ds`, library entry "Pokémon Moon", build folder
`P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\nxrs\Pokemon Moon`). GPU: `NXGFX_GPU=1`. Base wave: `3DS-MOON2.md`;
issue rows D15, D16, D22, D23 (`32-REMAINING-WORK-PLAN.md`), C-30 onward (`3DS-CIA.md`). Sonic belongs to 3DS-W6b:
not run here. Baseline run: `D:\Projects\RecompLauncherEngine\build\play\20261128-184504-moon3ds` (88/88 steps,
30.3 FPS, both screens flat gray).

## Pinned facts (read before any code)

- **Every texture Moon samples sits at an address no memory backs.** The baseline's draw notes: the render target
  is `0x18000000` (VRAM, 256x512 RGBA8), and the textures are at `0x1420d780` (RGB565 128x512), `0x1424f680`
  (ETC1), `0x14295a00` (A4), `0x14297e80` (IA4), `0x1422e400` (ETC1A4) ... The PICA reads physical addresses; the
  GPU's guest view (`gsp::Phys`) backs only VRAM `0x18000000..0x185FFFFF` and FCRAM `0x20000000..0x27FFFFFF`, so
  `0x14xxxxxx` reads as zeros: the averages ~0 are the zeros, and the quads draw black/transparent texels over the
  clear colour (the gray).
- `0x1420d780` is a **virtual** address of our LINEAR window (the run log: `linear alloc 0x42dc000 at 0x14000000`).
  The title wrote it into the texture registers unconverted: its SDK converts only the LINEAR window its kernel
  has.
- **Moon's exheader declares kernel 2.50** (ARM11 kernel capability `0xFC000232`); Sonic's declares 2.30
  (`0xFC00021E`), and Sonic's textures are at `0x20ee5e80` (FCRAM, converted). Azahar `Process::
  GetLinearHeapAreaAddress`: kernel version `< 0x22C` -> LINEAR at `0x14000000`, else `0x30000000`
  (`NEW_LINEAR_HEAP_VADDR`, from system 8.0). Our boot maps the LINEAR window at `0x14000000` for every title.
- Hypothesis: with LINEAR at `0x30000000` for kernel >= 2.44, Moon's addresses become `0x30xxxxxx` VAs, its SDK
  converts them to `0x20xxxxxx`, and the textures read the bytes it wrote. Disproved if, after the move, the
  texture registers still hold unbacked addresses or the averages stay ~0.

## Plan

1. LINEAR window by the exheader's kernel version: `launch::map_regions` maps it at `0x14000000` or `0x30000000`;
   `runtime3ds::mem::Memory` keeps that base; `Process3ds::alloc_linear` bumps inside it; `gsp::Phys` /
   `phys_to_virt` (also the DSP's) map FCRAM to it. Tests: os3ds launch (kernel 2.50 -> `0x30000000`, 2.30 ->
   `0x14000000`), gsp phys mapping, runtime3ds linear alloc in the window.
2. Relink, run `moon3ds`, read the notes (texture addresses, averages) and the sheets.
3. Then whatever the next stop proves (CRO load: D16/D23, more services, GPU features), each new gap a C-row.
4. Route checks for moon3ds once the title shows (`play.py checkpoint`).

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/launch.rs` | kernel version, LINEAR base |
| `src/runtime3ds/src/{mem.rs,lib.rs,svc.rs}` | the LINEAR base in memory, alloc inside it |
| `src/os3ds/src/services/{gsp.rs,dsp.rs}` | physical <-> virtual through the base |
| `src/os3ds/src/services/ldr_ro.rs`, `cro.rs`, `src/translator3ds/src/hints.rs` | only if Moon reaches LoadCRO |
| `src/gpu3ds/*` | only what a next stop proves |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | moon3ds only |
| `docs/waves/3DS-CIA.md` | C-30 onward |
| this document | plan and outcome |

## Outcome

(written at the end)
