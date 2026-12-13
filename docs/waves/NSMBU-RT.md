# NSMBU-RT — real-time play and sound on iPad

Plan for lead review · 2026-12-13 · `NSMBU-RT` from `a28637a` · USB1–4a.
Approved `e194ba0`, implementation tranche RT1. Merged `ed9d431` including
IOS-FIRST font before code. Physical A14 and Mac GPU 0 assigned; NSMBU only,
one instance across products, never native desktop. Mac GPU 0 released to
SXSG-PACK at `73e9dba`; CPU builds/tests and physical iPad only until reassigned.

### Review amendments (supersede scheduling and build notes below)

* Start from USB-COMBINED title evidence and first applicable matched course
  run, not all products/modes, full route or external recording as a gate.
  Add opt-in bounded present-indexed pad/shot input on the engine side;
  isolated test saves, no package-provided control, no synthetic route result.
  Automatic: counters, shot checks, ordered PCM, tests. Manual: inspect motion
  and controls with human player; listener with iPad speaker and synchronized
  external recorder for fidelity; verified attached media for USB. Keep missing
  proofs open while proceeding. No drive mutation.
* Exercise reentrant A32 native and portable, A64 boundary, priority/fairness
  and failure exits; no blocking calls under scheduler state lock. Measure
  instrumentation cost in real routes and keep it off by default. Compare DSP
  and device deadlines including actual sink duration and queue drift. Budget
  diagnostics ≤2% of one core and ≤8 MiB live state excluding existing shots;
  no new worker pool; RT5 extra cache ≤64 MiB, trim on pressure, report peak
  and minimum room. Use existing clock/thermal logs only. Account explicitly
  for each RT5 alternative even if rejected. ≤35 GiB new local storage.
* Build release front here; link unmodified mobile project Debug, generic iOS,
  own `build/dd` and absolute `LIBRARY_SEARCH_PATHS` to this iOS release,
  check link and signing. Debug `-play` only. No mobile checkout writes,
  uninstall, foreign PID termination or cross-product packaging without lead.
  Original NSMBU Documents/title backups under `build/play/rt1/original`.

**First fix to test:** restore the scheduler's guest/host boundary across nested
A32 guest calls and give a waiting higher-priority thread a safe preemption point
at an interpreted quantum. Couple this to measurements of the actual audio and
frame paths. There is a source-level mismatch and evidence of contention, not
proof this recovers 2.7 ms/block, let alone 42 ms/frame. Plan for both a faster
executor and a shorter GPU dependency chain. No preliminary benchmark gate.

## What the existing evidence actually bounds

Private paths relative to `../nxrs-ios-launcher/build/play/`. Read USB-BOOT,
SPEED, BLOCKS, AUDIO, LISTEN and COMBINED alongside the captures.

* `usb-listen/after/title/run.log` → `usb-combined/after/title/run.log`,
  `usb-combined/{baseline,combined}.txt`: no input, **temporary local** Portable
  Test, no device shots/report or listening. Treat as launch/title/attract,
  not verified course or USB. Docked 1920×1080, scale 1, host dynamic resolution
  off, game auto, shadows 1, target and limit 60, skip 0, LSFG off, metrics off.
  Over 60–120 s, rounded frame brackets 718–720 and 1736–1740 interpolate to
  16.985 presents/s (last logged edges 16.97), from 15.45. 58.9 → 16.67 ms
  requires ~3.53× throughput **in this scene**. Matched 600–1860: 15.27 → 17.10.
* `src/graphics/src/vk/{perf,queue}.rs`: the 17 summaries ending in that window
  cover 60-frame deltas, not exactly those edges. Replay busy 5.72 + idle 53.13
  ms; idle is waiting for queue work, including time the producer can itself
  be blocked. GPU 16.03 ms is summed submission timestamp spans arriving at
  completion (~2 submissions/frame), not additive to idle or all necessarily
  useful shading. **Zero room and fence-publication waits do not mean zero
  sync**: `GPU time up to frame` 720…1680 gives 31.05/17 = **1.83 ms/frame**
  sync (0–5.57), acquire/finish 0. `Pacer` in `nvn/window.rs` resets when a
  full period late. Neither unlocking the cap nor shrinking pixels explains
  the gap. At 60 the same GPU demand alone would occupy ~96% of a period.
* `src/os/src/services/audren.rs:1169–1255`: each `RenderTime` period counts
  2,000 **completed render_once records** across playback, catch-up and manual,
  after dropping the processor guard. Not 2,000 iterations of `render_main`,
  updates, callbacks or guaranteed appends. `a.frames` instead counts successful
  DeviceSink captures; `renders` increments before processing; catch-ups count
  requests. The logged 12,000 captures at 117.309 corroborate the cumulative
  estimate. Linear interpolation 60–120 s: 98.9 → 128.9 records/s (last 2.691 s
  use exit capture total and a slope including later stalls). Whole combined
  periods 70.398→84.973→101.008→117.309: 46.911 s/6,000 = **7.8185 ms**,
  127.90/s, 115 catch-ups included, vs LISTEN 4,000/40.723 s = 98.22/s.
  Need 200 unique ordered blocks/s (240 stereo frames, 48 kHz), ~1.56×.
  Equal denominators: render (4.40+4.60+4.57)/3 = **4.523 ms**, of which
  4.313 DSP including setup, ~0.21 generation/unlock, negligible SDK lock
  and capture. Processor (0.44+0.68+0.66)/3 = **0.593 ms**, includes
  checkpoint, contention and reacquisition; max 48.15. The ~2.70 difference
  is **not a measured sleep**: producer waits overlap another render, clocks
  include descheduling, mode/device and outer SDK calls, queue drains, append,
  reporting and release/core waits fall outside. Even deleting that difference
  would leave 5.12 ms of summed work/wait. DSP alone at 200 would cost 863 ms/s
  of serialized elapsed time at this mix, not necessarily that much CPU.
* `media/sink.rs::{pull,take,pace,tick}`: eight tags paced on wall time by a
  ~2 ms clock, independent of slowed PCM consumption. 50 ms prime or timeout,
  35 ms renderer response floor. `played` counts interpolated output, `slowed`
  when rate <.999, underruns count entries into dry, not samples lost. Combined
  56.854–117.309: +60.5 played, +60.4 slowed, 21 dry unchanged. Exit 13,629
  captures (~68.145 source seconds), 566 catch-ups, 103.5 played, 101.6 slowed,
  120.7 device seconds/22,638 callbacks (~256 each), 29 dry, limiter 0;
  overflow 0 only known through 12,000. Eight new dry after 117.309 cannot
  be assigned precisely. Five 1.46–1.86 s frames around 1880–86, 1881 idle
  1852.8 ms. LISTEN similar around 1884–88. No evidence that the samples or
  sound are correct. USB-AUDIO's reserve eliminated synthetic dry entries at
  7.375 ms by **more** slowdown, not more source.
