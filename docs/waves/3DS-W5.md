# 3DS-W5 - Audio + the rest: the DSP audio path, y2r/soc, Sonic toward first gameplay

Plan: `docs/36-3DS-PORT-PLAN.md` §4 (dsp/y2r/soc rows), §8 W5 row, §9, §10 (**R4 binding**: no
silent sink presented as a pass, no faked pipe answers). Base evidence: `docs/waves/3DS-W4.md`
(Sonic stops at the DSP: `0x000d`/`0x0007`/`0x0010` refused, the title builds its audio structures
from the pipe answer it never got, `SignalEvent 0x1ff6cff2` -> `0xF8C007F4`, err:f fatal before its
first draw). Brief: owner via the lead, 2026-11-28. Base `2c28bba`, worktree
`D:\Projects\RecompLauncherEngine-3DS-W5`, branch `3DS-W5`. Title: Sonic Generations only. GPU:
`NXGFX_GPU=1` for every run. Evidence: `D:\Projects\RecompLauncherEngine\build\DS\W5\`.

## Goal

Sonic into first controllable gameplay, native (headless harness, `--gpu`): the DSP's audio
firmware protocol answered for real with audio reaching the output device through the media sink
(RMS and underruns reported), y2r/soc per the §4 table, the menu drawn (sheets read), the scripted
hid input moving the menu into gameplay, and the gpu3ds features the menu and first gameplay hit.

## Decision: HLE of the DSP audio firmware (not a Teak interpreter)

R4 allows either a Teak (DSP1/TeakLite II) interpreter running the firmware the title loads, or an
HLE of that firmware's audio pipes and shared-memory frame protocol as Citra/Azahar's
`audio_core/hle` does it. This wave takes the **HLE**, and does it fully:

- **The protocol is documented and stable.** Every retail title that uses the standard `dspaudio`
  firmware (Sonic's `LoadComponent` is 0xBE34 bytes: the standard component) talks to it only
  through (a) the Audio pipe (pipe 2: a 4-byte state change in, the 15 structure addresses out),
  (b) two 0x8000-byte double-buffered regions of DSP RAM selected by their frame counters, and
  (c) the per-frame pipe interrupt. The firmware's behaviour on that surface (24 voices, PCM8/
  PCM16/GC-ADPCM decode, linear/none interpolation, simple + biquad filters, three intermediate
  quad mixes, aux buses, the stereo/mono downmix, the status write-back) is what Citra/Azahar's
  HLE reproduces and what hundreds of titles are verified against. Implementing that surface *is*
  running the firmware's audio function, not faking a reply: the struct addresses the pipe
  returns are where this implementation keeps those structures, and every frame's samples are
  computed from what the title wrote.
- **A Teak interpreter is a different-sized project.** teakra is ~15k lines (the TeakLite II ISA
  with its ~400 opcode forms, the APBP/AHBM/DMA/ICU/timer/BTDMP peripherals, the MMIO, the DSP
  memory map) and needs the DSP clock (134 MHz) interpreted on the host. Inside this wave's
  ~3 h budget it could not reach audio, so it would leave the boot at the same boundary; the HLE
  reaches audible output and unblocks the title. The interpreter stays available as a later
  accuracy lane (titles with custom DSP code: none known among the owner's titles).
- **No silent sink:** the frames are mixed from the title's buffers and appended to a real sink
  stream; the report gives the RMS of what was sent and the sink's underrun count. If the title
  plays nothing, that is reported as such, not as a pass.

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/dsp/mod.rs` | the DSP: state (off/on/sleeping), the 8 pipes, the Audio-pipe state changes and the struct-address reply, RecvData register 0, interrupt events (type, pipe), the frame tick (region choice, sources -> mixers -> final samples -> statuses), the output stream |
| `src/os3ds/src/dsp/shared.rs` | the shared-memory layout (byte offsets of the 15 structures, the source configuration/status, DSP configuration fields; the middle-endian u32) |
| `src/os3ds/src/dsp/source.rs` | one voice: config parse (dirty bits), buffer queue (embedded + 4 queued, lowest id first, looping), PCM8/PCM16/ADPCM decode, interpolation, filters, gain ramps, status |
| `src/os3ds/src/dsp/mixer.rs` | intermediate mixes, aux send/return, downmix, final frame; the 32728 Hz -> 48 kHz resampler for the sink |
| `src/os3ds/src/services/dsp.rs` | the dsp::DSP commands over the DSP (pipes, RecvData, semaphore, interrupts) |
| `src/os3ds/src/services/y2r.rs` | y2r: the conversion parameters and a real CPU conversion if Sonic uses it (else the commands answered and named) |
| `src/os3ds/src/services/soc.rs` | soc per §4: if Sonic calls it |
| `src/os3ds/src/bin/boot3ds_os.rs` | the DSP tick thread started, audio numbers in the boot log |
| `src/os3ds/Cargo.toml` | the media sink: `os` (its `media::sink` interface, unchanged) |
| `src/os3ds/tests/dsp.rs` | pipe protocol, struct addresses, region choice, PCM16/ADPCM decode, mixing/gains, status write-back, resampler |
| `src/gpu3ds/...` | only the features the menu/first gameplay hit, each named here |

