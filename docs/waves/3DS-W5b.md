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
- **Events** (Azahar `kernel/event.cpp`, `WakeupAllWaitingThreads`): a one-shot event wakes the
  highest-priority waiter and is consumed; sticky stays signaled; pulse wakes all and resets.
- **Exclusive monitor** (ARM ARM v6 A2.9.3): an exception return (svc, interrupt, context switch)
  clears the local monitor; a STREX after one fails.
- **ARM shifts** (ARM ARM A5.1.7-A5.1.9): immediate LSR #0 / ASR #0 encode a shift by 32; TST/TEQ
  write no register; data processing with bit 25 set has no multiply/extra-load-store space.
- **GetSystemTick** (3dbrew `SVC` 0x28, Azahar `Timing`): the 268,111,856 Hz hardware counter.
- **APT ReplySleepQuery** 0x003E0080 (AppID, reply 0/1/2) and ReplySleepNotificationComplete
  0x003F0040 (3dbrew `NS and APT Services`): the application's answers to the applet manager.

## Outcome

### Built

Diagnosis and correction are kept apart; each item names the evidence that found it.

1. **The APT assert was a runtime3ds wait defect** (`svc.rs` 0x25). The probe (`wait answer`
   lines) showed thread 2's `WaitSynchronizationN [1007,1008,100b]` answering `0x09401BFE, -1`
   every ~43 ms with `ns 0xffffffff`: the N form's timeout is `r0` (low) / `r4` (high) in the kernel
   ABI, and runtime3ds read `r4`/`r5`, so the title's infinite wait (`r0 = r4 = 0xFFFFFFFF`)
   became a 4.3 s one, cut to 43 ms by the `/100` host scaling. The title's loop re-waits on
   index -1; W5's index-0 wake came from the same churn racing a lost-wake window. Fixed: timeout
   from `r0`/`r4`, negative = infinite; timeouts in real host time (the `/100` scaling and the 2 s
   cap removed); the check and the wait recorded in one step under the kernel lock (`park_wait`,
   `park_set`; W3's lost-wake window closed). APT needed no notification source and none was added:
   InquireNotification still answers none, the notification event stays quiet (test).
2. **Kernel wake rules** (`lib.rs`): a one-shot event wakes the highest-priority waiter only
   (it woke all); arbiter SIGNAL wakes only threads still waiting there, highest priority first,
   and a timed-out arbiter wait leaves the list (a stale entry used to wake the thread out of an
   unrelated later wait); DECREMENT_AND_WAIT_IF_LESS_THAN compares before decrementing (it
   decremented first) and the timeout forms answer `0x09401BFE`.
3. **Priority-ordered core** (`thread.rs` `Core`): highest priority first, arrival order within a
   priority; a running thread keeps the core between slices until a same-or-higher priority thread
   waits (`contended`), so the audio thread preempts at the next slice boundary.
4. **The exclusive monitor is cleared at every svc and slice start** (`svc.rs`, `run.rs`). With one
   core a thread cut between LDREX and STREX kept its reservation and stored over another thread's
   update: the GSP object's event field went to 0 (`ClearEvent 0x0` at `0x46dc74`, then err:f) in
   run2/run3; the NXRS3DS_WATCH run (run4) caught it.
5. **ARM interpreter defects** (`interp/arm.rs`, `interp/thumb.rs`), each found on Sonic and each
   with a golden test:
   - immediates whose bits[7:4] look like 1001 / 1xx1 were sent to the multiply / halfword space
     (`bic r1, r1, #0xFF` at `0x46DCC8` refused forever: 16.6M interpreter entries, run5);
   - register-offset LDR/STR only ran with bits[7:4] = 0000 (odd LSL amounts, LSR/ASR/ROR refused);
     loads into pc refused (`ldr pc, [sp], #4`, jump tables): now interworking jumps;
   - **TST/TEQ wrote their result into Rd** (= r0): `teq r7, #1` at Sonic's CGFX setup
     (`0x27EE00`) set r0 = 1 when a slice resumed there, and the loop walked from address 1 to
     the table end (85M faulting reads, stores through garbage); NOP hints (`E320F000`) jumped to r0;
   - immediate **LSR #0 / ASR #0 are shifts by 32** (they were taken for 1), ARM and Thumb.
6. **No mid-block interpreter resumption** (`run.rs`): a block that does not fit the rest of a
   slice ends the slice and runs whole in the next one. Before, the slice's tail was stepped in
   the interpreter and the next slice resumed mid-block there. Evidence: Sonic's CRILAYLA output
   for `TARGET.cpk` + 0x6310600 (a darc) differed from a reference decompressor in 363,561 of
   0xAA6C0 bytes with 200k-instruction slices (root entry end 0x24 -> 0x20024: the title then
   walked the archive for ever) and was exact with 20M slices (run28) and, after the change, with
   200k (run32). Interpreted instructions per run fell from millions to 3.
7. **Bulk guest memory** (`mem.rs` `read_bytes`/`write_bytes`): a page at a time instead of a
   locked lookup per byte; GX display transfers/texture copies/fills held the core 100-200 ms each
   (the `took` lines, run20), now 4-6 ms.
8. **The guest tick keeps up with wall time** (`lib.rs` `tick_claim`): GetSystemTick is the
   268,111,856 Hz counter; counting instructions only, the title's tick-paced frame limiter
   (`0x436968`) and logo timer ran ~10x slow (the SEGA logo held for 40 s, run32). A slice's tick
   window now starts at the later of the instruction count and the wall clock.
9. **APT** (`services/apt.rs`): ReplySleepQuery (0x003E; the title's first call after the logos,
   refused -> err:f in run31) and ReplySleepNotificationComplete (0x003F) recorded for the applet
   manager and answered.
11. **cfg** (`services/cfg.rs`): GenHashConsoleUnique (0x0003, SHA-256 over the console unique ID
    and the salt, Azahar's form) and block 0x00090001 (this install's fixed console ID); called
    right after START on the title screen (refused -> err:f, run35).
12. **fs** (`services/fs.rs`): ControlArchive action 0 (commit save data; every write already
    lands on disk), called after the first save on the main menu (refused -> err:f, run36).
13. **gpu3ds read-back** (`vk.rs`): the colour read-back buffer in cached host memory and copied
    out once before the per-pixel encode: 55-60 ms per 240x400 pass (run39's pass lines), every
    command list held the guest thread ~52 ms; the loading screens crawled.
10. **Harness** (`bin/boot3ds_os.rs`, `bin/window/present.rs`): `--window` (below); diagnostics
    kept opt-in: `wait answer` lines, `RUNTIME3DS_PC` (returns to the run loop at a pc),
    `RUNTIME3DS_TRACE` (interpreted instructions in a range), `RUNTIME3DS_INTERP` (a live
    differential: funcs in a range run in the interpreter), `RUNTIME3DS_ARBITER`, `NXRS3DS_FIND`,
    `NXRS3DS_DUMP` (guest ranges to files), the fs read and slow-GX lines.

No gpu3ds feature was added (see Unproven: the geometry shader).

### The owner's window

```
set NXGFX_GPU=1
D:\Projects\RecompLauncherEngine-3DS-W5b\target\release\boot3ds_os.exe --window ^
  --dump "P:\Games\Nintendo\DUMPS\Sonic Generations (3ds)\Sonic Generations (USA) Decrypted.3ds" ^
  --out D:\Projects\RecompLauncherEngine\build\DS\W5b\window ^
  --dll D:\Projects\RecompLauncherEngine\build\DS\W5\sonic\sonic-w5.dll ^
  --romfs D:\Projects\RecompLauncherEngine\build\DS\W1\sonic\Sonic_data\romfs
```

Both screens stacked (front::ds layout, letterboxed to any window size); the rendering stays on
`NXGFX_GPU=1` and each present is a read-back blitted with GDI (no device on the display GPU, no
os3ds -> front dependency). Keys (window focused): X=A, Z=B, S=X, A=Y, Q=L, W=R, Enter=Start,
Backspace=Select, arrows=D-pad, I/J/K/L=circle pad. Closing the window ends the run (no time or
instruction cap with `--window`). Sound plays on the default device. The title screen appears
about 65 s in. After the merge the exe is the main checkout's `target\release\boot3ds_os.exe`
(`cargo build --release -p os3ds --bin boot3ds_os`). Tested once (PID 27700): PrintWindow captures
at 69 s and 90 s (`build\DS\W5b\window-test2\window-1.png`, `window-2.png`) show the title screen
in both screens; closed by PID.

### Tests

`cargo test --release -p runtime3ds -p gpu3ds -p os3ds`: runtime3ds 62, gpu3ds 16 (the Vulkan
test also run opt-in on device 1), os3ds 39; all pass. New or changed:

- `runtime3ds/src/thread.rs`: `the_core_is_handed_out_by_priority_then_arrival` (order 3,1,0,2 for
  priorities 0x18/0x20/0x30/0x30; FIFO gave 0,1,2,3), `contention_counts_only_equal_or_higher_priorities`.
- `tests/wait_answers.rs`: the N form's timeout now in r0/r4 with r5 garbage; the "woken" case
  waits on an infinite timeout that the old r4/r5 reading turned into 43 ms (fails on the base).
- `tests/kernel_sync.rs` (new): one-shot signal wakes only the higher-priority waiter; DECREMENT
  leaves a word not below the value alone (the base wrote 4) and the timeout form answers the
  timeout (the base answered 0); a stale arbiter entry does not cut a later 250 ms wait short; the
  monitor is clear after an svc; the tick keeps up with 30 ms of wall time.
- `tests/interp_golden.rs`: immediates with bits[7:4] 1001/1011/1101/1111; shifted register-offset
  loads and `ldr pc, [sp], #4`; TST/TEQ leave r0 alone; LSR/ASR #0 = 32 (ARM, register offset,
  Thumb). Each refused or gave the wrong value on the base.
- `src/mem.rs`: bulk copies across page and region edges, zeros + faults outside.
- os3ds: `the_notification_event_is_quiet_until_a_notification_exists` (APT start state,
  InquireNotification none, ReplySleepQuery kept), `the_console_unique_hash_follows_the_salt`,
  `control_archive_commits_the_save_data`.

No Switch crate changed (Cargo.lock: os3ds gains windows-sys and sha2 edges, both already locked).

### Verified (Sonic, `NXGFX_GPU=1`, `boot3ds_os --gpu`, DLL `build\DS\W5\sonic\sonic-w5.dll`, 200k slices)

Evidence `D:\Projects\RecompLauncherEngine\build\DS\W5b\run1..run41` (boot.log, sheets, frames).
The machine was shared with another session's Switch waves; numbers are indicative.

- **Boundary**: W5's APT assert gone from run2 on. Boot → SEGA/Sonic Team logos (fade in/out,
  correct) → title screen "SONIC GENERATIONS / Press START / © SEGA" → START → confirm burst,
  fade → Mii data (CFL_DB.dat created), GenHashConsoleUnique → main menu (Play Game, Versus Mode,
  Missions, Time Attack, Collection, Options) with "Saving..." → A on Play Game → "Green Hill ACT 1
  / Now loading..." → the loading card washes to ~85% white and stays (run41, 330 s; music plays).