* `usb-combined/after/title/{trace32.log,threads.txt,run.log}`: 1004 submits
  and presents, 100b executes the renderer (priority 37, core 0), 1001 main
  priority 44. 100b took core 0 from 1001 after 9/10/3/8/20/15 ms at
  60.683–66.399. A steal log checks host depth again after the decision;
  don't infer a 5 s guest timeout or charge every delay to it. At second 135
  frame 1884, 1005 in ReadFile, 1004 waiting on 1001, 100d on 100b. One
  snapshot, not proof of I/O causation. 100d calls FlushProcessDataCache
  (`0x5f`, current process, returns 0xf601); 375,667 unimplemented in run.
  Track along with startup sampler-cap red, primitive restart warnings, 82
  gate give-ups/retranslations vs 86. No logged skipped draws/dropped work.
  Peak footprint 1965 MB, ~920 MB room near exit, not course headroom.
* `../nxrs-mobile/build/usb-player-evidence/ipad-first/`: first-minute
  368 catch-ups by 55.698; speed-status-dec13 60.260–110.651 4,000 records,
  511 catch-ups; gear-relaunch says Docked. Different builds/sessions.
  USB-SPEED/BLOCKS loop wins are not game speedups. Mac `20261212-201125-usb-final`
  report and **both sheets read**: 83/83, 5/5 distances .040/.002/.013/.008/.102,
  title to map, walk, jump, pipes, two coins; 141 gates, 59 near file select,
  40 near end, none near other shots, zero reds. 172–185 s is intro. Course
  ~579.74–618.2; frame 11466 74 ms, idle 68.1/GPU 6.2; 38 metrics rows
  580–618.2, 593 dry in 36 rows, 1,264,915 slowed frames; 10,725 dry overall.
  Older interpreter, different host and callback size. No device extrapolation.

## Products, dependencies and recovery

* Portable: docs/48A, `front/src/{hosted,lib}.rs`, `os/src/boot32.rs`,
  interface 1 kind 33, format 2 original NSOs and two-column program table,
  anonymous guest space. One generic signed app, no per-title code, dynamic
  libraries, executable mappings, debugger/JIT entitlement, game-derived native
  helpers, disk caches or staging. Only checked data and bounded RAM. Existing
  local test folder is a temporary comparison only. Preserve all saves.
* Read-only mobile integration: `../nxrs-mobile/scripts/{engine,ipa}.sh`,
  `project.yml`, `App/{Play,Host/EngineHost}.swift`, NxrsKit `PlayerSwitches`.
  Lead builds from clean commit with explicit `NXRS_SOURCE` (default points
  elsewhere), release Rust static archive, separate Swift configuration;
  `-play` DEBUG only. Record engine/mobile SHAs, archive + installed executable
  hash/UUID, SDK, flags, app ID, package version/inventory, device, active
  settings, session route and competing load. Check real link, not stale Xcode
  output. Host passes `/dev/null` cache and `NXOS_SAVE` but kind 33 removes
  that env; verify derived `home_save(NXRS_DATA_DIR, NPDM id)` and actual
  transactional log match expected local title before play. Do not rely on an
  env override. Host exits on ended; relaunch between sessions.
* `git log HEAD..IOS-IPA`: **base lacks** `ea73167` clear-load/kick and
  keyed script, `f1b02eb` Apple watch, `a7d8db8` in-pass updates and `9294b52`
  frame log. Gear already ported. Coordinate selective engine integration with
  lead after IOS-FIRST; no branch sweep, no native guestfile backing in portable.
  IOS-FIRST owns iPad, shared renderer/Apple/device changes and build slots
  until handoff; agree exact revisions and order before touching overlaps.
  SXSG-PACK owns Sonic, CLI/package/cache/switching work: keep ABI, layout,
  launcher and title-neutral save contract stable; coordinate `front`, boot,
  build scripts, graphics and config conflicts. No edits in sibling trees.
* Before each authorized route, preserve both products' logs, settings, saves
  including `.work` and system, verify backup by hash; isolated harness save,
  protected device test state, file 3 after visual confirmation, never L/R in
  file select, no blind prompts. Quit normally, compare, restore experiment
  changes backup → device and verify hashes; never overwrite intervening user
  progress. Stop only own PID. Reset/loss: stop, retain evidence, diagnose
  first, no unchanged rerun. Per-change commits, revert own failed change,
  restore prior compatible app via lead without uninstall/data loss. No
  switch-off comparisons. Report blockers immediately and continue independent
  items. No push, delegation, ledger edits or unrelated title work.

## Numbered implementation and verification checklist

Commands and repeated comparison rule below apply to every step. Numerical
stage goals are proposed decision criteria, not permission to call 60 achieved.

1. [ ] **RT1 — playable baseline and first correction** (runtime, os, front,
   harness). Extend `scripts/play.py`/scenario tests with portable present-based
   waits as in USB-BOOT and actual shot-delimited course window. Record missed
   route rather than force progress. On device use pad/controller and timed
   shots plus external synchronized video; confirm controllable Mario and
   movement before measuring. No assumption portable accepts `NXRS_KEYS`,
   env.txt or unrestricted diagnostics: Swift allows only numeric shots (≤32)
   and metrics. Add bounded engine summaries under metrics, fixed-size
   per-thread counters/rings, common monotonic origin, sequence and present
   IDs, flush off callback. Reuse `waitacct.rs`, `hostsample.rs`, `vk/chain_trace.rs`
   where supported. Get one diagnostic baseline per product/mode on its
   actual route before behavior changes. Add timing reconciliation tests
   (overlap, partial window, dropped events): zero lost records in selected
   windows, playback loop wall coverage ≥99%, no double-counted child times.
   Implement in same wave:
   * `os/src/guest.rs:148`, `runtime/src/a32/run.rs:118,565,673,724` enter
     nested guest via `call_current` without `boundary.rs:61`'s host suspension.
     `sched.rs:228–417,513–544` considers positive depth stealable even while
     executing interpreted SDK code. Balance suspend/restore around every
     host→A32 reentry, including original, recursive, stopped and error paths;
     test displaced owner reacquires before executing. Distinguish true budget
     exhaustion from takeover in `portable/cache.rs`; offer priority-aware
     checkpoint through `kernel::Scheduler` there, not unconditional spin/yield.
     Preserve exact 16,384 budget, fairness, affinity, locks and exclusions.
     Test nested depth/early return, two waiters, equal priority, reentrant
     callbacks and long guest loops. Zero false host ownership/dual execution;
     target p99 runnable-to-core <1 ms for renderer and fewer missed deadlines.
     If tails persist, follow actual holder/waker, not lower steal thresholds.
     Reject cost-only checkpoint if no gain; check native callbacks separately.
2. [ ] **RT2 — recover the missing cadence** (os/runtime). In
   `audren.rs::{render_main,processor_lock,render_once,sys_update}` separate
   release eligibility→tick→wake→core, free tags, CQ hit/full, guest EXEC
   wrapper before/after, mode/device checks, checkpoint, mutex, SDK update
   exclusion, generation, Setup/Process, publish, append and next iteration.
   Count per destination, successful capture vs empty fallback, append tag,
   queue age and source sequence. Join waits to owners; time `without_core`
   closure separately from reacquisition. If tags ready yet blocked, fix
   notification/deadline or core handoff; if waiting holding `RENDER_MU`
   after contended lock, use signalled off-core wait then recheck/claim with
   core and fair ordering. If no free tags during underproduction inspect
   `pace` stop/rebase and late ticks; preserve true 48 kHz releases. If free,
   reject release hypothesis. No enlarged buffers, dropped updates or weakened
   SDK exclusion. Deterministic contention, close, catch-up races, burst/late
   clock and ordering tests. Target ≥200/s within endpoint tolerance below,
   zero overflow, no reordered/missing PCM; otherwise rank residual by wall
   and CPU per destination and proceed to RT3–5.
