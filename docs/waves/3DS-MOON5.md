# 3DS-MOON5 - Pokémon Moon from the opening cutscene into first gameplay; D29, D30, D32

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON5`, branch `3DS-MOON5`, base
`a33ce66` (gameplay-harness). Title: Pokémon Moon (`moon3ds`). GPU: `NXGFX_GPU=1`. Base wave: `3DS-MOON4.md`;
issue rows D29, D30, D32 (`32-REMAINING-WORK-PLAN.md`); C-39, C-40, C-41 (`3DS-CIA.md`). Baseline:
MOON4's final run `D:\Projects\RecompLauncherEngine\build\play\20261128-212855-moon3ds` (90/90 steps, 26.6 FPS
over [60, 400] s in the 3D opening). Sonic is not run here; `src/gpu3ds` is not touched unless it blocks.

## Pinned facts (read before any code)

- **D29 / C-40, a lead from the HID header.** `Host::write_pad` (`src/os3ds/src/hle.rs`) writes the PAD and touch
  section headers (`write_section_header`) with the current tick at offset 0x0 and the previous one at 0x8 on
  **every** update. On the hardware those two words are `index_reset_ticks` / `index_reset_ticks_previous`: the
  tick when the HID module last wrote **entry 0** (the ring wrapped) and the one before (Azahar
  `hid.h` SharedMem, "CPU tick count for when HID module updated entry index 0"; `hid.cpp` updates them only
  `if (mem->touch.index == 0)`, and the same for the pad). The SDK's readers use that word to tell a wrapped ring
  from new entries; a word that changes on every sample looks like a fresh ring each read, so samples already
  read (the press edge among them) can be read again. Three letters per 0.15 s tap fits an edge seen on
  several game frames while it stays in the 8-entry ring.
- The harness's `touch x y 0.15` holds the press 0.15 s (`PIPE_TOUCH` until an `Instant`), about 9 HID samples at
  `FRAME_MS` 16; the hardware samples touch at ~234 Hz (Azahar `pad_update_ticks`), so 0.15 s is an ordinary tap.
  If the header fix alone types one letter per tap, the harness was not at fault.
- **C-41:** `nwm::UDS` is not in `hle::service_of`, so `srv:GetServiceHandle` refuses it. Azahar's `nwm_uds.cpp`
  is the reference for what a console with no peers answers.
- **C-39:** `fs: OpenFileDirectly archive id 0x2345678a is not served` at the name entry. The archive is the NCCH
  of system title `000400DB00010302` (CFG's bad-word list); Azahar builds a stand-in when the NAND has none.

## Plan

1. D29: the section headers' ticks only when the index wraps to 0, both sections; an os3ds test of the ring
   (index, header ticks, entries, `valid`). Run moon3ds to the name entry and read the typed name.
2. D30: register `nwm::UDS` with the answers Azahar gives a console with no peers, refusing what can't be real
   with gap lines; C-39 served from the dump/staging if it carries the archive, else the hardware's not-found.
3. Extend moon3ds past the opening into the player's room and the first movement; route checks after the sheets.
4. D32: once Moon saves, a `moon3ds-saved` scenario booting from a saved copy under `build/saves/moon3ds/`
   (`save = ...`), to the Game Freak logo and the title; route checks.

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/hle.rs` | D29 HID headers; nwm::UDS service mapping |
| `src/os3ds/src/services/{misc.rs or nwm.rs, fs.rs}` | C-41, C-39 |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | moon3ds, moon3ds-saved |
| `build/saves/moon3ds/` | the saved copy (not in git) |
| `docs/waves/3DS-CIA.md` | C-39..C-41 outcome, new rows |
| this document | plan and outcome |

## Outcome

(pending)
