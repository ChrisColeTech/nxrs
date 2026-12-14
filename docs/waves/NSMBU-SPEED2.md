# NSMBU-SPEED2 — predecoded dispatch and cheaper access checks

Branch `NSMBU-SPEED2`, base `7e45404`. NSMBU only. Deadline 6 h from 21:05 EST,
13 December. Ledger row NS1. Host work first; the iPad belongs to another wave
until the lead releases it. No Mac game and no Mac GPU.

## Baseline (NSMBU-SPEED, seeded Acorn Plains-1, A14)

| | Handheld | Docked |
|---|---|---|
| FPS | 28.65 | 23.51 |
| frame ms p50 / p95 / p99 | 34.3 / 37.5 / 38.8 | 41.9 / 45.3 / 50.2 |
| GPU mean ms | 9.69 | 13.46 |
| replay mean ms | 4.11 | 4.97 |
| audio blocks/s (of 200) | 199.99 | 199.29 |
| underruns | 0 | 0 |

## Where the last profile's time goes

`profile.nvt14zDY` mapped to instructions (the addresses in the export against a
disassembly of the same source; 23 of 27 return addresses in the interpreter
follow a call, so the mapping holds). Percent of each thread's samples:

| | main | renderer |
|---|---|---|
| per-instruction overhead: slot acquire and loop | 10.3 | 12.5 |
| per-instruction overhead: fetch the op, jump table | 11.4 | 13.3 |
| predicate | 3.8 | 1.8 |
| page and branch entry | 3.5 | 3.2 |

Sample skid blurs the split between these, so the gain is only what a timing
shows.

## GPU and presentation

The CPU caps the rate first. In the baseline course window the main guest thread
is on a core 97% of the time and in waits 2%, so it never waits for vsync; the
GPU takes 9.7 ms (Handheld) and 13.5 ms (Docked) and replay 4 to 5 ms, both
under 16.7 ms, and `acquire_wait_ms` is 0.001. The swapchain is FIFO at 60 Hz.
Docked's GPU time leaves 3 ms of room.

## Plan

1. `cache.rs`: decode a whole text page at once into a plain array published
   once per page, instead of one `OnceLock` per slot. Takeover addresses and
   words outside text become marker ops that are never executed from the array.
   Text is immutable for the life of the process, the same rule the slot cache
   relies on, so there is nothing to invalidate.
2. Keep `pc` in a register in the hot loop.
3. `mapped.rs` / `macos.rs`: put the access check in line with the caller. The
   same tests in the same order; faults unchanged.
4. Host calls: count without a lock; see what else the round trip can shed.
5. `scalar.rs` / `forms.rs`: SMLAxy sets Q on overflow.

Each step is timed with `tests/timing.rs` (with an added loop of many short,
branching blocks) and kept only if it moves. Differential tests run the cached
dispatch against the reference interpreter. The result counts only from the
device course route in both modes.

Expected files: `src/runtime/src/a32/portable/{cache,decode,mod,mapped,memory,
forms,scalar}.rs` and tests, `src/runtime/src/a32/run.rs`,
`src/runtime/src/macos.rs`, this record.

## Host results

The Mac build compiles an acquire load as `ldapr`; the iOS build (CPU
`apple-a7`) compiles it as `ldar`, which the device disassembly shows. Timings
that matter for the device are therefore also run with
`RUSTFLAGS=-Ctarget-cpu=apple-a7`. The Mac was shared with other builds (load
7 to 11), so each figure is the minimum of six alternating rounds.

Kept:

* **One 8-byte slot per text word** (`cache.rs`, `decode.rs`): a hit is one
  relaxed load of the whole op, not a `OnceLock` acquire load and four field
  loads. With the device CPU setting all eleven loops are 2 to 15% faster; with
  the default Mac setting nothing moves.
* **Host calls** (`run.rs`): counted in an atomic beside the entry instead of
  a mutexed hash map, and one hash probe fewer. An empty host call from guest
  code: 34 to 28.5 ns (`a32_host_call_timing`).
* **Cached forms naming PC** (`forms.rs`): a defect from before this wave. The
  cached multiply, saturate, bit field, extend, SMLAxy and register-shift forms
  read r15 from the register file, which holds the instruction address only on
  a word's first run. The new cold-and-warm stream test found it. Only
  UNPREDICTABLE encodings; they now stay in the reference.
* **SMLAxy sets Q** when its accumulate overflows, in both paths. SMLAWy has
  the same omission and was left.

Candidate, decided on the device: **the access check in line** (`mapped.rs`,
`macos.rs`). On the Mac it is mixed (loads and ALU loops better, the stack
loop worse).

Measured and taken out: a branch-free predicate table; an unrolled dispatch
loop with two jump sites; asking the watch table only for special addresses.

Predecoded blocks were not built. A block's only saving over a filled slot
cache is the per-word empty test, and with the slot now one load and one
predictable branch there is nothing left to remove there: what remains of the
dispatch cost is the indirect jump per instruction and its mispredictions
(the branching loops cost 5 to 7 ns an instruction against 1 to 2.5 in tight
loops). Removing that needs generated code or a threaded dispatch that stable
Rust does not express.