3. [ ] **RT3 — instruction work and service cost** (runtime/os). Sample
   stratified slices by thread, guest PC/module, DSP vs main vs draw, branch,
   predication, Extended class, decoded pages, checked transfers, exits,
   HLE/SVC time and instructions/frame and /block. Bound sampling bias by
   random phase and CPU samples; exclude blocked time. `portable/{cache,mod,
   decode,mapped,scalar}.rs`, `scalar/vector.rs`, `run.rs::portable_slice`:
   predecode measured hot Extended forms (candidate NEON widening multiply,
   saturation, multiple loads), specialize checked in-page transfers and
   reduce State/VFP copies across pure budget exits. If host dominates, target
   `hle32.rs` marshalling, host-call counter locks, `guest::call` allocation
   and SVC wake paths instead. Trace `0x5f` callers, retries and cache contract;
   only implement if warranted with genuine handle/range/visibility/error
   semantics. No stub success. Test raw-step differential registers, flags,
   FPSCR/NaNs, lane aliases, saturation, faults, ordering, live permissions,
   loans, exclusives, PC/LR, callbacks and precise stop budgets. Zero differences;
   aim ≥10% reduction of targeted guest CPU/frame or /block and measure
   replay idle and cadence. Re-rank if low hot coverage.
4. [ ] **RT4 — DSP headroom and sample correctness** (os/runtime). Profile
   command mix and SDK loops, not just `Process` wrapper. If still dominant,
   accelerate proven arithmetic kernels by generic checked vector handlers or
   exact multi-op execution. If inadequate, implement generic versioned
   command processing for validated layouts with full state/history, voice
   updates, biquad, resample, mix, effects and buffer writes; preflight entire
   supported unit, fallback to original before side effects, never run both
   on live state. Keep ordered publication; only overlap independent preparation
   with ownership of immutable input proven. Compare cloned test state against
   guest execution for all touched bytes and PCM over successive blocks. Audit
   SDK6 header/SDK4 ID 0xf shape inference, six inputs → stereo Q15 channel
   order, clipping, mute, phase, 32→48 path and silence. Test impulses per
   channel, ramps, tones, malformed lists and real command boundaries including
   Apple 32-bit fixture gap. Aim render p95 ≤4 ms, zero unexplained PCM/state
   differences. If source clean but output wrong isolate sink/device in RT8.
5. [ ] **RT5 — structural CPU path if incremental wins fall short** (runtime,
   front build). Compute maximum recovery from measured critical fraction
   `f`: new path time ≥ unaffected serial time, optimistic speedup
   `1/(1-f+f/s)`; a 3.53× scene needs >71.7% removable even at infinite `s`.
   Recompute for actual course and both audio producers after each change.
   Compare release disassembly, code size/I-cache and on-device effect of
   target-compatible ThinLTO/codegen units before proposing build defaults.
   For dispatch-bound loops replace per-word OnceLock/match on hot runs with
   bounded RAM block IR, static generic fused handlers, local register/flag
   liveness and checked successor linking. Split at special entries, page,
   budget, trap and ordering boundaries; support interior resumes and precise
   deopt. Cap cache and fall back on eviction. If still dispatch-bound evaluate
   precompiled generic threaded handlers or verified portable data IR, never
   executable title output. Same RT3 differential suite plus concurrent
   eviction/invalidation, malformed records, bounded memory, target ≥2× hot
   path and recalculate total. If remaining serial lower bound exceeds 16.67
   or 5 ms document limiting path, device and next architectural experiment;
   do not infer impossibility from a fixture or silently switch products.
6. [ ] **RT6 — long stalls, I/O and clock chain** (os, runtime, graphics).
   Capture bounded tails around >33/50/100 ms, especially 330 and 1880, join
   file offset/bytes/service, guest decompression, locks, compile/upload,
   page faults, memory pressure, audio and `nvn/window.rs` pacer, VI/vsync,
   SVC sleep/ticks, present queue/drawable and actual display. If late and
   still sleeping fix double pacing at its owner, keep 60 and tick semantics.
   `services/fs.rs:432,1403`: if ReadFile holds a virtual core during blocked
   I/O, release only around proven blocking host reads after handle ownership,
   before guest write; if sequential USB latency dominates use bounded RAM
   read-ahead with cancellation and exact short-read/errors. If CPU decode or
   pipeline creation dominates, schedule independent work earlier with actual
   consumers waiting on completion. Test deadlines, disconnect/truncation,
   concurrent close and no partial save commit. Target zero second-scale
   stalls and zero >100 ms active-play intervals; retain cold transitions
   separately, never trim bad frames.
7. [ ] **RT7 — shared GPU chain and separate native IPA** (graphics/runtime/
   shaders/front; after lead integration). `../nxrs-ios-ipa/docs/waves/IOS-IPA.md`
   §§8f–m: preserve BC view fixes, image/block lifetimes after OOM/loss,
   dialogs, controller and interruption handling. Native signed title modules
   are a separate iPad product. Historical standing course ~45 Docked,
   56–58 Handheld, **not** sustained movement; docs/48A's hops image was intro.
   `usb-combined/before/native.log` shows a 1708 ms frame 1429 with 1662.8
   replay, unlike portable 1881. Reproduce separately, check compile and
   descriptor costs, lifecycle, audio and memory; no cancelled native benchmark.
   * Use chain trace push→prep→translation→submit→GPU timestamps→land→signal→
     actual `nvnSyncWait` return→next push. Validate clear-load, early legal
     cut and in-pass uniforms from IOS-IPA one at a time on portable. Watch
     only with 16K/4K mixed-page, EFAULT and comparison tests (zero missed
     writes); prior pool savings did not prove FPS. Check `vk/{queue,exec,
     mem,perf,framelog}.rs`, query validity and target sizes. If serial fence
     dominates, start safe translation/encoding earlier, adjust cut using
     dependencies, overlap independent pool preparation with prior GPU work;
     preserve guest fence visibility, writebacks, event ordering and latency.
   * Native §8m 58 passes, GPU ~13–14/9–10 ms. Probe 3/9 spikes ~2–3 ms total
     in both modes: bracket encoder/barrier/attachment transitions and preceding
     work with engine timestamps, vary safe submission boundaries, see whether
     stalls follow boundary or resource. No Apple profiler assumption. Don't
     repeat ineffective depth/load guesses, empty wake or readback switches.
     If pixel traffic dominates (nine full screens ~7/3.65 ms), coalesce
     compatible clear/pass or tile-local producer/consumer work only with
     complete alias/read/resolve and precision proof. If translation layer
     overhead persists evaluate direct Metal encoding of measured hot pass
     classes with equivalent shaders and fallback. Never skip probes/draws.
     Test command ordering, hazards, clears, queries, resize, loss, image
     comparisons and visual sheets. Target ≥1 ms critical-path reduction per
     material change, then ≤16.67 ms end-to-end; report each mode separately.
