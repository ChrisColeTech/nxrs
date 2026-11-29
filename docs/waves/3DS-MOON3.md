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

The gray screens are gone. Moon now draws its first-boot language choice (Pikachu on the beach, English /
Español / Français / Deutsch, the help text on the bottom screen) at 30 FPS. A takes English, "Begin game"
confirms, "Your settings have been saved" and "You have a message from the Alola region's own Professor..."
follow, and at ~68 s, when the opening's CROs (AppDemo, SeqEditor, SequencePlayer, Object) are loaded and running,
a jump to address 0 stops it (C-37, open). The language choice comes before any logo or title on a fresh save, so
the Game Freak logo and the title screen were not reached.

The hypothesis was half right. Moving LINEAR alone was not enough: after it, the textures sat at `0x30xxxxxx`,
which was still unconverted. The title asks the kernel for the offset with `svcGetProcessInfo(20)`, and that
answered 0.

### Commits (branch `3DS-MOON3`)

| commit | what |
|---|---|
| `c4128ef` | C-31 part 1: LINEAR window by the exheader's kernel version (`0x30000000` from 2.44), GSP/DSP physical <-> virtual through `Memory::linear_base`; this doc's plan |
| `4fa0132` | C-31 part 2: GetProcessInfo 20; C-32: display transfer crop strides by the input width (+ the flip/crop skew), on the CPU and GPU paths; transfer-shape notes |
| `0b8daa0` | C-33: FS OpenDirectory's archive handle words, missing directory not found, Directory:Read mapped buffers + entry kind/size, GetSdmcArchiveResource layout; C-36 first-seen IPC lines |
| `6fb6e5c` | C-34/C-35: FSFile OpenLinkFile (read-only), Set/GetPriority |
| `d5e359b` | null-jump diagnostic; per-load list of the loaded CROs' unresolved imports |
| `3361cfa` | moon3ds scenario follows the first-boot flow; route references (language, confirm) |
| `9129503` | the null-jump line dumps r0's and r1's objects |

### The gray cause (C-30 -> C-31 + C-32)

1. **Textures read from unbacked addresses (C-31).** In the baseline the textures were at `0x1420d780`,
   `0x1424f680` and so on. These are virtual addresses in our LINEAR window, written into the PICA's texture
   registers without conversion. The GPU's physical view backs only VRAM and FCRAM, so every texel read 0, and
   the quads drew transparent black over the gray clear. Moon's SDK makes a physical address by adding
   `svcGetProcessInfo(20)` (the offset from LINEAR to FCRAM) to the pointer. Our kernel answered 0. Moon also
   declares kernel 2.50 (`0xFC000232`), and titles from 2.44 on have LINEAR at `0x30000000` (Azahar). After the
   fix the textures are at `0x2020d780` (`avg b8e5c7ff`), `0x2024f680` (ETC1, `avg 828282ff`) and so on.
   Sonic (2.30) keeps `0x14000000` and already had physical texture addresses, because its SDK converts with a
   fixed offset.
2. **Sheared screens (C-32).** With real texels, both screens were sheared diagonally in 8-line steps. Moon's LCD
   transfers are `0x1801c000 256x512 fmt 0 -> 240x400 fmt 1, flags 0x1004` (crop). We used the output width
   (240) as the input line length. The hardware uses the input width (256); crop only shifts the output when a
   flip is also set (Azahar `SwBlitter::DisplayTransfer`). Fixed on both the CPU and the GPU path.
3. Then fs stops, each found from the new first-seen IPC lines: OpenDirectory read its archive handle one word
   late, so every call was "invalid archive". The title showed this as "The SD Card couldn't be recognized"
   (C-33). Then OpenLinkFile (C-34) and file SetPriority (C-35).

### Tests

`cargo test --release`: gpu3ds 48, os3ds 57, runtime3ds 68, front3ds 13 passed, 0 failed.
`py -m unittest scripts.test_play`: 13 OK. No shared crate (os, front, graphics, runtime) was changed. New or
changed tests:

- os3ds `launch::the_linear_window_follows_the_kernel_version`: Moon's and Sonic's descriptors, the mapping,
  `fcram_to_virt`, a GPU read through `gsp::Phys`.
- runtime3ds `svc::linear_allocations_land_in_the_titles_linear_window`: ControlMemory LINEAR inside
  `0x30000000`, the window's end, GetProcessInfo 20 for both windows. With the GetProcessInfo part, it fails on
  the old answer of 0.
- gpu3ds `a_cropping_transfer_strides_by_the_input_width`: stride and skew. It does not compile against the old
  code (no `output_address`), and the old stride gives the wrong texels.
- os3ds `fs_paths::a_directory_opens_by_its_archive_handle_and_reads_its_entries`; the SelfNCCH test gains
  OpenLinkFile and Set/GetPriority.
- os3ds `cro_tests`: `unresolved_imports` names an import until a later module resolves it.
- front3ds `feed::each_ipc_command_and_result_is_logged_once`.

