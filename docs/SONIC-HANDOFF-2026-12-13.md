# Sonic X Shadow Generations — W3 initial independent review, 13 Dec 2026

Status: partial verification. Reconstructed by the incoming lead from the wave record and
reviewer `ses_d8f7784dfffei27OUN4eAIi6Ab`. No fresh game run. See also
[engine handoff](LEAD-HANDOFF-2026-12-13.md#sonic-x-shadow-generations--w3-still-open).

Paths below are relative to `/Users/chris/Projects/nxrs-sxsg-pack`, branch `SXSG-PACK`,
`f2fec87` plus the unstaged `src/launcher/tests/programs_mac.rs`. Preserve that edit.
The original plan, protected commands and measurements are in `docs/waves/SXSG-PACK.md`.
`W3/` below means `build/sxsg-w3/`.

## Evidence and limits

- The private loader lost the successor bundle ID (`W3/registration/track.log:1547–1589`).
  `b1f7ad7` dispatches through the primary executable (`src/os/src/services/oe.rs:317–331,518–525`;
  `src/cli/src/cc.rs:1427–1500`). `f2fec87` changes RomFS staging. The build reported
  success (`W3/primary-build.log:225–229`).
- The first lock check failed after 12 seconds (`W3/primary/track.log:5–19`).
  The unstaged test waits for a PID-specific socket before the delay and reports the
  lock path. The retry was ready in 519 ms; that cannot establish a cold-start race.
- `W3/primary-ready/track.log:1644–1791,2101–2118`: PID 20626 switched to 20685;
  P1 retained P0 save ownership and received the 64-byte parameter. The successor
  registered the same bundle ID and answered status. Reaching that point implies both
  sampled lock checks passed (`src/launcher/tests/programs_mac.rs:94–118`).
- The log ends at 37.46 s of successor runtime (lines 2229–2232). No final verdict.
  Later probes, reopen, Stop, disappearance and settings persistence remain unverified
  (test lines 112–145). The older `W3/track-after/track.log:2508–2539` used a different
  entry path. `NXRS_NO_ACTIVATE=1` prevents a normal Finder/Dock conclusion.
- Earlier routes under `build/play/20261213-113839-sxsg-after-sonic-mac/` and
  `20261213-114813-sxsg-after-shadow-mac/` reported 30.3 and 25.3 FPS respectively.
  The Sonic run after `87b610d` had one underrun versus 3,745 in `101438`.
  Both routes predate the new dispatch. Audible quality remains unverified.

## First checks when testing resumes

Use the wave's isolated `NXRS_DATA_DIR` and external `NXRS_TEST_PROGRAM_SAVES`,
never live saves. Run `programs_mac::play_stop_and_reopen` with the wave's handoff
environment through the final Cargo result. Record socket timing, lock paths and all
three successor probes. Check normal foreground activation separately, then reverse
handoff, interruption recovery and protected `sonic-mac` and `shadow-mac` routes.
Compare signatures, save/settings inventories, sheets and audio timelines after exit.
Keep the legacy build, active app and all four hidden generations.

## Independent hypotheses and lead review

Reviewer `ses_d8f7784dfffei27OUN4eAIi6Ab`, second pass. Ranked within each issue.
Lead checked the working test, source and saved logs and recomputed frame aggregates.
These are conditional next checks, not new runs. `R` = `W3/primary-ready/track.log`;
six-digit times identify `build/play/20261213-<time>-*/run.log` unless noted.
Source paths below omit `src/`; `T` = `launcher/tests/programs_mac.rs`,
`L` = `cli/src/cc.rs`, `A` = `os/src/media/sink.rs`, `V` = `graphics/src/vk/`.

### Startup lock failure

1. **Unresolved — early probe.** `W3/primary/track.log:5–19` fails at 12.05 s without
   frontend evidence. L:1525–1538 locks before loading code; R:28 was ready in only
   519 ms. Timestamp acquisition, spawn and first answering socket on cold launch.
   Acquisition after 12 s supports waiting for a response, not just T:85 path existence.
2. **Unresolved — early exit.** `launcher/src/services/platform/mod.rs:133–140` discards
   child status; L:1525–1542 can fail. The preceding PID check passed. Capture exit
   status and stderr across probes; disappearance would identify a loader failure to fix.
3. **Unresolved — wrong directory.** L:1460–1500 and T:96–100 derive paths separately;
   R:29,1731 show the expected save owner. Compare held and probed device/inode pairs.
   A differing pair warrants canonicalizing that domain, not loosening either lock.
4. **Supported diagnostic gap; cause unresolved.** T:31–38 conflates successful lock
   acquisition with non-contention errors. Later probes passed. Record exact results
   for held/free/error fixtures and live probes; an OS error would refute “unlocked”.
   Report it distinctly while still requiring `WouldBlock`.

### Successor lifetime and activation

1. **Supported historical registration fix.** `W3/registration/track.log:1548` null ID
   versus R:2102 correct ID after `oe.rs:317–332`. Check both directions for one
   Dock item and stable ID; retain primary dispatch unless identity actually changes.
2. **Supported confounder.** R:12,1715 deliberately suppress activation, although
   R:2032 shows transient focus. Verify ordinary Finder input and key window separately;
   stable focus would remove the need for an activation change.
3. **Unresolved window race.** R:2032–2039 gains then loses focus; L:1451–1459 waits
   for the predecessor. Record frontmost PID and fullscreen notifications in ordinary
   use. Repeated loss at window replacement would justify coordinating activation there.
4. **Unresolved polling overlap.** `launcher/src/flows/play.rs:78–96` uses stored PID;
   T:104–120 samples well after switching. Test Stop/reopen around overlap in a fixture.
   If only the predecessor receives Stop, refresh and reconcile identity before closing.
5. **Unresolved interruption cause.** R:2108–2118 plus T:112–119 put probe two near
   41 s; R ends at 37.46 s. No cancellation or crash marker. Capture supervisor status;
   completion favors interruption, repeatable early exit requires lifecycle diagnosis.

### P1 audio

1. **Strongly supported late release clock.** `105722:2695,2773–2777,2839` shows
   3.034→18.021 ms gaps and 4,319→0 queued frames. Three 240-frame tags at 48 kHz
   allow 15 ms recycling, distinct from total PCM. A:313–332,860–954 and R:2223
   support retaining the scoped activity. Confirm ~3 ms gaps and near-baseline
   underruns across a full route; short recovery cannot exclude other contention.
2. **Unresolved secondary event delay.** A:841–850,901–916 and `os/src/services/audio.rs:82–90`
   separate pacing from guest notification. Recovery needed no event change. Trace tag
   retirement through reappend; only timely pacing followed by late delivery implicates signaling.
3. **Unresolved amplifier.** A:220–275,1389–1426 smooths recovery. Same reserve worked
   in `113839:4002`. Replay measured arrivals in the fixture; persistent gaps with timely
   recycling would justify revisiting reserve recovery, preserving sample counts.
4. **Refuted as initial cause — movie decode.** `101438` metrics rows 34–40 show
   starvation near 31 s, before decoder start at line 3654 (69.673 s). Investigate
   decoder cost only for later dry periods that align with decode despite timely pacing.
5. **Sustained device service loss disfavored.** `085556:5023–24` and `101438:5229–30`
   give 25,715 vs 25,713 callbacks over 274.3 s but 5 vs 3,745 underruns. A:705–725:
   measure callback bursts and lock time; only clustered drains with timely production
   support changing callback buffering. `105722` and `112858` are off-route for FPS.

### Shadow frame time

Lead recomputed `frames-*.csv`, `348 <= guest_s <= 420`: rows / mean frame /
pool sync / GPU ms: `084807` 1551 / 46.44 / 37.46 / 7.54; `094804` 1199 /
34.97 / 28.61 / 7.66; `114813` 1860 / 38.77 / 30.91 / 7.88. Counters overlap.

1. **Supported pool cost; individual mirror unresolved.** `114813:4156,4563` shows
   54.29/29.49 ms taking writes vs 0.21/0.16 uploading. V`mem.rs:2180–2199`
   compares committed ranges. Time each mirror; if the unwatched 624 MB dominates,
   validate narrower dirty tracking against full comparisons including aliases.
2. **Supported pipeline tail.** 26 of 33 frames over 100 ms created pipelines;
   `114813:4335` shows 595.7 ms replay. Seven exceptions exclude a sole cause.
   Match keys and first-use waits on warm traversal; if stalls disappear, pursue
   complete reusable pipeline keys (`graphics/src/lib.rs:93–111`).
3. **Unresolved completion contention.** V`mem.rs:5400–5406`, V`queue.rs:2748–2757`;
   `114813:4563` completion waits need not block submission. Trace `wb_lock` through
   guest wake. Shorten lock scope only if blocked completion delays guest progress.
4. **Confirmed comparison gap.** `094804` metrics end at 401.1 s, `114813` covers
   420 s. Require complete windows plus aligned stage landmarks. A smaller matched
   delta supports window bias, but 25.3 FPS remains below 30 (`114813/report.md:4–18`).
5. **Unresolved descriptor cost.** `114813` frame rows 10999–11005 and
   V`exec.rs:7324–7351` suggest reuse opportunities. GPU mean is only 7.88 ms.
   Compare matched high-draw frames excluding pipeline creation; only residual replay
   cost warrants generation-safe reuse. Texture anomalies require separate visual checks.