8. [ ] **RT8 — output and listening** (os/front). Instrument `sink.rs`
   append, actual `take` source frames, dry/fade/prime frames, phase/rate,
   fill, callback size/deadlines, limiter, mute and reopen. Compare ordered
   raw PCM before smoothing to mixed output (`NXOS_AUDIO_DUMP` Mac only,
   bounded in-memory taps with off-thread flush for approved device diagnostics)
   and synchronized external recording/listener at the iPad speakers. Avoid
   callback locks/allocation in new probes. `Timeline` pre-tap is game-clock
   placed, not raw; distinguish 48 kHz mix from final route. Test 256/512
   bursts, rate changes, delayed production, channel polarity, interruption
   and reactivation (`front/adapter/ios_app.m`). Fix callback contention or
   route/reopen only if source is timely and output isn't; if samples wrong
   before sink return to RT4. Verify music tempo/pitch, jump, coin and hit
   cues, no crackle, gaps, loops, drift or lost sound after resume; record
   listener, device route and timestamps. No audible pass without listening.
9. [ ] **RT9 — real drive and sustained acceptance** (lead hardware slot).
   Known-good format 2 export only; historic 4,817/11,725 partial format 1
   is unusable. Lead supplies authorized fresh verified media, remount and
   verify against trusted Mac inventory (USB1 format 2 had 11,721 hashes).
   Same installed generic app, select real external folder via Files, confirm
   scope held through teardown, `program/` and `data/` paths and actual course
   reads from volume, no Mac connection required. Compare local/USB cold and
   warm, reconnect, relaunch and resume; authorized disconnect on disposable
   state: fail safely, no save damage. Trace writes during play and compare
   inventories before/after, zero package mutations, title payload in app
   or local staging/cache. If no trusted drive, scope, write evidence, listener
   or device, leave that proof open with next action, never substitute local.

## Commands and decision rule after review

### RT1/2 work log — 2026-12-13, first local diagnostic

* `build/play/rt1/`: preserved native and mobile originals, including `.work`.
  Hosted launch bypassed `start32`; stopped own PID 9362 before input,
  `diff -qr` on save and `cmp` on INI clean. `8b1c0c1` on device, PID 9365:
  `route-boot.log` confirms isolated tmp save, Docked, metrics + wait accounting.
  `route-sha.txt`, `xcode-route.log`, `install-route.json` identify the build.
  First title/file captures 851/1241. At 268–283 s main core waits ~512 ms/s,
  renderer ~410 ms/s (overlapping); 4.49 ms/render in last 2,000 at 282.966.
  These are intro samples. No course or listening verdict yet.
* `394a49f` balances host reentry (test caught an eager guard drop during
  development, not a before/after title comparison). `e068268` only offers
  priority preemption after 16,384 instructions; also tests an explicit SDK
  renderer core on portable when authorized and available. Treat as experiment:
  check actual affinity, contention, separation of effects and starvation.
  `de6fcab` measures 400-append wall intervals plus device work and source
  counts. Callback execution over budget alone cannot detect late starts.
  Release tests `tests-fix.log`: front 30, os 245, runtime 116 (1 ignored),
  integration tests passed. Cross-build and Debug relink, cadence and core
  markers verified, strict codesign passed (`fix-sha.txt`); not yet installed.
* Mac route: add `--present-waits --shot-window course hop_1` to the command
  below. Check actual captures before using that window. No fallback to
  intro rows if a named window has no metrics.
* RT3 diagnostic design: random whole-slice sampling per guest thread,
  separate monomorphization so ordinary dispatch has no per-op probe.
  Report instruction mix, not CPU share; avoid timing across a checkpoint.
  Count skipped predicates and raw Extended words separately. Compare with
  host samples before deciding what to specialize.
* RT4 capture audit: local `flight-account.log` 18.850 s confirms SDK6
  headers, unique 0x128 ID 15 sink, 6 inputs at 48 kHz × 240. DSP means
  7.02/7.82/7.07/6.66 ms in consecutive periods ending 451.690–518.501;
  scheduling alone cannot erase that elapsed cost at the same mix. Exercise
  these exact command dimensions on Apple with a relocated mix pointer,
  check clipping polarity and malformed lengths before any DSP substitution.
* `ea73446`: randomized per-thread `NXRS_A32_SAMPLE=1`, bounded 4,096
  Extended sites/thread with omitted count. Runtime 117 passed (1 ignored);
  profiling cost and device mix still open. `93cd765`: Apple test preserves
  the 32-bit list while relocating the decoded mix base. Six Q15 impulses
  matched; a synthetic ±2^30 sum clipped with **reversed polarity** before
  (`clip-before.log`), passes with widened saturation and a truncated-command
  case (`clip-after.log`, 246 os + 30 front). Not evidence of such peaks in
  real PCM. `displaced.log`: five scheduler tests pass including simulated
  displacement against live TLS/owner state; native runtime stress still open.

### RT1 local iPad Docked baseline, 8b1c0c1

* `build/play/rt1/base-docked`, `route-launch.json`, engine seconds
  875.6306–903.9749 (frame CSV 10520→10961, 441 intervals). PID 9365
  completed the route, exit 0. `diff -qr` on save and `cmp` on INI clean.
  Inspected title, file, intro, start map, Acorn Plains-1 selected, course
  396/395, walk 394, jump 393, blocks 390 and past the cliff 385. Hist
  distances title .026, file .004, map .018, course .017, end vs hop_1
  .054. Earlier 10731 .078 is still at the ? blocks; use 10961 as hop.
  112 gate give-ups (9 in window), one known startup sampler-cap red.
* **15.56 presented FPS**, not display rate; frame ms mean/p50/95/99/max
  64.27/56.20/93.91/96.63/185.89, 440 >33.33. No skipped draws.
  GPU mean 17.07 p95 19.88, replay 2.60 p95 2.51 max 135.58, acquire
  .001 mean. Slow-frame subset only (422): replay idle mean 57.74.
  Last two complete wait samples main core wait 458/477 ms/s and audio
  419/437. Even eliminating 47% of the whole frame would leave ~34 ms;
  74.1% removal needed at infinite speedup. GPU and CPU overlap.
* 876.918–898.181 s: 2,000 render records including 44 catch-ups, **94.06/s**
  (not observed output blocks); 6.17 ms mean render, 5.78 DSP, .72
  processor wait (46 contended, max 47.72); zero overflow. Played +21.3,
  slowed +21.3 s, dry events 70→70, queue 927→952. Whole run 90,750
  captures, 166,239 callbacks, 886.6 s CoreAudio 48 kHz stereo, limiter 0.
  Fails timing. No inference of listening quality.
* Handheld PID 9541 same installed build, isolated save and `docked=0`
  confirmed by `hh-boot.log`. Next build `c3a2208` (`mix-sha.txt`): verified
  linked route/core/sampling/timestamp markers and strict signature. No
  concurrent Mac title. `sink-test.log` 10 pass. Measure checkpoint,
  off-core mutex wait and reacquisition separately before changing handoff;
  current `without_core(|| mu.lock())` returns holding the mutex through
  core reacquisition. A pending ticket must not hold the scheduler lock.

### Resumed tranche — matched corrections

* [x] Existing PID 9541 at resume, no second launch. `hh-resume` confirms
  1280×720, temporary save, unchanged original INI and save.
* [x] Baseline Handheld exit, save checks and images: signal 9 before
  gameplay, no course interval to quantify.
