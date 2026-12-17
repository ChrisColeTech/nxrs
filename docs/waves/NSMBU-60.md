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

## Device session, 17 December 05:37-07:00 EST (iPad unlocked by the lead)

Engine `3261bb0` plus the doc commits (the QoS probe below was taken out; the
engine source is unchanged). Native app: `nxrs-build ... --target ios --sign
36ACEA57...` from the original NSP and the 1.0.2 update, personal team
68UXRFWBF2, with `--shaders-from` the Mac build's `_data` (the first build
without it imported no `shaders/live`: 1122 draws "skipped, no shader" and an
off-route run, so it was rebuilt and reinstalled in place). Launcher for the
portable runs: copy of the mobile project, same engine, own Derived Data
`build/dd-mobile`, strict signature check, personal team. Backups before
anything: `build/device-backup/` (native NSMBU, launcher, Odyssey data;
process list). Evidence: `build/device-runs/<label>/` (Documents or title
copy, `launch.json`, `device-report.json`, `device-sheet.png`). Seeded
Acorn Plains-1 route (`device_seed`, present 5841-6281, seed
`b1243a2c...` staged into the app's tmp before every run, consumed by
each). Sheets read: title, file, player, character, OK, map, course,
hop shots on route, same as the NSMBU-SPEED2 sheets.

### Step a: native per-game app on the current engine

| run | FPS (present Hz) | frame p50 / p95 / p99 ms | GPU mean | replay mean | blocks/s | dry / slowed |
|---|---|---|---|---|---|---|
| Handheld, cold cache (`nat-hh1`) | 49.3 | 16.6 / 18.6 / 168 | 9.25 | 6.4 | 200.1 | 0 / 0 |
| Handheld, warm (`nat-hh2`) | **59.99** | 16.57 / 19.1 / 28.0 | 8.62 | 3.17 | 200.0 | 0 / 0 |
| Docked 1080p (`nat-dk1`) | **48.06** | 20.3 / 22.9 / 34.4 | 13.76 | 3.26 | 200.0 | 0 / 0 |

The cold Handheld run lost its mean to five first-time pipeline compiles in the
window (`pipeline_ms` 116-639 ms on presents 5933-6036); a player meets them
once, the pipeline cache keeps them. Handheld native therefore holds 60: frame
p50 is the 16.67 ms refresh, GPU 8.6 ms, replay 3.2 ms, the rest of the frame
is the game's 1.3 ms and submission latency. Docked is GPU-capped: 13.76 ms GPU
plus the serial chain of about 6.5 ms (game, pool sync, replay and first-part
translation, submission) gives 20.3 ms. The main guest thread in the course is
on a core 54% and in waits 45% (a host-call wait of about 8.6 ms a frame, once
a frame), the replay/audio threads are idle most of a frame: the native
Docked frame is not CPU bound.

Decision a: native Handheld meets 60 on the current engine. Native Docked at
1080p does not (48 FPS).

### Step b: limits, cores, QoS

* Portable Handheld on this engine, as the baseline for the USB route
  (`por-hh1`, launcher, internal copy): 32.15 FPS, p50 30.5 / p95 33.3 /
  p99 36.0 ms, GPU 10.3 ms, 199.9 blocks/s, 0 dry. Unchanged from NSMBU-SPEED2.
* The Mac comparison above: the same interpreter keeps 60 on an M-series core.
* QoS: a probe (`pthread_get_qos_class_np` at guest thread start) showed every
  guest thread of the launcher at class `0x15` (QOS_CLASS_DEFAULT), not
  user-interactive. Raising them to `0x21` before they run (`por-hh-ui`): 32.83
  FPS, p50 29.8 / p95 32.8 / p99 35.2 ms against 32.15 / 30.5 / 33.3 / 36.0.
  That is +0.7 FPS, inside the 2 FPS run-to-run spread of earlier waves, so the
  change moves nothing measurable and **was taken out** (source restored to
  `3261bb0`). iOS exposes no core number to an app; the threads' placement
  was not measured, only their class.
* Docked limit: GPU time (see d).

Decision b: no cheap lever on the CPU side. QoS is not the cap.

### Step c: the USB route

Facts: no JIT (above). The interpreter is about 2x short of 60 on the A14
(32 against 60 Handheld, 25.5 against 60 Docked), found near its floor by two
waves (SPEED, SPEED2); a predecoded-block design was judged to save only the
per-word empty test; what is left is the indirect jump per instruction. The
native route proves that signed per-game libraries give 60 Handheld on this
chip. A signed library loads from the app's own storage (docs/48 §1.2:
`dlopen` from `Documents` worked) and not from exFAT (`mmap` refused by the
file system sandbox); the engine already has the kind-32 native start
(`hosted.rs` `KIND_A32`, `a32/code.rs` `dlopen`) and the portable package
already carries RomFS, ExeFS and the 155 MB of translated shaders in the same
layout as the native app's `_data`.

