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
