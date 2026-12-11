# 45 — Porting nxnative's A32 lane into nxrs: findings and the plan (2026-12-11)

The plan to bring nxnative's AArch32-lane code and conventions into nxrs, so NSMBU Deluxe finishes
the route docs/44 names: **booted, 3600+ frames presented, capture black** because the game's arm32
`nn::gfx` wrapper writes its own fields over the host's in-place 64-bit records. nxnative is the
working Mac/iOS host (`dm/host` + `dm/gfx/nvn` on Metal); its A32 lane is the pinned checkout at
`/Users/chris/Projects/nxnative-main` (`dm/tools/arm32/`, `dm/host/hle_a32rt.c`, `dm/host/hle32.c`,
`docs/aarch32-plan.md`, `docs/reference/arm32.md` — a frozen export, no `.git`). This resolves
docs/44's R18 provenance note: the tree **does** carry the A32 work (translator, A32 runtime, width
boundary, the plan docs), though its NVN ABI32 (its plan's Phase 7) is designed, not implemented —
the transfer is the conventions, stated precisely below.

Everything here is on `macos` at `7b35da5`. Docs only; no source changes in this deliverable.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11); the phases (§4) are superseded by docs/46 F1–F9.**
> - **Premise.** nxnative does not keep host state out of guest bytes: its NVN layer keeps records in place
>   (`nvn_obj.h:2`; `arm32.md:60`'s "as today"; `aarch32-plan.md:189` "Most NVN records are opaque byte storage and
>   can keep the existing implementation") and its plan corrects layouts from the guard's findings (`:204`, `:436`).
>   Side-tables-only is nxrs's own decision (docs/46 F7), and the "rejected alternative" in §5 is nxnative's plan.
> - **Provenance.** nxnative's A32 lane is partly a port of nxrs (`hle32.c:2`, `hle_a32rt.c:4`,
>   `translate.py:2-3`); it has no token, host-slot or guard implementation. `nxnative-main` is not the pinned
>   checkout (43 R18): its A32 files were added locally on 2026-12-02/03.
> - **Root cause.** Unproven (docs/46 F1): the same in-place records rendered NSMBU on Windows.
> - **Line cites.** `aarch32-plan.md:202-203`/`:203` → `:204` (the token rows are `:201-202`); `:435-436` →
>   `:436`; `:444` (takeovers) → `:526` or `:288`. `hle_nvn.c` is `dm/gfx/nvn/hle_nvn.c`; its top-5 line is
>   `:2666-2670`, the `DM_DETCLOCK_PACE` branch `:1935-1940`, the present-queue wait `:1944-1945`. nxrs
>   `svc.rs:159-170` → `:151-152`, and `svc.rs` has no pointer switch (row 12). `tex.rs:469` → `:472`;
>   `tex32_copy` starts at `:232`; `abi.rs:4-5` → `:7-8`.
> - **`translate.py`** lowers scalar VFP and FP-ARMv8 (`translate.py:1136+`); its docstring (`:4-6`) is stale. Not
>   porting it still holds. **`dm_a32_query_memory`** (row 11) is a hard-coded approximation (no heap, no holes),
>   not a reference for boundary tests.
> - **§2.7:** nxrs already has `docs/env_switches.tsv`; the A32 rows were what was missing (added by docs/46 F20).
> - **Phase A's gate** ("zero host-originated ranges") was not measurable — the guard diffs between host calls;
>   `NXGFX_A32_GUARD=hostwrite` (docs/46 F2) is what measures it.

## 1. What nxnative's A32 lane is (the five layers)

`docs/aarch32-plan.md:24-30` fixes the architecture; every nxrs piece below maps onto it:

1. the packer detects the 32-bit program from `main.npdm` and assigns fixed low-4-GiB guest
   addresses (`aarch32-plan.md:26`);
2. `dm/tools/arm32/translate.py` lowers A32 to C against `recomp.h` + `switch32.h` and exports an
   address-to-native table per module (`:27`);
3. `dm/host/hle_a32rt.c` owns the A32 process: one `Thread32` per guest thread, the low-4-GiB
   guest→host page tables the generated code reads and writes through, the code map of a
   `dlopen`ed dylib, `dm_a32_run`/`dm_a32_boot` (`:28`);
4. `dm/host/hle32.c` is the width boundary — A32 SVC registers, guest pointers, tokens onto the
   existing 64-bit host operations (`:29`);
5. `dm/gfx/nvn` keeps **one** NVN implementation and record layer; a generated ABI32 proc table
   supplies AAPCS32 entry wrappers and explicit conversions for pointer-bearing records (`:30`).

The constraint that shapes everything else: "Keep one Horizon, service and NVN implementation. Add
width adapters rather than a second service stack or graphics backend" (`aarch32-plan.md:14`), and
"Make `hle32` and NVN ABI32 the only width boundaries; ban raw native pointer returns to A32"
(`:434`).

