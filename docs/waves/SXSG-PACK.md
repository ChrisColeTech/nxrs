# SXSG-PACK — one application, two programs

**Plan approved with corrections · 2026-12-13 · `SXSG-PACK` at `a28637a`.** Ledger
`docs/32-REMAINING-WORK-PLAN.md:22`. No implementation, game launch, build, device access or
change to the library in the initial investigation (`7ecc3b0`). Work stays in
`/Users/chris/Projects/nxrs-sxsg-pack`, title exclusive. Mac GPU 0 and iPad reserved
NSMBU-RT until explicit handoff (see W0c below). Check off and commit each gate with evidence in this file. The work is
not done at the first smaller bundle, successful link, menu, simulator boot or device install.

### Review disposition and subgates (supersede initial plan below)

**W3 send-back from `2cc221e`.** Exclusive Sonic/GPU 0 and temporary shared
audio/timing ownership while NSMBU-RT idle; 2 h investigation, 4 h implementation.
Compare `085556` with `101438` and Dec 11→`ed9d431` sink, AudioOut, audren,
scheduling and front changes, including NSMBU-RT through `0bd2e0a`. Establish
actual producer, release and device clocks, queue, CPU, focus, environment and
movie divergence. Reproduce before correcting in `src/os/src/media/sink.rs`
or the evidenced caller; preserve renderer semantics. No control toggles.
Test recovery/concurrent locks in `cli/src/mac_publish.rs`, launcher tracking
in `launcher/tests/programs_mac.rs`, extend Shadow coverage and protected
generation verification in `scripts/{scenarios.toml,play_programs.py}`.
Rebuild W3 from original NSP only, retain both inventories and rollback,
>35 GiB free, no W4 publication. Run release suites and both protected M
routes against frozen checks. Defer foreground activation only until unlocked.

**W3 send-back evidence and layout decision.** `4d41338`, `65a4a70`,
`799d731`, `8ddaa5a`: verify active signature on resumed exchange before
retiring journal; reject copied journal and unexpected rollback. Chain
predecessor inventories including original and migrated homes and older
rollback. Test protected move, PID reopen, both directory locks in both
directions. Stage with equality clones. Real launcher `track-before`
11888→12070, `track-after` 17728→17756 both passed, latter 2033 shown,
0 underruns through 71.45 s, focus 0. `lsappinfo info` needs `#pid`, not
`pid=...`; corrected probe in `registration` 18089→18129: primary registered
`com.nxrs.game-01005ea01c0fc000`, private executable **null bundleID**.
Stop succeeded after assertion. Apply planned single-entry fallback to
`cc.rs`, `oe.rs`, signed fixtures and contract. Keep private code pairs,
select through validated inherited index. Move equality cloning ahead of
the full extraction peak, with independent original NSP byte checks.

**Audio diagnosis.** `085556` vs `101438` identical harness flags, GPU 0,
no activation, keep guest focus, 60 Hz limit, docked 1, resolution 1, slow
on. Both inherit options; managed `oe` strips stale data/INI, sends private
parameter, loader binds ExeFS/data/mods; logs and hashes confirm separate
writers and P0 owner. `7a1a6d1` Dec 11 era→`ed9d431`: no AudioOut or
scheduler change; `d3ec3f9` reserve conditional on `start_renderer`,
`b2b2b95`/`b38cb9c` audren publication/measurement. P1 actually calls
`services/audio.rs` AudioOut PCM16 six channels, three 240-frame blocks,
release-event recycling. No SDK rendering. NSMBU through `0bd2e0a`:
`19b1e99` renderer serialization, `694ec8c` scheduler lock, `adb4bd3`
Stop and final sample, `b005757`/`f4cf253` accounting; no playback activity
correction. Preserve these when integrating; no shared branch merge here.

RunningBoard PID 92011 no CPU suppression at 30 s vs 11070/11256/11350
`cpu:Y` after 30.43/30.15/30.14 s. At 31.1 s first dry vs 253 s baseline;
30–45 s sync waits/s 200→107, condition waits 59395→13798 despite process
CPU 368→363%. Same 274.3 s CoreAudio device clock. Not evidence of new
decoder cost or package bytes causing starvation. `a7fc572` UserInitiated
allowing idle sleep alone insufficient: `105722` OFF-ROUTE black title,
20 gates none near shots, 3795 dry. P1 trace 25→35→40 s priority 31→20,
2169→877→840 clock ticks/5 s, max 3.034→18.020→18.021 ms vs 15 ms runway,
queue 4319→173→0. Deterministic 5 s ordered recycle: 18 ms wakes 414
returns/137 dry/119918 slowed frames; 2 ms 999/0/0. No changed accounting.

`87b610d` macOS playback activity adds LatencyCritical while started,
ends on last stop, no idle sleep denial. Local 82 s AppKit timer probe
and `112858` real trace: CPU suppression absent, priority 31, 2170/2226
ticks at 35/40 s, max 3.041/3.030 ms, 1,680,000→1,920,240 appended, queue
4559→4799. One dry. `112858` OFF-ROUTE .301 Green Hill, 20 gates none
near shots. Reject both diagnostic FPS; read both sheets each. `142db5b`
restores exact frozen Sonic timing. Normal `113839` real 6/6, 30.3/26,
one dry, 0.5 s slowed; `114813` Shadow 5/5, 25.3/12.9 over full window.
Repeat final M after entry change. Generations `000000000000000018f0da5812c8d608`
and `000000000000000018f0dc079d1137c8`, 982.9/980.3 s, 74/70 GiB free,
inventories `sxsg-w3-fixed` and `sxsg-w3-latency`. No W4 publication.

CPU tranche ≤30 GiB. Lead confirmed S/O/E. No game run, output mutation, device access
or Mac portable testing. No user library creation/edits. Merge `ed9d431` before code:
`IOS-FIRST.md` reports two physical Start menus after the shared font fix, not gameplay.
General timing harness, scheduler, DSP and pacing belong to NSMBU-RT; isolate save work
and coordinate integration before W6. Portable A64 work stops at contract guards.

- [x] W0a read-only inventory, backup and verify both homes, legacy state and signatures;
  compare FS metadata to save paths, don't merge saves by assumption.
- [x] W0b isolated save-root harness and legacy write protection fixtures. Deny app writes
  for both PIDs during baseline; pre/post hashes incl. signatures and recovery inventory.
- [x] W0c protected diagnostic M pair, all sheets inspected and references recorded.
- [x] W1a explicit per-index source selection, validated family/update planning, `--program`.
- [x] W1b per-program preparation, cache and shader isolation, finalizer boundary and failures
  (private staging API only; real publication and failure injection W3).
- [x] W1c real NSP against W0 legacy staged fingerprints. Repeat on new staging at W3.
- [x] W2a migration fixtures: conflicts, interrupted copies, hostile paths, empty directories.
- [x] W2b writable resolver, runtime and build paths, override tests; real trace due W3.
- [x] W3a Mac assembly and OS handoff; reject case/Unicode aliases and mixed generations.
- [ ] W3b same-volume atomic exchange, fault/stale journal and concurrent build/play
  tests including both programs. Retain rollback through verification. After verification
  allow explicit bounded reclamation only of owned regenerable cache generations outside
  active/rollback/journal references; never auto-prune existing output or player files.
- [ ] W3c launcher integration, real signed build, M and measured disk deltas (no RomFS
  dedup expectation); recheck budget before staging.
