# NSMBU-60 — what limits NSMBU on the iPad, and the route to 60 FPS

Branch `NSMBU-60`, base `3261bb0` (macos). Title NSMBU only. Deadline 6 h from
2026-12-16 morning. Ledger row NS1. Device: iPad 10th gen (A14, id
`A58B697F-574C-51F0-B418-632971705FC6`), exclusively this wave's.

## Starting facts (from earlier waves, not re-measured here)

| Route | Handheld | Docked | What the frame is made of |
|---|---|---|---|
| Portable / USB, interpreted A32 (NSMBU-SPEED2) | 31 FPS, p50 31 ms | 25.5 FPS, p50 38.5 ms | main guest thread 97% of a core; GPU 9.7 / 13.5 ms; audio 200 blocks/s |
| Native per-game app, 12 Dec engine (IOS-IPA 8k-8m) | 54-57 FPS | 43-47 FPS | serial chain: pool sync 1.2 + first-quarter translate 1.4 + GPU 10 (14.3 docked) + about 1 ms submission latency + game 1.3 ms; "probe stalls" 2-3 ms unexplained |

Reading: the native route is limited by GPU time and a serial CPU-then-GPU
chain (handheld 17.8-18.4 ms against 16.7), the interpreted route by the CPU
(it needs about twice the speed).

## Plan

a. Baseline the native per-game app on the current engine (relink from the
   original NSP, sign with personal team 68UXRFWBF2), same seeded course, both
   modes; record what the frame is made of.
b. True limits per mode: GPU ms against 16.7, thread loads, core placement
   (P or E cores), QoS and priorities. Cheap levers first.
c. USB route: native-speed game code from the drive (format 1 style signed
   libraries) versus a faster interpreter design; what iOS permits, with
   sources.
d. Docked: graphics savings (resolution, passes, clears, 60/30 pacing).
e. Build and prove the chosen route on the device; a change that moves
   nothing measurable is taken out.

Each step ends below with its decision.

## Step b (Mac side): the same portable interpreter on the Mac GPU

The lead asked for this while the iPad is locked. The simulator cannot hold the
renderer (`play_sim.py`: it stops at `nvnDeviceInitialize`), so the comparison
uses `nxfront-portable` (release, this worktree, `portable-runner`) on the Mac
with `play.py nsmbu` and the USB-export game folder, `NXGFX_GPU=0`, display
awake, no native macOS NSMBU. Run `build/play/20261216-105456-nsmbu`. The Mac
scenario is the fresh-save route, not the device's seeded save; map, course
and hop_1 shots are on route (distances 0.01, 0.068, 0.036). The file-select
shot is off route, so the tool marks the run OFF-ROUTE and its FPS "not valid"
as the scenario's stretch; the course frames below are in Acorn Plains-1 and are
read as indicative only.

Course window 172-185 s, 749 frames: FPS 57.8 mean (the Mac caps at 60), frame
p50 16.65 / p95 19.3 / p99 29.8 ms (a 1.4 s stall at 46 s elsewhere in the
run), GPU 4.98 ms, replay 1.56 ms, 146 draws, 73 passes, whole process
120-155% CPU. So on an M-series core the interpreted game code keeps 60 with
room, and the Mac GPU takes half the A14's GPU time. On the A14 the same
interpreter needs 31 ms in Handheld: the interpreter cost is real but it is
the A14's per-core speed (about 2x slower than the Mac) that puts it out of
reach, not a defect specific to iOS.

## Step c (preliminary): what iOS permits

No JIT: `MAP_JIT` needs the restricted `dynamic-codesigning` entitlement which
third-party apps cannot obtain; only a debugger attached (StikDebug style)
works, which the owner's rules exclude (see
[Saagar Jha, Jailed JIT on iOS](https://saagarjha.com/blog/2020/02/23/jailed-just-in-time-compilation-on-ios/),
[Play--CodeGen PR 34, iOS 26 JIT reports](https://github.com/jpd002/Play--CodeGen/pull/34),
[Apple, allow-jit entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-jit)).
Signed libraries inside the app container load (measured in docs/48 §1.2:
`dlopen` from `Documents` worked, from the exFAT folder `mmap` was blocked by
the file system sandbox).

## Log

* Device was reported locked (CoreDevice error 10003) at the start; waiting
  for it to be unlocked. Host builds (`nxrs-build`, `front` for
  `aarch64-apple-ios`) started in this worktree's own `target/`.
* 11:30 EST: still locked (40 min of retries). Built meanwhile, host only:
  `nxrs-build` and `libnxfront.a` (aarch64-apple-ios) at `685d710`'s engine
  (base `3261bb0`), and the native per-game app from the original NSP with
  `--sign 36ACEA57...` (personal team 68UXRFWBF2, profile found by the tool):
  `build/native-ios/New Super Mario Bros U Deluxe 0100EA80032EA000v0/` (`.ipa`
  2360 MB, `Payload/...app`). Not installed.
* Device recipe once unlocked (from NSMBU-RT-COURSE): process list, backup of
  Documents/Library/tmp, install in place, stage `nxrs-route-seed` into the
  app's tmp, launch with `DEVICECTL_CHILD_NXRS_TEST_ROUTE=seed-user1,...` and
  `NXRS_OPTIONS=docked=0|1`, copy the title folder, `play_device.py`.

## Decisions so far

* b (Mac): the interpreter is not slow on an M-series core (60 FPS capped,
  GPU 5 ms); the A14 gap is per-core speed and GPU.
* c (preliminary): no JIT. Candidates: (1) format 1 style signed per-game
  libraries copied from the drive to app storage at start (a mmap from exFAT is
  refused, a signed library in the container loads), which reaches the native
  engine's 54-57 / 43-47; (2) a faster interpreter, which two waves found
  near its floor. Native itself is under 60 (serial chain, GPU), so the graphics
  work of d is needed for either route. To be decided with device numbers.