- **Sheets read**: run32 (logos), run34/run35 (title, burst), run36/run37 (menu, saving dialog),
  run40/run41 (loading card, then the white wash). Text, logos and menu art are crisp and placed
  right; frame-level reads at 400x480 (run35 `frame-089004`, run36 `frame-130000`). No missing
  texture seen on these screens. The loading card's centre panel is black (a preview the card may
  draw with 3D: 146 draws needed fragment lighting there); the final white wash is unexplained.
- **Audio**: run41: 67,211 DSP frames, 42,659 with sound, up to 2 voices, 4,854 buffers started;
  final mix RMS -17.5 dBFS, peak 0 dBFS; the sink: 328.6 s played, 207.4 s not silent, **1
  underrun**, slowed 0.2 s. (W5 run9: 518 underruns in 13 s, no voice.)
- **Input**: the scripted START at 88.01 s is followed by the title's confirm burst in the next
  capture (run35 `frame-088005` none, `frame-089004` burst), then the menu; A at 150 s starts
  Play Game (run37/40/41). Input reaches the title.
- **Throughput**: run41 1,993M guest instructions in 330 s, 49,353 command lists, 161,714 draws,
  23,461 display transfers; faults 0; interpreted instructions 3 (run32 on).
- **Window**: see above.

### Unproven / next

1. **Gameplay not reached.** The stage load ends in a white wash over the loading card (run41,
   from ~250 s to the end). Next: what the frame draws there (the 1,196 geometry-shader and 146
   fragment-lighting draws gpu3ds draws without those stages are the first suspects; then whether
   the title is still loading: main and the pool wait on arbiters, thread 7 runs at `0x28e42c`).
2. **gpu3ds features the menu/stage hit, not built**: geometry shader (1,196 draws, from the
   title screen on, no visible defect on the title/menu), fragment lighting (146, from the loading
   card on). Fog, procedural/cube/shadow textures were not hit.
3. **Per-pass cost** still ~24 ms on some passes (`record` time: colour image + texture uploads
   per pass); the command lists hold the guest thread while they run.
4. Gaps the title survives: fs archive 0x2345678A (system data 0004009B00010202, Mii resources),
   `cecd:u`, `frd:u`, SendSyncRequest on the failed handle 6, AppletUtility 0x4/0x7.
5. The decompressor seam: fixed by ending the slice; the interpreter defect that corrupted it
   mid-block was not isolated (the remaining interpreter use is 3 instructions per run).
6. A DLL rebuild with the new `discovered.tsv` hints was not needed and not done.