- [ ] W4a relink/update failure matrix; W4b warm builds, real relink and M.
- [ ] W5a generated symbol and global lifetime inventory; W5b static link and cold boots.
- [ ] W6a cancellation; W6b memory/service ownership; W6c renderer/media drain;
  W6d same-process 0→1→0 repeated with bounded footprint, thread/handle and VA counts.
- [ ] W7a signed install and capture; W7b both real routes, save/restart and soak.

**W3–4 authorization at `6d3b485`.** GPU 0 reassigned to SXSG-PACK only; iPad
reserved. 106 GiB available at entry, maximum 50 GiB additional, keep >35 GiB
free. Freeze `440f502` route references. Test actual code layout/signature,
successor and publication first; retain W0 and the entire displaced bundle. Use
the original NSP only, no legacy publication. Conditional W4 after signed W3 M.

**W3 CPU evidence, 2026-12-13.** `693ef57` compiled two real loaders with fixture
dylibs. Both launched without argv and replaced a stale positional path with their
own Resources while preserving options. Both refused launch under output lock.
Inside-out ad hoc signing and `codesign --verify --deep --strict` passed before
and after both exits, failed on changed manifest. `17566f1`: both cross-RomFS
directions read distinct real fixture files, missing index refused. Exec subprocesses
received empty and non-empty private unlinked parameters and previous index, missing
loader failed. Guest pop remains once-only. `e4428f1` binds generation, resource,
layout, source, link and ordered object hashes; rejects mixed data. Private transaction
tests cover exclusive first publish, replacement, reversal after failed validation,
stale journal, replay after rollback rename and simulated ENOSPC before/after exchange.
Parallel fork briefly retained a directory lock in the first interruption test;
explicit unlock on Drop corrected it, 3/3 rerun. Release front 29, OS 243, translator
86 unit + 11 integration and DLC subprocess, CLI 95 + 4 before added interruption test.
`697e8fd` freezes W0→rollback identity and copies managed state into per-run homes;
30 harness tests. `a91aac1` derives launcher facts without persisting new keys, guards
cleanup, covers sparse import and mixed generations. `src/launcher` cargo test 168
passed, cargo clippy --all-targets -- -D warnings passed. Real UI checks pending.

**W3 real build started at `a91aac1`.** Rechecked W0 inventory before launch; no
default library. `cargo build --release -p nxrs-cli -p front -p runtime`, then
`bash scripts/build/build_macos.sh`; SHA-256 of nxrs-build, libnxfront.a and libnxrt.a
matched dist. Unrelated 3DS archive and optional spirv-val absent. 102 GiB free.
Build command below with NXGFX_GPU=0, NXRS_DATA_DIR=$PWD/build/sxsg-w3/home
(verified W0 homes copy), Seatbelt deny writes to real Application Support/nxrs and
Library/Caches/nxrs. `build/sxsg-w3/build.log`, generation `000000000000000018f0d68cf4cea200`.
Concurrent nonblocking exclusive lock probes refused at output and isolated P0 home.
Both saves matched W0 immediately after import, P1 absent. Both personal INIs and
distinct compatible cache roots (234/31 MiB) present. This migration applies to the
isolated home only: preserve the displaced legacy settings for the owner's eventual
handoff. No real-library edits.

**W3 additional checks.** `434cc25` real signed fixture fork/exec 0→1, 1→0,
0→0; both inherited directory descriptions, rebound ExeFS and no positional
leakage. `5aebf4f` launcher uses external runtime log, rejects stale settings
writes and keeps the known-good entry through rebuild. Process tests detected
private sibling and nested successor PIDs, rejected an unrelated path and sent
Stop to each matched PID. The first fixture copied `/bin/sleep` and macOS killed
that system binary with signal 9; replaced by a subprocess of the test executable.
Launcher rerun: 169 passed, clippy clean. Real opt-in `programs_mac` test pending.
`bb99c1d`, `5f63cb2`: managed home selection and pre-route artifact audit
including a changed-object negative test. 32 Python tests passed. 81 GiB free
during staging; remeasure before W4, require clone support to fit.

**W3 signed run evidence (2026-12-13; hold acceptance).** `build/sxsg-w3/build.log`:
one `@result ok`, 1031.0 s cold, compile 112.7/573.2 s, link 0.5/0.8 s.
Original NSP rechecked before exchange. `build/backup/sxsg-managed` audited
`000000000000000018f0d68cf4cea200`: 12970/12769 resources, 6064/4893 shader
pairs (zero failed/skipped), both object lists, exactly two loaders and two dylibs,
no nested app. Logical bytes: app 20,407,247,702, external build roots
2,190,603,195, preserved W0 rollback 22,087,620,811. Free 106→79 GiB across
work including builds/runs. W0 displacement verified; all 14 legacy state items
matched isolated migration. Strict deep codesign passed again after both routes;
post-smoke verification matched 55,207 output entries and both original and
isolated homes/caches. User library still absent. No processes left.

GPU 0, protected `build/play/20261213-*-sxsg-after-*-mac`, sheets 1–2 read
for each of four runs, frozen `440f502` checks unchanged. Indicative timings:

* `094804` Shadow PID 10977 normal exit, 33/33, first present 12.820 s
  (baseline 1.981). Distances .011/.016/.015/.238/.245. ARK rail, HUD,
  side view and restart; existing visibility defects unresolved. Six stand-ins,
  314 gate events, 2028 KiB held back outside window, two red target mismatches
  (356 and 498 vs baseline 356 twice; 498 near ledge/step/road). [348,420]
  only has data through ~402 s; 1199 frames, 28.9/21.0 mean/low vs 21.3/7.0,
  p95 34.96 ms, 3960→3987 MB peak 3987, 5 underruns. Replay/prep/pools/
  descriptor/pipeline/GPU 3.44/28.75/28.61/2.90/2.00/7.66 ms.
* `095613`, `100532` Sonic OFF-ROUTE, discard FPS. Title fade then brightness
  instead of slots; second run missed slots only. `199f702` shifted title
  capture 6 s earlier and labelled actual slots before confirmation, preserving
  input sequence and elapsed waits vs W0. `101438` 43/43, distances
  .003/.012/.000/.000/.016/.297 (last close to .300 cutoff). 11331→11350 at
  176.283 s, first presents 1.505/1.637 s. One 64-byte pop from P0. Moving
  movie, slots, brightness and Green Hill. 25 gate events (near select/title/
  first movie), no red or stand-ins. P1 quit and Exit logged; -1 unknown
  non-child status. [226,270] 1099 frames, 24.8/19.0 vs 21.9/9.0, p95
  43.63 ms, 2804→2815 MB peak 3253. Same splits 4.27/34.64/34.63/8.19/
  .76/5.81 ms. Both windows zero skipped draws; both below 30 FPS target.
  Both programs used P0 save, distinct ID/build caches and ID pipelines.
  P0 user1 and user1.work each have gene_NX `1bb27e3c391c` and intact
  system/systemdata `32946f1242f8`; no P1 save.

**Blocking timing finding for lead/NSMBU-RT.** P1 AudioOut underruns
3663/3887/3745 across all three, vs 5 at `085556`. Last: 214.6 s slowed,
244.8 s played vs 1.7/274.2, despite 274.3 s device output in both,
25713 vs 25715 callbacks, same 48 kHz device and slowdown setting. First
movie ends at 133.389 vs 103.399 s, same 1122 decoded pictures. All 316
P1 guest C and object hashes match displaced build, as do layout and link
record; loader differs. No scheduler or audio source changes from branch
base. This does not isolate the linked runtime. Coordinate release-clock,
queue and scheduling diagnostics with timing owner before accepting W3.