## 2. The findings

### 2.1 The object/token model — host bookkeeping never in guest-visible bytes

**nxnative.** The 64-bit lane stores records in place in the game's NVN object memory with `FITS`
size assertions and typed record structs (`dm/gfx/nvn/nvn_obj.h:1-3,12`; `tex_t` at `nvn_obj.h:39-44`,
packed to 0x80). Identity for by-value copies is the **serial**: "Initialization serial: the replay
layer uses it to find the MTLTexture in the host table (the game may copy the object by value, so
object pointers cannot be stored)" (`nvn_obj.h:42-43`). The replay reads records written once at the
interface layer (`hle_nvn.c`) — one record layer, `nvn_mtl.m` only reads (`nvn_obj.h:1`).

For the 32-bit lane the rule is `docs/reference/arm32.md:60` (§3.6): *"The record layer stays one;
only the handful of entries whose guest structs hold 4-byte pointers change: `NVNshaderData` …,
render-target/view/buffer pointer arrays, virtual-map requests, `ptrdiff_t*` outputs. Everything
else (pools, command buffers, programs) is opaque host-side state as today (`dm/gfx/nvn`), reached
through the 32-bit token/host-slot indirection."* The indirection (`aarch32-plan.md:168-169`):
stable 32-bit tokens for host values that cannot fit a guest word, with reverse translation; host
slots for imported functions and callbacks; NVN proc lookup returns a 32-bit host-slot address
whose wrapper reads AAPCS32 (`:189-190`, the conversion table `:194-204`, Phase 7 `:292-296`). And
the guard's role is fixed by `aarch32-plan.md:204`: *"Add an object guard during bring-up to detect
bytes changed by inlined 32-bit SDK code between host calls; use each finding to correct a layout
rather than retaining the guard as behavior"* — evidence, never mechanism. The risk table says the
same (`:435-436`: "Use an object guard to find writes, then correct host layouts or wrappers with
static assertions") and bans raw pointer traffic across the boundary (`:444`, `:222`).

**nxrs today.** The 64-bit record structs are the arm64 layouts asserted in place
(`src/graphics/src/nvn/obj.rs`): `buf_t`'s offsets pinned at arm64 +0x18/+0x20 (`obj.rs:130-141`),
`tex_t` at 0x80 with the serial as its last field — **+0x78** (`obj.rs:162-179`, serial `:176`).
On the backed map the host side-tables per kind (`TEX32`/`TEX32_TAG`, `src/graphics/src/nvn/tex.rs:55-96`;
`TXB32`, `tex.rs:98-129`; `BUF32`, `src/graphics/src/nvn/pool.rs:164-178`) — but the host still
**writes into the guest's objects**: the tag at +0x00 (`TEX32_TAG_OFF`, `tex.rs:64`; written
`tex.rs:89`, cleared `tex.rs:79`), the descriptor at +0x04..+0x2b at Initialize (`tex.rs:469`), and
the buffer record's arm32 fields (magic, pool address at +4, offset/size at +0x10/+0x18 —
docs/44:56). Reads fall back through three paths (`tex_view`, `tex.rs:131-152`): the side table → a
tag-carrying byte copy resolved by serial-low-word (`tex32_by_tag`, `tex.rs:92-96`) → a
descriptor-matched copy (`tex32_copy`, `tex.rs:228-255`, which warns "the upload may land on another
one's storage", `tex.rs:254`) → a per-offset decode of the game's own fields (`tex32_fill`,
`tex.rs:174-199`: dimensions as u16s at +0x40, format u16 at +0x46, target at +0x4a, pool +0x28 /
offset +0x2c).

**What nxrs is doing wrong** (the top five, each named to the field):

1. **Host state in guest-visible bytes.** The serial tag (+0x00), the Initialize descriptor
   (+0x04..+0x2b) and the buffer's arm32 fields all live where the game's arm32 `nn::gfx` wrapper
   also writes. The guard watched the host's serial change `0x15 → 0x16` under the game's pen
   (docs/44:37) — every host field placed in a guest byte can be clobbered, and every copy shape
   preserves a different subset (docs/44:81-88). nxnative's rule is the opposite: the object's
   bytes are the game's; the host keeps state host-side only (`arm32.md:60`, `aarch32-plan.md:204`).
2. **Identity by bytes, not by registration.** `TEX32` is keyed by object address and `TEX32_TAG`
   by the serial's low word carried in copies (`tex.rs:55-96`) — so three object kinds exist
   (Initialized / game-filled / empty wrapper copies, docs/44:74-79) because the model has no
   identity for an object the game created itself. The empty wrappers are the black picture's named
   cause (the one colour slot with no texture, docs/44:78,103-106); docs/44's fix is already the
   nxnative shape: "resolve them through the token indirection (what the wrapper *is* — the game's
   handle to a host-registered object — not its bytes)" (docs/44:103-106).
