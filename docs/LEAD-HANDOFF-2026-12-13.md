# M5 lead handoff — nxrs · 13 December 2026

**Resume from `nxrs-ios-launcher` on `gameplay-harness`.** `nxrs` is a different
checkout of the same repository, on `macos`. All paths below are relative to
`/Users/chris/Projects/`. This is a lead reconstruction from wave records,
reports and local files. The original agents are inactive. No fresh-agent
investigations or independent hypothesis reviews have been completed.

## Reviewed restart point — read before the historical notes below

Use the [integration lead record](../../nxrs-ios-launcher/docs/LEAD-HANDOFF-2026-12-13.md)
at `b6cdba5`. Engine review commit `271b75ea31a47976564b328118a2d53420ab698c`:
[Sonic](../../nxrs-ios-launcher/docs/SONIC-HANDOFF-2026-12-13.md),
[NSMBU](../../nxrs-ios-launcher/docs/NSMBU-HANDOFF-2026-12-13.md),
[Odyssey](../../nxrs-ios-launcher/docs/ODYSSEY-HANDOFF-2026-12-13.md).
These are sibling worktree links. In this checkout use e.g.
`git show 271b75ea:docs/SONIC-HANDOFF-2026-12-13.md` if the sibling is absent.

Under `/Users/chris/Projects` before this reference update: `nxrs` macos `e4d286d`
one ahead; `nxrs-ios-launcher` gameplay-harness `b6cdba5` 227 ahead of `d0849db`;
`nxrs-ios-ipa` IOS-IPA `5653748` one ahead; `nxrs-mobile` main `6e73dc5` no remote.
`nxrs-nsmbu-rt` NSMBU-RT `0bd2e0a` and `nxrs-sxsg-pack` SXSG-PACK `f2fec87`
are unmerged (43 and 38 branch-only commits). Only Sonic's `src/launcher/tests/programs_mac.rs`
was dirty. No active conflicts. IOS-IPA preview conflicts in `docs/LAUNCHER_CONTRACT.md`,
`src/front/adapter/ios_pad.m`, `src/front/src/window_macos.rs`, `src/runtime/src/macos.rs`.
The prior lead and three investigators are done; the idle NSMBU agent retains ownership.
No hardware release. Preserve `/Users/chris/Projects/m5-recovery-20261213.mNFrFM`.

1. From Projects run `git -C nxrs worktree list`, `git -C <checkout> status -sb`
   and `git -C nxrs rev-list --left-right --count gameplay-harness...origin/gameplay-harness`.
   Confirm ownership, mobile remote and separate push authority before publishing.
2. After exclusive allocation and isolated setup in the integration lead record,
   run `cargo test --test programs_mac play_stop_and_reopen -- --ignored --nocapture`
   in `nxrs-sxsg-pack/src/launcher`. `build/sxsg-w3/primary-ready/track.log` ends
   before reopen and Stop. Verify those and normal focus. Shadow `094804` ends at
   401.1 s; compare full windows against `114813` (25.3 FPS, pool sync 30.91 ms).
3. Verify binary identity before NSMBU Handheld calibration and matched Docked.
   In RT, `python3 -B scripts/play_device.py nsmbu <copied-title-folder> --route device_menu`
   analyzes a matching new capture. `build/play/rt1/base-docked` is internal only;
   94.06 render records/s does not establish source consumption or USB performance.
4. Odyssey `build/play/ios-first/normal.log` reached Start. With isolated state,
   trace A down/up via `NXRS_CONTROLLER_TRACE=1` and compare `NXRS_SHOTS` around
   confirm. No confirmed input failure. Live shader writes target the signed app;
   external `dmsh_xlate` is a second dependency. No gameplay acceptance yet.

## Historical pre-handoff state

| Checkout | Branch and last pre-handoff SHA | State |
|---|---|---|
| `nxrs` | `macos` · `27e0cea` | Reference checkout; do not build the current iOS engine here. |
| `nxrs-ios-launcher` | `gameplay-harness` · `2dc2454` | Integration. Includes Odyssey startup; ledger predates the Sonic audio recovery. |
| `nxrs-sxsg-pack` | `SXSG-PACK` · `f2fec87` | Unmerged. **Dirty** `src/launcher/tests/programs_mac.rs` after cancellation. Inspect `git diff` before touching it. |
| `nxrs-nsmbu-rt` | `NSMBU-RT` · `0bd2e0a` | Clean, unmerged. Latest portable engine linked locally; no matched hardware result. |
| `nxrs-ios-ipa` | `IOS-IPA` · `5653748` | Retain for native timing history. |
| `nxrs-mobile` | `main` · `86c02f4` | Separate Swift repo. Read its `docs/LEAD-HANDOFF-2026-12-13.md`. |

Start with `git -C nxrs worktree list` and `git -C <checkout> status -sb`.
Use each wave's own `docs/waves/` and ignored `build/` evidence. Neither the
wave files nor the logs are guaranteed to exist in integration. Preserve all
worktrees, builds, hidden generations, backups, settings, saves and original
NSPs. No automatic cleanup, resets or pushes. Check free space before building.

Read `AGENTS.md`, `docs/31-DELEGATION-PROTOCOL.md`, the architecture guide
and integration `docs/32-REMAINING-WORK-PLAN.md`. One title per owner; assign
the physical iPad and Mac GPU explicitly. Coordinate shared changes to
`src/os/src/media/sink.rs`, FS, front and the harness before merging either
wave. Re-run affected suites, inspect sheets and anomaly timelines, and take
independent quiet-machine measurements before accepting. Use only original
NSPs and configured output paths. No real-save runs or switch-off controls.

## Sonic X Shadow Generations — W3 still open