## Pinned facts (sources: Azahar `src/audio_core/hle/{hle.cpp,shared_memory.h,source.cpp,mixers.cpp,filter.cpp}`, `audio_core/{codec.cpp,interpolate.cpp,audio_types.h}`, `core/hle/service/dsp/dsp_dsp.cpp`; 3dbrew `DSP Services`)

- **Commands** (dsp::DSP): RecvData 0x01, RecvDataIsReady 0x02, SetSemaphore 0x07,
  ConvertProcessAddressFromDspDram 0x0C (`(addr << 1) + 0x1FF40000`), WriteProcessPipe 0x0D
  (channel, size; static buffer), ReadPipe 0x0E, GetPipeReadableSize 0x0F, ReadPipeIfPossible
  0x10 (channel, peer, size; reply: result, bytes read, static buffer to the thread's buffer 0),
  LoadComponent 0x11, UnloadComponent 0x12, Flush/InvalidateDataCache 0x13/0x14,
  RegisterInterruptEvents 0x15 (interrupt type 0/1/2=pipe, channel = pipe), GetSemaphoreEventHandle
  0x16, SetSemaphoreMask 0x17, GetHeadphoneStatus 0x1F, ForceHeadphoneOut 0x20.
- **Pipes:** 8; Debug 0, Dma 1, Audio 2, Binary 3. WriteProcessPipe on Audio zeroes bytes 2-3
  (RE'd: titles pass stack garbage there). Audio byte 0: Initialize 0, Shutdown 1, Wakeup 2,
  Sleep 3. Initialize/Wakeup: the pipe gets `u16 15` then 15 u16 DSP-word addresses (order:
  frame counter, source configs, source statuses, ADPCM coefficients, DSP configuration, DSP
  status, final samples, intermediate mix samples, compressor, debug, unknown 10-14) and the pipe
  interrupt fires. RecvData(0): 0 when on, 1 when off/sleeping.
- **Regions:** app-visible `0x1FF50000` and `0x1FF70000` (DSP words 0x8000 / 0x18000), 0x8000
  bytes each. Byte offsets: status 0x800, debug 0x820, final samples 0xA80, source statuses 0xD00,
  compressor 0xE20, DSP configuration 0x2860, intermediate mix 0x2924, source configurations
  0x3D24, ADPCM coefficients 0x4F24, unknown 10-14 0x5224/0x5424/0x55A4/0x58A4/0x58B8, frame
  counter 0x7FFE. The read region is the one with the higher frame counter (wraparound 0xFFFF vs
  not 0xFFFE); the DSP writes statuses/samples into the other.
- **Frame:** 160 samples at 32,728 Hz (4.889 ms); the pipe interrupt (type 2, pipe 2) fires every
  frame while on.
- **Source configuration** (192 bytes x 24): dirty u32 @0 (bit 0 format, 1 mono/stereo, 2 ADPCM
  coefficients, 3 partial embedded buffer, 4 partial reset, 16 enable, 17 interpolation, 18 rate,
  19 buffer queue, 20 loop, 21 play position, 22 filters enabled, 23 simple, 24 biquad, 25-27
  gains, 28 sync count, 29 reset, 30 embedded buffer); gain f32[3][4] @4; rate f32 @52;
  interpolation u8 @56; filters enabled u16 @58; simple (b0,a1) @60; biquad (a2,a1,b2,b1,b0)
  @64; buffers dirty u16 @74; 4 queued buffers x 20 @76 (address, length: middle-endian u32;
  ADPCM ps @8, yn @10, ADPCM dirty u8 @14, looping u8 @15, id u16 @16); enable u8 @160; sync count
  @162; play position @164; embedded address @172, length @176, flags1 @180 (mono/stereo bits 0-1,
  format bits 2-3: PCM8 0, PCM16 1, ADPCM 2), ADPCM ps @182, yn @184, flags2 @188 (ADPCM dirty
  bit 0, looping bit 1), buffer id @190. Middle-endian u32 = the two 16-bit halves swapped.
- **Source status** (12 x 24): enabled u8, buffer-id dirty u8, sync count u16, position
  (middle-endian u32), current buffer id u16, last buffer id u16.
- **DSP configuration:** dirty u32 @0 (8/9 aux bus enable, 16 master volume, 24/25 aux return
  volume, 26 output format, ...); master volume f32 @4, aux return f32[2] @8, output format u16
  @22 (mono 0, stereo 1, surround 2), aux bus enable u16[2] @40.
- **Decode:** ADPCM = 8-byte frames of 14 nibbles, header scale `1 << (h & 0xF)`, coefficient
  pair `h >> 4 & 7`, `y = (x*scale << 11 + 0x400 + c1*y1 + c2*y2) >> 11` clamped. PCM8 `s << 8`.
  Buffer addresses are physical (FCRAM 0x20000000 = linear heap 0x14000000, VRAM, DSP RAM
  0x1FF00000), masked to 4 bytes.
- **Mix:** each voice's stereo frame into the three quad mixes by its gains (ramped over the frame
  after a change); mix 0 by master volume, mixes 1/2 through the aux buses (sent to the
  intermediate samples when enabled, returned from the read region) by their return volumes;
  stereo downmix L = q0 + q2, R = q1 + q3, clamped to s16.

## Plan

1. This doc. 2. The DSP module + unit tests. 3. dsp service over it, the tick thread, the sink
stream; harness audio numbers. 4. Rebuild Sonic's DLL with the 29 hints (W2-W4 union) through
the harness's generate + compile (the path every 3DS DLL so far was built by: `nxrs-build` stops
at `--no-build` for 3DS until W6), boot on GPU 1, read sheets, probe `0x46DD44` if the GSP thread
still spins. 5. Whatever the next boundary is (y2r/soc/gpu3ds features/runtime defects), named.
6. Outcome below; checkpoint commits throughout.

