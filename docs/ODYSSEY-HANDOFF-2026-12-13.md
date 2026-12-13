# Odyssey — native A64 iPad handoff, 13 December 2026

Incoming lead reconstruction, pending independent review. Original author unavailable:
the outgoing lead had no verified Odyssey address or separate author handoff.
Sources: [IOS-A64](waves/IOS-A64.md), [IOS-FIRST](waves/IOS-FIRST.md), and
`build/play/{ios-a64-ipad,ios-first}/` in `/Users/chris/Projects/nxrs-ios-launcher`
on `gameplay-harness` at `b2308fb`. Measurements below are historical.

## Reproduction and changes

- `b461233`: native A64 layout, linking and packaging. See `src/runtime/src/ios_layout.rs`
  and IOS-A64 lines 17–34 for the original v0 NSP command, version and build output.
  The earlier CLI rejected the target; the subsequent build translated 115,558 functions.
  Simulator sampler limits make physical A14 captures the relevant evidence.
- `5007acc`: the installed build polled `GetSharedFontLoadState` every 100 ms.
  No font data was available from the Windows paths. The fallback supplies bundled Hind
  after player fonts. See IOS-FIRST lines 17–28 and `ios-first/trace.log`, `trace/threads.txt`.
- Historical environment: native `com.nxrs.t0100000000010000`, iPadOS 18.6, A14.
  The Payload app was separately signed; the CLI IPA was unsigned. See `ios-first/`
  logs `tests-os.log`, `cross-font.log`, `build-font.log`, `install-font.log`.
  Timed console runs used `NXRS_SHOTS` and separate temporary `NXOS_SAVE` roots.

## Observations and open questions

IOS-FIRST lines 42–60: zero presents at 33.695 s before the fallback. Afterwards
`font.log` reports first present at 4.746 s; `normal.log` at 4.832 s and 1,625
presents by 33.156 s, peak footprint 859 MB. `font.jpg` and `normal.jpg` record the
guide and animated Start screen. No recorded attempt establishes input failure or
gameplay past Start. Sampler capacity, two shader write errors, a stage header
mismatch and 24 unknown stages did not prevent presentation.

First future check: correlate one Start input with guest-visible state and a captured
menu transition, then movement, rendering, audio and protected save/restart. Match
shader paths, stages and glyph warnings to visible defects before proposing fixes.
Preserve `original/Documents`, the installed app, saves and the signed build.

## Independent hypotheses and lead review

Reviewer `ses_d8f7607e9ffeYIYjgcEOHl2gzu`. Lead checked historical logs, code and
the packaged font character map. Ranked within each issue; no new device experiment.
N/F/T = `build/play/ios-first/{normal,font,trace}.log` respectively. Source paths
omit `src/`. M = `os/src/services/misc.rs`, H = `os/src/services/hid.rs`,
G = `graphics/src/`, P = `shaders/src/prebuild.rs`. Log numbers count LF lines.

### Startup

1. **Supported missing bytes.** T:1084–85 vs F:441–45 and N:302; M:404–437 checks
   actual slots. Confirm getter→size→load→present on relink. Keep real data-backed readiness.
2. **Supported override risk, not observed here.** M:375–382 returns directly on
   unreadable `NXOS_FONT`. Exercise missing/empty/corrupt files; if valid fallback is
   bypassed, validate the override and fall through with a diagnostic.
3. **Memory failure disfavored.** N:215–218,701 shows backing and successful menu.
   Check pressure during scene transition; only correlated allocation failure warrants
   layout or backing changes.
4. **Shader errors refuted as sufficient startup blocker.** N:261,271–272 precede
   successful presentation. Trace first consuming draw before correcting a specific record.
5. **Generic deadlock disfavored.** IOS-FIRST:19–28 resolves repeated LR to polling.
   Compare thread snapshots on recurrence; only a different blocked dependency warrants
   scheduler work.

### Confirm input

