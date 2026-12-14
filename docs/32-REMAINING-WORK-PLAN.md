# 32 — Remaining engine work and delegated execution ledger

**Status: procedural history and execution ledger.** The active game-outcome plan is now
[`33-REFERENCE-DELTA-ROADMAP.md`](33-REFERENCE-DELTA-ROADMAP.md). Delegation follows
[`31-DELEGATION-PROTOCOL.md`](31-DELEGATION-PROTOCOL.md). This file retains prior assignments, evidence and
resource decisions, but it no longer defines product milestones. Source root: `D:\Projects\RecompLauncherEngine`.

## Switch issue list (owner, 2026-11-28): the one list the lead works from

Rules (owner, 2026-11-28):
- Every issue the lead tracks is a row here, with its **source**:
  - **owner**: the owner saw it;
  - **seen**: test pictures or a run showed it;
  - **suspected**: code reading only, no symptom.
- An issue is **closed only when verified**: the symptom is shown gone the way it was reported. A picture issue needs pictures of the same place; an owner-reported one needs the owner's own check. Until then a fix's status is "fixed, not verified".
- A wave's side findings come in as rows (usually suspected). They don't become waves on their own. Owner issues come first, then seen ones; suspected rows wait.

| # | Issue | Source | Status | Wave / evidence |
|---|---|---|---|---|
| USB1 | Standalone player: add games on USB without staging native code or rebuilding the app | owner | USB-A32 `fa2077f`, USB-EXPORT `4f6e853`, USB-BOOT `15dfa53` merged. 369 engine and 90 CLI tests passed. Mac portable runner 83/83, 5 route checks, no red lines, 141 gates. New NSMBU 1.0.2 format-2 export verified on Mac (11,721 hashes). Open: Swift integration and physical drive playback | [48A](48A-STANDALONE-PLAYER.md), [USB-BOOT](waves/USB-BOOT.md), `build/play/20261212-201125-usb-final` |
| USB2 | Native iPad benchmark's last jump capture showed the level intro, not gameplay | seen | standalone benchmark cancelled by owner; verify movement during portable gameplay instead | USB-ROUTE stopped; no device changes, no new runs, plan archived on branch at `346c7b3` |
| SXSG-PACK | Sonic X Shadow: single app, both programs, shared assets where safe, external build caches and iOS switching | owner | W0–2 reviewed at `6d3b485`. W3 `2cc221e` single signed app built, reported Shadow 28.9 vs 21.3 and Sonic 24.8 vs 21.9 FPS. W3 sent back: audio regression, unlocked activation, successor tracking, recovery and full Shadow window outstanding. W4–7 open. | `084807`, `085556` on SXSG-PACK; no identical RomFS files |
| SXSG-AUDIO | P1 AudioOut starvation on managed Mac build | seen | 3,663/3,887/3,745 underruns vs 5; last run 214.6 s slowed vs 1.7. Cause unknown; guest objects identical. W3 agent owns diagnosis and correction. | `SXSG-PACK` W3 vs `085556` |
| SXSG-VIS | Shadow ARK player and foreground visibility | seen | Present in original Mac baseline with five stand-ins and two texture-356 errors. Causality unproven. | `084807` rail, ledge and restart shots |
| NSMBU-RT | NSMBU: sustained 60 FPS and correct real-time audio | owner | Plan reviewed. Docked portable course baseline 15.56 FPS; missed Handheld route invalid. Native signed build prepared, testing pending. USB 11,721/11,721 hashes verified on Mac. | USB4, USB4a, USB-COMBINED; native IPA separate |
| USB3 | In-game iOS gear menu lacks Docked / Handheld | owner | added to IOS-IPA `5653748` and portable engine `b2f96f8`; device cross-build and hosted simulator mode change plus relaunch passed. Actual in-game resolution change on iPad unverified | USB-PLAYER `1681b61` |
| USB4 | Portable performance | owner | USB-SPEED `da436ae`: iPad pacing medians 14.26 → 15.86 FPS across different sessions. USB-BLOCKS `0431efa`: 115 tests passed, 1 ignored. Scalar, short blocks, 64 KiB walk and FP/memory fixture times fell 5%, 42%, 67%, 61%. Combined iPad `aa948fe` 60–120 s: 15.45 → 16.98 FPS, 98.9 → 128.9 blocks/s, 29 underruns overall. | [USB-COMBINED](waves/USB-COMBINED.md) |
| IOS-A64 | Odyssey native iOS | owner | `b461233`, lead rerun 440 passed, 4 ignored. IOS-FIRST `32a1337` supplied missing font, 243 OS tests passed on rerun. Physical A14: 0 presents → 1,625 at ~33s. Both runs show Start. Input, gameplay, audio and integrated relink remain open. | [IOS-FIRST](waves/IOS-FIRST.md), `build/play/ios-first/` |
| IOS-A64-GFX | Odyssey startup graphics warnings | seen | Sampler capacity, two live shader write errors, stage header mismatch and 24 unknown stages; no demonstrated effect on Start. | `build/play/ios-first/normal.log` |
| USB4a | Portable audio distortion | owner | Mac 10,725 underruns including 593 in course. USB-AUDIO `95dddf4`: 240 release tests passed. Synthetic 7.375 ms cadence: 35 → 0 dry entries but 69,143 → 109,920 slowed frames. USB-LISTEN `7b4c175`: iPad 60–120 s, 79.6 → 98.9 blocks/s (need 200), 10.65 → 2 catch-ups/s, 15.90 → 15.45 FPS before USB-BLOCKS. 34 underruns overall. Audible quality open. | [USB-LISTEN](waves/USB-LISTEN.md) |
| USB5 | Missing gear options in standalone player | owner | FPS Counter restored `98ff183`; iPad build installed and simulator test passed for all five entries, counter visibility, mode selection and persistence | mobile `c9ad176`, `build/usb-player-evidence/gear.png` |
| A1 | macOS: NSMBU (32-bit) black on every shot | seen | fixed, not verified by owner (A32-TARGETS, merged `016f7f1`): the game moves its textures with memcpy and the backed map's address-keyed tables never resolved a moved one, so the record is now in the object (D1); the blit quads at z = -w were clipped because MoltenVK lacks the dynamic clip range, now set in the pipeline; a reused TLS region was zeroed at its guest address (SIGSEGV at ~181 s). `nsmbu` 83/83, title, file select, map and course on route, 0 no-target draws, 0 record misses, 0 red lines (lead read both sheets of `-080334-final3`). Windows/Linux not run | A32-RESOLVE (merged `482b1c2`), A32-TARGETS, `build/play/20261211-080334-final3`, baseline `-071333-base` |
| A2 | macOS: NSMBU hangs about 1 s into game time (no control replies, log clock frozen) | seen (2 of 4 runs, all A32 diagnostics on) | open, not sampled: sample the process during a hang. Not seen in A32-TARGETS' 13 runs (guard off in most) | A32-RESOLVE `20261211-054304-base`, `-055921-final` |
| A3 | macOS: NSMBU memory 872 -> 1627 MB over a 90 s run | seen | open: 869 -> 1599 MB at 90 s after MAC-LEAKS (unchanged); with the scene drawing the 240 s run peaks at 2.8-2.9 GB, and the scene's host images (~208 MB) do not account for it. Not investigated | `20261211-071333-base`, `-080334-final3` reports |
| A4 | A32 `tex32_fill` stale reuse and host-image leak; TEX32_TAG growth (docs/46 F4) | suspected (leak audit) | closed by removal: A32-TARGETS deleted `tex32_fill`, FILL32 and the TEX32 tables with the in-place record | A32-RESOLVE, A32-TARGETS |
| A5 | Leaks across graphics/os/runtime/launcher (leak audit, owner-requested) | owner (asked) | fixed, not verified by owner (MAC-LEAKS, merged `4171426`); the growth in Sonic gameplay was not measured (menu-only runs) | MAC-LEAKS, `docs/waves/MAC-LEAKS.md` |
| A6 | macOS: a build with `nxrs-build` replaces the `.app`, deleting the title's save folder and resetting its `.ini` to a stub; `nxrs-build relink` refuses because it does not find the data folder inside the `.app` | seen (Sonic save deleted 2026-12-11, restored from backup; NSMBU `.ini` reset 11 times); owner asked 2026-12-11 for the save out of the build as nxnative has it | save and `.ini`: fixed, not verified by owner (SAVE-HOME, merged `b508e4b`): on macOS the save is `~/Library/Application Support/nxrs/games/<program id>/save`, an in-build save is moved there once (compared byte for byte, the old folder renamed aside, never deleted; two that differ are both kept and reported), and a rebuild carries the `.ini`, save, sdmc and cheats from the old bundle. Shown on NSMBU: save made, rebuilt, hashes identical, file 1 still used (lead saw `build/save-home-evidence/c3/02-select.png`); `nsmbu` 83/83 on route on a copy. Sonic's real save (lead, 2026-12-11, merged `7a1a6d1` tool): the save and `.ini` survived the rebuild, the first start logged `save: moved out of the build ... compared byte for byte` on the 64-bit boot path, both files' SHA-256 equal the backup's (`build/backup/20261211-pre-savehome-sonic`), the old folder is `save.moved-20261211-214937`. Owed: the launcher's Open save folder by hand. Still open: `nxrs-build relink` refuses on macOS; a rebuild discards the pipeline cache (502 MB), shaders and DLC and re-extracts the RomFS. Windows/Linux unchanged by decision of the wave (owner's call whether to move them); each program of a multi-program title keeps its own save | lead's Sonic relink `build/play/relink-sonic-4171426.log`; A32-TARGETS report; `docs/waves/SAVE-HOME.md` |
| A8 | macOS: Sonic's second program (Shadow Generations, started by ExecuteProgram from the game select) dies at start: `[nxrt] FATAL: memory: the kernel region 0x7f00000000+0x10000000 is taken`, so the `shadow` route ends at the game select (12/29 steps, exit -1). Present before A32-TARGETS (same line in `20261211-sonic-leaks-after/run.log`) | seen (2 of 2 starts of program 1) | fixed, not verified by owner (SONIC-P1, merged `bd6e37e`). The row's premise was wrong: Shadow Generations is program 0 and program 1 is Sonic Generations; any start, of either program, died when libmalloc's random 24 GiB reservation (448..512 GiB, made before `main`, hidden from `vmmap`) covered the kernel region or the host-function window (39 of 400 probe processes; program 1 by hand 4 of 26). macOS now keeps both regions right under the heap block at 16 TiB: 0 of 56 starts dead, `shadow` 29/29 three times (ends in Sonic Generations' title, because its presses are early on this Mac), `shadow-mac` reaches Shadow's Story and the Space Colony ARK stage (lead read `-105132-shadowmac-3` and `-111014-shadow-fixed-3`). Windows/Linux literals unchanged, not built. NSMBU regression run owed (the host-function base moved) | lead's acceptance runs `build/play/20261211-082227-shadow`, `-082608-shadow`; `docs/waves/SONIC-P1.md` |
| A9 | macOS: Shadow Generations' stage: `texture ID 356: target 1 bound where the shader samples target 2` (2-3 a run, stand-ins), stutter in the first seconds (5% low 8-10 FPS), 25-28 FPS in the stage, memory 3.6 -> 4.1 GB; the intro movie is black (`libvpx has no macOS build`, docs/46 F13); stage load time varies ~9 s so timed shots drift | seen (SONIC-P1's `shadow-mac` runs) | the movie: fixed, see A12; the rest open | `build/play/20261211-104538-shadowmac-2` … `-105727-shadowmac-4` |
| A12 | macOS: movies do not play (no codec libraries: stand-ins for libvpx, libopus, dav1d); Sonic Generations' title movie shows green for 82 s, Shadow Generations' intro black | owner (2026-12-11: fix the decoder; static archives beside the Windows ones) | fixed, not verified by owner (MAC-MOVIES, merged `7a1a6d1`): static arm64 archives `src/os/third_party/{opus,vpx,dav1d}/macos-arm64` (opus 1.5.2, libvpx v1.14.0 decoders, dav1d 1.5.1, minos 12.0), `scripts/build/macos-deps.sh codecs`, `third_party/MACOS-ARCHIVES.md`; both movies play (1122 of 1123 and 2900 of 2901 pictures, 30 FPS, the NV12 buffers equal ffmpeg's decode of the dumped packets, 25/25 and 36/36); dav1d's EAGAIN per platform. A decoder whose codec cannot open signals the client's error event: no green, but Sonic Generations' title then waits on its white backdrop for a button. Unproven: sound by ear and sync; the error event on an H.264 title (shared code, Windows/Linux too); H.264/AAC on macOS (VideoToolbox not wired); opus and dav1d in a game; a macOS 12 machine; archives rebuilt on another Xcode. Open: timed routes start late in about 1 run of 6 (program 0's title late, cause not diagnosed) | `docs/waves/MAC-MOVIES.md`; `build/play/20261211-153859-final-shadowmovie-1`, `-161609-final-sonic-3`, `-160351-final-sonic-nocodec` (lead read the three sheets) |
| A13 | CI red on `macos` since the macOS port waves merged (last green `d0849db`, 2026-12-09): the workspace did not compile for Linux or Windows | seen (owner asked 2026-12-11) | fixed (CI-GREEN, merged `859b8c4`): `CI` run 48878873470 on `macos` green on msvc, x86-64 Linux, arm64 Linux; no test failed once it compiled. No macOS job exists in CI (F19); the lead checks CI after every push | `docs/waves/CI-GREEN.md` |
| A11 | macOS: a Frame Rate menu in the menu bar as nxnative has (Native / 30 / 60, 120 where the profile allows), shown for every game, applied while the game runs | owner (asked 2026-12-11) | fixed, not verified by owner (FPS-MENU, merged `856ea12`): on NSMBU `30 fps` shows 28 a second of 56 presents with the course timer at the baseline's values, Native and 60 return to full rate, every switch at the next present with no stall; rows clicked through AppKit by the control command `menu click`. Not seen by anyone (the agent's session cannot capture the screen); no title with a rate mechanism run (the limiter restore is unit-tested only); the `120 fps` row may show 60 (display paces 1/60 s slots) on the six `fps_max 120` titles, none run; the `.ini`'s own `fps_limit=30` still uses the spacing rule that showed 19.9 a second; Windows/Linux not compiled | `docs/waves/FPS-MENU.md`, `build/play/20261211-114413-menu1`, `-114805-fps3`, `-menu-hand` |
| A10 | macOS: the module window stays at `0x70_0000_0000`, inside the allocator's 448..512 GiB window (lowest measured start `0x71_8200_0000`, one macOS version); `capture.rs` `GUEST_HI` and `gamefix/mkw.rs` `host_region` still assume the old layout below the kernel region | suspected (SONIC-P1) | open, waits | `docs/waves/SONIC-P1.md` |
| A7 | A32 backed map: `BUF32` in `pool.rs` is keyed by the object's address, the shape the texture tables had; a game that moves an `NVNbuffer` would miss | suspected (A32-TARGETS) | open, waits: no buffer miss logged | A32-TARGETS |
| O1 | OoT frame rate to 59 | owner (goal) | open, standing at target: standing 59.3 / 54.0 (`20261128-142346-fps3-v3`), walking 53.4 / 46.2 (`-143634-fps3-after-walk`), full route 51.3 / 36.9 (`-144039-fps3-route`); the 2,100-draw standing stretch of the route is translation-bound at 42-45. HOOKSHOT-EXEC group 1 (present thread, kept texture views): standing 59.0 / 54.0 (`20261128-190807-hx-v1-saved`); walk not moved (busy machine; the walk's replay thread is held by the pool sync, `begin_submit_ex` 5.7-8 ms a frame). Group 3 (WB-CHUNKS): pool sync 5.69 -> 4.72 ms standing, but standing 57.9 / 49.3 (`20261128-203527-hx-wbc2-saved`, another session's emulator on 3-4 cores) and walk 48.1 / 36.4 (`-203129-hx-wbc2-walk`, rustc up to 13 cores): FPS not shown to move, lead's quiet-machine run owed. Not verified by owner | OOT-FPS..OOT-WAIT, OOT-FPS3 (`NXGFX_HOT_COPY`), HOOKSHOT-EXEC g1 merged |
| S6 | `NXGFX_HOT_COPY` applies to every title (only OoT run); some 1-4 MB pools refuse the import (`VK_ERROR_OUT_OF_DEVICE_MEMORY`, stay staged) | suspected | parked: one MKW / MK8D run would show it | OOT-FPS3 |
| O2 | OoT washed-out colours | owner | fixed, not verified by owner (lead read the house/Link/forest sheets) | OOT-FIX |
| O3 | OoT fine grid on screen | owner (told the OOT-HOST agent) | **verified by owner 2026-11-28: grid gone in the default window (15:17 build).** The present resampled 2560x1440 into the default 2637x1483 window (1.03x), a 34.7 px beat lattice (owner's capture: 212x/141x the spectrum median); now 1:1 within 1/8 above a whole multiple, and the default window fits the picture. After: 8.0x/6.6x (`20261128-140943-grid-after`, `docs/images/oot-grid/`). Owner checks a default window: the ~35 px grid gone | OOT-GRID merged |
| O10 | OoT 1-px alternating pattern inside hair and lit grass | seen (owner's capture; in the game's own frame, fullres read-backs) | open, located: the checker is in the game's scene before its NDSR upscaling chain (4 compute programs, spatial, no previous frame), which makes it 2.2-2.5x stronger; static across frames. The game does not jitter its camera (constant bank compared byte for byte; Hookshot agrees), so nothing of ours drops a jitter. Left: whether NDSR's amplification is the console's or our approximate per-lane HMMA (GPU-side Orin compare on the NDSR forms), parked | OOT-GRID, HOOKSHOT-EXEC §6 |
| O11 | Fine weave at window scales 1.13-1.4x (bilinear upscale after CAS) | suspected (simulated on the real house frame: 4-9 px, 76-104x; Lanczos-3 cuts it to 18-34x) | parked: not the default window nor 4K fullscreen (1.5x clean) | OOT-GRID |
| H1 | Harness `shot window` was a fullres read-back in every run (graphics' `shot` replaced front's) | seen | fixed (`207a7e0`, test `shot_is_the_window_capture_after_graphics_registers`); window shots are real from OOT-GRID on | OOT-GRID |
| O4 | OoT white house floor/shelves/props for one frame (Fault A; also a displaced-props form) | seen (fault captures) | fixed, not verified by owner: a pass's target set up and viewed under two lock holds, another lane's takeover between them left the attachment out for a frame; one hold now (`NXGFX_ATTACH_ONE_LOCK`). 0 flashes (`20261128-130722-fix2-saved-faults`, `-131123-fix2-house-faults`) against 5 base (`-101823-base-faults`) and 10-33 before; old path's 7 flashes each one present after a logged lost attachment (`-130249-oldattach-faults`). Displaced-props form not caught either way | OOT-FLASH2 merged |
| O5 | OoT pure black/red frames at scene changes (Fault B) | seen | fixed, not verified by owner (no burst in 5 runs, 2026-11-26) | OOT-FLASH |
| O6 | OoT missing pots/herbs/vines in the house (culling on zero light data) | seen | fixed, not verified by owner | OOT-FIX |
| O7 | OoT white/black forest (NaN, E5B9G9R9 storage) | seen | fixed, not verified by owner | OOT-NAN, OOT-RGB9E5 |
| O8 | OoT device loss loading a save | seen (lead, making the house save) | fixed: 5 loads clean in harness runs; not verified by owner | OOT-LOAD |
| O9 | OoT peak memory 28-30 GB (the machine has ~128 GB; "of 32" here was wrong, corrected 2026-11-30) | seen (run numbers) | **fixed, not verified by owner (MEM3 merged):** peak 29.5 -> 25.0-25.6 GB, steady 26.4 -> 23.0-23.6 GB (`20261129-053238-m3-v2-oot`, `-070206-m3-final2-oot`, 6/6 on route, sheets right). Causes: pooled submissions kept their own staging (3.8 GB at the house burst), scratch (1.15 GB) and descriptor chunks (1.5 GB); 256 MB device blocks left 2.1 GB empty; up to 204 snapshot buffers (2 GB) kept after a burst. Device memory is charged to private bytes for every memory type on this driver (probe), so only holding less helps. Left: the driver's ~3 GB pipeline heap (~0.4 MB a pipeline), 1-2 GB of covered render targets on the walk, 2.2 GB of mirror pools. Lead's quiet check: MEM3's 64 MB device blocks slowed the post-load texture burst (`20261129-074247-oot-saved` 47.2 / 13.9, 12-15 s at 18-30 FPS after the house load); default back to 256 MB: `-075231-oot-saved` 59.3 / 54.5, steady 22.7 GB, peak 25.3 GB, so the saving stays. **MEM4 merged** (kid-with-sword-remake / nxnative: only addressed pools get a raw pool table buffer): steady 21.4-21.5 GB, peak 24.9 GB, 58.9 / 54.0 (`20261129-150956-m4-v1-saved` vs base `-150351-m4-base2-saved` 59.1 / 54.5). Left: the house burst's ~6,200 textures and the walk's covered render targets need a pool-read bitmap that never shows a stand-in (own design item); the driver's ~3 GB pipeline heap. **MEM5 measured** (`NXGFX_POOL_READS`, diagnostic, merged off): the house reads ~110 of ~6,200 pool textures (~0.5 of 5.0 GB), the walk ~700 of ~6,630 (~2.4 of 6.5 GB), so 3.5-4.5 GB are made but unread; new IDs keep arriving on the walk (130-300 per 10 s), each known only after the frame that read it. Owner accepted a one-frame placeholder on re-reads; **MEM6 merged, off** (`NXGFX_POOL_RELEASE=1`): cheap marks cost +0.49 ms GPU (standing 56.3-58.1 / 47.0-50.3); with the release, 12 one-frame re-read placeholders and -1.1 GB steady on the full route (`20261129-172650-m6-release4-oot`), but 2.3 GB of the 2.7 GB released stays as slack in 256 MB blocks and the walk fell to 33.1 / 9.0 FPS (865 textures remade inside their frames). Not enabled; would need releasable images out of shared blocks and remakes ahead of the frame. **MEM7 merged, still off:** releasable images in arenas that go back to the driver (block slack 3.0 -> 0.3 GB), marks claim by compare-exchange and append to a ring (the walk's 0.4-0.8 s frames were per-ID bus reads); with `NXGFX_POOL_RELEASE=1` steady **18.8 GB** (23.6 baseline) and walk 54.2 / 47.0 (`20261129-195855-m7-cas3-warm`), but that run's standing stalled at 1-2 FPS for 140 s (unexplained; another project's cargo test ran throughout). Quiet check (`20261129-203654-m7-quiet-saved2`): standing 57.1 / 50.0 (bar 59.1 / 54.5) and the 0.5 s-frame stall reproduces with the release on, on a quiet machine; cause unproven (possibly the driver paging video memory). **Release stays off; delivered result is MEM3 + MEM4 (steady 21.5 GB, peak 24.9 GB).** Library OoT and MKW relinked from `5abd18e` (release off). Prewarm off: no saving at the house, standing 5% low 54.0 -> 20.9: not taken. Render-target release by "no slot names it": frees nothing (every covered target is still named). Earlier: HOOKSHOT-EXEC: census (`NXGFX_MEM_CENSUS`) accounts 26.9 of 27.0 GB: guest 5.5, our host-visible blocks 1.0, process heap 1.8, device-local GPU memory (charged to private bytes on this driver) ~12.9, ~5.7 driver-owned. Pipeline-cache save now mapped, no save spike. Peak 29.4 GB when ~6,200 house textures are made in one frame. Texture eviction not safe (shaders index the whole pool). Possible next: per-frame texture budget for that burst | HOOKSHOT-EXEC §7 |
| M1 | MKW frame rate to 60 | owner (goal) | open: ~53-58, one-frame hitches. HOOKSHOT-EXEC g2: the hitches are bursts of 30-72 streamed ASTC textures made in one frame (3-35 ms), not render-target churn; the pack now reads without its lock (0.75 -> 0.40 ms a new texture, same course), hitches remain (`20261128-191923-hx-mkw-base` 52.7 / 35.9, 185 frames over 25 ms; `-195501-hx-mkw-v2b` 51.4 / 37.0 on a busier machine). Group 3 (WB-CHUNKS): pool sync 3.14 -> 2.57 ms, **58.5 / 51.3** on the baseline's course (`-204219-hx-mkw-wbc`, part load and variance). Group 4 (decode-ahead at registration, `NXGFX_TEX_AHEAD`): **58.8 / 53.0**, frames over 25 ms 185 -> 117 of ~4,400, 0.20 ms a new texture, 0 stale results (`-205717-hx-mkw-ahead`). Left: ~40 % of the slow frames still upload-led (race-time registrations behind load-screen ones); the main thread's ~5.5 ms a frame fence wait. Not verified by owner. **MKW-3 (2026-12-01, worktree `RecompLauncherEngine-MKW-3`, branch `MKW-3`, not merged; offline only):** in `-205717-hx-mkw-ahead` (250-325 s), 43 of 117 frames over 25 ms come with uploads or new images, and 67 have no cause in any CSV column. **65 of those 67 are exactly 64 presents apart, and all 69 cycles in that window have a slow frame there** (about 31 ms against about 17). The cycle follows a count, not time; it starts with a scene and keeps its phase. These are ruled out: `remade::KEEP` (60), the swapchain's acquire ring (3 images, 5 semaphores), the upscaler and `lost_ring.rs`. Per-frame wait columns (`NXRS_FRAME_WAITS`) and texture counters (`NXGFX_TEX_AHEAD_LOG`), both off by default, are committed. **The next run needs ISOLATE first (no baseline was run: the game can write to an XInput pad)**, then one MKW relink from `MKW-3` | HOOKSHOT-EXEC g2-g4 merged; MKW-3 in progress |
| M8 | MKW: some foliage not drawn at all since the pop-in fix | owner (2026-11-28, on the main build relinked 14:24) | open, needs the owner's spot: MKW-FOLIAGE found no defect. The new base-instance rule draws every culled slot (0 uncovered; the old rule left 47% undrawn), and the old rule drew shrub meshes at grass-tuft (13%) and other kinds' (47%) places, so the "missing" bushes were mostly phantom; the first-store split adds objects (split off loses 47 slots). Matched picture `docs/images/mkw-foliage/matched-before-after.png`. Next: the owner's course and spot (or screenshot), held with `mkw-still` | MKW-FOLIAGE merged |
| NS1 | NSMBU portable engine on the A14 iPad is under speed in Acorn Plains-1: frame rate and audio (target 60 FPS, 200 blocks/s) | seen (NSMBU-RT-COURSE) | open (frame rate, needs an owner decision: the interpreter is not expected to reach 60 by tuning; the CPU main thread needs about twice the speed): after NSMBU-SPEED2 Handheld 31.40 / 30.91 FPS, Docked 25.33 / 25.66, audio 198.6-200 blocks/s (one bad Docked run of the dropped inlined build: 23.6 FPS, 47.6% slowed, cause unknown; about 2 FPS spread). After NSMBU-SPEED Handheld 28.65 FPS / 199.99 blocks/s, Docked 23.51 FPS / 199.29, 0 underruns (`build/play/nsmbu-speed/`; 10.7% of Docked audio frames still slowed; interpreter dispatch about half of the busy threads, memory permission checks 12-20%). Before it: Handheld 22.93 FPS / 167.3 blocks/s, Docked 20.24 FPS / 147.5, 0 underruns (`seed-hh.9JiDdBJA`, `seed-docked.c2OE6hSG`; native NSMBU and Odyssey processes were resident for the Docked run). Route, UUID log and save restore/Continue/movement merged; no speed fix yet. Empty-save `device_menu` five landmarks and USB not done | NSMBU-RT-COURSE merged, work continues |
| SMO1 | Super Mario Odyssey native A64 on the A14 iPad stopped in the opening (GPU out of address space; no H.264 decoder on Apple) | seen (IOS-A64-CONFIRM) | fixed, not verified by owner: opening plays, a gameplay save cold-restores and Mario walks and jumps (`device-phase/run8`). Needs the Extended Virtual Addressing capability on the app id | IOS-A64-CONFIRM merged |
| SMO2 | Odyssey speed: about 34 FPS in Cap Kingdom (frame median/p95 29.1/32.5 ms, target 16.7), first-use pipeline stalls of 20.7 s and 6.6 s | seen (IOS-A64-CONFIRM run8, run3) | stalls on later launches down from ~23 s to ~5 s by prewarming before the first frame (ODYSSEY-SPEED; starts ~9.5 s later; first launch unchanged; prewarm beside drawing lost the device 3 of 10, none in 16 before it). Frame rate unchanged ~33 FPS docked, GPU alone ~18 ms (handheld 29.2 ms median). NSMBU checked (NSMBU-PREWARM-CHECK: six launches, no loss, no change): portable titles in the mobile app have no pipeline cache (switched off on purpose), so they never prewarm and keep 6-7 s of long frames a run; how much of that is pipeline creation is not measured. Mac builds not run with the prewarm. Also unchecked: audio by ear, AAC movie audio (no Apple decoder), play past the first scenes, flat cloud sheets | - |
| SXSG1 | Sonic "Return to Game Select" closed the app (open users not carried across ExecuteProgram) | seen (SXSG-W3-VERIFY) | fixed, not verified by owner: round trip to Shadow in one process chain on a relinked clone; the installed app is not rebuilt | SXSG-W3-VERIFY merged |
| SXSG2 | Skinned characters not drawn (Shadow in ARK, Sonic in White Space); blocks playable Shadow and the Shadow save | seen; predates the 2026-12-13 merge | fixed, not verified by owner (SXSG-VIS: the unused-attribute buffer sat on MoltenVK's descriptor argument buffer). Both visible on Mac; iOS and Windows not run; `checkpoints.json` references for sonic-mac/shadow-mac still show the fault (runs read off route). Open: no Shadow progress save (prologue needs a person with a controller); black triangles on White Space palms and flowers (new, seen). Earlier: located to the vertex shader transform | SXSG-VIS |
| SXSG3 | Shadow route audio underruns: 10 before the merge, 16 / 48 / 45 after, two of them with other builds running | seen | open: needs a quiet-machine run | - |
| S7 | `drawIndirectFirstInstance` not enabled in `device.rs`, but MKW's indirect records carry a non-zero first instance (NVIDIA honours it; another driver could bring the pop-in back) | suspected (MKW-FOLIAGE) | parked | MKW-FOLIAGE |
| S8 | Two 6-index quad kinds (`a4fbd548`/`fb5fe770` built by `0823b08c`; `1a4feb8f`/`f71e1bf3`, dispatch always `[2 2 0]`) never get an instance, and the shrub kind's LOD1-3 never do, before and after MKW-FLICK | seen (indirect logs) | parked: may be decals, not foliage | MKW-FOLIAGE |
| M2 | MKW pop-in during races | owner | **verified by owner 2026-11-28: no pop-ins, FPS steady** (but see M8). MKW's scenery vertex shaders read the base instance from c0 0x644, which NVN's indirect draws fill and nxrs left 0, so each frame drew whichever kinds the GPU culling put first; shaders now read Vulkan's `BaseInstance` (`spvfix::draw_params`, `NXGFX_DRAW_PARAMS`). Span flicker 13/6 in 107 presents (`20261128-122819-fl-base-span1`) -> 0/1 in 94 and 1/0 in 92 (`-134257-fl-fix2-span1`, `-135030-fl-fix2-span2`); span runs play at 5-8 FPS, not measured at speed | MKW-TEXLIFE, MKW-FLICK merged |
| S5 | `spvfix::draw_params` rewrites every Switch 2 title's vertex shaders that read c0 0x644 | suspected (regression risk; only MKW run) | parked: a run of another title would show it | MKW-FLICK |
| M3 | MKW missing textures, broken character screen | owner | fixed again, not verified by owner: MKW-RENDER fixed it only on the Grand Prix 50cc path (owner, 2026-11-30: "the fixes are only applied in the tests happy path"); off the path a texture released and then evicted left its slot a placeholder that bound the zero stand-in before any remake, so the character/kart grids and pause plates went blank on screens shown again (23-101 stand-ins a run). MKW-CHECK makes them again on a bound use: 0 stand-ins in VS, Knockout, menus and Free Roam (`20261130-161405-fix-mkw-vs` sheet 2: full portrait and kart grids). Library relinked 16:12 | MKW-RENDER, MKW-CHECK merged |
| M9 | MKW Free Roam: the ground nearest the kart turns flat olive/yellow for seconds (no dune ripples) while farther sand is textured | seen (MKW-CHECK `hand1` 72-75, `base-mkw-roam` 13, 42-48) | open, diagnosed in part (MKW-2): flat ground is a terrain cell with only its 1024-texel `.min` baked texture; the game keeps full textures for the inner 2x2 cells of a 4x4 window, and once it moves the window the engine follows in 0.4-0.5 s. What the game's move waits for is not found. The blit candidate is fixed (ASTC -> BC7 copies under 256 texels now land) but no picture changed | MKW-2 |
| M10 | MKW Battle: 18.5 FPS with 2-15 s freezes, several from 4-5 s first-use pipeline lookups; Free Roam ~42-52 FPS, Knockout race 41.6 | seen (MKW-CHECK, machine loaded) | fixed in MKW-2, not yet measured on a quiet machine: Battle 41.7/23.9 -> 57.4/48.2 with the longest frame 0.49 s; Free Roam held view 49.9/33.0 -> 59.5/58.0, passes a frame 770 -> 223 (every indirect draw had ended its pass; cache saves froze first-use pipelines; screenshots held the frame 100 ms). Owed: Grand Prix and Knockout FPS after the wave (the regression run went off route on a saturated machine), and the lead's quiet-machine numbers | MKW-2 |
| M4 | MKW near-black roadside shrubs/cacti | seen | fixed, not verified by owner (lead compared `63-pop` before/after) | MKW-SHRUB2 |
| M5 | MKW FSWZADD codes 1/2 swapped (37 programs) | suspected (audit; mkw-recomp `1bd32ff`) | fixed in source, not verified: wrong only for mask `0xeb` (17 particle programs, sign cancels in `\|ddx\|+\|ddy\|`, no visible change expected); translator tool not rebuilt yet (waits for no wave on a title); upstream's fix negates `0x66`/`0x5a` | SM86-FIX merged |
| M7 | CI/release pin the shader translator at nxnative `e4b0d9b`; the installed tool every game here uses (`build\tools\dmsh_xlate\dmsh_xlate.exe`, 2026-11-21, chain `bin 7a28092f4702c5b0`) and the build scripts' default are `7ebb76ed`. Output check: installed vs a fresh `7ebb76ed` build 0 of 11,609 MKW modules differ, an `e4b0d9b` build 10,343 differ. `dmsh_xlate_src\NXNATIVE_COMMIT` (says `e4b0d9b`, 2026-11-19) is stale, and `--source-sha` hashes `Program.cs` only, the same on both | seen (SM86-FIX; lead checked dates and manifest) | **closed 2026-11-29 for CI/release:** main CI run `46274266719` built dmsh_xlate at `7ebb76ed` on x86-64 and arm64 Linux, and release `build-20261129-c7d92cb` published (PR #7). Earlier: ci.yml/release.yml moved to `7ebb76ed` by the 3DS session (`cdae3d2`). Not yet shown: CI's translator steps run on a push to `main` only (`ci.yml` `if: env.ON_MAIN`), so a feature-branch run never builds it; the next merge to `main` shows it. The stale local `NXNATIVE_COMMIT` label (build/, not in git) is still to fix when the tool is rebuilt for M5 | SM86-FIX |
| C1 | CI red on the last two `gameplay-harness` pushes: `card3ds::tests::the_seeddb_follows_the_data_folder` expected a backslash path, so it fails on Linux (`D:\somewhere\data/keys/seeddb.bin`); the product code is right | seen (CI run `46190039359`) | **closed 2026-11-28:** the expected path is built with `join`; CI run `46199685906` green on Linux and msvc | 3DS-CIAFIX's test, `5bb5c80` |
| H2 | `sleep_thread_beats_the_host_timer` is `#[ignore]` (flaky on the CI Windows runner), so no default run checks that guest sleeps beat the host timer; the never-early half still runs | seen (CI) | parked: run by hand on an idle machine (`--ignored`) when sleep code changes | OOT-WAIT |
| H4 | **Scripted runs can touch the owner's controllers.** From reading the code (MKW-3, 2026-12-01): the engine sends a zero rumble through `XInputSetState` to every open XInput pad at exit and on disconnect, whatever the focus or settings, and that also stops another program's rumble on that pad. It picks up any XInput pad, with no switch to turn XInput off. Listing HID devices opens each one. The focus flag starts as true, so real input can reach the game before the first focus check. `NXRS_NO_SONY_HID`, `NXRS_NO_NINTENDO_HID` and `NXRS_SWITCH2=0` only cover part of it | seen (lead, MKW-3) | open: ISOLATE (worktree `RecompLauncherEngine-ISOLATE`): one switch that turns off every controller path in scripted runs, with tests for each of the 10 places | ISOLATE |
| H5 | **`scripts/play.py` force-kills the game at the end of every run,** including one that someone may be using (`start()`'s `finally`, lines 318-330 at `944c55c`: `quit`, up to 10 s, then `kill()` with `taskkill /PID <pid> /T /F`, line 73). This happens after completion, a timeout, a hang, Ctrl+C or an error | seen (MKW-3) | open: ISOLATE. Send `quit` only if the run wasn't used, never kill, and set the input switch by default | ISOLATE |
| H3 | `docs/env_switches.tsv`: 17 older rows have missing or extra tabs | seen (lead, merging) | open, docs only | - |
| M6 | MKW peak memory 17.7 -> 18.5 GB after MKW-SHRUB2 | seen (run numbers) | **fixed, not verified by owner (MEM3):** the growth was allocator slack (125 MB less allocated, 448 MB more held in 256 MB blocks); with MEM3 peak 18.8 -> 17.2-17.3 GB (`20261129-070208-m3-final2-mkwstill`, `-055118-m3-v3-mkwstill-alone`). 5% low 43-49 vs base 53.0 on a shared machine: lead's quiet check owed | MEM3 |
| S1 | `commit_rw` vs lazy write-back stale read | suspected (audit) | parked: untested work was on branch `commitrw` `200175e`, deleted with the dead branches 2026-11-28 (reflog only); start again from `docs/waves/MKW-AUDIT.md` if taken up | COMMIT-RW stopped by owner |
| S2 | Shadow sampler on colour texture, exit before barrier, NaN saturation, point size | suspected (audit) | parked | MKW-AUDIT |
| S3 | GPU reset with `NXGFX_UPLOAD_UNLOCKED=1` (off by default) | seen once (MKW-SPIKE) | parked | - |
| S4 | MKW-SHRUB2 on other sparse titles (Shadow, Sonic) | suspected (regression risk) | parked: no run | - |
| L1 | Launcher dialogs (footer buttons, icons, titles) | owner | fixed, not verified by owner | DIALOGS |
| N1 | New Super Mario Bros. U Deluxe ([0100EA80032EA800][v131072][US]) builds wrong: only the main and sdk modules, 631 functions from 1 seed, 2.3 M traps, 0 relocations; its web build dies at 0.7 s ("the modules do not define _init_libc0"). Points at the package reader or the dump, not the web port | seen (WEB-W10d's build; handed over by the 3DS/web session 2026-11-28, was web row W11) | **fixed, playable; not verified by owner.** NSMBU Deluxe plays into Acorn Plains-1 with sound at **59.7 FPS** (5% low 58.0), 5/5 on route, no red lines (`20261129-042121-nsmbu`, sheets read by lead: title, file select, opening, map, 1-1 with Mario walking, jumping, coins, Koopa). Title banding is the game's own art (pass dump). Next: the owner plays it (library relinked from main 2026-11-29 04:3x). 64-bit regression after W9 (audren shared): `20261129-043353-oot-saved` 58.9 / 53.0, 5/5 on route, same two red lines, OoT audio 210 s of 237 s not silent (-31 to -34 dBFS). History below. Cause: the owner's dump (base v0 + update 1.0.2) is a 32-bit (AArch32) program (NPDM `0x04`; 1.0.2's ExeFS has the base's main, build id `aee6dccc`), so the owner chose to build AArch32 support. Plan: `docs/waves/AARCH32-PLAN.md` (nxnative issue #583's MIT patches, Dynarmic-based, taken as design and ABI tables). **W9 merged:** Switch32 jump tables through a shifted index (a 334-case switch stopped the opening at 141 s), 32-bit stack and heap write-watched (map 23-40 FPS -> 60, pool pass 37 -> 0.13 ms), audren reads the 32-bit SDK 4 command list (sound measured: RMS -26 to -33 dBFS, pitched). **W1 merged** (Elf32 load + Switch32 discovery): NSMBU relocations 131,098 / 32,621 and symbols 581 / 20,488 match the census, 49,296 / 33,986 functions (93.1% / 96.4% of text), `nn::init::Start` and `nninitStartup` found; the low 4 GiB reserves on Windows (identity mapping, no offset); 3DS generated C identical on Sonic and Moon (opt-in check `real_3ds_generated_c_matches_the_library`). **W2 merged** (ARMv7/v8 A32 + VFPv3/v4/FP-ARMv8 lowering under Switch32, `switch32.h` with the Horizon SVC hook): NSMBU INTERPRET outside NEON 50,892 -> 0 (NEON 21,136 left for W4); 128 k MOVW sites had been silently lowered as MRS; opt-in Dynarmic oracle `nx-oracle32` 400,000 states, 0 mismatches (found 2 FP bugs, fixed); 3DS identical. **W5 merged** (A32 host in nxrt, 32-bit SVC table, `nxrs-build a32-build`, `nxos-boot32`): NSMBU runs translated code headless through `nn::init::Start` to `nninitStartup` and SetHeapSize (0x7fe00000), then stops at the first NEON site (`__nnmusl_MutexInit`, `vmov.i32`); the ARM test program passes 33/33 over 22 SVCs. **W4 merged** (NEON + crypto): NSMBU INTERPRET 0 in total (NEON 21,136 -> 0), oracle 599,916 states 0 mismatches, 3DS identical. **W7 adapters merged** (AAPCS32 adapters, 725 takeovers reachable from 32-bit, UNIMPL 0, fixture 38/38); **W7 boot merged:** NSMBU headless reaches `nnMain`, MountRom (2,090 files), vi display and layer, the vsync SystemEvent (host-to-guest call proven), and stops by design at `nvnBootstrapLoader`; UNIMPL empty. Integer-division helpers run on the host (the SDK's `__udivsi3` jumps into its own body by computed offset, which translator3ds discovery misses: other such jumps would stop the same way). RomFS reads, save mount and hid come after NVN in NSMBU's order: **W8 merged: first frame.** NSMBU Deluxe builds through the normal CLI into its library folder and runs in `play.py nsmbu`: title screen, file select, "Is this OK?", the castle opening and the plain (`20261129-033632-nsmbu`, sheet read by lead); 59.9 FPS on title/attract, 53.9 / 46.6 over the opening. Open: silent audio (32-bit audren command-list layout not read, one red line), colour banding on the title background (not investigated), `svc 0x5F` NotImplemented as on 64-bit. 64-bit regression after W8 (OoT relinked from main): `20261129-034413-oot-saved` 58.2 / 54.0, 5/5 on route, the same two red lines and 8 no-target captures as before W8 (NSMBU running on GPU 0 meanwhile). W9 (first gameplay, sound, banding) running. 64-bit regression after A32 W1-W7 (OoT relinked from main 2026-11-29 02:15): `20261129-021542-oot-saved` 58.9 / 53.1, 5/5 on route, pictures right, 8 fault captures (the known no-target pair), no device loss. 64-bit regression run owed (shared kernel/mem/hle changes are additive). MK8D's 1.0 program is 32-bit too; every other library title is 64-bit. nxrs translates AArch64 only, so the Elf32 MOD0 was misread (0 relocations, no `_init_libc0`). Fixed: `nxrs-build` now refuses a 32-bit program with a clear message; BKTR accepts the update's size-0 table (`Added: 1.0.2`). Playing it needs an AArch32 path (A32/Thumb-2 front end, NEON, Elf32 relocations, 32-bit SVC ABI and IPC); owner's call. Sized (`docs/waves/AARCH32-SIZE.md`): NSMBU is ARM state only, no Thumb; 87% of reachable instructions are ARMv4-v6 integer and 6.5% VFPv2, which translator3ds already lowers. Instruction side ~3-4 waves (ARMv7 integer, acquire/release, VFPv3 D16-D31, FP-ARMv8, NEON 0.6%); Switch side ~7-12 waves (Elf32 loader, low-4 GiB space, 32-bit SVC map, recomp.h host in nxrt, 32-bit argument reading for 523 SDK overrides and NVN). Total 10-16 waves, ~2-3 weeks calendar; share translator3ds behind an ARMv8 flag with a 3DS byte-identical test (coordinate with the 3DS session) | NSMBU merged, `docs/waves/NSMBU.md` |
| L3 | Launcher refused a build right after a fresh engine build: "nxrs-build.exe answers launcher contract 0; this launcher needs 2"; `nxrs-build contract` answered 2 when run by hand and the retry built (2026-11-29 08:0x, MKW relink after `build.ps1`). The version probe likely timed out while the new 42 MB exe was first scanned | seen (lead) | open, re-scoped (owner, 2026-11-30): the launcher and engine ship together in `dist\nxrs` and the contract has never changed, so the version gate itself goes (inherited from the separate-repo design in LAUNCHER_CONTRACT.md, not owner-requested); ready to build = nxrs-build found. Same wave adds a Settings > Engine psxrs-build selector (owner). **Fixed, not verified by owner (LAUNCH-ENGINES merged `b9c5bea`):** the gate and its probe are gone (a fake engine that never answers `contract` builds; a missing nxrs-build still blocks); psxrs-build row with found/runs status; PS4/PS5 sources import, build and play through it (Burst Re:Newal in a scratch library); Web refused for them with its reason. Not captured: build progress and the disabled Web button in the launcher window (disconnected session) | LAUNCH-ENGINES |
| L2 | Launcher doesn't offer an update sitting beside the source file (NSMBU's 1.0.2 was in the same folder) | seen (NSMBU wave) | open, owner's call: new behaviour (PLAN.md U-01..U-06 only take updates the user installs) | NSMBU |

## Web and 3DS issue list (2026-11-28): the 3DS/web lead's list, same rules as the Switch list above

Sources: **owner**, **seen** (a run or picture showed it), **suspected** (code reading only). Closed only when the
symptom is shown gone the way it was reported; until then "fixed, not verified". Wave rows below and the wave docs
hold the detail.

### Web (Switch games in the browser, docs/35)

| # | Issue | Source | Status | Wave / evidence |
|---|---|---|---|---|
| W1 | MK8D: A on Single Player does nothing | seen (W10c) | fixed, not verified by owner: not input, the title's background H.264 movie never decoded; Single Player, kart select and the race follow (`build/WEB/W10d/mk8d/run5`) | WEB-W10d merged |
| W2 | MK8D movies (H.264) don't play on the web | seen | fixed, not verified by owner: WebCodecs `VideoDecoder` in `media-worker.js`, 318/319 and 127/128 units out as pictures; AAC still refused (MK8D's movies carry none) | WEB-W10d merged |
| W3 | MK8D race frozen on its loading screen | seen | fixed: storage buffers at offsets not a multiple of 256 bound from the rounded offset; the race runs (W10d run5, W10e run5) | WEB-W10d merged |
| W4 | MK8D WebGPU errors from 229 s (comparison sampler), frames lost | seen | fixed: sampler twins; 0 errors after the shadow binding at 212 s (W10e run1) and to 300 s (run5) | WEB-W10e merged |
| W5 | MK8D shadow lookups on a non-compare sampler read as lit (`compare always` twin), the hardware returns the texel | suspected (W10e) | open: no picture compared | WEB-W10e |
| W6 | MK8D race FPS to 60 | owner (goal) | open: 36.8 race mean (W10f run2; W10e 34.9; was 10.4–13.6), native 59.9. Timeline: one serial chain per frame (game waits ~35 ms on that frame's fence; native 0.01 ms); translation now parallel (~5 → 1.9 ms per submission). W10g: lanes compare a page's first use without the lock (lock wait 23 → 2–3.5 ms a frame); per-pool timers skipped on the web (a WB-CHUNKS clock cost, ~0.75 ms a frame). **The final build (build6) has no valid FPS run**: run1 33.6 on a loaded machine, run2 lost its device at 77 s. Next hops: Chrome's GPU process 7–9.6 ms a frame (GPU 1 13% busy: Dawn command processing), the largest command buffer's translation ~4 ms. Owed: a quiet 300 s FPS run of build6 and a chain-trace run | next web wave |
| W18 | Chrome lost its WebGPU device in MK8D runs ("A valid external Instance reference no longer exists"): W10f run1 at 8.6 s (boot), W10g run2 at 77 s; no nvlddmkm/Display event either time (not a GPU reset) | seen (`build/WEB/W10g/mk8d/run2-device-lost-events.txt`) | open, not diagnosed | next web wave |
| W19 | `runtime` test binary hung 15 min in its `hostprof`/minidump tests in one full-suite run on a loaded machine; passed alone in 1.4 s | seen (once, W10g) | open | - |
| W7 | MK8D red lines: vertex stride 1/2, B5G6R5, occlusion queries, more than 8 vertex buffers, a uniform bank in no pool at boot | seen (logs) | open, no visible effect named | WEB-W10d/W10e |
| W8 | One texture as two colour targets: the higher slot's writes are lost | suspected | parked: nothing visible | WEB-W10d |
| W9 | 2D-array views of 3D textures fail to create | seen (log) | parked: harmless while only render targets | WEB-W10d |
| W10 | Storage aliasing in graphics stages unhandled (compute only) | suspected | parked | WEB-W10d |
| W11 | NSMBU Deluxe web build dies at 0.7 s (`the modules do not define _init_libc0`): only main/sdk modules, 631 functions, 0 relocations | seen (W10d) | handed to the Switch list 2026-11-28: the build is wrong before anything web-specific (package reader or dump); never built natively. Not a web-track item | Switch session |
| W12 | Anime Girls web FPS ~52 of 60 (game main thread ~3x slower as wasm) | seen (W8b–W8e) | fixed, not verified by owner: 59.2 FPS (56.3–60 per line) on the W8 route, alone, 0 errors (W10f anime run1, rebuilt through the CLI); the gain is W10e's mimalloc | WEB-W10e, WEB-W10f merged |
| W13 | Native/Web dialog says "runs in Chrome" | owner ("in chrome isn't important") | fixed, not verified by owner: "Web builds the browser version into its web folder"; the no-browser reason names Chromium-based browsers (the launcher opens only those); a UI test checks no label says Chrome | WEB-FIXES merged |
| W14 | The browser's data cache empties on every rebuild (data.json version churn) | seen | fixed, not shown on a real rebuild: the version hashed file mtimes (rewritten each build); now file contents. Test: same data gives the same version, a 1-byte change a new one. Each game's next web rebuild changes it once | WEB-FIXES merged |
| W17 | Graphics test `vk::counters::tests::idle_time_between_a_frames_submissions_is_left_out` failed once in a full run (expects idle in a 1 ms window after a 7 ms spin), passed 3/3 alone | seen (once, busy machine) | fixed: fake clock through `TEST_CLOCK`, exact assertions; 20/20 and a 320-copy load run clean | WEB-FIXES merged |
| W15 | Touch test `input::touch_tests::touch_press_latch_and_release` (os crate) failed once, passed 5/5 on rerun | seen (once) | fixed: the 60 ms latch read the real clock; time is now passed in; 20/20 and the load run clean | WEB-FIXES merged |
| W16 | Pad bridge: Bluetooth DualSense not supported (USB Sony only) | seen | open | not started |

### 3DS (docs/36, docs/37)

| # | Issue | Source | Status | Wave / evidence |
|---|---|---|---|---|
| D1 | Sonic: no picture at all (black frames) | seen (W4/W5) | fixed: logos, title, menu, Green Hill drawn (`build/play/20261128-143756-sonic3ds`) | W5b, W5c merged |
| D2 | Sonic: Green Hill's 3D stage black | seen (3DS-RUN) | fixed: a downscaling transfer wrote 4x its output over the stage textures; GS + fragment lighting built; stage drawn on the same route | 3DS-W5c merged |
| D3 | Sonic: sky black in Green Hill | seen (W5c sheets) | fixed: culling mapped as Azahar's flipped-viewport case (the sky dome and near ground were culled); lead read the same Green Hill shots with sky, clouds, sea, ground (`build/play/20261128-175630-sonic3ds`) | 3DS-W5d merged |
| D4 | Sonic FPS to 60 | owner (goal) | open: **55.6 / 43** on GPU 0 (`20261128-222553-final-route`, W5f; 28.0 on GPU 0 before it; a Moon game shared GPU 0). GX commands run on their own thread with interrupts at completion; every new pipeline builds on the worker. Next: the texture copy + downscale chain on the GPU (~9 of 11 transfers a frame still on the CPU, 55 MB/s read back) | next Sonic wave |
| D5 | Sonic: every guest thread waits after multi-second GPU stalls | seen (`20261128-140346`, `-140813`) | fixed: VBlanks filled the GSP interrupt queue and the P3D interrupt was dropped; frame-clock queue writes also raced the guest's LDREX/STREX. A forced-stall run (28 stalls of 2.5 s, `180144`) ran to the end; 2 regression tests | 3DS-W5d merged |
| D6 | Sonic: first-run pipeline stutter, 1.3–1.5 s for the 467-word skinning program | seen | fixed, verified warm only: small programs structured (50–120 ms cold); the four skinning programs build on a worker while their draws run through a CPU vertex stand-in (no draw waits, none skipped). A cold-cache run not shown | 3DS-W5d, 3DS-W5e merged |
| D7 | Sonic: Green Hill loading card washes to ~85% white | seen (W5b run41) | fixed, not verified: not reproduced since W5c; likely the transfer overrun of D2 | 3DS-W5c |
| D8 | Sonic: near ground looks thin in some shots | seen (W5c sheets) | fixed: the same culling fault as D3; the near grass draws (`175630`) | 3DS-W5d merged |
| D9 | Sonic library entry titled from the file ("Sonic Generations (USA) Decrypted"), no art | seen (launcher capture) | open: CIAFIX titles/art new entries; this one corrects on its next rebuild or re-add | 3DS-CIAFIX |
| D10 | Split top/bottom screens into separate windows (owner asked for a hotkey) | owner | native built, not verified by owner: F9 / Shift+F9 cycle stacked → side → top → bottom → split, F1 "Screens", ctl `layout`, launcher Properties "Screens" row (3DS only); split = owned bottom-screen window (touch, held keys across windows, own F11, placement kept, close re-merges). Lead read the split and side captures (`3DS-W6b` evidence). Not shown: two monitors (one here), Linux (not compiled), a real F9 keypress. Owner tries: F9 in Sonic 3DS. Web: W7b | 3DS-SPLIT, 3DS-W6b merged; W7b |
| D11 | 3DS exe creates an idle Switch Vulkan device on `NXGFX_GPU` | seen (3DS-RUN) | fixed: front3ds sets `nxfront::NO_SWITCH_GRAPHICS` (no Switch path sets it; Switch lib tests green) | 3DS-W5d merged |
| D12 | Moon: boot loops in a string formatter on an unmapped pointer (C-26) | seen (`build/play/20261128-163355-moon3ds`) | fixed: the Thumb interpreter swapped register fields in ALU and immediate load/store (putc stored at the character's value); 88/88 steps, 0 interpreted blocks, 0 guest faults (`20261128-184504-moon3ds`); golden tests | 3DS-MOON2 merged |
| D13 | Hinted function starts stay interpreted after a hints rebuild (C-21; Moon and Sonic) | seen | fixed: starts keep the Thumb bit; a hint inside a gap-scan junk function starts its own function | 3DS-MOON2 merged |
| D14 | A hints rebuild recompiles all units (Moon 337–441 s) (C-18) | seen | fixed: content-defined, self-contained code files; Moon's hints build compiles 3–6 of 475 units, ~30 s whole | 3DS-MOON2 merged |
| D15 | Moon: no picture | seen | fixed: textures were virtual addresses (GetProcessInfo 20 answered 0; kernel 2.44+ LINEAR window at `0x30000000`), plus cropping transfers' stride; lead read the sheet: language choice, "Selected language: English", "Your settings have been saved", the beach, at ~30.5 FPS (`20261128-201534-moon3ds`) | 3DS-MOON3 merged |
| D16 | LoadCRO on a real CRO unproven (Moon never reached one) | suspected | fixed: four real loads + one unload (AppDemo, SeqEditor, SequencePlayer, Object), every import resolved, compiled code running | 3DS-MOON3 merged |
| D26 | Moon: the opening jumps to address 0 from SeqEditor (`lr 0x6b2458`) about 68 s in (C-37); linking, relocations and uncompiled starts ruled out | seen | fixed: our CRO crop threw away the relocated .data tail the game copies through its buffer (129 slots, SequencePlayer's `table[0x5D]` first); now written back. 90/90 steps, no jump; lead read the sheet: name entry, Kukui, the 3D opening (Aether Paradise, the moonlit field, the house) (`20261128-212855-moon3ds`) | 3DS-MOON4 merged |
| D27 | 65 garbage addresses from the C-37 walk are now in Moon's `discovered.tsv`; whether the next build ignores them is unchecked | suspected | fixed: only starts inside the exe's code are recorded or kept on merge; Moon's file 1372 → 58 lines | 3DS-MOON4 merged |
| D28 | Interpreter ran ARM `blx rm` as a no-op (C-38; any interpreted `blx rm`, Sonic too) | seen (MOON4 differential) | fixed: decode corrected, test fails before | 3DS-MOON4 merged |
| D29 | Moon: each touch on the name keyboard types its letter three times (C-40) | seen | fixed: the HID PAD/touch section's reset ticks were rewritten every sample (hardware: only when the ring wraps), so the SDK re-read old samples; one letter per tap ("Sub") | 3DS-MOON5 merged |
| D30 | Moon: `nwm::UDS` (local wireless) not registered at ~309 s (C-41); the bad-word list archive `0x2345678A` not served (C-39, not blocking) | seen (gap lines) | fixed: `nwm::UDS` answers as a console with no peers (per Azahar; join/bind/data gap-refused); a missing system title answers FS NotFound. Also C-44: TLS slots were never reused, so retried threads past slot 511 faulted; slots now reused | 3DS-MOON5 merged |
| D31 | Moon: one figure drawn as a flat gray silhouette in the opening (C-42, one shot at 220 s) | seen (lead saw it in the sheet) | open: the evidence run `20261128-212855-moon3ds` was lost with the MOON4 worktree (lead did not copy it out). W5f's hypothesis: a skinned figure drawn through the CPU-vertex stand-in while its pipeline builds; W5f puts every new pipeline on the worker, so stand-in draws are now more common. Needs a `moon3ds --faults` run on the merged build. MOON5 ran it (`20261128-223726-moon3ds-w5f-faults`): Gladion still flat gray at 220 s in every run, before and after W5f; worker/CPU-stand-in lines for vertex program `afc6364e559cd987` at 202–217 s, none in the 2 s before the shot; not diagnosed | next Moon/GPU wave |
| D32 | Moon's Game Freak logo and title show only on a boot with a saved game; the harness's fresh save never reaches them | seen | open: Moon wrote no save through the house (no autosave; no save menu reached); the first real save point is further into the story | next Moon wave |
| D36 | Moon: once in seven runs, right after the name, thread 6 sat in a list walk at `0x25efd4` (a node queued twice, a cycle?) (C-43) | seen (once, shared GPU 1) | open | next Moon wave |
| D37 | Moon first gameplay: up from the bed, walking the room, the TV, then Kukui and Mom in the living room (`20261128-224735-moon3ds-menu`, lead read the sheet), 29.6–29.9 FPS of 30; the bottom screen turns gray-striped when he stands | seen | open (the gray-striped bottom screen) | next Moon wave |
| D38 | translator3ds discovery reads the media instruction space with bits 15:12 = 1111 as `ldr pc` and ends the block; reachable on ARMv6K via SMMUL/SMMULR with Ra = 15 | suspected (Switch session, A32-W2; 0 sites in Sonic and Moon) | open: the 3DS path left unchanged (the Switch32 path is fixed in `discover.rs` behind its flag). Fix with a test; verify with the opt-in Dynarmic A32 differential `nx-oracle32` (`src/oracle`) | next 3DS wave |
| D39 | Senran Kagura 2: Deep Crimson stops in its intro movie (Mobiclip `maql_hd_70.moflex`), black screen with stripes, no sound | seen (SK2 boots) | fixed through the name entry, first gameplay not reached yet: past the Marvelous and XSEED logos, the title screen with music, New Game, the name entry (software keyboard, `keyboard_text`), the save written, the anime opening and the story prologue scroll by 180 s, 0 guest faults (SK2-MOVIE boot r7). Causes, each with a test: the movie thread's ~350,000 no-wake ArbitrateAddress a second (Azahar's 1614-tick cost from priority 49); a thread's exit never woke threads waiting on its handle; y2r's GetTransferEndEvent gave out one handle, not a copy (err:f 0xf8c007f4), and waits through copied handles missed signals; y2r transfer units/gaps kept 32 bits (16 in the reference: garbled frames, a heap overwrite); APT library applets + the 3DS software keyboard on the Switch keyboard's path, CancelParameter, capture-buffer info, GSP ImportDisplayCaptureInfo. Open: reach first gameplay past the prologue; `fs` SelfNCCH ExeFS "icon" lowpath, `cecd:u`, `mic:u` are gaps it survives | SK2-MOVIE |
| D33 | `sonic3ds` OFF-ROUTE after the MOON4 merge: Sonic's title now shows at 8 s (was ~22 s), its attract-mode Green Hill demo is running by the fixed 22 s Start press, later shots land in the demo | seen (lead's regression run `20261128-213943-lead-moon4-check`, sheet read; no physical pad input in the log) | fixed: the lead's diagnosis was wrong. The boot was not faster (title at ~8 s in earlier runs too) and the title has no attract demo (45 s idle, `20261128-214728-sonic-idle`). The game reacted to a Start at 14.49 s and an A at 18.50 s that no script sent and no pad was detected for: most likely keys typed while the game window had focus (Enter is Start). Scenario now presses Start at 11 s and A at ~25 s, with a `start` route check; back on route (`222553`) | 3DS-W5f merged |
| D34 | No log of keyboard input or window focus in the game exe, so stray keys can't be told from script input | seen (D33) | open | - |
| D35 | Moon on the GX thread (W5f's change to os3ds) not run yet; MOON5 reported its runs black after the name entry before W5f merged | seen (W5f report) | fixed: MOON5 merged W5f and ran Moon on it: 174/174 steps, 29.6 FPS, the opening draws, all route checks on route | 3DS-MOON5 merged |
| D17 | `.cia` kinds unproven on real files: seed crypto, New 3DS slots, title-key CBC, ECDSA-signed | suspected (fixtures only) | open: no such dumps here | 3DS-CIAFIX |
| D18 | Service gaps the titles survive: AppletUtility 0x4/0x7 (no applet manager), `cecd:u`, fs archive 0x2345678A | seen (gap lines) | open, low | 3DS-W5b |
| D19 | gpu3ds not built: shadowed lighting, gas, procedural / cube / shadow textures | suspected | parked until a title hits one | 3DS-W5c |
| D20 | An interpreter defect that corrupted CRILAYLA decompression across slices; avoided by ending the slice, not isolated | seen (W5b) | parked | 3DS-W5b |
| D21 | Sonic loses lives on the scripted Green Hill route (02 → 01 → 00, the act restarts at ~185 s) | seen (W5d runs from `172649`, sheets) | fixed: not a defect; the game clock runs per frame and the replay per wall second, so at 28 FPS Sonic met the first Motobug ringless. Route rebuilt (spin dash, attack-only run, back to the act's start); lives 02 on every shot (`20261128-191308-sonic3ds`, lead read the sheet) | 3DS-W5e merged |
| D22 | A CPU read of a GPU-resident range that no GSP call announces is not trapped (CPU writes are caught by the per-list hash) | suspected | open | 3DS-W5e (if time) |
| D23 | Interpreter hints inside CROs are dropped (`apply_hints` seeds the main executable only) | suspected (MOON2) | open: Moon hasn't loaded a CRO yet | next Moon wave |
| D24 | A 3DS hints build still regenerates all C (~24 s translate) | seen (MOON2) | open, low | - |
| D25 | Save-data open refused for never-formatted saves (hardware behaviour, MOON2) changes Sonic only with an empty save folder | suspected | open: the next Sonic run with a fresh save shows it | 3DS-W5e |

### Release

| # | Issue | Source | Status | Wave / evidence |
|---|---|---|---|---|
| R1 | Ship only the gnu (llvm-mingw) Windows engine? | lead | open: Beach Bounce gnu 60.0 vs MSVC 59.9; a heavy title's comparison owed by the lead | queued |
| R2 | Repo social preview image | owner action | open: `docs/images/readme/social-preview.png`, upload in repo Settings (no API) | - |

## 3DS port — 2026-11-27, opened (plan `docs/36-3DS-PORT-PLAN.md`, branch `gameplay-harness`)

The owner directed a 3DS port plan: `.3ds`/`.cia` in, native + wasm out. The plan was written by wave 3DS-PLAN
(`docs/36-3DS-PORT-PLAN.md`); the donor is `D:\Projects\3dsrecomp` pinned at `d143f2c51834bd89f32c0ac79465f1855d7d6f8e`
(MIT). Waves branch from `gameplay-harness` as they open; the lead adds each wave's result here. Owner decisions
D1–D7 (plan §10) run on their recorded recommendations until the owner says otherwise.

| Wave | State | Scope | Exit evidence (plan §8) / lead result |
|---|---|---|---|
| 3DS-W0 Feasibility | merged 2026-11-27 (`22b5ca3`, ses_ddff6262affexI7O1fDKacO0sX) | vendor the donor front half into `src/translator3ds`, synthetic fixtures, clang + emcc compile of the generated C | 77 tests green (lead re-ran); clang 21.1.8 → `translator3ds_w0.a`, emcc 7.0.1 → wasm objects (`\0asm` verified); vendor byte-identical at the pin except four documented files; no Switch crate touched. Evidence `build/DS/W0/`. Slips: vendor via `Copy-Item` (house precedent, hashes verified), shared emsdk cache touched (tool state only). Pre-existing reported: plain `cargo test` at root links `renhdrum`'s test target, which cannot link on Windows (7 `opus_*` symbols; proven at base) — ledger row owed, not this wave's fix. No dist rebuild: translator3ds links into no shipped artifact yet; first linking wave rebuilds. |
| 3DS-W1 Input | merged 2026-11-27 (`aa4acab`, ses_ddfce2c01ffeTdSURoKKEFdGu8) | `.3ds`/`.cia` accepted end to end (translate-only), data staging, launcher import | Real Sonic Generations .3ds: `--no-build` staged 178 chunks (8 s), 15,283 functions, 22-file RomFS — **cross-check vs the donor identical path-for-path**; `control.smdh` + `romfs.ds` record staged; launcher imports both real dumps (temp library) with SMDH art; launcher tests + clippy green (lead re-ran all suites). **The owner's named Pokémon Moon .cia is retail-encrypted (flags `01 03`): refused with the donor's exact line per plan §2 — the .cia staging is proven by a synthetic decrypted .cia through the real CLI; owner question D2 stands (decrypted .cia or a key lane).** Deviations accepted: `engine.rs BUILD_ICONS` + `control.smdh`, `sources3ds_tests.rs` (caps). Slip: `cargo fmt -p translator3ds` reflowed vendored files mid-wave — restored before commit, vendor hashes verified by the lead. Known limit reported: 3DS RomFS names Windows cannot take refuse extraction (no `romfs.bin` fallback on the 3DS backend yet). |
| 3DS-W2 Guest host | **split 2026-11-27**: W2a merged (`57eded3`, ses_dde0c4a36ffe6VtYPa8FW62ZuM), W2b open | `runtime3ds`: run loop, dispatch, page-table memory, threads, ARM11/Thumb/VFP interpreter, svc dispatch | **W2a**: crate complete per §9, 41 tests green (23 unit, 13 interpreter golden, 3 differential, 2 host-run; lead re-ran all + workspace); real Sonic entry boots headless 10M ticks, kernel svcs answered, clean stop. Lead-found/fixed page-table population bug (faults 25.5M→9.7M); interpreter exonerated by a differential on the exact `stmiacs`/`subscs`/`bcs` fill loop. **W2b open**: the title's clear walks ~390 MB past the 0x14000000–0x1C000000 LINEAR window before `CreateThread`; evidence points at the kernel's memory-service answers (`GetResourceLimitCurrentValues` 0x3A, `QueryMemory`, `GetSystemInfo`) — experiment + fix + thread proof. Cross-unit findings are reported, not fixed, by W2b. |
| 3DS-W2b Memory services | merged 2026-11-27 (`a526efb`, ses_ddddc2452ffejhsGUHLFG1C8f3) | the memory-service answers the guest's allocator trusts; prove `CreateThread` + threads running headless | The walk was **not** a service answer: the ARM interpreter's `LDM/STM` returned `Step::Next` without advancing r15, repeating the store forever; fixed (`interp/arm.rs`), plus kernel-ABI corrections (handle/value outputs in registers not `r0` pointers, QueryMemory r1-r5, resource-limit table per Azahar, arbiter types 1-4, `CreateThread` starts `r0=arg`, exited threads stop, `Stop::Idle`, config-page offsets). Sonic boot after: **0 faults**, clear `r1 0x100C80 -> 0` returns to `0x28104C` at `r0=0x14110480`, 2.67M recompiled / 75 interpreted, then parks on the `srv:` reply (gap: `ConnectToPort("srv:")`, `SendSyncRequest`). Thread path proven host-side (`thread_proof`: created thread sees `r0=arg`, both run, `Stop::Idle`). 48 tests green (lead re-ran). W2's exit met except the title's *own* `CreateThread`, gated on W3's `srv`; recorded as the W2/W3 boundary. Incomplete (recorded, not blocking): `GetResourceLimitCurrentValues` current-commit accounting. |
| 3DS-W3 Services | merged 2026-11-28 (cherry-picked `d7a575f`..`63b521e`: the branch carried the pre-rebase 3DS history) | `os3ds`: srv/apt/fs/hid/gsp/cfg/ptm/dsp/ldr::ro/y2r/soc/misc | Inherited WIP reviewed: wrong command ids (dsp all, ptm/soc/y2r/ldr:ro, cfg arg words, 2DS model), ~12 faked successes made real or gap-refused, HID ring/GSP interrupts made real. **runtime3ds wait answers fixed** (index of the signaler, -1 on timeout, acquire on success, ReleaseSemaphore wakes; GetProcessId in the kernel table); APT lock a real kernel mutex. 73 tests green (runtime3ds 50, os3ds 23; lead re-ran). Sonic boots 20 s, 0 faults, no break: srv/apt/ndm/fs RomFS/hid/gamecoin.dat/ptm/gsp all through os3ds, 1,214 vblank pairs, 1,216 HID ring updates, 5/5 script steps published. **Exit partly met**: the main thread waits on ArbitrateAddress at `0x2A7B24` for GX command-list/display-transfer completions = **W4's entry**; the title reading its pad and its menu logic are behind that wait. Gaps: AppletUtility 0x7/0x4, GPU register writes, GX command list, display transfer. Known runtime3ds limits recorded in `docs/waves/3DS-W3.md`. |
| 3DS-W4 Graphics (native) | merged 2026-11-28 (`3DS-W4` @ `32e9b3b`) | `gpu3ds`: GX command lists, VS/GS+TEV → SPIR-V, Vulkan executor, `front::ds` | **Pipeline built, menu not drawn yet.** gpu3ds: command processor, vertex gather, VS (full ISA) + TEV → GLSL → SPIR-V (naga), 14 texture formats + ETC1, display transfer/texture copy, LCD read-out, Vulkan 1.3 executor on `NXGFX_GPU`. os3ds GX list/transfer/fill/register writes go through it (P3D/PPF raised); `front::ds` layout. Opt-in Vulkan test draws coloured + RGB565-textured triangles on device 1, pixels checked (lead re-ran, image read). Interpreter fix: ARMv6 parallel add/sub + SEL (Sonic's strcmp UQSUB8 spun). 103 tests green across gpu3ds/runtime3ds/os3ds/front, Switch graphics/shaders/os/runtime 646 green (naga features now unify workspace-wide). Sonic: past the W3 GX wait (LCDs configured at `0x18300000`), RomFS loads, 8 threads, then **DSP boundary**: dsp 0x000d/0x0007/0x0010 refused, SignalEvent on the unanswered pipe → err:f fatal before any draw; 20 frames black (sheet read, correct for the run). Open for W5: the DSP; GSP thread re-enters the interpreter at `0x46DD30` 4.8M times (23 new hints in `discovered.tsv`, DLL rebuild needed). Not built: GS, fragment lighting, fog, procedural/cube/shadow textures, windowed present. |
| 3DS-W5 Audio + the rest | **partial, merged 2026-11-28** (`3DS-W5` @ `de0a855`); W5b open | dsp into the media sink, y2r/soc | DSP as **HLE of the audio firmware** (pipes, Audio-pipe states, shared-region frame protocol, 24 voices PCM8/16/ADPCM, filters, aux, downmix, 32,728→48 kHz) through `nxos::media::sink` (os3ds → os). runtime3ds defects fixed: cond=1111 space never executed (PLD/BLX(1)/CLREX/CPS/SETEND; memcpy PLD spun), FREE of 0 bytes, and **guest threads ran in parallel with per-thread LDREX/STREX** (lock double-acquire → heap corruption = W4's `0xF8C007F4` err:f) → one application core (`thread::Core`). Rebuilt DLL with 29 hints: GSP `0x46DD30` re-entry gone. 296 tests green (os3ds 36, runtime3ds 53, gpu3ds, os, front; lead re-ran). Sonic: DSP initializes, audio thread runs the frame loop; **stops at the APT notification assert** (`ipc Apt 0x000b -> 0`, `svcBreak` at `0x45c824`, thread 2). Audio reaches the HDMI WASAPI sink (7,934 frames, 3 underruns) but the title enabled no voice: **not audible, not a pass**. With the core: 518 underruns/13 s (FIFO core, not priority-ordered). Frames black (0 draws, sheets read). Input not read by the title. y2r/soc never opened by Sonic. |
| 3DS-W5b First draw + gameplay | merged 2026-11-28 (`3DS-W5b` @ `869bfed`); W5c open | APT notification assert, priority-ordered core, then menu draw, audio voices, input | **Menu drawn, audio audible, input proven; gameplay not reached.** Cause of the APT assert: WaitSynchronizationN read its timeout from r4/r5 (ABI: r0 low, r4 high) → infinite wait became 43 ms; no notification source needed. Also: priority-ordered `Core`, one-shot/arbiter wake rules, exclusive monitor cleared per svc/slice (the zeroed GSP event), ARM/Thumb decode fixes (TST/TEQ wrote r0, LSR/ASR #0, reg-offset shifts, loads to pc, immediate-vs-multiply), no mid-block interpreter resume (CRILAYLA decompress exact), real-time guest tick, bulk memory (transfers 100–200 → 4–6 ms), cached read-back; APT 0x3E/0x3F, cfg 0x03, fs 0x080D. 698 tests green incl. Switch crates (lead re-ran). Sheets read (lead): SEGA/Sonic Team logos, title "Press START", main menu (Play Game…Options, Saving…), "Green Hill ACT 1 / Now loading"; window capture shows the title. Audio: 207 s audible of 329 s, 1 underrun, RMS −17.5 dBFS. Scripted START → confirm burst → menu; A → Play Game. Opt-in `--window` (render on GPU 1, GDI present). **Stops**: the loading card washes to ~85% white and holds (run41, 330 s). Suspects: 1,196 draws needing the geometry shader, 146 needing fragment lighting (neither built), or still loading. |
| 3DS-RUN Real exe + harness | merged 2026-11-28 (`3DS-RUN` @ `2b3b975`) | 3DS titles built, launched and tested like Switch | `nxrs-build` links `<name>.exe` + `_code.dll` against `nxfront3ds.lib` (`src/front3ds`: front's window/pads/control pipe/run.log/metrics, stacked screens via GDI, render on `NXGFX_GPU`); 3DS ctl commands, anomaly kinds `gap`/`gap-answers`/`interp`/`missing-stage`, fault shots, `discovered.tsv` hints from runs; `[sonic3ds]` scenario + title/menu route refs; launcher Play starts it (no launcher change). Sonic 3DS added to the real library through the launcher's add+build path. 372 Rust + 13 harness tests green (lead re-ran). Lead read `build/play/20261128-133121-sonic3ds` sheet: logos 8 s, title 22 s, menu, Play Game, Green Hill card, **in-stage timer 0:05→0:27 and the bottom START→GOAL bar drawn, top 3D stage black** (383,569 draws missing GS/lighting); 7.0 FPS of 60. Known: an idle Switch Vulkan device is created on `NXGFX_GPU`; stacked layout only. |
| 3DS-W5c Into Green Hill | merged 2026-11-28 (`3DS-W5c` @ `69d96b1`) | geometry shader + fragment lighting in gpu3ds; the loading-card white wash; first controllable gameplay; FPS | **Green Hill drawn and controllable.** GS (all three PICA modes) on the CPU + pass-through VS (naga and the web have no GS stage; Sonic uses point mode, 6-vertex quads); fragment lighting + fog per Azahar into TEV sources; depth sign + W-buffer fixed; **stage black cause**: a downscaling display transfer wrote 4x its output (size register is pre-downscale), the capture chain overwrote the stage textures; texture decode/image caches; reachable-only VS translation (2 s driver compiles gone). 148 tests + harness green (lead re-ran). Lead read `build/play/20261128-143756-sonic3ds` sheet: logos, title, menu, Green Hill card, then the stage (checkered terrain, palms, flowers, rings, enemies, Sonic), run/jump/spin-dash shots show Sonic moving and collecting rings. 17.9 / 14.9 FPS of 60 (was 7.0), missing-stage 0, 3 route checks on route (shared machine). Loading wash not reproduced. Open: sky black; first-run 1.3-1.5 s skinning pipeline compiles; a deadlock under multi-second GPU stalls (os3ds sync race, not fixed); per-pass colour upload + synchronous read-back is the next FPS limit. |
| 3DS-W5d Sonic to 60 | started 2026-11-28 | GPU-resident render targets, the sky, the stall deadlock, first-run pipeline stutter | `play.py sonic3ds` sky drawn, FPS toward 60 on a quiet machine, no deadlock in a stall run |
| 3DS-MOON Pokémon Moon `.cia` end to end | merged 2026-11-28 (`3DS-MOON` @ `9767643`) | the real `.cia` through add, build, exe and `play.py` | Added to the real library through the launcher (21 → 22 games, nothing else changed), title/cover from its SMDH. Build 6 m 50 s (compile 386 s, 527 units), `_code.dll` 308 MB, C-01 verified. Fixed: real CRO loading (ldr:ro, per Azahar's cro_helper), memory mode 80 MiB, decrypt-on-read RomFS for `.cia`, interpreter LDM-to-pc and Thumb BLX mode switches, fs/srv/cfg/frd/boss commands Moon throws on. 295 tests + harness green (lead re-ran). Runs `build/play/20261128-1459..1635-moon3ds`: boots, maps its static CRO, 8 threads, one (black) frame presented, then **C-26**: a string formatter loops on an unmapped pointer (`0x5910521`); first fault earlier at `0x1000000f` in the still-interpreted constructor `0x51085c`. Open: C-18 (a hints rebuild recompiles all 527 units), C-21 (hinted starts stay interpreted), C-26. |
| 3DS-MOON2 Moon to its title | open 2026-11-28 (after W10e frees the build machine) | C-26, C-21, C-18 | Moon draws its logos/title under `play.py moon3ds` (sheets read) |
| 3DS-W6 Pipeline polish | pending W5 | `profile.rs` 3DS table, per-title overrides, doctor line | second title builds and plays native; contract unchanged. **D2 superseded 2026-11-28 (owner):** the Moon `.cia` is NCCH-encrypted (fixed-key 0x2C/0x25 with keyY = signature) and is decrypted in-tree by the built-in retail key set (`docs/37`, CIA-W3); the `.cia` stages through the normal pipeline. Second title: **Pokemon Ultra Moon** or **Star Fox 64 3D** `.3ds` (both NoCrypto, ExeFS plaintext). Note: Sonic's decrypted dump still has flags[7]=0, so encryption must be judged by the content (plaintext ExeFS names), not the flag alone. |
| 3DS-SPLIT Screens design | merged 2026-11-28 (docs only, `d0c98e7`) | split top/bottom screens into separate windows, native + web: plan §6.1, waves W6b/W7b, R11-R15 | `docs/waves/3DS-SPLIT.md`: hotkey F9 (F7 is the recorder), `ds_layout` in the ini (no contract change), native second owned Win32 window on the window thread, web popup + second WebGPU context with a relay fallback; owner questions Q1-Q4 there |
| 3DS-W6b Screens (native) | pending (3DS-RUN merged; can run beside W6; Sonic owned by one at a time) | `ds_layout` read + F9/F1/ctl `layout`; five layouts; split screen window (focus, touch, close re-merges, per-window fullscreen, placement kept); launcher Properties "Screens" row | plan §8 W6b row: window captures of each layout, a touch from the screen window in the HID ring, two-monitor fullscreen capture, restart keeps placement; Switch regression run; launcher tests + clippy |
| 3DS-W7 Web | pending W6 | wasm arms of runtime3ds/os3ds/gpu3ds, page two-screen layout + touch, WGSL shaders; the single-window layouts + F9 on the page (§6.1) | title's menu and gameplay run in Chrome |
| 3DS-W7b Screens (web) | pending W7 (probe E1 can run any time on GPU 1) | popup screen window: E1 probe, then split from F9/menu, input/focus routing, re-merge on close, relay fallback | plan §8 W7b row: E1 result recorded; both windows present the same frame in Chrome; popup keys/pointer reach the game; relay fallback forced and shown |
| 3DS-W8 Validation + verify lane | pending W7 | library validation columns; recompiled-vs-interpreter differential as a build-time check | results named per title, failures listed |

## 3DS CIA decrypt — 2026-11-28, opened (plan `docs/37-CIA-DECRYPT-PORT-PLAN.md`, branch `gameplay-harness`)

**Owner directive 2026-11-28 supersedes docs/36 D2:** nxrs reads and decrypts retail `.cia`/`.3ds` in the normal
pipeline; the 3DS key set ships **base64 in `src/cia3ds/src/builtin_keys.rs`** (owner-directed) and is used
as-is - no external key file replaces it; `NXRS_3DS_SEEDDB`/`<data>\keys\seeddb.bin` supplies seeds only. This is a **second 3DS track**: the session above owns the
game-port waves (`docs/36`, `docs/waves/3DS-W*`); this track owns `src/cia3ds`, the decrypt hooks
(`translator3ds/src/rom.rs`, `title.rs`, `src/cli`) and `docs/waves/CIA-W*`. Waves branch from
`gameplay-harness`; the lead adds each result here. Independent review 2026-11-28: verdict "fit with
corrections" (hook in `from_ncch`, `DumpFiles` reader sharing, `--keys` split, launcher boundary, lockfiles,
wording) - all applied to docs/37.
Trailer debt: the CIA-W1 line and the other session's commits still carry a wrong `Claude` footer; new commits carry none (the unsure branch of the HANDOFF rule) until the owner names the correct line. The shared-history strip waits for the other session to pause.

| Wave | State | Scope | Exit evidence (plan §8) / lead result |
|---|---|---|---|
| CIA-W0 Plan + review | done 2026-11-28 (docs/37 + review) | plan the decrypt track, review against the architecture | docs/37 written; independent read-only review applied (crate placement, `from_ncch` hook, `ReadAt`/`DumpFiles` sharing, launcher no-dependency, lockfiles, R8 wording); no code |
| CIA-W1 Crypto core | merged 2026-11-28 (`5a78b97`, ses_ddd3d1f38ffefcZotidOT86zL4) | `src/cia3ds`: builtin base64 keys + generator, keybag/keygen, AES-128 CTR/CBC, seeddb; vectors | 19 tests green (lead re-ran + workspace); keygen reproduces ctrtool's `D8F6../A43F..` pair, ticket vector `D401..`, NIST CTR single+multi-block and CBC; builtin set decodes (7384 b64 chars; 32 KeyX/16 KeyY/50 KeyN/6 common/1 constant); boot9 retail keyX table at `0xD860` (synthetic fixture; dev table `0xDC60` documented, not selected); seeddb parse/lookup/check (synthetic). No consumer yet; no dist rebuild. Evidence `build/DS/CIA/W1/`. |
| CIA-W2 CIA+NCCH source | merged 2026-11-28 (`b0499b3`, ses_ddd326db4ffeBCtFWTn9rb7qrN) | CIA/TMD/ticket/NCCH parsers, region map, decrypt-on-read source, hash verification, synthetic + real Moon | 44 tests green (34 lib + 9 synthetic + 1 real; lead re-ran + workspace). Real Moon (builtin keys): ExHeader/ExeFS/RomFS hashes **all verify**; `.code` 5,713,920 + `banner` 762,928 + `icon` 14,016 byte-identical to ctrtool 1.2.1's dump; RomFS starts `IVFC`; first/last 64 MiB streamed in 16 MiB chunks (0.41 s). Synthetic CIA/NCSD/bare-NCCH fixtures with test-only keys cover seed crypto, the CBC content layer, wrong-key/malformed/TWL/v1 refusals, zeroed per-file hashes. Slip: one `py -c` replacement edited `cia.rs` (protocol §4; reviewed, not repeated). Pre-existing flake seen twice in untouched `graphics` (`vk::seal` WAKES race; passes in isolation). Unproven: real fixed-key/seed/CBC titles, ExeFS padding key assumption, full 3 GB staging throughput. No footer (owner is not using Claude). Evidence `build/DS/CIA/W2/`. |
| CIA-W3 Engine integration | merged 2026-11-28 (`a840b6c`, ses_ddd0b35f7ffeKo2x5ZyeM7KyUn) | `rom.rs::from_ncch` probe/hook + `ReadAt` + `Title::*_with` + `DumpFiles` sharing + CLI (builtin keys line, doctor/wording) + contract | 78+49+workspace suites green (lead re-ran). Real Moon `.cia` through the normal CLI: 25.2 s, `3DS keys: builtin`, staged `exefs/code` SHA-256 == ctrtool `code.bin`, `control.smdh` == ctrtool `icon.bin`, 665 RomFS files/3023.8 MB, `romfs.ds` + key token. Synthetic encrypted `.cxi`/`.cia`/`.3ds` (test-only bags) cover the probe, refusals, CBC and seed paths. **Owner corrections applied:** README untouched (zero diff), no key-file override (the built-in set is used as-is; seeddb is seeds only), and the error names the built-in key set. Slips: the W3 agent's earlier shell-replace/fmt/3 GB ctrtool extraction were reverted/reported; the lead used a shell replace on two `.md` files (rule violation; content checked). Unproven: real seed/CBC/TWL/dev titles, full RomFS byte-compare, no dist rebuild. |
| CIA-W4 Verification + ledger | merged 2026-11-28 (`3c1ecc0`, lead-run) | evidence through the **installed** engine (dist rebuild), decrypted-title regressions, closure | dist rebuilt (1m26s); Moon `.cia` via `dist\nxrs\nxrs-engine\nxrs-build.exe`: `3DS keys: builtin`, 526 chunks/75,361 functions, RomFS 665 files/3023.8 MB in 6.0 s, `exefs/code`/`control.smdh` identical to W3/ctrtool, `romfs.ds` + key token. Sonic `.3ds` byte-identical to the W1 baseline (code/exheader/smdh/RomFS 22/598.8 MB); Ultra Moon (747/3500.6 MB) and Star Fox (14,868/532.5 MB) stage with hashes recorded. **Track closed (W0-W4).** Named gaps: real seed/CBC/TWL/dev titles (synthetic only), full RomFS byte-compare, full build/play waits on the game-port runtime, historical Claude-footer strip deferred. Evidence `build/DS/CIA/W4/`. Main-checkout `dist` rebuild is **pending**: the owner's launcher (`nxrs` PID 33676 + its `nxrs-build` 3704) was running from `dist/nxrs`; not killed. |
| 3DS-CIA review | merged 2026-11-28 (`d002249`) | owner-asked review + end-to-end test of the `.cia` pipeline with the real Moon `.cia` | Moon decrypts, translates 75,361 functions, stages 665 files; stopped at the then-missing 3DS link (C-01, 3DS-RUN). Issues C-01..C-13 in `docs/waves/3DS-CIA.md`. |
| 3DS-CIAFIX | merged 2026-11-28 (`3DS-CIAFIX` @ `2049f05`) | C-02..C-10, C-12 | Ticket title key at data+0x7F; N3DS flags[3] 0x0A/0x0B → KeyX 0x18/0x1B; seeddb 0x10 header + 0x20 records; one CIA walker (all six signature types, short TMD errors); unparsable RomFS fails the build; seeddb path honours `NXRS_DATA_DIR`. Launcher: SMDH titles at 0x08, icon at 0x24C0 untiled, format "3DS CART/CIA/CXI", entry titled from the SMDH, art at import via new contract-v2 verb `nxrs-build smdh` and adopted from `control.smdh` after builds; acceptance by container shape (engine decides decryption). Engine 197 + launcher 118 tests, clippy clean (lead re-ran on the merged tree); lead read the library capture (Moon's real icon, "Pokémon Moon · 3DS CIA"). Moon rebuild byte-identical. Unproven: real seed/N3DS/CBC/ECDSA CIAs (fixtures only). The owner's Sonic 3DS entry keeps its file-name title and no art until rebuilt or re-added. |

## Current — 2026-11-24, gameplay harness reset (branch `gameplay-harness`)

The owner removed the incident scaffolding: HWiNFO/thermal monitoring, the build supervisor and provenance, GPU
stop latches and journals, machine leases, job/lifecycle layers, save transactions, the Wonder wrappers and the old
`run_game.py` / `play_scenario.py` / `gamectl.py` / `library_play.py` / triage scripts. Every hold, lease and
authorization gate below is retired; `build/GPU-STOP.json` files are inert evidence nothing reads. Gameplay runs
use `scripts/play.py` (see `AGENTS.md`); builds use `scripts/build/build.ps1` (4 workers).

Engine state carried forward (commits on `main` up to `a4499ee`): the GPU-alignment candidate plus the review
fixes (recoverable mesh/raw-table conditions skip instead of status 72); graphics 171 / shaders 75 CPU tests pass.
`dist/nxrs` is still the 2026-11-23 release; the candidate is not packaged and no game is rebuilt with it.
Open: GAR-5 raw-writeback producer delta (DKB/MKW), indirect mesh count validation, the OoT/MKW/Violet faults.

### To do (in order)

- [x] Commit the dirty tree as subsystem commits; independent review of the alignment candidate; review fixes
- [x] Replace the harness with `scripts/play.py` (smoke run on Wonder's old build: completed, 58 FPS)
- [x] Build the candidate into `dist/nxrs` (`build.ps1 -Jobs 4 -SkipGnu -KeepCache`: ~4 min, contract 2)
- [x] Rebuild Wonder with it; `play.py wonder`: completed 30/30, 60.1 FPS (5% low 59.4), no red lines, first
      course renders and the run/jump replay moves the camera (`build/play/20261124-121843-wonder`)
- [x] Rebuild + run the other known-pass titles (`build/play/20261124-12*`): agsob PASS (shooting, kills 5->8,
      60 FPS); beach-bounce PASS (VN advances, 60 FPS); arceus / arceus-base / jamboree render correctly and exit
      normally but stop inside their fresh-save openings (Arceus dialogue, Jamboree rules tutorial). Every title
      starts from an empty save (none of them has one), and a fresh save asks for a name: the harness now sets
      `NXOS_SWKBD=auto` (the first arceus run hung 15 s in a host text box nobody typed into). Jamboree's 12 GB is
      its reservation from second 30, flat, not a leak.
- [x] Arceus base repointed (2026-11-25): source, its 1.1.1 update package (copied too, hash-verified), buildDir and
      cover now under `P:\Games\Nintendo\DUMPS\Pokemon Legends Arceus base [01001F5010DFA000][v0]\`. `--source` does
      not move an entry's buildDir (no CLI option does): it was edited in `library.json` (backup
      `library.pre-arceus-repoint.json`) and the old build copied across so the rebuild relinked (12 s).
      `build/play/20261125-025127-arceus-base`: completed 28/28, 30.0 FPS (5% low 29.5), 0 red lines, same
      fresh-save opening as before. Nothing in the library names `D:\Projects\Switch2RECOMP-main` any more.
- [x] **CLEANUP-S2R** (2026-11-25, `docs/waves/CLEANUP-S2R.md`, accepted): `SWR_*` -> `NXRS_*` (no aliases),
      `swr_ctl` pipe dropped, launcher "turbo" engine and the copy-saves-from-Turbo feature removed (old `turbo` /
      engine-less entries load as nxrs), `turbo.toml` -> `owner.toml` (Z-A and OoT), Turbo attribution comments
      rewritten, `scripts/pkg/` deleted, Arceus test repointed to P:. Lead re-checked: the done-search finds only the
      deliberate `"turbo"` load test; launcher tests pass. Wonder smoke `build/play/20261125-043916-smoke` 60 FPS through
      the new pipe. Kept on purpose: `src/cli/launcher/switchrecomp.py` (Qt launcher imports it by name, contract v1),
      `toolRoot` in library.json (Qt format). Unproven: Linux `ctl.rs` not built (CI will).
- [ ] **RENHDRUM phases 0-1** (2026-11-25, `docs/waves/RENHDRUM.md`; built, **awaiting the owner's feel test** —
      checklist in the report): RenHDrum 0.5.0 vendored (`src/os/third_party/renhdrum`, rlib, nxos's one libopus),
      `input/rumble.rs` claims writable Pro / Joy-Con pads (1 ms thread, 250 ms silence cut-off, 40/150 ms restates,
      mute on focus loss/prompt/permission, neutral at exit), `system::`/`detail::PermitVibration` taken over,
      `hd_rumble` ini key (default 1, live), `nxinput rumble --hd`; unclaimed Nintendo pads use RenHDrum's encoder.
      os 165 passed (lead re-ran). No Nintendo pad on this machine: no real HD packet sent yet;
      `build/play/20261125-045606-dkb` (legacy path, no pad) 58.5 FPS, 0 red lines, sheet read. Open: real USB/BT
      packets and Joy-Con, BT input lag, `IsOunceVibrationDeviceMounted` trace, untaken-over send functions
      (`detail::SendVibrationValue`, `Enqueue/FlushEnqueuedVibrationValues`), F1 row (owner's call).
- [x] **GFX-ROWS** (2026-11-25, `docs/waves/GFX-ROWS.md`, accepted after an audit fix): (1) startup check of the shared
      layout against per-stage / per-layout / update-after-bind / descriptor-buffer limits, pool set sized from the
      room left (RTX 5090 unchanged: 262144 / 16384; a device that cannot fit gets one red line naming the limits);
      (2) MKW ID 337: a 3D texture read by a 2D fetch binds a 2D twin of slice 0 (`TwinKind::Slice`); (4)
      `materialize_all` cap (256 images / 32 MB a frame, live first) built but **off by default** after the lead's A/B
      on Jamboree alone: capped opening 15-39 FPS vs 38-49 all-at-once, frames > 50 ms 1295 vs 709, replay 146 vs 94 s
      (per-frame pool churn) against one ~0.7 s boot frame saved (`build/play/20261125-054831-ab-capped` vs
      `-055600-ab-allatonce`); `NXGFX_LAZY_ALL_FRAME=<n>` turns it on. Capped peak memory was 7.1 GB vs 12.2 GB —
      a lead for a cheaper bound (make pool-indexed images without churning the table every frame). (3) MS declarations over single-sample views: **parked**, needs per-mask module variants (plan in
      the wave doc). Audit HIGH fixed by the lead: a lazily registered slot kept its previous descriptor (possibly a
      destroyed view) or zeros while the budget left it waiting; it now names the zero stand-in at registration
      (`image.rs` `reg_tex`; not a placeholder mark, so a bound use still materializes). Verified: graphics 200 passed;
      `build/play/20261125-052405-lazy-slot-fix` MKW 43/43, 28.9 FPS, 1 known red line, sheet read. Jamboree check
      (the pool-indexing title) requested from FRESH-SAVE. Audit LOWs: `db_fit` checks one chunk/one pool buffer
      (necessary, not sufficient); `maxUpdateAfterBindDescriptorsInAllPools` unchecked without descriptor buffers;
      the 32 MB cap overshoots by one texture; finalized registrations can starve behind a stream of live ones.
- [x] **FRESH-SAVE** (2026-11-25, `docs/waves/FRESH-SAVE.md`, accepted): routes reach first gameplay from a fresh
      save; sheets show the player moving under input. arceus `build/play/20261125-053050-arceus-final2` 30.0 FPS
      (5% low 30.0) of 30; arceus-base `-053830-arceus-base-final2` 30.0 (29.5); jamboree `-053049-jamboree-relinked`
      59.6 (58.0) of 60. The Arceus route walks three times before its window to absorb the 5 s loader stalls (engine
      row below). **arceus-base has no library entry any more** (it and "Mario Kart World v1.8.0" vanished from
      `library.json` between 02:49 and ~05:13; no launcher code found that removes entries; the build is intact on P:):
      the run used `--exe`. **Restored** by the lead on the owner's go-ahead ("fix the other issues"), with the P:
      paths (backup `library.pre-arceus-restore.json`); "Mario Kart World v1.8.0" left out (owner's call). `scripts/inputs/hold_lr.txt` writes 0x192, not L+R
      (unused now).
- [x] Scenarios for fresh saves (done by FRESH-SAVE above): extend arceus / arceus-base / jamboree through their openings to first gameplay
- [ ] **Parallel waves opened 2026-11-25** (owner: fix the other issues, then the preemption fix and rebuild last;
      shared rules `docs/waves/PARALLEL-RULES.md`): MKW-PERF5 (race to 60, GPU 0), SMASH-POLISH (hitches, audio
      underruns, repeated-match memory), ROUTES-SS (Shadow/Sonic moving through the window), VIOLET (first gameplay
      on today's engine), OOT-PIPE (the `d15370a382630d4e` compile). Owner: "stop those three and run them after mkw":
      SMASH-POLISH, VIOLET and OOT-PIPE parked minutes in (each wave doc has a parked report) and ran after
      MKW-PERF5 (the lead then ran them one at a time; that was the lead's choice, not an owner rule). MKW-RECORD (record-time translation, `docs/waves/MKW-RECORD.md`) opened 2026-11-25:
      phase 1 design done and accepted (replay-time worker pool, not record-time: entry state and ~10 of 15 ms
      depend on replay-time state; walker thread for the 4.4 ms write-watch walk; target replay ~11-13 ms/frame);
      phase 2 code after OOT-NAN. Queued: GFX row 3 (MS
      declaration variants). Last: the preemption row below, then retranslate Arceus and relink the rest.
- [x] **OOT-PIPE** (2026-11-25, `docs/waves/OOT-PIPE.md`, **accepted**; lead read the sheet). Independent audit of
      `vk/mem.rs` (`placement_for`: physical pools get a buffer) and `vk/lazy.rs`: no HIGH; no double coverage (an
      alias virtual pool is never a pool; sparse ranges resolve to the physical pool). **MEDIUM fixed by the lead:**
      GPU writes through a sparse virtual pool were never written back (`note_gpu_write_version` got the virtual
      address) — it and `sync_range` now `vpool::translate` first (graphics 203 passed). Recorded LOWs: `vpool::copy`
      reads possibly-held physical pages without `lazy::touch` (fault -> bring_back under the POOLS read lock: a
      spike); all physical pools now write-watched/scanned (perf-check a sparse-pool title: MKW asked of OOT-RGB9E5);
      Vram physical pools' GPU writes never reach guest memory (pre-existing); `make_lazy` ignores a `protect_n`
      failure after a concurrent decommit (page listed held but reachable). Original findings: the `d15370a382630d4e` compile is long but finite (~66 s
      cold, 195,001 SPIR-V instructions from `dmsh_xlate`; the dispatch waits, nothing skipped). Fixes: lazy
      write-back no longer holds never-committed heap pages (New Game lost 11,616 pages / 45 MB and logged 11,616 red
      lines; now 0); physical memory pools get GPU access (a 305 MB virtual pool over a physical pool read zeros).
      Route: title -> New Game -> opening -> Kokiri Forest. `build/play/20261125-131719-oot-final` 139/139: title,
      story, nightmare, Link's house correct; **forest black/white behind subtitles** — 630 red lines: E5B9G9R9
      storage images the GPU cannot store -> zero stand-in. Next: wave OOT-RGB9E5 (opened, running). Slip: the
      agent's restore copied the wrong way and **lost the original 152 MB `pipeline-cache.bin`** (regenerable cache;
      the live one is this session's 357 MB); keys and crashed lists restored byte-identical. Owner option: drop the
      old-machine `pipeline-crashed.bin` entry that now compiles cleanly (`-xoot5-noblack`).
- [x] **OOT-NAN** (2026-11-25, `docs/waves/OOT-NAN.md`, commit `9903fc7`; lead re-ran graphics 209/209 and read the
      oot and mkw sheets). **Audit done: no HIGH**; c0 layout, platform gate, every cache path (bank cache, set key,
      patching) checked correct. MEDIUM M1 gap (an R32_UINT image with an E5B9G9R9 view still gets a pool storage
      view) and LOW dump crash on sparse pools handed to OOT-FOREST2. Recorded LOWs: M3 queries only the 2D shape;
      capture replays never set `SWITCH2` (NVN2 captures lose dispatch words and deswizzle wrong); Bits32 read alpha;
      `SWITCH2` gated on program-id prefix 04 (a Switch 2 Edition under 01 needs the `switch2 1` override). Cause of the white forest: **NVN2 compute shaders read the
      dispatch group counts at c0 + 0x4; nxrs wrote only 0x200** (NVN1's place) -> the sky irradiance compute
      divided by 0 -> Inf/NaN spherical harmonics -> NaN in the forward pass, spread by fog. `c0_bytes` now writes
      both for Switch 2 titles (MKW too). The `0x13dc17000` suspect was the game's own transient aliasing, not a bug.
      Also fixed OOT-RGB9E5's audit M1-M3, L3, L5, L7 (L1 not done). `build/play/20261125-153150-oot-nan-fix`: Deku
      Tree, Navi, roots render (white before), 2 known red lines; `-172447-oot-route7` to Link dressing in his house
      (~1284 s, still a cutscene). MKW `-154021-mkw-nan` race 29.2 FPS, 1 known red line, sheet correct. Lead's
      sheet read: the forest haze looks too strong. Open -> wave **OOT-FOREST2** (indirect dispatches still put CPU
      counts in c0; the haze; forest frames 70-380 ms with ~56 MB uploaded per frame and ~20 s without presents
      entering the house; route to Link moving). Slip: one shader `.spv` swapped for a trap run, restored
      byte-identical (SHA-256 checked).
- [x] **OOT-FOREST2** (2026-11-25, `docs/waves/OOT-FOREST2.md`; lead re-ran graphics 212/212 and read the final
      sheet). **Audit (in the wave doc): snapshot recycling and indirect c0 correct; upload skip has 2 HIGH** (raw-
      pointer shader writes forget the hash only after the next upload pass, never for pools > 64 MB; `forget` stops
      early under nested pools) **+ MEDIUM** (hash and upload read guest memory at different times; skipped bytes
      still charge the upload budget) -> **lead turned the skip off by default** (`NXGFX_UPLOAD_SKIP=1` for A/B;
      graphics 220/220); fixing it joins the GPU-written re-upload work after MKW-RECORD (`gmem`/`queue.rs`). LOW
      L1 (M1-gap slot keeps an old storage view, should be null) handed to NVN2-PARITY. Indirect dispatches: private c0 per dispatch, the GPU copies the record
      to 0x200 (and NVN2 0x4) before it. Texture-pool snapshots recycled with only changed descriptors re-copied
      (were 8-24 a frame at 13-17 ms: 135 ms frames) -> ~0.1 ms. `upskip.rs`: identical re-uploads skipped
      (~8.5 of ~56 MB/frame); the other ~46 MB/frame are pages noted GPU-written every frame and need a per-write
      sequence through the write-back (`queue.rs`, after MKW-RECORD). **Link moves under input** in his house:
      `build/play/20261125-192048-oot-f2-final` window [845, 915] **13.7 FPS (5% low 10.0) of 59**; forest 14.8
      (was 7.0), house 15.1 (was 3-5); GPU 8.7 ms, replay 12.4 ms, **pool sync ~36 ms a frame** (the limit). Haze:
      not item 1; added by the game's bloom composite, engine inputs correct as far as checked; unproven without a
      reference capture. Wonder regression 59.5 FPS, 0 red. Slips: three runs overlapped MKW-RECORD's machine lock
      (their FPS indicative only); one crash from its own dump-log line (fixed, dump-only).
- [x] **NVN2-PARITY done** (2026-11-25 ~20:50; lead re-ran graphics 220/220, read the dkb and oot sheets;
      **independent audit running**). Fixed with tests: push banks c24-c29 readable, handle decode (`bank_u64`,
      Switch 2), compute c0 uniform table as handles, `ucb_handle` size cap; timestamp on the guest clock; two-word
      texture handles ORed (5 sites); CPU handle reads see the submission's queued uniform updates; uniform size
      rounded to 256 (both NVN versions); device items 0x06=16, 0x62=32; emulated storage slots get a stand-in.
      Measured, nothing to fix: `UPDATE_UB` ends a pass only 2-4 times a frame; no sparse tiles live in DKB/OoT.
      Runs: DKB 58.7 -> 59.2 (5% low 53.0 -> 53.8) of 60; OoT 13.7 -> 15.0 of 59; Wonder 60.0. **Render size is not
      the gap** (`NXOS_DISPLAY_MAX=1` no effect; DKB already scales to 2095x1179): OoT's ~70 ms frames are replay
      24-27 ms + **pool sync 26-35 ms** + GPU 10-11 ms. **Pop-in not reproduced in these scenarios (before or
      after)**: needs the owner's scene, and a Mario Kart World check once MKW-RECORD has merged this.
- [x] **NVN2-FIX** (2026-11-25, `docs/waves/NVN2-FIX.md`, commit `40ff148`): the NVN2-PARITY audit's MEDIUMs —
      set cache keyed by an inline-uniform-update generation for sets reading storage addresses from c3-c18;
      sparse storage bindings held to the mapped contiguous run (`vpool::run_len`); handle sizes kept; stand-in
      storage views off the storage list; NVN2 c0 0x210-0x310 always decoded. DKB 59.3, OoT 14.9, Wonder 60.0, sheets
      unchanged (none of the scenarios exercises these paths). **Its audit: no HIGH, MEDIUM fixed by the lead**
      (`handle_bound`: a handle's size held to its pool window outside sparse pools — a rounded size past the pool
      end failed to resolve and fell to the zero buffer; saturated size = unknown; `sparse_bound` also held to
      `mem::room`); graphics 224/224, `build/play/20261125-215058-dkb` 59.3 FPS (5% low 54.0), 0 red, sheet correct.
      Recorded LOWs: sparse page table walked 3x per binding; update generation bumps every `UPDATE_UB`
      (unmeasured on MKW); a sparse remap within a submission does not invalidate cached sets (pre-existing).
- [ ] **NVN2-PARITY** (opened 2026-11-25, `docs/waves/NVN2-PARITY.md`, starts after OOT-FOREST2). Owner: every
      Switch 2 title misses 60 FPS and pops textures; Switch 1 titles fine. Read-only parity audit against nxnative
      (38 NVN2 items): missing/different — pushed buffer addresses (c24-c29) and uniform-buffer handles resolve to
      nothing; compute c0 uniform table raw addresses instead of handles; `GetCurrentTimestampInNanoseconds` on its
      own clock; two-word texture handles take the first word only; `UPDATE_UB` breaks passes and CPU handle reads
      miss queued updates; uniform size not rounded to 256; sparse tile slots freed per mapping; device items
      0x06/0x62; DLSS is a plain blit; ray tracing absent; c0 sample table. Indirect dispatch sizes and pool
      snapshots are OOT-FOREST2's.
- [ ] **MKW-RECORD steps 1-3 done** (branch `mkw-record`, commits `3fadfd6`, `58286e3`, `f89bd0a`, report `fd5c2b3`;
      lead read the `195700-s3c-on` sheet: correct). Pool walker thread: replay+prep 32.5 -> 26.0 ms a frame
      (paired), write-watch scan 8-12 -> 3.6 ms; segmented replay (off by default, `NXGFX_TRANSLATE_THREADS`): 0
      entry-state differences, +0.8-2 ms. **No FPS gain yet (~29 of 60)**: the gain is step 4 (worker lanes); the
      largest segment (~1,300 draws, a third of translation) needs step 5's mid-pass cuts. Write-watch scan cost
      flips 3.5 <-> 9 ms run to run (FPS noise of 1-2). Steps 4-6 handed to a fresh agent (after merging
      `gameplay-harness`); independent audit of steps 1-3 running.
- [~] **2026-11-26 day** (lead). UPLOAD-SYNC (`5056038`) + audit fixes (`2f29f99`): OoT 14.1 → ~18.8 FPS of 59; second
      audit found HIGH-1 (a copy's mid-recording sync keeps a hash the GPU no longer holds) → UPSYNC2 running in
      worktree `RecompLauncherEngine-upsync2` (OoT, GPU 1). HARNESS-DIAG (`1a3bcca`): anomaly table, route checks,
      `--faults`; open: race route checks are too strict (MKW race shots read OFF-ROUTE while on course). TRANSLATE-COST
      (`09cac5b`): lead quiet A/B MKW GPU 0 off 29.4/25.7, on 30.7/29.0 (30 cap); view sharing and rare split
      opt-in; audit: default path sound, sampler (`hostprof.rs`, opt-in only) M1 allocates while a thread is
      suspended, M2 unwinds while suspended, L1 addr cache should be off under `NXGFX_TRANSLATE_GATE=all`, L2 skip
      own thread — open. Next lever for MKW: the completion thread holds the pool lock ~4 ms while landing
      write-backs (lanes wait ~20 %), after UPSYNC2 merges. Open bug, unowned: OoT textures sampled in the frame they
      are registered (zero stand-ins at scene changes → one-frame black/red frames; also with lanes off).
      docs/31 rewritten (giga-cut pattern, worktree per wave, no locks); CI: feature-branch CI, release only on main.
- [~] **2026-11-26/27 engine waves** (lead; all merged into gameplay-harness up to `2e807c6`, wave docs in
      `docs/waves/`): REF-ARCH, USE-SYNC, SET-FAST, MKW-PIPE, MKW-AHEAD, MKW-SETS, MKW-SYNC, OOT-DESC, OOT-OCC,
      OOT-REPLAY, OOT-COMBO, DIALOGS. Lead's quiet runs on the main dist (console, 60 Hz, nothing else running):
      MKW 42.7 / 5% low 29.4 of 60 (`20261127-065536-mkw`, on route, sheets correct; was ~30 / 28); MK8D
      regression 59.9 / 59.0 (`20261127-070129-mk8d`, no black frames with the occlusion lag on). OoT (agents'
      numbers): house ~28.8 / 27.5 of 59; full `oot` runs still hit the 32 GB cap at ~840-895 s (texture images grow
      ~7/s in the house). Open: MKW's default pacer trial still fails on frame spikes (replay thread 17-24 ms);
      OoT pool-lock waits behind the completion thread's landings; OoT white house frame (~3-5/min, pre-existing);
      MKW near-black roadside shrubs (pre-existing).
- [~] **OOT-FIX + OOT-FPS** (2026-11-27, merged into gameplay-harness; `docs/waves/OOT-FIX.md`, `OOT-FPS.md`).
      OOT-FIX: washed-out colours fixed (light-probe pools now backed and in the gmem table; pipeline-crashed.bin
      lists only real crashes), ~3.6x more draws. OOT-FPS: write-backs compared on the GPU (`NXGFX_WB_DIFF`),
      landings in page runs, raw write log read once from host-cached memory. `oot` 845-915 s: 27.3 / 5% low 22.6
      (`20261127-185906-fps-base-prof`) -> 29.6 / 27.3 of 59 (`20261127-210135-fps-final2-prof`, on route, sheets
      read by the lead); peak memory 29.5 GB. Open: replay thread ~19.5 ms against ~15.8 for one vsync (set
      building ~5.2 ms, hashing CPU rewrites ~3.4 ms); Fault A white house frames (10 in `-211650-fps-final2-house`);
      memory item (table-only pools) not done.
- [~] **OOT-FPS2** (2026-11-28, merged; `docs/waves/OOT-FPS2.md`). Pool tables skip the ~4,500-pool walk while
      `POOL_GEN` stands (`NXGFX_GMEM_WALK_SKIP`, gmem::bindings 1.25 -> 0.07 ms); page hashing batched, 12 threads
      (`NXGFX_HASH_THREADS`). `oot` 845-915 s: 29.5 / 26.0 (`20261127-220112-fps2-base-prof`) -> 29.8 / 28.0 of 59
      (`20261128-000649-fps2-final-prof`, on route, sheets read by the lead); replay+prep 19.3 -> 17.2 ms. Walker
      hashing, scan-time hashing and lazy-image waits were built, moved nothing, removed. Open: the game's own frame
      takes ~1.3 vsyncs (main thread 90% idle, blocked on other guest threads: next, profile what those wait on);
      opening's held-back writes 16 -> 138 MB on one line (pictures correct); Fault A (14 in `-002206-fps2-final-house`).
- [~] **OOT-WAIT** (2026-11-28, merged; `docs/waves/OOT-WAIT.md`). Wait accounting (`NXRS_WAIT_ACCT=1`) found the
      main thread waiting 12.1 ms a frame on job threads that were 10-15 % busy: guest 20 us sleeps took ~0.58 ms on
      the Windows timer, and CPU flushes waited up to 5 ms for the pool lock. Fixes: SleepThread lasts as asked (host
      sleep then yield for the last `NXRS_SLEEP_SPIN_US`=1000 us); flushes queued when the pool lock is held
      (`NXGFX_FLUSH_QUEUE`), taken at the next lock before pending ranges are read. `oot` 845-915 s: 29.7 / 27.0
      (`20261128-010456-wait-base`) -> 47.1 / 30.0 of 59 (`20261128-014336-wait-fix1`, on route, sheets read by the
      lead); house 44.4 / 41.0 (`-015941-wait-house`). Open: replay thread ~17 ms (pool-lock waits behind the
      completion thread's landings, ~3 ms); peak 30.7 GB near the 32 GB cap; yield cost on host CPU; the sleep
      change is global (other titles need a regression run). Lead's MK8D regression after merge: 59.9 / 59.0
      (`20261128-022358-mk8d`, sheets correct).
- [ ] **OOT-LOCK** (2026-11-28, code NOT merged; doc `docs/waves/OOT-LOCK.md`, code `ootlock` `4641f8b`, branch deleted, kept in
      `D:\Projects\RecompLauncherEngine-backup-20261128-084206.bundle`).
      Landings-first by the waited fence (`NXGFX_LAND_FIRST`) cut the main thread's `nvnSyncWait` 272 -> 152 ms/s
      but the time moved into waiting for replay-queue room (44 -> 124 ms/s); frame ms at equal draws within +-1 ms;
      `oot` 50.0 / 39.0 (`20261128-024046-lock-base`) -> 46.9 / 30.0 (`-040748-lock-after`). Moved nothing visible,
      so the lead left it out (docs/31 §4). Memory: textures made and destroyed, not leaked; peak 28.2-29.2 GB.
      Next cut: the replay thread's own ~18-19.5 ms (translation ~5.4, pool sync ~7.4: page hashing ~2.9, write
      watch 1.2, landing waits ~2); a fixed-camera window to make runs comparable (noise ~+-1 ms).
- [~] **OOT-REPLAY2** (2026-11-28; merged: `oot-still` scenario (oot's steps, window 660-820 s on the standing
      stretch, ~2,050 draws every run) + its route references + `docs/waves/OOT-REPLAY2.md`; code D NOT merged,
      `ootreplay` `598dfcc`, branch deleted, kept in the 2026-11-28 08:42 backup bundle). D (`NXGFX_SYNC_HASH_UNLOCKED`: pool sync drops the pool lock while hashing):
      `oot-still` 48.1 / 44.0 (`20261128-044556-r2-base`) -> 49.6 / 47.0 (`-070833-r2-after`), frame 20.80 ->
      20.14 ms, inside the base's own 20.63-21.27 spread; the lanes' resolve lock waits rose 0.4-0.7 -> 1.1-1.4 ms
      (the OOT-LOCK pattern); Fault A 33 in `-072415-r2-house` against 10-21 before, with the lock released mid-sync.
      Lead left it out. Fast-core placement, pre-pass ahead, one-pass upload skip: moved nothing, removed; 12 lanes
      20.80 -> 20.64 ms for 13 ms more CPU. Replay busy ~20 ms in the fixed window against 15.8: pool sync 8.0,
      translation 6.0, lane joins 2.3, pre-pass 1.7 (~4.7 ms of it waiting on other threads).
- [x] **OOT-HOST** (2026-11-28, disproved, doc only `docs/waves/OOT-HOST.md`). Host-importing the pools the CPU and
      GPU both write every frame (20 pools, 88 MB, chosen by a 64-frame history): pool sync 8.69 -> 5.71 ms and
      landings 3.43 -> 0.69 ms, but GPU 9.16 -> 24.62 ms a frame; house standing 47.6 / 43.5 -> 29.7 / 27.2
      (`20261128-074701-host-base` vs `-081047-host-hot1`, [600, 640] s). `NXGFX_POOL=host` for all: 131 imports
      refused, GPU 230 ms. Code taken out. Not built: the GPU copying a hot pool into VRAM itself each submission (no
      CPU hashing, no PCIe reads per draw). Owner saw a fine grid on screen, not in any capture (open). Runs spend
      ~11 of 15 min on the opening: a save that starts Link in his house would cut that.
- [x] **OOT-LOAD** (2026-11-28, merged; `docs/waves/OOT-LOAD.md`). Loading OoT's house autosave lost the device
      (`20261128-083853-oot-saved-probe`): not descriptor indexing (an in-range offset, `-090152-diag1`) but an image
      freed early (`-090743-diag2`). Chained submits (`chain_parked`) begin the next submission before submitting the
      previous one, and one "recording" flag let the earlier submit take the next one's releases. Fix: `AfterUse` in
      `vk/queue.rs` tags each release with the newest submission begun and a submit takes only those up to itself
      and its children. Diagnostics kept: descriptor sources and buffers above the fault in the loss report, freed
      images, a CPU set-offset check (red line). Scenarios `oot-saved` (standing [80, 155]) and `oot-saved-walk`
      ([165, 233]), ~4 min, from `build/saves/oot-house` (local only). Five loads without loss; `oot-saved` 56.6 / 50.0
      (`-094134-saved-r3`, 5/5 on route), walk 43.5 / 29.5 (`-092149-saved-walk-r2`); full `oot` 43.1 / 29.6
      (`-092605-oot-regr`, on route; base 44.9 / 30, machine shared). The wave was rebased by the lead onto
      `gameplay-harness` after the branch's 08:42 history rewrite (fast-import; content unchanged).
- [x] **MKW-SHRUB2** (2026-11-28, merged; `docs/waves/MKW-SHRUB2.md`). MKW's near-black roadside shrubs and cacti
      are lit. Cause: `vk/sparse.rs` laid out each layer of the 8192x8192x68 terrain arrays as 341 pages; NVN's layer
      is 342 (341 tile pages + 1 tail page for levels 5-11; the game's own mappings step by 342). Layers 1+ were
      shifted and the tail pages ignored, so the shrubs' fallback (level 11, which the game maps onto the
      default-texture arrays' memory) read empty private memory. Fix: NVN's layer stride; each layer's tail levels
      bound by the physical page mapped at its tail page and shared like tiles (340 shared entries at 13.5 s).
      `mkw-pop` 49.2 / 33.8 (`20261128-101022-s2-base-pop`) -> 51.2 / 40.0 (`-102338-s2-fix1-pop`); `mkw` 55.9 / 50.0
      (`-102947-s2-fix1-mkw`, GPU 1, OoT wave running alongside); route checks on route; lead compared `63-pop`
      before/after (black -> green bushes, cactus). Open: peak memory 17.7 -> 18.5 GB (not attributed); no other
      sparse title run. mkw-recomp's `vk_sparse.c` has the same 341 stride.
- [~] **MKW-AUDIT + MKW-TEXLIFE** (2026-11-28; `docs/waves/MKW-AUDIT.md` against upstream mkw-recomp `0c1732a`,
      `docs/waves/MKW-TEXLIFE.md`, merged). Owner still sees pop-in. P1 (released slot -> zero stand-in after 8
      frames) and P2 (GPU-drawn textures dropped) measured 0 in the race: ruled out (placeholder binds now logged as
      stand-ins; texture-lifetime counters in the image census). P3 fixed: seven compute programs reset a counter
      from the first invocation while other groups add to it (mkw-recomp `00ae28b`); `spvfix::first_store` splits
      the reset into its own one-group dispatch before the rest (`NXGFX_FIRST_STORE`). Kept as a correctness fix,
      visible share unproven. A one-frame pop remains: objects drawn in exactly one present
      (`20261128-112438-base-span` pond shrubs, `-120448-fix-span3` ridge cacti); next step pass-dump presents k-1/k
      and the indirect draw counts. `mkw` 55.3 / 40.9 -> 52.8 / 42.5 (GPU and replay ms unchanged, machine shared).
      Audit's other items (next wave): FSWZADD codes 1/2 swapped in the translator (mkw-recomp `1bd32ff`, 37 MKW
      programs), shadow sampler on a colour texture, early exit before a barrier, `commit_rw` vs lazy write-back.
- [ ] **MKW-RECORD steps 4-6** (2026-11-25 late, branch `mkw-record` up to `2d02e3b`, report in the worktree's
      `docs/waves/MKW-RECORD.md`): 6 translation lanes by default, in-pass cuts, walker walks count as scans. MKW
      30.1 FPS (5% low 28.0) of 60, was 26.9/22.0; replay thread 23.4 ms (was 30.3). Smash 59.8/59.0 unchanged.
      Lead: graphics 235/235, race and Smash sheets correct. Independent audit: HIGH H1 (pre buffers run in
      segment order but were recorded in lane time order → stale pool bytes / twin copied before upload: a
      pop-in candidate), MEDIUM M1 (image takeover not gated), LOW L1-L6.
- [x] **MKW-RECORD audit fixes + dark turn** (2026-11-26, `ea5dcbf`, `06f2a6e`; merged into gameplay-harness as
      `16e1592`). H1: one shared pre buffer per parallel run, recorded under a lock in real time order. M1: takeovers
      recorded per run, earlier segments see the taken-over image (gating it cost 26.8 FPS). L1-L5 fixed; L6 (lazy
      bring-back reset without WATCH_MU) open: taking the lock there can deadlock. Dark banked turn in
      `233849-audit-perf` was a lanes fault: a later segment sampled a texture before an earlier one made its image
      → zero stand-in (shadow map). Fix: such a lookup asks the gate; race stand-ins 27-69 → 0 (serial 0). MKW
      ~30 FPS (5% low 27-28) of 60, replay thread 21.6 ms; Smash 59.8/59.0. Lead: graphics 238/238, sheets read
      (fix-1 crosses the turn lit). Open: bindless pool slots (`prepare_pool_images`) not ordered by the fix (no
      stand-ins seen); one loading submission uses all 256 timestamp queries (red line, nothing refused in race).
- [ ] **Running 2026-11-25 evening:** MKW-RECORD phase 2 (steps 1-3, 8 h) in worktree
      `D:\Projects\RecompLauncherEngine-mkw` (branch `mkw-record`, own target/dist, relinks only MKW, main-tree
      locks); OOT-FOREST2 in the main tree (OoT only, regression `wonder`, no `vk/queue.rs`); the OOT-NAN audit.
- [~] **OOT-RGB9E5** (2026-11-25, `docs/waves/OOT-RGB9E5.md`; lead re-ran graphics 208/208 and read both sheets;
      accepted pending OOT-NAN's audit fixes). New `vk/storemu.rs`: emulated storage formats (E5B9G9R9 via an R32_UINT view;
      the game's own E5B9G9R9 view gets the RGB9E5 pack, its own `r32ui` view the raw bits), `image.rs`
      `EXTENDED_USAGE`, shader variant kind 5, dispatch pipeline created after storage preparation; `NXGFX_STOREMU=0`
      off. **Audit (done): no HIGH; 3 MEDIUM handed to OOT-NAN** (which owns these files): M1 bindless image pool
      gets the R32_UINT emulated view but pool shaders are never emulated (a NaN suspect); M2 view remap by
      requested format vs emulation by image format; M3 no format-properties check for E5B9G9R9+STORAGE (a driver
      that refuses loses the texture). LOWs: failed dispatch still marks storage writes; constant texels refused;
      Bits32 read alpha; per-draw scan cost for all titles; rescale drops `EXTENDED_USAGE` for sRGB storage
      (pre-existing); `NXGFX_STOREMU` missing from `docs/env_switches.tsv`. Maths and SPIR-V rewrite checked correct.
      `build/play/20261125-140847-oot`: **red lines 632 -> 2** (both known), no device loss; title/story/
      nightmare correct, **forest still white** — a separate NaN: forward pass `9f36b8ee91e736c6` writes NaN into
      42-57% of the HDR target, fog draw `888c1068ac8f7043` spreads it. MKW regression `-142730-mkw` 29.6 FPS (was
      29.1), 1 known red line, sheet correct. Lead: the "dozen textures at `0x13dc17000`" (physical pool base) is
      the first NaN suspect. Next: wave **OOT-NAN** (opened, running, `docs/waves/OOT-NAN.md`). OoT's
      `pipeline-crashed.bin` pipeline compiled cleanly with the file aside (restored byte-identical) — owner option
      to drop it. Slip: one `sed` edit of the report header.
- [x] **VIOLET** (2026-11-25, `docs/waves/VIOLET.md`, accepted; lead read the sheets and the `begin_pass` change):
      fresh save to the bedroom with the player walking, `build/play/20261125-120752-violet-final` 29.9 FPS (5% low
      29.5) of 30, **0 red lines**, memory flat. Route stops were game behaviour ("Choose a look" has no default; A
      re-opens the Adventure Guide, B closes it). Engine (classification only, same draws skipped): a draw with no
      target set at all and no side effects (no written storage, image or xfb) logs one `[vk]` line instead of red;
      a target that fails to attach or a program with side effects stays red with slot counts; a non-texture colour
      pointer in `SET_RT` now red (was dropped silently). Unproven: ~60 s route margin before "Get Up"; leaving the
      house not revisited; history's 21 red lines did not reproduce.
- [x] **SMASH-POLISH** (2026-11-25, `docs/waves/SMASH-POLISH.md`, **accepted**; lead read the final sheet — two
      matches, results; os 166 / graphics 202 passed, lead re-ran). Independent audit of `guest::readable` /
      `Memory::mapped`: no HIGH/MEDIUM (fault handlers commit/restore on any thread, both platforms; the memory lock
      is a leaf). LOWs: (3) `in_phys` copied+sorted the run list per call — fixed by the lead (walks the sorted, merged
      `st.phys` in place); (4) the doc said "committed" — fixed (yes ≠ committed; OS calls must `mem::prepare`
      first); recorded, not changed: (1) movie `ev_ok` accepts a stale pointer into untouched heap (signals a zeroed
      struct), (2) audio renderer accepts a garbage wave-buffer range inside the heap (commits zeros).
      Causes: the movie decoder's `guest::readable` called `VirtualQuery` over the 1.2 GB heap under the process memory
      lock (13-100 ms) and every write-watch scan waited behind it; mid-match hitches were the fixed 6 GB shader-part
      cap. Fixes: `Memory::mapped` (os table) answers guest ranges first; parts cap = RAM/8 (min 6 GB); prewarm
      most-recent keys first, budget RAM/16 (2-8 GB); `[smash]` plays a second match. `build/play/20261125-111130-
      smash-polish-final`: movie 12.8 -> 59.9 FPS, match 58.2 -> 60.0 (frames > 50 ms 18 -> 1), second match 59.9,
      underruns 17 -> 2 (at match loads: the preemption row). Memory +~110 MB a match with a changing random opponent
      (unproven either way). MKW 29.1 (`-112011-mkw-smashpolish`), peak 17.4 GB vs 17.0. Next: `engine_private_bytes`
      still walks the heap per pipeline at boot.
- [x] **MKW-PERF5** (2026-11-25, `docs/waves/MKW-PERF5.md`, accepted, no audit owed: only two opt-in diagnostics
      remain, `NXGFX_CHAIN_TRACE` and `NXGFX_OP_TIMES`; lead read the final sheet — correct race, lap 2/3): no FPS
      gain, 28.9 (5% low 25.1) `build/play/20261125-101138-mkw-perf5-final`. Corrected diagnosis: main waits on the
      *previous* frame's fence; the limit is the replay thread's own ~28 ms of serial work a frame (draw translation
      ~15 ms over ~2,200 indexed draws, write-watch ~7 ms, passes ~2.4 ms; the op's 7 sub-submissions chain on events).
      Four cuts tried and reverted (parallel walks worse, present-only pool, clean-pool skip, P-core pinning).
      Checkpoints cost 0.5-0.7 ms (29.7 off vs 28.9 on; default stays on). Hold 2 is near saturation (scan swings
      7.3-11.5 ms between runs -> 26-29 FPS): a steady 3-5 ms cut would hold a stable 30. **Route to 60: translate
      command buffers when recorded on the game's worker threads (`CallCommands`) — its own multi-day design wave,
      queued after GFX row 3.**
- [x] **ROUTES-SS** (2026-11-25, `docs/waves/ROUTES-SS.md`, accepted; lead read both sheets): stage jump is B, not A
      (old replays pressed A); Shadow's menu toggle fixed (R, R, Right). shadow `build/play/20261125-095656-shadow-final`
      30.0 FPS (5% low 29.4) of 30, Shadow moving on every window shot (loops the stage: the way past the road's edge
      is not found); sonic `-100648-sonic-final` 31.5 (31.0) of 30, eight different Green Hill places incl. the loop.
- [ ] **Engine: two processes of one title share `pipeline-*.bin`** (found by ROUTES-SS): a second process reads the
      first's in-flight compile list as a crashed session and blacklists those pipelines (`pipe.rs` `load_crashed`;
      `build/play/20261125-085055-sonic-route1/run.log` line 26), and the cache write failed. Fix: per-process
      in-flight file (or a lock) so only a dead owner's list counts. Until then: never run two copies of one title.
      **Owner decision:** the 2 false entries it added to Sonic X Shadow's `pipeline-crashed.bin` (no compiler
      crashed) — drop them or keep them.
- [ ] Shadow: 2x `texture ID 356: target 1 bound where the shader samples target 2` at the stage load; Shadow
      Generations main menu / post-title dialog show button glyphs without text (`-090643-xmenu/x-n1.png`,
      `-091344-xmenu3/x-s3.png`) — possible text-rendering defect.
- [ ] **Engine: no preemption inside long guest loops.** Fresh-save Arceus 99-114 s: low-priority thread 0x1004
      (prio 46) holds virtual core 2 in a loader loop with no SVC; the better threads wait `STEAL_GUEST` (5 s) per
      steal, presents fall to 0.2 FPS. Horizon would preempt it. Fix: a displaced-flag check on translated loop
      back-edges (generalising `rt_spin_gate`) so a displaced holder yields at once; needs a Cpu-struct field (appended
      at the end, so existing offsets hold) and a retranslation of each title that needs the check (Arceus first);
      titles not retranslated keep their current code and only relink. STEAL_GUEST stays 5 s until then (200 ms broke DKB's loaders).
- [x] dkb (`build/play/20261124-124926-dkb`): completed 13/13, 59.4 FPS (5% low 53) over 100-150 s, 0 red lines
      (the texture-target mismatch is gone), 0 audio underruns; fresh save: mode select, opening, lit mine tunnel,
      walking moves the camera. All three recorded issues are resolved on this engine; scenario now ends with a
      punch at the fresh-save "Y Punch" prompt (~141 s).
- [x] **mkw device loss: fixed (wave `docs/waves/MKW-LOSS.md`, two delegated rounds).** Cause: descriptor-buffer
      stage sets wrote only their shader's own slots; chunks are reused by later recordings, so the other slots kept
      an earlier recording's descriptors naming its (since freed) staging, and a stray GPU access through one (storage
      slot 33 of a vertex shader's set during task/mesh draws) read freed memory. Correction: every set's 64 buffer
      slots are written (unused uniform -> zero buffer, unused storage -> a write-only sink), then its own bindings
      (`exec.rs` `write_db_set`; `NXGFX_DB_FILL=0` restores the old behaviour for diagnosis). Verified: the
      deterministic poison reproducer runs clean (`20261124-162011-repro-final`, `-163340-repro-final2`; canary 0
      stray writes vs 6-15 without), two plain runs 17/17 with no loss (`-162115-plain1`, `-162441-plain2`, sheet read:
      road, kart, title, Single Player menu). graphics lib 176 passed (lead re-ran).
- [x] mkw follow-ups (wave `docs/waves/MKW-RACE.md`): the scenario reaches and drives a Grand Prix race (fresh
      save: unskippable opening, A through the menus); stray slot access fixed (every graphics stage set's layout
      names every graphics stage incl. task/mesh; canary 0 strays with the fill off); race FPS 7.2-9.9 -> 14.0-16.1
      (crashed-pipeline draws skipped without per-draw relinking: 17 ms -> 0.3 ms; pool scans skipped when an
      earlier scan covers the op and no CPU event signal came since). Audited; audit HIGH fixed by the lead.
- [ ] **mkw: race FPS 29.1 of 60 — the frame is a 30 FPS hold, the real chain is ~28 ms.** MKW-PERF4 (2026-11-25,
      `docs/waves/MKW-PERF4.md`, `build/play/20261125-043019-mkw-perf4-final` 28.7 FPS, sheet read by the lead, runtime
      46 passed): the game threads are mostly idle; the frame step holds each frame for 2 vsyncs, and a 1-vsync frame
      really costs 27.4-28.8 ms (game work then replay in series: main waits in `nvnSyncWait` for the replay to reach
      its fence; replay ~15 ms = pool sync 8-9 + sets ~7). 60 FPS needs that chain under ~18.3 ms; smaller cuts do not
      move FPS. MKW-PERF3's "game waits 7.4 ms / its threads take 27 ms" read an incomplete counter. Kept: per-thread
      split in the CPU profiler (`profile=1`). Scan-ahead thread tried and reverted (no lead time: the game queues just
      before the replay takes). Next: which fence main waits on; if its own frame's, cut replay latency (translate
      command buffers as recorded on the worker threads — large). Owner decision pending: keep `fps_hold` (steady 30)
      or drop it (~35-36 uneven); lead recommends keeping it.
      MKW-PERF3 (2026-11-25, `docs/waves/MKW-PERF3.md`, **accepted**: independent audit
      found draw-word keying, module facts and write-watch batching safe; one LOW, `NXGFX_TEX_WB=1` only: a resetting
      scan over a <= 1 MiB gap clears the watch bits `cpu_written` reads for a texture stored in that gap, so a
      write-back could overwrite newer CPU bytes — pre-existing with the old gap rule, now unbounded in total gap
      length per call; fix if `TEX_WB` is ever turned on by default): scans
      11.0 -> 8.5 ms a frame (write-watch batches skip gaps > 1 MiB), FPS 28.8 -> 29.1 (within run-to-run noise);
      `build/play/20261125-034357-mkw-perf3-final`, sheet read by the lead, graphics lib 193 passed (lead re-ran).
      **The replay thread is no longer the limit:** the game waits only ~7.4 ms a frame on syncs; its own threads take
      ~27 of ~34 ms. Next: profile the game threads (engine calls on them, the pool lock the completion thread holds
      ~6 ms a frame, recompiled guest code). Cross-submission patching (~520 whole sets, ~2 ms) parked.
      Earlier: (MKW-PERF2: sets reused/patched, 22.9 -> 28.8, audited; MKW-PERF: 17.7 -> 22.9, 5% low 13 -> 19; GPU event
      landings no longer void scan coverage, parked resumes reuse covering scans). Left a frame: ~3 write-watch scans
      ~14.5 ms (the frame's first must ask every pool), descriptor sets ~12 ms (~5,000 a frame, ~4% reused: per-draw
      uniform buffers change the key), replay ~8 ms; the replay thread is the bottleneck. Next: descriptor sets.
- [x] Texture targets (wave `docs/waves/CUBE-TARGET.md`): MKW's ~414 `target 1 ... target 6` lines (6 = 2D MS
      array, not a cube) -> 0 via a one-layer 2D-array view (the descriptor decides the fetch); Z-A's 34 `1 ... 8`
      (cube) lines -> 0 via a six-face cube twin of its one-layer 32x32 fallback texture (`NXGFX_CUBE_TWIN=0` off).
- [x] **plza PASS** (`build/play/20261124-182844-plza-final`): fresh save through appearance and confirm, train
      arrival, platform with the Move HUD, walking into the station hall; 166/166, 59.6 FPS (5% low 57.9), 0 red lines.
- [x] **mk8d PASS** (wave `docs/waves/MK-PAIR.md`, `build/play/20261124-193052-mk8d-lazykeep`): fresh save to a
      driven Grand Prix through lap 2/3, 59.9 FPS (5% low 59), 0 red lines (were 49), 0 zero-stand-in texture binds
      (were 4314: finalized-but-unused lazy registrations are kept), peak memory 4950 MB (was 5228); the remaining
      >50 ms frames are the harness's own screenshots. A one-layer 2D-array view sampled as a cube gets the cube twin.
- [x] **mkw180 races** (`-193941-mkw180-final`, 16.9 FPS) with the base game's route. Owner question: this entry
      builds the same base package as `[mkw]` (no 1.8.0 update attached or on disk).
- [ ] **Pool finalize ordering: shelved** (wave `docs/waves/POOL-ORDER.md`, diff `docs/waves/POOL-ORDER.patch`). The
      redesign fixed the audit's three findings and MK8D's "in no memory pool" lines, but hangs MKW a few frames after
      a screenshot (3/3; HEAD 0/1). MK8D passes without it (those lines are cosmetic, at transitions). Revisit only
      with the hang explained. Separate: the lazy-keep `materialize_all` spike (MK-PAIR audit).
- [ ] mkw `texture ID 337: target 2 bound where the shader samples target 1` (3D noise read by a 2D instruction;
      fetch semantics unconfirmed). Risk to check off NVIDIA: single-sample views bound where SPIR-V declares MS.
- [ ] Startup check of per-stage descriptor limits (`maxPerStageDescriptor*`, `maxPerStageResources`) for the shared
      layout: every graphics stage now sees all five stage sets (~880 descriptors); fine on NVIDIA, unchecked elsewhere.
- [ ] _(done, history)_ mkw follow-ups as first listed: (a) name the shader that reaches set 0's slot 33 during task/mesh draws (with the fill its
      writes land in the sink: possibly lost rendering data; A/B in the wave report points at the task/mesh draw
      reading set 0); (b) FPS in the window 7.1-7.4 vs round 1's 12.5 (pool sync 48 vs 20 ms/frame after ~60 s;
      not shown to be caused by the fill); (c) the scenario reaches the attract loop, not a race: the title's
      "Press L+R" appears at ~141 s, after the scripted L+R at 49 s.
- [ ] _(history)_ mkw device loss investigation notes: `build/play/20261124-125344-mkw`: exit 71 at 19.1 s, draw
      #7708 direct 1D 6x1x1 mesh, task `fea1d6ca04512de1` / mesh `ddc034e8e009ebfc` (same pair as before; the payload
      fix did not cure it). Driver: invalid read `0xd468e7000`, "0 recorded device ranges of the replay hold it".
      Neither shader uses raw pointers (no capability 5347), robust access v2 is on, so a descriptor in this draw
      points at memory no live allocation holds: a stale/recycled buffer. Same run with `NXGFX_MESH_BINDINGS=1`
      (CPU-only bookkeeping, slower mesh draws) did **not** fault: title, menus, Mario driving at 90 s
      (`20261124-125448-mkw-bindings`). Timing-dependent -> lifetime race: something released or recycled on the
      CPU timeline before the GPU's last use. Reproduced plain (`20261124-125955-mkw-repro`: exit 71 at
      15.0 s, same draw shape, invalid read `0x37fb1f000`; the address moves run to run). `NXGFX_CHECKPOINTS=all`
      (address report) also hides it (90 s, no fault). "0 recorded device ranges" only means the address report
      was off (`note_use` needs level 2), not that nothing held the address.
      Ruled out by source: `stage_bytes` memo (per submission, cleared at recycle); `QState` caches `scache` /
      `cbank` / `tpart` / set cache (all serial- or POOL_GEN-guarded); to-end storage ranges (`room` stops at the
      window, `resolve` backs every granule of the widened range); the resolve fast-path cache (stores window /
      bound-granule spans; granules are only released with their pool, which bumps POOL_GEN); the recorder does
      not disable set reuse. Task shader bindings: support, cp_c0, cp_c3, cp_c4 (uniform), cp_s0/cp_s1 (storage
      from c0+412/+416), `mesh_draw` (the staged {count, first} record). No textures.
      Open lead: guest-timeline frees (`pool_del`, texture destruction) defer with `defer_after_use` against the
      last *submitted* fence, while replay of already-recorded command streams can lag behind the guest.
      Next: a lock-free, fixed-size per-draw descriptor-address ring for task/mesh draws (no allocation, no mutex)
      so the fault report names the binding without changing timing.
- [ ] **SONIC-SMASH** (2026-11-25, `docs/waves/SONIC-SMASH.md`, **accepted** after an audit fix; all on GPU 1). Audit:
      3D twin, vpool refusal and the Windows budget safe; MEDIUM fixed by the lead: on Linux a guest commit is only an
      `mprotect`, so subtracting committed bytes from resident+swap could keep the prewarm budget from ever tripping
      (OOM risk) — the guest subtraction is now Windows-only (`pipe.rs` `engine_private_bytes`). LOWs recorded: a 3D/cube
      twin copied in `sub.pre` shows the previous submission's content if rendered and sampled in one submission; an
      unsupported 3D format is re-queried every submission; an aligned unmap after a refused one in the same batch is
      not applied (pre-existing); budget checks walk the guest ranges per pipeline: Shadow 29.99 of 30
      FPS, red lines 218 -> 1 (the blacklist notice): `SXSG-B01` is the game's own unmap passing 64 KB tile counts as
      byte offsets (refused as before, now logged once per pool, no rebind for refused requests); texture 519 gets a
      one-slice 3D twin. Sonic 31.5 FPS, Green Hill. Smash 58.15 of 60, frames > 50 ms 117 -> 18, worst 830 -> 271 ms:
      the stutters were mid-match pipeline compiles — prewarm's 2 GB budget counted the guest's own memory growth
      (fixed: subtracts guest heap + physical maps); 874 of 1,712 pipelines still prewarmed, 18 hitches left.
      Lead read all three sheets: in the final windows Shadow and Sonic stand still (route input ends earlier; timers
      run, rings collected before) — controllability over the window is thin evidence. Open: Smash prewarm budget
      sizing, Smash audio underruns (17 over the run), repeated-match memory, Shadow/Sonic routes that keep moving.
- [ ] Other failing titles one at a time, each ending with a fix and its run: mkw180 (task/mesh fault, race stability; GAR-5), plza (cube mismatches, pacing), mk8d
      (stutters, memory), shadow / sonic (resource diagnostics, blacklisted pipelines), smash (pacing)
- [ ] Blocked titles: oot (native NDVE stays off; submission-4764 fault), violet (first-run progression, display reset).
      2026-11-25 OOT-PIPE (parked after one run): **the `d15370a382630d4e` compile no longer hangs** — made in ~70 ms
      (likely a pipeline-cache hit), 1,316 presents, title screen drawn (`build/play/20261125-084021-oot-pipe-base`).
      Owed: a cold-compile timing and the menus toward first gameplay. Violet: relink interrupted
      (`buildIncomplete: true`), its scenario needs a ~10 min fresh-save route.
- [ ] Final pass: every scenario, one run each

## Execution update — 2026-11-23, thermal monitoring (history)

**Reference-alignment implementation update:** session `ses_df6763ff3ffey6Q3EHUCcHhGwN` wrote source corrections
and CPU regression sources; reviewer `ses_df650e263ffe4Dd0lemSXGP0HS` rechecked GAR-1/2/3/4/6 and GAR-R1 closures.
GAR-5 is an open, separable existing raw-writeback defect, not a passing ignored test. Reports:
`waves/GPU-ALIGNMENT-PATCHES.md` and `waves/GPU-ALIGNMENT-REVIEW.md`. Candidate is accepted for gated CPU compile/test
only; no compilation, tests or deployment yet. Live CSV header928/rows930 mismatch and another session's
four-worker Leonida build block execution. Owner was asked for a fresh `docs/cpu_reading_live.CSV`; only the old
file is currently present. No implementation/review agent or owned workload is running; native NDVE/GPU hold stays.

**Post-reboot planning update:** the owner reported a hypervisor-error crash, disabled an unspecified Windows
feature and restarted. Session `ses_df69d14e5ffemcb1w3x2275zNt` completed the resumed source-only reference review:
[`waves/GPU-REFERENCE-PLAN.md`](waves/GPU-REFERENCE-PLAN.md). Lead reviewed the report and primary source anchors.
First proposed implementation is exact operand/view resolution plus a prepared private NDVE shadow transaction;
no patch or execution was performed. No external package is proven missing. GPU/build holds remain; exact crash
causality and postboot telemetry are unverified. Planning agent is complete, with no owned workload running.

**11:05 update:** the subsequently authorized Wonder rebuild/run stopped before creating any workload child:
CPU package 91 C at preflight, then lead verified advancing 93–95 C readings. A separate OpenCode session was
running a 12-worker Leonida shader/build pipeline. This session did not terminate it. Wonder artifacts, library,
saves and shared stops are unchanged; no gameplay validation occurred and no retry is queued. Agent session
`ses_df748c0d1ffeNBIDicHO542s0O` is finished; report `waves/THERMAL-WONDER.md`. Thermal/concurrent-workload review
is the active blocker; earlier build completion below remains valid.

This update supersedes the historical active-lease and baseline statements below. Current source baseline is
`143515097a0fa134c6fc4be839971692a39ac4de` plus preserved extensive dirty/untracked work. **Owner hold on games
and GPU workloads remains active.** A separately authorized monitored production release rebuild is now complete;
that exception is consumed. Current incident status is `waves/THERMAL-INCIDENT.md`.

| Wave | Session / state | Scope | Lead result / remaining work |
|---|---|---|---|
| THERMAL-HWINFO | `ses_df748c0d1ffeNBIDicHO542s0O`; complete, accepted monitoring/CPU-test scope | CSV source/snapshot/verification scripts, harness provider wiring, idle regressions, ignored local monitor config, `waves/THERMAL-HWINFO.md` | 37 focused passed; full Python 157 passed / 1 optional skip. Actual advancing HWiNFO feed verified at 50–52 C. Lead source/test/evidence review complete. Existing pending GPU-stop journal retained. Production deployment and GPU verification remain blocked by owner hold. |
| THERMAL-BUILD | Same session; complete, deployed and independently verified | Build script Jobs/staged promotion, watched build supervisor/provenance, CPU-idle tests, `waves/THERMAL-BUILD.md` | Owner authorized build only. New `dist/nxrs` contract 2 and four artifact hashes verified; CPU/GPU peaks 68/61 C across 282 observations. 20 supervisor tests passed. Corrected ownership and completion-ordering failures preserved in history. Root target removed; one 249.7 MiB prior release retained. Game binaries unchanged; game/GPU hold and stops remain. |

No active agent or compiler/GPU lease for these assignments. Agent final read-only census at 10:22:52 local found
no matching worker processes; owner HWiNFO PID 27844 remained running. Lead independently compared deployed
hashes and confirmed root target absent. No commit or production-save change.

## 1. Baseline and acceptance target

- HEAD: `7688e33ef5ef47e64322c7aed0f84c471e9c8b99`; extensive pre-existing uncommitted work, preserved.
- Last measured candidate library: `target/OOTWAIT/release/nxfront.lib`, SHA-256
  `6827ce497d42a30b199ae82a659666330ca9390dd03afd8977ba28f43ba83895`, recorded in
  `build/HARNESS3/dkb-fixed/link.json`. Exact build-completion time was not recorded; do not invent one.
- Last checks: graphics 95 passed / 3 ignored; Python 34 run / 1 optional skip; release front built.
- Evidence: `build/HARNESS3/outcome.json`, `build/NDVE/validation.json`, `build/OOTWAIT/investigation.json`.
- **GPU gate blocked:** `build/HARNESS3/GPU-STOP.json` records the MKW reset at 13:57:10. No GPU lease is granted
  initially. No baseline/candidate re-run, replay, or GPU test while that gate is blocked.
- Target: each owned title reaches first controllable gameplay with correct readable rendering, target-rate pacing,
  acceptable audio/memory, no fatal/device loss and no unexplained skipped work/resource errors in the declared window.
  Short gameplay acceptance does not certify a whole story/board/minigame. Diagnostic profiling is followed by an
  uninstrumented acceptance run; unknown/missing evidence never passes. No all-library pass currently exists.

## 2. Ordered work packages

| ID / priority | Specialist and deliverable | Dependencies | Exit evidence |
|---|---|---|---|
| **DG-01 / P0** | Graphics: offline MKW fault analysis; distinguish descriptor/resource lifetime from OOB arithmetic; fix a demonstrated invariant or add a bounded discriminator | Retained HARNESS3 fault, no GPU | Source-backed causal chain or narrowed unknowns, meaningful CPU regression, exact next GPU discriminator; independent audit before resumption |
| **DH-01 / P0** | Harness: enforce persistent fault-stop across generic scenario entrypoints; reliable stop/cleanup and provenance | Protocol; current reset evidence | Failure-injection tests for latch/refusal, cleanup and save restoration; old fault evidence retained; no game needed |
| **DS-01 / P1** | Shaders: resolve NDVE eight-versus-sixteen-product rounding contract against retained translation and reference; keep replacement disabled | CPU/offline evidence; no GPU needed for initial work | Explicit arithmetic target, adversarial CPU oracle, source/SPIR-V derivation; no unsupported console-equivalence claim |
| **DV-01 / P1** | Runtime/verification: resolve the pre-existing public raw-pointer clippy blocker under its own narrow lease | Recorded `rt.rs:119` diagnostic; no GPU | Correct ABI/safety contract and targeted regression as warranted; graphics clippy can actually reach the changed crate; no blanket lint suppression |
| **DG-02 / P1** | Graphics: DKB first failing render stage—geometry outputs, attachments, lighting and final compose—using retained captures before another game run | DG-01 review; existing DKB captures; future GPU grant for replay | First divergent producer/consumer demonstrated, regression fix, same-state visual comparison, eventual input-responsive scene |
| **DS-02 / P1** | Shaders/graphics: OoT compilation and NDVE integration | DS-01; arithmetic + resource/layout preflight; GPU gate | Compiler blocker removed or certified replacement; actual guest layout/bindings, sampling and shadow-frame comparison; no skipped convolution/fake fence success |
| **DG-03 / P1** | Graphics: MKW haze and CPU pool/descriptor cost | DG-01 corrective evidence and reviewed GPU resumption | Matched-state correctness and performance runs; no reset, no unexplained skips; native-rate usable race |
| **DR-01 / P2** | Runtime/OS: title diagnostics, audio and progression regressions only where attributable | Named game findings from DG/DS | Minimal ABI/state/service regression; input/audio evidence; no speculative service-success overrides |
| **DC-01 / P2** | Campaign operator: affected-title regression then remaining library sweep | Corrective waves accepted; GPU gate reopened for specific runs | One guarded title at a time, visual review, complete telemetry window, saves/cleanup; per-title pass/fail/unknown |
| **DA-01 / P2** | Fresh audit: reconcile implementation/acceptance with outstanding port parity | Wave reports and campaign evidence | Findings document; every claimed completion tied to evidence; unresolved items remain open |

### Immediate execution sequence

1. DG-01 offline graphics wave; lead tests/review. Diagnose the captured invalid read before any GPU experiment.
2. DH-01 harness wave; lead failure-injection tests. Ensure another entrypoint cannot bypass the retained fault stop.
3. DS-01 arithmetic wave; lead CPU/offline checks. Separate an exact translated contract from an approximate reference.
4. Fresh audit of these patches and evidence; return defects to their original agents.
5. Decide next wave from findings. A successful CPU wave is not automatic permission to reopen the GPU gate.

Each subsequent package is split into a small diagnosable wave with its own file table and explicit leases. Runtime,
launcher or unrelated shader modules are not assigned merely because they are in the worktree.

## 3. Library acceptance backlog

| Title/group | Current unresolved evidence | Next acceptance action after relevant fixes |
|---|---|---|
| DKB | Black world/HUD only; 20.845 FPS; 30 window skipped draws in latest profiled run | Isolate first bad render stage; matched scene, then uninstrumented control test |
| MKW | Direct mesh invalid read/reset despite robustness2; earlier haze/~6.6 FPS and blacklists | Resolve fault before GPU reuse; resource trace then rendering/performance |
| OoT | Driver compute call `d15370a382630d4e` does not return before bounded shutdown | Arithmetic/preflight + pipeline solution; first gameplay remains owed |
| MK8D, Arceus, Z-A, Shadow | Specific visual fixes verified; residual shader/resource diagnostics | Recheck affected scenes on final build; classify/fix remaining diagnostics |
| Jamboree | Plaza progression fixed; 36 red diagnostics | Short controllable plaza verification and diagnostic closure |
| Smash | Gameplay but 56.105 FPS/39 stutters; longer memory evidence missing | Same stage/opponent pacing comparison; steady-state memory test if still indicated |
| Wonder | Blacklist, loading-memory trend, underrun and incomplete window | Complete declared gameplay window; separate loading from sustained growth |
| Anime Girls | Banding, no trustworthy console/reference comparison | Matched reference or demonstrated shader defect; no global dithering workaround |
| Sonic Generations | Gameplay historically reached; tint not certified corrected | View current scene and shader/color evidence |
| Violet, Beach Bounce and remaining inventory | Historical runs, no current clean-library certification | Enumerate `library_play.py`/campaign inventory and run short acceptance after shared fixes |

## 4. Active leases and wave ledger

Global compiler slot: **DG-02 agent, source-fix lease**. GPU slot: **NONE until a concrete correction passes CPU review; DC-02 attempt remains consumed**.
Active subagents: **DG-02 owns DKB through concrete correction**. No game/claim/compiler currently remains.
Lead owns `AGENTS.md`, this plan, `31-DELEGATION-PROTOCOL.md`, and current-summary sections of `PORT_PLAN.md` /
`INTERFACES.md`. Agents own only their assigned wave record and implementation paths.

| Wave | Session / state | Writable scope | Compile / GPU grant | Lead result / next action |
|---|---|---|---|---|
| DG-01 | `ses_e00753fb0ffePfUHwApE6hTWL9`; **accepted CPU/reviewed diagnostic scope** | `exec.rs`, `lost.rs`, `lost_bindings.rs`; wave record/evidence | Lease released; GPU NONE | Lead graphics **107 passed / 3 ignored**. Audit recheck closes A01-1 and A01-2. Cache evidence survives production transitions; setup-span/explicit-marker selection preserves relevant draws. MKW cause and device behavior remain unproven |
| DH-01 | `ses_e00679dc8ffeSxuFrY62kiMmkn`; **accepted CPU/reviewed scope** | `run_game.py`, new `gpu_stop.py` / `test_gpu_stop.py`, wave record/evidence, seeded `build/GPU-STOP.json` | Lease released; GPU NONE | Lead Python **64 run / 1 optional skip**; 30 new failure-injection tests. Audit no blocking finding. Persistent latch active; documented OS/successor limitations retained |
| DS-01 | `ses_e005ca25bffe0qKZI5N7jDm3rs`; **accepted CPU/offline/reviewed scope** | NDVE prototype/oracle/contract tests/ignored GPU expectations and shader comments; wave record/evidence | Lease released; GPU NONE | Lead graphics **105 passed / 3 ignored**; symbolic 128-output ordered 16-product trace and offline SPIR-V checks pass. Audit no blocking finding. GPU/guest parity unproven; replacement off |
| Audit-01 | `ses_e004e33b2ffek9Z6WAgDtzmPF4`; **complete, findings closed** | `docs/waves/Audit-01.md` only | Lease released; no Cargo or GPU | Two initial P2 DG defects returned and corrected; recheck found no remaining actionable defect in scope. DH/DS CPU/offline dispositions stand |
| DV-01 | `ses_e0010c591ffevWw2qVdzuhnTNr`; **accepted CPU/doc/reviewed scope** | `rt.rs`, `image.rs`, `shot.rs`, `nvn/tex.rs`; queue unchanged; wave record/evidence | Lease released; GPU NONE | Runtime **45 + 1 doc**, graphics **116 passed / 3 ignored + 2 doc**. Both clippy commands exit 0 with baseline warnings. Failed readback retains pending staging and cannot produce successful capture; Audit-02 no introduced blocker |
| Audit-02 | `ses_dfff69fb9ffeE2MBrmexgS9dsR`; complete | `docs/waves/Audit-02.md` only | Lease released, no compiler/tests/GPU | Accept DV-01 scoped correction. Separate baseline P2 debt: partial allocation cleanup (`scale.rs`/`vk/mod.rs`) and crop-end overflow (`shot.rs`) |
| DG-02 | `ses_e00753fb0ffePfUHwApE6hTWL9`; **accepted CPU/reviewed diagnostic scope** | `exec.rs`, `render_chain.rs`, `image.rs`; wave record/evidence | Lease released; GPU NONE | Lead **123/3**, Audit-03 closes A03-1 after actual owner-promotion regression. Current DKB causal fix remains open; bounded discriminator technically ready |
| Audit-03 | `ses_dffd66cafffeXYIGYnCp0WM0HO`; complete, A03-1 closed | `docs/waves/Audit-03.md` only | Lease released; no compiler/tests/GPU | Second recheck accepts immutable creation provenance and supported diagnostic scope; no GPU authorization by reviewer |
| DC-02 | `ses_dffa6ce08ffeUQz6oFaYGobfFc`; attempt consumed; **recovered/closed** | Own evidence/recovery scripts and staged save only; originals read-only | Lease released; GPU NONE; no retry | DKB exit 0, 165.5 s, no reset, frame 5716 / seven completed raw files. Clock defect preserved historically and corrected for future code; **5 recovery tests passed**. Staged save restored/verified across 8 files, post-run state retained separately; originals/latches/receipts unchanged |

### DC-02 lead resumption decision (one attempt)

Purpose: distinguish missing depth/geometry coverage from absent later colour production using the newly audited
actual-view and immutable-backing evidence. Retained 439 PNGs cannot answer this; they omit depth/raw HDR and predate
subsequent fixes. This is a new evidence discriminator, not a cooldown-only repeat or an MKW retry.

Proposed scope: one DKB process, 170 s ceiling, one gameplay dump frame, selected passes 18/27 (roles verified from
concurrent metadata, never assumed), extents 1440x810/2880x1620, 16 copies/64 MiB payload maximum. Disable legacy PNG
and texture dumps; preserve rendering options and blacklists. Source copies and SHA-256 save/cache provenance,
exclusive guard, no overlapping builds, first fault stop, no automatic retry. The lead must record candidate hashes,
exact command, archived shared latch and bounded lease before the driver may start. Restore a shared stop after
the attempt even if it succeeds; original HARNESS3 latch stays untouched throughout.

**Authorized by lead after the above gates, 2026-11-21, candidate verified at 18:43:44 -05:00.** Release build
`cargo build --release -p front --jobs 4` completed successfully in 48.77 s; isolated relink completed. Library
SHA-256 `f05e631ccc1731370e6b407258c731435e38893acede3ad5fdb098487100984a`, DLL
`1a4679a6be50c4bc5b395550069c5fdd19233171b86db34cbedf3b5bc9d5744d`. Full decision and identities:
`build/DELEGATION/DC-02/lead-authorization.json`. Exact lead command, cwd `D:\Projects\RecompLauncherEngine`:
`py D:\Projects\RecompLauncherEngine\build\DELEGATION\DC-02\prepare.py run --receipt D:\Projects\RecompLauncherEngine\build\DELEGATION\DC-02\lead-authorization.json`.
Only this validated process redirects the shared pending-journal lookup; the durable root pending marker blocks
fresh generic runners even if the operator dies. After the attempt, shared STOP is reinstated and no further GPU
grant exists. MKW is not part of this resumption. No automatic second attempt if capture is missing or inconclusive.

### Remaining-work checklist (current continuation)

- [x] DV-01: runtime raw-pointer contract and blocked lint gate; readback lifetime correction CPU/doc-tested and audited.
- [ ] DG-02: isolate DKB's first incorrect render stage; correct a demonstrated defect.
- [ ] DS-02: guest tensor layouts, bindings/residency/alias checks and full-graph preflight, replacement still off.
- [ ] DG-03: MKW mesh resource/address fault, then haze and CPU-side costs.
- [ ] Independent audit and closure of blockers for each new corrective wave.
- [ ] Explicitly reviewed, bounded GPU resumption; preserve fault history and stop on any new loss.
- [ ] Corrected NDVE GPU parity and actual guest-frame shadow comparison before replacement enablement.
- [ ] DKB/MKW/OoT first controllable gameplay with correct visuals and complete telemetry windows.
- [ ] Remaining library shader/resource, pacing, audio, memory and colour findings (section 3).
- [ ] Affected-title regressions and full remaining inventory acceptance, including save/cleanup audits.
- [ ] Port-parity and launcher/package acceptance reconciliation; current wave/status documentation.
- [ ] Separate Audit-02 baseline debt: partial-allocation cleanup and screenshot crop-end overflow.

### Corrective-work rule after DC-02

For unresolved titles, diagnostics are inputs and cannot complete a wave. DG-02, DS-02 and DG-03 must identify a
specific source defect, implement and CPU-test the correction, then proceed to a guarded game/GPU verification when
safe. A report that only proposes another recorder, probe or evidence run is returned unless a genuinely external
blocker makes source correction impossible. Reviews focus on correctness of the fix, not iterative refinement of
diagnostic tooling. Current priority is DKB correction from the already captured frame-5716 raw chain, followed by
OoT integration and the MKW mesh fault.

### Gate and send-back record

DG-01 CPU acceptance and independent review completed; GPU/live gates remain open. The graphics clippy dependency
blocker (`src/runtime/src/rt.rs:119`, `not_unsafe_ptr_arg_deref`) is pre-existing and outside DG-01; it remains an
explicit blocked gate, not a clean lint claim. Each wave records its file table, exact gates and eight report headings.

Audit-01 send-back: A01-1 evidence must live with cached descriptor identity across compute and uncacheable
interludes; A01-2 selection must preserve explicitly reported markers and draw/setup associations despite pre/main
numeric reordering, with explicit capped omissions. These are diagnostic defects, not evidence of MKW's cause.
Original agent corrected both; lead full graphics suite passed 107/3; independent reviewer closed both IDs.

### First execution cycle outcome and next dispatch

- Protocol and plan are in force through `AGENTS.md`. Three implementation agents were run serially, followed by
  an independent audit, original-agent send-back, lead test rerun and independent recheck.
- Accepted uncommitted work: DG-01 bounded mesh-binding discriminator; DH-01 persistent generic-runner stop;
  DS-01 retained-Vulkan 16-product prototype contract. None is a clean-game or GPU-parity certification.
- Latest lead commands (cwd `D:\Projects\RecompLauncherEngine`): `cargo test -p graphics --lib --jobs 4`
  with `CARGO_TARGET_DIR=D:\Projects\RecompLauncherEngine\target\OOTWAIT`: **107 passed / 3 ignored**;
  `py -m unittest discover -s scripts -p "test_*.py"`: **64 run / 1 optional skip**. No GPU tests were executed.
- Offline shader validation passed in DS-01. Graphics clippy is still blocked/unassessed by the pre-existing
  runtime diagnostic; DV-01 owns that debt. No new release build/relink, commit, push or GPU resumption occurred.
- Next dispatch: DV-01 CPU-only lint/safety-contract blocker, then DG-02 retained-capture analysis and DS-02 guest
  layout/preflight in separate leases. DG-01's proposed mesh discriminator is reviewed but **not authorized to run**;
  any future GPU slot requires the explicit resumption entry, finite watchdog and preserved fault history in protocol §3.
- Remaining title outcomes are unchanged by this offline cycle. Both `build/GPU-STOP.json` and
  `build/HARNESS3/GPU-STOP.json` remain active. No queued package is running in the background.

## 5. Completion and handoff

An accepted wave records scope, tests, build identity, inspected artifacts, open gates and the next owner. A clean
game needs visible correctness and control evidence, not just a synthetic test or survival with blacklisted draws.
No commits/releases were requested. Every session ends with actual active-agent/process/claim state and retained
GPU-stop state; queued work is not described as running in the background.