**Launcher and Launch Services.** `build/sxsg-w3/launcher.log`: opt-in
`programs_mac` passed, including real Play/Stop, save resolution, settings
and reopen. Inspected `properties/properties.png`. `finder.log`: `open -n`
with isolated home, PID 11472, one registered app, 459 frames shown at 17 s,
capture `finder/launch.png`, clean quit. Focus 0; console reported locked.
Repeat unlocked for foreground input and Dock count through successor, verify
launcher tracking across real switch and full Shadow measurement coverage.
Keep W3b/c open for remaining concurrency/recovery and UI/route acceptance;
do not stage W4 until accepted. Keep both inventories and rollback.

**W0a/b evidence (`b41eb93` integration).** Reconfirmed `main.rs:387` uses
`built.exe.parent()` and `oe.rs:322` only falls back to a nested loader for nonzero index.
`python3 -B scripts/play_programs.py snapshot build/backup/sxsg-pre --output "$O"`:
27,614 output entries (22,870,579,603 logical bytes including signatures), P0 home
8 entries/5,744 bytes, P1 absent. 273 MiB backup including INIs, caches, moved saves,
note and home, byte-verified on copy; entire source inventory matched a second pass.
`PYTHONDONTWRITEBYTECODE=1 python3 -B -m unittest scripts.test_play scripts.test_play_programs`
29 passed (new tests added alongside change; existing unclosed file ResourceWarning).
Seatbelt denied both parent and child writes while allowing run-folder output.

Both `control.nacp` +0x3078 SaveDataOwnerId fields equal P0 (`…c000`), +0x3080/88
both `0x2d4000`. ACI0 +0x20 FS access header offset/length: P0 no extra owners;
P1 FAH +0x14/+0x18 lists offset 28, length 16, one access byte 3 and P0's ID.
The metadata supports application-owned save access, not two independent namespaces
on console. Existing nxrs `savehome.rs:76-105` selects NPDM ID and `services/fs.rs:
1299-1352` mounts under it. P0 has `user1` and `user1.work` copies of `system/systemdata`
with equal SHA-256 prefix `32946f1242f8`. No P1 home does not prove no P1 writes.
Baseline reproduces legacy per-ID behavior on copies, without a shared `NXOS_SAVE`.
For managed builds require matching NACP owner and FS grant within verified family
before sharing save access. Preserve divergent P1 state; never auto-merge. Verify with
isolated writes and mount logs at M. All non-save state stays per-program.

**W0c, 2026-12-13 at `199d45f`.** Lead transferred Mac GPU 0 only. 119 GiB free
at transfer, extra cap 55 GiB, keep >35 GiB free. GPU released after these runs,
112 GiB free (465 MiB `build/play`); request reassignment for the next real pair.
No game rebuild or relink. Never publish with the legacy writer. iPad stays NSMBU-RT.
`NXRS_TEST_PROGRAM_SAVES="$PWD/build/backup/sxsg-pre"` in the external environment
for both wrapper commands below, render diagnostics and GPU 0 verified in run.json.
All five pre/post inventories matched including signatures/modes, original P1 absent.
Seatbelt denied legacy INI and pipeline-cache writes for each process as expected.
Run-local P0 `system/systemdata` (2872 bytes) and P1 `gene_NX` (129908 bytes)
in user1 and work copies confirm different files; legacy behavior only. No original
save touched. Read all nine sheets and anomaly/near-shot tables. Times below use the
program's clock. Measurements indicative, shared-machine load unknown.

* `build/play/20261213-082500-sxsg-base-shadow-mac`: ARK, 30/30, 25.0/9.0 FPS,
  [278,350]. `083137` Sonic: 95/103 s presses hit loading/logos. Rejected; five
  OFF-ROUTE shots on re-report. `083901` with 165 s wait reached Green Hill, 41/41;
  added slot shot, extra Shadow dash and step-right shots and matched title waits.
* `build/play/20261213-084807-sxsg-base-shadow-mac`: PID 90794 only, first present
  1.981 s, 33/33, normal exit. Combined title, Shadow, Story, New Game movie, loading
  at shot 05, rail at 06, boost, side ledge, rightward camera and fall/restart, 0→13→0→27
  rings. **Existing visual limitation:** missing or hard-to-see player and foreground
  road in ARK; no claim of correct geometry. 5/5 references, [348,420] (original window
  shifted 70 s), 21.3/7.0 FPS mean/5% low, frame p95 91.12 ms, 3304→3123 MB peak
  3751, 41 underruns. Stand-ins 5 (near dash/restart/end), gates 207 (76 near run 2),
  held-back 1720 KB, four red lines including two texture 356 target mismatches.
* `build/play/20261213-085556-sxsg-base-sonic-mac`: 43/43, PID 91886→92011,
  ExecuteProgram 176.123 s, control followed 176.3 s, first presents 1.863/1.770 s.
  Title/select, P1 title, moving movie (1122 pictures, 1120 nonblack), repeat interrupted
  at 584, New Game, slots, Green Hill 13.01→55.96 s, 0→22 rings through run/jumps.
  6/6 references, P1 [226,270], 21.9/9.0 FPS, p95 102.80 ms, 2923→2191 MB peak
  3030, 5 P1 underruns. Gates 27 (5 near select and 5 near after hold), no stand-ins,
  four sandbox red lines. P1 logged ctl quit and Exit; `-1` is unknown non-child
  status (`play.py:87`), not a measured exit code. No surviving game PID.
* Mean frame CSV replay/prep(pool)/descriptor/pipeline/GPU ms: P0 5.39/37.63(37.46)/
  2.88/5.76/7.54; P1 4.43/38.79(38.78)/6.56/0.96/6.56. Zero skipped draws in both
  windows, no blacklist notices. Both below target 30. Checkpoints are self-comparisons
  plus the negative replay above; require every shot and inspect gameplay again at W3.
  `python3 -B -m unittest scripts.test_play scripts.test_play_programs`: 29 passed.

**W1 CPU evidence.** `8cb9bb9` explicit open, CLI `programs.rs` preflight and
`pipeline::Product::Stage`. No environment mutations for program selection. Production
writer still uses legacy finalization until W3; do not run a real build at this commit.
Release tests: translator 94 passed, 11 ignored; nxrs-cli 94 passed, 4 ignored. New
synthetic tests added with code (no prior red): encrypted sparse P0/P2 selection, no
patch bleed, duplicate/overflow errors, mismatched IDs/version, partial link refusal,
stale ExeFS, nested/flat shader association. Existing CLI warnings: unused iOS items.
Opt-in `SXSG_NSP="$S" SXSG_KEYS="$K" cargo test --release -p nxrs-cli --bin nxrs-build
programs::tests::sxsg_source_programs -- --ignored --exact` passed (0.95s): read-only
original NSP confirms ordered indices, NCA + NPDM IDs, A64 flags, version 0, both main
build IDs and 831/2972 RomFS counts. No translation, game build or launch.