* [x] Before corrected runs add metrics-only nested tag/processor timing,
  preserving identical input and wall timeout. Same release archive for both
  corrected modes; verify link, signature, PID, isolated save, mode, exit and
  originals after each. Keep A32 sampling off in matched runs.
* [ ] Complete matched corrected runs and rank residual CPU/DSP/GPU and queue drift.
* `45b4a19` nested measurements, `tranche-tests.log`: 247 os, 117 runtime
  (1 ignored), 30 front pass, including overlap and reacquisition. `nested-sha.txt`
  and `xcode-nested.log` identify linked/signed app. `b77a497` adds
  `python3 -B scripts/play_device.py nsmbu <copied-title-folder>`; 30 harness
  tests pass and regenerated Docked baseline report reconciles all intervals.
  Only file-select capture has nearby gates (69). Next exercise an actual
  taken-over original and native ABI entry through `call_current` in the
  isolated backed-page child, including a pre-entry stack rejection.
* RT3: 2,593,029 unimplemented `0x5f` calls over Docked baseline. In the
  capped 20,000-line trace 14,055 flushes, none consecutively identical by
  address and size among flushes. No evidence of an immediate retry loop;
  leave return codes alone. The 0x100d thread (update plus catch-up and these
  SVCs) uses ~120 ms/s near the end vs ~520 main and ~570 renderer. Profile
  before prioritizing even the avoidable post-cap formatting.
* **Handheld baseline interruption** (`hh-interrupt`, `handheld-launch.json`):
  PID 9541 signal 9, last slow frame 6459 at 436.90 s, 42 pipelines,
  2,777 ms replay. No matching JetsamEvent in available crash list, so cause
  unconfirmed. Save and INI byte-identical. No course result. At 430 s
  footprint 2,553 MiB, room 313 vs Docked 2,330/536. Near present 6060,
  Handheld 950 MiB allocator blocks / 511 allocated vs Docked 715/532;
  **256 MiB more non-image blocks**, despite 21 MiB fewer textures. Both
  have 64 MiB scratch spare, nine scratch allocations since launch.
  RT7 dependency now: reduce the minimum per-submission GPU scratch chunk
  to 8 MiB on small-memory devices. Preserve full oversize requests,
  alignment, shared blocks and fence lifetimes. `gpu-allocator` 0.27 ignores
  the block-size switch; dedicated buffers previously lost Metal resources.
  Test changed build on Handheld first. If it reaches course, still no
  paired pre-change Handheld course; compare shared phases and isolate changes.
* `cc1f2b2`, PID 9820 Handheld: **off route**. `fix-hh-intro/intro.png`
  shows title then black at 1241 and 3592, `hh-starved` still 39 draws
  in the transition. 0x100b now created on core 2 (r4=2), but loader
  0x1005 priority 44 core 0 against main 44: 980–997 ms/s core wait,
  max 730 ms, main ~99% CPU. Without the renderer breaking up core 0
  ownership the existing better-only rule starves equal peers. Add timed
  FIFO rotation **only** on full interpreted quanta when an eligible
  equal waiter has waited ≥2 ms. Preserve strict better preemption and
  SVC rules, no steal threshold change. Verify queue order and real captures.
* `f15801a`, PID 9835 Handheld: still off route (black 851/1241).
  `fifo-loader.log`: loader 0x1005 polls 51–52/s, ~23 ms max core wait
  after load, but the file worker it wakes, 0x1011 (priority 50 core 0,
  ReadFile in `fix-hh/threads.txt`), sees 965–1043 ms/s core wait, up to
  3919 ms. Baseline same worker reached 90% CPU during load. Equal rotation
  alone insufficient. Next: at interpreted checkpoints, donate directly to
  a waiting lower peer overdue under the existing steal-any policy; ensure
  requeue can't barge. Let it run through at most the existing worse-holder
  allowance against the donor only, not against newly ready better threads.
  Keep SVC, displacement and native-only rules. Recheck worker progress,
  load landmarks, priority, affinity, and disable semantics in tests.
* `18ad6c4`: 248 os tests pass including donation, delayed equal requeue,
  higher peer interruption, displacement and opt-out. `donate-launch.json`
  is a separate startup calibration with both samplers, delayed L+R and
  no course window. `fifo-hh` exited 0; inspected sheet, all black, 12
  gates and known red. Both off-route runs' save and INI compare clean.
* RT2: `fifo-hh` final three 2000-render periods show max processor waits
  589/222/324 ms; `0x100d` Update off-core waits up to 519 ms while
  playback repeatedly takes the processor. `fix-hh` same failure, 352 ms
  vs DSP max 7.45 ms at 196.882 s. Replace unfair try-lock reacquisition
  with FIFO tickets. Park off core, drop queue lock before regaining core,
  check turn on return, publish in processor order. Test non-barging and
  error release. Measure again before attributing any improvement.
* `donate-boot.log`: sampled main 1,000,036 ops/19,847 sampled entries
  (~50 ops/entry); 2,561,689 total entries. Repeated short calls can go
  indefinitely without exhausting one 16,384-op slice. At 7,031 host
  readings main Cache::slice 47%, scalar 9.2%, renderer scalar 33.3%,
  Cache::slice 30%, vector integer 8.5%. Startup only. Add a separate
  periodic safe point before every 256th portable entry across calls;
  preserve exact budgets, special exits and native rules. Check real load
  progression and scheduled waits. `19b1e99` 249 os and 30 front passed.
* `donate-hh/intro.png`, PID 9850, exit 0 and save/INI clean. Title at
  1900 and file select by 3000 after L+R at 2000. File worker ~26–28
  acquisitions/s vs 1–4; maxima 46–53 ms in late windows. Handheld at
  file select 574/314 MiB allocator total/used vs 830/370 before.
  `ad2961e` + `device_load` route extends startup and load margins only;
  compare `python3 -B scripts/play_device.py nsmbu <folder> --route device_load`.
  32 harness tests including exact relative window equivalence; release
  117 runtime (one ignored), 249 os, 30 front. `batch-sha.txt` signed
  Debug relink verified, isolated Handheld PID 9854, no samplers.
* RT3 next: renderer 0x011c7fe8–8010 repeated extended hot sites include
  ASR, BFC, SMULBB, MUL/MLA, indexed word loads. `donate-hh` final host
  sample of renderer: scalar execute 33.4%, slice 27.9%, vector integer
  10.1%, transfer 4.4%. Lower generic integer forms in hosted cache only,
  keep malformed, flags, PC, writeback and conditional special space on
  reference path. Differential test flags, aliasing, faults and boundaries;
  retain only with measured gain. No PC-based execution decisions.
* `f41d1a7` pre-change test failed first cached-form check `e1a06740`
  (not an arithmetic error); 118 runtime tests pass, one ignored. Synthetic
  1024 × 16384-op DSP loop 23.63 ms on Mac, first three slices compared
  against scalar at every boundary, `integer-slices.log`. `integer-sha.txt`
  and `xcode-integer.log` identify the relink, pending device test.