1. **Unresolved, no demonstrated A failure.** F:404,878 records FullKey query and
   touchscreen input, not confirm. H:396–404: trace deliberate A down/up; bit 0 and
   a changed screen would close basic guest confirm without a code change.
2. **Possible hit-test miss.** `front/adapter/ios_pad.m:338–344` passes unclaimed
   touches through. N:205 reports the pad, not geometry. Compare UIKit view and guest
   state; touchscreen-only response at visible A warrants hit-region correction.
3. **Possible gating.** `front/src/window_macos.rs:247–297`, `os/src/input/mod.rs:51–57`.
   Rendering does not prove focus. Compare focus and real vs scripted transitions;
   missing real state under incorrect gating would localize frontend work.
4. **Unproven mapping/style.** `os/src/input/gc_apple.m:6–17,42` maps by position;
   N:205 had no controller. Compare virtual A and physical right face at guest ID 0.
   Wrong bit favors mapping correction; empty state favors style investigation.
5. **Supported history limitation, impact unknown.** H:411–423 duplicates state.
   If spaced press/release edges reach guest yet fail, inspect actual history reads
   before implementing distinct samples.

### Live shader writes

1. **Confirmed root mismatch.** N:221 vs 271–272: ordinary caches are writable,
   live keys `2db21722e770e49a` and `2b010ecb6a825a30` target `.app` via
   G`lib.rs:33–39`, P:543. Verify resolved roots; keep derived output separate.
2. **Confirmed downstream dependency, not yet reached.** G`vk/live.rs:140–144`,
   P:613 and `shaders/src/xlate.rs:23,52–96` require external `dmsh_xlate`.
   A writable root alone cannot supply it. Check packaged coverage first; prefer
   build-time records or a genuine in-process translator if required.
3. **Possible runtime variants.** `build-font.log:41–46` reused 27,210 records,
   not proof of full coverage. Match both keys to SPIR-V and reflection; absent
   valid variants warrant derivation from approved inputs at build time.
4. **Possible key/staging mismatch.** Same keys recur (F and N); compare control
   bytes, build keys and bundled files (`cli/src/pipeline.rs:574–578`). Source match
   with different key implicates normalization; manifest-only match implicates staging.
5. **Supported partial-cache risk.** P:543 precedes tool discovery; G`vk/live.rs:215–219`
   and G`vk/shader.rs:1177–79` accept directory existence. Test empty `spv/` for
   false presence; publish validated records atomically. Current EPERM precedes this.

### Stage failures

N:343–367: one header mismatch, 24 unknown stages. P:412–430 checks before writes.
Permissions cannot explain stage detection. None yet tied to a missing visible object.

1. **Unresolved late writes.** G`nvn/prog.rs:97–168` retries failed keys. Compare
   registration and first-bind bytes; changes favor refreshing from committed data.
2. **Plausible unused registrations.** G`nvn/prog.rs:332–347` requests early; N:379
   shows zero skipped draws. Join key→bind→draw; zero consumers defers visual attribution.
3. **Unresolved pool offset.** G`nvn/prog.rs:32–77,209–219`; compare bounded code
   regions with known originals. Consistent skew supports fixing extraction.
4. **Unproven header variant.** P:412–420 vs 27,210 accepted records. Stable valid
   unfamiliar headers warrant a narrow decoder fixture, never a guessed stage.
5. **Possible stale control.** G`nvn/prog.rs:137–149,338–342` retains bytes because
   storage can expire. Repeated keys weaken random corruption. Compare retained and
   valid later bytes; reuse of original storage favors owned control data.

### Samplers and geometry

1. **Reservation confirmed, actual overflow unresolved.** N:204,261 shows 4096
   reserved vs 640 capacity. Trace maximum reserved, registered and consumed IDs;
   low usage would leave only a reservation warning.
2. **Real high IDs would be rejected.** G`vk/tables.rs:1318–1332`. Find first
   consuming draw above capacity before implementing bounded remapping.
3. **Possible cumulative bases.** G`nvn/pool.rs:19–69,399–403` aligns pool bases.
   Small local IDs crossing 640 after transitions would favor lifetime-safe reuse.
