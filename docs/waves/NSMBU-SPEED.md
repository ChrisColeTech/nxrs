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

## Expected files

`src/runtime/src/a32/portable/{mod,decode,cache,mapped,scalar}.rs`, new
modules beside them for the added forms, `portable/tests*`, this record.