**W2 CPU evidence.** `dfedbe5` checks the NACP owner, NPDM ID and FS grant;
the original NSP opt-in test passed again including both owner assertions (0.94s).
`5d01fb4` imports into private siblings, verifies bytes, publishes with `RENAME_EXCL`,
and refuses ambiguous `.app.old`/`.app.tmp` trees. Fixtures cover nested P1 settings,
corrupt IDs, warm vs changed build, empty directory retention, failure partway through a
copy, retry, divergent saves and recovery, symlinks, Unicode and case collisions.
`NXRS_DATA_DIR` isolates Mac caches too. `NXOS_SAVE` remains an exact path.
Read-only fixture with private subprocess home passed DLC list/remove/sync.
Runtime uses external state for managed programs only. Pipeline cache device/driver
validation stays in `pcache::attach`; build cache path includes schema v1 and main ID.
Release suites: CLI 96 passed; translator 97 plus private DLC subprocess; front 29,
graphics 406 and OS 242 unit passes. Focused reruns after edits: 14 OS mods/savehome,
3 runtime profiler, 4 CLI program/staging/import and 3 Apple tests plus DLC subprocess.
Existing warnings. No real state imported. W3 must call migration under exclusion before
preparation, pass the correct per-process `NXRS_MODS` to generated C before front setup,
provide the signed manifest and Resources path, verify every write and both save mounts,
and retain rollback. Do not run the legacy writer on the real output.

**Review boundary after W0c.** Re-verified 14 legacy backup items against their
originals and both home snapshots against the inventory. `play_programs.py verify`
matched again. Copied user1/work hashes match within each route: `32946f1242f8`
P0 systemdata, `55b9085a96a2` P1 gene_NX. Do not infer a safe merge from different
file names. Future managed M must use an external `NXRS_TEST_PROGRAM_SAVES` root
and verify app/home inventories against the appropriate generation.

`bb1865e`: output selection now lives only around synchronous `start_main` on
the boot thread. No output-path mutex or signal-handler lookup. The test alternates
0→1→0 with failed starts and an unrelated worker; scope restores on return/unwind.
The profiler threads and startup once flags themselves still require W6 lifecycle work.
`da03a60`: red `legacy_swap_cannot_discard_a_second_program` demonstrated the old
writer accepted a swap losing nested P1 in a synthetic fixture. Green: refuse before
cleanup and again at swap, including `.old`, `.tmp` and managed metadata. Release
`cargo test --release -p runtime -p os -p front -p nxrs-cli` passed; CLI rerun
97 passed, five ignored. No edits to scheduler, DSP, pacing or common timing harness.

**W1c/W2 real-source proof (306.89 s).** `SXSG_BACKUP="$PWD/build/backup/sxsg-pre"
SXSG_NSP="$S" SXSG_KEYS="$K" cargo test --release -p nxrs-cli --bin nxrs-build
programs::tests::sxsg_legacy_proof -- --ignored --exact --nocapture` passed. Exact
runtime ExeFS inventory and bytes including NPDM, control.nacp, every RomFS name,
size and streamed SHA-256 vs W0: P0 831 / 6,280,171,937 bytes, P1 2972 /
12,672,840,426 bytes. No game copy. Migrated actual legacy state twice into the same
private scratch home per program, verified INIs vs backup and pipeline cache/keys,
ASTC pair and recipes vs W0 hashes. Scratch removed, W0 retained. This proves the
legacy source and import, not a new translation or live managed writes. 109 GiB
free at last check; remeasure at staging. Pending W3 integration review before rebuild.

## What the bytes and source say

Only game input: the original US v0 NSP (`S` below), 14,008,277,392 bytes, PFS0, six entries.
Read-only cross-check: its two large entries start at `0x190` and `0x179047990`; the existing
`romfs.source` records point to this same path and length, ranges starting at `0x1c190`
and `0x179063990` inside those entries, the latter compressed. These are provenance clues,
not fresh decryption or proof the built trees are intact. Revalidate from the NSP in W1.
Never use a built `_data`, extracted tree, old executable, USB copy or different title as
source. Do not publish the records: they include local paths and key-related material.

Read each `_data/exefs/main.npdm` META +0x70 → ACI0 +0x10 little endian, META +0xC =
`0x37` (both A64), +0x14 = `0x01000000` (both 16 MiB system resource). Both say
`Application`; both NACP versions say `1.00`. Compare `src/os/src/savehome.rs:29-43`,
`src/cli/src/pipeline.rs:89-105`, `src/os/src/boot.rs:129-132`. Results below are from the
actual trees, NSO header +0x40, `gen/layout.json` and `nxrs.link.json`, not filename guesses.

| Index / program ID | Main build ID (20 non-padding bytes) | Main size / subsdk0, sdk offsets from main | Objects / linked dylib bytes |
|---|---|---|---|
| 0 `01005ea01c0fc000` | `29245e5bfa9bc355b168da16e9346b2ad8abc407` | `0x3e1b000` / `0x4000000`, `0x4800000` | 222 / 186,102,368 |
| 1 `01005ea01c0fc001` | `cf18321e388fe490cdf35e548c70716f490c7f33` | `0x5226000` / `0x5400000`, `0x5c00000` | 316 / 302,964,544 |

**0 = game select + Shadow, 1 = Sonic.** P0 has `raw/character/shadow.pac` and `raw/gedit/`
stage archives; P1 has `Sound/SNG01_GHZ.awb` and `movie/`. Names are insufficient (P1
also contains Shadow assets). The distinct main sizes match the wrong-data failure in
`docs/34-LIBRARY-VALIDATION.md:508-513`; `docs/waves/SONIC-P1.md:93-103,111-112,131-139`
records no switch through Shadow's Story → Space Colony ARK and a logged 0→1 to Sonic's title;
`docs/34*:491-499` follows 1 into Green Hill; `docs/PORT_PLAN.md:964` agrees. These supersede
SONIC-P1's opening hypothesis and A8's original labels. A Windows pass or completing `shadow`
with early Mac presses is not a Mac route check. A8's address collision fix is already merged;
A5/A9/A12 (ledger lines 33-37), prior sparse mapping, tint, sound and blacklist findings
(`34*:501-506`, ledger 555-560,665-672,773) remain regression context, not packaging fixes.

### Duplication census (logical bytes, not `du` blocks)

For each root walked regular files including empty ones; compared exact relative names and
sets of `(length,SHA-256)` over whole files regardless of name. Also hashed file-relative
1 MiB chunks including tails. Repeat on W1 output; require a byte comparison before sharing.

| Tree | P0 files / bytes | P1 files / bytes | Common relative names / equal at name | Distinct equal blobs anywhere / bytes |
|---|---:|---:|---:|---:|
| RomFS | 831 / 6,280,171,937 | 2,972 / 12,672,840,426 | 0 / 0 | 0 / 0 |
| ExeFS | 5 / 31,045,807 | 5 / 32,656,075 | 5 / 3 | 3 / 9,402,434 |
| shaders | 12,132 / 687,276,572 | 9,790 / 203,244,110 | 6 / 5 | 8 / 8,923 |
| NACP + icon | 2 / 117,552 | 2 / 117,552 | 2 / 2 | 2 / 117,552 |

Zero shared aligned RomFS chunks too; does not rule out sub-chunk or embedded duplicates.
Within-program duplicate bytes (total minus distinct) RomFS 638,084 / 26,096,436;
shaders 2,741,024 / 103,713,192. Never merge paths or shader keys by identical bytecode.
Cross-tree opportunity here is **9,528,909 bytes**, mostly `rtld`, `subsdk0`, `sdk`. Same NSO
does not mean same translated code: offsets differ. No basis for one common RomFS, deleting
P1's ~12 GiB, unpacking/repacking archives or sharing pipelines, dispatch, patches or saves.
Prefer APFS copy-on-write clones of verified equal immutable files in staging (including
within-tree wins), ordinary independent files on unsupported storage; no hard links to live
files, symlinks, custom VFS or promised IPA compression. Test independent mutation, hashes,
copy/export and signing; skip clone optimization if safety or cost disproves it. Distinguish
unique content, logical bytes, allocated blocks and measured free-space delta; APFS `du`
does not measure shared extents.