4. **Possible silent fallback.** G`vk/exec.rs:5747` uses a dummy sampler. Zero skips
   do not exclude wrong filtering. Match misses to images before fixing registration.
5. **Separate restart risk.** N:306,326,329,333,472; G`vk/exec.rs:8122–29`.
   Match all-ones indices to corrupted topology; convert only proven incompatible draws.

### Frame 146 and shorter stalls

1. **Supported correlation, causation unresolved.** N:368–370 shows 1024.8/1005 ms
   core waits near a 1033 ms frame. `os/src/sched.rs:278–296` identifies the holder at
   takeover only. Trace ownership and PCs across 7–9 s before changing checkpoints.
2. **Possible long producer work.** Same records show 1016.7 ms replay idle.
   Align host-call spans and guest samples; long blocking calls favor releasing
   ownership at the measured boundary, active work favors targeted checkpoints.
3. **Supported other upload stalls.** N:331,473 show 31.2/85.8 ms uploads, zero
   on frame 146. Trace first-use IDs; repeated uploads favor reuse improvements.
4. **Other pipeline hitches plausible.** F:947,1011 vs zero pipelines on N:370.
   Match lookup waits to keys; prepare only demonstrated first-use misses.
5. **GPU saturation disfavored.** N:370 GPU 4 ms, replay 0.1 ms. Require an
   overlapping driver or shader wait before changing the graphics wait path.

### Font coverage

1. **Confirmed limited cmap.** Lead `fc-query` on `os/third_party/fonts/Hind-Regular.ttf`
   found Latin and selected symbols, no kana/CJK/Hangul. English captures remain
   readable. Check requested code points before supplying licensed additional fonts.
2. **Confirmed shared fallback.** M:414–423 aliases missing slots. Compare addresses
   across locales; identical faces lacking required characters favor slot-specific assets.
3. **Possible malformed readiness.** M:375–378,435 tests presence, not parseability.
   Exercise empty/truncated overrides; reject invalid data if reported ready.
4. **Possible game atlas issue.** F:441–445 proves loading only. Correlate glyphs
   with atlas draws; no shared-font use shifts investigation to texture handling.
5. **SDK parsing disfavored.** M:391–401,435–437 and successful English Start.
   If mapped glyphs fail, compare SDK metrics and supplied size before ABI changes.

### Simulator

1. **Confirmed descriptor refusal.** `build/play/20261213-073046-ios-a64-window/run.log:257`
   needs 384 samplers vs 16. Reproduce with limits fixture; only a compatible layout
   could support it. Keep validation.
2. **Possible unchecked initialization failure.** G`nvn/device.rs:245` returns zero;
   line 258 reads `0x30`. Inspect guest caller before attributing the fault or
   providing a clean unsupported-device exit.
3. **Supported device distinction.** N:204 succeeds. Compare actual capability tiers
   (`docs/47-IOS-IPA-PORT-PLAN.md:608–635`); constrain any workaround to affected limits.
4. **Backing explanation disfavored.** `072513`, `072735`, `073046` logs end in
   the same read despite backing changes. Reopen only for a distinct earlier fault.

### Audio

1. **Menu silence unresolved.** N:708 has zero nonzero blocks, F:1031–32 has 305.
   Check known audible selection before diagnosing missing sound.
2. **Possible startup starvation.** Both show two underruns. Match queue drops to
   scheduler waits before targeting startup timing.
3. **Possible guest mix issue.** `os/src/services/audren.rs:910–948`; if active
   voices produce silent blocks in a known scene, inspect channel/downmix arithmetic.
4. **Possible output routing.** `os/src/media/sink.rs:655–693` permits mix capture.
   Nonzero mix with silent speakers implicates route/mute; listening is still required.
5. **Menu DSP overload disfavored.** N:647 mean/max 0.37/1.55 ms vs 5 ms.
   Check production and callback tails in gameplay before pursuing DSP changes.
