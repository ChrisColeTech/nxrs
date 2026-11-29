# 3DS-W5f - Sonic Generations 3DS: the scenario's timing, FPS toward 60 (D4), Moon's gray silhouette (D31)

Brief: owner via the lead, 2026-11-28. Base gameplay-harness `a33ce66`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W5f`, branch `3DS-W5f`. Title: Sonic Generations (3DS). GPU:
`NXGFX_GPU=1`. Base wave: `docs/waves/3DS-W5e.md`. Issue rows D4, D22, D31
(`32-REMAINING-WORK-PLAN.md`). Moon belongs to 3DS-MOON5: not run here.

## Plan

1. **Scenario off route** (`D:\Projects\RecompLauncherEngine\build\play\20261128-213943-lead-moon4-check`):
   settle what moved the title (a faster boot and an attract demo, or something else) from the
   run logs and one idle run, then a `[sonic3ds]` that presses Start soon after the title is up and
   A soon after the menu, with a route check right after Start; re-take the references from a run
   whose sheets are read.
2. **D4, the GX queue off the guest thread.** Today `TriggerCmdReqQueue` runs every GX command
   (command lists, transfers, copies, fills, DMAs) on the calling guest thread while it holds the
   core, so no guest thread runs while the GPU work is assembled, submitted and waited for. On the
   hardware the GPU runs beside the CPU and says it is done with an interrupt. The trigger takes
   the queued commands and hands them to a GX thread, which runs them in order and pushes each
   command's interrupt (P3D, PPF, PSC0/1, DMA) and signals the GSP event when that command is done.
   This is the PPF raised when the GPU work completes, for every command. `GSP3DS_GX_SYNC=1` keeps
   the old in-line path.
3. **D4, then the GX thread's own throughput**: the full GPU wait inside each transfer/read-back,
   the CPU texture copy and downscale chain, draw assembly; biggest first, by the profile.
4. **D31**: the draw-shape lines of `D:\Projects\RecompLauncherEngine\build\play\20261128-212855-moon3ds`
   around 220 s and the gpu3ds paths they take; a fix with a unit test if gpu3ds is the cause; a Moon
   run asked of the lead.
5. D22 if time remains.

## Expected files

| File | What |
|---|---|
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | `[sonic3ds]` steps and checks |
| `src/os3ds/src/services/gsp.rs` | the GX thread, interrupts at completion |
| `src/os3ds/src/hle.rs` | the GX thread's handle on the host (if needed) |
| `src/gpu3ds/src/{vk.rs,lib.rs}` | transfer waits, copies |
| `src/gpu3ds/tests/*.rs`, os3ds tests | tests for each |
| this document | plan, pinned facts, outcome |

## Pinned facts

- **The boot is not faster.** The title (logo over Press START) is up at ~8 s in the reference run
  `20261128-175630-sonic3ds` (shot `01-logos` at 8 s) and in the lead's run (`01-logos`, the logo
  still sliding in); the title's draws reach their steady 5124 per second at 8.3 s in both
  `191308` and `213943`.
- **The title has no attract demo within 45 s.** `20261128-214728-sonic-idle` (this worktree, the
  lead's MOON4 build, no input at all): the title holds from 8 s to the end at 45 s, no `CFL_DB`
  access, the same pass/draw counts every second.
- **What moved in `213943` were two inputs.** At 14.49 s the title did exactly what it does after
  Start in every other run (reads `/CFL_DB.dat`, re-creates it, loads the menu; passes 278, keep 98
  for one second: `191308` shows the same at 23.3 s, 1.2 s after its `press Plus`). At 18.50 s it
  re-opened `/CFL_DB.dat` and loaded Green Hill (20.5 s: 245 ms of pipelines), exactly the
  response to A on Play Game (`191308`: 73.4 s after `press A` at 72.3 s). No `ctl: press` before
  22.1 s and no pad detected in that run (no DualSense, XInput or WinMM line). The front end takes
  the keyboard only through its own window's key messages (`window.rs`: `WM_KEYDOWN` -> `keys::HELD`;
  Enter = Plus/Start, Space or X = A), so the likely source is keys typed while the game's window
  had the focus. The harness's `press Plus` at 22.2 s then fell on the stage's title card (no
  effect); the later shots are real play (the replay at 178 s moves Sonic).
- W6b's two off-route runs (`...-194223`, `...-194841`: the menu left for Green Hill at 31-35 s,
  `CFL_OldDB.dat` created) are the same signature (A on Play Game with no scripted press).
