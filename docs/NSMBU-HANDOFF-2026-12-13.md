# NSMBU-RT — 13 December 2026, independent findings and lead review

Original owner confirmed idle and retained ownership. Author record:
`/Users/chris/Projects/nxrs-nsmbu-rt/docs/waves/NSMBU-RT.md` (W), branch
`NSMBU-RT` at `0bd2e0a`, runtime change `034061e`, base `ed9d431`.
Mobile `nxrs-mobile` main `6e73dc5`. Reviewer `ses_d8f7607eaffeFtT40BNp9AGyDC`.
Lead checked source, logs and CSV independently; no new device or test run.
Paths below refer to RT `build/play/rt1/`; D = `base-docked/run.log`,
B = `batch-hh/run.log`. Source shorthand under `src/`: A = `os/src/services/audren.rs`,
S = `os/src/media/sink.rs`, G = `graphics/src/vk/`.

## Evidence boundary

- Internal portable A14 iPad, iPadOS 18.6, not USB or native. D:13,287 show
  `Documents/Portable Test` and transactional scratch save. `base-docked/device-report.json`
  has five passing checks; reviewer inspected `device-sheet.png` through jump and movement.
  Recomputed `frames-1797167175.csv` between presents 10520 and 10961: 441 intervals
  over 875.6306–903.9749 s, 15.5587 Hz, p95 93.91 ms, GPU mean 17.067 ms,
  replay mean 2.601 ms. These counters can overlap. No sustained 60 Hz result.
- D:11990–92,12422–24: 2,000 records over 21.263 s = 94.06/s versus 200/s.
  Slowed time rose 21.3 s with no increase from 70 underruns. Render records are
  not consumed source frames; the historical report has no independent audio result.
- Correction to the engine handoff: `indirect-{before,after}.log:30–31` labels
  99.331536→21.452250 ms **indirect**, not DSP. The separately named DSP loop
  was 20.102582→19.602864 ms. Neither measures the iPad. `rt45-suite.log:921,1113`
  records OS 258 and runtime 123 passes, one ignored. `rt45-cross.log` is a build,
  not an install. W:777–781 and mobile handoff lines 18–25 differ on relink status;
  verify linked and installed identities independently. Native seal evidence predates RT.
- No valid Handheld course. Interrupted run ended during loading; fix and FIFO
  captures went black, donation improved worker access, batch missed landmarks.
  Do not convert route completion into accepted FPS. Mac USB hashes are not iPad reads.

## Ranked hypotheses, lead verdicts and discriminators

### Course throughput

1. **Unresolved A32 execution.** `runtime/src/a32/portable/cache.rs:41–99` dispatches
   per operation. `donate-hh/run.log:1877` samples loading, not the course. If bounded
   course samples show active interpreter time dominating after waits, specialize only
   those forms with differential coverage; blocked time would refute this priority.
2. **Supported contention, share unresolved.** D:12271–72 shows main/renderer core
   waits 458/419 ms per second. `os/src/sched.rs:413–481` changes handoff. Compare
   matched ownership and address waits; persistent worker dependencies after core waits
   fall favor fixing the named waker over further scheduler changes.
3. **Possible GPU ceiling, insufficient alone.** 17.067 ms mean vs 64.27 ms periods,
   G`perf.rs:557–585`. Join completion to next push. Only queued work waiting for GPU
   with lower Handheld cost supports targeting pixel work or fence dependencies.
4. **Supported tail, refuted as median cause.** D:12096,12243 vs 12293: compilation
   and replay idle both occur. Only four pipelines in the window. Classify >100 ms
   frames; warm reuse should reduce compilation spikes only. Trace remaining loader I/O.
5. **Supported pressure risk, cause unresolved.** D:12454 shows 98 MB room and
   1,426 MB compressed. G`queue.rs:103–108` lowers scratch floor. Compare growth and
   capture times with tails; ubiquitous slow frames away from captures argue against
   screenshot overhead alone. Bound only measured excess allocations.

### Audio

1. **Supported DSP budget miss.** D:12423 shows 5.78 ms vs 5 ms total; A:1376–83
   invokes guest processing. B:7181's 7.72 ms is flyover. Compare CPU vs elapsed DSP
   by destination; specialize measured execution only if CPU dominates displacement.
2. **Supported contention tails.** D:12423 max wait 47.72 ms; `fifo-hh/run.log:2361`
   592.65 ms vs B:7181 13.29 ms in different scenes. Trace ticket eligibility and
   core reacquisition (A:1254–1301). Late eligible owners warrant scheduling repair.
3. **Tag starvation disfavored in calibration.** B:758,1061 zero tag waits; A:529–551
   can substitute silence, S:365–380 paces independently. Join IDs from eligibility to
   append. Only delayed tags despite ready PCM implicate release or notification.
4. **Supported masking, callback fault unresolved.** S:301–335 slows below reserve;
   B:757–1061 shows ~39.4k source frames/s despite continuing output. Reconcile actual
   cursor, queue and deadlines; continued slowdown at stable 48 kHz would implicate
   feedback or delivery. No threshold changes based on underruns alone.
5. **PCM correctness risk, not proven audible.** `clip-before.log:393–395` and
   `mix-before.log:406` are synthetic. A:956–1022 validates and saturates. Compare
   ordered raw blocks with an independent mix; divergence before sink localizes command
   arithmetic, divergence only afterwards implicates output processing.

### Route and provenance

1. **Supported readiness mismatch.** B:1376,1395 records scheduled actions despite
   black file capture. `os/src/services/fs.rs:343–390` marks opens only. Compare
   opens, visible progress and input consumption; variable lags rule out open-as-ready.
2. **Supported worker starvation in FIFO.** `fifo-hh/run.log:1366` max 3919 ms.
   Donation improved acquisition without proving the route. Join request, worker
   ownership and completion; fix donation only if runnable waits dominate storage.
3. **Unresolved termination.** `hh-interrupt/run.log:6459` shows 3017 ms, but
   `hh-cpu.ips:23` says no action. Require matching termination evidence before
   attributing signal 9 to pressure or watchdog; Docked survived lower headroom.
4. **Supported measurement limitation.** `front/src/test_route.rs:80–96` and
   `scripts/play_device.py:106–166` establish delivery timing, not consumption.
   W:381–385 shows a misleading histogram. Verify HUD and movement against guest
   reads, keeping all five references; strengthen reaction checks if they diverge.
5. **Provenance risk, refuted for baseline USB claim.** Mobile `App/AppModel.swift:191–249`
   has Debug discovery and bookmark handling. D:13 identifies internal storage. Verify
   actual reads and scoped access through exit; reject fallback or stale engine identity.

## First future check

After explicit device release, verify process ownership, signed binary, source SHA,
mode and protected save/INI inventories. Use `scripts/scenarios.toml:775–780`
`device_menu` Handheld calibration, then matched Docked. `handheld-launch.json` is
historical. Analyze copied title records with
`python3 -B scripts/play_device.py nsmbu <copied-title-folder> --route device_menu`.
Read sheets and anomaly timelines. W:812–837 requires sustained movement, soak,
ordered audio and real controller/listening checks. Keep physical USB and native separate.