Read `nxrs-sxsg-pack/docs/waves/SXSG-PACK.md` from the top, including the
send-back evidence. `build/sxsg-w3/` contains migration, publication and
launcher evidence. Real output: `~/games/SONIC X SHADOW GENERATIONS [01005EA01C0FC000]/nxrs/`
under the title's `01005EA01C0FC000v0US`-suffixed directory. Preserve the
active app, legacy `_build`, and all four observed `.nxrs/` generations.

- W0–2: protected baselines and migration rehearsal. P0 is selection plus
  Shadow; P1 is Sonic. Both use P0's save owner. Keep both legacy save homes.
  No identical RomFS files across the two trees. P1's ~12 GiB is game content;
  the old ~1.4 GB build cache belongs outside the signed app.
- W3: one signed Mac app reached both games. Strict signing, real launcher
  import, Play/Stop, settings and save lookup passed on an earlier generation.
  Do not transfer that verdict to the latest publication.

Evidence: `nxrs-sxsg-pack/build/play/20261213-<time>-sxsg-*/`, especially
`report.md`, `run.log` and `sheet-*.png`. Preserve frozen references.

| Run | Observation |
|---|---|
| `084807` / `085556` | Legacy Shadow 21.3 FPS, 41 underruns; Sonic 21.9 FPS, 5 underruns. |
| `101438` | Managed Sonic 24.8 FPS, 3,745 underruns, 214.6 s slowed. |
| `113839` | Sonic 43/43 steps, 30.3 FPS at 226–270 s, one underrun, 0.5 s slowed. Non-child exit `-1`; verify successor exit independently. |
| `114813` | Shadow 37/37 steps, 25.3 FPS at 348–420 s, seven underruns, 0.8 s slowed. Longer window than the earlier 28.9 FPS report. |

P1 guest objects matched. RunningBoard suppression after ~30 s coincided
with priority 31→20, wake gaps ~18 ms against 15 ms runway and queue drain.
UserInitiated alone failed. `87b610d` added LatencyCritical during playback;
the trace recovered ~3 ms gaps. `105722` and `112858` were off-route; do not
use their FPS. The later on-route result supports the fix, not audible quality.

**First check:** inspect the dirty launcher test and compare `dbf6011`,
`b1f7ad7` (primary-loader dispatch) and `f2fec87` (RomFS staging) with the
published generation. Those later changes postdate the measured routes.
Check `src/cli/src/mac_publish.rs`, `src/os/src/services/oe.rs` and
`src/launcher/tests/programs_mac.rs`. With an unlocked console verify Finder
foreground activation, successor PID/control socket, Stop, reverse handoff,
locks and interruption recovery. Use the wave's protected `sonic-mac` and
`shadow-mac` commands, isolated `NXRS_DATA_DIR` and external
`NXRS_TEST_PROGRAM_SAVES` environment, not `--real-save`. Recheck signatures,
write locations and original inventories. Shadow player/foreground visibility
and texture-356 errors predate packaging.

Do not accept W3 on FPS alone. W4 transactional updates/relink and warm builds,
W5 iOS dual linking (1,558 overlapping symbols), W6 bounded same-process
0→1→0 teardown and W7 physical gameplay/save/restart/soak remain open.

## NSMBU — RT1–9 incomplete

Read `nxrs-nsmbu-rt/docs/waves/NSMBU-RT.md` and `build/play/rt1/`.
`base-docked/device-report.json` and `device-sheet.png` show five checks,
walking and jumping in Acorn Plains-1: **15.56 FPS**, 441 intervals, p95
93.91 ms, 94.06 render records/s vs 200 required. Handheld `hh-interrupt`,
`fix-hh`, `fifo-hh` and `batch-hh` are interrupted or off-route. The earlier
16.98 FPS combined run was launch-relative. None establishes sustained 60 FPS.

Changes cover `src/os/src/sched.rs`, `services/audren.rs`, `media/sink.rs`,
`svc.rs` and `src/runtime/src/a32/portable/`. Worker waits improved in
calibration; cache-service cost alone could not explain the audio deficit.
`034061e` reduced the synthetic indirect loop 99.33→21.45 ms; the DSP fixture
moved 20.10→19.60 ms (`rt1/indirect-{before,after}.log:30–31`). Device DSP
was 7.72 ms in flyover versus 5.78 ms on the Docked course (5 ms budget). `0bd2e0a`
adds file-open markers, not readiness proof. Latest release suites: OS 258,
runtime 123 passed/one ignored, harness 33 passed.

**First check:** follow the mobile handoff for protected `device_menu`
calibration, then matched Docked/Handheld course captures and audio accounting.
Do not launch native macOS NSMBU for portable testing. Mac portable tests use
only `nxfront-portable`. Keep native IPA, internal portable and physical USB
results separate. Finish long stalls, graphics, sustained play, listening
and all conditional decisions in the wave checklist.

## Super Mario Odyssey — native A64 startup only

Integration `b461233` added native A64 layout/link/package support; `5007acc`
fixed endless `GetSharedFontLoadState` polling with the bundled Hind fallback.
See `docs/waves/IOS-A64.md`, `IOS-FIRST.md`, `src/runtime/src/ios_layout.rs`
and `build/play/{ios-a64-ipad,ios-first}/` in `nxrs-ios-launcher`.
Original NSP translated 115,558 functions without failures. Physical A14
reached animated Start twice; first present 4.832 s, 1,625 presents at
33.156 s, peak 859 MB. Simulator sampler limits blocked graphics.

**First check:** on the signed physical build verify input past Start,
movement, rendering, audio and save/restart with protected state. Trace shader
write `os error 1`, sampler capacity, unknown stages and missing glyphs against
captures. Never infer gameplay or portable A64 support from the menu.