3. **Reading the arm64 record layout out of the object.** `tex_view`'s non-backed path reads
   `*(t as *const tex_t)` (`tex.rs:134-137`), and the record readers assume the arm64 offsets the
   `fits!`/`offset_of!` asserts pin (`obj.rs:139-141,179`). The game's arm32 fields land elsewhere
   (`buf_t`: the game's offset/size at +0x10/+0x18, the host reads +0x18/+0x20 — docs/44:41-43).
4. **Per-field decode promoted to behavior.** `tex32_fill`'s +0x40/+0x46/+0x4a/+0x28 decode
   (`tex.rs:174-199`) and `tex32_copy`'s ambiguous descriptor match (`tex.rs:254`) are layouts
   guessed from the guard's dumps turned into load-bearing code — exactly what `aarch32-plan.md:204`
   forbids ("rather than retaining the guard as behavior") and what docs/44:81-88 calls the
   non-converging shape.
5. **In-object 64-bit sub-records the game also writes.** `prog_t` keeps `sd: [NVNshaderData; 6]`
   in the object (`obj.rs:265`), `win_t` keeps `tex: [*mut NVNtexture; 4]` (`obj.rs:311`, 4-byte
   pointers in the arm32 window), `ev_t` keeps `val: *mut u32` (`obj.rs:288`) — the remaining shift
   audit docs/44:107-110 names. nxnative's shape: convert pointer-bearing records **at the ABI32
   wrapper** and keep the record payload host-side (`aarch32-plan.md:194-204`).

### 2.2 The width boundary — `hle32.c` vs `hle32.rs`

**nxnative `dm/host/hle32.c`** (149 lines) is the SVC half of the boundary: declarative rows
(`hle32.c:40-91`, the ins/outs abbreviations `:14-38` — identical content to nxrs's
`src/runtime/src/a32/svc.rs:31-112`), the dispatch building x0-x7 low-word-first and writing results
back the same way (`hle32.c:100-149`, `:143-147`), the per-SVC guest-pointer switch with size and
writability (`hle32.c:119-128`), `QueryMemory` answered from the A32 process' own tables with a
40-byte `MemoryInfo` `_Static_assert` (`hle32.c:103-109` → `hle_a32rt.c:361-384`, assert `:381`),
and `WaitForAddress`'s 64-bit-compare rejection (`hle32.c:115`; nxrs the same at
`svc.rs:159-170`). Guest pointers go through `dm_a32_guest_pointer` — range, overflow and
**contiguity** checks across the page tables (`hle_a32rt.c:349-359`).

Its AAPCS32 half is **planned, not built**: the general adapter's requirements are
`aarch32-plan.md:159-172` (exact-name then legal width aliases; hard-float placement with
back-filling; even-register pairs; hidden r0 aggregate results; a static AAPCS64 trampoline;
checked pointer translation; explicit adapters for width-dependent records; tokens; host slots;
callbacks on the current thread; the big-host-stack guarantee `:170`; and a **coverage test that
fails** when a reachable entry has neither a generated signature nor an override, `:172`). What
exists today is the boot-only takeover list — eleven exact-name, zero-argument takeovers
(`hle_a32rt.c:436-460`, kinds at `:207-216`, `callback_host` `:511-519`) — which nxnative's own plan
says must disappear (`:157`).

**nxrs `src/os/src/hle32.rs`** already implements the planned adapter: AAPCS32 classes
(`hle32.rs:35-47`), the aggregate table (`:51-70`), hidden-result list (`:81-91`),
`layout32`/`layout64` (`:126,216`), `Fix::Narrow` 4-byte write-backs through 8-byte host slots
(`:299-325`), tokens (`:329-361`, `TOKEN_BASE = run::TOKENS`, `narrow_pointer` `:364-370`), the
output-slot area below sp (`:375-385,440-442`), registry-driven binding (`plan`, `:744-795`) and
`host_call` (`:797-821`). It runs host calls on the kernel's big stack (`run.rs:729-735` — the
`:170` guarantee), and bridges host→guest callbacks through `run::call_current`
(`run.rs:117-142`) wired as the graphics guest caller (`src/os/src/nvn/mod.rs:308`,
`src/os/src/guest.rs:173`).

**Missing from nxrs's boundary:** (a) one checked-pointer choke point — nxnative translates every
guest pointer through `dm_a32_guest_pointer`'s range/writability/contiguity check at one audited
place (`hle_a32rt.c:349-359`, `aarch32-plan.md:166,434`); nxrs translates arm-by-arm (`kernel.rs:221-235`
`sync_word`, `run.rs:898` TLS, `host_of` casts scattered through os/graphics) with no single span
helper that says "readable/writable, whole range" — the cross-page bug of docs/44:51 was one such
arm. (b) The adapter-coverage gate: nxrs answers missing imports with a named 0-return `UNIMPL`
gap (`hle32.rs:823+`); nxnative requires a build/test **failure** for a reachable entry without a
signature or override (`aarch32-plan.md:172`).

