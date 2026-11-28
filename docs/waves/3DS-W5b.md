# 3DS-W5b - First draw + gameplay: the APT wake, a priority-ordered core, the menu, audio, input

Plan: `docs/36-3DS-PORT-PLAN.md` §4-§6, §8 W5 row, §10 (R4). Base evidence: `docs/waves/3DS-W5.md`
(Sonic past the DSP, stops deterministically at the APT notification assert: thread 2 `ClearEvent
0x1007` at `0x44acb8`, `APT InquireNotification` -> 0, `svcBreak` at `0x45c824`, lr `0x44aea0`; the
FIFO `thread::Core` cut guest throughput and the DSP clock fell behind, 518 underruns in 13 s).
Brief: owner via the lead, 2026-11-28. Base `98e87ac`, worktree `D:\Projects\RecompLauncherEngine-3DS-W5b`,
branch `3DS-W5b`. Title: Sonic Generations only. GPU: `NXGFX_GPU=1` for every run. Evidence:
`D:\Projects\RecompLauncherEngine\build\DS\W5b\`. DLL: `build\DS\W5\sonic\sonic-w5.dll` (rebuilt
only if new hints are needed, through the harness's generate + compile as W5 did).

## Goal

1. Sonic draws its menu (sheets read; missing textures/broken parts named; only the gpu3ds features
   the menu hits are added, each named).
2. Audible audio: the title enables voices, non-silent samples reach the device (RMS, underruns).
3. The scripted hid input moves the title (W3-W5 left it unproven).
4. First controllable gameplay, short run.
5. An opt-in `--window` on the harness: both screens in a real window in the `front::ds` layout.

## Plan

1. This doc.
2. **The APT wake.** Probe the WaitSynchronizationN answer of thread 2 before `0x44ac78` (r0, r1,
   which object woke it). Read the title's handler (generated C, `code161.c`, `f_0044AE08`) for what
   each index means. Fix the real defect: in runtime3ds's wait/wake (a spurious index 0, a stale wake,
   a lost wake) or in os3ds's APT (a real notification source). No faked notification types.
3. **The priority-ordered core.** `thread::Core` serves the highest-priority waiting thread first
   (lowest number, as the 3DS kernel), round-robin (arrival order) within one level; priority read
   from the thread's kernel record at the time of the request. Unit tests for order. Re-measure the
   DSP clock (frames, underruns) against W5 run9.
4. Run Sonic; follow the next boundary toward the menu draw, audio, input, gameplay.
5. `--window`: a small Win32 window + Vulkan swapchain owned by the harness, placing both screens with
   `front::ds`'s layout math (no os3ds -> front dependency cycle: the harness binary depends on
   `front` only for the pure layout module, or the layout math is reached without the window crate).
6. Outcome below; checkpoint commits throughout.

## Expected files

| File | What |
|---|---|
| `src/runtime3ds/src/lib.rs` | wait/wake fixes (whatever the probe shows), the core's priority lookup |
| `src/runtime3ds/src/thread.rs` | `Core` priority-ordered |
| `src/runtime3ds/src/svc.rs` | wait answers (index semantics) |
| `src/runtime3ds/tests/*.rs` or unit tests | wait index semantics, core order |
| `src/os3ds/src/services/apt.rs` | notification path (only if the wake is genuine) + test |
| `src/os3ds/src/bin/boot3ds_os.rs` | probes, `--window` |
| `src/gpu3ds/...` | only the features the menu hits, each named |

## Pinned facts (sources)

- **WaitSynchronizationN** (Azahar `core/hle/kernel/svc.cpp` `WaitSynchronizationN`; 3dbrew `SVC`):
  `r0` ns low, `r1` handles, `r2` count, `r3` waitAll, `r4` ns high; out `r1` = index of the object
  that satisfied the wait. No object ready and ns 0: `0x09401BFE`, out -1. A timeout: `0x09401BFE`,
  index -1. A wake by a signal: `0`, the index of that object in the caller's list. The wait is
  satisfied only by an object in the list; nothing else wakes it.
- **Arbiter waits** (3dbrew `Multi-threading` §ArbitrateAddress, Azahar `address_arbiter.cpp`): a
  thread waiting at an address is removed from the arbiter's list when it wakes, by a signal or by its
  timeout (types 3/4 answer `0x09401BFE` on timeout).
- **APT events** (Azahar `core/hle/service/apt/applet_manager.cpp`; 3dbrew `NS and APT Services`):
  `APT:Initialize` returns the notification event and the parameter event; the applet manager signals
  the notification event only when it queues a notification (`SendNotification`: home button, power
  button, sleep query, ...), and `InquireNotification` answers the queued type. An application at
  start has a Wakeup parameter pending, nothing in the notification slot.
- **Scheduling** (3dbrew `Multi-threading`; Azahar `kernel/thread.cpp` `ThreadManager::PopNextReadyThread`):
  thread priority 0x00 (highest) .. 0x3F (lowest); the application core runs the highest-priority
  ready thread; equal priorities take turns in the order they became ready.