### Runs (this worktree's `build\play\`, GPU 1)

| run | engine | result |
|---|---|---|
| `20261128-193021-moon3ds` (150 s) | LINEAR at `0x30000000` | textures now at `0x30xxxxxx`, still averaging ~0: the hypothesis is half disproved (still virtual addresses) |
| `20261128-193548-moon3ds` (150 s) | + GetProcessInfo 20 | real texels (beach, sea, text) but sheared diagonally on both screens (C-32) |
| `20261128-194201-moon3ds` (150 s) | + crop stride | a correct picture: the beach and "The SD Card couldn't be recognized" (C-33) |
| `20261128-194750-moon3ds` (40 s) | + IPC first lines | `Fs cmd 0x080b -> 0xc8804476` |
| `20261128-195246-moon3ds` | + C-33 | `err:f`: file command 0x080C (C-34) |
| `20261128-195611-moon3ds` | + C-34 | `err:f`: file command 0x080A (C-35) |
| `20261128-200122-moon3ds` | + C-35 | **language choice -> Begin game -> settings saved**; at 68 s the opening's CROs load, then the jump to 0 |
| `20261128-200541-` / `-201102-moon3ds` | + diagnostics, the 123-hint build | the null jump at `lr 0x6b2458`; CRO imports all resolved after the 4 loads |
| `20261128-201534-moon3ds` (full scenario) | final engine | **hung** at 68 s, steps 25/88; **30.45 FPS over [10, 65] s** (1675 frames; nothing else was running on GPU 1); 0 interpreted blocks and 0 faults until 68 s |
| `20261128-201741-moon3ds` (66 s) | the same, renamed window shot | the route reference run: `language` and `confirm` on route (distance 0.0) |
| `20261128-202124-moon3ds` (80 s) | + object dump | C-37's evidence (r0/r1 objects) |

report.md of `20261128-201534-moon3ds`:

```
# moon3ds: hung
- ran 100.6 s, steps 25/88
- FPS in [60, 400] s: mean 6.8, 5% low 0.0, min 0.0 (target 30); 2070 frames
| fault | 2 | 2 | 68.4 | 69.4 | - | `3ds guest fault: 160976 new, 160976 in all (last at 0x274cf)` |
| gap | 3 | 0 | 1.3 | 1.3 | - | `3ds gap: apt: AppletUtility 0x7 has no applet manager behind it (answered 0)` |
| interp | 65 | 65 | 68.4 | 69.4 | 0 / 55 at 69 s | `frames 2070-2070: 55 interp` |
```

(The [60, 400] s window is mostly after the stop. The frame rate while the title runs is 30.45 over [10, 65] s,
from `frames-*.csv`.)

### Sheets read

- `193548` sheet-1: beach and sea textures, and bottom-screen text, all sheared diagonally in 8-line steps.
- `194201` sheet-1: the correct picture. The top is the beach with umbrellas, palms and clouds; the bottom is
  "The SD Card couldn't be recognized. Please end the game and start again." The same in every shot.
- `200122`, `201534` and `201741` sheet-1:
  - boot to 45 s: the language choice (top: Pikachu on a float at the beach, "Play the game in", English
    highlighted, Español / Français / Deutsch; bottom: "Use the +Control Pad to select a language...", the red
    warning, the help line);
  - 58 s: "Selected language: English", Begin game / Select language, "Would you like to start the game with this
    language?";
  - 64 s: the beach with "Your settings have been saved";
  - 66 s: "You have a message from the Alola region's own Profess[or]";
  - 100 s: the last frame before the stop (the beach, no text).

### Route checks

`[moon3ds.checks]`: `language` and `confirm`, references from `20261128-201741-moon3ds`, read first (both on
route, distance 0.0). In the full run `201534` the window shot was also named `language`. It was renamed to
`whole window` before the references were taken.

### How far Moon got

Boot, the first-boot language choice, its confirmation and save, the professor's message, and the opening's CRO
loads (D16: four real LoadCROs plus an UnloadCRO, all linked, recompiled code placed and running). The stop
follows at 68 s (C-37). No Game Freak logo or title screen yet: on a fresh save they come after the opening.

### Unproven / next

- **C-37** (next Moon wave): the jump to 0 inside the method SeqEditor calls at `0x454`. Record the dispatcher's
  previous recompiled target before a jump below the exe, to name that method and the pointer it loaded.
- D23 (hints inside CROs): no interpreted CRO code was seen. All 65 interpreter entries are C-37's walk through
  low memory. Those garbage addresses (`0x0`, `0x4000`, ...) are now in `discovered.tsv`. The translator
  ignores starts outside the exe; this was not checked.
- OpenLinkFile on a writable file is a gap line (shared contents between two sessions are not built).
- Sonic was not run. Its kernel 2.30 keeps the old LINEAR window, but it now answers GetProcessInfo 20 (offset
  `0x0C000000`, where it used to get 0). Its FS OpenDirectory/Read fixes and the crop stride only apply if Sonic
  uses those paths.
