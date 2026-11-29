# AARCH32-PLAN: what nxnative issue #583's patches do, and our AArch32 waves (issue N1)

Owner: one delegated study agent. Lead: main session. Opened 2026-11-28 in the main checkout, read-only (branch
`gameplay-harness`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Follows `AARCH32-SIZE.md` (the sizing study) and
`NSMBU.md` (the diagnosis). No engine code changed, no build, no game run. Deadline 2 h.

Labels: **[V]** read in this wave; **[I]** inferred, not run. Cites `x/...` are into the extracted attachment
(below); cites without `x/` are into our tree.

## 1. Sources

- Issue: `seedds/nxnative#583`, "Add 32-bit ARM (AArch32) Support for New Super Mario Bros. U Deluxe", **closed as
  not planned** by seedds on 2026-11-14 ("32-bit games would need a separate ahead-of-time translator and a 32-bit
  host ABI, outside this project's native AArch64 design"). Five comments; the two the owner named are by
  `zatteogit` (2026-10-31).
  - Comment 6542829732: the results write-up, no attachment.
  - Comment 6542949981: one attachment, `Mario-ARM32-source-review-2026-10-31.zip`, 132,338 bytes. **Fetched**;
    its SHA-256 `642eb808...ae2ef6d4eac387aeb7b0a111e80bf1d06e400ba0683ac2e6a91eb0d` matches the comment.
- Downloaded to `C:\Users\RISKYB~1\AppData\Local\Temp\claude\8d4b169dc6c0fd90\c56d050e-c8fc-4205-a0ea-30c2a72b72f3\scratchpad\nxn583\dl`,
  extracted to `...\nxn583\x` (41 files, 7,091 lines). Read only: nothing in it was built, run or imported.
- **It is not a patch to nxnative.** It patches **LNPANDY/NX2Apple** `df713726` (an older fork of nxnative, its
  engine-in-tree layout) and copies `source/` over it (`x/README.md` "Apply to the recorded source base"). The
  authors say it was AI-assisted, has had no clean-room build since export, and is not rebased.

## 2. What the patches do, layer by layer

### 2.1 Shape: Dynarmic, offline, plus a 32-bit shim in front of the existing host

- **The translator is Dynarmic**, not new code: pinned `lioncash/dynarmic` `a41c3802`, A32 frontend only
  (`x/source/dm/tools/arm32/dependencies.json`, `CMakeLists.txt:12`), with three local diffs
  (`dynarmic-arm32.patch`, `dynarmic-runtime.patch`, `dynarmic-combined-runtime.patch`).
- **Offline compile** (`x/source/dm/tools/arm32/compile.cpp`): `nx_arm32_compile` runs Dynarmic's A32 translate +
  IR passes + **ARM64 emitter** per block and writes the host machine code with its relocations to an `NXA32OB1`
  object (`compile.cpp:64-121`). Seeds are every defined `STT_FUNC` and every init-array entry, with the Thumb bit
  carried into descriptor bit 32 (`x/source/dm/tools/arm32/prepare.py:51-65`). Discovery follows block terminals
  (`LinkBlock`, `If`, `CheckBit`), the condition-failed location and `PushRSB` return targets (`compile.cpp:38-49,
  91-95`); an `Interpret` terminal is a hard error (`:41`). Translation options: ARMv8, coprocessors 10/11/15 only
  (`:91`).
- **Runtime** (`x/source/dm/tools/arm32/runtime.cpp`, 1,352 lines): loads the objects into Dynarmic's code cache
  through a new `Jit::ImportBlock` (`dynarmic-runtime.patch:126-136, 200-227`), so the game runs **without
  re-translating** what was compiled offline. Blocks not in the object are **JIT-compiled at run time and not saved**
  (comment 1, `x/README.md` "Verified scope").
- **Host bridge**: `dm_arm32_run` with a callback table (`x/source/dm/tools/arm32/runtime.h:7-24`) into the existing
  Mac host: clock, threads, events, the forced-service table (`dm_forced_symbol`), PCM out
  (`x/patches/02-arm32-host-and-packaging.patch:112-122, 128-183`). The AArch64 builder still refuses 32-bit.

### 2.2 Translator (decode, lowering, conditions, VFP/NEON)

All instruction semantics are Dynarmic's own A32 decoder/IR. The local changes are few and specific
(`x/source/dm/tools/arm32/dynarmic-arm32.patch`):

| Change | Where |
|---|---|
| TPIDRURW/TPIDRURO kept in the per-CPU `A32JitState`, not as host pointers, so offline code stays relocatable | `:5-16, 33-54` |
| `MRRC p15,0,Rt,Rt2,c14` (counter) through a symbolic `GetCNTPCT` link, so offline code has no host address | `:63-78` |
| Legacy `MCR p15,0,Rt,c7,c10,5` (CP15 DMB, used by ARM32 libatomic) lowered to a real `DataMemoryBarrier` | `:130-136` |
| A coprocessor mask: absent coprocessors raise Undefined (only 10, 11, 15 allowed) | `:87-95, 102-178` |

- Conditional execution, flags, VFPv3, NEON, ARMv8 A32 extras, exclusives: all Dynarmic's existing lowering,
  nothing patched. 250,735 blocks compiled with no `Interpret` terminal (comment 1; `compile.cpp:41` would have
  thrown), so Dynarmic's A32 covers every instruction NSMBU reaches statically [V from the claim, not run].
- **Thumb**: supported generically (seed bit 32, `prepare.py:54`; one Thumb fixture,
  `x/source/dm/tools/tests/test_arm32_compile.py:61-62`). Nothing says NSMBU uses it; their reference note says
  "ARM instructions also checked" (`x/patches/04-arm32-reference-notes.patch:50`).
- Counter frequency 19.2 MHz (`runtime.cpp` `GetCNTPCT`, `clock_ns*12/625`).
- Memory is **not fastmem**: every load/store calls back into the runtime, with an optional page-table fast path in
  the call trampoline (`dynarmic-runtime.patch:1-60`; `runtime.cpp:286-315`). They also had to stop Dynarmic
  registering its Mach fault server when there is no fastmem (`dynarmic-runtime.patch:155-195`).

### 2.3 Loader (Elf32, MOD0, REL)

`runtime.cpp` `load_modules` (`:547-604`):
- `main.npdm` must have address-space byte `& 15 == 4` (32-bit, no alias); system resource size from +0x14,
  main priority from +0xE.
- Modules come from a manifest. Bases are `0x08000000 + i*0x10000000` (`x/source/scripts/build_arm32.py:118`), so
  main at 0x08000000 and sdk at 0x18000000, not Horizon's 0x200000.
- MOD0 at image+4, Elf32 dynamic pairs (8 bytes), requires `DT_SYMENT == 16` and `DT_HASH`/`DT_SYMTAB`/`DT_STRTAB`.
- Symbols: 16-byte Elf32 entries. Globals: strong wins over weak, across modules.
- Relocations: `DT_REL`/`DT_RELSZ` and `DT_JMPREL`/`DT_PLTRELSZ`, 8-byte entries, addend in place. Types handled:
  `R_ARM_RELATIVE` (23), `R_ARM_ABS32` (2, S+A), `R_ARM_GLOB_DAT` (21) and `R_ARM_JUMP_SLOT` (22) (S, the lazy
  resolver addend replaced). Anything else is a hard error. These are exactly AARCH32-SIZE §4.1's four types.
- **rtld is skipped.** Boot calls the sdk's `nn::init::Start(handle, 0, CallbackA, CallbackB)` directly
  (`runtime.cpp:692`); the two callbacks are host trampolines that mark rtld as initialised and run every module's
  `DT_INIT` (`:671-675`, `CallSVC` 0xffff01/02).

### 2.4 Runtime (SVC ABI, TLS, address space, threads)

- **Address space** (`runtime.cpp:41-44`): guest addresses are **not** host addresses. A region map
  (`Region`, `map`, `region`) backs the guest's 4 GiB: modules as above, heap 0x30000000 up to 3 GiB
  (`HeapCapacity 0xc0000000`), TLS 0xf0000000 (one 4 KiB page per thread), NVN call stubs 0xf2000000, native-object
  tokens 0xf1000000, stacks 0xf8000000, host-return stubs 0xffe00000.
- **Host calls are `svc` stubs in guest memory**: `svc #0xffff0N; bx lr` (returns/callbacks), `svc #0xff0100+i`
  (SDK service hooks), `svc #0xfe0000+i` (NVN procs) (`:612-614, 733`). `CallSVC` checks the stub's PC before
  dispatching (`:1145-1185`).
- **TLS**: per thread, TPIDRURO = that thread's TLS page (`ThreadState.ro`, `worker` `:458-466`); TPIDRURW is
  saved and restored per context (`run_cpu_slice` `:351-356`). nn::os's own ThreadType setup runs as guest code.
- **32-bit SVC ABI**: 24 SVCs, each with its own register map (`kernel_service`/`invoke_kernel` `:1078-1143`,
  `dispatch_svc` `:1186-1336`). These maps close AARCH32-SIZE §4.3 for the SVCs NSMBU reaches:

  | SVC | A32 register map as implemented |
  |---|---|
  | 0x01 SetHeapSize | size r1; result r0, base r1; 2 MiB aligned |
  | 0x04/0x05 Map/UnmapMemory | dst r0, src r1, size r2 (heap pages loaned as a stack, source revoked) |
  | 0x06 QueryMemory | out r0, address r2; the MemoryInfo keeps 64-bit fields (40 bytes); r1 = page info 0 |
  | 0x08 CreateThread | priority from r0, core from r4 (into the native backend's x4/x5) |
  | 0x0B SleepThread | ns r0:r1 |
  | 0x0C/0x0D Get/SetThreadPriority | handle r1 / r0, value r1 |
  | 0x0E GetThreadCoreMask | result r0, core r1, mask r2:r3 |
  | 0x0F SetThreadCoreMask | core r1, mask r2:r3 |
  | 0x15/0x16 Create/CloseTransferMemory | base r1, size r2, perm r3; out handle r1 (owner pages revoked) |
  | 0x18 WaitSynchronization | handles r1, count r2, timeout r0:r3 |
  | 0x1A/0x1B ArbitrateLock/Unlock | tag r1 / r0 pointers |
  | 0x1C WaitProcessWideKeyAtomic | key r0, tag r1, timeout r3:r4 |
  | 0x1D SignalProcessWideKey | key r0 |
  | 0x1E GetSystemTick | r0:r1 |
  | 0x25 GetThreadId | id r1:r2 |
  | 0x26 Break, 0x27 OutputDebugString | r0..; r0 string, r1 length |
  | 0x29 GetInfo | type r1, handle r2, sub-id r0:r3; value r1:r2 |
  | 0x34 WaitForAddress | address r0, type r1, value r2, timeout r3:r4 (64-bit compare type rejected) |
  | 0x35 SignalToAddress | address r0, type r1, value r2, count r3 |
  | 0x45 CreateEvent | handles r1, r2 |
  | 0x5F FlushProcessDataCache | process r0, size r1:r4, address r2:r3 |
  | 0x09-0x12, 0x17, 0x19 | as 64-bit apart from pointer widths |

  **No IPC SVC** (0x1F ConnectToNamedPort, 0x21 SendSyncRequest) is implemented; an unlisted SVC stops with its
  number and PC (`:1334`). So NSMBU reached gameplay without any IPC message on this path [V].
- **GetInfo answers** (`:1298-1314`): address-space base 0 and size 0 for the alias types 2/3, heap base/size,
  "address space" 0xc0000000, entropy, the 0xffe00000 / 0x07e00000 layout values, system resource size.
- **Threads and cores**: three Dynarmic `Jit` instances are the three virtual cores plus one for audio
  (`make_cpu` `:605-650`). Native threads are created by the existing Mac backend (SVC 0x08 forwarded); each runs
  its guest context on its core's `Jit` in **FIFO turns of 1,000 instructions** (`CpuQuantum` `:47`, `CoreTurn`
  `:270-282`). So at most one guest thread per core runs at a time. A shared `ExclusiveMonitor{4}` and
  compare-and-swap give real exclusives (`:401, 603`). Two opt-in schedulers (semaphore handoff, a cooperative
  "pump" executor) were added only for speed (`x/source/dm/tools/arm32/core_turn_queue.h`, `core_executor.h`).

### 2.5 OS and services (32-bit pointers, SDK hooks)

- **No IPC layer at all.** The design is nxnative's: SDK functions are replaced by name with the host's existing
  ("forced") implementations, and the ARM32 runtime puts a **typed adapter** in front of each
  (`ServiceBindings`, `runtime.cpp:73-202`; `invoke_service` `:863-1076`).
- 134 bindings: 15 are memcpy/memmove/memset and their `__aeabi_*` spellings (done natively when the range is
  checked, else the original routine runs, `memory_service` `:845-862`); **119 are SDK services**: oe, hid, mii,
  account, audio, vi, nv graphics init, fs, prepo, applet, `nn::sf::hipc` resolution init.
- Where the 32-bit mangled name differs (`size_t` is `j` not `m`, `long` is `i`/`x` not `l`), the binding names
  the 64-bit host symbol it calls (e.g. `_ZN2nn2fs8MountRomEPKcPvj` → `...Pvm`, `:183`). This is AARCH32-SIZE's
  `m↔j`/`l↔i` aliasing, done by hand.
- Adapter kinds (`ServiceAdapter`, `:69`): every guest pointer converted and bounds-checked
  (`pointer(addr, len, writable)` `:493-502`); 32-bit outputs for `size_t*` with an overflow check (`OutSize32`);
  u64 arguments in even register pairs (`FileRead` offset r2:r3, sizes on the stack `:1046-1053`); float arguments
  in s0/s1 (`Float2`, `float_arg`); 8-byte aggregates returned through a hidden r0 pointer (`Struct8Result0/1`);
  host handles (files, users, displays, layers) given to the guest as 32-bit tokens (`object_token`,
  `file_handles`, `user_handles`), since a 64-bit host pointer does not fit a guest field.
- **Audio**: the SDK's own CPU renderer in manual mode runs as guest code on the audio core; the host takes its
  PCM (`x/source/dm/tools/arm32/audio_adapters.inc`; `AudioOpen`/`AudioConfig` set parameter +0x2c/+0x30 to 1,
  `runtime.cpp:895-910`). **Our os already does this for 64-bit** (`src/os/src/services/audren.rs:5-9, 129-156`).
- **Mii**: firmware MiiModel replaced by an authored transparent stand-in
  (`x/patches/03-authored-mii-standin.patch`). We have the same mechanism (`src/os/src/services/mii.rs`).
- **Update extraction**: LibHac rejected the 1.0.2 update's metadata-only BKTR patch
  (`x/patches/01-metadata-only-extraction.patch`). We hit and fixed the same thing in `package/bktr.rs` (NSMBU.md
  "Built" 1).

### 2.6 Graphics (NVN with 32-bit pointers)

- `nvnBootstrapLoader` is a binding; each proc address the game asks for (`nvnDeviceGetProcAddress` too) becomes a
  guest stub `svc #0xfe0000+i; bx lr` at 0xf2000000 (`nvn_function` `runtime.cpp:723-741`).
- **About 391 NVN entries have hand-written adapters** (`x/source/dm/tools/arm32/nvn_adapters.inc`, 506 lines of
  macros `NV_VOID/NV_32/NV_64/NV_FLOAT/NV_MAP/NV_OBJECT/NV_FINAL`).
- **Opaque NVN objects live in host-side shadow memory**, keyed by guest address and object kind, sized to the
  native struct (`nvn_object` `runtime.cpp:742-760`): device, queue, pools, buffers, command buffers, programs,
  builders. Exceptions kept in guest bytes because games copy them by value: textures (0x80), samplers (0x30),
  texture views (16) and the fixed-size state records (blend, color, depth-stencil, polygon, multisample, channel
  mask, vertex attrib/stream) (`:745-748`; `nvn_adapters.inc:260-272`).
- The structs that needed explicit conversion are few: `NVNshaderData` (u64 code address, 32-bit control pointer;
  `nvn_adapters.inc:12-26`), `SetRenderTargets`' pointer arrays (`:244-254`), memory-pool virtual-map requests,
  `MemoryPoolBuilderSetStorage`. `NVNbufferRange` and handles are u64 on both (`:231`).
- AAPCS32 rules applied: u64 in even pairs, floats in s0..s15 independent of integer registers (AAPCS-VFP,
  `nvn_adapters.inc:354, 466`), stack arguments 4 bytes.
- Command-buffer memory callbacks call back into guest code (`command_memory_callback` `runtime.cpp:451-456`).
- Speed work: pure-CPU state ops (`nvnBlendState*`, ...) and `nvnBufferMap`/`nvnMemoryPoolMap` are dispatched
  without stopping the core (`nvn_inline_state` `:715-721`, `invoke_cached_cpu_map` `:777-802`).

### 2.7 Tested title and how far it got

- New Super Mario Bros. U Deluxe `0100EA80032EA000`, update v131072 (1.0.2); main build id
  `aee6dccc06d9c05b42061e2019123a61`, sdk `f0d9307b...`, SDK 4.4, NPDM flags 0x04 (`x/evidence.json:9-12`). The
  same main build id as our dump: the update's code is the base's 32-bit code (agrees with NSMBU.md).
- Apple M3 Max, macOS 27.0.1. Reached title, Story Mode, the opening, the world map and the first course; movement,
  jump, pause, death and re-entry seen. A packaged build passed a hands-on check.
- Frame pacing: p50 16.7 ms on the first seven seconds after course select, max 97-144 ms, about 100 ms loading
  spike left (`x/evidence.json` "clean_frame_scripted_comparisons"). No sustained 60 FPS claim, no level
  completion, audio quality unverified, no other ARM32 title, no iOS.
- 102 authored ARM32 tests in two configurations (names in `x/source/dm/tools/tests/test_arm32_runtime.py`).

### 2.8 Licence

- nxnative: **MIT** (seedds) [V: `build/Q/nxnative-up/LICENSE`, GitHub API].
- NX2Apple (the base the bundle patches): **MIT**, notice "seedds, jhaizhou, LNPANDY and NX2Apple contributors"
  (`x/LICENSE-NX2Apple.txt`; GitHub API).
- Dynarmic: **0BSD** (`x/LICENSE-Dynarmic.txt`).
- The bundle's own code carries no separate licence statement. Its README says the notices "preserve the base
  project's MIT notice" (`x/README.md:16`), so it is distributed as MIT modifications of an MIT project. Our rule
  (DECISIONS.md:8-9, docs/33:35) lets MIT code be ported. **We may port it; in practice we reimplement**, because
  none of it fits our stack (§3). Any table we do lift (the 32/64 mangled-name pairs, the SVC register maps) is
  credited in the README Credits section and `LICENSES/`, never in per-file headers. The SVC register maps are ABI
  facts that switchbrew and Atmosphère also document.

## 3. What we take, and what we cannot

**Take as design:**
1. Skip rtld and enter `nn::init::Start` with two host callbacks for "rtld done" and "run DT_INIT" (§2.3). Our
   64-bit boot already drops rtld (`loader/layout.rs`, NSMBU.md); this is the 32-bit form.
2. The SVC register maps in §2.4 as the table for our adapter. Each row becomes one in/out mapping in front of the
   existing handler (`src/os/src/svc.rs`).
3. **The bounded service list.** 119 SDK hooks plus memcpy-family, and no IPC, were enough to reach gameplay. That
   is our B2 work list, in place of "523 forced names may apply" (AARCH32-SIZE §4.5).
4. Adapter rules: guest pointers checked and converted; `size_t*` outputs written as 4 bytes with overflow check;
   host handles as 32-bit tokens; u64 in even pairs; floats in s0..s15; 8-byte aggregates via hidden r0.
5. NVN: proc addresses are guest stubs in a window; the conversion list for pointer-bearing structs (§2.6);
   texture/sampler/view/state records stay in guest bytes.
6. Translator details to copy as behaviour: TPIDRURW per context; CP15 DMB as a real barrier; MRRC counter at
   19.2 MHz; absent coprocessors are Undefined, not silently skipped.
7. Address-arbiter WaitForAddress with a 32-bit compare value (types 0-2 only), and MapMemory as a stack loan that
   revokes the source pages.

**Cannot take (or should not):**
1. **The translator and its output.** It is Dynarmic's ARM64 backend; the offline blocks are AArch64 machine code.
   nxrs runs on x86-64 Windows and on wasm, and compiles C. Not reusable at any level below the semantics.
2. **The run-time JIT fallback** for blocks missed offline. nxrs has no JIT and the web target cannot have one
   (`docs/35`). We keep AOT + hints, as AARCH32-SIZE §6 says.
3. **Callback memory and shadow NVN objects.** They are a consequence of guest ≠ host addresses. Our os and
   graphics assume identity (`src/os/src/guest.rs:1-3`) and our NVN objects already live in place in guest memory
   (`src/graphics/src/nvn/obj.rs:1-7`). Keeping identity is cheaper for us; see §4 row "Address space".
4. **The FIFO 1,000-instruction core turns** and their two speed schedulers. Our guest threads are host threads with
   an atomic monitor; a per-core turn lock is only a fallback (§6).
5. **Hand-written per-entry adapters** (134 services, ~391 NVN). We have typed entry tables (`Args`, NVN `Arg`), so
   one AAPCS32 argument reader covers most entries; only the struct cases in §2.6 need code.

**Worth adopting from Dynarmic itself (0BSD, any use allowed):** a **differential oracle**. Dynarmic's A32 frontend
and its x86-64 backend build on Windows. An opt-in test tool that runs a block in Dynarmic and in our generated C,
from the same registers and memory, compares registers, flags and stores. That gives A2/A3 golden tests a reference
we do not have to hand-write. It is a test tool only, never shipped (like `src/oracle`).

## 4. Mapped onto nxrs

| Piece | Have it? | Closes an AARCH32-SIZE item? | Contradicts it? | Our version |
|---|---|---|---|---|
| A32 decode, conditions, flags, VFPv2 | yes, translator3ds (`codegen/arm.rs:30-42, 166-273`, `vfp.rs:56-285`) | - | no | as is |
| MOVW/MOVT, bitfield, div, MLS, LDA/STL, D16-D31, VFPv3, FP-ARMv8 | no (§3 of SIZE) | no | no: Dynarmic covers them, confirming the list is the whole list for NSMBU | A2, behind the ARMv8 flag |
| NEON, AES/SHA, CRC32 | no | no | no | A3 |
| TPIDRURW write, MRRC counter, CP15 DMB | no (`arm.rs:60, 77, 84`) | yes: semantics settled (per-context RW; 19.2 MHz counter; DMB = fence). **Check**: SIZE says `mrrc CNTVCT`; the patch reads `MRRC p15,0,..,c14` (opc1 0 = CNTPCT). Decode the 32 sites' opc1 in A2 | minor | A2 |
| Thumb | covered, unused | - | **no**: patches support it generically but give no NSMBU evidence; SIZE's census found none | no T32 work |
| Elf32 loader, REL, 4 relocation types | no (`loader/nso.rs`, `runtime/src/loader.rs`) | yes: the same four types suffice for a run to gameplay | no | A1 + B1 |
| rtld | dropped already | yes: enter `nn::init::Start` with two host callbacks | - | B1 |
| Address space | no | **partly**. The patch shows guest addresses can be anything below 4 GiB (modules at 0x08000000) and that GetInfo reports alias 0/0 for type 2. | **an alternative design**: page tables + explicit conversion, not identity. We keep identity (§3), but the layout must avoid 0x7FFE0000 (KUSER_SHARED_DATA): their heap 0x30000000-0xF0000000 would cross it | B1: probe first |
| 32-bit SVC ABI | no (`src/os/src/svc.rs:84-118`) | **yes**, for the 24 SVCs reached (§2.4) | no | B1/B2 table |
| TLS | partly (64-bit TLS) | yes: TPIDRURO = per-thread TLS page; ThreadType at +0x1FC is the sdk's own business (SIZE §4.3) | no | B1 |
| Exclusives, barriers with host threads | 3DS monitor is non-atomic (`abi/recomp.h:55-62`) | confirms SIZE: they needed a global monitor + CAS | no | A2 (atomic, behind the flag) |
| Calls in/out of generated code | no | they used `svc` stubs for host calls and a sentinel return | no: same as SIZE's "run until sentinel" | B1 |
| SDK hooks on AAPCS32 | os forces 991 names (`src/os/src/hle.rs:38`) | **yes, bounds it**: 119 services + memcpy family were enough; no IPC | **lowers SIZE's risk** that "other services run the sdk's own IPC" | B2 |
| Audio | yes, same design (`audren.rs:5-9`) | - | - | B2: only the 32-bit argument reads |
| Mii stand-in, BKTR | yes (`mii.rs`, `package/bktr.rs`) | - | - | none |
| NVN on AAPCS32 | typed `Arg` (`src/graphics/src/nvn/entry.rs:15-40`) | **yes**: the struct list is §2.6; most entries are scalar | no | C1 |
| NVN objects | in place in guest memory (`obj.rs:1-7`) | new risk: the 32-bit SDK's inlined NVN code may read different byte offsets (our notes: NVNcommandBuffer +0x10, NVNbuffer +0x18/+0x20 for 64-bit). nxnative's shadow objects sidestep it; we cannot | new | C1 risk |
| Run-time misses | no fallback | - | the patch relies on a JIT for them; we can't | A1 discovery + hints; Dynarmic oracle to find them offline [I] |

## 5. Waves

The order follows what each wave proves. Two lanes: translator (A) and runtime/os (B, C). A2/A3 can run beside
B1/B2 once A1 has landed, as AARCH32-SIZE §5 says.

### W1 (A1): Elf32 load and discovery, offline

- **Builds:** Elf32 MOD0/dynamic/symbol/REL reading in `src/translator/src/loader/nso.rs` and a shared reader the
  runtime can use (`src/runtime/src/loader.rs:12-16, 466-502`); `R_ARM_{RELATIVE,ABS32,GLOB_DAT,JUMP_SLOT}`; a
  translator3ds `Program` from a 32-bit NSO (seeds: STT_FUNC, RELATIVE code targets, init/fini arrays, as in SIZE
  §2); clang's PIC jump tables and `mov lr, pc; b` in `src/translator3ds/src/discover.rs`;
  `nxrs-translate info` listing 32-bit modules; a layout choice for type-2 address spaces
  (`src/translator/src/loader/layout.rs`).
- **Proves:** counts match SIZE §2/§4.1 (relocations 131,098 / 32,621; symbols 581 / 20,488); function count and
  coverage ≥ the census; `nn::init::Start` (`_ZN2nn4init5StartEjjPFvvES2_`) and `nninitStartup` found.
- **Also:** a one-file probe that reserves the chosen low-4 GiB layout at process start on Windows and reports what
  was already mapped (the largest unknown in SIZE §6). It decides identity vs. a base offset before B1.
- **Verify:** unit tests on a synthetic Elf32 module (`cargo test -p translator -p translator3ds`); `info` on the
  NSMBU dump; the probe's output.
- **Risks:** discovery changes in translator3ds change 3DS output; gated by the 3DS byte-identical test (§7).

### W2-W3 (A2): ARMv7/v8 A32 and VFPv3 lowering

- **Builds:** everything in SIZE §5 A2, behind the ARMv8 flag: MOVW/MOVT (fixing the silent MRS mis-lowering),
  BFC/BFI/UBFX/SBFX, MLS, SDIV/UDIV, LDA/STL family, DMB/CP15DMB as fences, atomic exclusives, CRC32, TPIDRURW per
  context, MRRC counter (opc1 checked), Horizon SVC numbering with no 3DS fast paths (0x14/0x25/0x28,
  `codegen/arm.rs:63-70`), D16-D31, VMOV immediate, fixed and rounding VCVT, VSEL/VMAXNM/VRINT, absent coprocessors
  as Undefined.
- **Also:** the Dynarmic differential oracle as an opt-in tool (build Dynarmic A32 + x64 backend from a pinned
  0BSD checkout under `build/`, not in the workspace).
- **Proves:** NSMBU gen has 0 INTERPRET sites outside NEON; every new encoding matches the oracle on generated
  inputs.
- **Verify:** golden tests per encoding (`tests/synthetic.rs` style, seconds-fast); the oracle run opt-in; the 3DS
  byte-identical test.
- **Risks:** 3DS-session coordination (§7); the oracle's build on Windows (Dynarmic's x64 backend is mature, but
  our pin must build with our toolchain) [I].

### W4 (A3): NEON and crypto

- **Builds:** A32 Advanced SIMD decode → C on `src/translator/runtime/simd.h`; AES/SHA.
- **Proves:** 0 INTERPRET sites in NSMBU; oracle parity per op.
- **Risks:** NEON's 0.6% share is ~20 k instructions and ~80 mnemonics in sdk; may spill into a second wave.

### W5-W6 (B1): translated functions running headless, then the first SVCs

- **Builds:** `switch32.h` on recomp.h's contract inside nxrt; Context in `Cpu` (`src/translator/runtime/cpu.h:7-30`);
  the 32-bit layout chosen in W1 (identity if the probe passed); module load and relocation at run time; the run
  loop, `call_guest` as "run until the sentinel returns", host-function window below 4 GiB; per-thread TLS page in
  TPIDRURO; boot through `nn::init::Start` with the two callbacks; the SVC in/out table of §2.4 in front of
  `src/os/src/svc.rs`; atomic monitor or, as a fallback, a per-core turn lock.
- **Proves (W5):** headless: a translated leaf function runs and returns; `DT_INIT` of each module runs;
  `nninitStartup` reached. **(W6):** SetHeapSize, QueryMemory, GetInfo, CreateThread/StartThread, the
  synchronization SVCs and WaitForAddress answer correctly; `nnMain` reached; the SVC trace has no unknown number.
- **Verify:** a headless boot test like `boot3ds_os` (developer tool) on NSMBU with the trace; unit tests for each
  SVC map row (register in → handler args → registers out), seconds-fast.
- **Risks:** the low-4 GiB reservation (if the probe fails: a base offset through os and graphics, +2-3 waves, SIZE
  §6); host-thread assumptions in the 3DS codegen (hoisted spans).

### W7 (B2): os on AAPCS32, to the first service calls of the game

- **Builds:** an AAPCS32 `Args` reader (`src/os/src/guest.rs:99`; `src/runtime/src/cpu.rs:94-101`) driven by the
  mangled signature: even-pair u64, s0..s15 floats, 4-byte stack slots, hidden-r0 aggregates; `m↔j`, `l↔i`, `x`
  aliasing in `hle` so a 32-bit name finds its 64-bit implementation; 4-byte writes for `size_t*` and pointer
  outputs; 32-bit tokens where a host pointer would be written to the guest. Scope: the 119 services of §2.5 first,
  then whatever the boot log names.
- **Proves:** the boot reaches RomFS reads, save mount, hid init, vi layer creation and `nvnBootstrapLoader`, with an
  UNIMPL list that is short and named.
- **Verify:** unit tests per adapter rule; the headless boot log.
- **Risks:** os functions that write guest structs with pointer fields (SIZE §6 "struct layouts"). The patch shows
  that for NSMBU these are few (account handles, vi display/layer, fs handles, Mii arrays), which caps the risk.

### W8 (C1): first frame

- **Builds:** NVN `Arg` for AAPCS32 (`src/graphics/src/nvn/entry.rs`); proc addresses as stubs in the host window;
  the struct conversions of §2.6 (`NVNshaderData`, render-target arrays, pool storage, virtual-map requests);
  command-buffer memory callbacks into guest code; a check of every in-place object field the 32-bit SDK's inlined
  code reads.
- **Proves:** the title screen in a `play.py nsmbu` sheet.
- **Verify:** a build through the normal CLI into the library entry's build folder; a
  `nsmbu` scenario; sheets read.
- **Risks:** the inlined-offset question above; NVN shader ABI is the same GPU and shaders (no change) [I].

### W9 (C2): gameplay

- **Builds:** the `nxrs-build` 32-bit path in place of the refusal (`src/cli/src/pipeline.rs:1172-1182`), modelled
  on `build_3ds` (`:847-1000`); the profile and scenario; route checks.
- **Proves:** first gameplay (past the intro into the first course) at the 60 FPS goal.
- **Verify:** `play.py nsmbu`, report.md anomalies and route checks.

### W10+ (C3): fix waves, whatever the sheets show.

## 6. Estimate against AARCH32-SIZE's 10-16 waves

| Part | SIZE | Now | Why it moved |
|---|---|---|---|
| A1 | 1 | 1 | unchanged; adds the reservation probe |
| A2 | 1-2 | 1-2 | Dynarmic confirms the instruction list is complete; the oracle makes tests cheaper, not fewer waves |
| A3 | 1-2 | 1-2 | unchanged |
| B1 | 2 | 2 | the SVC maps are known (24 rows), but the run loop and layout are still ours to build |
| B2 | 2-3 | **1-2** | the service list is bounded: 119 hooks, **no IPC**, reached gameplay |
| C1 | 1-2 | 1-2 | the struct list is known and short; the in-place-offset check is a new risk that offsets the gain |
| C2 | 1 | 1 | unchanged |
| fixes | 1-3 | 1-3 | unchanged: the patch's own bring-up needed memory-ownership and thread work we will meet too |
| **total** | **10-16** | **9-15** | |

Confidence rises for B2 (from low-medium to medium) because a run reached gameplay with a known, short service list.
It does not move for B1: the reservation is still unproven, and the patch's design avoided the question instead of
answering it. Two lanes in parallel keep calendar time at about 2-3 weeks to first gameplay.

**Performance is lower risk than the patch's write-up suggests.** Six of its eleven bring-up items are speed work
on costs our design does not have: every memory access through a callback, every NVN call stopping the core, FIFO
1,000-instruction turns (`x/patches/04-arm32-reference-notes.patch:52-89`). AOT C with identity memory pays none of
these [I].

## 7. Sharing translator3ds

translator3ds belongs to the 3DS session. Everything AArch32 needs there is additive, behind one flag:
- **An `ARMv8` (Switch A32) target flag** in the translator3ds options, off for every 3DS title. Under it:
  MOVW/MOVT, the v7/v8 encodings, NEON, D16-D31 (a 64-word bank), atomic exclusives, DMB as a fence, Horizon SVC
  numbering without the 3DS fast paths, TPIDRURW, MRRC.
- **Shared without the flag** (affects 3DS): the MOVW mis-lowering fix is a real bug on both sides but 3DS code is
  ARMv6K and never emits MOVW, so the 3DS output must still not move. Discovery additions (PIC jump tables,
  `mov lr, pc; b`) are behind the flag too unless the 3DS session wants them.
- **A 3DS byte-identical output test** lands in W1, before any change: gen a 3DS title (same gen key and LAYOUT)
  and compare the generated C byte for byte against the pre-change output, checked in as a hash. Every A-lane wave
  runs it.
- The lead agrees the flag and the test with the 3DS session before W1's discovery changes (SIZE §5 already asks
  this). runtime3ds and os3ds are not used.