Decision c: the USB route to native speed is **format 1 style signed libraries
staged into app storage**: the drive package carries `code/main.dylib`,
`sdk.dylib` (322 MB, signed with the owner's team) beside the format-2 data; at
Play the launcher copies them once into `Library/Caches/<title>/<hash>/` (hash
checked, no re-copy), then starts kind 32 with that folder as the code folder.
The interpreter stays for packages without libraries. This is not built: it is
launcher (Swift, `nxrs-mobile`) work plus an exporter flag, it contradicts
docs/48A's "no extraction, no game files in app storage" rule, and it needs
the owner's decision on that rule. The staged copy costs 322 MB of device
storage and a few seconds at the first Play of a version. A faster interpreter
is not recommended: the evidence says it is at its floor, 2x short.

### Step d: Docked graphics (native app, same route)

| internal resolution scale | FPS | frame p50 / p95 / p99 ms | GPU mean | replay mean |
|---|---|---|---|---|
| 1.0 (1080p) `nat-dk1` | 48.06 | 20.3 / 22.9 / 34.4 | 13.76 | 3.26 |
| 0.75 `nat-dk-r75` | 54.74 | 17.9 / 20.4 / 35.4 | 10.14 | 4.03 |
| 0.667 `nat-dk-r67` | 55.53 | 17.7 / 20.4 / 26.0 | 9.67 | 4.57 |
| 0.64 `nat-dk-r64` | 59.35 | 16.5 / 19.0 / 35.7 | 8.64 | 3.70 |
| 0.6 `nat-dk-r60` | 59.72 | 16.6 / 18.7 / 34.2 | 8.40 | 3.69 |
| engine `dynamic_resolution=1` (min 0.6) `nat-dk-dyn` | 48.29 | 20.1 / 23.2 / 36.6 | 13.83 | 3.19 |

All on route (sheets read; the 0.6 picture is 1920x1080, softer, HUD and
geometry correct). Audio 199.8-200.3 blocks/s, 0 dry, 0 slowed in each.
Settings key `resolution=<scale>` (existing option, `NXRS_OPTIONS`).
`dynamic_resolution=1` did not lower the resolution (GPU unchanged): the
feature does not act in this build, which is a finding, not a fix.

Decision d: Docked at 1080p cannot reach 60 on this GPU with the frame as the
engine and game make it: the GPU alone is 13.8 ms against a 16.7 ms budget, and
the chain in front of it adds 6.5 ms because the game's next frame waits for the
previous frame's GPU result. It reaches 60 at an internal scale of about 0.64
(about 690p, upscaled to the 1080p output) where GPU time is 8.6 ms. What would
reach 60 at 1080p: overlapping the 6.5 ms CPU chain with the previous frame's
GPU work (then 13.8 ms would be the frame), which needs the game's fence waits
to be released earlier without letting the CPU overwrite data the GPU still
reads; this was not attempted (it is a correctness risk and a larger design),
or a cut of about 5 ms of GPU work (the full-screen passes follow the pixels,
IOS-IPA 8m). No engine change was built for Docked: the sound lever that exists
is the `resolution` setting, and picking a default is an owner choice.

### Step e: what is proven

* Native Handheld: 60 (59.99 Hz) on the course route, audio exact.
* Native Docked: 59.3-59.7 at resolution 0.6-0.64; 48 at 1080p.
* Portable (USB, interpreted): 32-33 FPS Handheld; not 60 and not reachable
  by tuning.
* No engine code is kept from this wave.

### Device state afterwards

Other apps seen on the iPad on their own at the start (Safari, LoadProbe,
Odyssey native, NxrsMobile, native NSMBU): data of NSMBU, the launcher and
Odyssey copied first, then each closed by PID. Two launches of the native app
started without the test route's environment (cause not found; the guard in
`build/run-native.sh` now ends any stale native process before a launch). They
ran 10 to 500 s on the app's own save and rewrote `user1/rp_savedata.dat`
(same size, new hash). The save was restored from the backup and read back
equal. `Documents/env.txt` of the native app held leftovers from an earlier wave
(`NXRS_KEYS` auto-presses, `NXGFX_LOAD_GUESS`, `NXGFX_FRAME_LOG`): it was
replaced by a one-line comment (original in `build/device-backup/`), which is a
change from how it was found. The launcher on the iPad is now this wave's Debug
link (same engine). The native NSMBU app is this wave's build, signed with the
personal team.
