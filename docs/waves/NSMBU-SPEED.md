# NSMBU-SPEED — portable A32 interpreter speed on the A14

Branch `NSMBU-SPEED`, base `e912539`. NSMBU only. Deadline 5 h. Ledger row NS1.
Host work first; the iPad belongs to another wave until the lead releases it.
No Mac game and no Mac GPU.

## Baseline (NSMBU-RT-COURSE, Acorn Plains-1, recovered save)

| | Handheld | Docked |
|---|---|---|
| FPS | 22.93 | 20.24 |
| audio blocks/s (of 200) | 167.3 | 147.5 |
| frame ms p50 / p95 / p99 | 42.7 / 46.7 / 56.6 | 48.1 / 52.9 / 58.9 |

In the course, audio renderer `0x100b` and main `0x1001` each use 96-97% of a
core (`seed-hh.9JiDdBJA/title/run.log`, 275-285 s). GPU is 11-13 ms. Both
threads are bound by interpreted A32.

## Plan

1. Confirm where time goes on the host, on the same ARM64 family: an opt-in
   timing test that runs loops made of the sampled guest words through the
   real hosted path (`Mapped`, backed guest pages, live permission checks),
   in ns per guest instruction, per class (decoded ALU, load/store, stack,
   extended scalar, NEON, VFP flags).
2. Correct the largest costs first, in `src/runtime/src/a32/portable/`:
   cached decode forms for the sampled extended words, lane-width
   specialised NEON, and cheaper dispatch or memory checks where the timing
   shows them. No JIT, no skipped work, no audio threshold change.
3. Each new form is compared with the existing interpreter (all registers,
   flags, memory bytes, faults) over generated operands and encodings.
4. A change that moves nothing in the timing test is taken out. The result
   counts only from a device course run in Handheld and Docked on the
   NSMBU-RT-COURSE route, against the table above.

## Built

* `portable/forms.rs`: data processing, single and halfword transfers,
  LDM/STM, multiplies, the media forms, VFP, VMRS flags and exclusives keep
  their decode in the shared cache instead of walking `scalar`'s decode chain
  on every execution.
* `portable/neon.rs`: VLD1/VST1 of whole D registers, integer
  VADD/VSUB/VQADD/VQSUB, VMULL/VMLAL/VMLSL and the narrowing right shifts, on
  whole host lanes (the reference works lane by lane in `i128`).
* `Memory::{read_words,write_words}`: one permission check for a multi-word
  transfer. A declined span takes the old word-by-word path, so faults and
  partial writes are unchanged.

Of the sampled extended words 98.9% by occurrence now have a cached form,
and 98.5% of all words in NSMBU's `main` text no longer use the reference.

## Host timing (this Mac, shared with other waves; not a device number)

`tests/timing.rs`, ns per guest instruction, before and after:

| loop | before | after |
|---|---|---|
| decoded ALU | 1.05 | 1.0 |
| decoded load/store | 2.3 | 2.3 |
| push/pop | 15.1 | 5.9 |
| renderer Q31 mix (NEON) | 10.9 | 4.0 |
| renderer ramp mix (NEON) | 8.8 | 3.7 |
| resampler | 4.4 | 1.9 |
| sum of squares | 5.1 | 2.4 |
| VFP compare | 2.9 | 2.2 |
| main thread mix | 5.7 | 2.6 |

## Host calls (measured, not changed)

The NSMBU-RT-COURSE run ended with hundreds of millions of host calls, mostly
NVN state setters, and the sample shows the main thread leaving the
interpreter about every 57 guest instructions. One round trip through the run
loop measured 28 ns on this Mac (single thread, no OS scheduler, an empty
setter): a few per cent of a frame at that rate, so it was left alone. The
NVN wrappers themselves and the scheduler's host section were not in the
probe; a CPU profile on the iPad would size them.

## Device plan (when the lead releases the iPad)

1. Process list, backup and hash of `Documents/games`, `Library`, `tmp`.
2. Install `build/dd/Build/Products/Debug-iphoneos/NxrsMobile.app` in place
   (rebuild it first if the engine moved); the run log must print the linked
   debug dylib's UUID.
3. The NSMBU-RT-COURSE seeded route, Handheld then Docked, sheets read,
   against the table above.
4. If the deadline allows, a Time Profiler trace of the course run.

## Differential coverage

`tests/forms.rs` runs generated words of every cached kind through the cached
path and through `scalar` (with the bulk copies declined), comparing result,
registers, flags, NEON registers, FPSCR and every memory byte, faults
included. `run/mapped_test.rs` checks the bulk copies against live
permissions on backed pages.

## Expected files

`src/runtime/src/a32/portable/{mod,decode,cache,mapped,scalar}.rs`, new
modules beside them for the added forms, `portable/tests*`, this record.