Actual outer app 22,087,620,811 bytes including nested app, internal P1 build **1,404,912,996**
and pipeline caches **245,519,675 / 32,854,011**; P0 build **782,950,596** already outside.
Two 34,016-byte loaders, two 10,093-byte INIs, two `threads.txt`, P0 `save.moved-20261211-214937`
and note. Removing just build and pipeline bytes predicts ~20.40 GB / 19.0 GiB app plus
external storage. Moving bytes does not save total disk by itself. `codesign --verify --deep
--strict` on the current outer app **exited 1**, unsigned subcomponent P0 `.ini`; this does
not establish when it broke. A clean strict check after actual play is a release gate.

### Failure chain and proposed contract

* `src/translator/src/package/app.rs:324-340,360-384,390-432,441-462,527-536` sorts Program
  title IDs relative to minimum, selects by process environment, matches patches by ID,
  takes updated ExeFS and composes RomFS. `src/cli/src/main.rs:355-400` first finishes P0,
  silently falls back to `[0]` on enumeration error, then re-enters the pipeline with
  **`built.exe.parent()`** as outdir and a global index. `pipeline.rs:2177-2223,2376-2459,
  2538-2556,2684-2708,2718-2792` explains both nested paths: P0 already moved into
  `Contents/MacOS` (iOS already packaged!), so P1 builds there, mutating a signed product.
  On iOS this can leave the first IPA without P1. Building P0 again can discard P1 before
  P1 even starts. `carry.rs:13-29,85-116` handles one stem after signing, two renames with
  a gap, limited player files. `relink.rs:245-303,312-353` forgets records early, checks flat
  data, chooses latest by time, scans flat siblings, spells `.exe`/`.dll` even on Mac.
  `42-MACOS-HANDOFF.md:29-61` describes launcher assumptions/fakes, not real relink proof.
* Introduce a validated Apple native multi-program build plan before writes: one stable root,
  application ID, ordered actual indices (not `0..count`), per-program ID, stem, effective
  update/version, build ID, profile/patch/hints fingerprint, target/ABI and layout. Explicit
  index through translator APIs with single-program compatibility wrappers; fail on ambiguous
  families, duplicate/invalid IDs, unsafe components, missing P0 or missing required patch.
  Verify membership and identity again after extraction. No environment leak, swallowed error,
  publication in a per-program loop or guessing from `_p` suffixes. Preserve explicit
  `--program` diagnostics separately; refuse partial overwrite of a managed app. Preserve
  `--no-build` data-only semantics and other targets. Keep legacy readers; additive v2 result,
  exactly one final `@result` for the application (`LAUNCHER_CONTRACT.md:195-205`).
* Mac proposal for managed multi-program builds: one `<N>.app`, sole `CFBundleExecutable=N`,
  stable valid ID derived from base ID, `Contents/MacOS/{N,N_p1}` (private sibling loader,
  no second plist), matching code dylibs alongside, `Contents/Resources/{programs.json,
  N_data,N_p1_data}`. Verify code-only MacOS placement with strict signing fixture first;
  move dylibs to `Contents/Frameworks` with coordinated loader and contract if required.
  Signed versioned manifest binds IDs, relative resources, code, selected cache generation
  and content fingerprints; no private paths, key material or arbitrary executable paths.
  Validate index, stem, containment, NPDM and layout; fail closed if managed metadata damaged.
  Keep `<N>[_pI]_build[_base|_vV]` cache families, gen/obj/nro/link records, private source
  records and logs **outside** under configured output. Stage new cache generations privately,
  reference by immutable ID; never destroy the active relink set on a failed build.
* `cc.rs:1410-1442`, `front/src/lib.rs:526-586`, `os/src/services/oe.rs:249-333,415-483`
  assume adjacent data, inherited arguments and a fresh process. On Mac retain fresh-process
  isolation, resolve both directions from manifest, preserve `exec:` PID protocol, positional
  replacement, options, once-only bytes incl. empty, previous index; relaunch→0 clears both.
  Clear/rebind program-scoped environment (including INI, ExeFS, shaders, caches and save-copy
  routing). Check parameter write/spawn errors, private bounded handoff, cleanup and no
  overlap of guest/cache writers (successor waits for predecessor drain). No in-process
  desktop reset required. Check Dock/Finder activation and launcher tracking through handoff.
  `os/src/services/fs.rs:934-978` needs sibling resources for cross-MountRom in either
  direction; preserve explicit images and test index gaps, no fallback to the current game.
* Keep save roots `NXRS_DATA_DIR` or Application Support/nxrs, `games/<16 lower hex>/save`
  by NPDM; `NXOS_SAVE` stays an exact explicit override. Same program home for writable
  INI, SD, cheats, mutable DLC metadata/content, discovery, screenshots/logs; retain existing
  mods source and route its writable toggles outside. Cache root per program + compatible
  build/driver/schema in Library/Caches; keep crash exclusions durable. Read-only per-program
  assets in app include ExeFS, RomFS, control, required fonts, NROs, prebuilt shaders, profile,
  mods tables and compatible seeds. `translator/src/package/mod.rs:390,511-529` private
  `romfs.source` goes outside, with sanitized source/import facts for launcher, no marker
  dependence at play. Trace writes, including failures: `os/src/boot.rs:243-277`,
  `services/{fs.rs:1044-1071,fsp.rs:38-39}`, `cheats.rs:828-843`, `mods.rs:27-80`,
  `front/src/lib.rs:452-461,534-558`, `runtime/src/fault.rs:240`. A cache redirect alone
  misses `graphics/src/lib.rs:34-38,71-77` (`shaders/live` vs ASTC/recipes/pipeline),
  `vk/live.rs:96-143`, `vk/pipe.rs:214-224,559-560`, `os/src/nvn/mod.rs:319-390`
  (iOS default shared root). Preserve source-backed shader imports per program, never give
  both P0's `--shaders-from`; verify actual manifests, not just CLI success
  (`pipeline.rs:559-636,2616-2635` tolerates prebuild failures).

## Execution card (future, after authorization)

Phase-specific commands, not a script. Wait for each PID. Paths match observed output;
`scripts/play.py:62-67,524-529` default Mac library JSON was absent at inspection. Recheck
actual launcher configuration, keys availability, both homes, path ownership and free space
before writes; resolve any mismatch with lead. Use `--exe` for the real loader. No test game
copies, alternate build roots, `--real-save`, image-name kills, or parallel Sonic instances.

```sh
G='/Users/chris/games/SONIC X SHADOW GENERATIONS [01005EA01C0FC000]'
S="$G/SONIC X SHADOW GENERATIONS [01005EA01C0FC000][v0][US].nsp"
K='/Users/chris/games/App Keys/prod.keys'
N='SONIC X SHADOW GENERATIONS 01005EA01C0FC000v0US'
O="$G/nxrs/$N"
A="$O/$N.app"
E="$A/Contents/MacOS/$N"
I="$G/nxrs-ios/$N"
T="$G/nxrs-ios-sim/$N"
export PYTHONDONTWRITEBYTECODE=1
df -h "$G"
```