* `batch-intro` first 16 × 2000-render summaries vs `fifo-hh` same count:
  mean processor wait .159 vs .861 ms, median of period maxima 8.61 vs
  306.735, worst 13.11 vs 519. DSP mean 5.50 vs 5.09; different scenes,
  combined change, **not** a matched speed comparison. Title visible at
  851 but 3240 black (file pipelines 3337–38); 5591 still Mario confirm.
  Keep invalid. Add isolated two-waiter scheduler test to exercise actual
  blocked acquire wakeup, single ownership and donor return, then retime
  menu inputs and validate against the original five landmarks.
* `0311ece` concurrent grant child and release tests pass (250 os, 118
  runtime with one ignored, 30 front). RT2 accounting correction next:
  previous `taken` is derived as appended minus queued, so stop discards
  look consumed and the report tests a tautology. Count completed source
  blocks plus current read cursor independently; expose discarded frames,
  reconcile through repeated Stop and restart, reject discontinuities.
* `b005757`: 251 os, 30 front, 32 harness tests pass. `cursor-sha.txt`,
  `cursor-uuid.txt` and `xcode-cursor.log` verify the corrected archive,
  own search path and Debug dylib UUID 483C1A6D-2905-3B05-90D4-D6019A8D123F.
  Previous `batch-intro` **title only** 49.124–92.967 s, 7200 blocks,
  164.222/s; source 39413/s, derived consumption 39416/s, queue 1598→1493.
  8220 callbacks, 43.840 s device, 170143 µs total callback, no over-budget,
  late arrivals, timestamp gaps, empty or dry, but 2104320/2104320 played
  frames slowed. Miss upstream of callback; ~17.9% of producer wall must
  be recovered for nominal cadence here. Not a fidelity or gameplay pass.

### RT5 interim decisions (revisit with on-course samples)

* **ThinLTO / fewer codegen units**: no default change. `[profile.release]`
  sets debug level 1 only. Need same iOS link, size, assembly and matched
  device measurements before accepting a flag. Neither removes the data
  dependencies through dynamically selected handlers.
  `b005757` cursor dylib arm64 `size -m`: 20,232,320 bytes `__text`;
  `nm -n` to next text symbol: unsampled mapped slice at 0x11e4070
  4512 bytes, sampled 4456, scalar execute 2820, vector integer execute
  3876. `otool -tvV` on unsampled slice shows acquire loads, `br x9`
  and out-of-line calls to scalar execute and mapped 4-byte read/write.
  These are code shape observations, not I-cache misses or CPU shares.
* **Bounded block IR / generic fusions / register and flag liveness /
  successor links**: candidate after RT3. Measure actual run lengths first.
  Main startup `slice` 47% includes useful execution, not pure dispatch.
  Even eliminating that entire fraction gives ≤1.89× for that sample.
  Renderer startup `slice` 30% would need ≥2.48× inside it alone to
  recover 17.9% overall if fractions held (not the same run). Prototype
  only across immutable, verified straight lines with precise side exits;
  budgeted pressure eviction and concurrency tests required before rollout.
* **Precompiled threaded handlers**: defer until indirect-call/branch cost
  measured against the current release loop. **Portable data IR**: prefer
  in-memory decoding to a second package representation; no stored
  per-title executable code. No evidence yet for paying verification,
  memory or cache reconstruction cost on top of the existing shared pages.
  No generated executable memory or JIT candidate. No RT5 gain claimed.

### Next local route

* `batch-landmarks`: 11850 and 12850 still in the intro, 13851 and
  13960 black. `device_menu` sets file select at 4500 before first A,
  repeats A through the character prompt and intro, map 16850, course
  18720→19160. `--route device_menu` for reporting. Same 440-present
  relative pad/shot sequence, checked by `scripts.test_play` (32 pass).
  No substitute landmark or relaxed check. `b005757` engine, iPhoneOS26.0,
  cursor and integer changes together. Check source/sink independently.
* `batch-hh` finished exit 0 at 723.010 s. Final save and INI comparisons
  clean. Sheet checked: file and map transitions black, world flyover at
  end, only title passed. No gameplay metric. 171 gate events, one known
  startup red. 107115 renders, 1834 catch-ups; max processor wait 19.97 ms,
  last period DSP 7.72 mean, 13.72 max. Minimum sampled room 232 MiB.

### RT7 native signing handoff

* [x] Lead supplied one exact personal wildcard profile and entitlements.
  Verified mobile team, installed native bundle, allowed entitlements,
  provisioned device and first certificate identity. No increased-memory
  capability. Never choose by name or use automatic profile discovery.
  Keep all identity and device details out of commits.
* [x] Build the configured 1.0.2 native package with the release engine
  into the wave's persistent iOS output. Verify bundle before signing each
  library, then embed the exact profile and sign with the supplied plist.
  Read back team, entitlements and nested signatures. No uninstall.
* [ ] A foreign native instance was backgrounded after the portable run.
  Preserve it. Require owner release before another launch or native install.
  Recheck saves against a new snapshot, retain any owner changes.
* `native-before-rt7` save (including working tree), INI and `env.txt`
  compare byte-identical to the initial backup. Native Documents includes
  an older time-based key script. `ios.rs::STUB_C` gives launch variables
  precedence: set `NXRS_KEYS` to an empty string at launch, override mode,
  never edit Documents. Check report for conflicting time-based presses,
  missing or delayed scheduled input/release and non-isolated save paths,
  in addition to pictures and present counts. No cross-product launch.
* `e5fd62e`: 33 harness tests pass; original Docked report still reconciles.
  RT1 follow-up: drive the A64 assembly callback through a registered host
  with a displaced virtual core, observe ownership inside the guest and on
  both returns. Isolate global dispatch and scheduler state in a child.
  `a64-confirm.log`: 128 return cycles passed, 252 OS tests plus integration
  and doc tests. First invocation passed unit tests but rustdoc reported a
  missing profiles rlib during overlapping builds; serial confirmation clean.
* RT5 measurement next: count contiguous page-local decoded runs in the
  existing sampled dispatches only. Break at Extended, control flow, page
  and slice boundaries; count ops in runs ≥4 and ≥8, not projected speed.
  Include predicated slots (a candidate must preserve their conditions).
  `spans-tests.log`: 119 runtime tests pass, one ignored. Page split,
  untaken branch and adjacent dispatch returns give lengths 2/4/8/1.
  Six counters in existing opt-in sampler, no new allocation or change to
  unsampled dispatch. Not present in the staged cursor binaries.
* RT1 lock audit: `acquire` still formatted and wrote timeout diagnostics
  while holding ST. Snapshot handles, priorities and flags before transfer,
  release ST before logging or final accounting. Warm timeout settings in
  scheduler init before any core acquisition. Preserve steal rules.
  `lock-audit.log`: 252 OS tests and integration/doc checks passed. The
  wait-accounting destructor previously acquired the global accounting
  mutex while holding ST; normal, donated and stolen exits now drop ST first.

### RT7 native artifact (local, not installed)

* `build/play/rt1/native-build.log`: release CLI, explicit cursor iOS front
  archive (`b005757`), base plus 1.0.2 update, 586 compiled units, 4797
  shaders translated, 0 failed or skipped. 370.3 s. `nm -gU` confirms
  `nxfront32_main`; arm64 device platform checked on all three binaries.
