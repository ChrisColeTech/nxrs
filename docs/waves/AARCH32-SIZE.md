# AARCH32-SIZE: how much work an AArch32 path is (issue N1)

Owner: one delegated sizing agent. Lead: main session. Opened 2026-11-28 in the main checkout, read-only (branch
`gameplay-harness`, HEAD `35b328f`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title read, not built or run:
New Super Mario Bros. U Deluxe (`0100EA80032EA000`, base v0; the 1.0.2 update leaves main and sdk byte-identical,
NSMBU.md). No code changed, no build, no game run. Deadline 2 h.

Labels: **[V]** measured or read in this wave; **[I]** inferred from reading code, not run.

## 1. Summary

- **NSMBU's code is plain A32 (ARM state) built for ARMv8-A AArch32: no Thumb at all [V].** 3.37 M reachable
  instructions in main and sdk. 87% are ARMv4-v6 integer forms and 6.5% are VFPv2-style scalar FP;
  translator3ds already lowers both. The rest is ARMv7 integer (4.8%, almost all MOVW/MOVT), VFPv3 (immediates,
  D16-D31) at 0.5%, NEON at 0.6%, and ARMv8 extras (LDA/STL/LDAEX, VSEL/VMAXNM/VRINT, AES/SHA, CRC) at 0.5%. No
  Thumb, IT blocks or interworking are needed, which removes the T32 front end from the old plan.
- **translator3ds covers the hard 90% of the instruction side:** conditional execution, the flags, shifts, the
  A32 decoder and lowering, VFPv2, discovery, the register and memory hoisting, and the file splitting. What is
  missing is additive: MOVW/MOVT, which it mis-lowers *silently* today, the bitfield ops, division, MLS,
  acquire/release, D16-D31, VFPv3/FP-ARMv8, NEON, and the clang PIC jump-table idiom. About 3-4 waves.
- **The real cost is the Switch side, which translator3ds never touched.** It needs:
  - an Elf32 loader;
  - a 32-bit address space in the low 4 GiB (the runtime maps guests at `0x70_0000_0000`);
  - the 32-bit SVC ABI (a per-SVC register map);
  - a host for the recomp.h calling protocol inside nxrt;
  - AAPCS32 for the 523 SDK host functions that apply to NSMBU and for the NVN entries;
  - a review of every pointer-width guest access in os and graphics.

  That is about 7-12 waves, and it is where most of the uncertainty sits.
- **Estimate: 10-16 agent waves, about 9-15 agent-days.** Two lanes can run in parallel (translator and runtime),
  so it is about 2-3 weeks of calendar time to first gameplay. The "weeks" estimate stands, but at the low end. It
  covers one library title (MK8D's 1.0 program is 32-bit, but its update is 64-bit).
- **Confidence:**
  - instruction side: medium-high (measured);
  - runtime and os side: low-medium (read, not run);
  - the largest unknowns are the os struct-layout review and whether the low 4 GiB can be reserved on Windows.

## 2. Instruction census (NSMBU main + sdk) [V]

**Method.**
- Extraction:
  - `target\release\nxrs-translate.exe extract` of the base NSP into the scratchpad;
  - LZ4 segments unpacked in Python;
  - MOD0 at text+4 and the Elf32 dynamic table read.
- Seeds:
  - the entry;
  - every defined `STT_FUNC` (main 20, sdk 17,302);
  - every `R_ARM_RELATIVE` target in .text (main 111,202, sdk 5,337);
  - init and fini arrays.
- Recursive descent with capstone 5.0.7 (`CS_MODE_ARM|V8`, and the same in Thumb mode). It follows:
  - B/BL/BLX and conditional branches;
  - clang's PIC jump tables (`lsl; add rB, pc, #k; ldr; add pc, rA, rB`, sized from the `cmp`: main 754 tables,
    sdk 377);
  - `mov lr, pc; b` as a call (sdk 965).

  It stops at an unconditional B, BX, a POP or LDM of pc, other writes to pc, and UDF.
- Classified by mnemonic, operands and condition. Scripts:
  `C:\Users\RISKYB~1\AppData\Local\Temp\claude\8d4b169dc6c0fd90\c56d050e-c8fc-4205-a0ea-30c2a72b72f3\scratchpad\tools\{nso32,census,classify}.py`
  (scratch, not committed).

**Thumb.** None anywhere:
- 0 Thumb-bit function symbols, and 0 of 116,539 RELATIVE code pointers are odd.
- No BLX-immediate mode switch is ever reached.
- A linear decode of 256-byte samples is 92-97% decodable as ARM but only 27-39% as Thumb.

**Coverage.**
- main: 9,436,332 of 10,152,336 text bytes reached (92.9%), 47,189 functions.
- sdk: 4,101,968 of 4,546,024 (90.2%), 26,581 functions.
- What is left is literal pools, padding and some code reached only through tables the walker does not size
  (main 34, sdk 44).
- The noise that shows data decoded as code is under 0.1%: about 600 unprivileged LDRHT/STRHT-type hits in sdk and
  12 `svc #0x800000` in main.

| Class (share of reachable instructions) | main (2,349,352) | sdk (1,018,568) | both | top mnemonics |
|---|---|---|---|---|
| A32 integer, ARMv4-v6 forms | 84.08% | 94.18% | **87.1%** | ldr mov str add b bl cmp pop push blx |
| of which conditional (non-branch) | 2.0% | 2.9% | 2.3% | (with branches: 7.2% / 10.0%) |
| VFP scalar, the VFPv2 subset (S regs, D0-D15) | 8.83% | 0.97% | **6.45%** | vldr vstr vmrs vcmpe.f32 vmul.f32 vadd.f32 vmla.f32 |
| ARMv6T2/v7 integer | 5.40% | 3.33% | **4.77%** | movw 126,898, movt 20,091, bfc 7,506, ubfx 2,955, mls 686, bfi 585, udiv 376, sdiv 413, dmb 663 |
| NEON (Advanced SIMD) | 0.61% | 0.55% | **0.59%** | vld1/vst1 .32/.64/.8, vmul/vmla.f32 on D, vorr, vext, vtbl, vzip, vdup, vbsl, vmov.i32, vrsqrte/vrsqrts |
| VFPv3 (vmov immediate, D16-D31 operands, fixed-point vcvt) | 0.54% | 0.55% | **0.54%** | vmov.f32 #imm 11,792; D16-D31 used by 15,485 instructions |
| ARMv8 integer: LDA/STL/LDAEX/STLEX, CRC32, AES/SHA | 0.32% | 0.28% | **0.31%** | ldab 7,894 (guard variables), ldaexd, stlb, lda, stl; sdk: ~1,080 AES/SHA, 16 CRC32 |
| FP-ARMv8 (VSEL, VMAXNM/VMINNM, VRINT, VCVTA/N/P/M) | 0.19% | 0.02% | **0.14%** | vselgt/vseleq/vselge.f32 |
| ARMv6K exclusives and hints | 0.03% | 0.12% | 0.06% | ldrex strex (all sizes), clrex, yield, sev |
| CP15 | - | 95 | - | mrc TPIDRURO 49, mrrc CNTVCT 32, mcr CP15DMB 12, mcr TPIDRURW 2 |
| SVC | (12, data) | 55 sites | - | 55 distinct numbers 0x01-0x72, Horizon numbering |
| VFPv4 fused (vfma/vfms) | 0 | 0 | 0 | - |
| Thumb / Thumb-2 / IT | 0 | 0 | 0 | - |

**Reliability.**
- Capstone's decode of each word is trustworthy.
- The class split is by mnemonic and operands. NEON versus VFP is decided by Q registers, NEON-only mnemonics, or
  f32 on D registers. That gets every common case right; a few `vmov` forms could be in the neighbouring bucket.
- Reachability is a lower bound (90-93%), and the shares are stable to about ±0.5 points.
- Function counts are over-approximate: seeds plus call targets, including mid-function RELATIVE targets.

## 3. Coverage map of translator3ds

### Instructions

| Needed | Status | Where |
|---|---|---|
| A32 data processing, shifts, flags, conditional execution | covered | `src/translator3ds/src/codegen/arm.rs:30-42` (cond wrap), `:166-273` |
| LDR/STR, extra loads (LDRD/STRD/H/SB), LDM/STM, PUSH/POP | covered | `codegen/arm.rs:276-462` |
| MUL/MLA/UMULL/SMULL/UMAAL, SMLAxy/SMULxy, SMMUL/SMMLA, CLZ, QADD, REV/REV16/RBIT/UXT/SXT/PKH/SSAT | covered | `codegen/arm.rs:518-782` |
| B/BL/BLX imm, BX/BLX reg, `mov pc, lr` | covered | `codegen/arm.rs:56-59, 612-631, 785-790` |
| LDREX/STREX (all sizes), CLREX | covered, **3DS semantics**: one non-atomic monitor per context, correct only under runtime3ds's one-core lock (`runtime3ds/src/thread.rs:27-35`) | `codegen/arm.rs:481-515`, `abi/recomp.h:55-62` |
| TPIDRURO read (`mrc p15,0,rd,c13,c0,3`) | covered (`ctx->tls`) | `codegen/arm.rs:78-80` |
| VFPv2 arithmetic, compares, cvt, vldr/vstr/vldm/vstm, vmrs/vmsr, vmov core⇄S, vmov pair | covered | `codegen/vfp.rs:56-285` |
| **MOVW** | **mis-lowered silently**: the encoding falls into the MSR-immediate test and is emitted as MRS (`rd = CPSR`) | `codegen/arm.rs:48-49` → `:128-143` |
| MOVT | missing (INTERPRET, and the ARMv6K interpreter has no MOVT) | `codegen/arm.rs:129-130` |
| BFC/BFI/UBFX/SBFX | missing (media op1 `11xxx` → interpret) | `codegen/arm.rs:637-643` |
| SDIV/UDIV | missing | `codegen/arm.rs:766` |
| MLS | missing | `codegen/arm.rs:100-104` |
| LDA/LDAB/STL/LDAEX/STLEX/…D | **decoded as LDREX/STREX**: bits 9:8 are not checked, so LDA sets the monitor and STL goes to interpret | `codegen/arm.rs:98, 481-515` |
| DMB/DSB/ISB, CP15DMB | **no-ops** (fine on one core, not with host threads) | `codegen/arm.rs:77, 796-798` |
| **NEON loads/stores (0xF4…)** | **silently dropped**: "pld and barriers do nothing" matches bits 27:25 = 010 | `codegen/arm.rs:796-798` |
| NEON data processing (0xF2/0xF3), AES/SHA, VSEL/VMAXNM/VRINT (0xFE) | missing (interpret) | `codegen/arm.rs:800` |
| CRC32 | missing | `codegen/arm.rs:113` |
| MRRC CNTVCT, MCR TPIDRURW | missing; MRRC lands in the VFP load/store space and is interpreted | `codegen/arm.rs:60, 84`; `vfp.rs:199-201` |
| D16-D31 | **wrong**: double registers are masked `& 15` and the context has 32 singles | `codegen/vfp.rs:29-36, 216-234`; `abi/recomp.h:67-69` |
| VMOV immediate (VFPv3), fixed-point VCVT, VCVTR, `vmov.32 d[x], r` | missing (interpret) | `codegen/vfp.rs:81, 153, 192` |
| SVC | lowered, but **0x14, 0x25 and 0x28 take 3DS fast paths** (ReleaseMutex, WaitSync1, GetSystemTick); on Horizon these are UnmapSharedMemory, GetThreadId and ReturnFromException | `codegen/arm.rs:63-70` |
| Thumb-1 | covered, not needed | `src/translator3ds/src/thumb.rs:1-2`, `codegen/thumb.rs` |

### Discovery

`src/translator3ds/src/discover.rs` follows calls, branches, literal pointers, exports, relocations and a gap scan
(`:11-30, 213`). That fits an NSO: seeds from symbols and RELATIVE targets, exactly what the census used. Two
things are missing:

- **clang's PIC jump table.** `add pc, rA, rB` is an `IndirectJump` (`arm.rs:142-163`, `discover.rs:561`). Only
  `addls pc, pc, rm, lsl #2` and `ldr pc, [pc, rm, lsl #2]` tables are known (`arm.rs:19-23`). That is 1,131
  tables in NSMBU.
- **`mov lr, pc; b` as a call.** sdk has 965.

### The C ABI (`abi/recomp.h`)

- **Context.** `r[16]` plus byte flags, `vfp`/`fpscr` pointers, `tls`, `budget`, `exit` and a `Host` callback
  table (`recomp.h:12-70`).
- **Memory.** Two 4 KiB page tables over a 32-bit space (`:171-242`), so 4 GiB is native to it.
- **Calls.** Functions return the next pc, and a call is `CALL_RETURNING` comparing against the link
  (`:681-700`). Anything else returns to a host run loop (`EXIT_UNWIND`, `RECOMP_STOPPED`).
- **Budget.** Slices are counted per block (`:745-775`).
- **Threads.** One host thread per guest thread, but only one running at a time (`runtime3ds/src/thread.rs:27-35`).
  The non-atomic monitor depends on that.

Every one of these is a macro or a field, so a different host can implement the same contract **[I]**. A
`switch32.h` could:
- redefine `mem_read32` and the span macros as direct loads, with identity memory;
- make `BLOCK` empty when there is no budget;
- keep `CALL_RETURNING` and the dispatch switch as they are.

The codegen would not change apart from new instructions. The Context could live inside nxrt's `Cpu`, which has
156 spare bytes at 356-512 and `v[32]` for the VFP/NEON bank (`src/translator/runtime/cpu.h:7-30`) **[I]**.

### What does not carry over

- `src/runtime3ds`. Its page-table memory, 3DS kernel, one-core scheduler and ARMv6K interpreter
  (`runtime3ds/src/interp/mod.rs:1-5`) are the 3DS host.
- `src/os3ds`.
- `natives.rs` (the 3DS C library's division helpers).

## 4. Switch-side work list

1. **Elf32 modules [V].** Both loaders read Elf64 only.
   - `src/translator/src/loader/nso.rs`:
     - 16-byte dynamic pairs (`:270-272`);
     - 24-byte symbols (`:293`);
     - RELA at 24 bytes (`:310-314`);
     - AArch64 relocation numbers (`:11-20`).
   - `src/runtime/src/loader.rs:12-16, 466-502`.

   NSMBU needs Elf32 `DT_REL` (addend in place) with these relocations:

   | Relocation | main | sdk |
   |---|---|---|
   | `R_ARM_RELATIVE` (23) | 129,897 | 8,614 |
   | `R_ARM_ABS32` (2) | 706 | 13,630 |
   | `R_ARM_GLOB_DAT` (21) | 31 | 881 |
   | `R_ARM_JUMP_SLOT` (22) | 464 | 9,496 |

   Symbols are 16 bytes each (main 581, sdk 20,488). About 150 lines per loader.
2. **Address space [V/I].**
   - The runtime maps guests 1:1 above 4 GiB:
     - modules from `0x70_0000_0000` (`src/translator/src/loader/layout.rs:7`);
     - kernel and TLS at `0x7F_0000_0000`, host functions at `0x7F_1000_0000` (`src/runtime/src/mem.rs:1-12, 30`;
       `src/runtime/src/hostfn.rs:24`).
   - The os relies on "guest addresses are host addresses" (`src/os/src/guest.rs:1-3`, `cpu.h` `RT_HOST`) in 352
     raw casts across 88 files.
   - NPDM `0x04` is address space type 2 (32-bit, no reserved region): code at 0x200000, everything below 4 GiB.
   - **Recommended: keep identity by reserving the low 4 GiB at process start [I].** The only fixed system page
     there is KUSER_SHARED_DATA (0x7FFE0000), and the kernel layout we report through GetInfo can avoid it. Then os
     and graphics pointer handling needs no change for addresses.
   - TLS regions, the host-function window and every GOT target must also sit below 4 GiB.
   - If reserving is not possible, every guest dereference in os and graphics needs a base (+2-3 waves).
3. **32-bit SVC ABI [V].**
   - Same numbers. The sdk's stubs show arguments mapped per SVC: `svc 0x18` takes handles in r1, the count in r2
     and the s64 timeout in r0:r3; `svc 0x29` answers in r1:r2; `svc 0x01` returns the address in r1.
   - The handlers read `cpu.x[n]` (`src/os/src/svc.rs:84-118, 243+`; `src/runtime/src/kernel.rs:1-14`).
   - A table-driven in/out adapter for the 55 SVCs the sdk uses, in front of the existing handlers: 1 wave or
     less.
   - TLS: the sdk reads ThreadType at TPIDRURO+0x1FC (26 sites), where 64-bit uses 0x1F8 [V]. nn::os runs as
     guest code, which creates its own threads (the host calls it: `guest.rs:193`), so only host code that reads
     that slot cares.
4. **Calling into and out of generated code [I].**
   - nxrt's model is C-return lifted functions behind asm shims that save AArch64 callee-saved registers
     (`src/runtime/src/hostfn.rs:4-12`, `boundary.rs`, `asm.rs`).
   - The recomp.h protocol needs a per-thread run loop instead, plus:
     - a host-function lookup for addresses in the window;
     - `call_guest` as "run until the sentinel link returns";
     - an exclusive monitor that is atomic (`rt_excl_mon`, `cpu.h:118-178`) or a one-core lock;
     - DMB as a fence (`src/translator/src/xlate/lifter.rs:1146-1149` does the same for A64);
     - setjmp/longjmp: the A64 path has `sjlj.rs`; the recomp protocol's "returned elsewhere → dispatch" handles
       that by design;
     - fibers (`runtime/src/fiber.rs`, swap Cpu).
5. **AAPCS32 for host functions [V/I].**
   - 991 mangled names are forced by the os layer. 464 occur in NSMBU's modules exactly, and 59 more once `m↔j`
     and `l↔i` are swapped (size_t and long are 32-bit): **523 apply**. By namespace: audio 52, oe 39, account 37,
     time 36, friends 33, fs 32, nfp 29, socket 26, ldn 25, ssl 19, os 15, vi 13, sf 9, …
   - `Args::x(i)` reads AAPCS64 slot i (`src/os/src/guest.rs:99`, `src/runtime/src/cpu.rs:94-101`). AAPCS32 needs
     the signature: u64/s64 take an even register pair, floats go in s0-s15, and stack slots are 4 bytes.
   - The mangled name encodes the signature, so a demangle-driven argument map can be generated **[I]**.
   - The review list:
     - 192 `r64`/`w64` guest accesses;
     - 461 `x()` reads in os;
     - every out-pointer of pointer type (e.g. `vi::CreateLayer(Layer**)` must write 4 bytes, not 8).
   - IPC (hipc/cmif) message layout does not depend on pointer width: descriptors carry 39-bit addresses either way,
     and `nn::sf::hipc::SendSyncRequest` is host-forced. Unchanged **[I]**.
6. **NVN [I].** It is the same API and the same GPU, so the shader path does not change.
   - The entry points are typed (`src/graphics/src/nvn/entry.rs:1-30`, the `Arg` trait counting xi/vi), so one
     AAPCS32 `Arg` set covers every proc: u64 `NVNbufferAddress` in pairs, floats in s registers.
   - Still open:
     - guest-visible structs with pointers (window texture arrays, `NVNshaderData.control`, memory-pool storage);
     - the command-buffer memory callbacks (host → guest calls).
   - nvnBootstrapLoader is defined in the sdk as usual [V].
7. **Pipeline, profiles and launcher [V].**
   - `src/cli/src/pipeline.rs:1172-1182` refuses 32-bit today.
   - `build_3ds` (`pipeline.rs:847-1000`) is the model for a second pipeline: translator3ds `gen`, the gen key,
     hints, data folder. The game exe links nxfront + nxrt + nxos as for 64-bit.
   - Profile and scenario: an `nsmbu` entry.
   - The launcher needs nothing beyond a title that builds.
8. **Web [I].**
   - The web build maps guests 1:1 at `WEB_FIRST_BASE` 0x1_D000_0000 (`layout.rs:14`), and the 3DS web lane is
     not built yet (`pipeline.rs:849-853`).
   - A 32-bit guest on web needs either Emscripten's static data and heap moved above 4 GiB (`GLOBAL_BASE`) or a
     constant offset folded into wasm load offsets.
   - Not part of the first playable: +1-2 waves later.

## 5. Plan as waves

Each wave is ordered so that it proves something before the next one starts.

| # | Wave | Built | Verified by |
|---|---|---|---|
| A1 | Elf32 NSO in | Elf32/REL/`R_ARM_*` in both loaders; a translator3ds `Program` from an NSO (seeds as in §2); PIC jump tables and `mov lr, pc; b` in discovery; `nxrs-translate info` lists the 32-bit modules | the counts above (relocations 131,098 / 32,621, symbols 581 / 20,488); functions and coverage ≥ the census; `_init_libc0` and the other symbols found |
| A2 | A32 v7/v8 + VFPv3/FP-ARMv8 lowering | MOVW/MOVT (fixing the mis-lowering), BFC/BFI/UBFX/SBFX, MLS, SDIV/UDIV, LDA/STL family, DMB fence, atomic exclusives, CRC32, CP15 TPIDRURW/CNTVCT, Horizon SVC (no 3DS fast paths), D16-D31 (64-word bank), VMOV immediate, fixed and rounding VCVT, VSEL/VMAXNM/VRINT, all behind an A32v8 target flag | NSMBU gen: 0 INTERPRET sites outside NEON; **3DS output byte-identical** (same gen key and LAYOUT for a 3DS title); compiled golden tests per encoding (`tests/synthetic.rs` style) |
| A3 | NEON + crypto | A32 Advanced SIMD decode → C on the semantics of `src/translator/runtime/simd.h` (main uses ~40 mnemonics, sdk ~80) | 0 INTERPRET sites in NSMBU; golden tests per op |
| B1 | 32-bit nxrt host | `switch32.h` on recomp.h's contract; Context inside `Cpu`; low-4 GiB identity map with the 32-bit layout (code 0x200000, heap, alias, stack, TLS, host-function window); run loop and `call_guest`; SVC adapter | headless boot: modules relocated, init arrays run, `nninitStartup` and `nnMain` reached, threads created, SVC trace clean |
| B2 | os on AAPCS32 | demangle-driven argument maps; `m/j` and `l/i` name aliasing in `hle`; review of the 523 functions' pointer-width writes | boot log reaches the game's RomFS reads, vi layer creation and `nvnBootstrapLoader`; short UNIMPL list |
| C1 | NVN 32-bit | `Arg` for AAPCS32, struct review, callbacks | first frame: title screen in a `play.py nsmbu` sheet |
| C2 | Pipeline + play | `nxrs-build` 32-bit path in place of the refusal, profile, scenario, route checks | first gameplay at the FPS goal (60) |
| C3+ | Fix waves | whatever the sheets show | the harness |

**Count.**

| Wave | Waves |
|---|---|
| A1 | 1 |
| A2 | 1-2 |
| A3 | 1-2 |
| B1 | 2 |
| B2 | 2-3 |
| C1 | 1-2 |
| C2 | 1 |
| fixes | 1-3 |
| **total** | **10-16** |

A2 and A3 can run beside B1 (different crates), since B1 can be proven with A1's output and the INTERPRET sites
stubbed.

**Share, not fork, and don't extract a crate yet.**
- The A32 lowering, hoisting, locals and file splitting (~3,000 lines) are being improved by the 3DS session
  (3DS-MOON2 and others). A fork would split those fixes.
- Everything NSMBU needs is additive: new encodings and a target flag. The two places that change meaning (DMB, the
  exclusives) and the D16-D31 bank go behind the flag, and the 3DS gen key and output must not move. A test in A2
  holds that.
- runtime3ds and os3ds are not reused. The host is nxrt, so os is reused.
- Extract a common `arm32` crate only if both sides later need different lowering for the same encodings.
- **translator3ds is the 3DS session's.** A1's discovery changes and all of A2 and A3 need its sign-off, and the
  lead should agree the flag and the byte-identical test with that session before A2 starts.

## 6. Risks: what would make the estimate wrong

- **Reserving the low 4 GiB on Windows** (KUSER_SHARED_DATA, early CRT/DLL allocations). If it fails, address
  translation goes through os and graphics: +2-3 waves.
- **os struct layouts.** The 523 host functions have not been measured for pointer-bearing structs. B2 could
  double.
- **Real host threads.** The 3DS codegen assumes one guest thread runs at a time: a non-atomic monitor and spans
  hoisted across instructions. Making the exclusives atomic is planned; any other assumption found there costs a
  wave. Fallback: a one-core lock as in runtime3ds, which is probably enough for NSMBU [I].
- **Code found only at run time.** There is no ARMv8 interpreter to fall back on (runtime3ds's is ARMv6K). Misses
  stop the game until a hints rebuild. With 90-93% static coverage that should be rare, but each miss costs a
  rebuild.
- **The SDK version.** NSMBU's sdk (2019) differs from the library's 64-bit titles. Only 523 of the 991 overrides
  apply; the other services run the sdk's own IPC through the os's IPC servers, whose command coverage for this
  version is unknown.
- **Upside:** NSMBU is a light 2D game. Performance risk is low, and no Thumb or Thumb-2 work is needed.

## Report

**Built:** `docs/waves/AARCH32-SIZE.md` (this sizing study). No code changed.

**Tests:** none, sizing.

**Verified:**
- the ExeFS extracted read-only with `nxrs-translate extract`;
- the census in §2 (capstone recursive descent, 90-93% of text reached);
- the dynamic tags, relocation and symbol counts, and the TLS offset 0x1FC;
- SVC stubs read;
- the 523/991 overlap between the os layer's forced names and NSMBU's symbols;
- the coverage gaps read in translator3ds (file:line in §3).

**Unproven:**
- everything marked [I]: the low-4 GiB reservation, the Context inside `Cpu`, `switch32.h` carrying the recomp.h
  contract, the AAPCS32 maps from mangled names, NVN struct layouts, the web path;
- the wave count itself.

Next step: A1, which settles the loader and discovery numbers offline.

**Slips:** none. Extracts and scripts stay in the scratchpad; Python ran with `-I` from a scratch venv
(capstone, lz4).

**Questions:** none for the owner. For the lead: before A2, agree the target flag and the byte-identical 3DS test
with the 3DS session (§5).