**W0c only after handoff and W0a/b.** Protected baseline wrapper runs play.py with
`--exe "$E" --env NXGFX_GPU=0 --diag render`. Never build or relink before the baseline.

```sh
python3 -B scripts/play_programs.py shadow-mac build/backup/sxsg-pre
python3 -B scripts/play_programs.py sonic-mac build/backup/sxsg-pre
```

**W3 after W0c, W1–2 and staging preflight.**

```sh
cargo build --release -p nxrs-cli -p front -p runtime
bash scripts/build/build_macos.sh
B="$PWD/dist/nxrs/nxrs-engine/nxrs-build"
"$B" build "$S" --keys "$K" -o "$N" --outdir "$O" --machine
codesign --verify --deep --strict --verbose=2 "$A"
python3 -B scripts/play.py shadow-mac --exe "$E" --env NXGFX_GPU=0 --label sxsg-after-shadow
python3 -B scripts/play.py sonic-mac --exe "$E" --env NXGFX_GPU=0 --label sxsg-after-sonic
```

**W4 only after signed W3 acceptance.**

```sh
"$B" relink --outdir "$O" -o "$N" --machine
```

**W5–6 simulator and unsigned device build.**

```sh
cargo build --release -p front --target aarch64-apple-ios --target aarch64-apple-ios-sim
B="$PWD/target/release/nxrs-build"
"$B" build "$S" --keys "$K" -o "$N" --target ios-sim --outdir "$T" --machine
python3 -B scripts/play.py smoke --ios-sim "$SIM" --exe "$T/$N.app" --env NXGFX_GPU=0 --diag render
"$B" build "$S" --keys "$K" -o "$N" --target ios --sign none --outdir "$I" --machine
unzip -tq "$I/$N.ipa"
xcrun vtool -show-build "$I/Payload/$N.app/$N"
```

**W7 only on device transfer.**

```sh
"$B" build "$S" --keys "$K" -o "$N" --target ios --sign "$SHA1" --outdir "$I" --machine
codesign --verify --deep --strict "$I/Payload/$N.app"
codesign -d --entitlements - "$I/Payload/$N.app"
xcrun devicectl device install app --device "$UDID" "$I/Payload/$N.app"
xcrun devicectl device process launch --device "$UDID" "$BUNDLE"
xcrun devicectl device copy from --device "$UDID" --domain-type appDataContainer --domain-identifier "$BUNDLE" --source Documents --destination "$RUN/Documents"
```

This is a command key, **not** execution order. Baseline before replacement. Repeat build
for warm test, relink only after W4. Verify dist contains current archives (`build_macos.sh:36-58`
best effort). Use target/release for cross archives (`ios.rs:232-259`). Signing/device lines
only by lead or on explicit transfer, chosen identity/profile, read actual `$BUNDLE` from
plist, unique `$RUN`; `$SIM` is an assigned booted simulator. No uninstall to clear data.

**Every wave below:** run `cargo test --release -p <package>` for each affected package
(`nxrs-cli`, `translator`, `front`, `runtime`, `os`, `graphics`, `config`, `shaders` as
applicable); harness `python3 -B -m unittest scripts.test_play`; in `src/launcher`, `cargo test`
and `cargo clippy --all-targets -- -D warnings`. Add focused failing tests before correction
where possible; record red/green, actual commands, timing and shared-machine load. Fast
fixtures by default; heavy links, GPU and real NSP opt-in. Run relevant Apple cross-builds,
legacy single-program Mac, Windows/Linux flat, A32, web and portable fixtures; request
lead's other-title regressions rather than taking their titles or devices.

**Route gate M** for each published Mac change and after shared runtime integration:
the two normal runs above against one diagnostic baseline pair, unique labels. `scenarios.toml:
560-572,641-652`: inspect title, selection, Story, New Game, ARK rail, boost, ledge, road
and timer/rings (P0, no exec, 278–350 s); selection, 0→1 log and PID/control switch,
movie motion, menu, sustained responsive Green Hill run/jumps (226–270 s P1 clock).
Both target 30 FPS. Read every `build/play/<run>/sheet-*.png`, `run.log`, `run.json`,
`report.md` anomalies, Near each screenshot, route checks, metrics and `--faults` captures
for transient faults. Neither Mac scenario defines checks here: add stable checked shots from
reviewed baseline (`python3 -B scripts/play.py checkpoint build/play/<run>` after defining
checks); adapt waits to observed frames, never accept early inputs, menus or missing checks.
Report steps completed/total, time to first present and switch, FPS/5% low/p95 frame time,
replay splits, memory, audio underruns, red/stand-in/blacklist deltas, image and control
differences. Zero new crashes, lost steps, wrong assets, write failures or diagnostic classes;
investigate repeatable >5% pacing or memory regression on matched stages. OFF-ROUTE invalid.
Stop by owned PID on device loss, retain evidence and correct before repeating.

## Ordered implementation and gates

- [x] **W0 — protect state and establish baseline** (authorization, GPU 0; ~1–4 GiB
  captures/backups plus measured user data). Inventory hashes, permissions, home/save
  and legacy files for both IDs including moved copies, `.old`/`.tmp`, mods, DLC,
  settings and caches. Back up player state separately, verify direction and hashes,
  restore after experiments. Never run a legacy rebuild to demonstrate deletion.
  `scripts/play.py:359-388,434-444,548-555` currently copies only P0 and P1 inherits
  `NXOS_SAVE`; baseline that limitation explicitly. Add multi-root isolated save support
  in `scripts/{play.py,test_play.py,scenarios.toml,checkpoints.json}` (new runner:
  copied per-ID homes via `NXRS_DATA_DIR`, no shared override; retain single-save API).
  Test empty/different saves, PID following, split clocks, legacy paths. Run M baseline on
  installed loader, record its provenance; if timing drifts capture denser selection/stage
  shots before defining references. Require both stage sequences and unchanged real saves.

- [ ] **W1 — compile a complete set, publish nothing partial** (W0; ~6–12 GiB target
  plus ~2–4 GiB external objects, ~20–24 GiB when staging real payload in W3).
  `translator/src/package/{app,mod,synthetic}.rs`, `cli/src/{main,pipeline,cc,relink}.rs`,
  new `programs.rs`: explicit plan above, separate per-program translation/data/link inputs
  from platform finalizer. Key gen/object reuse by ISA, triple, origin, namespace, header,
  compiler flags, effective ExeFS/patches, hints and version; join shader jobs before next
  profile. No change of default writer until W3. Test synthetic sparse 0/2, duplicate/foreign
  IDs, explicit index, corrupt enumeration, base/embedded/left-out/separate update and
  mismatched/partial patch, per-program shader inputs, failed second job, one machine result.
  Real build command first safe at W3: compare both NPDM/NSO IDs, module sizes, files and
  hashes against census. If only one patch exists, inspect CNMT coverage before allowing
  intentional base inheritance; no silent mixed build. No real update/DLC supplied.