* `native-seal.log`: signed main and SDK individually, embedded exact
  profile and sealed the app last. Read back each leaf certificate against
  the profile's first certificate, team and supplied plist; strict deep
  verification passed. Standard memory only. Both CLI ad-hoc archive and
  `build/ios/nsmbu/NSMBU-RT7-signed.ipa` passed `unzip -tq`. Install only
  the verified signed Payload app. Total build and target ~17.5 GiB.
* Both products now have foreign processes present. Neither was launched
  by this wave after `batch-hh`. Await owner release, then recheck backups
  before installing in place. Neither device performance nor launch proven
  for the new artifacts. No USB or listening request yet.

### CPU-only continuation from 694ec8c

* Device held until explicit release; Mac GPU still assigned elsewhere.
  Lead reports all 11721 files verified on Mac USB; no device USB evidence.
* [x] RT3 `batch-hh/trace32.log`: 12501 capped `0x5f` calls at 010c0944,
  current process, zero high halves, all inside the active heap, no adjacent
  identical ranges; 8329 × 64 and 4055 × 1920 bytes, 9076288 total bytes.
  Generated SDK wrapper 01099bcc calls 010c0938 and restores stack/returns
  at 01099bd0 without branching on the result. Full log: 3161483 gaps.
  Check CPU-only cost of fallback and already-capped trace formatting.
  `trace-before.log` → `trace-after.log`: 100000 release Mac register-only
  A32 dispatches through `host_svc` after line cap 50.139 → 1.618 ms.
  Moved register formatting and second trace lock off the capped path;
  no SVC or count skipped. Both pass high-half ABI, exact one remaining
  line, result and 100001 count assertions; 120 runtime pass, one ignored.
  At 4373 calls/s this host delta is ~2.1 ms/s, too small to explain the
  producer deficit. Not iPad timing, excludes the actual kernel operation.
* [x] Follow Atmosphère `libmesosphere/source/svc/kern_svc_cache.cpp`
  FlushProcessDataCache and `libvapours/.../svc_results.hpp`: zero size,
  process handle, address-space bounds, current-process data clean and
  invalidate. Apple `libkern/OSCacheControl.h` operation 2, translated
  committed A32 heap only. Pin against resize and loans; verify permissions,
  no address truncation or caller-supplied host pointers. Leave unsupported
  paths explicitly unimplemented. No invented device or GPU synchronization.
  `flush-before.log`: valid unaligned backed span failed with 0xf601.
  `flush-suite.log`: real macOS cache call plus ARM64 DSB SY, CPU ABI entry
  to return, 10000 × 64 B 371.708 µs, 10000 × 1920 B 372 µs (hot repeated
  addresses, no scheduled contender). Old fallback 2564 µs per 10000,
  unsupported lazy span now 3479 µs. No physical writeback claim. Child
  verifies unchanged data, zero size, high words, overflow, wrong handle,
  loan/unloan, permission loss, shrink, 30013 calls and exactly 10002 gaps.
  Runtime 120 pass/1 ignored; OS 253 pass. Nonheap, uncommitted pages,
  platform failure, A64 and non-Apple keep fallback. Device success fraction
  and CPU remain open; pursue DSP ahead of further SVC optimization.
* [ ] RT2/8 exercise callback burst integrity, timeline discontinuities,
  route changes and accounting. Differential CPU tests only. Physical
  fidelity, cadence, route matching and instrumentation cost stay open.
* [x] RT4: bound A32 channel references by the header's mix-buffer count
  and live guest mappings. Check malformed positive indices using a valid
  sentinel allocation, six-channel successive Q15 blocks against a wide
  integer reference and split 32→48 kHz history against one continuous run.
  `mix-before.log` accepted invalid index 6 of 6. `sink-before.log` now
  rejects it without advancing capture. 7680 random/overdriven stereo
  samples match i128 reference exactly. 1600 input frames at 1 kHz split
  after every 37 frames match continuous output, phase and history exactly.
  Header offsets per A32-W9. Live A32 guest span checks still need device.
* [ ] RT8: stop currently preserves high-water history and dry state; check
  fresh prime after stopping a previously deep queue against fresh playback.
  Separate genuine source playback, prime waits, starvation and recovery
  frames. Check that callback history resets at a device reopen and classify
  by preceding period even when requested frame count changes.
  `sink-before.log` reproduced stale slowdown on frame 1 after Stop and
  a false underrun on the last source frame (2399 played of 2400).
  `sink-after.log`: 13 sink tests pass. Stop clears reserve and tail state.
  Count final lookahead once and consume new source on just-in-time refill.
  Distinct prime/dry/recovery frame counts reconcile with all pulls. 256/512
  callback simulations each 204800 device frames, nominal, three producer
  lags and one 41 ms extra stall each: no dry, nominal zero slowed, delayed
  cases slowed as expected. Report rejects partial phase telemetry and short
  240-frame block totals. 33 harness tests pass. No change to buffer sizes.
* [x] RT8 callback accounting: measure complete output requests separately
  from 240-frame mixer chunks. Carry fractional nanoseconds per stream;
  record route starts and exact frame counts, detect mixed routes in the
  report. Classify wall jitter and timestamp continuity with changing
  buffer sizes; no new callback allocation or lock. Test 44.1/48 kHz.
  `cpu-tranche.log`: 257 OS, 120 runtime (1 ignored), 30 front pass.
  Synthetic 256→512→256 alternation distinguishes arrival delay from a
  repeated host stamp. 10000 × 256 at 44.1 kHz after clock reset agrees
  with integer duration to 1 ns. Producer takes a bounded sequence-checked
  sample of completed requests. Harness (33 pass) rejects absent callbacks,
  rate or route changes and even one frame of duration mismatch. Old
  `batch-intro` still reports 39413.36 source/s without guessing device Hz.
* [x] RT3/5 differential: exercise the cached integer DSP forms with
  independent operands, mixed half selection, all 15 predicates × all
  NZCV combinations and aliased destinations, crossing a decode page.
  Compare cold and warm dispatch to raw execution including precise fault
  state. No block fusion or flag liveness assumptions before device samples.
  `dsp-chains.log`: 3840 combinations of predicate, half selectors, NZCV
  and valid/invalid indexed loads. Zero state, result or byte differences;
  runtime 121 pass, 1 ignored.
* `f4cf253` engine, CPU cross-build and generic Debug iOS relink only:
  `cpu-cross.log`, `cpu-link.log`, own absolute `-L` and `-lnxfront`,
  strict signature, `_sys_cache_control`, route, span and phase markers
  checked. SHA-256 release archive
  `aa4819a880bc0830e4f64a650ca69808e6fe3dc116b883abb076e46c3c6eb6bd`,
  linked dylib
  `530ebca1cc856a00da2005292460532af21add781bd7de96fcd9e6d24a804ad8`.
  No install or game launch. Native signed artifact above predates this
  tranche. Rebuild it separately before native comparisons. Local build
  and target ~17.6 GiB. Hold device activity for explicit lead release.

### RT4/5 CPU follow-up from e8f79d4