### 2.3 The memory model

**nxnative**: a fixed 32-bit guest layout (the Horizon type-2 region table, `aarch32-plan.md:36-45`,
constants "once in a shared A32 layout header/module" `:47`) backed by **ordinary host mappings**
through guest→host page tables — "The guest address does not need to equal the backing host pointer
on macOS … Every host boundary must translate a guest address deliberately. This avoids relying on
macOS granting an identity mapping below 4 GiB and makes invalid or non-contiguous ranges fail
predictably" (`aarch32-plan.md:32`). Implemented as two 1M-entry tables (`hle_a32rt.c:21-22`),
`page_in` (`:24-28`), `map_pages` (`:386-394`), and a `guest_pointer` that refuses non-contiguous
spans (`hle_a32rt.c:357`).

**nxrs**: the same shape, landed in R19 (`docs/43-MACOS-PORT-PLAN-PART-2.md:678`) — one 4 GiB
host window backs the whole 32-bit space (`BACKING`, `src/runtime/src/a32/mod.rs:34`; `space()`
`:85-108`), a guest address is `guest + BACKING` (`host_of`/`guest_of`, `mod.rs:40-57`), the
generated code's page tables carry the offset (`run.rs:223-236`), and the layout constants are
already shared with the translator (`layout.rs`, `mod.rs:15-24`).

**Differences that matter.** (a) nxrs's backing is *contiguous*, so `host_of` is one add and host
code may hold direct pointers into guest memory; nxnative's tables allow per-page backing and
refuse non-contiguous spans instead. nxrs is stronger for throughput, but the borrowed pointer must
still not outlive a remap/decommit (`aarch32-plan.md:222,444` — no borrowed pointer across a
blocking call; the backing never moves, so only decommit can invalidate). (b) nxrs passes the null
region through untranslated on purpose (raw near-null pointers fault at the real address, a
diagnosis aid — `mod.rs:36-40`). (c) nxrs keeps **two modes** (identity on Windows/Linux,
backed on macOS, `BACKING == 0` vs not, `mod.rs:64-82`) where nxnative has one convention; the tax
is real — every host boundary must be correct in both. The ruling in docs/44 (§5, ranked step 1)
makes the *record* side of the convention unconditional; this plan keeps the two-mode memory map
(per-platform) but deletes the two-mode *record* behavior (`backed()` gating at `tex.rs:135`
disappears with the in-place path).

### 2.4 The ABI32 proc table

**nxnative (Phase 7, planned)**: generate a default AAPCS32 wrapper for every proc, override the
width-sensitive ones (`aarch32-plan.md:202-203`); the conversion list (`:194-204`): `NVNshaderData`
(keep the 64-bit GPU code address, widen the 4-byte control pointer at +8), render-target and
texture-view pointer arrays element by element, the window builder's texture array, virtual-map
requests (widen the pool pointer, preserve the record's fixed offsets), subroutine linkage maps,
`ptrdiff_t*` outputs (exactly 4 bytes, checked narrowing), debug/memory callbacks tokenized and
called through the current A32 thread, and native-window/callback data treated as tokens — never
truncated pointers. A test compares the 64-bit and 32-bit proc-name sets and fails on any missing
wrapper (`:203`, checklist `:530-531`).

**nxrs `src/graphics/src/nvn/abi32.rs`** has the table: the `entries32!` override macro
(`abi32.rs:57-71`), `widen` for pointer arrays (`:20-30`), `shader_data` (`:42-55`),
`SetRenderTargets` including the depth pointers (`:99-114`), `WindowBuilderSetTextures`
(`:115-119`), `ProgramSetShaders` (`:120-125`), `SetSubroutineLinkage` (`:126-131`),
`MapVirtual` (`:132-148`), the `ptrdiff_t*` narrow output (`:149-156`), the full-name parity test
(`:269-279`), and AAPCS32 argument reading in `entry.rs` (`Args32`, `entry.rs:136-161+`). The
proc lookup returns host slots on a 32-bit program (`src/os/src/boot32.rs:31-70`), with spare
slots + logging stubs for names graphics does not implement (`boot32.rs:28,50-69`) — the
"fail-by-name" idea, though it answers instead of refusing.

**The gap list** (docs/44:99-102 + §2.1 finding 5): the pointer-bearing guest structs the wrappers
do not yet convert — `NVNbufferRange` arrays (the arm32 record is 4-byte pointers; the 64-bit
reader casts 16-byte strides), and the in-object records of §2.1 (prog's `sd`, window's `tex[]`,
event's `val`). The callback bridge exists (`set_guest_caller`, §2.2) but the debug/memory
callback addresses flowing through `abi32.rs:74-91` should be audited once against
`aarch32-plan.md:203`'s token rule.

### 2.5 The A32 translator and the generated code

**The generated-code contract is already shared.** nxrs vendored the headers and nxnative copied
them back: `switch32.h` is **byte-identical** between the trees
(`src/translator3ds/src/abi/switch32.h` = `dm/tools/arm32/switch32.h`); `recomp.h` differs only by
nxnative's added numeric ABI gate (`dm/tools/arm32/recomp.h:166-171`, `DM_A32_ABI_VERSION` +
`dm_a32_abi_version`, checked in `dm_a32_load` before any entry is installed —
`hle_a32rt.c:242-273`). nxrs has its own gate (`recomp_abi` checked at library load,
`src/runtime/src/a32/code.rs:91-93`), but it is the 3DS recomp.h ABI number (ABI 8,
`src/runtime/src/a32/abi.rs:4-5`), not an A32-contract version of its own — a Switch32-side field
change would not move it.

**The memory-access convention is the same**: generated code reaches memory only through the
Context's page tables (`recomp.h` `mem_read8/16/32`, `mem_write8/16/32`, `mem_span_in`,
`recomp.h:180-250`); the identity property was never in the emitted C (docs/43 R19:678 measured
this before rebasing). Calls: SVCs through `SVC32`/`Switch32Host` (`switch32.h:11-105`), host
functions through the code map/lookup, exclusives through `s32_store_exclusive`.
**The translators are not equals — do not port nxnative's.** `translate.py` lowers the A32
integer core only and sends VFP, NEON and Thumb-2 to `INTERPRET` (`translate.py:4-6`;
`aarch32-plan.md:58`: "general NEON data processing, transfers and loads/stores still stop",
parity row `:84` "Blocking"); nxrs's `translator3ds` (Target::Switch32,
`src/translator3ds/src/switch32.rs`) decodes ARM **and** Thumb, VFPv3/FP-ARMv8, NEON and crypto
(`docs/reference/arm32.md:10`). nxnative's discovery is also behind: one exact five-instruction
jump-table pattern (`translate.py:39`), which its plan replaces with bounded block value tracking
plus provenance on every entry (`aarch32-plan.md:126-139`) — worth adopting as *requirements* on
nxrs's discovery (provenance metadata), not as code.