- [ ] **W2 — writable roots and lossless migration** (W1; ~1 GiB plus actual state and
  compatible cache copies; no device). New path resolver under `os/src`, `savehome.rs`,
  `boot.rs`, `services/{fs,fsp,oe}.rs`, `nvn/mod.rs`, mods/cheats, front, runtime and
  graphics paths listed above; CLI `carry`, mods, cheats, DLC and marker readers.
  Resolve before setup/logging and before build-time patch ingestion. Enumerate nested,
  flat, previous and managed layouts per verified ID. Copy to unique private staging,
  fsync and compare bytes including empty directories, install missing files only. Preserve
  differing versions under explicit recovery names, report both paths, keep authoritative
  home; stop ambiguous migration. Never trust symlinks, silently ignore unreadable entries,
  delete unknown files or let legacy cleanup consume P1. Keep legacy move notes. Migrate
  compatible pipeline/ASTC/live/recipe state; preserve incompatible originals and all
  blacklist information. Test interrupted copy/resume, divergent saves, nested P1 INI,
  corrupt IDs, no home, read-only app, DLC sync/removal, overrides and distinct warm caches.
  Trace writes under M at W3; any app write or home mismatch blocks replacement.

- [ ] **W3 — one Mac app and real handoff** (W1–2; allow ~25–30 GiB additional for
  staging with prior app retained). `cli/src/{pipeline,cc,carry}.rs`, new Mac assembler,
  `os/src/services/{oe,fs}.rs`, `front/src/lib.rs`, launcher `model/{game,args,ios_build}`,
  `services/{sources,markers,build_facts,save_home,kept_saves,dlc_files,build_move,
  platform/macos_process}`, flows, fake engine, CLI/UI tests and contract together.
  `game.rs:90-119` currently puts everything beside loader, `macos_process.rs:81-82`
  matches only primary/flat; use validated manifest facts via services, pure model paths,
  no engine linking, no Qt schema break. Detect either PID incl. legacy nested P1; prevent
  build/play/remove races, duplicate import or exposing helper as a game. Verify launch
  with/without data argv, first positional rewrite, both directions, previous/parameter
  once, relaunch, unknown index, failure and MountRom with real file reads in fixtures.
  Assemble privately, apply equality clones, sign code inside-out then outer once, strict
  verify before publish. Test transaction below. Run full build and M, Finder and launcher
  Play/Stop on isolated saves, capture Properties, settings persistence, Open save, import,
  move/delete safeguards (destructive cases fixtures only). Require one visible app, no
  nested app, no build files/private records/writes in it, two valid code/data pairs,
  signature and resource inventory stable after both exits. If duplicate Dock items or
  activation fail, test one loader selecting the same two dylibs by validated private index.

- [ ] **W4 — transactional relink, updates and repeat builds** (W3; budget another
  ~22–27 GiB worst case without clones). `cli/src/{main,relink,cc,pipeline,carry}.rs`,
  launcher build facts, update/import/relink tests, `docs/LAUNCHER_CONTRACT.md:67-87,
  207-220,248-255`. Match signed active generation, never newest mtime independently.
  Preflight all records, target, ABI, object hashes/order, compiler/link libs, data IDs and
  variants before linking either; regenerate loaders, refresh both dylibs, sign staged app,
  swap once. Preserve data hashes, no source read or guest retranslation/recompile.
  Legacy without trustworthy pair requires one full NSP rebuild, no guessed relink.
  Test stale/future record, missing P1 object, wrong target/headers, link/sign interruption,
  update→base→update, DLC and `--no-shaders` preserving compatible resources. Exercise
  warm CLI build twice, real CLI relink, launcher `--select-title "SONIC X SHADOW GENERATIONS"
  --relink` when registered, M after rebuild and relink. Require zero unchanged guest units
  recompiled on warm hit, matching before/after save, INI and immutable data hashes and
  readable caches; record timings. No iOS relink claim (`47*:405-409`).

- [ ] **W5 — native A64 iOS dual link and cold boot proof** (W1, W2, stable IOS-FIRST
  integration; sequence after Mac; ~22–26 GiB sim + ~19–21 GiB installed, device output
  ~42–48 GiB separately). `translator/src/aot/emit.rs:21`, CLI `pipeline.rs:414-460,
  2092-2125,2364-2372,2542-2545,1654-1699`, `cc.rs:260-274`, `ios.rs:126-196,267-299,
  492-541,627-650,819-845,1024ff`. One static executable and engine, one plist, legal,
  icon, bundle ID from P0, both sibling data trees, program registry and one ZIP64 IPA.
  `nm -gjU` over the 222/316 Mac objects found 121,517 / 154,191 distinct external
  definitions, **1,558 overlapping names** including `_f_7000000000`. Hidden visibility
  alone is insufficient. Prefix every generated external definition and reference per
  program (guest functions/direct calls, tables, patch flags, profiling and entry),
  not runtime imports. Emit static-lifetime module descriptors/init callbacks, link one
  selector stub; inspect `nm`, link map, relocations, branch islands/ranges, `otool -L`,
  `vtool`, ZIP modes/CRC and signed contents. If static link hits range/size limits,
  measure failing relocations, split translation units/order code, then evaluate separately
  signed bundled frameworks with one host ABI; no loose downloaded native modules.
  Test colliding synthetic programs at identical guest addresses with distinct callbacks,
  unsupported ISA, missing assets and second-link failure. Run simulator command per
  selected index via test-only startup selector; compare IDs, initializer traces, mounts,
  layout and first fault. Device unsigned command checks structure only; `--sign none`
  intentionally lacks team/resource seal (`IOS-A64.md:91-103`). No selection pass yet.

- [ ] **W6 — repeatable guest sessions** (W5; ~2–6 GiB incremental tests/traces, real
  rebuild peaks as W5; coordinate runtime ownership first). This is required engineering,
  not a second call to `nxfront_main`. See lifecycle and memory gates below. Implement in
  independently tested commits: (a) session owner and cooperative thread cancellation;
  (b) resettable dispatch, memory, scheduler, services, mounts and settings; (c) audio,
  renderer, pipelines, controls and lifecycle drain; (d) bind ExecuteProgram and relaunch.
  Test each with an alternating two-program fixture, async callbacks in flight, blocked
  waits, reused addresses poisoned with old bytes, stale handles, wrong/oversize target
  parameters, quit/background races and forced drain failure. Require 20 consecutive
  0→1→0 cycles with one PID, one window, no stale callbacks, orphan threads, leaked handles,
  cross-save/cache writes or cumulative mapped regions. On timeout identify the owner
  from thread/queue dumps, fix and repeat before real hardware. Rerun M and single-title
  lifecycle tests. Simulator proves CPU transitions only if real rendering still blocked.

- [ ] **W7 — device release gate** (W5–6, lead releases device and integrated A64
  renderer; allow ≥30 GiB device free for app, up to 4 GiB guest files and diagnostics,
  more for installation staging, check actual free bytes). Signed commands above; iOS
  17+ compatible arm64 hardware, paired Developer Mode, selected valid team/profile,
  verify actual entitlements, sampler/resource limits, VA and available memory on target.
  Back up and compare both Documents saves/INIs before install and after; use isolated
  session save copies, no existing data replacement. Use `NXRS_SHOTS=10,30,60,...` with
  actual numeric times in Documents/env.txt (`front/src/lib.rs:404-425`), per-generation
  capture names and metrics; collect Documents, device log, jetsam/IPS and manual touch/pad
  evidence. Same two M routes with inputs **after visible readiness**, not desktop wall
  times: title/select→Shadow Story→ARK boost and jumps; fresh select→Sonic→movie/menu→
  Green Hill movement, rings and timer. Check return/relaunch via guest where offered,
  fixture otherwise, three alternating selections plus cold restart/resume, suspend during
  load and play, controller, audio by ear and sync, 10 min gameplay per program. Require
  same PID for in-app switch, actual presented frames before/after, previous/parameter
  semantics, correct saves after restart, strict post-build seal, zero bundle writes or
  crashes; report frame pacing vs 30, footprint/available memory, thread counts and switch
  time per cycle. If install, shaders, fonts, VA, GPU or jetsam blocks, retain logs and
  isolate first failed stage with lead; neither a simulator nor manual relaunch closes W7.