## Outcome (deadline reached; gameplay NOT reached)

### Built

- **`src/os3ds/src/dsp/` (new): the HLE audio firmware**, per the decision above:
  `shared.rs` (the region layout, middle-endian u32, region choice with wraparound), `source.rs`
  (24 voices: every dirty bit of the source configuration, embedded + 4 queued buffers lowest id
  first, looping re-queue, play position, partial embedded update, PCM8/PCM16/GC-ADPCM read from
  guest memory as played, linear/none interpolation, simple + biquad filters, ramped gains, the
  12-byte status), `mixer.rs` (aux send/return through the intermediate-mix structure, master and
  aux return volumes, stereo/mono downmix; the 32,728 Hz -> 48 kHz resampler), `mod.rs` (8 pipes,
  Audio-pipe Initialize/Shutdown/Wakeup/Sleep with the 15 structure addresses and the delayed
  sleep reply, RecvData, the frame tick writing statuses/final samples/dsp status into the
  write region and clearing the read region's dirty words). Delay/reverb effects are not built:
  a title enabling one gets a log line and the dry mix (named, not hidden).
- **`services/dsp.rs`** over it: WriteProcessPipe (static buffer, bytes 2-3 zeroed as RE'd),
  ReadPipe / ReadPipeIfPossible / GetPipeReadableSize (reply into the thread's static buffer 0),
  RecvData(IsReady), RegisterInterruptEvents (type 0/1/pipe), the frame clock thread (one frame
  every 4.889 ms of wall time from the first Initialize; signals the pipe-2 event; plays each frame
  through `nxos::media::sink`, the sink's existing interface; `manual_clock` keeps unit tests off
  the sound card). `os3ds` now depends on `os` for the sink (Cargo.lock: one line).
- **`services/cfg.rs`**: config block `0x00050005` (stereo camera settings, Azahar's factory
  values). Sonic read it right after the DSP and `svcBreak`ed on the refusal.
- **Harness**: `--ticks` (runtime3ds's default 200M-instruction cap ended runs at ~7 s), the
  `-- dsp audio --` log section (frames, voices, RMS/peak, the sink's own lines),
  `NXRS3DS_WATCH=<hex>` (logs changes of one guest word with every thread's pc).
- **os3ds kernel probes**: SignalEvent/ClearEvent answered with the kernel table's own calls so a
  refused handle is always named; the first 20 signals/clears of each handle always logged;
  every kernel-object CloseHandle named.
- **runtime3ds (blocking defects, named per the brief):**
  1. `ControlMemory` FREE of 0 bytes inside the heap/linear windows answered success (Azahar
     `HeapFree`/`LinearFree` `R_SUCCEED_IF(size == 0)`); Sonic frees 0 bytes at each heap's end.
  2. **The cond = 1111 decode** (`interp/arm.rs unconditional`) matched on `opcode >> 25`
     without masking the cond bits, so *no* form there ever ran (PLD, BLX(1), CPS, SETEND), and
     PLD's class was wrong (it is `01x`, not `101`). Sonic's memcpy `PLD [r1,#0x40]` at
     `0x333540` re-entered the interpreter forever (55,000+ entries, registers unchanged).
     Fixed, plus CLREX; BLX(1)'s offset was also halved (`>> 7`), now `imm24 << 2 | H << 1`.
  3. **One application core** (`thread::Core`, a FIFO ticket lock held per slice, released
     while parked): guest threads ran truly in parallel on host threads while LDREX/STREX use a
     per-thread monitor, so two threads could both win a `strex`. With the audio thread waking
     every 4.9 ms the runs showed heap corruption: the GSP thread's event field zeroed
     (`ClearEvent 0` at `0x46dc74` -> the `0xF8C007F4` err:f), the APT thread's event global
     zero (`SignalEvent 0` at `0x44ac9c`), a two-node list cycle at `0x335300`
     (`0x4ba318 <-> 0x5b14f8`), jumps below the text base (`0xf7500`, `0xfb500` with
     `lr 0x14a6f4`). After the core: none of these in two runs.

### Tests

- `cargo test --release -p os3ds -p runtime3ds`: all green. os3ds 36 (new `tests/dsp.rs` 10:
  struct addresses = Azahar's table; Initialize -> 32-byte pipe reply + pipe interrupt, reads of
  count then addresses, short reads, wrong-size/unserved pipes refused; Shutdown/Sleep/Wakeup with
  the 2-frame reply interrupt; region choice + wraparound; middle-endian; ADPCM nibbles incl.
  negative and clamping, PCM8/PCM16; a PCM16 voice through the final mix, dirty words cleared,
  status/position/buffer ids, voice disabled with last id; a looping buffer re-read as the title
  refills it; aux send + mono downmix; the resampler's 48,000 frames per second.
  `tests/devices.rs`: the dsp service round trip (Initialize via static buffer, readable size 32,
  ReadPipeIfPossible into TLS+0x184, RecvData 0, Binary pipe refused) replacing W3's "pipe
  refused" test; the stereo-camera block). runtime3ds 53 (+`the_unconditional_space_runs_pld_
  clrex_cps_setend_and_blx`: PLD imm/reg, CLREX, SETEND, CPS, BLX both directions, RFE stays a
  miss; `wait_answers` + FREE 0 in heap/linear succeeds, outside refused). The PLD test fails
  on the base (every form returned Unsupported); the FREE-0 cases were refused at base (the boot's
  gap lines `ControlMemory refused: op 0x1 ... size 0x0`).

### Verified (Sonic, `NXGFX_GPU=1`, `boot3ds_os --gpu`, DLL `build/DS/W5/sonic/sonic-w5.dll`)

Evidence: `D:\Projects\RecompLauncherEngine\build\DS\W5\run1..run9\` (boot.log, gaps.txt,
frames/, sheet-*.png); the DLL rebuilt from the 29-hint union (`hints-union-w2-w4.tsv`), 93.7 MB.

- **Past the DSP (the W4 boundary):** `dsp: Audio pipe Initialize -> 15 structure addresses, DSP
  on`, `read pipe 2: 2 of 2 bytes (32 held)`, `read pipe 2: 30 of 30 bytes (30 held)`, 30 address
  conversions, `SetSemaphore`; the title signals the real semaphore event (`SignalEvent handle
  0x101b thread 0 at 0x39e954`, W4's was `0x1ff6cff2` -> refused). Its audio thread (thread 8)
  then runs the firmware's frame loop: `WaitSynchronizationN [0000101a]` (the pipe event),
  `ClearEvent 0x101a`, `SignalEvent 0x101b`, every frame.
- run1: cfg `0x00050005` refused -> `svcBreak` (fixed). run2/run3: 200M tick cap, then err:f
  (ControlMemory FREE 0 refused; fixed). run4/run5: the PLD spin (fixed), the zero-handle err:f.
  run6/run7: the watch, a nondeterministic run (wild PCs) -> the core. run8/run9 (with the core):
  the same deterministic stop both times: **thread 2 (the SDK's APT handler) `ClearEvent 0x1007`
  at `0x44acb8` (lr `0x44ac78`), `APT InquireNotification` (cmd 0x000B, answered 0 = none),
  `svcBreak reason 0 r1 0 r2 0xffffffe8 lr 0x44aea0`.** No SignalEvent of `0x1007` (the APT
  notification event os3ds hands out at Initialize) appears in the log before it.
- **Audio numbers** (run5, 40 s, before the core): 7,934 DSP frames produced and sent to the sink
  on `65S451 (NVIDIA High Definition Audio)`, WASAPI 48 kHz; the sink: 39.1 s played, **0.0 s
  not silent, 3 underruns**, slowed 1.8 s. **No voice was ever enabled** (`0 with a voice on`,
  `buffers started 0`, RMS -inf dBFS): Sonic had not started any sound before it stopped, so
  the path is proven to the device but **nothing audible was produced; this is not an audio
  pass.** run9 (with the core): 1,152 frames in 13 s, 518 underruns, slowed 7.9 s: the frame
  clock fell behind once the guest threads were serialized (below).
- **Sheets read:** run5 `sheet-1/2.png` (40 frames) and run9 `sheet-1.png` (14 frames): every
  frame black on both screens. Correct for the runs: gpu3ds `draws assembled 0` (one command list,
  one display transfer, the same as W4); the title never drew. No menu, nothing to judge.
- **Input:** the HID ring was published every frame (2,338 pad updates in run5) and all 5 script
  steps applied, but `hid shared-memory serves 1`: the title never read the pad. **Input did not
  reach the title (W3's item stays unproven).**
- **GSP thread re-entry at `0x46DD30`** (W4): not seen with the rebuilt DLL (the 4.8M re-entries
  are gone; the hint made the branch recompiled). The `0x46DD44` lock was not probed: no spin.
- y2r / soc: Sonic never opened either service in any run; per §4 they stay as they are
  (handshakes answered, conversions/sockets gap-refused, nothing faked). Not built.
- gpu3ds: no new feature: no draw reached it.

### Unproven / the exact next blocker

1. **The APT notification assert** (run8/run9, deterministic): thread 2 wakes from
   `WaitSynchronizationN [1007, 1008, 100b]`, clears `0x1007` and asks InquireNotification, gets
   0 and breaks. Next: probe the WaitSynchronizationN answer that precedes `0x44ac78` (index and
   result: a spurious index-0 answer would be a runtime3ds wait defect under the new core), and
   the code at `0x44ac60..0x44aca0` (the path that itself signals `[0x4f3acc]` = `0x1007`; the
   watch showed the global set to `0x1007` at 13 ms). If the wake is genuine, APT needs a real
   notification source (Azahar's applet manager) instead of the constant 0.
2. **The core's scheduling:** FIFO turns, not the 3DS kernel's strict priorities. Guest
   throughput fell (run9: 216M ticks in 13 s vs run5's 4,847M in 40 s) and the DSP clock thread
   (a host thread, not on the core) fell behind (518 underruns). Next: a priority-ordered core
   (highest-priority runnable thread first, round-robin within a level, as the kernel does) and a
   check of the DSP thread's own pacing under load. The machine was shared with another
   session's Switch waves during these runs (numbers indicative).
3. Audio audible: needs the title to start a voice (after 1/2). The DSP path to the device is
   built and counted; RMS is reported from the frames the moment one plays.
4. Delay/reverb effects, the AAC (Binary pipe) decoder, the compressor: not built (named).