**Can nxrs's generated code adopt nxnative's shape?** It already has it — same ABI, same
memory macros, same entry tables, per-module libraries (`compile.rs`) — with two nxnative pieces
to take: the separate numeric A32 ABI version (§2.5 above), and the richer stop diagnostic (the
coarse opcode class + module+offset naming in every stop, `hle_a32rt.c:107-163`; nxrs's stops
already name pc/lr/symbol via `run.rs`'s `named`, `run.rs:186-198,767-771`).

### 2.6 Graphics: what transfers for macOS

nxrs's lane is Vulkan/MoltenVK with its own replay; **the implementation does not transfer — the
conventions do**:

- **One record layer, two halves.** Interface writes records, replay reads them
  (`nvn_obj.h:1-3`); no reader re-derives state from the object beyond the record. nxrs's
  `tex_view` third/fallback paths (`tex.rs:148-149`) violate this; they go.
- **Identity by serial, registered not dereferenced.** Serial keys the host image table and
  survives by-value copies (`nvn_obj.h:42-43`); `mtl_reg_tex` registers pool slots by id
  (`nvn_obj.h:339`), and IDs outside the pool read as empty slots (`mtl_set_tex_pool_n`,
  `nvn_obj.h:293-294`) — the descriptor-pool semantics docs/43 R19's UAB-churn suspect wants.
- **Present semantics.** Present enqueues and returns immediately, the pacer schedules the
  display time, and a texture is acquirable again only at "display time + one period"
  (`hle_nvn.c:2619-2740`, comment `:2739`); AcquireTexture blocks on `avail[]` and waits the
  present queue before handing the texture back (`hle_nvn.c:1915-1943`), per-image tickets
  (`nvn_obj.h:73`). nxrs already presents at 60 fps pacing (docs/44:19-20); this is the reference
  to diff against when a pacing bug appears, not new code.
- **Measurement.** Per-frame `trow` columns (@frame_ms/@rec_ms/@submit_ms/@passes/@draws/@wait_ms…),
  the top-5-per-300-frames host-cost line (`hle_nvn.c:2690-2760`), slow-frame attribution
  (`:2679-2690`), deterministic-clock gates for screenshots (DM_DETCLOCK/DM_DETCLOCK_PACE,
  `hle_nvn.c:1925-1938`) and fault injection (DM_TEST_PRESENT_LAG, `hle_nvn.c:2626-2650`) — the
  pattern behind docs/43's baseline discipline; nxrs's harness (`scripts/play.py`, metrics) is the
  equivalent and stays.
- **The object guard as bring-up evidence.** `NXGFX_A32_GUARD`/`NXGFX_A32_GUARD_DUMP`
  (`src/os/src/boot32.rs:76-115`) already matches `aarch32-plan.md:204`; its charter is now
  explicit: per-kind/per-offset first-change lists are the checklist, each finding corrects one
  design decision, and the guard never becomes behavior (docs/44:156-159).

### 2.7 Anything else worth adopting

- **The ABI gate as a separate A32 number** (§2.5) — S, prevents stale generated libraries
  silently binding against a changed Switch32 contract (`aarch32-plan.md:439`).
- **Bounded trace + count summary** (`hle_a32rt.c:51-84`): milestones write as they happen, past
  the cap only the counters go out. nxrs has the same shape (`run.rs:287-337`); nothing to port,
  keep.
- **`[RED]` stop uniformity**: every A32 stop through one function with module+offset, pc, lr,
  thread, opcode word and coarse class (`hle_a32rt.c:148-163`) — nxrs's `stop_with` carries pc/lr
  names; add the opcode-class line when a stop names an instruction (S).
- **Discovery provenance** as a requirement on nxrs's translator (why each entry exists:
  symbol, init/fini, relocation, direct edge, table edge — `aarch32-plan.md:137`), so a
  missing-code stop names its incoming edge (M, translator-side).
