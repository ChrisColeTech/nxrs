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

Moon now plays from boot through the language choice, the professor, the name typed by touch (one letter
per tap), the whole 3D opening, and into **first controllable gameplay**: the player wakes on the bed in their
room (~396 s), gets up on the stick, walks the room and reads the TV ("They are showing a movie on TV." / "The scene
is showing four boys walking down a set of railroad tracks..." / "But it's time you get going!"). The field's
local-wireless loop runs quietly and the guest no longer runs out of TLS.

### Built

| item | change | why it fixes the cause |
|---|---|---|
| D29 / C-40 | `hle::write_section_header`: the PAD and touch sections' ticks at 0x0/0x8 change only when the ring wraps to entry 0 | they are `index_reset_ticks` (Azahar `hid.h`); a tick that changed every sample made the SDK re-read samples it had read, the press edge among them. The harness was not at fault (0.15 s = ~9 samples; the hardware samples at ~234 Hz) |
| D30 / C-41 | `services/nwm.rs`, `Service::Uds`: nwm::UDS as a console with no peers | initialize (real status event), status "not connected", empty beacon scans, the probe parameter kept, hosting alone (the only node), DestroyNetwork (WrongStatus when not hosting); joining/bind/data refused with gap lines |
| D30 / C-39 | `fs::ncch_title_missing`: an NCCH archive of another title answers NotFound `0xC8804478` with a gap line naming it | no NAND or system titles are staged, so the bad-word list's title is missing as on a console without it; "invalid archive" is not what FS says. The GPL stand-in list Azahar ships was not copied |
| C-44 (new) | `runtime3ds::create_thread`: TLS slots lowest-free, freed at ExitThread, zeroed on reuse | one slot per thread index ran past the 511-slot region once the field's wireless retries had started ~500 threads; later threads' IPC read zero (command 0, session 0, millions of guest faults) |
| scenario | `moon3ds` (760 s): the opening, the bed, LDown to get up, walking, A at the TV, X | first gameplay; route checks below |

Diagnosis kept apart: C-43 (one run stalled after the name, thread 6 spinning in a list walk at `0x25efd4`,
likely a node queued twice) is recorded, not fixed (seen once in four runs, on the GPU shared with the Chrome wave).

### Tests

- os3ds `hle::tests::the_hid_ring_ticks_change_only_when_entry_0_is_written` (new): no reset tick before the wrap,
  each sample's x/y and valid flag, the new reset tick and its previous at the wrap. The old code wrote a tick per
  sample, which this asserts against.
- os3ds `tests/devices.rs::the_hid_script_lands_in_successive_ring_entries`: failed after the fix on its
  "previous tick" assertion, which encoded the per-sample tick; now asserts the reset tick stays.
- os3ds `services::nwm::tests::a_console_with_no_peers_initializes_scans_nothing_and_hosts_alone` (new).
- os3ds `tests/fs_paths.rs::a_missing_system_title_is_not_found` (new; before: `0xC8804476`).
- runtime3ds `tls_tests::tls_slots_are_reused_after_a_thread_exits` (new; 600 threads come and go in slot 3).
- `cargo test --release -p os3ds -p runtime3ds -p gpu3ds -p front3ds`: all pass (also after merging
  gameplay-harness `3b30769`); `py -m unittest scripts.test_play`: OK. No Switch crate changed.

### Runs (this worktree's `build\play\`)

| run | GPU | engine | result |
|---|---|---|---|
| `20261128-215040-moon3ds-d29` | 1 | D29 | "Sub" typed (one letter per tap); then C-43's stall after the name (killed at 409 s) |
| `20261128-215820-moon3ds-r2` | 0 | + C-39, C-41 (refusing host) | 159/159, the room and the bed at 354/396 s; from 317 s C-44's TLS faults; 26.9 FPS [60, 400] s |
| `20261128-221112-moon3ds-r3` | 0 | + C-44 | no faults; UDS re-initialized ~2900 times (host refused); the bed waits (A does nothing); killed |
| `20261128-221843-moon3ds-r4` | 0 | + hosting | 162/162, **up from the bed, walking, the TV**; gap ledger clean; 28.2 FPS (5% low 23, min 17) over [60, 400] s |
| `20261128-222801-moon3ds-r5` | 0 | same | the same; X pressed while the TV text was up opened nothing |
| `20261128-223726-moon3ds-w5f-faults` | 0 | + gameplay-harness `3b30769` (W5f) merged, `--faults` | 174/174, **29.6 FPS** (5% low 25.5, min 19) over [60, 400] s; every route check on route; route references taken from it |
| `20261128-224735-moon3ds-menu` | 0 | same | 181/181, 29.9 FPS (5% low 26.1); this time LDown~3 walked out of the room: Kukui in the living room ("Hey there, Sub!"), Mom ("I still remember seeing you battle the Indigo Gym Leaders..."), Kukui "Let's get a move on to the next town over, cousin! Time for you to meet the island kahuna" (546 s); walk_1 0.194 and room_3 0.245 from the references, on route |

### The merged W5f engine (lead's check, `20261128-223726-moon3ds-w5f-faults`)

- The opening still draws: Aether Paradise (220 s), the Pokémon Moon logo in the dome (261 s), the house at night,
  Lillie in the moonlit field, the room, the bed, walking, the TV. FPS up from 28.2 (r4) to 29.6 over the same window.
- D31: Gladion at 220 s is still a flat dark-gray figure, as in every run since MOON4 (also before W5f), so it is
  not a transient stand-in. Worker lines in the 20 s before it: 25 at 202.85 s (pipelines of vertex program
  `afc6364e559cd987`, 292 words: "builds on the worker; CPU vertices meanwhile"), 210.93 s and one at 216.97 s
  (`pipeline 105e25f05bc4623b`, the same program); none in the last 2 s. 302 such lines in the run, 153 of them in
  240-260 s.
- Fault captures (11): black frames at presents 1, 6, 3872, 4229, 4572, 4671, 5947, 7961, 9880 (scene fades:
  boot, before the professor, around the name entry, the cutscene cuts) and two gap-triggered captures (boss:U
  0x0030 at boot, the bad-word title at 143.6 s). No red lines.

Nothing else of mine ran alongside; other waves' games may have shared GPU 0 (W5f Sonic).

### Sheets read

- r4/r5 sheet-1: language choice, confirm, "Your settings have been saved", Kukui with the Poké Ball, "Your
  name?" with the keyboard, "Sub" typed, "So, you go by Sub?" Yes/No, Kukui with Rockruff and the portrait.
- sheet-2: Aether Paradise (Gladion drawn flat dark gray: C-42/D31), the moon through the dome, the house at night,
  the moonlit field, the player's room by day (TV, Pikachu doll), the player asleep on the bed with Meowth
  (396-459 s: A does not wake him), then standing in the room (463 s, the bottom screen now the gray striped field
  screen), walking to the TV (466-470 s).
- sheet-3: the TV text boxes; r5's X during the text did nothing.

### Unproven / next

- **D32 not reached.** Moon wrote nothing to its save after the boot's format (`save/main` 441,856 bytes at
  1.3 s in every run, no later FS write; "Your settings have been saved" adds none). Through the room, the living
  room and Kukui's "next town" line there is no autosave, and the scenario never had X pressed outside text, so
  no save menu was seen. `moon3ds-saved` needs the first point where the title saves (a save prompt or the X
  menu further on, past Iki Town); then copy that run's `save/` to `build/saves/moon3ds/` and boot with
  `save = "build/saves/moon3ds"`. Owner: the next Moon wave.
- C-43 (intermittent stall, seen once), C-42/D31 (next 3DS GPU wave).
- No translator3ds file was touched (A32-W1 owns `discover.rs` and `codegen/arm.rs`); `src/gpu3ds` untouched.