## Report

**Built:** `docs/waves/AARCH32-PLAN.md` (this document). No code changed.

**Tests:** none, study.

**Verified:**
- the issue and all five comments read with `gh`; the issue is closed as not planned by seedds;
- the attachment fetched, its SHA-256 equal to the comment's, extracted (41 files) and read; nothing in it run,
  built or imported;
- the licences: nxnative MIT, NX2Apple MIT, Dynarmic 0BSD (files and GitHub API);
- our side read for the mapping: `src/os/src/services/audren.rs`, `mii.rs`, `hle.rs`, `src/graphics/src/nvn/obj.rs`,
  `entry.rs`, `src/cli/src/pipeline.rs:91-96`, the layout constants.

**Unproven:**
- the patch's results: we read their evidence, not reran it (no Mac, and it was never clean-built after export);
- that 119 services suffice for our os too: our os may reach code paths theirs did not;
- the low-4 GiB reservation on Windows (W1's probe);
- the 32-bit SDK's inlined NVN field offsets (C1);
- the Dynarmic oracle building on Windows with our toolchain.

**Slips:** none. Downloads and extraction in the scratchpad's `nxn583\dl` and `nxn583\x`; no scripts written; no
Python run.

**Questions:** none for the owner. For the lead: agree the ARMv8 flag and the 3DS byte-identical test with the 3DS
session before W1 (§7); decide whether the Dynarmic oracle (0BSD, test-only, outside the workspace) is wanted in
W2.