- **Env-switch discipline**: every switch documented in one table (`docs/env_switches.tsv`) —
  nxrs's NXGFX_A32_GUARD/NXRS_WAIT_ACCT/NXGFX_FAULT_SHOTS family is accumulating; a table entry
  per switch keeps the evidence inventory honest (S).

## 3. The port map

Effort S = hours, M = a day or two, L = several. Risk = what breaks if it is wrong.

| # | nxnative file / rule | nxrs file | The concrete change | Effort | Risk |
|---|---|---|---|---|---|
| 1 | `nvn_obj.h:1-3,42-43` + `arm32.md:60` (records host-side; identity by serial/registration) | `src/graphics/src/nvn/tex.rs`, `pool.rs` | **Delete every host write into guest-visible object bytes** on the A32 lane: the tag at +0x00 (`TEX32_TAG`/`TEX32_TAG_OFF`, `tex.rs:62-96,147`), the Initialize descriptor write (`tex.rs:469`), the buffer record's arm32 field writes (`pool.rs`, docs/44:56). Side tables become the *only* per-object state; `tex_view`'s resolution becomes: registry by guest address, else the proc-flow record, else None (a named miss) | M | High — the record readers must all go through the side table; misses rise before they fall |
| 2 | `aarch32-plan.md:168-169,204` + docs/44:103-106 (identity, not bytes) | `tex.rs`, `cmd.rs` (SetRenderTargets/RegisterTexture/Compare paths) | **Object registry keyed by guest address at first sight**: every object pointer any proc sees registers its host-side record (extend TEX32/BUF32; add WIN32/PROG32/EV32); game-created wrappers (the empty copies) resolve through registration, never through their bytes | M | High — this is the black-screen fix (the one colour slot with no texture) |
| 3 | `aarch32-plan.md:204` (guard corrects, never behaves) | `tex.rs:174-199,228-255` | **Demote `tex32_fill` and `tex32_copy` to diagnostics**: keep the decode only as a named, counted report behind the guard's env; delete the descriptor-match "took the earliest" path (`tex.rs:254`) — wrong-object uploads are worse than a named miss | S | Medium — some flows that resolved via the decode may miss until phase B/C records land |
| 4 | `aarch32-plan.md:194-204` (the conversion table) | `src/graphics/src/nvn/abi32.rs`, `obj.rs` | **Convert the remaining pointer-bearing records at the wrapper**: `NVNbufferRange` arrays (arm32 4-byte-pointer stride), `prog_t`'s in-object `sd` (side-table by serial), `win_t`'s `tex[4]` (WIN32), `ev_t`'s `val` (EV32); audit the debug/memory callback tokens against `:203` | M | Medium — each record is guard-verified before conversion (docs/44:107-110's checklist) |
| 5 | `hle_a32rt.c:349-359` (one checked-pointer boundary) | `src/runtime/src/a32/mod.rs` (+ callers in `run.rs`, `kernel.rs`, os, graphics) | **One `guest_span(a, bytes, writable) -> Option<*mut u8>`** with range/overflow/writability (contiguity is free under BACKING): the sync arms, TLS, DebugString/Break reads, hle32 slots and the graphics guest reads all call it; `host_of` stays for known-flat reads only | M | Medium — touch points are many; the cross-page regression tests pin behavior |
| 6 | `recomp.h:166-171` + `hle_a32rt.c:242-273` (the A32 ABI gate) | `src/translator3ds/src/abi/recomp.h`, `src/runtime/src/a32/code.rs:91-93` | Add `DM_A32_ABI_VERSION` (separate from RECOMP_ABI 8) exported by every Switch32 library, checked at install with a named refusal | S | Low |
| 7 | `hle_a32rt.c:107-163` (stop uniformity) | `src/runtime/src/a32/run.rs:767-846` | Add the opcode-word + coarse-class line to guest-fault stops (the `a32_opcode_class` bit tests) | S | Low |
| 8 | `aarch32-plan.md:137` (discovery provenance) | `src/translator3ds/src/discover.rs`, `switch32.rs` | Record each entry's provenance (symbol/init/reloc/edge/table); missing-code stops name the incoming edge | M | Low |
| 9 | `hle_nvn.c:2619-2740`, `nvn_obj.h:293-294,339` (present/pool conventions) | `src/graphics/src/nvn/{window,pool}.rs` | Diff nxrs's present/avail/ticket and descriptor-pool empty-slot semantics against nxnative's; adopt the empty-slot-reads-zero rule for the UAB churn work (docs/43 R19 Gate 4 suspect) | S | Low |
| 10 | `hle_nvn.c:2662-2700` (measurement) | metrics + `scripts/play.py` | Add the @rec/@submit/@passes/@draws-per-frame columns and the top-5-per-300-frames host-cost line to the run report (the 43-lane baseline format) | S | Low |
| 11 | `hle_a32rt.c:361-384` (A32 QueryMemory) | (already routed through `Space::a32`) | No change; cited as the reference for boundary tests (region edges, holes, permissions) | — | — |
| 12 | `hle32.c:100-149` (the SVC map) | `src/runtime/src/a32/svc.rs:31-170` | Straight port already landed (rows, pairs, pointer switch, 0x34 rejection); keep as the parity reference when rows change | — | — |