* [x] `donate-hh/run.log`, 54 t100b reports, 54,377,575 sampled ops.
  Top extended sites ADR e28fc604 and pre-indexed LDR pc e5bcfbc8
  405799 each, MVN e1e01001 405798; indexed STR e7870102 at least
  160486 (top list truncated). Together ≥2.53% of samples, not time.
  Measure generic checked forms on synthetic indirect calls and ordered
  writes before/after; compare state, targets, faults and memory with raw
  steps. Recheck existing timing bodies. No assumption of a 5 ms pass.
  Generated SDK call at 011c7fdc targets 01449d98 immediately before
  fixed-point arithmetic and the indexed store at 011c801c. The four
  forms account for ≥1377882 of 23171759 extended ops (5.95%). Hosted
  cache folds PC+8 plus rotated immediate, handles register complement,
  reloads the guest jump slot every time, writes back only after a valid
  read, and stores via the existing full-span checked path. No new slots,
  special target bypass or cross-instruction assumptions.
  `indirect-before.log` failed cached-form assertion e28fc604. Mac release
  `NXRS_TEST_A32_TIMING=1`, single test thread, 1024 × 16384 guest ops:
  synthetic indirect 99.332→21.452 ms (`indirect-after.log`), same 7
  fetches and bytes. Small/spread/float/DSP 37.80/41.58/32.24/20.10 →
  26.50/27.99/26.93/19.60 ms. Single observations, unrelated variation
  substantial. `indirect-suite.log`: runtime 122 (1 ignored), OS 257 pass;
  compare full state and bytes after each of 240 ordered stores, changed
  jumps, faulting store, invalid target, takeover and revoked read.
  Even at fixture 4.63×, reducing the prior late 7.72 ms DSP mean to
  5 ms alone needs ≥44.9% of **time** in that path; not established.
  Re-rank after device measurement; defer larger IR and SDK substitution.
* [x] Inspect present and file trigger spread from archived runs, preserve
  all five checks, temporary saves, course inputs and duration. Assess
  bounded calibration if no safe trigger is evidenced. CPU tests and iOS
  cross-build only; no device, game, GPU or drive activity.
* [x] `NXRS_A32_SAMPLE=1` top twelve **sites** hide frequently repeated
  forms across PCs. Reuse collected data at report time to rank remaining
  extended words independent of PC and quantify omitted long tail. No
  new per-op probe. Keep matched runs unsampled.
* [x] `original/native/run{,.prev}.log`: model opened at 33.139/37.145 s;
  only previous log shows `content:/Course/1-1.sarc` at 70.225 s.
  All portable reports lack file-open markers. Present 850 spans 35.7–68.9 s
  and 1240 spans 43.3–93.0 s on original routes; `batch-hh` 3240 at
  134.1 s still missed. Opening is not readiness. Add exact-path,
  capped successful-open markers under existing FS diagnostic only. Measure
  against fixed `device_menu` captures before considering a trigger. No
  automatic inputs, retries, alternate shots or acceptance changes.
  Calibration only after release:
  `NXOS_FS_TRACE=mark:content:/Model/MarioOffsetDataW1.bin,content:/Course/1-1.sarc`.
  Compare first and repeated hits (up to four per path) to visible map,
  course and pad boundaries per mode. Reject absent, ambiguous or premature
  signals. All 14 course-relative events through +460 identical across
  device, device_load and device_menu (parsed TOML comparison).
* `rt45-suite.log`: 258 OS, 123 runtime pass, 1 ignored. Includes ordered
  catch-up, six-channel reference, cross-page state, capped markers and
  repeated extended words below site cutoff. Harness 33 pass.
  `rt45-cross.log`: aarch64-apple-ios release front archive, both markers
  confirmed, SHA-256 `edc8cc4544794c3974710351f6092da420cbc0e2fbc7a0f65b9bcddb435cc38e`.
  Both app products need relink and verification before physical use.
  No new device evidence. Matched routes, time attribution, DSP p95,
  callback drift, listening and separate USB/native proof remain gated.

Use applicable rows each wave, every changed crate in release, record before-fix
failures and results. Proposed harness timing support in RT1; `--seconds` alone
does not retime inputs. `$GAME` is the verified configured absolute portable
folder; `$D` is 1 then 0. Run separately, display awake.

```sh
export PYTHONDONTWRITEBYTECODE=1
python3 scripts/play.py --list
python3 -m unittest scripts.test_play
cargo test --release -p runtime -p os -p front
cargo test --release -p graphics -p shaders
cargo test --release -p os --lib renderer_callback_reserve -- --nocapture
cargo build --locked --release -p front --lib --target aarch64-apple-ios
cargo build --locked --release -p front --features portable-runner --bin nxfront-portable
python3 scripts/play.py nsmbu --exe "$PWD/target/release/nxfront-portable" --env NXGFX_GPU=0 --env "NXRS_PORTABLE_GAME=$GAME" --option "docked=$D" --seconds 1200 --label nsmbu-rt
python3 scripts/play.py report "$RUN"
git diff --check a28637a
```

Baseline add `--env NXRS_WAIT_ACCT=1 --env NXRS_SAMPLE=1` and a short
`--env NXGFX_CHAIN_TRACE=<route-second>:1` at the relevant stretch. Use
`--faults` for transients. Lead mobile build in its checkout:
`NXRS_SOURCE=../nxrs-nsmbu-rt scripts/ipa.sh` (unsigned; inspect `nm -gU`,
`otool -L`, `unzip -l`, then lead's normal signed build/install). Native only
via lead's configured iOS title build/sign path after handoff. Device diagnostics
`NXRS_METRICS=1`, `NXRS_SHOTS=<comma-separated integer seconds>` in Properties;
anchor actual windows from pictures/log, not predicted time. Verify mode via
gear, restart, `oe` and render sizes 1920×1080/1280×720, not just INI.

* After each source change compare normal matched gameplay against diagnostic
  baseline, not toggles. Read every sheet, anomaly table, near-shot and five
  route checks; preserve logs/CSV, inputs and timestamps, equivalent device
  shots/report, audio counters, per-stage p50/95/99/max, memory and load.
  Off-route invalid. Match save, version, controls by game frames, title,
  map, first playable, stand, walk/jump/hop landmarks and timer progression;
  report transitions separately. Keep only reproducible improvements beyond
  run spread or demonstrated correctness fixes. If ambiguous repeat three
  matched routes, report all, revert regressions. New red, corruption, loss,
  altered pace/quality, starvation or missing work invalidates a win.
* Final: three independent runs per mode **each** local portable, real USB,
  native iPad; include cold and warm and ≥10 min extended play per cell.
  Predeclare ≥60 s continuous controllable course movement per run plus the
  matched opening route. Count distinct guest presents and displayed cadence,
  not UI refresh; compare game events/timer to known full-speed route (≤1%
  drift). Target 60 Hz within one boundary frame per 60 s, p95 ≤17.5 ms,
  p99 ≤20 ms, zero >33.33 ms active play. Report every miss and worst 5 s.
  Concurrently 12,000 ordered 240-frame blocks/60 s ±1 at boundaries, 48,000
  source frames/s consumed within callback/queue endpoint accounting, no
  growing backlog, zero dry/fade/drop/overflow, synthetic fallback, slowed
  frames or callback losses after prime, unity progression, no new clipping,
  A/V cue drift ≤one frame over 60 s and RT8 listening. Report startup,
  pause/resume and shutdown counters separately. No lower quality, frame
  generation, rate manipulation, silent substitution or disabled work.
  If missed, publish residual critical path, attainable bound with assumptions,
  failed experiments and next falsifiable change per product/mode.