### Native lifecycle and address gates for W5–7

`47*:141,219,363,505,731` describes a reference exit/reopen, planned refusal and a known
gap; actual `oe.rs:418-483` attempts a child and exits. Neither child launch, notification
reopen, private terminate APIs nor a persisted flag is a seamless iOS switch. A manually
reopened cold selector can isolate boot failures only. `front/src/hosted.rs:8-17,305-444`
is also one-shot. Keep UIKit/winit, layer, audio session and system observers once on
main (`window_macos.rs:79-98,664-697,924`); move guest boot out of the one-shot worker
`front/src/lib.rs:692-747` into a generation supervisor with owned args and module tables.

1. `Running(i)` → validate target, guest range and capped length before copying, enqueue
   owned switch bytes/previous or fresh relaunch→0 exactly once. Reject competing requests.
   Deliver via per-session OE state, not static POPPED/FILE or process env. Separate Quit,
   fatal, background and switch. Pause new guest work; yield via `runtime/src/boundary.rs:
   54-114` and guest safe points (include translated loops), wake waits, return through
   normal Rust frames; never jump over destructors. Change exit interception before
   `runtime/src/process.rs:253-289` and `front/src/lib.rs:177-270,327-348` watchdog/exit.
2. `Draining` → freeze input, quiesce guest writers, finish durable saves, cancel/join
   guest, scheduler, I/O, media, audio and prewarm workers; complete real GPU submissions,
   cache writes and screenshots while memory is valid. Unbind callbacks by generation,
   close mounts/handles, release pools, Metal/Vulkan resources and guest backing. Keep
   event loop responsive; no restart while suspended. Timeout/fault → visible stopped
   state with logs, never reuse live pointers or synthesize completion.
3. `Starting(j)` → replace process-lifetime references with scoped owned session handles
   and checked generations, not unsafe clearing of statics. Inventory every thread, TLS,
   timer, callback and singleton; starting points `runtime/src/{dispatch.rs:81,225,
   process.rs:32,79}`, `os/src/{boot.rs:29-30,207,385,mem.rs:92,sched.rs:61-76}`,
   `graphics/src/vk/{mod.rs:109-131,pcache.rs:117}`, `config/src/lib.rs:32-55`,
   `front/src/lib.rs:53-63`. Rebuild patches, host functions, dispatch, guest pages,
   profile, fs, per-ID Documents state, cache and clocks before resuming. Device loss
   stops verification. No `dlclose` reset assumption.
4. Both existing desktop bases `0x7000000000` are wrong for iOS. Regenerate each
   independently at `0x400000000` device (low 12 GiB) or `0x7100000000` sim (low 448 GiB).
   Main through SDK span estimates `0x53e7000` / `0x67e7000` (SDK `0xbe7000`); verify
   actual layout including NROs, stubs, rounding and shared views against 256 MiB **per
   active session**. `runtime/src/ios_layout.rs:5-28`, `mem.rs:152-158,530-570,690-742`:
   claim one non-overwriting 4,609 MiB window before graphics, keep reservation across
   resets, reinitialize only owned pages, inaccessible host calls, kernel and ASLR bounds.
   Both NPDMs select VAM unlike Odyssey: expect 256/512/3328 MiB stack/heap/alias at
   default `0xcd500000` pool (`os/src/profile.rs:31-37,132-148`); measure actual static
   allocator reservations, SetHeapSize, MapPhysicalMemory high-water and view demand.
   Reject overflow. If insufficient, trace requests and test bounded split adjustments
   with IOS-FIRST; larger fixed VA requires measured support, otherwise address translation
   is a separate deep prerequisite. `guestfile.rs:1-12,53-64` reduces footprint, not VA.
   One window leaves ~1,535 MiB of the previously measured 6 GiB VA budget for other
   allocations; two resident guests are not viable by that evidence. Measure both native
   text mappings, driver and thread reservations; never infer jetsam room from VA.

### Publication, rollback and coordination

* All builds: unique owned staging on same volume, serialize by title with launcher/CLI
  and running-process checks (including P1), no shared wave lock files. Validate all
  resources, cache records and external migration before commit. On Mac use tested
  `renameatx_np(RENAME_SWAP)` for the complete directory, rename for first publish;
  fsync journal and parent, record generation transition, recover by reading active
  manifest after interruption. Refuse unsupported exchange rather than delete-first.
  Keep displaced generation outside discovery under recovery name until acceptance.
  For iOS publish complete Payload/IPA/build.json as a versioned set with atomic
  generation selection or exchange their containing directory (separate out live log
  and cache storage first); never announce a stale IPA. Inject failure before/after
  every rename, disk full, denied signing, cancellation, P1 failure and stale journal.
  Rollback by verified exchange of prior complete generation and matching records;
  preserve newer home data and conflicting copies, recheck hashes and direction, never
  roll back player progress. No automatic pruning of unknown or unverified data.
* Space at inspection `df -h`: **118 GiB available shared**. Estimates are incremental,
  not simultaneous allowances; reserve room for old+new, warm transaction, caches,
  run evidence and other waves. Serial Mac → sim → device; remeasure before every
  stage, account for retained rollback sets and full copies if no clones. If tight,
  defer hardware packaging and coordinate scratch/owned artifact retention with lead,
  never delete real outputs or another tree. No modifying A64/NSMBU worktrees.
* `docs/waves/IOS-A64.md:38-47,74-89,91-103` and `47*:606-640` supersede optimistic
  simulator assumptions: 16 vs 384 samplers, 62 vs 1,912 resources. Ledger line 26
  supersedes the earlier hardware gap: Odyssey reached nnMain, **0 presents** at 33.7 s,
  two shader write errors and missing font. Coordinate IOS-FIRST's fixes in boot, VA,
  shader/live roots, fonts, iOS stub/signing and renderer before integrating; measure
  Sonic separately. Agree interfaces and commit order with NSMBU-RT for scheduler,
  audio, config, hosted teardown, graphics and harness; take reviewed merged baseline
  via lead before overlapping edits. Keep native and portable timing separate; no
  owner-cancelled NSMBU benchmark. Lead owns ledger, integration, other-title tests and
  quiet-machine measurements. Release Mac separately if device proof remains blocked.
* **Portable boundary** (`48A*:10-26,53-62,79-94`, contract 428-432,539-557,
  `pipeline.rs:2092-2102`): native per-title IPA is not standalone USB. Format 1 and
  format 2 currently require A32; keep explicit early refusal and test no partial export.
  Ledger lines 20-28 supersede old A32 progress text but prove no portable A64 support.
  Future portable Sonic requires a versioned multi-program data-only manifest, validated
  A64 NSO loader/interpreter, relocation, SIMD/atomics, callbacks, bounded guest memory
  without local game backing, all required prepared assets, one generic signed player,
  session teardown above, security-scoped read-only drive through both programs, disconnect
  recovery and device write tracing. No JIT, native code on USB, hidden local staging,
  per-title player rebuild or assuming NSMBU performance. Coordinate that separate
  player/format work before offering it. No portable success inferred from native gates.