**Straight ports** (byte-for-byte or near): nothing left to port mechanically — the shared
headers/rows are already identical (§2.2, §2.5); row 6 is the last shared-file change.

**Adaptations** (nxnative's rule, nxrs's code): rows 1-5 — the side-table/registry convention,
the wrapper conversions, the checked-pointer choke point. nxrs's Rust structures stay; their
*behavior* moves to nxnative's.

**Deletions** (nxrs pieces removed in favor of nxnative's shape): the +0x00 tag and `TEX32_TAG`
(`tex.rs:62-96`), the Initialize descriptor write (`tex.rs:469`), the buffer record's arm32 field
writes (`pool.rs`), `tex32_copy`'s descriptor matching (`tex.rs:228-255`), `tex32_fill` as
behavior (`tex.rs:174-199`), and `tex_view`'s in-place `*(t as *const tex_t)` path on the A32 lane
(`tex.rs:134-137` — the 64-bit lanes keep it; one convention for the A32 lane only, per
`arm32.md:60`).

## 4. Phased order with acceptance gates

The end gate: **NSMBU boots and renders non-black on macOS following nxnative's conventions** —
title screen captured through the fullres and window paths, then gameplay scenes
(`scripts/play.py nsmbu`'s route checks). Evidence discipline throughout: the object guard runs
once per change and its per-kind/per-offset first-change list gates the next step (docs/44:156-159);
every diagnosis from evidence first, fix second.

**Phase A — the convention lands (records host-side only).**
A1: deletions of row 1 (tag, descriptor write, buffer field writes) and the `tex32_fill`/`tex32_copy`
demotion of row 3. A2: the `guest_span` choke point (row 5). A3: the ABI gate (row 6) and stop
uniformity (row 7).
*Gates:* the guard's first-change list shows **zero host-originated ranges** (the host writes no
guest object byte on the A32 lane); the cross-page and sync-SVC regression tests pass unchanged;
a synthetic stale-ABI library is refused by name; the run still presents frames (misses may rise —
accepted, named).

**Phase B — identity, not bytes.**
B1: the object registry (row 2) over textures first (RegisterTexture/Compare/WriteTexels/SetRenderTargets
resolve through registration). B2: builders audited through the guard (TXB32 stays the only builder
state).
*Gates:* `TextureCompare` on the game's own wrappers resolves (the 171-miss baseline falls);
the `a draw with no render target bound (1 colour slots, 0 with a texture)` fault stops naming an
empty slot; no tag-dependent resolution remains (grep + guard).

**Phase C — the remaining records, per the guard's checklist.**
C1: `win_t`'s texture array (WIN32). C2: `prog_t`'s in-object shader data. C3: `ev_t`'s pointer.
C4: `NVNbufferRange` arrays (row 4). Each record: guard evidence → one conversion → one run.
*Gates:* per record, the guard shows the host never re-reads those object bytes; the frame's
draw/pipeline counts hold (235 draws / 43 passes / 143 pipelines, docs/44:20).

**Phase D — the picture.**
Run with the guard once per change, then without diagnostic overhead; capture the title screen
non-black through `fullres`/`shot` (`/tmp/nxrs_ctl_<pid>`, docs/44:130-134), then gameplay scenes.
*Gates:* title.png non-black on both capture paths; then the play.py route checks pass; no new
`[RED]` line in a clean hour-long run; the perf columns of row 10 recorded beside the run
(replay CPU 2.6 ms of 16.67 ms stands as the baseline).

Parts of this are straight ports (row 6), parts adaptations (rows 1-5, 8-10), and the deletions
listed in §3 are nxrs-only pieces removed for nxnative's shape. Nothing in the 64-bit lane changes.

## 5. What not to port

| nxnative piece | Why not |
|---|---|
| **`translate.py` itself** (`dm/tools/arm32/translate.py`, 1476 lines) | It lowers the A32 integer core only and sends VFP, NEON and Thumb-2 to `INTERPRET` (`translate.py:4-6`; `aarch32-plan.md:58,84`). nxrs's `translator3ds` is the superset (ARM+Thumb, VFP, NEON, crypto — `docs/reference/arm32.md:10`). Porting it would delete working lanes for a weaker one |
| **nxnative's NEON lowering state** (runtime helpers, immediates, one VLD1/VST1 form — `aarch32-plan.md:58`, parity row `:84` "Blocking") | Explicitly incomplete and the plan's own blocking item; nxrs's `codegen/neon.rs` is already past it. Its *instruction-family census* method (port by family until zero `INTERPRET`, `aarch32-plan.md:266-270`) is the part to copy — as process, not code |
| **The boot takeover list** (`hle_a32rt.c:436-460`, eleven exact-name zero-arg takeovers) | nxnative's plan declares it must be replaced by registry-planned adapters (`aarch32-plan.md:157,444`); nxrs's `hle32.rs` `plan`/`bind_names` is the general mechanism already. Do not back-port the shortcut |
| **The single global `Thread32`** (`hle_a32rt.c:292,299-300` — one `g_thread` memset per `dm_a32_run`) and the **linear code/host lookups** (`hle_a32rt.c:218-231`) | nxnative's own plan names both as wrong for the reusable lane (`:176-185` persistent per-thread contexts; Phase 2's hash/sorted map `:260`); nxrs's `Thread32` per kernel thread (`run.rs:729-763`) and `CodeMap` (`code.rs`) are the designed state |
| **The monolithic build fingerprint / one-C-unit cache** (`aarch32-plan.md:59`, Phases 1 and 8 `:250-256,298-313`) | That is nxnative's packer economics (python packer, per-module dylibs, `a32.tsv`). nxrs's cargo-driven build caches differently; take the *per-module content key* idea only if A32 rebuild times become a measured problem |
| **hle32.c's in-dispatch `QueryMemory`** (`hle32.c:103-109`) | nxrs routes QueryMemory through `Space::a32` with the full region state; the C version is a boot-stage simplification (its own plan Phase 4 replaces it, `aarch32-plan.md:272-278`) |
| **The "correct the host layout to co-exist with game writes" alternative** (`aarch32-plan.md:435-436`'s first option) | Deliberately rejected by the owner: docs/44 §5 shows per-field layout co-existence converges slowly and every byte stays contestable. The side-table-only convention is the ruling; do not reintroduce layout-packing workarounds |
| **The Metal replay layer** (`nvn_mtl.m`, `nvn_obj.h`'s MTL API surface) | nxrs replays on Vulkan/MoltenVK with its own record payloads; only the conventions (§2.6) transfer |
| **Dynarmic contingency** (`arm32.md:28`) | A documented fallback for nxnative's from-scratch host; nxrs has its own translator and no third-party JIT lane to fall back to |
| **iOS static packaging (Phase 11, `aarch32-plan.md:331-335`)** | Out of the macOS lane's scope; revisit only if an nxrs iOS port of the A32 lane is ever planned |
| **The alias-region (address-space type 0) support** (`aarch32-plan.md:151,445`) | Explicit non-goal until an A32 title using it is surveyed; nxrs's type-2 lane must reject it by name, not approximate it |

## 6. Method notes

- The guard is the ground truth for every layout question: run once per change
  (`NXGFX_A32_GUARD=1` + `NXGFX_A32_GUARD_DUMP`), read the per-kind/per-offset first-change list
  and the dumps, and let each finding correct one design decision (docs/44:156-159;
  `aarch32-plan.md:204`). When the convention lands, the guard's job narrows to proving the host
  writes nothing.
- The macOS crash reports (`~/Library/Logs/DiagnosticReports/*.ips`) carry the guest's faulting
  frame and registers; `sample <pid> 3` resolves generated C frames (`f_00B14574`) beside host
  frames; `NXRS_WAIT_ACCT=1` names the spinning thread (docs/44:160-163).
- Runs go through `build/play/20261211-nsmbu-guard/run.sh` + `daemon.py` (the `.app.tmp` swap and
  the sub-50 MB relaunch), captures through the control socket (docs/44:130-134).
- nxnative's tree is a pinned export without `.git`; cite it by path and line only, and re-verify
  against the pinned checkout before treating a line number as load-bearing (the R18 lesson,
  docs/43 R18:677).
