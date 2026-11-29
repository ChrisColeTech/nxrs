# 39 - PS4 study: PS4Recomp, our stack, and how PS4 support should be added

**Status: study (2026-11-29), read-only.** One delegated study agent; the lead commits. Nothing in the engine was
changed, built or run, and no game was run. What I did: cloned `https://github.com/wie-project/PS4Recomp` into
`D:\Projects\PS4Recomp` (HEAD `c27d204`, 2026-11-29, 351 commits since 2026-09-18), read its source and its GitHub
issues (`gh issue list/view`), read three files of shadPS4 through `gh api` (no clone), and read our docs and code.
None of PS4Recomp's scripts, builds or tests were run.

Labels: **[V]** I read it in this study (file:line given). **[I]** inferred, not read or not run. Cites `P/...` are
into `D:\Projects\PS4Recomp`; `S/...` are shadPS4 `main` as of 2026-11-29 (read through `gh api`); bare paths are
into this repo. (wxrs is not a precedent: the owner says it has since been migrated into nxrs, so a separate app is
judged on its own merits in §6.)

## 0. Where the decisions stand (read this first; updated 2026-11-29)

This document grew through a conversation with the owner. Several early sections describe options that were later
set aside. They are kept as the record, and this table says what holds now:

| Question | Now | Superseded text |
|---|---|---|
| Inside nxrs or separate | **A separate project, psxrs**, porting pieces from nxrs (§6.2) | §1's first recommendation, §6.1 layout, §7 PS4-W0..W7 waves (nxrs-internal) |
| Fork or clean | **A clean implementation**; rps5e, AnyPS5, PS4Recomp, shadPS4 and pkg-to-anyps5 are references (§6.2) | §6.2 "Option B" (fork) |
| CPU path | **Recommended, decided by L0's numbers (§5.3)**: one pipeline with two outputs, as nxrs. An **x86-64 → C lifter** with nxrs's techniques is the backend for PS4 (native and web) and PS5 web. **Run in place** (relinked PE, the AnyPS5 model) is a native fast path where L0 or a title's FPS demands it (PS5 native likely) | §5's one-line dismissal of C; "run in place for both consoles" (§2.11 "What it means", earlier §0); §5.1's run-time image mechanics |
| Web target | **Feasible for PS4** by nxrs's evidence (memory64, workers, I/O worker, WebGPU ring, naga WGSL, run-time shaders through the launcher); blocked for fiber titles until wasm stack switching, and for GS/tessellation until lowered. **PS5 web: light titles only** (16 GiB cap) (§5.3.3) | Q7 "Web disabled" |
| Consoles | **Both from day one**; PS4 first for the GPU, PS5 alongside where it costs little (§6.2, Q9) | "PS5 as a second target" |
| Shaders | Our own GCN/RDNA → SPIR-V with a per-generation decoder into one IR, AnyPS5's design (§2.11) | §5.2's link-or-port of shadPS4's recompiler (kept as sizing data) |
| First slices | P1-P4 package slices (§2.10; P4, the PS4 fake package, follows shadPS4Plus's chain in §2.12), then X2-X10 (§6.2), with the lifter lane L0-L5 beside X1-X3 (§5.3.5) | — |
| Owner's inputs | Senran Kagura `.pkg` (PS4 fake package [I]); GTA VI folder and `.pkg` (PS5) (§9) | — |
| Project rules and files | nxrs's architecture and style rules on every psxrs crate from the first commit; layout and P1/P2 file lists (§12) | — |
| Licence, tables, `show`, window | MIT; large tables as data files, keys split per file; `show` a developer verb only; a **new** window module (§12.5) | §12.3's first "ported front" plan |

Open: Q4 (data in place or copied), Q5 (gameplay title), Q6 (running reference tools), Q7 (reopened by §5.3: Web
is feasible for PS4), Q8 (naming), Q12 (accept the C-lift-first recommendation and L0's decision rule), Q10 (why psxrs over AnyPS5, and the relink model), and the gaps in §11. Q11 is answered: the two PS4
fake-package RSA keys are ported as source constants (§2.12).

## 1. Summary

- **PS4Recomp** is an ahead-of-time recompiler from PS4 x86-64 ELF to **macOS on Apple Silicon**: x86-64 is lifted
  straight to **ARM64 assembly** (it emitted C until 2026-10-19), linked with a C/Objective-C HLE runtime of 86
  libraries (~2,070 shim functions), and draws through **Metal** with shadPS4's GCN shader recompiler (SPIR-V, then
  MSL through SPIRV-Cross). Four titles are listed Playable (Yakuza 0, Driveclub, Gravity Rush Remastered, Uncharted
  1 of the collection), four In-Game. **Licence GPL-2.0** (its shader recompiler is shadPS4's GPL-2.0-or-later code).
  Its CPU half does not help us: our host is x86-64, so the guest ISA needs no translation. Its HLE layer, its GNM
  executor, its bring-up order and the shader recompiler it vendors are the useful parts (§2.8 says what using
  their code would require).
- **Our host changes the problem.** On Windows x86-64 a PS4 executable's own machine code can run natively, at
  identity addresses, once a few instruction classes are rewritten ahead of time: `fs:`-relative TLS (Windows user
  code cannot set FS), SSE4a `EXTRQ`/`INSERTQ` (Intel hosts, including this machine's Core Ultra 9 285K, lack them),
  and raw `syscall`. shadPS4 does exactly this, at load time (`S/src/core/cpu_patches.cpp:150-200, 941-959`). Done
  offline, it is a static rewrite with no JIT and no interpreter. Almost all of the work is the OS (libkernel, libc
  and the Sce* libraries) and the GPU (PM4 command buffers and GCN shaders on Vulkan).
- **Owner direction (2026-11-29): a standalone psxrs that ports pieces from nxrs**, so nxrs development is not
  slowed and the work can go in small, throwaway experiments. That plan is §6.2. The original recommendation
  follows, with the reasons it was made.
- **First recommendation: a PS4 target inside nxrs, as sibling crates following the 3DS precedent** (`translatorps4`,
  `runtimeps4`, `osps4`, `gpups4`, `frontps4`), reached through the unchanged `nxrs-build build <source>`. The
  launcher keeps one library and one Play / one Build, and Web is disabled for PS4 titles with its reason. The
  reasons are reuse, the launcher integration and the workflow (§6). Licensing does not decide it. Using
  PS4Recomp's or shadPS4's GPL code (for example shadPS4's 53k-line shader recompiler) carries the same GPL-2
  obligations wherever the code lives, because a separate app would link the same MIT front end and pad stack (§2.8,
  §6). Whether to take that code is a separate owner decision (Q2).
- **Plan: eight waves to first gameplay (PS4-W0..W7) plus fix waves, roughly 14-24 waves in all.** The
  shader translator is the largest and least certain part (§7).

## 2. What PS4Recomp is and how it works

### 2.1 Identity, platform, state

- "A macOS Apple Silicon ahead-of-time (AOT) static recompiler that translates PlayStation 4 (x86-64 ELF) binaries
  into native ARM64 executables and standalone `.app` bundles. No JIT, virtual machines, or MoltenVK required."
  (`P/README.md:3`) [V]. CI and release run only on `macos-latest` (`P/.github/workflows/ci.yml:15`,
  `release.yml:23`) [V]. Written in Go 1.27 (`P/go.mod`), with the runtime in C, Objective-C and Objective-C++ [V].
- **Size [V]** (wc, tests excluded): Go 33k lines, C 96k, headers 22.5k, ObjC 6.6k, ObjC++ 28k, C++ 5k (about 190k
  lines), plus 15k lines of Go tests and the vendored `3rdparty/gcn-recompiler` (53.5k lines of C++). It was
  written between 2026-09-18 (initial commit) and 2026-11-29: 236 commits by its main author, 57 + 45 + 13 by three
  others. That is the best calibration we have for what a PS4 HLE layer costs.
- **The project's own rules** (`P/AGENTS.md:1`): no JIT, no stubs that return 0, honest tests [V].
- **Windows** was proposed in issue #2 (closed). The author: "I have only Mac devices… macOS is in any case the main
  platform… But I'm not against the introduction of other operating systems." [V, `gh issue view 2`]. Note: the
  issue's premise that "`pkg/lifter`… emits partitioned C" is out of date (§2.3).

### 2.2 Input: packages, SELF/ELF, PRX

- **Only decrypted, extracted game folders** (`eboot.bin` plus assets); PKG extraction is left to outside tools
  (`P/README.md:25`) [V]. There is **no decryption anywhere**. `ExtractELFFromSELF` rebuilds an ELF from a SELF or
  FSELF container by its entry table and the embedded program headers (`P/pkg/elfloader/self.go:10-11, 44-139`) and
  copies segment bytes as they are (`:141-200`). It works for fake-signed or decrypted SELFs; an encrypted retail
  SELF would produce garbage [V for the code; I for the encrypted case].
- **PRX modules.** A game's own modules (`sce_module/*.prx|sprx`, and paths found as strings in the image) are
  found (`P/pkg/elfloader/modules.go:211`), relocated if they overlap, merged into one guest image
  (`modules.go:415 MergeImages`), and their exports bind the main module's imports (`:530`). They are recompiled
  with the game [V]. System libraries are never loaded: `libc.prx`, `libSceLibcInternal`, `libkernel` and
  `libSceFios2` stubs are "provided by host shims; they are not AOT-recompiled" (`modules.go:13-37`;
  `P/pkg/emitter/asm_emitter.go:936`) [V]. **No firmware modules are needed.**
- **NIDs** resolve through an embedded name list (`P/pkg/elfloader/nid.go:16-17`, `known_names.txt.gz`, from
  ps4libdoc per `README.md:263`) hashed into NIDs (`nid.go:24-52`) [V]. ps4libdoc has no licence on GitHub
  (`gh api repos/idc/ps4libdoc`: none) [V].
- **Patches**: shadPS4's patch XML format applied to the ELF image before analysis (`P/README.md:122-135`) [V].

### 2.3 Translation: x86-64 to ARM64 assembly

- **Target.** Direct AMD64 to ARM64 assembly text, assembled by clang in parallel (`P/README.md:15`,
  `P/pkg/lifter/arm64_lifter.go:186-187`) [V]. Until 2026-10-19 it emitted **C**: commit `9f9a6ed` (2026-10-11):
  "the assembly has accelerated dozens of times and the weight of silk has decreased by 3 times", and commit
  `f718d2b` "Finally, assembly…" deleted `pkg/emitter/c_emitter.go` (1,209 lines) and `pkg/lifter/lifter.go`
  (2,135 lines) [V, `git show --stat`]. Lesson: for x86-64 guests, generated C cost them build time and code size.
- **Register model.** Guest GPRs pinned to ARM64 registers: X19-X25, X8-X15 for the GPRs, **X26 = guest RSP, X27 =
  guest FS base, X28 = guest memory base** (`arm64_lifter.go:46-52`). Every guest access is `[x28, addr]`
  (`:735-758`): guest addresses are offsets into one host mapping, not host addresses [V]. YMM registers are split
  across two NEON registers (v0-v15 low, v16-v31 high; `:170-191`) [V]. x86 TSO is kept with LDAPR/STLR on non-stack
  accesses (`P/pkg/lifter/arm64_lifter_tso.go:12-20`) [V]. Separate files lower SSE/AVX (`arm64_lifter_simd.go`,
  4,131 lines), x87 (`_fpu.go`), MMX, BMI, string ops and locked ops [V].
- **Function discovery.** Roots: the ELF entry, `.init_array`, `main`, every `STT_FUNC`, and in stripped images
  pointer relocations and read-only data checked against `.eh_frame` extents (`P/pkg/disasm/seed.go:13-60`;
  `P/pkg/elfloader/ehframe.go`, 805 lines) [V]. The CFG and jump-table recovery are in `pkg/disasm/cfg.go` (1,296)
  and `jumptable.go` (860) [V]. Analyzer output posted on issues #67 (Infamous Second Son) and #70 (Wipeout Omega
  Collection): 32,376 and 16,027 reachable functions, **100.00%** of reachable instructions supported, and "0
  SYSCALL/SYSENTER ops" in the Infamous CFG [V, `gh issue view`].
- **Indirect branches.** A jump table becomes a local compare chain (`arm64_lifter.go:1256-1300`). Anything else
  goes to `_recomp_indirect_jump/_call` (`:1303-1357`), a three-level 16-bit-per-level table lookup of the guest
  RIP, with a slow path through `recomp_dispatch_external` (`P/pkg/emitter/asm_trampoline.go:438-500`) [V]. Calls
  push the guest return address on the guest stack (`arm64_lifter.go:1324-1330`) and RET pops it, but control
  returns by the host `ret` (`:1359-1364`) [V].
- **TLS.** `fs:[disp]` is `x27 + disp` (`arm64_lifter.go:573-596`). The TCB holds the thread object at `+0x10` and
  the stack-guard value at `+0x28` (`P/pkg/runtime/core/recomp_runtime.c:461`;
  `P/pkg/runtime/kernel/threading/ps4_threading.c:876`) [V].
- **Syscalls.** `SYSCALL` lowers to `shim_syscall` (`P/pkg/emitter/hle.go:246-255`,
  `P/pkg/runtime/kernel/syscalls/ps4_syscalls.c:1479`), with 16 numbers implemented (`hle.go:15-34`: exit, read,
  write, open, close, getpid, mmap, munmap, mprotect, clock_gettime, thr_self…) [V]. Raw syscalls are rare because
  libkernel is HLE [I from #67].
- **Host calls.** A shim is `void shim_X(GuestContext *ctx)` and reads its SysV arguments from the context
  (`P/pkg/runtime/modules/libSceGnmDriver/ps4_gnmdriver.c:2589-2596`). The bridge saves the pinned registers
  (`asm_trampoline.go:3-30`) [V].

### 2.4 Runtime: memory, threads, kernel

- **Memory.** One 2 TB anonymous mapping holds the whole PS4 address space (system-managed and flexible memory below
  32 GB, user pools from `0x10_0000_0000`, direct mappings up to about `0xFA_AAA0_0000`). It is mapped *above*
  2 TB so a host pointer can be told from a guest address by range (`recomp_runtime.c:395-440, 499-524`) [V]. Direct
  memory, pools and VM extents: `P/pkg/runtime/kernel/memory/ps4_direct_mem.c` (1,391 lines) [V].
- **Threads.** Guest pthreads are host pthreads (`ps4_threading.c:798-886`, "shadPS4 posix_pthread_create_name_np,
  ThreadState::CreateStack"), plus fiber-aware sync, semaphores, event flags, equeues, AIO and signals under
  `P/pkg/runtime/kernel/{sync,equeue,aio,threading}` (about 9k lines) [V].
- **HLE coverage.** 86 module folders under `P/pkg/runtime/modules` [V]. The big ones: GnmDriver (37k lines), Net
  (9.5k), Np (5.4k), Http (4.7k), VideoOut (4.3k), libkernel (3.5k), Pad (2.4k), Font (2.4k), Ngs2 (2.2k), Ajm (2k),
  SaveData (2k), AudioOut (1.7k). About 2,071 distinct `shim_*` functions [V, grep]. NID tables live in
  `P/pkg/emitter/shims.go` (5,110 lines) [V]. libc is HLE, with one guest-memory `memcpy`/`memset`/`str*` family
  (`shims.go:2372-2381`) [V]. The analyzer on #70 shows how much a title needs: 823 imports, 569 host shims, 144
  linked from PRX, 109 unresolved (73 in `libSceNpToolkit2`) [V].
- **C++ exceptions** in the guest are not solved: Silksong is "Suspended… pending guest C++ exception unwinding in
  ARM64 backend" (`P/README.md:37`) [V].

### 2.5 Graphics: GNM to Metal; GCN to SPIR-V to MSL

- **Command buffers.** `sceGnmSubmitCommandBuffers` hands the DCB and CCB guest addresses to
  `ps4_gnm_metal_process_command_buffers` (`ps4_gnmdriver.c:1235-1238`), which queues them and walks the PM4 packets
  on the host CPU into Metal encoders (`P/pkg/runtime/modules/libSceGnmDriver/ps4_gnm_metal.mm:1714-1752`;
  `ps4_gnm_draw.mm` is 15.5k lines, `ps4_gnm_resources.mm` 5.2k) [V]. The libGnm *helpers* that build PM4 in guest
  memory are reimplemented too (`ps4_gnmdriver.c:255-456, 1926-2012`) [V]. Metal 3 and Metal 4 backends, compute
  queues, tessellation on compute (`ps4_gnm_tessellator.mm`) [V]. **No AGC** (that is the PS5's library; nothing in
  the tree) [V, grep].
- **Shaders.** `3rdparty/gcn-recompiler` is shadPS4's `src/shader_recompiler/**` at commit `32021e4` plus its
  amdgpu pixel-format, tiling and register headers, GPL-2.0-or-later, with a C API
  (`P/3rdparty/gcn-recompiler/README.md:1-20`). Changes from shadPS4: the Xbyak SRT walker replaced by a portable
  bytecode, guest memory reads through a callback, asserts as exceptions (`README.md:22-60`) [V]. Output: SPIR-V
  (`include/gcn_recompiler.h:312 gcn_shader_spirv`), then MSL through SPIRV-Cross (their fork, Apache-2.0)
  (`:138, 274, 319`) [V]. The model "mirrors shadPS4 vk_pipeline_cache.cpp + vk_rasterizer.cpp"
  (`gcn_recompiler.h:9`) [V]. **For a Vulkan host the SPIR-V is the end product. That is what shadPS4 does.**

### 2.6 Audio, input, video, saves, files

- **Audio**: a 48 kHz multi-channel mixer into one AudioToolbox default-output AudioUnit
  (`P/pkg/runtime/modules/libSceAudioOut/ps4_audioout.c:5, 216, 741`). ATRAC9 through LibAtrac9 (MIT; submodule
  `shadps4-emu/ext-LibAtrac9`), MP3 through minimp3 (`P/.gitmodules`) [V].
- **Input**: Apple GameController for DS4, DualSense, Xbox and Switch pads (`P/pkg/runtime/modules/libScePad/ps4_pad.m:165,
  732-737`). The touchpad and motion are reported, and there is a keyboard map (`P/README.md:139-172`) [V].
- **Video**: VideoToolbox H.264/HEVC for `libSceVideodec`, `Videodec2`, `Vdecsw` and AvPlayer (`P/README.md:18`) [V].
- **Files**: `/app0` → the game folder, `/hostapp`, `/data` → the data folder
  (`P/pkg/runtime/kernel/vfs/ps4_vfs.c:515-581`). PAK and DATX readers (`kernel/vfs/ps4_pak.c`, `ps4_datx.c`) [V].
- **Saves** under `~/Library/Application Support/PS4Recomp` or `$PS4RECOMP_DATA_DIR`
  (`P/pkg/runtime/modules/libSceSaveData/ps4_savedata.c:104-111`) [V].
- **Online**: shadNet (shadPS4's PSN replacement) client, licences (`.rif`), add-ons (`P/README.md:184-225`) [V].

### 2.7 How far it gets (quoted, not assumed)

| Title | Status (`P/README.md:27-38`) | Notes |
|---|---|---|
| Yakuza 0 | Playable | "cutscenes and gameplay works in first mission" |
| Driveclub | Playable | issue #51: "30-50 FPS ingame on an M1 Max"; "on M1 8GB RAM worked at 19-20FPS" |
| Gravity Rush Remastered | Playable | issue #58: DrawThread spins about 90% of the time on a guest flag loop |
| Uncharted: TNDC (Drake's Fortune only) | Playable | "intro, cutscenes, gunplay, HUD and 2D overlays at 1080p" |
| The Last of Us Remastered, The Last Guardian | In-Game | renders 3D |
| Catherine: Full Body, Bloodborne GOTY | In-Game | graphic artifacts (#50: Catherine reached gameplay) |
| Hollow Knight: Silksong | Suspended | guest C++ exception unwinding |
| Hogwarts Legacy | In Progress | "halts during early engine startup"; the last commits (2026-11-29) work on it |

No FPS table exists. The FPS above come from issues [V]. `docs/render-performance.md` measures frame-time stability
"capped at 60 FPS" on an M4 Max [V].

### 2.8 Licence and prior art

- **PS4Recomp: GPL-2.0** (`P/LICENSE`, `P/README.md:276`, `gh repo view`) [V]. **shadPS4: GPL-2.0** (`gh api`) [V],
  and the vendored recompiler says GPL-2.0-or-later [V].
- **What "using their code" can mean for a Rust engine.** PS4Recomp's lifter is Go, so it cannot go into our
  build. We can only read it and write our own Rust. Two things can go in unchanged, because our build already
  compiles and links C/C++ (`cc.rs`, the C runtimes, `ffdec.c`):
  - **shadPS4's shader recompiler**, which is C++ with a C API (PS4Recomp's `3rdparty/gcn-recompiler`); and
  - **PS4Recomp's C runtime files** (the HLE modules), less so, since they are written around its macOS bridge.

  "Unchanged" means compiled as C++ and called from Rust through its C API (FFI), the way we already link
  dynarmic's C++ in the oracle (`src/oracle/build.rs:28-30`, `cc::Build::new().cpp(true)`) and opus, vpx and dav1d
  in `os` (`src/os/third_party`, `src/os/build.rs:96-97`). A `build.rs` compiles the library with clang into a
  static library. Rust declares its few `extern "C"` functions (`gcn_compile`, `gcn_shader_spirv`, …) and links it.
  The shader comes back as SPIR-V words that our Vulkan code uses. PS4Recomp already cut it out of shadPS4's tree
  into a standalone library with a C API. We would set it to a Vulkan profile instead of its Metal one; its sources
  stay as they are.

  The licence only matters for those two. There is one other case, a line-by-line port. Copyright covers the code
  someone wrote, not the facts it contains.
  - **Facts, free to use:** what a PS4 function must do and return, struct layouts, register offsets, packet
    formats, constants, the order things must happen in.
  - **A line-by-line port:** their functions, structure and order rewritten in Rust syntax, like translating a
    book. This keeps their expression and is generally still covered.
  - **Writing our own:** learn the facts from their code, then write Rust shaped by our crates. This is not
    covered.
  - **Working rule:** read theirs to learn what the PS4 does; don't transcribe a file function by function.
  - **A port would not fit our architecture anyway.** Their HLE functions read arguments out of a register-file
    struct filled by their ARM64 bridge (`shim_X(GuestContext *ctx)`, §2.3). Ours would be direct `sysv64` calls.
    Their guest pointers are offsets from `mem_base`; ours are identity addresses. Their I/O is Metal, AudioToolbox
    and GameController; ours is Vulkan (`ash`), the WASAPI sink (`os::media`) and the HID/XInput layer
    (`os::input`). Their files run to 15k lines (`ps4_gnm_draw.mm`). Every function would be rewritten around our
    boundaries, so what carries over is the knowledge, not the code.
- **What using their code would require** (GPL-2 terms; not legal advice): any binary we distribute that contains it
  (a game's `<name>_code.dll` statically links the engine library, so that DLL and the engine library) must be
  offered with its complete corresponding source under GPL-2 terms, with the licence text and notices kept. MIT code
  may be combined into such a work, so nxrs's own crates could go in as they are. Using their designs without their
  code carries no such obligation. **Facts on our side** (lead, 2026-11-29): nxrs is MIT (`LICENSE`), and its repository is
  **public** (`github.com/ChrisColeTech/nxrs`, published 2026-11-25), so the source a GPL-2 linked PS4 engine library
  needs offered is already public. DECISIONS §9 (`docs/DECISIONS.md:332-361`) predates that: it was written when the
  engine repository was private. The PS4 game DLLs are built on the player's own machine from their own dumps, and
  nxrs does not distribute them. What changes is that the distributed PS4 engine library, as a combined work, is
  GPL-2 (MIT parts combine with it); the Switch and 3DS libraries don't link it and stay MIT. PORT_PLAN §8's "nothing
  GPL copied" would need a PS4 exception recorded. Where the code lives (inside nxrs or in a separate app) does not
  change this.
- Permissive dependencies (as code: keep their notices): LibAtrac9 (MIT, `gh api`), minimp3 (CC0 [I]), SPIRV-Cross
  (Apache-2.0: notice and NOTICE file; not needed on Vulkan) [V]. The NID name list from ps4libdoc has no stated
  licence (§2.2) [V]. Candidates they do not use [I, not checked this session]: `iced-x86`
  (MIT, `gh api` [V]) for decoding and encoding; AMD's addrlib and Mesa's `amd/common` register headers (MIT [I])
  for GCN tiling and the PM4/register layouts; `rspirv` for emitting SPIR-V.
- Prior art named: shadPS4 ("HLE module architecture and system behavior documentation"), OpenOrbis, ps4libdoc
  (`P/README.md:257-263`) [V]. The repo root's `hello_world.elf` is an OpenOrbis-style homebrew test binary [I].
- **shadPS4 on Windows already runs PS4 x86-64 code natively.** It patches `mov reg, fs:[disp]` into a GS-based read
  of a Windows TLS slot, rebuilding `TlsGetValue` inline (`S/src/core/cpu_patches.cpp:150-200`). It patches
  `EXTRQ`/`INSERTQ` when the host lacks SSE4a (`:416-483, 538-668, 941-942`). Instructions too short for a 5-byte
  jump are left "to be handled at runtime" (`:1040-1046`), through access-violation and illegal-instruction
  handlers that patch them lazily (`TryPatchJit`, `:1300, 2981-3028`) [V].

### 2.9 rps5e (RustPS5Emu): a second reference, asked for by the owner [V unless marked]

I cloned `https://github.com/keklick1337/rps5e` into `D:\Projects\rps5e` (33 public commits, 2026-10-26 to
2026-11-27, one author; the README says work began in 2025). I read it only; nothing was built or run. Cites `R/...`
are into that clone.

- **What it is**: "A PlayStation 5 emulator written in Rust, for Linux and Windows… in the spirit of Wine: the
  game's x86-64 code runs **natively** on the host CPU; the system libraries… are implemented in Rust (HLE); the GPU
  command stream is translated to **Vulkan**, and RDNA shaders are recompiled to SPIR-V" (`R/README.md:13-19`).
- **Licence**: GPL-2.0-only (`R/Cargo.toml` `license`, `gh repo view`). It is GPL-2.0-*only*, not "or later". Every
  source file carries a GPL header by its rules (`R/AGENTS.md` §1 "Source headers").
- **State** (`R/README.md:25-34`):

  | Title | Status |
  |---|---|
  | Terminator 2D | works perfectly |
  | Silent Hill: The Short Message, Astro Bot | playable, shader glitches |
  | Demon's Souls | playable, low fps |
  | GTA V | playable, about 37 fps in the city (Performance mode) |
  | Spider-Man 2 | not playable |
  | GTA VI | "reaches its world" (last commit) |

  "Nearly all" 2D games start and play through. It takes decrypted folders, fake PKGs and exFAT/PFS images read in
  place (`:36`).
- **Size**: about 523k lines of Rust in 12 crates: `ps5hle` 181k, `ps5shader` 159k, `ps5gpu` 134k, `rps5e-gui`
  15.6k, `ps5pkg` 9k, `ps5input` 8.9k, `ps5cpu` 6.1k, `ps5core` 3.4k, `ps5vm` 2.4k, `rps5e-cli` 1.9k, `ps5elf`
  1.2k, `ps5nid` 0.2k (wc).
- **Platform**: Linux first; Windows through `x86_64-pc-windows-gnu`, natively or cross-built
  (`R/BUILD.md:3, 32-55`). On Windows it needs `SDL3.dll` and charges a 13.5 GiB pagefile-backed guest section up
  front (`BUILD.md:37-38`). "Windows on par with Linux" is listed under Later (`R/ROADMAP.md`). CI runs on Ubuntu
  only (`.github/workflows/ci.yml:21, 45`). Hosts need x86-64-v3 and Vulkan 1.3 with
  `VK_KHR_fragment_shader_barycentric` (`README.md:86`).

**Its CPU layer is the R2 design of §5, already built in Rust, including Windows**:
- **Native execution**: one host thread per guest thread. The guest's return address is a sentinel, so leaving
  guest code always goes through the signal handler and `siglongjmp` (`R/crates/ps5cpu/src/exec.rs:1-8`). Imports
  are `lea r11,[rip-7]; jmp [entry]` stubs into an entry that switches to the host stack and dispatches the HLE
  call (`exec.rs:10-18`).
- **TLS**: on Linux the FS→GS prefix byte is rewritten (`R/crates/ps5cpu/src/tls_patch.rs:1-10`). On Windows every
  FS-relative instruction moves into a trampoline that loads the guest thread pointer from a TEB TLS slot
  (`R/crates/ps5cpu/src/tls_win.rs:1-15`). This is §4 G4, solved.
- **Rewriting**: a load-time decode pass per executable segment, before any guest code runs
  (`R/crates/ps5cpu/src/code_patch.rs`). Same-length replacements where they exist; `EXTRQ`/`INSERTQ`, SHA-NI and
  others are emulated from SIGILL (`R/crates/ps5cpu/src/x64emu.rs`).
- **The red zone on Windows**: a gap §4 missed. Windows builds the exception frame directly below the faulting
  RSP and overwrites the SysV red zone, so on Windows every function that uses the red zone runs from a copy with
  RSP lowered (`R/crates/ps5cpu/src/redzone.rs`).
- **A static ISA survey**: `rps5e-cli isa-scan` (`R/crates/ps5cpu/src/isa_scan.rs`), our W1 census.
- **Loader**: accepts both the PS4 SELF magic `4F 15 3D 1D` and the PS5 one `54 14 F5 EE`
  (`R/crates/ps5elf/src/header.rs:8-11`).

**Its GPU and shaders are PS5 only**:
- **Command buffers**: `ps5hle/src/agc` (16k lines) implements libSceAgc and a PM4 interpreter on a GPU thread
  (`R/crates/ps5hle/src/agc/pm4/mod.rs:1-8`). There is no libSceGnmDriver: grep finds no GNM.
- **Shaders**: the decoder is "gfx10 / RDNA2" (`R/crates/ps5shader/src/lib.rs:1`), with its own IR, CFG, wave64
  half-mask analysis and resource planning. SPIR-V is emitted in `ps5gpu/src/shader` (22.8k lines) through `rspirv`
  (`R/crates/ps5gpu/Cargo.toml`). The renderer is `ash`, `winit` and `egui`.

**Closer to what we need?** For the CPU, runtime and OS, yes, much closer than PS4Recomp. It is Rust, it runs
native code on Windows, and it solves G4, the red zone and the SSE4a cases. Its kernel and libc layers serve a
PS4 title in large part, because the PS5 OS grew out of the PS4's and the NID scheme is the same [I]. Three things
differ from our goal:
1. **It is an emulator, not a per-game build.** It patches at load time and has its own launcher. The patch pass
   runs before any guest code, so it could run offline in a build step instead [I].
2. **PS4 graphics would be new work.** That means GNM HLE, the gfx7 (GCN) register maps, and a gfx7 decoder feeding
   its shader IR. GCN gfx7 and RDNA2 share most instruction semantics and both run wave64, so the IR, passes and
   SPIR-V backend are the parts that would carry [I].
3. **Its conventions are its own**: per-file GPL headers, Linux-first, and a "one emulator at a time" lock.

**PS5 support**: yes. rps5e *is* PS5 support at alpha quality, with several AAA titles playable. A psxrs built on
it starts with PS5 working and adds PS4. A psxrs built from scratch would need everything above written for each
console.

### 2.10 pkg-to-anyps5: PS5 debug packages to a game folder [V unless marked]

Cloned into `D:\Projects\pkg-to-anyps5` (24 commits, 2026-10-08 to 2026-10-12, v0.2.5). Read only; nothing built
or run. Cites `K/...` are into that clone. To be reimplemented in psxrs (owner, 2026-11-29).

- **What it does**: it extracts a PS5 debug package (`\x7FFIH`), or an already-extracted game folder, into the
  layout the AnyPS5 relinker takes as input (`K/README.md:1-13`):

  ```text
  source/                      every executable, SELF unwrapped to plain ELF (eboot.bin, sce_module/*.prx, other .prx)
  app0/                        every other file at its package path
  app0/sce_sys/                param.json, icons, PlayGo tables from the CNT container
  ```

  The owner's `E:\Games\PS5\Grand Theft Auto VI PPSA38500 v01.002.001` folder has this shape (`app0`, `source` with
  a plain-ELF `eboot.bin`). It was very probably made by this tool [I].
- **Licence and origin**: GPL-3.0-or-later. The NAPS and inner-image formats and the Kraken decoder "follow PS5PCEM
  (`src/pkg/`), which in turn follows LibProsperoPKG. Both are GPL-3.0, and the Kraken decoder here is a port"
  (`K/README.md:186-193`). It is pure Rust with no dependencies (`K/Cargo.toml`). Size: 6.4k lines including tests.
  The format code is `fih.rs` 236, `pfs.rs` 403, `naps.rs` 300, `inner.rs` 467, `kraken.rs` 1,266 and `selfelf.rs`
  216. The CLI and progress display are `main.rs` 1,083 and `status.rs` 1,687.
- **Measured by its author**: a 93 GB package (172 files, 134 GiB unpacked, 450,700 Kraken blocks) extracted fully
  in 10 min 39 s at 4 jobs, peak memory 345 MiB. A 2.4 GB Unity package took about 7 s (`K/README.md:144-153`).

**The format, layer by layer** (what psxrs must read):

| Layer | What it is | Where |
|---|---|---|
| FIH header (`\x7FFIH`, little-endian, 0x100 bytes) | 0x05 signed byte: 0x00 debug/fake, 0x80 retail (refused). 0x06 format version. 0x10 PFS offset, 0x18 PFS size, 0x20 outer superblock offset, 0x58 CNT offset | `K/src/fih.rs:9-66` |
| CNT container (`\x7FCNT`, **big-endian**) | entry count at 16, table offset at 24, body offset and size at 0x20 and 0x28, content ID at 0x40..0x64. 0x20-byte entries {id, name offset, flags1 (bit 31 = encrypted), offset, size}. Names come from entry id 0x200, else a fixed id table (0x1200 icon0.png, 0x2000 param.json, 0x1001 playgo-chunk.dat, 0x0400 license.dat, …). Encrypted entries (licences) are skipped. Names are checked to stay inside `sce_sys/` | `fih.rs:68-225` |
| Outer PFS | superblock: version 1 or 2, magic 20130315, mode at 0x1C (signed 0x1, 64-bit 0x2, encrypted 0x4), block size at 0x20, inode count at 0x30, inode blocks at 0x40, inode table block at 0xD8, seed at 0x370. Readable only if unencrypted or the seed is `PPRPLAIN-NOAUTH!`. Four inode layouts (signed 0x2C8 or 0x310 with a 32-byte hash before each pointer; plain 0xA8 or 0x100). 12 direct and 5 indirect levels. Dirents of kind 2 (file) and 3 (dir). It holds two files: `pfs_image.dat` and `naps_pkg_layout.dat` | `K/src/pfs.rs:1-250` |
| `naps_pkg_layout.dat` | a 16-byte packed header (file count, compression type, key, shuffle, 256 KiB-block and 64 KiB outer-block counts, CblockInfo count); then outer digests (8 B each), shuffle patterns (8 B), file-offset entries (6 B: 5-byte offset + kind; kind 0x40 = mount size or a sparse region), u2c entries (10 B), then 9-byte CblockInfo records (run base, offset mod, first-chunk compressed length − 1, KDE predictor (bit 2 = Kraken), shuffle index, 256 KiB start). **The CblockInfo table's start differs between packages** (padded to 16 or not): both are tried, and only the placement whose blocks cover the image exactly is kept. Two that both fit is an error | `K/src/naps.rs:1-170`, `K/src/inner.rs:85-104` |
| `pfs_image.dat` (inner image) | logical bytes in 256 KiB blocks, each stored, Kraken-compressed or sparse. The inner superblock, flat inodes (0xA8) and directories sit **after the last file**, found by decoding the tail and matching a superblock to the NAPS mount size. Only flat mode 0x10 is read | `K/src/inner.rs:1-6, 26-32, 347-` |
| Kraken (Oodle newLZ) | header-stripped 256 KiB blocks of one or two 128 KiB chunks; codec flags and the first chunk's compressed length come from CblockInfo. **Only memcpy and Huffman (2- and 4-way) entropy are implemented**; tANS (1), RLE (3) and recursive (5) are reported, not guessed. About 55 MB/s per file per thread | `K/src/kraken.rs:1-9, 49-`, `K/README.md:155-166` |
| SELF → ELF | 32-byte header, 0x20-byte entries, then the ELF header and program headers. Each blocked entry (properties bits 20..31 = program header index) is copied to its program header offset. Section headers are dropped. Encrypted or compressed segments are refused | `K/src/selfelf.rs:1-110` |
| Folder input | executables unwrapped into `source/`, the rest copied into `app0/`. Links followed with loop checks. Writes go to a partial folder and are renamed when complete | `K/README.md:97-117` |

**Safety rules it keeps, worth keeping**: every inconsistency is an error; no partial or guessed file; paths that
leave the output (`..`, absolute) are refused; sizes from headers are checked before anything is allocated
(`K/README.md:135-142`).

**What it does not cover**: PS4 packages. A bare `\x7FCNT` package is refused as "PS4 style" (`fih.rs:34-36`). A
PS4 fake package's PFS is encrypted with fake-package keys, which rps5e reads (`R/crates/ps5pkg/src/lib.rs:24-27`,
`crypto.rs`) [I: details not read]. It also lacks three Kraken entropy types and inner layouts other than flat 0x10.

**AnyPS5, which this tool feeds** (`gh api`, README only; not cloned) [V]: "Tool for automatic PS5 executables
porting to Linux and Windows… Includes a relinker that converts executable to the target system's native format
and implementations of system prx libraries suitable for dynamic linking. No emulation or separate runtime
process." It is C++, GPL-2.0, created 2026-08-03, pushed 2026-11-29, with about 63k stars, an RDNA2 shader
recompiler to SPIR-V, and SDL input. **It is the closest thing to the nxrs/psxrs product shape** (one native
executable per game) found so far, and it has not been studied yet.

### 2.11 AnyPS5: a static relinker, PS5 (and growing PS4) to native Linux, Windows and macOS [V unless marked]

Shallow-cloned (last 200 commits) into `D:\Projects\AnyPS5` (owner, 2026-11-29). Read only; nothing built or run.
Cites `A/...` are into that clone.

- **What it is**: "AnyPS5 relinks PS5 executables into native Linux or Windows programs that run against
  reimplemented system libraries; it is not an emulator" (`A/AGENTS.md:3`). "Nothing is emulated: the converted
  executable runs as a normal process and calls native implementations of the system libraries"
  (`A/docs/dev/ARCHITECTURE.md:4`). **This is the nxrs/psxrs product shape**: a build step that turns a game into
  a native program.
- **The pipeline** (`A/docs/dev/ARCHITECTURE.md:6-48`; `Conversion::Convert` in
  `A/core/relinker/relinker/src/pipeline/Conversion.cpp`):
  1. **`--to-intel`** rewrites AMD-only instructions in the executable and its bundled modules at *relink time*
     (the static form of what rps5e and shadPS4 do at load time), and replaces CLFLUSH/CLFLUSHOPT/CLWB with NOPs
     of the same length. `--to-avx` and `--to-rosetta` lower further for weaker hosts
     (`A/docs/user/USAGE.md:128-131, 190-192`). Instructions a title generates at run time cannot be covered.
  2. **RelinkerPipeline** reads imports by NID, checks syscalls (syscall traps), filters unused NIDs and builds a
     SysV dynamic section.
  3. **GuestModuleBuilder** converts the bundled modules (`sce_module/`), which become `app0/sce_module/*`.
  4. **LinuxElfPatcher / WindowsPePatcher** write `app.elf` or `app.exe`. A Windows entry stub
     (`WindowsEntryStubBuilder.cpp`) sets up argc/argv and loads the libraries. Look-up order: bundled modules
     first, then the host libraries, with libc special-cased (`ARCHITECTURE.md:48, 50-60`).
  5. The **system libraries** (`A/core/libs/prx/*`, 413 library folders) build as shared libraries. After the
     build, `nid_patcher` renames every export to its NID, so the **OS loader binds the game's imports by NID**
     with no runtime of its own (`ARCHITECTURE.md:47`). A function not implemented calls
     `NotImplemented_nid_no_patch`, never a faked success; no per-title special cases (`A/AGENTS.md:6-7`).
  6. Also: a red-zone option (`--frame-red-zone`), TOML game patches checked against every rewritten byte
     (`ARCHITECTURE.md:62-64`), deferred module initialisation on Windows (`:66-72`), a guest heap separate from
     the host allocator, and mimalloc (`:74-101`).
- **Graphics**: `libSceAgcDriver` takes DCB and ACB submissions, runs a PM4 executor (state, draws,
  dispatches), and builds Vulkan pipelines with shader and pipeline disk caches and a pipeline journal replayed
  at start-up (`ARCHITECTURE.md:123-168`). The shader recompiler (`A/core/shader/recompiler`) runs RdnaDecoder →
  ControlFlow (graph and structurize) → Translation (RDNA to IR) → Optimization (SSA, resources, bindings) →
  SpirvBackend. It checks the output with SPIRV-Tools when built with it.
- **PS4 is already partly there** [V, debt notes and sources]:
  - a PS4 `libSceGnmDriver` whose command writers follow shadPS4; the submitted buffers run on the AGC executor,
    with PS4 packet forms lowered to PS5 ones (`A/docs/dev/debt/libSceGnmDriver.md:5-16`);
  - Neo (PS4 Pro) default-state sequences and the alternate tiling of Neo surfaces (noted as a gap;
    `A/docs/dev/debt/changes/feat-gcn-msaa-color-layout.md:9`);
  - a **GCN instruction decoder that maps GCN opcodes onto the RDNA ones, so GCN shaders enter the same IR**
    (`A/core/shader/recompiler/RdnaDecoder/src/GcnInstructionDecoder.cpp:80-103`, `GcnOpcodeTables.hpp`);
  - PS4 module dynamic tables read through the SCE tags (`A/docs/user/USAGE.md:910`);
  - PS4 titles named in its notes: GTA V (CUSA00419), inFAMOUS Second Son (CUSA00223), CUSA00900.

  **This confirms the §6.2 design rule**: one pipeline, with a per-generation decoder and registers feeding a
  shared IR, backend and Vulkan layer.
- **Size and activity**: C++. The relinker is 54k lines, the shader recompiler 98k, `core/libs/prx` 1.36M (much
  of it declared stubs and inventories [I]), `libSceAgcDriver` 495k, libkernel 47k, libc 64k (wc). The repo was
  created 2026-08-03 and last pushed 2026-11-29, with pull request numbers past 28,000, 6,176 forks and 2,434
  open issues (`gh api`). It is a very large, fast-moving, many-contributor project.
- **Licence**: GPL-2.0-only (`gh api`, README "License"). Its rules require third-party code as submodules and
  verbatim upstream notices on adapted files (`A/AGENTS.md:5, 8`).
- **Shaders: its own recompiler, no shadPS4 code** [V]:
  - **No shadPS4 code.** None of its 40 submodules is shadPS4's recompiler. The only shadPS4-hosted one is
    `ext-LibAtrac9` (MIT, audio); `ext-ffmpeg-core` comes from KytyPS5 (`A/.gitmodules`). No shader source names
    shadPS4.
  - **Its own C++ recompiler, about 85k lines** (wc): RdnaDecoder 8.7k, ControlFlow 7.1k, Translation 12.4k, IR
    6.1k, Optimization 22.2k (SSA, SRT walker, resource planning), SpirvBackend 28.2k.
  - **Hand-written SPIR-V.** The backend emits SPIR-V itself from Khronos's `spirv.hpp` headers
    (`SpirvBackend/include/SpirvBackend/SpirvModule.hpp:12`), with no builder library like sirit. SPIRV-Tools
    and glslang are submodules, for validation and optimisation.
  - **GCN goes through RDNA.** GCN is decoded by `GcnInstructionDecoder.cpp`, which maps GCN opcodes to RDNA ones
    through `GcnOpcodeTables.hpp`, then follows the same path.
  - **How semantics are settled** (`A/docs/dev/REVERSE_ENGINEERING.md:7-19`): sources ranked console
    measurement, then the library's own code, then other implementations (KytyPS5, shadPS4, fpPS4, …; "PS4
    sources may differ"), then title call sites.
  - **A hardware oracle for instructions** (`A/docs/dev/HW_ORACLE.md`): `tools/hw-oracle` runs raw RDNA
    assembly on a local AMD GPU (ROCm on Linux, the AMD driver's HIP runtime on Windows) and pins the measured
    results as tests. The shader debt notes cite such runs on gfx1032-gfx1036 cards (`A/docs/dev/debt/shader.md`).
  - **What this means for psxrs.** A clean GCN/RDNA → SPIR-V translator is feasible without shadPS4's code; this
    one is 85k lines and growing. The oracle method needs an AMD GPU, and this machine has two RTX 5090s, so psxrs
    would need an AMD card for it, or rely on documentation and the references.
- **What it does not do**: extract or decrypt packages. It needs a decrypted ELF and its modules
  (`A/docs/user/USAGE.md:43-46`), which is why pkg-to-anyps5 exists.

**What it means for psxrs**:
- **The CPU and runtime model to follow is AnyPS5's, not rps5e's.** That means a relink step that writes a
  Windows PE and resolves imports through the OS loader by NID, with the AMD-only lowering done at build time. It
  is §5 R2 done as a build step, and it fits a per-game `<name>.exe` like nxrs's.
- rps5e stays the Rust reference for the run-time pieces: TLS trampolines, signals, the red zone.
- **The graphics and shader design to follow for both consoles is AnyPS5's**: a GCN decoder mapped into the RDNA
  IR, and PS4 PM4 forms lowered onto one executor.
- **An honest question for the owner (Q10)**: AnyPS5 already produces native Windows programs from PS5 titles,
  and increasingly PS4 ones. psxrs is a clean reimplementation by choice; what it adds over AnyPS5 is our stack
  (Rust, the nxrs front end, pad layer and harness, the launcher, our licence). That is worth stating before the
  waves start.

### How psxrs reimplements it (plan detail)

A console-neutral `crates/package` (the slice-1 `probe` lives here) with one module per layer.

**Shared by both consoles**:
- `cnt`: the big-endian entry table. PS4 `.pkg` files are bare CNT; PS5 packages embed one at FIH 0x58.
- `pfs`: superblock, the four inode layouts, direct and indirect blocks, dirents. PS4 and PS5 PFS share the magic
  and versions 1 and 2 [I for PS4].
- `selfelf`: both SELF magics.

**PS5 only**:
- `fih`.
- `naps`, including the two-placement rule.
- `inner`: the tail superblock search.
- `kraken`: memcpy and Huffman first, then **tANS, RLE and recursive**, which its tests leave out and real
  packages may use.

**PS4 only**: `pkg4`, the fake-key PFS decryption. The step list is in §2.12, from shadPS4Plus: DK3 → IV key
→ image key → EKPFS → HMAC keys → AES-XTS → zlib PFSC.

**Read in place, not extracted**: the runtime's VFS serves `/app0` straight from the package (rps5e does this,
`R/README.md:36`). Extraction (`psxrs-build extract`) is optional, for tools and for the folder layout.

**Steps**:

| Slice | Builds | Verified by |
|---|---|---|
| P1 (slice 1, §6.2) | `cnt` + FIH header + folder probe: title, id, version, icon for all three owner inputs | `info` on each; window capture |
| P2 | `pfs` (outer) + `naps` + `inner` with stored and sparse blocks + `kraken` (memcpy, Huffman) + `selfelf`: `psxrs-build info --list` lists every file of the GTA VI package, and `eboot.bin` is unwrapped | **The owner's extracted GTA VI folder is the oracle.** The list's names and sizes must equal the folder's, and the unwrapped `eboot.bin` must equal `source\eboot.bin` byte for byte (SHA-256) |
| P3 | the rest of Kraken (tANS, RLE, recursive), parallel decode, the read-in-place VFS backend | every file of the GTA VI package decoded and hash-equal to the folder's copy; throughput measured against the 55 MB/s per thread reference |
| P4 | `pkg4`: the PS4 fake-package PFS | the Senran Kagura package lists its files and its `eboot.bin` unwraps to an ELF; retail refused by name |

P2 needs only the owner's two GTA VI inputs and no game run. Its oracle is exact, because the folder is very
probably this tool's output from the same package [I]. If the hashes differ, check that first.

### 2.12 shadPS4Plus: shadPS4's old PS4 package extractor, kept alive as a standalone tool [V unless marked]

Cloned into `D:\Projects\shadPS4Plus` (full history, 3,547 commits; owner, 2026-11-29). Read only; nothing built or
run. Cites `Q/...` are into that clone.

- **What it is**: "a standalone PKG extractor based on code that used to be in ShadPS4" (`Q/README.md:1`). A
  GitHub fork of shadPS4 (`gh repo view`: `isFork`, parent `shadps4-emu/shadPS4`) taken at upstream `d339b3f7`
  (2025-03-27). Upstream has since removed its package extractor, which is why this fork exists [I from its
  description].
- **It is not an improved emulator.** The fork's own 50 commits (author `ShadPs4Plus`, 2025-04-22 to 2026-11-18)
  touch build scripts, `externals`, Qt translations and settings, and the new `extractor/`. The only core files
  touched are two small fixes in `src/core/file_format/pkg.cpp` (`848e8eba` buffer sizes, `bd9aa7ec` bounds in
  the inode and dirent loops) and one in `src/common/io_file.cpp` (`771a8d58`) (`git log --author=ShadPs4Plus
  --name-only`). Every other layer (CPU, libraries, GNM, shader recompiler, audio, pad, saves) is **shadPS4 as of
  March 2025, older than upstream today**. It covers nothing more there, and it is not a reference for those
  layers over current shadPS4.
- **The tool**: `extractor/main.cpp` (103 lines) builds `pkg_extractor` from seven shadPS4 sources
  (`extractor/CMakeLists.txt`). It needs Crypto++ and zlib. It opens a PKG, reads `param.sfo`, and classifies it:
  - **game update**: its flags contain PATCH, written to `<TITLE_ID>-patch`, exit 102;
  - **DLC**: `CATEGORY` `ac`, written to `<TITLE_ID>/<entitlement label from CONTENT_ID>`, exit 103;
  - **base game**: exit 101.

  `--check-type` only reports the class (`extractor/main.cpp:24-65`). It then extracts every file.
  `install_pkg` and `batch_install` scripts place the output in shadPS4's game and add-on folders
  (`Q/README.md:14-21`).
- **Licence and activity**: GPL-2.0 (`gh repo view`; every file carries shadPS4's GPL-2.0-or-later SPDX header,
  e.g. `Q/src/core/file_format/pkg.cpp:1-2`). 1,186 stars, 46 forks, last push 2026-11-18. The open issues are its
  own extractor bugs:
  - #40: an access violation in the PFS inode loop (the bound fixed in `bd9aa7ec`);
  - #36: Np entry decryption reads past its buffer;
  - #28 and #30: special characters and spaces in names (`gh issue list`).

**What it gives psxrs: the PS4 fake-package chain (P4 in §2.10), complete** [V, read]:

| Step | What | Where |
|---|---|---|
| PKG header | `\x7FCNT` big-endian. Entry table at `pkg_table_entry_offset`; content ID; content flags (FIRST_PATCH 0x100000, DELTA_PATCH 0x41000000, CUMULATIVE_PATCH 0x60000000, …); PFS image offset and size at 0x400+ | `Q/src/core/file_format/pkg.h:13-90` |
| Entries | 0x20 bytes {id, name offset, flags1, flags2, offset, size}; names from id 0x200, else by type (`pkg_type.cpp`) | `pkg.h:92-101`, `pkg.cpp:138-175` |
| DK3 | entry 0x10 (ENTRY_KEYS): a 32-byte seed digest, 7 digests, 7 keys of 256 bytes. Key 3 is RSA-2048 (PKCS#1 v1.5) decrypted with the **PkgDerivedKey3** keyset | `pkg.cpp:178-192`; `crypto.cpp:8-26, 72-93` |
| IV key, image key | entry 0x20 (IMAGE_KEY): SHA-256 over the 0x20-byte entry record + DK3 → IV key; AES-128-CBC decrypts the 256-byte image key | `pkg.cpp:193-203`; `crypto.cpp:95-121` |
| EKPFS | the decrypted image key is RSA-2048 decrypted with the **FakeKeyset** → EKPFS (32 bytes) | `pkg.cpp:204-205`; `crypto.cpp:28-46` |
| PFS keys | seed = 16 bytes at `pfs_image_offset + 0x370`. HMAC-SHA256(key = EKPFS, data = LE u32 1 ‖ seed): bytes 0-15 → tweak key, 16-31 → data key | `pkg.cpp:257-266`; `crypto.cpp:164-186` |
| PFS image | AES-128-XTS over 0x1000-byte sectors: tweak = sector number (LE u64) encrypted with the tweak key, data with the data key | `crypto.cpp:188-215` |
| PFSC | `PFSC` magic (0x43534650) searched from 0x20000 in 0x10000 steps; header {block size, block-offset table, data start/length}; blocks **zlib**-compressed (not Kraken, as on PS5) | `pkg.cpp:10-41, 281-316`; `pfs.h` `PFSCHdr` |
| Inner PFS | inodes 0xA8 bytes, dirents with `entsize`; `flat_path_table` marks the user root; files read sector by sector, decrypted and decompressed | `pkg.cpp:300-416, 416-479`; `pfs.h:7-123` |
| Np entries | 0x400-0x403 (license.dat, license.info, nptitle.dat, …) decrypted with the IV key from that entry + DK3 (0x401 noted as failing) | `pkg.cpp:216-255` |

The RSA-2048 private keys are constants in `Q/src/core/crypto/keys.h:7-304`.
- **Two are used to read a package**: PkgDerivedKey3Keyset decrypts DK3, and FakeKeyset decrypts the image key
  into EKPFS. `RSA2048Decrypt` picks one by its `is_dk3` flag (`Q/src/core/crypto/crypto.cpp:72-93`).
- **The third, DebugRifKeyset**, has an initialiser (`crypto.cpp:48-70`) but nothing in the extractor path calls
  it (grep).
- These are the fake-package keys that homebrew tools sign and encrypt fPKGs with. A retail package's EKPFS is
  encrypted with keys held by the console, which none of these is, so a retail package stays unreadable [I: by
  the design of the chain; no retail package tried].

- **Compared with rps5e** (`R/crates/ps5pkg/src/crypto.rs`), which reads PS4 fake packages in Rust [I: not read]:
  shadPS4Plus is the readable C++ reference for every step.
- **Compared with pkg-to-anyps5**: the PS5 package has a plain or `PPRPLAIN-NOAUTH!` outer PFS, NAPS and Kraken,
  and no keys. The PS4 package has an XTS-encrypted PFS keyed through the fake RSA keysets, and zlib PFSC. The
  PFS superblock, inodes and dirents are shared (`pfs.h` and `K/src/pfs.rs` agree on mode bits 0x1/0x2/0x4 and
  dirent kinds 2/3) [V, both read].

**What changes for psxrs**:
- **§11's gap "PS4 fake-package PFS decryption has no format study" is closed**: P4 now has a full step list.
- **§11's updates and DLC gap is narrowed**: the classification (PATCH flags → update, `CATEGORY ac` → DLC by
  entitlement label) and the output layout are known. Delta patches and how an update overlays the base at run
  time are still open.
- **The keys are a decision for the owner (Q11)**: the two RSA keys above. They are public constants of fake
  packages, not console or retail keys, and rps5e and shadPS4 embed them. psxrs needs them to read the Senran Kagura package at all (P4). **Answered (Q11): ported as source constants.**
- **No §0 decision moves.** The emulator half is an older shadPS4, so it changes no choice of reference for the
  CPU, libraries, GNM or shaders (AnyPS5, rps5e and current shadPS4 stay).
- **Bugs to avoid, from its issues**: unbounded inode and dirent loops over a 64 KiB block (#40), Np decryption
  past its buffer (#36), and names with spaces or special characters (#28, #30). pkg-to-anyps5's safety rules
  (§2.10) already cover these.

## 3. Our stack: what a PS4 target reuses and what it must add

### 3.1 How the 3DS and the 32-bit Switch were added [V]

- **3DS** (docs/36): five sibling crates (`translator3ds` 12.5k lines, `runtime3ds` 9.6k, `os3ds` 9.1k, `gpu3ds` 7.8k,
  `front3ds` 1k: wc) in the root workspace (`Cargo.toml` members). Option (c), a separate front end that
  `nxrs-build` would shell out to, was rejected: "it splits the build into two programs' outputs… loses the
  generated-C-on-disk reuse contract… contradicts nxrs's 'a built game carries its data in one folder' rule"
  (`docs/36-3DS-PORT-PLAN.md:166-174`). The input rides the existing `build <source>`, and the contract stays 2
  (`docs/LAUNCHER_CONTRACT.md:126-142`; `src/cli/src/pipeline.rs:809 is_3ds, 1454 build_3ds`). The game DLL links
  `nxfront3ds.lib`, one staticlib with front + os3ds + gpu3ds + runtime3ds, "two Rust static libraries cannot share
  one link" (`src/front3ds/Cargo.toml`). Its entry file maps `nxrs_game_main` to `nxfront3ds_main`
  (`src/cli/src/cc.rs:96-104`). The loader exe is unchanged (`cc.rs:1113-1153`). It has its own C flag set
  (`cc.rs:72 GEN3DS_FLAGS`) and engine lookup (`cc.rs:124 find_engine3ds`).
- **What front3ds reuses**: the Switch front end's setup (ini, log, window, keyboard and pads, control pipe, metrics,
  graceful exit) (`src/front3ds/src/lib.rs:1-11`). **What it does not**: gpu3ds has its own `ash` device and naga
  (`src/gpu3ds/Cargo.toml`), and the 3DS screens are read back and blitted with GDI (`src/front3ds/src/present.rs:1-5`).
  The NVN Vulkan stack (`src/graphics`) is not shared.
- **32-bit Switch** (AARCH32-PLAN, A32-W5, A32-W8): a second guest ISA inside the *same* runtime, OS and graphics.
  A host for the 3DS translator's ABI in `src/runtime/src/a32/`, identity memory in the low 4 GiB, guest threads on
  the runtime kernel's threads, an SVC table in front of `src/os/src/svc.rs`, an AAPCS32 argument reader in `os`, a
  second wrapper per NVN entry (A32-W8 plan items 1-7), `nxfront32_main` (`src/front/src/lib.rs:577`), and
  `build_a32` (`pipeline.rs:1208`). It could share so much because the OS (Horizon) and the GPU API (NVN) are the
  same. **For the PS4 neither is the same**, so the A32 route of plugging into `os` and `graphics` does not apply.
  The 3DS route of sibling crates does.
- **No separate-app precedent exists.** Every console target so far (Switch 64-bit, 3DS, Switch 32-bit) lives
  inside nxrs, and the owner says the one standalone project (wxrs) has since been migrated in. So a separate psxrs
  is weighed on its own merits in §6, not against an example.

### 3.2 Layer by layer

| Layer | Reusable for PS4? | Where | Notes |
|---|---|---|---|
| Package input | no | `src/translator/src/package` | NSP/XCI/NCA/keys are Switch. PS4 is a folder with `eboot.bin` + `sce_sys/param.sfo` |
| ARM64 → C translator | no | `src/translator` (xlate/aot/loader), `translator/runtime/cpu.h:7-32` | ARM64 `Cpu` with x[32] and v[32]. The PS4 guest is x86-64, and the recommended path does not lift to C at all (§5) |
| cc toolchain, object cache, loader exe | **yes** | `src/cli/src/cc.rs:53` (flags), `:617 find_engine`, `:1113-1153 STUB_C` | Bundled clang / llvm-mingw, content-keyed objects, the `<name>.exe` → `<name>_code.dll` → `nxrs_game_main` shape |
| Pipeline, progress lines, data folder | **yes, by pattern** | `src/cli/src/pipeline.rs:1454 build_3ds`, `:1737 build` | A `build_ps4` beside `build_3ds`; the `Analyzing` / `compiled n/m` / `Linking` / `@progress` lines unchanged |
| Runtime memory reservation | **design yes, code partly** | `src/runtime/src/mem.rs:1, 29, 137-150` | Fixed-address `VirtualAlloc` reservations before the GPU driver loads (`front/src/lib.rs:555 claim_fixed_regions`). PS4 needs about `0x40_0000`…`0xFC_0000_0000`, beyond `ADDRESS_LIMIT` 2^39 |
| Runtime CPU, dispatch, kernel | no | `src/runtime/src/{cpu,dispatch,kernel,fiber}.rs` | Horizon threads and ARM64 dispatch. PS4 threads are host threads running native code |
| OS services | no (input and media yes) | `src/os` | HOS IPC and services do not apply. **`os::input` does apply**: DualSense, Edge and DS4 over raw HID with gyro, lightbar and player LEDs (`src/os/src/input/sony.rs:1-11`), XInput, rumble. **`os::media` applies**: the WASAPI sink (`media/sink.rs:1-4`) and H.264 (`media/mf.rs`; FFmpeg on Linux, `media/ff.rs:1-3`) |
| Front end | **yes** | `src/front` (window, keys, ctl, metrics, capture, help) | As front3ds does. The present path needs Vulkan, not front3ds's GDI readback: 1080p60 readback is the wrong shape |
| Vulkan graphics | **infrastructure only** | `src/graphics/src/vk/{device,present,pcache,capture}.rs`; `present.rs:721-737` | Device choice (`NXGFX_GPU`), swapchain present, pipeline cache and capture are generic in design. NVN record/replay, Maxwell textures and shaders are not |
| Shaders | no (tooling yes) | `src/shaders` | Maxwell → SPIR-V. GCN needs its own translator. `spirv-val` in the toolchain and the shader-cache layout carry over |
| Harness | **yes** | `scripts/play.py`, `scenarios.toml` | Needs exe + ctl pipe + run.log + metrics, as for 3DS. Add PS4 button names (Cross, Circle, Options, touchpad) |
| Launcher | **yes, small changes** | `src/launcher/src/services/sources.rs:37-56`, contract v2 | A PS4-folder source check, the `sce_sys/icon0.png` card, a title id that is a `CUSA…` code, Web disabled with its reason (`docs/ARCHITECTURE-AND-STYLE-GUIDE.md:110-114`) |
| Web target | **no** | `docs/35-WEB-TARGET-PLAN.md` | §4 G7 |

## 4. Gaps: what a PS4 target needs that neither project has

1. **An x86-64 → x86-64 static rewriter.** Neither project has one. PS4Recomp targets ARM64; shadPS4 patches at load
   time and patches lazily from fault handlers (§2.8). We need an offline pass that finds every patch site, emits
   trampolines, and handles the short-instruction case without a run-time patcher (§5.2).
2. **SysV ↔ Win64 at every HLE boundary.** Guest code is SysV x86-64; our Rust and C host code is Win64. Imports
   must bind to `extern "sysv64"` functions (Rust supports it on x86_64-pc-windows) or to C with
   `__attribute__((sysv_abi))`. Every call from the host into the guest (thread entries, callbacks, `atexit`, qsort
   comparators) goes the other way. Neither PS4Recomp (AAPCS64 bridge) nor nxrs has this [I].
3. **The PS4 address space on Windows.** Identity mapping from about `0x40_0000` to `0xFC_0000_0000`, reserved
   before the GPU driver and the CRT take address space, as our 2^39 runtime does today. PS4Recomp avoids the
   question with a base register (x28), which native code cannot have. Probe first, as A32-W1 did for the low 4 GiB
   [I].
4. **TLS and the TCB on Windows.** FS cannot be pointed at a guest TCB from user mode on Windows x64. Every
   `fs:`-relative instruction must become a read through a GS-based TLS slot (shadPS4's design, §2.8). That covers
   more than `mov reg, fs:[0]`: also compares, xors and `fs:[reg+disp]` forms (`cpu_patches.cpp:186-260` shows
   three).
5. **A GCN (GFX7 "Liverpool") → SPIR-V shader translator.** It is the largest single gap. shadPS4's is about 53k
   lines with its support code (§2.5) and already emits SPIR-V for Vulkan. Two ways: take it (PS4Recomp's C-API
   wrapper shows how it embeds; GPL-2 obligations of §2.8), or write our own from public AMD Sea Islands ISA
   documentation and the design of its IR passes (SRT flattening, fetch shaders, user-data layout), which is months
   of work (Q2).
6. **A PM4 executor on Vulkan**: DCB/CCB, context and SH registers, draws, dispatches, EOP/EOS events and fences,
   DMA, compute queues, render-target and depth handling with HTILE, GCN tiling and detiling, and VideoOut flips into
   our present. PS4Recomp's 37k-line Metal version and shadPS4's Vulkan rasterizer are the designs.
7. **The HLE layer itself**: libkernel (threads, sync, equeues, direct and flexible memory, time, modules), libc, and
   about 40-80 Sce* libraries per title (#70: 569 shims for one title). This is most of the code.
8. **Guest C++ exceptions.** With native execution in place the guest's own frames and `.eh_frame` are intact, so an
   HLE `_Unwind_*` (or the game's statically linked one) walks real frames. That removes PS4Recomp's Silksong blocker
   in principle [I]. Windows' own unwinder knows nothing of guest code, so a guest fault is caught by a vectored
   handler and never unwound by SEH [I].
9. **The TSC.** Raw `rdtsc` in guest code reads the host TSC, so `sceKernelGetTscFrequency` must return the host's
   frequency (PS4Recomp needed a lowering: `P/docs/rdtsc-lowering.md`) [I].

## 5. The CPU path: lift to C, or rewrite statically in place

| | **R1: lift x86-64 to C** (the nxrs convention) | **R2: static rewrite, native code in place** (recommended) |
|---|---|---|
| What runs | clang-compiled C that emulates registers and flags in a context struct | the game's own instructions at their own addresses, with patched sites going through AOT trampolines |
| Work | a full x86-64 lifter: flags, x87, SSE/AVX, string and locked ops. PS4Recomp's lifter is 18.6k lines | a decoder and patch finder (`iced-x86`), a trampoline emitter, relocation and import binding |
| Indirect calls and jumps | a dispatch table for every guest address (PS4Recomp §2.3) | native; nothing to do |
| Speed | well below native; PS4Recomp left C because of build time and size (§2.3) | native speed. A 285K is far faster than the Jaguar (8 cores at 1.6 GHz) [I] |
| Build time | very long (1.6-1.8M instructions per title, #67/#70) | seconds to minutes [I] |
| Exceptions, setjmp | must be modelled | guest frames are real |
| Web (wasm) | possible in principle | impossible: wasm cannot run x86 code |
| Is it "recompiled"? | yes | the code is rewritten ahead of time and loaded as a prebuilt image, with no JIT or interpreter at run time. It is not translated (owner question Q1) |

**Superseded by §5.3** (the C and wasm path, studied with evidence: the web *is* reachable for PS4, and C-lift
is the recommended first backend). Original text: **Recommendation: R2.** The web is out of reach for the PS4
anyway (§4 G7). R1 costs months for a slower result. R2
also keeps the project's "no JIT" line: the patched image is produced by `nxrs-build`, stored in the build, mapped
RX at start, and never written again [I].

### 5.0 PS4Recomp's C-emitting version (in its history) [V]

The owner asked whether the C version exists. **Yes.** The last commit that emits only C is **`63510f6`
(2026-10-08)**. The ARM64 backend was added beside it in `9f9a6ed` (2026-10-11), and the C files were deleted in
`f718d2b` (2026-10-19). Check it out with `git -C D:\Projects\PS4Recomp worktree add <dir> 63510f6`.

- **What it is**: `pkg/emitter/c_emitter.go` (1,209 lines: chunked C files, a functions header, the dispatch
  shims) and a C lifter in `pkg/lifter` of 12,851 lines (`lifter.go` 2,135, `alu.go` 1,509, `simd.go` 4,014,
  `simd_avx.go` 1,625, `simd_avx_ext.go` 1,918, `fpu.go` 661, `bmi.go` 334, `registers.go` 271,
  `control_flow.go` 188, `memory.go` 128, `flags.go` 68), plus about 2,100 lines of lifter tests.
- **Generated shape**: guest registers as `ctx->rax`… fields, and guest memory as `ctx->mem_base + addr` macros
  (`MEM_U8..U64`, `recomp_context.h:159-162` at that commit). Flags are computed eagerly per instruction
  (`set_flags_add_u%d(ctx, a, b, res)` unless liveness skips them, `alu.go:103-106`) and tested as `ctx->zf`… in
  branches (`flags.go`). `fs:` is `ctx->fs_base + …` (`memory.go`). It is the same family as our translator's
  `Cpu`-struct C.
- **How far it got**: the README at that commit shows one milestone, Hollow Knight: Silksong reaching `_start`
  and its first screen (`README.md:110+`, `images/silk_test_01.png`). The four Playable titles all came after the
  switch to assembly. The author left C for build speed and size ("accelerated dozens of times… weight… decreased
  by 3 times", `9f9a6ed`).
- **What it would mean for us**:
  - It is closer to our code in shape: C chunks compiled by clang into a code DLL, as `cc.rs` already does.
  - It is not closer in code. Our translator is ARM64-only (§3.2), so either way the reuse is the cc pipeline, not
    the lifter.
  - It is GPL-2 (§2.8 obligations if taken).
  - On an x86-64 host it is slower than running the game's own code (R2): a register file in memory, eagerly
    computed flags, a dispatch table for every indirect branch.
  - **Its one real gain is the web lane.** C is what Emscripten compiles, so only R1 could ever give a PS4 title
    Web Play. That would also need a PS4's 5+ GB in the 16 GiB linear memory and GCN on WebGPU (docs/35). If Web
    for PS4 matters to the owner, that is the reason to choose R1; else R2.

### 5.1 R2 mechanics (design, [I] until W0/W2 prove it)

- **Build**: load eboot and companion PRXs (SELF → ELF as §2.2), choose their bases (eboot at its PS4 base,
  PRXs packed above it), apply relocations offline, and scan every executable byte reached by discovery for patch
  classes: `fs:` access, `EXTRQ`/`INSERTQ`, `syscall`/`int`, and anything Jaguar has and the build host lacks
  (checked with CPUID at run time against a build-time census). Write `<name>_data\ps4\image.bin` (the patched,
  relocated image) plus a trampoline object compiled into `<name>_code.dll`, an import table (NID → host symbol)
  and a census (`ps4.tsv`).
- **Short sites** (an `fs:` load shorter than the 5-byte `jmp rel32`): relocate the enclosing basic block into the
  trampoline area and patch its first 5+ bytes (the block-copy technique), or `int3` into a vectored handler as the
  last resort, counted as a red line. Discovery's CFG says where blocks start. The census shows how often this
  happens.
- **Run**: `nxfrontps4_main` reserves the PS4 layout first, maps `image.bin` at its bases, makes it RX, binds
  imports, sets up TLS (one Windows TLS slot holding the TCB), runs module initialisers, and calls the eboot entry
  with the PS4 process parameters on a guest thread.

### 5.2 Porting shadPS4's shader recompiler to Rust: size [V counts, I effort]

Line counts of PS4Recomp's extract (`P/3rdparty/gcn-recompiler`, shadPS4 `32021e4`), by `wc -l` over `.cpp/.h/.inc`:

| Part | Lines | What it is | In a Rust port |
|---|---|---|---|
| `frontend/` (decode, CFG, structurizer) | 10,780 | GCN decoder, control-flow graph (431), structured control flow (812) | port. About 7k of it is tables (`format.cpp` 4,414, `opcodes.h` 2,708), which can be ported mechanically or generated |
| `frontend/translate/` | 6,480 | GCN instructions → IR: scalar/vector ALU, memory, export, interpolation, data share | port |
| `ir/` core | 6,712 | IR values, blocks, emitter (`ir_emitter.cpp` 2,278), opcodes | port |
| `ir/passes/` | 11,400 | 30 passes: SSA, constant propagation, resource discovery and patching, SRT flattening, wave64 lowering, shared memory, hull shader, … | port |
| `backend/spirv/` | 7,429 | IR → SPIR-V | port onto `rspirv` (or our own builder) |
| top level (`recompiler`, `info`, `profile`, `runtime_info`, …) | 1,592 | entry points, shader info, host profile | port |
| `video_core/amdgpu` | 3,124 | pixel formats, register layouts, tiling | port (also needed by gpups4's PM4 executor) |
| `common/`, `compat/`, `core/` | 1,675 | asserts, bit fields, hashes, small vectors | Rust std and crates |
| `api/` (PS4Recomp's C API) | 4,843 | the C boundary, MSL, rectlist | not needed: Rust calls Rust |
| `externals/` sirit, fmt, magic_enum, boost | 119,754 | SPIR-V builder, formatting, containers | not ported (rspirv, std) |

**About 47.5k lines to port** (44.4k recompiler + 3.1k amdgpu), about 7k of them mechanical tables. For scale,
our own Maxwell → SPIR-V crate `src/shaders` is 25k lines of Rust (wc).

**Line counts are a weak estimate** (owner, 2026-11-29). What decides the effort is how the code maps to Rust and how
many separate work units there are [V, grep over `src/shader_recompiler`]:
- **The IR is a pointer graph.** Instructions are raw `Inst*` (about 500 uses) allocated from object pools
  (`ObjectPool`, 18 uses), and blocks sit in `boost::intrusive` lists and sets (`frontend/control_flow_graph.h:25, 56`,
  `structured_control_flow.cpp:26`). Rust cannot express that as written. The IR core becomes an arena with
  indices, which is a redesign, not a translation, and every pass and the backend sit on top of it. This is the
  real cost and risk.
- **Countable, mostly mechanical units**: 532 GCN opcodes handled in `frontend/translate`, 430 IR opcodes
  (`ir/opcodes.inc`, an X-macro table), 170 distinct SPIR-V builder calls in the backend (sirit → rspirv), and
  115 templates. Each maps one to one and can be tested on its own.
- **30 passes**, each self-contained once the IR is in place.

**A real estimate needs a spike** (the first part of W5, or a probe beside W4): port the IR core onto an arena plus
one vertical slice, decoding through SPIR-V, for one real vertex/pixel shader pair from the title. Measure the time
and check it against the C++ oracle below. Then extrapolate per opcode and per pass. Until then, 3-4 waves is a guess
[I].

**The first slice**: the 4-instruction compute shader PS4Recomp already uses as its C-API smoke test
(`P/3rdparty/gcn-recompiler/tools/c_smoke.c:10-13`):

```text
v_lshlrev_b32  v1, 2, v0                       ; VOP2: offset = thread id * 4
buffer_store_dword v0, v1, s[0:3], 0 offen     ; MUBUF: buffer[offset] = thread id (V# in user SGPRs 0-3)
s_endpgm                                       ; SOPP
```

- **Why this one:** no vertex fetch, no exports or interpolation, no textures, a single block. It still runs
  through every layer:
  - the decoder for three encodings (SOPP, VOP2, MUBUF);
  - translation into IR;
  - the arena IR core;
  - SSA, constant propagation and resource discovery (the V# read from user data);
  - a SPIR-V compute entry with one storage buffer.
- **Done when:**
  - it is `spirv-val` clean;
  - it matches the C++ oracle's IR;
  - dispatched on Vulkan over 64 threads, the buffer reads 0..63.

**Slice 2**: a full-screen copy, the first thing a title draws (splash or flip blit). The vertex shader makes
positions from the vertex id (`v_` ALU plus `exp pos0`). The pixel shader samples one texture (`image_sample`, a
T# and S# from user data, `exp mrt0`). This adds exports, interpolation, image resources and the graphics
entry points. Writing the pair by hand needs no game. Once W4 runs a title, its real first shaders replace them.

Timing both slices gives the per-encoding and per-pass rates to scale by.

**How to verify a port**: build the C++ extract once as an opt-in oracle, as the dynarmic oracle is
(`src/oracle`). Feed both the same shader binaries and registers taken from the title, and compare their IR dumps
and SPIR-V (structurally, or by running both through `spirv-val` and a render). Every pass then has a reference.

**Compared with the alternatives for W5**:
- **Link the C++ as it is:** about 1-2 waves, plus the C++ build setup.
- **Port to Rust with the oracle:** about 3-4 waves, one language, no C++ in the engine.
- **Our own from AMD's docs:** 3-5 waves to first menus, with more unknowns after that, since there is no
  reference to check against.

The port keeps shadPS4's design and code structure, so it remains GPL-2 like the C++ (§2.8). It changes the
language, not the licence.

**Where it lives does not change**: either way it is one crate (`gpups4`'s shader module, or `src/shadersps4`) inside
nxrs. Reusing shadPS4's code is a decision about one component, not a reason for a separate project.

### 5.3 C and wasm path (full study, 2026-11-29)

§5 set the C path aside in one line ("slower; buys only the web; out of reach"). That was argued from assumptions.
This section checks it against evidence: nxrs's own web target, PS4Recomp's C backend, other static
recompilers, and our ARM64 → C translator.

#### 5.3.1 What nxrs's web target already solved (Switch: ARM64 → C → wasm, in Chrome)

All [V] from `docs/35-WEB-TARGET-PLAN.md` (cited as 35:line) and the ledger `docs/32-REMAINING-WORK-PLAN.md`
(32:line):

| Problem | How nxrs solved it | Evidence |
|---|---|---|
| Pipeline | Same translator C, a second compile lane: emcc with `-sMEMORY64=1 -pthread -msimd128`, wasm exceptions for setjmp/longjmp; Rust crates (runtime, os, graphics replay) built for wasm64 with nightly + build-std and linked by emcc | 35:68-77, 127-131, 23-26 |
| Code size and compile | Anime Girls: 316,912 functions, 414 MiB wasm64. Chrome streams and compiles it in 1.2 s (lazy) and instantiates in 87 ms. Later 410 MiB after wasm-opt; Beach Bounce 103.8 MiB (gzip 25.2) | 35:90-92, 49, 59 |
| Guest memory larger than a 32-bit wasm memory | **Memory64**, one shared linear memory with a 16 GiB maximum in Chrome. A **compact guest layout**: modules translated at a low base (`WEB_FIRST_BASE`, 7.25-8 GiB) so guest address = linear address (`rt_guest_off` 0, no translation in ~225 raw pointer reads); the guest window claimed from the heap's break; commit and protection in a software page table | 35:30-31, 50, 92-94 |
| Per-title fit | Anime Girls needs a ~7.3 GiB window (wasm64 required, fits 16 GiB). MK8D's 3.03 GB heap needed the compact map's heap region split. Renderer private memory 10.6 GB for Anime Girls | 35:94, 51, 50 |
| No faults or write watch on the web | Lazy heap off; GPU pool sync compares pages only when a draw binds them (86 ms a frame → cheap) | 35:32, 46 |
| Threads | guest threads are Emscripten pthreads (workers); 31-40 engine threads; host stacks shrunk (32 → 4 MiB) to fit beside the guest window. **A hot/cold module split does not work with pthreads**: each thread instantiates the placeholders (~140 MiB each), the renderer reached 16.6 GB | 35:33, 49, 50 |
| Fibers | refused until wasm stack switching | 35:34, 142-144 |
| Data | an I/O worker serves file reads through shared-memory slots and futex waits, HTTP range fetches and an OPFS block store. A boot set is recorded natively and prefetched. Game data is cut into 64 KiB raw-deflate extents. Warm launch fetches 0 bytes | 35:39, 49; `src/cli/src/webzip.rs:1-12` |
| GPU | the Vulkan replay is kept. A **Vulkan device implemented on WebGPU** turns command buffers into ring packets, and a JS GPU worker owns the WebGPU device and an OffscreenCanvas. Async pipeline creation; many WebGPU gaps were lowered one by one (BC block rounding, format shadows, depth read-only, 256-byte storage alignment, comparison-sampler twins) | 35:43-44, 51-55, 62 |
| Shaders | Maxwell → SPIR-V → **WGSL through naga** with rewrites (combined samplers split, base-instance uniform, `diagnostic(off, derivative_uniformity)`, …): used set 114/114. Packs from a recorded run. **Run-time shaders**: the browser cannot run the translator, so a shader the library lacks is POSTed to the launcher's server, which runs `nxrs-build shader-xlate` and answers with SPIR-V | 35:45, 95, 50; `docs/LAUNCHER_CONTRACT.md:218-232` |
| Audio, input, video | an AudioWorklet ring (0 underruns), a keyboard/gamepad input block, pad rumble and lights through the launcher's pad bridge, H.264 through WebCodecs in a media worker | 35:41-42, 54, 64 |
| FP | default FPCR bit-identical; FZ and rounding modes take software paths; relaxed-SIMD FMA where bit-identical | 35:36, 97, 60 |
| **FPS** | **Anime Girls beach 59.2 FPS** (W10f, alone; native ~60). **MK8D menus 59-60, race 36.8 mean** (native 59.9), CPU-bound in one serial chain per frame (lanes' replay, translation of the frame's submission, Chrome's GPU process 7-9.6 ms) | 35:56-57; 32:70, 78 |
| Lifted code speed in wasm | microbenchmark of the generator's shapes, native clang -O1 vs emcc -O2 wasm64: register and memory traffic 1.37 vs 1.80 ns (1.3x), calls 1.07x, **memory64 vs memory32 4%**. Real per-thread CPU: the busiest renderer thread ~10.9 ms a frame vs native's 5.7 ms all-work (**~1.9x**); the frame was ~40% waiting, not slow code | 35:63 |

**What this means for PS4 and PS5**: everything above the CPU translator carries over in design:
- the memory model, threads as workers, the I/O worker and OPFS, the audio and input blocks;
- the GPU ring with its Vulkan-on-WebGPU executor;
- SPIR-V → WGSL with naga;
- run-time shader translation served by the launcher.

GCN shaders are known only at run time, exactly like Ren'Py's. The pieces that are new are the x86-64 → C lifter
and the PS GPU's own WebGPU gaps (§5.3.4).

#### 5.3.2 x86-64 → C lifting done right

**PS4Recomp's C backend at `63510f6` (2026-10-08), why it was slow** [V, read]:
- **Every guest register lives in the context struct**: `ctx->rax`, …, flags as separate bytes `ctx->cf/zf/sf/of`
  (`P/pkg/runtime/core/recomp_context.h:60-80` at 63510f6). Each function is `void fn_0x…(GuestContext
  *__restrict__ ctx)` (`P/pkg/emitter/c_emitter.go:511-525` at 63510f6). Values reach the C optimiser only as
  memory, and every call passes `ctx`, so they are stored and reloaded around every call [I: the usual effect of
  that shape].
- **Flags are written eagerly**: `set_flags_add_u64` writes four flag bytes per arithmetic instruction
  (`recomp_context.h:184-196`). Liveness is per block only: "Conservatively assume flags are live at block
  boundary" (`P/pkg/disasm/cfg.go:937-960` at 63510f6), so every block's last flag write stays.
- **`ctx->rip` is stored at every block** (`c_emitter.go:590-596`).
- **A `_setjmp` at entry to every function that has an unwind frame** (`c_emitter.go:537-551`), which is costly
  on every call.
- **Calls push the return address to guest memory** and then make the C call (`P/pkg/lifter/lifter.go:364-390`
  at 63510f6). Unknown targets go through `recomp_dispatch`.
- **Compiled at `-O2`** (default; `P/pkg/cli/cli.go:479` at 63510f6) for `-mcpu=apple-m1`.
- **The switch commit** says only "the assembly has accelerated dozens of times and the weight of silk has
  decreased by 3 times" (`9f9a6ed`). Whether "accelerated" means run time or build time is not stated [V the
  text; I the meaning]. Its size claim (3x smaller) fits the shape above.
- **Conclusion**: the slowness is the **emitter's choices**: registers in memory, eager flags, a store per block,
  setjmp per function. It is not inherent to C. nxrs's generator (below) makes the opposite choice on every one
  [I: no x86 measurement exists yet; §5.3.5 plans one].

**Other static recompilers** (READMEs read through `gh api`, 2026-11-29) [V]:

| Project | Guest → output | Licence / state | Technique that matters here |
|---|---|---|---|
| **N64Recomp** | MIPS → C | MIT, active | literal per-instruction C into `ctx->rN`; `jal` → C call; tail jumps → calls; `jr` jump tables → switch; `jalr` → `LOOKUP_FUNC(ctx->r25)(rdram, ctx)`. "significantly faster than interpreters or dynamic recompilation" (README:2, 16-25) |
| **XenonRecomp** | PowerPC (Xbox 360) → C++ | MIT, active | the CPU state is an argument to every function, with a base pointer (README:13). **Register locals**: count, condition, non-argument and non-volatile registers "can be safely converted into local variables… the most improvements… executable size decreases by around 20 MB… frame times are reduced by several milliseconds" (README:57-69). Indirect calls through a "perfect hash table" placed after the image (README:29-31). Jump tables detected statically into real switches (README:33-39). VMX → x86 intrinsics, SIMDe for ARM64 (README:23). No exceptions (README:49) |
| **remill** | **x86, amd64 (incl. AVX/AVX-512)**, AArch64, SPARC → LLVM bitcode | Apache-2.0, active | instruction semantics as LLVM IR over a state structure (README:7). A library: the lifting of single instructions, not whole-program recovery |
| **McSema** | x86, amd64, … → LLVM bitcode (on remill) | AGPL-3.0, **archived 2022** | whole-program lifting to bitcode; no longer maintained |
| **rev.ng** | many ISAs incl. x86-64 → LLVM IR, decompiler to C | GPL-2.0 (QEMU-based), active | uses QEMU's per-ISA translators to reach LLVM IR (README:5, 25-27); analysis-oriented |
| **nxrs** (ours) / mkw-recomp | ARM64 → C | MIT | below |
| **PS4Recomp** | **x86-64** → C (until 2026-10-19), then → ARM64 asm | GPL-2.0 | above |

**Of these, only remill, McSema, rev.ng and PS4Recomp lift x86.** None is a game-speed x86 → C recompiler with
published game frame rates [V, the READMEs make no such claim]. The game-speed static recompilers (N64Recomp,
XenonRecomp, nxrs) are all non-x86 guests, but their techniques do not depend on the guest ISA.

**Techniques, and what nxrs already has** (`src/translator`) [V]:

| Technique | x86 need | nxrs today | psxrs takes |
|---|---|---|---|
| **Registers in C locals** | 16 GPRs | "the most used guest registers of a function live in C locals, synced with the Cpu at calls, SVCs, traps, returns and tail exits" (`src/translator/src/xlate/regs.rs:1-2`; `LOCALS = 6`, callee-saved set :20-24) | the same plan, with SysV callee-saved `rbx, rbp, r12-r15` kept in locals **across** calls (XenonRecomp's ABI assumption; guest `push`/`pop` still write the guest stack, so the guest unwinder sees them [I]) |
| **Lazy flags / dead-flag elimination** | CF, ZF, SF, OF (PF, AF rare) from ALU ops | "Function-local NZCV: a generated function keeps its flags in a local `Flags F` and writes c->nzcv only where it leaves" (`xlate/flags.rs:1-2`); flags kept as a kind plus operands and materialised by the kind at use (`fnz_{k}(&F)`, :77-85) | the same lazy record (op kind, operands, result), materialised per condition. Function-wide liveness, not per block |
| **Indirect branches** | `jmp [table]`, `call reg/mem`, `ret` to unknown | symbolic jump-table solver over the function to a fixpoint (`xlate/jumptables.rs:1-6`); O(1) dispatch table, one `u32` slot per 4-byte instruction over the code span, read-only, lock-free (`src/runtime/src/dispatch.rs:1-8`) | the solver's method on x86 table shapes (PS4Recomp's `jumptable.go`, 860 lines, is the reference). x86 instructions are not 4-byte aligned, so dispatch needs a slot per byte of code or a hash table of function starts (XenonRecomp's perfect hash) [I] |
| **Calls** | `call rel32` | lifted calls are C calls | `call` → a C call plus the guest return address pushed (the guest unwinder and `ret`-based tricks need it); `ret` → C return, checked against the pushed address (a mismatch goes to dispatch) [I] |
| **Exceptions, setjmp** | guest C++ EH, setjmp/longjmp | functions with a C++ landing pad (or a setjmp caller) are built resumable: every instruction a label, a runtime resume table (README "Additions", `rt_sj_owner`) | the same. Setjmp only where an LSDA or setjmp exists, not on every function (PS4Recomp's cost) |
| **SIMD** | SSE1-4.2, SSSE3, AVX(1) 256-bit, F16C; SSE4a on Jaguar; AVX2 on PS5 | "FP / AdvSIMD / crypto / CRC32 as portable C" (`src/translator/README.md`, Modules table); `simd.h` with `__wasm__` branches (35:22) | portable C vector code compiled by clang to SSE/AVX natively and to **wasm SIMD128** on the web: a 256-bit op becomes two 128-bit ops (Jaguar itself executes AVX as two 128-bit halves [I]). Relaxed-SIMD FMA where bit-identical (35:60) |
| **x87, MXCSR, rounding** | x87 in some engines; MXCSR rounding and DAZ/FTZ | FPCR paths: FZ and rounding software paths on wasm (35:36) | MXCSR modes → the same fast/slow split; x87 as PS4Recomp's `recomp_x87.c` helpers |
| **Memory** | 64-bit guest pointers | native: guest address = host address (`src/runtime/src/mem.rs:1`); web: guest address = linear address (35:30), `RT_HOST(a)` (`src/translator/runtime/cpu.h:95`) | the same. Native: a reserved PS layout; web: a compact layout in memory64 |
| **Build** | 1.7-1.8 M reachable instructions a title (#67, #70) | chunking, an object cache, clang `-O1 -fno-vectorize -fno-slp-vectorize` ("measured: fewer instructions than either compiler's defaults", `src/cli/src/cc.rs:50-67`) | the same lane and flags, to measure first |

**What lifted C achieves next to native**:
- **No x86 → C game measurement exists** in any source read [V, none found].
- **The nearest evidence**: nxrs's lifted ARM64 C runs Switch titles at their goals natively (MK8D 59.9 FPS race,
  32:70), and on the web its game threads cost ~1.9x native CPU per frame (35:63).
- **For PS4 the guest is weak**: eight Jaguar cores at 1.6 GHz against this machine's Core Ultra 9 285K. A
  2-3x overhead from lifted code would still leave the host well ahead of the console [I: no benchmark run].
- **For PS5 the guest is a Zen 2 at about 3.5 GHz**, so the margin is much thinner [I].

#### 5.3.3 Wasm specifics for PS4 and PS5

| Item | Finding |
|---|---|
| Memory64 in Chrome | in use by nxrs: Chrome 158 instantiates a shared 64-bit memory with a **16 GiB maximum**; memory64 costs ~4% against memory32 on the generator's shapes [V 35:92, 63]. Safari has no 64-bit wasm [V 35:79-80] |
| Guest address space | the PS4 layout spans up to `0xFC_0000_0000`, but a title commits far less. PS4 games get about 5 GB of the 8 GB (PS4 Pro +1 GB) [I, general knowledge]. Direct and flexible memory are allocated by the kernel the HLE implements, so a compact layout can place them low, as nxrs does [I]. **PS5 titles get about 12.5 GB of 16 GB** [I]: with the engine, GPU pool mirrors (nxrs: 626-706 MB, 35:46, 99) and stacks, **heavy PS5 titles exceed 16 GiB**. Light PS5 titles may fit |
| Tab memory | nxrs's Anime Girls renderer: 10.6 GB private (35:50). A PS4 title with ~5 GB guest is in the same range [I] |
| Data | range fetch plus OPFS as nxrs (35:39). PS4 PFSC blocks are already zlib-compressed (§2.12), so they could be served as extents without re-compression [I]. GTA VI's 541 GB is not a web case |
| Threads | pthreads as workers, as nxrs (35:33). PS4 titles run many threads; nxrs runs ~40 |
| Fibers | **libSceFiber is a real PS4 library** (PS4Recomp has `libSceFiber`, 1.2k lines; shadPS4 `core/libraries/fiber`). Naughty Dog's engine is known to use fibers [I]. nxrs refuses fibers on the web until wasm stack switching (35:34, 142-144). **A blocker for fiber titles on the web** until then |
| AVX on SIMD128 | 256-bit ops split into two 128-bit ops; no 256-bit wasm SIMD exists [I, the SIMD128 proposal is 128-bit by definition] |
| Shaders | GCN/RDNA → SPIR-V (§2.11's design) → **WGSL through naga**, as nxrs does for Maxwell's SPIR-V (`src/shaders/src/wgsl.rs`, 1,389 lines, 35:45). Run-time shaders through the launcher's `shader-xlate` route (`docs/LAUNCHER_CONTRACT.md:218-232`). Tint (Chrome's own) is an alternative [I, not checked] |
| WebGPU gaps a PS GPU hits | no geometry, tessellation or mesh stages (35:153-154). GCN uses ES/GS/HS/LS hardware stages, so these need compute lowerings (AnyPS5 already lowers some through mesh paths, `A/docs/dev/ARCHITECTURE.md:160` [V]). **Wave64**: GCN is wave64-only, and WebGPU's subgroups (where present) are usually 32 lanes on NVIDIA, so wave64 ops need emulation. AnyPS5 already runs "a wave64 program on a 32-lane host subgroup" (`A/docs/dev/debt/shader.md`, Vertex entry merged wave info) [V]. 64-bit atomics and some formats are further gaps [I] |

**What blocks first, with the numbers we have**:
1. **PS5**: the 16 GiB memory cap for heavy titles (about 12.5 GB of guest plus engine overhead).
2. **PS4 fiber titles**: no stack switching.
3. **Both**: geometry and tessellation stages, which have no WebGPU equivalent.
4. **Both**: CPU cost on the web. The guest's ~1.9x (nxrs) on top of the lift's own overhead, unmeasured for
   x86.

**Not blocking**: code size and compile time (PS4 titles reach 16-32k functions, #67 and #70, against nxrs's
317k for Anime Girls); data streaming; threads; audio and input; shader delivery.

#### 5.3.4 Re-decision

| | **Native** | **Web** |
|---|---|---|
| **PS4** | run in place (AnyPS5 model): native speed. **C-lift**: one pipeline with the web, nxrs's proven shape; cost unmeasured, margin large (weak guest) | **C-lift only**; feasible by every evidence above, except fiber titles and GS/tessellation-heavy titles until lowered |
| **PS5** | run in place: the speed margin matters here | C-lift; light titles only; heavy titles exceed 16 GiB |

**Recommendation (changes §0's CPU row)**:
1. **One psxrs pipeline with two outputs, as nxrs has.** Everything above the CPU is shared: packages, loader,
   HLE (Rust, built for native and wasm64 as nxrs's `os` is), GPU and shaders.
2. **The CPU translation is the x86-64 → C lifter** (nxrs's techniques, §5.3.2) for **PS4 on both targets** and
   for **PS5 on the web**. One backend, compiled by clang natively and by emcc for the web.
3. **Run in place (the AnyPS5 model) stays as a native fast path**, built only if a measurement says lifted C
   misses a title's FPS goal natively. PS5 native is the likely case.
4. **The HLE is written against an argument interface** (the guest's SysV registers read from the lifted `Cpu`,
   as nxrs's `os` reads AArch64 or AArch32 arguments through one `Args` reader, A32-W7), so it serves either
   backend [I].

This replaces "run in place for both consoles" with "C-lift first, run in place where measured necessary". It is
the nxrs shape. The decision is made **after L0's numbers**, not before.

#### 5.3.5 Plan change: the lifter lane (L-waves), placed after P2 and beside X1-X3

| Wave | Proves | Verified by |
|---|---|---|
| **L0 Measure** | lift a set of the owner's PS4 title's functions to C with registers in locals, lazy flags, symbolic tables and C calls. Senran Kagura's after P4; until then a synthetic x86 corpus of the same instruction mix (#70's opcode census). Run each natively against the same functions run in place, and as wasm in Chrome | ns per call and per instruction: lifted-C native ÷ in place, wasm ÷ native. **Decision rule**: lifted native within 2x of in place on the hot set → C-lift is PS4's single backend; worse → run in place for native, C-lift for the web only |
| **L1 Integer core** | GPR, ALU, flags, branches, calls, jump tables, dispatch for every reachable instruction of one title (census 100%, as #67/#70 show is reachable) | lifter golden tests per opcode class (seconds); a differential oracle against native execution of the same x86 (this host *is* x86-64: the oracle is free) [I] |
| **L2 SIMD and FP** | SSE/AVX/F16C/SSE4a in portable C, x87, MXCSR modes; the wasm SIMD128 lowering | per-opcode differential against the host CPU, native and wasm |
| **L3 Exceptions and setjmp** | resumable functions for LSDA and setjmp callers | a C++ throw/catch fixture; the title's own landing pads |
| **L4 Web lane** | emcc build of lifted C + the HLE crates for wasm64; compact PS layout; workers; I/O worker; shaders through naga to WGSL; the launcher's `shader-xlate` route | the title boots to its first frame in Chrome on GPU 1 (`play.py`-style sheets) |
| **L5 Web gaps** | GS/tessellation compute lowerings, wave64 on 32-lane subgroups, fiber support when wasm stack switching is usable | per gap, a title scene that needs it |

The X-steps of §6.2 stay. X4 ("headless boot to `main`") runs on whichever backend L0 picks.

#### 5.3.6 What is verified and what is not

- **[V]**:
  - nxrs's web facts and numbers (docs/35 rows, docs/32 rows);
  - PS4Recomp's C backend shape at `63510f6`;
  - the READMEs of N64Recomp, XenonRecomp, remill, McSema and rev.ng;
  - nxrs translator techniques (`regs.rs`, `flags.rs`, `jumptables.rs`, `dispatch.rs`, `cc.rs`);
  - AnyPS5's wave64-on-32-lanes note.
- **[I]**:
  - every x86 performance estimate;
  - PS4 and PS5 game memory budgets;
  - Naughty Dog's fiber use;
  - Tint as an alternative;
  - the free differential oracle;
  - PFSC served as extents.
- **Nothing was built or run.** L0 is the measurement that turns the inferences into numbers.

## 6. Module inside nxrs, or a separate app "psxrs"

| Criterion | Inside nxrs (sibling crates) | Separate psxrs (its own repo mirroring nxrs's layout) |
|---|---|---|
| Fit with architecture and contracts | the 3DS pattern exactly: new input on `build <source>`, contract 2 unchanged, same output layout (`LAUNCHER_CONTRACT.md:39, 52-61`) | needs its own build tool speaking contract v2 (or a new one), and the launcher must find and drive a second engine (`docs/ARCHITECTURE-AND-STYLE-GUIDE.md:21-24` knows one) |
| Code reuse | direct: `front` (window, ctl, metrics, log), `os::input` (DualSense and DS4 native, which a PS4 title wants most), `os::media`, `config`, `cc.rs` and the loader, the harness (§3.2) | either a git dependency on nxrs's crates (coupling two repos' versions; `front` and `os` drag in the whole Switch stack) or copies of the input layer, front and toolchain to keep at parity |
| Drops in cleanly | yes: new crates, a `build_ps4` branch, no Switch or 3DS code path changes | yes, and touches nothing of nxrs |
| Build and CI cost | grows: CI builds `--workspace` on Windows and Linux (`.github/workflows/ci.yml:88-93`). Mitigation: PS4 crates out of `default-members`, their own CI job, `nxfrontps4.lib` built only when asked | own CI, own toolchain bundle (another llvm-mingw in the release) |
| Repo size | +100-200k lines on 327k (Rust, wc) [I from PS4Recomp's size minus its translator] | separate |
| Launcher: one library, one Play/Build | free: the chooser already exists, Web disabled with its reason | the launcher must discover and drive a second build tool and a second contract; one Play/Build still possible, but it is new launcher work |
| Licensing (facts, §2.8) | with only our own code: MIT, binary-only allowed. With shadPS4/PS4Recomp code: the PS4 engine library and PS4 game DLLs ship with source under GPL-2; the Switch and 3DS binaries are untouched as long as they do not link that code | the same: with GPL code it ships with source under GPL-2, and it would still contain nxrs's MIT front end and pad stack. A separate repo makes the boundary easier to see, not the obligation smaller |
| Team workflow | the same waves, worktrees, delegation protocol, ledger (`docs/31`, `docs/32`) | the delegation protocol, harness and ledger duplicated in a second repo; cross-repo changes when shared code moves |

**Recommendation: inside nxrs.** The reasons:
1. The reusable layers are exactly the ones that make it one product: the front end, the PlayStation pad stack, the
   toolchain and loader, the harness and the launcher's library.
2. The 3DS proved the sibling-crate shape twice, once for its own target and again when the A32 work shared
   `translator3ds`.
3. What a separate app buys is an independent build and CI and a repo of its own. Inside nxrs, keeping the PS4
   crates out of `default-members` with their own CI job gives most of the first. A separate app then costs a
   second engine in the launcher, copies or cross-repo dependencies of the front end and pad stack, and a second
   workflow.

**The trade-off we accept**: nxrs's workspace and CI grow, and PS4 work shares the repo's merge traffic. **When
psxrs would win**: if the PS4 effort is to run on its own release cadence, by a separate team, or under a licence
the rest of nxrs should not carry, so that the owner wants the boundary to be a repository. Whether to take
shadPS4's code (Q2) is decided on its merits: it saves most of W5, and it brings §2.8's obligations for the PS4
binaries. That decision is needed before W5.

### 6.1 The layout it implies

```text
src/translatorps4   SELF/FSELF → ELF, PRX discovery, param.sfo, NID names, relocations, eh_frame and CFG
                    discovery, the patch census, the AOT rewriter (iced-x86), image.bin + trampolines + import table
src/runtimeps4      the PS4 address-space reservation, image mapping, import binding (sysv64), TLS/TCB slot,
                    guest threads on host threads, the vectored fault handler, TSC
src/osps4           libkernel, libc, the Sce* libraries (NID-keyed table), /app0 /savedata /temp VFS;
                    pad → os::input, audio → os::media sink, H.264 → os::media, ATRAC9 (LibAtrac9, MIT)
src/gpups4          GNM/PM4 executor, GCN → SPIR-V, tiling, render targets, VideoOut flips, own ash device;
                    present into the front end's window on Vulkan
src/frontps4        staticlib nxfrontps4.lib = front + osps4 + gpups4 + runtimeps4; exports nxfrontps4_main
src/cli             is_ps4 (a folder with eboot.bin + sce_sys/param.sfo, or an eboot.bin), build_ps4 beside
                    build_3ds, cc::find_engineps4 / GENPS4 flags, `nxrs-build ps4-info` (census)
src/launcher        sources.rs PS4 folder check, icon0.png card, title words, Web disabled for PS4 with its reason
scripts/play.py     PS4 button names; scenarios per title
```

Output, as for Switch and 3DS: `<name>.exe` (unchanged loader), `<name>_code.dll` (trampolines + entry file +
`nxfrontps4.lib`), `<name>_data\` (`ps4\image.bin`, `param.sfo`, `icon0.png`, saves, and the game's `/app0`, as
owner question Q4 decides). Shared code stays where it lives today: `gpups4` depends on `front`, `os` (input and
media only) and `config`, never on `graphics` or `runtime`. If a Vulkan piece (device choice, swapchain) is to be
shared with `graphics`, it is extracted in its own wave, not as a side task (`docs/ARCHITECTURE-AND-STYLE-GUIDE.md:41-43`).

### 6.2 Alternative plan: a standalone psxrs (owner's direction, 2026-11-29)

**Why §6 first said nxrs.** It optimised for reuse without copies and for launcher integration for free: one
library, one Play/Build, contract 2 unchanged, and the 3DS shape proven twice. It did not weigh three owner
priorities:
- **nxrs development must not be slowed.** PS4 crates in the workspace add CI time, `target/` size and merge
  traffic.
- **The work is experimental.** The rewrite approach, the address-space probe and the shader port are open
  questions answered by spikes. A spike in its own repo can be thrown away without touching nxrs.
- **Small iterations.** A new repo can start with a window and one probe, not with a slot in nxrs's pipeline.

With those priorities, a standalone app is the cleaner start. The cost is copies of the nxrs pieces and a later
launcher change.

**Shape**:

```text
D:\Projects\psxrs                    own git repo, own Cargo workspace, own target/, own CI, own docs
  crates/loader     SELF/FSELF → ELF, PRXs, param.sfo, NIDs, relocations, discovery, patch census, AOT rewriter
  crates/runtime    PS4 address space, image mapping, sysv64 import binding, TLS/TCB, threads, fault handler
  crates/os         libkernel, libc, Sce* libraries, VFS, saves; pad, audio, movies through the ported pieces
  crates/gpu        PM4 executor, Vulkan (ash), tiling, VideoOut present
  crates/shader     GCN → SPIR-V (port of shadPS4's recompiler, or linked C++ while it is ported)
  crates/front      window, ini, log, control pipe, metrics, captures (ported from nxrs front)
  crates/build      psxrs-build: the CLI, compile and link (ported from nxrs cc.rs), output folder
  scripts/play.py   ported from nxrs's harness with PS4 button names
```

**Pieces ported from nxrs** (copied once at a recorded nxrs commit; both repos are the owner's and nxrs is MIT, so
copying is free; a provenance file lists each copied file and its source commit; no git or path dependency on
nxrs, so nxrs changes never break psxrs and vice versa):

| From nxrs | To psxrs | Changes |
|---|---|---|
| `src/front` (window, keys, ctl, metrics, capture, help) | `crates/front` | Switch-only hooks removed (NVN present, docked mode) |
| `src/os/src/input` (sony, xinput, hidio, rumble, motion) | `crates/os` input | buttons in PS4 order instead of Switch order; touchpad report kept |
| `src/os/src/media` (sink, mf, ff, yuv) | `crates/os` media | none expected |
| `src/config` | `crates/front` or its own crate | PS4 settings |
| `src/cli/src/cc.rs` toolchain, object cache, `STUB_C` loader | `crates/build` | PS4 flags; the `<name>.exe` + `<name>_code.dll` shape kept |
| `src/graphics/src/vk` device choice, present, pipeline cache | `crates/gpu` | only the generic parts |
| `scripts/play.py` | `scripts/play.py` | PS4 buttons, title list from psxrs builds |

**Cost of copies**: a fix in nxrs's pad or front code does not reach psxrs by itself. The provenance file makes the
diff easy to find. Port a fix when it matters, as nxrs did with nxnative's code.

**Launcher, later and small**: psxrs-build speaks nxrs's launcher contract v2 shape (`build <source> --outdir … -o …
--machine`, `contract`, `doctor`, `@progress`, `@result`; `docs/LAUNCHER_CONTRACT.md:97-161`). Once psxrs reaches a
first frame, one launcher wave adds:
- a second engine path (`PSXRS_BUILD`, a Settings entry, or `psxrs-engine\` beside `nxrs.exe`);
- the PS4 folder as a source kind routed to it;
- the icon0 card.

The library, one Play/Build and the chooser stay as they are. Until that wave, psxrs runs from its own CLI and
harness. nxrs has no changes at all before then.

**Licence (fact)**: psxrs can take its own licence independently of nxrs. If it links or ports shadPS4's shader
recompiler, psxrs is the GPL-2 work and nxrs stays MIT and binary-only.

**Iterative waves (psxrs)**: small, each visible or measurable. Spikes are allowed to fail and be dropped.

| Step | Proves | Verified by |
|---|---|---|
| X0 Shell | repo, workspace and CI; the ported front end opens a window with ini, log, control pipe and F-keys; the ported pad layer reads a DualSense | a window capture; pad input in the log |
| X1 Probes | the PS4 address layout reserves on Windows before the GPU driver; a sysv64 call and callback; an `fs:` trampoline on a synthetic ELF | probe output; unit tests |
| X2 Census | a real title's folder opens offline: ELF, PRXs, imports, functions, patch sites by class | `psxrs-build info <folder>` |
| X3 Shader spike | slice 1 (the 4-instruction compute shader) through the Rust port, checked against the C++ oracle, dispatched on Vulkan; timed | buffer reads 0..63; oracle match; hours recorded → the shader estimate |
| X4 Headless boot | rewritten image runs to `main` with an import trace | the trace |
| X5 Kernel/libc | to `sceVideoOutOpen` and the first flip, headless | the trace |
| X6 First frame | PM4 executor + present in the window | a capture of the first frame |
| X7 Shaders | slice 2 (full-screen copy), then the title's first real shaders | the title's logos and menu |
| X8 Audio, pad, movies, saves | menu navigation with sound and movies | harness run |
| X9 Gameplay | first controllable gameplay at the FPS goal | harness run |
| X10 Launcher | psxrs builds and plays from the nxrs launcher | launcher tests; a build through it |

**First slices per console** (2026-11-29). X0 and X1 are the same for both: the ported shell, then the probes
(address reservation, sysv64 bridge, the FS trampoline). The console-specific first slices are X2 and X3:

| | PS4 | PS5 |
|---|---|---|
| X2: open a game offline | `eboot.bin` as SELF/FSELF (magic `4F 15 3D 1D`) → ELF; `sce_sys/param.sfo` (title, `CUSA…` id); `sce_module/*.prx`; imports named through NIDs; functions found; patch sites counted by class. `psxrs-build info <folder>` | `eboot.bin` (magic `54 14 F5 EE`; rps5e also accepts the PS4 one, `R/crates/ps5elf/src/header.rs:8-11`); `sce_sys/param.json` instead of `param.sfo` (rps5e reads it, `R/crates/ps5hle/src/app_content.rs`); PRXs, imports, functions, patch sites. Same command |
| Reference to check against | PS4Recomp's analyzer output (issues #67, #70), or running it (Q6) | rps5e's `imports` and `isa-scan` listings on the same dump (needs rps5e built; ask first) |
| X3: first shader | the 4-instruction compute shader in GCN gfx7 encodings (§5.2): decode → IR → SPIR-V → Vulkan dispatch over 64 threads, buffer reads 0..63 | the same three operations in RDNA2 (gfx10) encodings, wave64 first (wave32 next): the same check |
| What it proves | the PS4 loader and the GCN decoder's first encodings | the PS5 loader and the RDNA2 decoder's first encodings |

After these, both reach the same next milestone: X4, the rewritten game running headless to its `main`.

**Slice 1 with PS4 first (owner direction 2026-11-29; the owner's PS4 dump is the Senran Kagura `.pkg`)**:
- **Builds**:
  1. The `psxrs` repo and workspace, `crates/front` ported from nxrs (window, ini, log, control pipe, metrics),
     and `crates/build` with `psxrs-build`.
  2. A PS4 PKG reader for the container only: the `\x7FCNT` header, content ID, the entry table, and the
     plaintext entries (`param.sfo`, `icon0.png`) [I that these two are plaintext; the slice finds out].
     `param.sfo` is parsed into title, title id and version.
  3. `psxrs-build info <pkg>` prints them. `psxrs <pkg>` opens the window titled with the game, showing its
     icon0.
  4. The fake-or-retail check from the package header (the PFS key digest), so a retail package is refused by
     name.
  5. **Both consoles from day one** (owner, 2026-11-29). One console-neutral interface, `probe(source) → Game
     { console: Ps4 | Ps5, title_id, title, version, icon, layout }`, with one module per console and source
     kind:
     - PS4 `.pkg` (`\x7FCNT`) → `param.sfo`;
     - a PS4 folder → `sce_sys/param.sfo`;
     - a PS5 folder → `sce_sys/param.json` + `icon0.png`, with the dump tool's `app0` / `source` / `sce_sys`
       layout found by its files, not by name order;
     - PS5 `.pkg` (`\x7FFIH`) → its embedded `\x7FCNT` container → `param.json`, icon0. The FIH header's u64 at
       0x58 is the container's offset, and byte 0x05 is 0x80 for retail and 0x00 for development
       (`R/crates/ps5pkg/src/pkg.rs` header notes). On the owner's GTA VI package [V, header read]: byte 0x05 =
       0x00, the container at 0x32_4B88_0000 starts `\x7FCNT`, content ID `EP1004-PPSA38500_00-GRANDTHEFTAUTO00`.
       The **same CNT entry-table reader serves both consoles' packages**. Only the outer header differs.

     Nothing in `front` or `build` names a console. They take a `Game`.
- **Verified by**: `info` on the owner's three inputs:
  - the Senran Kagura `.pkg` (PS4);
  - the GTA VI `.pkg` (PS5);
  - the GTA VI folder (PS5).

  Each prints title, id and version and opens the window with its icon. This proves the neutral interface with
  both consoles' packages and a folder.
- **Does not build**: PFS decryption or extraction, `eboot.bin`, any guest code, any GPU work.
- **Proves**: the repo stands on its own, the ported front end works outside nxrs, and the owner's package is a
  readable fake package.
- **Also verified by**: a window capture (PrintWindow) of each, and unit tests on synthetic PKG, SFO and JSON
  bytes. Visible first, as the owner's builds are.
- **Slice 2 onwards**: the package slices P2-P4 of §2.10. P2 covers the PS5 package's PFS, NAPS, inner image,
  Kraken and SELF unwrap, checked against the owner's extracted GTA VI folder. P4 covers the PS4 fake-package PFS.
  After that, X2 (the census) runs on both consoles' executables.

X3 can run beside X1-X2 because it needs no game. Its timing replaces the shader guess in §5.2.

**Owner decision (2026-11-29): psxrs is a clean implementation, not a fork of rps5e.** rps5e, PS4Recomp and shadPS4
are reference designs to read: what the console does, and how each problem was solved. psxrs's code is written new,
in its own crates, with the nxrs pieces ported in. rps5e is the main reference for the CPU and runtime (native
execution, the Windows TLS trampolines, the red-zone copy, SIGILL emulation, import stubs). It is also the
reference for the PS5's AGC, PM4 and RDNA2 shaders, which makes PS5 a possible second psxrs target after PS4.
PS4Recomp and shadPS4 are the references for GNM, GCN and the PS4 libraries. The fork option below is kept only as
the record of what was weighed.

**Option B (not taken): start psxrs from rps5e (§2.9) instead of from scratch.**
- **Gained at once**: PS5 titles at rps5e's state, and its Rust runtime for native execution on Windows: TLS
  trampolines, the red-zone fix, SIGILL emulation, import stubs, thread model. Also its HLE kernel, libc, pad, audio
  and saves, its PM4 interpreter, and an RDNA2 → SPIR-V shader stack on `ash`.
- **Still to do for PS4**:
  - GNM HLE and the gfx7 register maps;
  - a gfx7 (GCN) decoder into its shader IR (shadPS4's frontend is the reference);
  - the PS4-only libraries.
- **Still to do for the nxrs shape**:
  - move the load-time patch pass into a build step, if per-game builds are wanted;
  - a `psxrs-build` speaking the launcher contract;
  - the nxrs front end and pad layer, or keep rps5e's SDL3 and egui.
- **Facts that come with it**:
  - The licence is GPL-2.0-only, with per-file headers.
  - The upstream is one author's alpha, moving quickly. We would either track it as a fork or diverge.
  - Windows is its second platform.
  - It is an emulator by its own description (owner question Q1 applies more strongly).
- **Steps change**:
  - X1 and X4-X5 become "build and run rps5e's runtime on Windows with a PS4 title's eboot" (its loader already
    accepts the PS4 SELF magic).
  - X3 becomes "a gfx7 decoder front end for slice 1 into ps5shader's IR".
  - X6-X7 become GNM on its PM4 interpreter.
  - The PS5 path needs only a run on the owner's PS5 dump to check where it stands [I].

**Trade-offs against §6**: psxrs costs copies that drift, a second toolchain bundle in a release, its own docs and
CI, and one later launcher wave. It gains:
- zero impact on nxrs;
- throwaway experiments;
- a free licence choice;
- a repo sized to what has been proven so far.

## 7. Waves (for the nxrs-internal option; superseded by §2.10 P1-P4 and §6.2 X0-X10, see §0)

Each wave proves one thing, has a wave doc before code (docs/31), seconds-fast unit tests in its crates, and evidence
under `build/PS4/`. Sizes are in waves of the repo's usual size.

| Wave | Proves | Size | Verified by |
|---|---|---|---|
| **PS4-W0 Probes** | The PS4 layout can be reserved at fixed addresses in a Windows process before the GPU driver loads. A `sysv64` import and a `sysv64` callback round-trip. An `fs:`-load trampoline reads a TCB through a TLS slot on a synthetic x86-64 ELF | 0.5-1 | a one-file probe reporting what was already mapped; unit tests on the synthetic ELF |
| **PS4-W1 Input and discovery, offline** | A real title's folder opens: SELF → ELF, PRXs, param.sfo, imports resolved to names, functions found, and the patch-site census by class (fs, SSE4a, syscall, short sites) | 1 | `nxrs-build ps4-info <folder>`. Counts compared with PS4Recomp's analyzer on the same dump, if the owner allows running it (Q6). Launcher imports the folder with its icon0 card (launcher `cargo test`) |
| **PS4-W2 Rewrite and headless boot** | The patched image maps and runs: module initialisers, libc start, `main` reached, with an NID/UNIMPL trace | 1-2 | a developer runner (like `boot3ds_os`, `nxos-boot32`) headless on the title; the trace's UNIMPL list named |
| **PS4-W3 Kernel and libc core** | Threads, sync, equeues, memory (direct, flexible, pools), time, VFS, sysmodule, system and user service: the title reaches `sceVideoOutOpen` and its first `SubmitAndFlip` headless | 2-3 | the headless trace; unit tests per kernel object |
| **PS4-W4 GPU A: PM4 and the first frame** | DCB/CCB executor, register state, clears, copies, EOP fences, VideoOut flips presented through Vulkan in the front end's window; the full `nxrs-build build` path (`frontps4`) | 1-2 | `play.py <title>`: the first frame (a clear or a splash) in a sheet; the anomaly table counts unknown packets |
| **PS4-W5 GPU B: GCN shaders and textures** | GCN → SPIR-V for the VS/PS the title's menus use (SOP/VOP, exports, buffer and image fetch, fetch shaders, user data), texture formats and GCN detiling | 1-2 linking shadPS4's C++; 3-4 porting it to Rust against it as oracle; 3-5 our own (§5.2, Q2) [I] | the title's logos and menu drawn correctly (sheets read). `spirv-val` clean on every translated shader; a per-opcode golden test |
| **PS4-W6 Audio, pad, movies, saves** | AudioOut and Ajm (ATRAC9) audible, the DualSense/DS4 pad driving the menu (touchpad, motion), the intro movies (H.264), save data written and read | 1-2 | `play.py` scenario through the menu with sound measured; a save round-trip |
| **PS4-W7 Gameplay** | Compute, more ISA, the GNM coverage the title needs: **first controllable gameplay at the title's FPS goal** (the repo's bar, `docs/34`) | 2-4 | `play.py`, route checks, report.md anomalies |
| **PS4-W8+ Fixes, second title, patches** | whatever the sheets show; a second title; shadPS4-format patch XML | 2-4 | as above |

**Total: 8 named waves to first gameplay (W0-W7), about 14-24 waves with the fix waves (about 12-21 if shadPS4's
shader recompiler is taken).** The 3DS took W0-W8 and
the A32 plan estimated 9-15. PS4 is larger mainly because of W5 and the HLE breadth. PS4Recomp needed about 10
weeks with one main author and three contributors to reach four Playable titles. They had the shader recompiler for
free and had to write an x86→ARM64 lifter; we have the opposite trade. Dependencies: W0 → W1 → W2 → W3 → W4 → W5 →
W6/W7 (W6 can run beside W5 once W4 has landed, on another title or headless). Lanes: CPU and OS (W1-W3) and GPU
(W4-W5) can overlap once W2 runs code.

## 8. Risks

1. **The GCN translator** (W5). This is the schedule risk if we write our own. Mitigations: public AMD ISA docs,
   permissive register and tiling sources (Mesa, addrlib, MIT [I]), and a per-opcode golden test lane. Taking
   shadPS4's recompiler removes most of the risk and brings §2.8's obligations (Q2).
2. **The address-space reservation** on Windows at PS4 addresses (W0). If an eboot cannot sit at its PS4 base,
   relocation offline covers code that is relocatable. A non-PIE eboot with absolute addresses could not move [I].
3. **Short patch sites** without a run-time patcher (§5.1). The W1 census sizes this before W2 commits to a design.
4. **SysV/Win64 mistakes** are silent corruption: shadow space, the XMM6-15 callee-saved difference, varargs. Every
   import binds through one generated thunk shape, under unit tests [I].
5. **Host code on guest stacks.** HLE functions run on the guest thread's stack; Windows' `__chkstk` and stack-limit
   fields in the TEB must agree with it. Use the host thread's own stack as the guest stack [I].
6. **HLE breadth.** Each new title brings new libraries (#70: 109 unresolved imports). PS4Recomp's per-library
   folders show the order work tends to arrive in.
7. **Data size.** PS4 games are 30-60 GB. Copying `/app0` into `<name>_data` follows the current rule
   (`LAUNCHER_CONTRACT.md:66-68`) but doubles disk use (Q4).
8. **CI and `target/` growth** (§6). Keep PS4 crates out of `default-members`.

## 9. Open questions and what we need from the owner

- **Q1. Native code in place (R2): acceptable as "recompiled"?** The game's own x86-64 runs, rewritten and linked
  ahead of time, with no JIT or interpreter. R1 (lifting to C) is the alternative, slower and much longer.
- **Q2. Take shadPS4's GPL-2 shader recompiler (and possibly HLE code), or write our own?** Taking it saves most
  of W5. It also means the PS4 engine library and PS4 game DLLs ship with their source under GPL-2 (§2.8). That
  holds wherever the code lives. Needed before W5.
  - **For taking it:** it is the most mature GCN → SPIR-V translator there is (it runs shadPS4's library), and it
    already emits Vulkan SPIR-V.
  - **Against, technical:** it is about 53k lines of C++ with Boost, fmt and sirit to build on MSVC and
    llvm-mingw. Its asserts must be caught at the C boundary (PS4Recomp turns them into exceptions). It fixes
    gpups4's binding model to shadPS4's (flattened user data, push data), which is a sensible model to follow.
  - **Which copy:** upstream shadPS4 (Vulkan-native, maintained) or PS4Recomp's extract (standalone and with a C API
    already, but pinned at `32021e4` and carrying Metal workarounds such as the 1 MiB SRT buffer). Upstream's SRT
    walker is an Xbyak JIT of *host* code. It is not guest code, but PS4Recomp's bytecode replacement avoids it.
  - **Against, licence:** the PS4 engine library (`nxfrontps4.lib`, which carries `front`, `os` and `config`) and
    the PS4 game DLLs would be distributed with their source under GPL-2. The Switch and 3DS binaries are
    unaffected.
  - **No technical blocker** [I].
- **Q3. Dumps.** Legally obtained **decrypted** dumps of the owner's own discs or purchases: the game folder
  (`eboot.bin` decrypted or fake-signed, `sce_module/*.prx`, `sce_sys/`, assets). No keys and no PKG decryption in
  the first waves. Are fPKG extraction or update and DLC folders wanted later? **Firmware modules are not needed**
  if libc and libkernel are HLE, as PS4Recomp does. Do not supply them unless a later wave asks.
- **The owner's dumps (2026-11-29, headers read only, nothing extracted or run)** [V]:
  - **PS5: `E:\Games\PS5\Grand Theft Auto VI PPSA38500 v01.002.001`**, an extracted folder.
    - `source\eboot.bin` is a plain ELF (`7F 45 4C 46`), so already decrypted. `source\sce_module\` holds
      `libc.prx` and `libSceNpCppWebApi.prx`.
    - `app0\` holds the assets (`*.rpf`). `sce_sys\param.json` is present.
    - The layout is a dump tool's (`app0` + `source` + `sce_sys`), so the loader must map `/app0` and find the
      executable in `source\`.
    - **Usable for X2 today.** It is the same title rps5e is working on: its issue #8 is PPSA38500, and its latest
      commit is "Grand Theft Auto VI reaches its world". That makes rps5e a direct reference. It is a very heavy
      first title for gameplay, but fine for the offline slices.
  - **PS5: `…v01.002.001.pkg`** (216.5 GB), magic `7F 46 49 48` ("\x7FFIH"): a PS5 fake package (rps5e reads this
    kind, `R/crates/ps5pkg/src/lib.rs:19-22`). It is not needed while the extracted folder exists.
  - **PS4: `P:\Games\PS4\DUMPS\Senran Kagura Estival Versus [CUSA03235].pkg`** (11.9 GB), magic `7F 43 4E 54`
    ("\x7FCNT"), content ID `UP1023-CUSA03235_00-0000000000000000`.
    - The all-zero label suggests a fake package (fPKG) [I]. Confirming needs reading its PFS key digest.
    - It is a package, not a folder. A PS4 start therefore needs one more slice before X2: read the fPKG's PFS
      (fake-key only, as rps5e and shadPS4 do; nothing retail), or have the owner extract it into a folder first.
- **Q4. Data**: copy the game's `/app0` into the build's data folder (the current rule) or read it in place (PS4
  folders are tens of GB)?
- **Q5. The first title.** Ideally one PS4Recomp lists as Playable (Yakuza 0, Driveclub, Gravity Rush Remastered,
  Uncharted), so its analyzer and issues give reference numbers, and one the owner owns. Which does the owner have?
- **Q6.** May a later wave build and run PS4Recomp's Go analyzer (`ps4-recomp analyze`; pure Go, does not run the
  game) on the owner's dump to cross-check W1's counts? This study did not run it.
- **Q7.** Web stays disabled for PS4 titles, shown in the Play/Build chooser with its reason. Is that agreed?
- **Q9. Answered (owner, 2026-11-29): a clean implementation**, with rps5e, PS4Recomp and shadPS4 as references.
  "Start with PS5" held only for the fork, where PS5 would have come working. In a clean implementation neither
  console comes for free. **Still open: which console first?** The CPU, runtime, kernel and libc layers are shared
  either way. Only the GPU, shader and console-specific libraries differ.

  | | PS5 first | PS4 first |
  |---|---|---|
  | Reference | rps5e: Rust, runs on Windows, every layer present, AAA titles playable | PS4Recomp (Go/C/ObjC, macOS) and shadPS4 (C++), many titles playable |
  | GPU / shaders | AGC on PM4, RDNA2 (wave32 and wave64, more instructions) | GNM on PM4, GCN gfx7 (wave64), simpler |
  | Load | heavier titles (GTA V about 37 fps on rps5e) | lighter titles |
  | Dumps | harder to make (a PS5 on exploitable firmware) | easier |

  The owner's dumps decide it in practice: which console's decrypted titles does the owner have?

  **Why PS4 is easier, and how much of PS5 it covers** [I, from the references' scope]:
  - **Easier, for the GPU mainly.** The PS4's GCN gfx7 runs 64-wide waves only. It has no 32-wide mode, no
    primitive or mesh shaders, no ray tracing, and fewer formats and less compression. Its games fit 8 GB instead
    of 16 and are lighter. Its CPU (Jaguar) has fewer extensions to check. It has two working references
    (PS4Recomp, shadPS4) with many playable titles.
  - **Carries to PS5**:
    - the CPU and runtime approach (the same: native x86-64, the TLS trampolines, the red zone, import stubs);
    - the loader and PRX linking (rps5e's loader takes both SELF formats);
    - most of libkernel and libc, because the PS5 OS grew out of the PS4's and shares the NID scheme;
    - the PM4 command-processor framework (both are AMD PM4);
    - the Vulkan backend and present;
    - the pad, audio and save plumbing.
  - **Does not carry**: libSceAgc in place of GNM; the RDNA2 shader decoder (wave32, new encodings, NGG and mesh
    shaders, ray tracing); the gfx10 register maps; DCC compression; PS5-only libraries (AMPR I/O, Kraken
    decompression; `R/crates/ps5hle/src/ampr`); `param.json`; PS5 packages.
  - **Scale**: in rps5e the GPU and shader crates are 293k of its 523k lines (56%; wc). That is the half a PS4 start
    covers least. It would carry a lot more if psxrs's shader IR, passes, SPIR-V backend and Vulkan layer take
    per-generation front ends (decoder and register tables) from day one.
- **Q12 (§5.3).** Accept "one pipeline, two outputs":
  - an x86-64 → C lifter is the backend for PS4 (native and web) and PS5 web;
  - run in place is a native fast path where measured necessary;
  - the final call is made by L0's rule (lifted native within 2x of in place on the hot set).

  If accepted, Q7 changes from "Web disabled" to "Web for PS4, per-title gates for fibers, GS/tessellation and
  PS5 memory".
- **Q10.** AnyPS5 (§2.11) already relinks PS5 titles, and increasingly PS4 ones, into native Windows programs.
  psxrs is a clean reimplementation: is the reason our own stack (Rust, the nxrs front end, the launcher, our
  licence), and should psxrs follow AnyPS5's relink-to-PE model (recommended) rather than a loader at run time?
- **Q11.** Reading PS4 fake packages needs two public RSA-2048 keys: PkgDerivedKey3 (DK3) and FakeKeyset
  (EKPFS) (§2.12; `Q/src/core/crypto/keys.h`; a third, DebugRif, is not used for packages). They are fake-package constants, not console or retail keys, and rps5e and
  shadPS4 embed them. **Answered (owner, 2026-11-29): psxrs ports the two keys as constants in its source, as
  shadPS4 does.** No key file is shipped or read, and nothing is decrypted ahead of time to be stored.
  - **Where**: the PS4 package module (`pkg4`, §2.10).
  - **What**: the RSA-2048 components as `const` byte arrays: modulus, public and private exponent, primes,
    CRT exponents, coefficient. DebugRif is left out because it is unused.
  - **Decryption**: run when a package is opened.
  - **Licence fact**: the values are numbers, but `keys.h` as a file is GPL-2.0-or-later shadPS4 code. Writing
    the constants in our own Rust layout, rather than copying the file, follows the clean-implementation rule.
- **Q8.** Naming: the crates as `*ps4` inside nxrs, and "PS4" in the launcher's words?

## 10. What was verified and what was inferred

**Verified (read this session)**: everything marked [V]. That covers PS4Recomp's input, lifter, dispatch, TLS,
syscall, memory, threads, HLE census, GNM path, shader-recompiler origin and changes, audio, pad, VFS and saves; its
README status table, issues #2, #50, #51, #58, #67 and #70, its licence and the commit history of the C → asm switch;
shadPS4's licence and its Windows `fs:` and SSE4a patching (`cpu_patches.cpp`); and our crates, contracts, 3DS and
A32 documents with the cites given; and rps5e's README, build notes, roadmap, crate sizes, CPU layer
(`exec`, `tls_patch`, `tls_win`, `code_patch`, `x64emu`, `redzone`, `isa_scan`), SELF magics, the AGC/PM4 module and
the shader crate's ISA scope (§2.9). rps5e was not built or run. (wxrs was read early in the study, before the owner's correction; nothing in this
document rests on it.)

**Inferred (not run, not read)**: everything marked [I]. That covers R2's feasibility on Windows (address
reservation, short-site handling, sysv64 bridging, exceptions, stack), the wave sizes, the repo-size and build-time
estimates, the licences of Mesa, addrlib and minimp3, the encrypted-SELF behaviour, and the claim that PS4 title
code rarely issues raw syscalls beyond #67's census. No build of ours and no build or run of PS4Recomp was done.

## 11. Gaps: what this study has not covered or settled (2026-11-29)

**The plan itself**
- **This document lives in nxrs, but psxrs is a separate project.** psxrs needs its own plan doc, AGENTS.md,
  architecture and style guide, and delegation protocol (adapted from nxrs's `docs/31`), plus a ledger. §0 and
  §6.2 are the seed. Sections 6.1, 7 and parts of 3.2, 5.1 and 8 describe the superseded nxrs-internal option.
- **psxrs's own licence** is undecided. It matters for what it may later take as code (Q10).
- **The repo, toolchain and CI are unspecified**: MSVC or gnullvm (nxrs ships both; rps5e and AnyPS5 use MinGW on
  Windows), Rust edition, Windows-only CI or Linux as well.
- **The relink model needs its own slice.** AnyPS5 writes a PE whose imports the OS loader binds by NID to one
  DLL per library. psxrs must choose between one DLL per Sce library (AnyPS5) and one engine library (nxrs's
  `nxfront.lib` shape). That is not decided.

**CPU and runtime**
- **The full list of AMD-only instructions to lower is not compiled.** It goes beyond SSE4a: MONITORX/MWAITX,
  CLZERO, RDPRU, and the PS5's Zen 2 extensions. The lists in AnyPS5's `--to-intel` (`A/docs/user/USAGE.md:190`)
  and rps5e's `x64emu` are the references. This machine's Core Ultra 9 285K is the host to check against.
- **Code a title generates at run time** cannot be lowered at build time (AnyPS5 says so). A run-time fallback,
  rps5e's SIGILL emulation, is still needed for the rare case.
- **C++ exceptions and unwinding** through guest frames on Windows: AnyPS5 reads exception tables, and
  PS4Recomp's Silksong was blocked on this. Not studied.
- **Memory**: the PS5 has 16 GB, and Windows charges committed memory up front (rps5e's 13.5 GiB pagefile-backed
  section). The PS4 and PS5 address layouts on Windows are unprobed.

**Formats and data**
- ~~The PS4 fake-package PFS decryption (P4) has no format study yet.~~ **Closed by §2.12** (shadPS4Plus: the
  whole key and decryption chain). The keys are ported as source constants (Q11, answered).
- **PS4 and PS5 updates (patches) and DLC.** Narrowed by §2.12: PS4 classification (PATCH flags → update,
  `CATEGORY ac` → DLC by entitlement label) and the output layout are known. Still open: delta patches, how an
  update overlays the base at run time, and PS5 updates and DLC (pkg-to-anyps5 supports neither). The launcher's
  Updates and DLC windows show their empty state until then.
- **Game-file compression on PS5** (Kraken inside the game's own files, AMPR/APR I/O command buffers) is separate
  from package Kraken. AnyPS5's `libkernel/Apr` is the reference.
- **Saves, trophies, user and online**: save-data layout per console, trophies (PS5 `trophy2/` is in the owner's
  folder), user service, and PSN (none; shadNet exists for PS4). Not discussed.

**Graphics and media**
- **NVIDIA-only hardware.** Both references ask for Vulkan features (rps5e: Vulkan 1.3 +
  `VK_KHR_fragment_shader_barycentric`). The RTX 5090 has them [I]. AnyPS5 notes NVIDIA's Windows driver reads
  host-imported memory slowly and copies instead (`ARCHITECTURE.md:166`). The shader hardware oracle needs an AMD
  GPU this machine lacks.
- **Movies and audio formats**: AvPlayer H.264/HEVC (nxrs `os::media` has H.264; HEVC is not checked), Bink (PS5
  titles, an MPL/commercial question), ATRAC9 (LibAtrac9, MIT), Opus and Vorbis.
- **PS4 Pro / PS5 performance modes** (Neo mode, `sceKernelIsNeoMode`) and which mode psxrs reports. Not decided.

**C lift and web (added with §5.3)**
- **No x86 → C performance number exists yet**, ours or published. L0 is the measurement. Every C-lift speed
  claim in this document is [I] until then.
- **x86 dispatch**: instructions are not 4-byte aligned, so nxrs's one-`u32`-slot-per-4-bytes table does not
  carry over as is. Choose a per-byte slot table or a hash of function starts (XenonRecomp's perfect hash).
- **Fibers on the web** (libSceFiber) wait for wasm stack switching. No study of Chrome's current stack-switching
  support was made.
- **GS/HS/ES/LS stages and wave64 on WebGPU**: lowerings are needed. AnyPS5's mesh and 32-lane paths are the
  reference.
- **PS5 on the web** is capped by the 16 GiB memory64 maximum. Per-title memory budgets were not measured.
- **The HLE argument interface** (one `Args` reader serving the lifted `Cpu` and run in place) is designed in
  outline only.

**Product**
- **Launcher integration details**:
  - title IDs that are `CUSA…`/`PPSA…`, not 16 hex digits;
  - cards from `icon0.png`;
  - saves kept on Remove;
  - Web shown as disabled (reopened by §5.3: Web for PS4 if Q12 is accepted);
  - how `psxrs-build` is found (a second engine path).

  These are sketched in §6.2 X10, not specified.
- **The harness**: a `play.py` port with PS button names (Cross, Circle, Options, touchpad) and route checks.
- **Disk space**: the GTA VI folder is about 541 GB, and a full extraction needs the unpacked size free (§2.10).
  Reading in place avoids copies.
- **Machine rules carried over from nxrs**: GPU 1 for test runs, one heavy run at a time, kill by PID, no
  throwaway builds of games. They are not yet written for psxrs.

## 12. Concrete plan: psxrs project structure and the files of the first slices (2026-11-29)

Until this section the plan named crates and slices but no files (owner: "is this a concrete plan?"). This section
gives the repository layout, the rules taken from nxrs's architecture and style guide, and the file list of P1 and
P2. Later slices get their file lists in their own wave docs, as nxrs's do (docs/31 §3.4).

### 12.1 Rules taken from nxrs (`docs/ARCHITECTURE-AND-STYLE-GUIDE.md`)

nxrs applies its strict code rules only to the launcher, because the engine predates them (§2, lines 39-56).
psxrs is new code, so **every psxrs crate follows them from the first commit**:

| nxrs rule (ARCH guide §2) | In psxrs |
|---|---|
| 200 lines per source file, 250 per test file, counted wrapped at 100 columns | every crate. A check test (`crates/build/tests/style.rs`) fails over the limit. Long data tables (opcode tables, the keys) are split by concern; still over the limit, they go in a file listed in `docs/01`'s exemptions table, with its reason (owner to confirm the exemption mechanism) |
| `rustfmt` max_width 100; `cargo clippy --all-targets -- -D warnings` | workspace `rustfmt.toml` and CI |
| no `unwrap`/`expect`/`panic!`/`todo!` in production; tests may (`clippy.toml` allow-*-in-tests) | workspace `clippy.toml` the same; `[workspace.lints.clippy]` `unwrap_used`, `expect_used`, `panic`, `todo` = deny |
| `unsafe` only in `services/platform`, each block with a `// SAFETY:` line | per crate, `unsafe` lives only in that crate's `platform/` module (Win32, memory, the CPU bridge), each block with `// SAFETY:`. `undocumented_unsafe_blocks` = deny |
| no `utils`/`helpers`/`misc`/`common` modules; snake_case file names | the same |
| words and sizes in `constants/` | every crate has `constants/` (magic numbers, offsets, sizes, limits, user-facing sentences) |
| no fake features, no stubs | an unimplemented PS function fails by name (as AnyPS5's `NotImplemented`, §2.11); nothing returns a made-up success |
| no per-file copyright, SPDX or "ported from" headers; credits in README + `LICENSES/` | the same, plus `PROVENANCE.tsv` for files ported from nxrs (path, nxrs path, nxrs commit) |
| a failure the user sees says why | errors name the file, offset and field (as pkg-to-anyps5's do, §2.10) |
| layers `constants` → `model` (pure) → `services` (I/O) → `flows` → `ui` → `cli` | the same order inside each crate that has those concerns: formats are pure functions on byte slices (`model`/`formats`), file and OS access are `services`, commands are `flows` |
| editing: Edit/Write one file at a time; no scripts that write files; `cargo fmt` the only bulk rewrite (AGENTS.md) | the same, in psxrs's AGENTS.md |
| tests seconds-fast; heavy runs opt-in | synthetic byte fixtures built in test code; real-game checks opt-in through an environment variable naming the dump (`PSXRS_DUMP_PS4`, `PSXRS_DUMP_PS5`) |

Dependency direction (one-way, as in nxrs's launcher layers): `build` → `package`, `front`; `front` → `config`;
`package` → std plus `serde_json` (param.json) and later `aes`/`rsa`/`sha2`/`hmac`/`flate2` (P4); nothing depends
on `build`. Later: `runtime` → `loader` → `package`; `os` → `runtime`; `gpu` → `os`, `shader`.

### 12.2 Repository layout (created in P1)

```text
D:\Projects\psxrs\
  Cargo.toml                 workspace: members, edition 2024, [workspace.lints], [profile.release] debug = 1
  rustfmt.toml               max_width = 100
  clippy.toml                allow-unwrap/expect/panic-in-tests
  AGENTS.md                  the short rules (12.1), commands, machine rules (GPU 1, kill by PID, one heavy run)
  README.md                  what psxrs is, build, use, Credits table
  LICENSE                    the owner's choice (§11)
  LICENSES/                  third-party notices (none in P1)
  PROVENANCE.tsv             files ported from nxrs: psxrs path, nxrs path, nxrs commit
  .github/workflows/ci.yml   fmt --check, clippy -D warnings, test (Windows; Linux later)
  docs/
    01-ARCHITECTURE-AND-STYLE-GUIDE.md   12.1 in full, the crate table, exemptions table
    02-PLAN.md                           §0, §2.10-2.12 package design, §6.2 steps, this section, from this study
    03-LAUNCHER-CONTRACT.md              psxrs-build's verbs and lines (contract v2 shape), written at X10
    04-DELEGATION-PROTOCOL.md            nxrs docs/31 adapted
    05-LEDGER.md                         slices and their state
    waves/                               one doc per slice (P1.md, P2.md, …)
  crates/
    package/                 psxrs-package (lib): consoles' containers and metadata → Game
    front/                   psxrs-front (lib): window, log, ini (ported from nxrs front, split, decoupled)
    config/                  psxrs-config (lib): the per-game ini
    build/                   psxrs-build (bin + lib): the CLI, later compile/link
```

### 12.3 P1 file list (open a game of either console and show it)

**crates/package** (no I/O outside `services/`):

| File | Holds | Lines (target) |
|---|---|---|
| `Cargo.toml` | name `psxrs-package`, deps `serde_json` | — |
| `src/lib.rs` | module list, `pub use` of `probe`, `Game`, `Console`, `Error` | <30 |
| `src/constants/mod.rs` | re-exports | <20 |
| `src/constants/magic.rs` | `\x7FCNT`, `\x7FFIH`, SELF magics `4F153D1D`/`5414F5EE`, ELF, PSF `\0PSF` | <40 |
| `src/constants/cnt_ids.rs` | entry ids (0x200 names, 0x1000 param.sfo, 0x1200 icon0.png, 0x2000 param.json, …) and well-known names (`K/src/fih.rs` table) | <80 |
| `src/constants/limits.rs` | entry-count and size limits checked before allocating | <30 |
| `src/model/mod.rs` | re-exports | <20 |
| `src/model/game.rs` | `Game { console, title_id, title, version, content_id, icon_png, source, layout }`, `Console { Ps4, Ps5 }`, `SourceKind { Pkg4, Pkg5, Folder }` | <80 |
| `src/model/error.rs` | `Error` with the file, offset and field; `Display` says why | <80 |
| `src/formats/mod.rs` | re-exports | <20 |
| `src/formats/bytes.rs` | checked big- and little-endian reads on slices | <60 |
| `src/formats/cnt.rs` | CNT header and entry table → entries, names, plaintext flag (shared by PS4 `.pkg` and PS5's embedded CNT) | <180 |
| `src/formats/fih.rs` | FIH header: retail byte 0x05, CNT offset 0x58, PFS fields (for P2) | <80 |
| `src/formats/sfo.rs` | `param.sfo` (PSF) → TITLE, TITLE_ID, APP_VER, CATEGORY, CONTENT_ID | <150 |
| `src/formats/param_json.rs` | `param.json` → titleId, localized title, contentVersion, contentId | <120 |
| `src/formats/folder.rs` | folder layout rules: plain `/app0` tree, or the dump tool's `app0` + `source` + `sce_sys` (§2.10), found by files present | <120 |
| `src/services/mod.rs` | re-exports | <20 |
| `src/services/source.rs` | positional reads from a file (`read_exact_at`), length | <80 |
| `src/services/probe.rs` | `probe(path) -> Result<Game>`: sniff magic or folder, dispatch to formats, read only the bytes needed | <150 |
| `tests/cnt_tests.rs`, `tests/sfo_tests.rs`, `tests/param_json_tests.rs`, `tests/folder_tests.rs`, `tests/probe_tests.rs` | synthetic byte fixtures built in code; refusals (retail byte, bad magic, truncated table, unsafe name) | <250 each |
| `tests/real_dumps.rs` | opt-in: `PSXRS_DUMP_PS4`/`PSXRS_DUMP_PS5` paths → expected title ids `CUSA03235`, `PPSA38500` | <100 |

**crates/front** (**written new for psxrs**; owner, 2026-11-29):
- **Why new**: nxrs's `src/front/src/window.rs` (819 lines, 35 `nxos` calls) and `lib.rs` (667 lines, 39
  `nxos`/`nxgfx`/`nxrt` calls) are tied to the Switch OS layer. The 3DS shares them only because it links that
  layer inside nxrs (`src/front3ds/Cargo.toml`, `src/front3ds/src/lib.rs:59-65`), which psxrs does not have.
- **How**: nxrs's window is the reference for behaviour, not code to carve down. Kept: the Win32 window and
  message loop, DPI handling, title and icon, F11/Alt+Enter fullscreen, Escape/close, the log file.
- **Not in P1**: input (X8), the control pipe, metrics, capture, help.
- **The boundary**: the front calls only a `FrontHost` trait (focus, keys, quit), so it never names a console.

| File | Holds | Lines |
|---|---|---|
| `src/lib.rs` | `run(Game, host)`, module list | <60 |
| `src/constants/{mod,window}.rs` | class name, default size, title format | <60 |
| `src/model/host.rs` | `FrontHost` trait | <40 |
| `src/services/platform/window.rs` | `RegisterClassW`/`CreateWindowExW`, DPI, the only `unsafe` (SAFETY lines) | <200 |
| `src/services/platform/message_loop.rs` | the loop and window procedure, key and size messages to `FrontHost` | <200 |
| `src/services/platform/fullscreen.rs` | F11/Alt+Enter, monitor rect | <150 |
| `src/services/icon.rs` | PNG (`png` crate) → the window icon and a centred picture (GDI blit for P1; Vulkan present arrives at X6) | <150 |
| `src/services/log.rs` | `run.log` beside the game's data folder | <100 |
| `tests/front_tests.rs` | title formatting, host calls (no window in default tests); opt-in window test | <250 |

**crates/config**:
- `src/lib.rs`, `src/ini.rs`: the ini reader and writer. nxrs's `src/config` is 943 lines (wc) and carries
  Switch settings, so psxrs rewrites it small (<200 lines a file) rather than porting it.
- `tests/ini_tests.rs`.
- In P1 it holds only the window size and fullscreen flag.

**crates/build** (`psxrs-build`):

| File | Holds | Lines |
|---|---|---|
| `src/main.rs` | attach console, run `cli` | <20 |
| `src/cli/mod.rs` | verbs: `info <source>` (prints console, id, title, version, content id), `show <source>` (opens the front window with the icon), `contract` | <150 |
| `src/cli/out.rs` | the line formats and exit codes (0 ok, 1 failed, 2 bad arguments), as nxrs's contract | <100 |
| `src/constants/words.rs` | every printed sentence | <80 |
| `tests/cli_tests.rs` | runs the binary on synthetic packages and folders | <250 |
| `tests/style.rs` | the 200/250-line check over the workspace and the exemption list | <120 |

**Docs written in P1**:
- `AGENTS.md`, `docs/01`, `docs/02` (from this study), `docs/04`, `docs/05`, `docs/waves/P1.md`.
- `PROVENANCE.tsv`, empty in P1: front and config are written new. It gains rows when nxrs files are ported
  (the pad layer at X8, the toolchain code at X4).

**P1 done when**:
- `psxrs-build info` prints the right console, id, title and version for the owner's three inputs (§2.10).
- `psxrs-build show` opens the window with each icon (PrintWindow captures).
- `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` and `tests/style.rs` are green.

### 12.4 P2 file list (PS5 package contents, checked against the extracted folder)

Added to `crates/package`. Each is a pure format module plus its test file, with the folder oracle of §2.10:

| File | Holds | Reference |
|---|---|---|
| `src/formats/pfs/mod.rs`, `superblock.rs`, `inode.rs`, `dirent.rs`, `blocks.rs` | the outer PFS: superblock, the four inode layouts, direct and indirect blocks, dirents (split so each <200) | `K/src/pfs.rs` |
| `src/formats/naps.rs`, `src/formats/naps_cblock.rs` | header and counts, file-offset table, the two CblockInfo placements | `K/src/naps.rs` |
| `src/formats/inner/mod.rs`, `blocks.rs`, `tree.rs` | inner image: block walk, tail superblock search, flat inodes, directory tree | `K/src/inner.rs` |
| `src/formats/kraken/mod.rs`, `lz.rs`, `huffman.rs`, `bits.rs` | Kraken: memcpy and Huffman entropy (tANS, RLE and recursive in P3) | `K/src/kraken.rs`, rps5e `ps5pkg/src/kraken.rs` |
| `src/formats/selfelf.rs` | SELF → ELF unwrap, both magics, encrypted/compressed refused | `K/src/selfelf.rs` |
| `src/services/package_tree.rs` | open a package, list files, read a file range (no extraction) | — |
| `crates/build/src/cli/list.rs` | `psxrs-build info --list <source>` | — |
| tests | per module, synthetic; `tests/real_dumps.rs` gains the GTA VI list and the `source\eboot.bin` SHA-256 comparison | — |

P3 (the rest of Kraken, parallel decode, read in place) and P4 (`src/formats/pkg4/{keys,dk3,ekpfs,xts,pfsc}.rs`,
keys as constants, §2.12) get their file lists in their wave docs.

### 12.5 Decisions settled here (owner, 2026-11-29: "go with your suggestions")

- **Licence: MIT**, as nxrs.
  - Bundled libraries' notices go in `LICENSES/`.
  - The two fake-package keys (§2.12) are written as our own Rust constants. A legal check before the first
    public release is suggested, because they were published inside GPL code.
- **Long data tables**:
  - Opcode and other large tables are **data files** (`.tsv` or `.bin`), read with `include_bytes!` or parsed
    in `build.rs`. They are not Rust source, so the 200-line rule does not apply, and they stay easy to check
    against AMD's documents.
  - Small constant sets, such as **the keys, are split one per file**, each under 200 lines.
  - No exemption list is needed.
- **`show`** stays a **developer verb** of `psxrs-build`, for checking a source and its icon. It is not part of
  the launcher contract. Once games build into their own exe (X4-X6), Play runs that exe, as in nxrs.
- **Front**: a **new window module** for psxrs, with nxrs's as the behavioural reference (12.3).

The repository is still not created by this study.

The repository is not created by this study.
