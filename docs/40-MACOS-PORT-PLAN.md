# 40 - macOS port plan (Apple Silicon native; psxrs as the reference)

**Status: plan, updated 2026-12-09 after the launcher port.** The study was read-only; the launcher L-M0…L-M3 were
then implemented, built, tested and smoke-run on an Apple Silicon Mac (see §0.1 and `docs/41-MACOS-LEDGER.md`).
No engine source was changed, built or run, and no game was run. What I did: read the `psxrs` `macos` branch (HEAD
`bf307c91`, clean, 174 commits ahead of `origin/main`'s `2153924d`), read its `docs/13-MACOS-PORT-PLAN.md`,
`docs/14-MACOS-LEDGER.md` and `docs/15-MACOS-HANDOFF.md`, and audited this repo's host-OS coupling (`src/runtime`,
`src/graphics`, `src/os`, `src/front`, `src/cli`, `src/launcher`, manifests, CI). Line cites are into this repo
unless prefixed `P/` (psxrs).

Terminology: **arm64** = Apple Silicon = Rust `aarch64` = the Switch guest ISA. **x86_64** = Intel Mac = the
other host ISA nxrs already targets on Linux.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11).** This plan is history; the engine status is
> `docs/43` (P2-M rows) and the open work is `docs/46` (F1–F21). The status line above is stale: the engine was
> ported after it (E-M1/2/3/4/5/7/12/13 are in code). Notes in place below mark the claims the code contradicts.
> (`2153924d` above is psxrs's `origin/main` and is right here; nxrs's own base is `d0849db`.)

## 0. Where the decisions stand (read this first; updated 2026-12-09)

Several are recommendations for the owner to confirm, not settled facts. The row marked **probe** must be measured
before code is written against it.

| Question | Now | Notes |
|---|---|---|
| Host architecture | **arm64 native is the primary target; x86_64 builds but is best-effort/untested** | nxrs already has both host code paths (Linux x86-64 and aarch64); arm64 is where the reference works and where Apple ships |
| Minimum macOS | **14.4** (align with psxrs D-M5) — to confirm | Only affects the linker `-target`/`MACOSX_DEPLOYMENT_TARGET` and the CI runner image; 13.x may work |
| Vulkan driver | **Probe first (§5.3). Preferred: KosmicKrisp (conformant Vulkan-on-Metal); fallback: MoltenVK. Bundle libvulkan loader + the chosen ICD.** | This is the *opposite* of psxrs's default (P/docs/13 D-M6), because nxrs **requires** extensions MoltenVK may not expose (`device.rs:368-377`). *docs/46: MoltenVK was measured and runs (43 R1); `vertex_input_dynamic_state` is optional (`device.rs:439`) and eds3's blend trio has a fallback (`device.rs:555`); no loader/ICD is bundled yet (`device.rs:214-237` searches the system and Homebrew — F19).* |
| JIT / W^X / `allow-jit` entitlement | **Not needed** | nxrs is a static recompiler; no runtime `PROT_EXEC` mapping (§3) |
| Code output | **`<name>` loader (no suffix) + `<name>_code.dylib` + `<name>_data`** | Mirror the Linux `.so` lane (§8 E-M12); `MODULE_SUFFIX` must gain a macOS arm (`engine.rs:85-87`). *docs/46: the output is `<name>.app/Contents/MacOS/<name>` + `_code.dylib`, ad-hoc signed (`pipeline.rs:2409-2471`); `MODULE_SUFFIX` is at `engine.rs:95-99`.* |
| Signing | **Ad-hoc for local dev; Developer ID + notarization for release** | The game dylib is loaded from the app's own folder; same-team signing avoids the library-validation entitlement. *docs/46: superseded by 43 C12 — the launcher never loads the game's code library; only the game's own ad-hoc-signed loader `dlopen`s its sibling, so library validation never applies between them.* |
| Pool write-watch | **Phase 1: snapshot / use-sync (already the web + non-Windows/Linux path); Phase 2: mprotect + SIGBUS push model** | `userfaultfd` does not exist on macOS (§8 E-M6) |
| Guest fibers | **Custom arm64 context switch in `global_asm`** (not `ucontext`) | `makecontext`/`swapcontext` are deprecated and fragile on arm64 Darwin (§8 E-M4). *docs/46: the premise was wrong — Linux already used the custom asm `nxrt_ctx_switch` (`fiber.rs:416,522`), no `swapcontext` anywhere; macOS reuses it (`fiber.rs:421`).* |
| Movie/media codecs | **AVFoundation + VideoToolbox (+ AudioToolbox) primary; bundled FFmpeg only if a codec needs it** | Replaces Media Foundation (Windows) / libavcodec (Linux) (§8 E-M10) |
| Launcher window chrome | **Native macOS decorations first** (traffic lights and title bar drawn by AppKit); the shared in-window menu row stays | Revised during the launcher implementation (ledger D-M3): a frameless window with emulated buttons would have to re-implement macOS 27 look, spacing and accessibility for no grammar gain. `title_bar_install.rs` stays Windows-only (§7 L-M2) |

## 0.1 Review findings / errata (2026-12-09)

Sixteen findings from the review of the first draft, plus the launcher notes from implementing L-M0…L-M3 on this
Apple Silicon machine. Each is resolved here and the affected section is corrected; where a finding changes a
decision, the §0 row above is changed too. This section is the record of what the draft got wrong.

| # | Finding (where) | Resolution now recorded |
|---|---|---|
| 1 | **Second write-watch is not a re-arm** (`os/src/wwatch.rs:9-10`): AArch64 Linux has no user-mode single step, so a watched page logs its first write and then stays open. The draft implied per-write parity with the Windows guard-page/VCH model. | macOS inherits the same limitation: the `SIGBUS`/`mprotect` Phase 2 model must either re-protect after every write (page-fault loop) or state the first-write-only behaviour. Do not plan single-step parity. §8 E-M6 corrected. |
| 2 | **No `MAP_FIXED_NOREPLACE` on Darwin.** The draft's "mmap without `MAP_FIXED`" was not a reservation strategy. | Use `mach_vm_allocate`/`mach_vm_map` with `VM_FLAGS_FIXED` only after `mach_vm_region` proves the range is free, or `mmap` with a hint and verify the returned address; never plain `MAP_FIXED` over an existing mapping. §4 memory row and §8 E-M3 corrected. |
| 3 | **`MADV_DONTNEED` is not Linux's decommit on Darwin.** It is advisory and may leave pages resident. | Decommit with `madvise(MADV_FREE_REUSABLE)` (and `MADV_FREE`) or replace the range with a fresh `MAP_ANON` mapping; measure RSS, do not assume zeroing/returning. §4 memory row and §8 E-M3 corrected. |
| 4 | **No `sched_setaffinity` on macOS.** `runtime/src/linux.rs:526-531` pins guest threads; Darwin has no hard CPU affinity call. | `thread_policy_set` with `THREAD_AFFINITY_POLICY` is only a hint and may be ignored. The macOS backend leaves threads unpinned and records the difference; any test that asserts a core must be Linux-only. §4/§8 E-M5 corrected. |
| 5 | **L-M0 could not run first.** `services/platform/mod.rs` gated `linux_process` with `#[cfg(unix)]`, so the launcher failed on macOS before any later phase. | L-M0 now includes the `target_os` split of `linux_process`/`macos_process`; it is no longer a build-only item. **Implemented:** `macos_process.rs` now exists and `cargo build --release` succeeds. §7 corrected. |
| 6 | **`/proc/self/exe` is baked into generated C** (`cli/src/mods.rs:225,256`, the non-Windows `readlink` snippet and its `C_DECLS`). The draft only named the loader stub. | The generated mod-marker code needs an `_NSGetExecutablePath` (or `dladdr`) arm on macOS, and `C_DECLS` needs the matching headers. This is part of E-M12, not a loader-only change. §8.1 corrected. |
| 7 | **Packaging was described in three places** (§9 bundle, `scripts/package_engine.py`, `.github/workflows/release.yml`) with no single owner. | `scripts/package_engine.py --platform macos` is the one producer; §9 and CI only consume its archive. Recorded in §8 E-M14 and §9. |
| 8 | **"Toolchain bits as on Linux" and codec bundling were unspecified.** | The engine bundle ships the same host toolchain as the Linux lane (the LLVM/clang it was built against, or the Apple CLT compiler by explicit choice) and **no FFmpeg by default**; AVFoundation/VideoToolbox cover H.264/HEVC/AAC, and any extra codec becomes its own decision with licence/size numbers. §9 corrected. |
| 9 | **`std::arch` was not audited.** x86-only intrinsics (`_mm_getcsr`, `_mm_setcsr`, `is_x86_feature_detected!`) sit in `runtime/src/{cpu,interp/fp,fiber}.rs` and `cli/src/main.rs`. | Add `cfg(target_arch = "x86_64")` guards (most files already branch to `mrs/msr fpcr` on aarch64); the audit is a gate of E-M1, not an afterthought. §8 E-M1 corrected. |
| 10 | **`src/shaders/src/xlate.rs` only lowers priority on Linux** (`:31-39`): the macOS branch has no `pre_exec`, and the Windows constants are correctly gated but the Unix arm is `target_os="linux"`. | Extend the Unix arm to `target_os="macos"` (or drop the nice on macOS and document it), and keep the `BELOW_NORMAL`/`NO_WINDOW` constants Windows-only. §8 E-M13 corrected. |
| 11 | **APFS is case-insensitive by default.** Output names, `path_text::same_path`, and tests that assume Linux case-sensitive paths can collide (`Kart` vs `kart`). | Use `same_path` everywhere a host path is compared, never raw `==`; document the volume assumption; keep library ids case-sensitive (they are JSON keys) and test a case-only-different pair on the APFS lane. §10 corrected. |
| 12 | **Hardened-runtime library validation was treated as automatically satisfied.** Same-team signing is necessary, not sufficient, and ad-hoc local builds have no Team ID. | Make it a release gate: sign `.app`, engine bundle and game `_code.dylib` with one Developer ID, verify with `codesign --verify --deep --strict` and a launch test; add `com.apple.security.cs.disable-library-validation` only if that launch fails. §9 corrected. |
| 13 | **Scope was open-ended.** `src/oracle`, the 3DS lane and web builds were not excluded. | Out of scope for the macOS port: `src/oracle` is an x86_64 developer tool, the 3DS lane stays Windows, and web/Emscripten stays as-is. The macOS gate is an NSP/XCI title on the engine plus the launcher. §1/§11 corrected. |
| 14 | **Notarization credentials were not planned.** PR CI must not need Apple secrets. | The `macos` CI job only builds/tests/packages unsigned; a separate release job uses `APPLE_ID`/`APPLE_TEAM_ID`/`APPLE_APP_PASSWORD` (or an API key) and fails closed when absent. §10 corrected. |
| 15 | **Docs bookkeeping was missing.** `docs/PORT_PLAN.md`, `docs/INTERFACES.md`, `docs/DECISIONS.md`, `PORT_MAP.tsv`, `docs/env_switches.tsv` had no macOS rows. | Each gains a macOS row/decision when its phase lands; this document is paired with `docs/41-MACOS-LEDGER.md` and `docs/42-MACOS-HANDOFF.md`; `src/launcher/PLAN.md`'s checklist is ticked as launcher items complete. §12 corrected. |
| 16 | **`scripts/play.py` is Windows-shaped**: `taskkill` (`:75`), `\\.\pipe\nxrs_ctl_%d` (`:125`), and the docs say `py`. | Add a platform branch: `kill`/`os.killpg` on macOS/Linux, AF_UNIX socket path beside the engine's, and `python3` in macOS examples. §8 E-M11 corrected. |

**Launcher implementation notes (L-M0…L-M3, this machine).**

- The platform split is done: `services/platform/mod.rs` selects `linux_process` on `target_os="linux"` and the new
  `macos_process.rs` on `target_os="macos"`. The macOS backend uses `proc_listpids` + `proc_pidpath` (libc exposes
  `libproc`; `kinfo_proc` is **not** in libc for Apple), `kill(pid, SIGTERM)` after the path re-check, and
  `CommandExt::process_group(0)` with `kill(-pgid, …)` for build trees.
- `constants/engine.rs` gained the `_code.dylib` arm. The fake engine and the CLI/relink tests now ask the launcher's
  constants for the suffix instead of hard-coding `.dll`/`.so`; this is why two tests that had only ever run on
  Windows needed edits.
- Fonts load from `/System/Library/Fonts`, `.../Supplemental`, `/Library/Fonts` and `~/Library/Fonts` (SF,
  Helvetica, Menlo, Hiragino, Apple Symbols), with egui's bundled faces last.
- Window chrome is **native macOS decorations**; `ui/chrome/caption.rs` exposes `os_draws_caption()` and hides the
  three custom caption buttons, drag handling and edge resize on macOS, while the menu/wordmark row remains. The
  `ui_scaffold` test therefore expects no custom `Close` button on macOS.
- The launcher builds, tests, clippy and a windowed smoke start all pass on this Mac; `nxrs` starts, opens Metal
  (`gpu Metal Apple M5`), writes a startup log and exits on SIGTERM.

## 1. Executive summary

- **nxrs is already a Unix application.** It builds and runs the whole engine on **Linux x86-64 and arm64**
  (`.github/workflows/ci.yml:99-198`), with an AArch64 AAPCS64 host boundary (`runtime/src/asm.rs`), a Linux
  platform layer (`runtime/src/linux.rs`), Linux codegen and linking (`cli/src/cc.rs`), a winit window with
  X11/Wayland surfaces (`front/src/window_linux.rs`), a Unix-socket control channel (`front/src/ctl.rs`), and
  `cpal` audio (`os/src/media/{sink,mic}.rs`). **macOS is therefore a third Unix host, not a new port.**
- **nxrs is an ahead-of-time static recompiler.** Guest AArch64 is translated to C and compiled to the host's
  native code ahead of time. The runtime never `mmap`s an executable buffer at run time, so the JIT-oriented macOS
  entitlements (`com.apple.security.cs.allow-jit`, `allow-unsigned-executable-memory`, `MAP_JIT`/W^X) do **not**
  apply. Only normal loading of the self-built `_code.dylib` remains (§9).
- **The risk is not the CPU.** It is (a) getting a Vulkan implementation on Apple GPUs that satisfies nxrs's
  **required** device extensions, and (b) replacing the two Linux kernel services macOS lacks: `userfaultfd`
  write-watch and `ucontext` fibers. Everything else is `cfg` plumbing and small backends. *(docs/46: there were
  no `ucontext` fibers — the custom asm switch was already in place; see §0.)*
- **Work splits unevenly.** The launcher is small and mostly ready (§7). The engine is medium, with most files
  already having an `aarch64`/Unix shape to copy (§8). Graphics driver selection, write-watch and media are the
  three areas of real engineering (§8 E-M6/E-M7/E-M10, §11).
- **Scope is the engine and launcher only.** `src/oracle` (an x86_64 developer tool), the 3DS lane and web
  builds are **out of scope**; their Windows/Linux/web behaviour is unchanged. The macOS gate is an NSP/XCI title
  running on the engine, driven by the launcher. *(docs/46: superseded — the 3DS lane (`dac8243`, `19ebf88`) and
  the A32/Switch32 lane (`35abe97` onward, 43 R19) were ported to macOS after all; D-M1 needs revising.)*

## 2. The reference: psxrs's `macos` branch

- Branch `macos`, HEAD `bf307c9161afe816f550d477c7de7cea50ef0b7b`, merge-base with `origin/main`
  `2153924d1edca5d21d7f142176c1d1e78cfc3a5e`, working tree clean (verified this session).
- `P/docs/13-MACOS-PORT-PLAN.md` (1699 lines, rev 4) is a full crate-by-crate plan: §1 Windows coupling, §2
  translator host-ISA, §3 runner/topology, §4 each crate's backend, §5 Lane A/B milestones, §6 `games/` output,
  §8 packaging, §9 risks/open questions. `P/docs/14-MACOS-LEDGER.md` and `P/docs/15-MACOS-HANDOFF.md` track the
  decisions (D-M*) and state.

**What transfers to nxrs**

| psxrs finding / decision | Applies to nxrs? |
|---|---|
| Windows coupling hides in `[target.'cfg(windows)'.dependencies]`, `#[cfg(windows)]` module gates, unconditional `std::arch::x86_64`/`windows_sys`, and Windows filenames baked into strings (`P/docs/13` §1) | **Yes** — same patterns; see §4 |
| macOS floor **14.4** (D-M5); ad-hoc-signed `.app` for local (D-M2) | **Yes**, recommended |
| Bundle the Vulkan **loader + ICD** in the release, not assume a system Vulkan | **Yes** — macOS ships no Vulkan |
| **MoltenVK default, KosmicKrisp fallback** (D-M6, revised by M7) | **No / flip** — psxrs's compute module-size problem is not nxrs's; nxrs's hard extension set favors the conformant driver (§5.3) |
| `VK_EXT_external_memory_host` advertised by MoltenVK but behaviour limited (psxrs "UNVERIFIED") | **Yes, but optional** — nxrs uses it only for the `host` pool (`vk/mem.rs:12,2372`) and has the copy/snapshot path |
| AVFoundation/VideoToolbox media, IOHID/GameController input, Metal-surface presentation | **Yes** — reuse the same framework choices (§8 E-M10/E-M9/E-M7) |
| No Rosetta for the reference build (D-M16b) | **Partly** — nxrs's engine can be built x86_64; treat as best-effort (§5.1) |

psxrs is a PS1 emulator with a different graphics feature set (no required dynamic-state/depth-clip extensions,
no NVN). Treat its *process, packaging and frameworks* as the template; do **not** copy its driver decision.

## 3. What nxrs already has for a Unix host

This is the head start that makes the port tractable:

- **Host boundary:** `runtime/src/asm.rs` already emits an AArch64 AAPCS64 boundary
  (`#[cfg(all(target_os="linux", target_arch="aarch64"))]`, ~`:457-490`) and a Linux dispatcher (`:709`); the
  x86-64 Linux boundary is `:229-263`. Guest `Cpu`/dispatch/host-call bridge is 64-bit ARM throughout.
- **Linux platform layer:** `runtime/src/linux.rs` — `PROT_NONE`/`MAP_NORESERVE` reservations, `mprotect`
  commit, `MADV_DONTNEED`, `userfaultfd` write-watch, `SIGSEGV`/`SIGBUS`/`SIGILL` handlers, threads.
- **Codegen for AArch64 hosts:** `cli/src/cc.rs:36-39` (`TARGET_LINUX` = `aarch64-unknown-linux-gnu` on arm64),
  `:44-49` (`MARCH` = `-march=armv8.2-a+fp16+rcpc+dotprod+crc`, explicitly "Apple M1 and later" as the baseline).
- **Translator runtime headers already choose NEON/FPCR on `__aarch64__`:** `translator/runtime/cpu.h:64`
  (`mrs/msr fpcr`), `translator/runtime/simd.h:12/:215/:234` (`__x86_64__` / `__aarch64__` / `__wasm__`).
- **Front:** `front/src/window_linux.rs` is a winit window (X11/Wayland) handing a Vulkan surface to graphics;
  `front/src/ctl.rs` already speaks a **Unix domain socket** on Linux.
- **Audio:** `os` depends on `cpal 0.18`, whose macOS backend is CoreAudio; `media/sink.rs` and `media/mic.rs`
  use it. This is one of the few places macOS may need *nothing*.
- **CI:** `ci.yml` has `linux` (x86-64) and `linux-arm64` (ubuntu-24.04-arm) jobs that build, test, run the
  doctor and package the engine. The arm64 job is the closest existing analogue to an Apple-Silicon build.

The port strategy is therefore: **broaden the existing Unix paths where they are portable, and add `target_os =
"macos"` siblings only where the syscall differs** (§6). Keep Windows and Linux behaviour identical.

## 4. Windows coupling inventory (what must change)

| Crate / file | Today | macOS replacement |
|---|---|---|
| `runtime/src/asm.rs` | `cfg(all(target_os="linux",arch="aarch64"))` / x86-64 / linux | Add `target_os="macos"` asm: **Mach-O symbol prefix `_`**, `.section __TEXT,__text`, different `.globl`/`.type`/`.p2align` spelling (§8 E-M2) |
| `runtime/src/mem.rs`, `linux.rs` | `VirtualAlloc` (Win) / `mmap`+`userfaultfd` (Linux) | New `macos.rs`: `mach_vm_allocate`/`mach_vm_map` with `VM_FLAGS_FIXED` **only after a `mach_vm_region` check** (Darwin has no `MAP_FIXED_NOREPLACE`), `mprotect`; decommit with `MADV_FREE_REUSABLE`/`MADV_FREE`, not Linux's `MADV_DONTNEED` |
| `runtime/src/fault.rs` | Windows SEH (`AddVectoredExceptionHandler`, `RtlLookupFunctionEntry`); Linux `sigaction` (`:296`) | macOS `sigaction(SIGSEGV/SIGBUS/SIGILL/SIGFPE)` + `ucontext` with `ARM_THREAD_STATE64` |
| `runtime/src/linux.rs` thread affinity | `sched_setaffinity` (`:526-531`) | macOS has no hard affinity: `thread_policy_set` is a hint at best; leave threads unpinned and make core-pinning tests Linux-only |
| `os/src/wwatch.rs` | Windows guard-page + single-step VEH; AArch64 Linux logs the first write and stays open (`:9-10`) | Same first-write limitation on macOS (no user-mode single step); Phase 2 is a fault/`mprotect` loop, not single-step parity (§8 E-M6) |
| `cli/src/mods.rs` | Generated C reads `"/proc/self/exe"` (`:225,256`) | Add an `_NSGetExecutablePath` arm and matching `C_DECLS`; `readlink` is Linux-only (§8.1) |
| `shaders/src/xlate.rs` | Child priority only on `target_os="linux"` (`:31-39`) | Add a macOS arm or drop the nice deliberately; keep the Windows-only constants gated |
| `scripts/play.py` | `taskkill` (`:75`) and a Windows named pipe (`:125`); docs say `py` | `kill`/`os.killpg` and an AF_UNIX socket path; `python3` in macOS examples (§8 E-M11) |
| `runtime/src/fiber.rs` | Windows fibers; Linux `swapcontext` (`:418-528`) *(docs/46: wrong — the asm `nxrt_ctx_switch`, `:416,522`)*; emscripten stub (`:386`) | Custom arm64 context switch (`stp/ldp` callee-saved + `sp`), not `ucontext` (§8 E-M4) |
| `runtime/src/profile.rs` | Windows `SuspendThread`/`ResumeThread` (`:21-31,73`); Linux `SIGPROF` (`:75`) | Mach `thread_get_state`/`pthread_kill(SIGPROF)` (§8 E-M5) |
| `runtime/src/process.rs` | Windows job object/`CreateProcess` (`:161`); Linux (`:222`) | `posix_spawn`/`fork`+`exec`, `RLIMIT_AS` or `task_info` watchdog (§8 E-M5) |
| `runtime/src/kernel.rs` | Guest threads on host threads | `pthread_attr_setstack` + `mach_thread_self`; mostly `cfg` |
| `graphics/src/vk/device.rs` | Win32 surface; required/optional extension lists (`:368-407`); `depthClipControl` **required** (`:494`); `emh` (`:153,:617,:929`) | Instance: add `VK_KHR_portability_enumeration` (+ `ENUMERATE_PORTABILITY`); device: add `VK_KHR_portability_subset`; **probe required exts on the chosen driver** (§5.3) |
| `graphics/src/vk/present.rs` | `win32_surface` (Win); X11/Wayland (Linux) | `VK_EXT_metal_surface` from a `CAMetalLayer` (raw-window-handle `AppKitWindowHandle`) |
| `graphics/src/vk/mem.rs` | Windows `GetWriteWatch`; Linux `userfaultfd`; non-Win/Linux → use-sync (`:12`) | Phase 1 use-sync (free); Phase 2 `mprotect`+`SIGBUS` write-watch (§8 E-M6) |
| `graphics/src/host_window.rs` | winit (all non-web) | winit works; drop X11-specific event-loop ext (§8 E-M7) |
| `front/src/window_linux.rs` | winit + `EventLoopBuilderExtX11` | Add `#[cfg(target_os="macos")]`/`window_macos.rs`; winit's AppKit backend |
| `front/src/ctl.rs` | Named pipe (Win); `$XDG_RUNTIME_DIR` Unix socket (Linux) | AF_UNIX at `~/Library/...` or XDG fallback (`data_dir` logic) |
| `os/src/media/*` | Media Foundation (`mf.rs`, Win); libavcodec (`av1/opus/vpx` Linux) | AVFoundation/VideoToolbox (+AudioToolbox) (§8 E-M10) |
| `os/src/input/*` | WinMM/XInput/HID; Linux evdev/hidraw; BLE (zbus) | GameController.framework, IOHIDManager, CoreBluetooth (§8 E-M9) |
| `os` Cargo deps | `windows-sys`, `zbus`, ALSA/FFmpeg (Linux) | Add `core-foundation`, `core-graphics`, `objc2-*`, `block2`; cpal/CoreAudio already implied |
| `cli/src/cc.rs` | `TARGET` windows-msvc / `TARGET_GNU` mingw / `TARGET_LINUX` | Add `TARGET_MACOS` (`aarch64-apple-darwin`); `MARCH` per-target; link `-dynamiclib`, frameworks (§8 E-M12) |
| `cli/src/pipeline.rs` | `.dll` hard-coded (`:1089,:1190`); layout doc (`:1-13`) | Use `MODULE_SUFFIX`; `.dylib`; loader via `_NSGetExecutablePath` (§8 E-M12) |
| `launcher/.../constants/engine.rs` | `EXECUTABLE_SUFFIX` ok; `MODULE_SUFFIX` non-Win = `_code.so` (`:85-87`) | **Done:** macOS `_code.dylib` arm, used by the fake engine and tests |
| `launcher/.../services/platform/mod.rs` | `#[cfg(unix)]` → `linux_process` | **Done:** `linux_process` is `target_os="linux"`; new `macos_process.rs` (`proc_listpids`/`proc_pidpath`, SIGTERM, process group) |
| `launcher/.../services/font_files.rs` | Windows `%WINDIR%\Fonts`; Linux `/usr/share/fonts` (`:31-60`) | **Done:** macOS system + user font folders (SF/Helvetica/Menlo/Hiragino/Apple Symbols) |
| `launcher/.../ui/title_bar_install.rs`, `ui/chrome/title_bar.rs` | `#[cfg(windows)]` (`:7`, `:112`) | **Done:** native macOS decorations; `os_draws_caption()` hides the custom buttons/drag/edge resize; menus and wordmark stay |
| `launcher/src/bin/fake_engine.rs`, tests | Hard-coded `.dll`/`.so` | **Done:** ask `constants::engine::{EXECUTABLE_SUFFIX,MODULE_SUFFIX}` |
| `launcher/build.rs` | `embed-resource` (Windows) | No-op on macOS; `Info.plist` later (§9) |
| CI / release | `windows-latest`, `ubuntu-*` only (`ci.yml`, `release.yml:28-162`) | Add `macos-14` (arm64) build/test/package jobs (§10); notarization only in the release job |

## 5. Target platform and decisions

### 5.1 Architecture matrix

| Host | Status | Notes |
|---|---|---|
| **arm64 (Apple Silicon)** | **Primary**, release target | Guest ISA = host ISA; AAPCS64 boundary is the same shape as Linux aarch64 |
| x86_64 (Intel Mac) | Builds; best-effort | The Linux x86-64 boundary exists; Metal/Vulkan on Intel Macs is legacy, and the codegen path has never been run on darwin |
| Rosetta (arm64 host running x86_64 build) | Not a goal | Unlike psxrs D-M16b, nxrs's x86_64 engine could run under Rosetta, but it is untested and doubles the surface |

### 5.2 Floor

Recommend **macOS 14.4** to match psxrs D-M5 and keep one runner/`MACOSX_DEPLOYMENT_TARGET`. The practical effect
is the clang `-target arm64-apple-macos14.4` and the CI image (`macos-14`); 13.x is likely fine but untested.

### 5.3 Vulkan on Apple GPUs — **probe before committing**

nxrs treats these as **required** (`graphics/src/vk/device.rs:368-377`), failing device selection otherwise
*(docs/46: stale — measured 2026-12-09/10, MoltenVK runs; `vertex_input_dynamic_state` became optional
(`device.rs:439`), eds3's blend trio a capability with a fallback (`device.rs:555`); 43 R1/R16)*:

- `VK_KHR_swapchain`
- `VK_EXT_extended_dynamic_state2`
- `VK_EXT_extended_dynamic_state3`
- `VK_EXT_vertex_input_dynamic_state`
- `VK_EXT_depth_clip_control` (feature also **required**, `:494`)

Two Metal-backed Vulkan implementations exist:

| Driver | Pros | Cons |
|---|---|---|
| **MoltenVK** (mature) | Widely used, psxrs's default, ships with the LunarG SDK | `extended_dynamic_state3` / `vertex_input_dynamic_state` / `depth_clip_control` support varies by version; psxrs found feature gaps (e.g. `depthClipEnable` family) |
| **KosmicKrisp** (LunarG, conformant) | Full Vulkan conformance on Metal, so the required set should be present | Newer/less battle-tested; psxrs used it only as fallback |

**Recommendation:** build a tiny **capability probe** first (enumerate instance/device extensions and the four
features above on both drivers on the owner's Mac). Pick the driver that passes; bundle `libvulkan` loader + that
ICD; expose selection via `VK_ICD_FILENAMES`/a bundled ICD JSON so it can be switched without a rebuild. **Do not
pick MoltenVK by inheritance from psxrs** — nxrs's required set is stricter.

Also audit but do **not** block on: `VK_EXT_mesh_shader` (NVN2/Switch 2 draws; optional today), transform
feedback, `VK_EXT_external_memory_host` (`emh`; used only by the `host` pool). Geometry shaders are a non-issue in
practice: the web/WebGPU target has no geometry stage and runs titles, so nxrs's NVN path does not depend on it
(`device.rs:641` merely forwards the base feature).

## 6. Shared-abstraction recommendations

1. **Keep Windows untouched.** Do not refactor Windows code into a trait to "unify" — add macOS siblings beside
   the Linux ones. The reference and CI protect Windows; a broad refactor is unforced risk.
2. **Prefer broadening Unix cfg where the code is already portable.** e.g. `#[cfg(any(target_os="linux",
   target_os="macos"))]` for pure logic, and a `#[cfg(not(windows))]` default where a generic path already exists
   (graphics use-sync, `data_dir`, `EXECUTABLE_SUFFIX`).
3. **Add a `macos.rs` per syscall-bearing module**, mirroring `linux.rs`: memory reservation, faults, threads,
   process, write-watch. One file per concern keeps the `cfg` surface readable.
4. **Do not duplicate the Linux aarch64 codegen.** `asm.rs` differs only in Mach-O symbol naming/directives; guard
   those differences, keep the AAPCS64 instruction sequences shared.
5. **Make suffixes and target strings data, not literals.** One `MODULE_SUFFIX`/`TARGET_MACOS`/`MARCH` source of
   truth in `cli/src/cc.rs` and launcher `constants/engine.rs`, so `.dylib` and the app bundle arrive with no
   scattered string edits.
6. **Gate the driver, not the code.** Loader/ICD selection by environment, so the same binary runs MoltenVK or
   KosmicKrisp; capability checks stay in `device.rs`.

## 7. Launcher port plan

The launcher is an eframe/egui app in its own workspace (`src/launcher`, root `target/` via its
`.cargo/config.toml`). Most of it is already cross-platform; the Windows-only pieces are small.

| Phase | Work item | Files | Acceptance |
|---|---|---|---|
| L-M0 | **Platform cfg split first**, then the launcher builds for `aarch64-apple-darwin` (the split cannot be deferred: `#[cfg(unix)]` selected Linux syscalls) | `src/launcher/Cargo.toml`, `build.rs`, `services/platform/mod.rs` + `macos_process.rs` | `cargo build --release` from `src/launcher` succeeds on macOS; `build.rs` resource embedding is a no-op; the process layer is selected by `target_os` |
| L-M1 | Process/platform layer (**done**) | `services/platform/{mod,linux_process,macos_process}.rs` | Detached engine spawn, kill-tree (process group), `no_console` no-op, no `windows_caption`; Play/Stop work; `proc_pidpath` path re-check before SIGTERM |
| L-M2 | Native window chrome + fonts (**done**) | `ui/title_bar_install.rs`, `ui/chrome/{title_bar,caption}.rs`, `cli/window.rs`, `services/font_files.rs` | Native macOS decorations (traffic lights), shared menu/wordmark row, no custom caption buttons/drag/edge resize; SF/Helvetica/Menlo + Hiragino + Apple Symbols load; egui bundled fonts as fallback |
| L-M3 | Suffixes + data dir (**done**) | `constants/engine.rs:85-87`, `services/data_dir.rs` | `MODULE_SUFFIX = "_code.dylib"` on macOS; `data_dir` resolves `~/Library/Application Support/nxrs` (dirs already does) |
| L-M4 | Engine discovery + bundle layout | `services/toolchain.rs`, `model/game.rs:88-112` | Finds `nxrs-build` (`EXE_SUFFIX` empty) in `nxrs-engine/` or beside the launcher; builds/plays `<name>` + `<name>_code.dylib` |
| L-M5 | Native menus / update path (if any) | `main.rs`, `cli/window.rs` | Menu and update checks are macOS-shaped (`.app`/zip) or explicitly disabled with a reason |
| L-M6 | `.app` bundle + signing | `scripts/`, `Info.plist` | `nxrs.app` launches, opens projects, spawns the engine; ad-hoc signed locally (§9) |
| L-M7 | CI | `.github/workflows/launcher.yml` | macOS job builds and smoke-starts the launcher |

Acceptance for the whole launcher phase: import a package, Build, Play, Stop, and edit settings on an Apple
Silicon Mac with the engine bundle beside the app. **Verified so far (2026-12-09):** L-M0…L-M3 built, tested,
clippy-clean, and a `cargo build --release` binary opened a Metal window and exited on SIGTERM.

## 8. Engine port plan

Order is dependency-first; each phase has a gate. "Effort" is relative (S/M/L), not hours.

| Phase | Work item | Files | Effort | Gate |
|---|---|---|---|---|
| E-M1 | Engine crates build for `aarch64-apple-darwin` and the host-ISA intrinsics are audited | root/engine manifests; `[target.'cfg(target_os="macos")'.dependencies]` for `runtime`, `os`, `graphics`, `front`; `cfg(target_arch="x86_64")` guards in `runtime/src/{cpu,interp/fp,fiber}.rs`, `cli/src/main.rs` | S/M | `cargo build --release` of the engine workspace on macOS; no Windows-only symbol and no unguarded x86 intrinsic reached; the aarch64 `mrs/msr fpcr` paths compile |
| E-M2 | Mach-O asm boundary | `runtime/src/asm.rs` | M | Guest entry + dispatch + host-call bridge link and run; gallery of runtime unit tests pass |
| E-M3 | Memory + faults | `runtime/src/mem.rs`, new `macos.rs` | M | Guest memory reservation/commit/free; invalid access raises the nxrs fault; lazy heap works. Reservations use `mach_vm_region` + `VM_FLAGS_FIXED` (no `MAP_FIXED_NOREPLACE`); decommit uses `MADV_FREE_REUSABLE`/`MADV_FREE`, verified by RSS |
| E-M4 | Fibers | `runtime/src/fiber.rs` | M | `nn::os` fibers switch and complete; a fiber-heavy title boots |
| E-M5 | Threads, sampler, process cap | `runtime/src/kernel.rs`, `profile.rs`, `process.rs` | M | Guest threads schedule; profiler samples; memory cap enforced; **no CPU pinning** (`sched_setaffinity` has no Darwin equivalent; `thread_policy_set` is only a hint) |
| E-M6 | Pool write-watch | `graphics/src/vk/mem.rs`, `os/src/wwatch.rs` | M (P1) / L (P2) | **P1:** use-sync path renders correctly (web-proven). **P2:** `mprotect`+`SIGBUS` re-arm loop matches Linux frame time. AArch64 Linux (and macOS) has no user-mode single step, so do not promise per-write single-step parity: either re-protect after each write or keep the first-write-then-open behaviour documented |
| E-M7 | Vulkan on Metal | `graphics/src/vk/{device,present,host_window}.rs`, `front/src/window*.rs` | M | Instance enumerates portability; device selects with required exts; window presents a clear + first scene |
| E-M8 | Audio | `os/src/media/{sink,mic}.rs`, manifest | S | cpal CoreAudio opens; sound plays; mic (if used) opens |
| E-M9 | Input | `os/src/input/*` | M | Keyboard/mouse (winit) + a GameController/IOHID pad drive the game; BLE pad if titles need it |
| E-M10 | Movie/media | `os/src/media/*` (new macOS backend) | M | H.264/HEVC/AAC movie plays (VideoToolbox/AudioToolbox); **no FFmpeg in the default bundle**; a missing codec is a separate owner decision with size/licence numbers |
| E-M11 | Control channel + harness | `front/src/ctl.rs`, `scripts/play.py` | S | `scripts/play.py` drives the game over AF_UNIX; screenshots/diagnostics work; `kill`/`os.killpg` instead of `taskkill`, `python3` in macOS examples |
| E-M12 | CLI codegen + link + output | `cli/src/{cc.rs,pipeline.rs,mods.rs}`, loader stub | M | `nxrs-build build <nsp>` emits `<name>` + `<name>_code.dylib`; loader finds its dylib (`_NSGetExecutablePath`); generated mod-marker C uses `_NSGetExecutablePath`/`dladdr`, not `/proc/self/exe` |
| E-M13 | Shader tool | `src/shaders/tools/build_dmsh_xlate.sh`, `src/shaders/src/xlate.rs` | S | `dmsh_xlate` builds for macOS; shader translation works; the child-priority arm covers `target_os="macos"` or deliberately drops the nice |
| E-M14 | Engine packaging | `scripts/package_engine.py` | S | `nxrs-engine-macos-arm64.tar.gz` (loader + ICD + declared toolchain bits) is produced **only** by `package_engine.py --platform macos`; §9 and CI consume it, never restate the list |

**Build/test evidence for E-M2/E-M12:** run the existing no-GPU test suites (`runtime`, `os`, `graphics`, `cli`)
and `nxrs-build doctor` on macOS, as the Linux CI jobs do.

### 8.1 Codegen and linking specifics (E-M12)

- `TARGET_MACOS = "aarch64-apple-darwin"` (and `"x86_64-apple-darwin"`); select in `Clang::target()`
  (`cc.rs:251-255`). Use Apple clang (Xcode CLT `/usr/bin/clang`) or a bundled LLVM; link with `ld64`/`lld`.
- `MARCH` for darwin should be `-mcpu=apple-m1` (or `-march=armv8.2-a+...` only if Apple clang accepts every
  feature; `+rcpc` is the risky one). Keep the guest-baseline intent (`cc.rs:44-49`).
- Game code is position-independent by default on macOS; the Linux lane's `-fPIC` is implied. Keep
  `-fvisibility=hidden` and verify `-ffp-contract` matches the Linux build (bit-exactness).
- Link the module as `-dynamiclib` with `-install_name @rpath/<name>_code.dylib` (or `@executable_path/`) and have
  the loader `dlopen` it; link runtime code static into it as on Linux. Link frameworks: Metal, MetalKit,
  Foundation, AppKit, AVFoundation, VideoToolbox, CoreAudio, AudioToolbox, GameController, IOKit, CoreBluetooth (as
  used).
- The stub/loader replaces Linux's `readlink("/proc/self/exe")` with `_NSGetExecutablePath` (or `dladdr`).
  The **generated mod-marker C** (`cli/src/mods.rs:225,256`) and `C_DECLS` need the same arm: `#include <mach-o/dyld.h>`
  plus a bounded `_NSGetExecutablePath` call, because there is no `/proc`.
- `pipeline.rs` `.dll` literals (`:1089,:1190`) become `MODULE_SUFFIX`; the layout comment (`:1-13`) gains the
  macOS row.
- Toolchain: the build host is Apple clang from the Xcode Command Line Tools (`/usr/bin/clang`) unless the lane
  deliberately bundles LLVM. Whichever is chosen is written into `package_engine.py` and the doctor's report; the
  bundle never claims "toolchain bits" without naming and versioning them.

## 9. Build, packaging, signing, entitlements

- **Engine bundle:** `nxrs-engine-macos-arm64.tar.gz`, produced only by `scripts/package_engine.py --platform macos`:
  the engine binaries, `nxrs-build`, the shader tool, the **named and versioned** toolchain choice, and the
  **Vulkan loader + chosen ICD** (`libvulkan.1.dylib` + `MoltenVK.dylib`/`KosmicKrisp` + ICD JSON). The launcher
  ships that archive in its release next to the app; §9 and CI do not restate the file list.
- **Launcher:** a proper `nxrs.app` with `Info.plist` (`CFBundleIdentifier`, `LSMinimumSystemVersion = 14.4`,
  `NSHighResolutionCapable`, microphone/Bluetooth usage strings if input/media need them). The launcher spawns the
  engine as today.
- **Media:** AVFoundation/VideoToolbox/AudioToolbox for H.264/HEVC/AAC. **No FFmpeg in the default macOS bundle**;
  adding one is a separate decision with size, licence and codec evidence.
- **Signing:**
  - Local dev: ad-hoc (`codesign -s -`), no notarization.
  - Release: Developer ID sign the `.app` **and** the engine bundle binaries and the game `_code.dylib`; harden
    the runtime; notarize + staple.
- *docs/46: the signing/library-validation items below are superseded by 43 C12 (the launcher never loads the
  game's code library).*
- **Entitlements:** none required for JIT (AOT, §1). The game `_code.dylib` lives inside/next to the app and is
  signed by the same team, so hardened-runtime **library validation** should pass without
  `com.apple.security.cs.disable-library-validation` — but that is a **release gate, not an assumption**. Verify
  with `codesign --verify --deep --strict` and a real launch of a signed `.app` loading a signed `_code.dylib`;
  add the entitlement only if that launch fails. Ad-hoc local builds have no Team ID, so the gate applies to the
  Developer ID build. If a future layout loads an unsigned third-party dylib, that entitlement (or same-team
  signing) becomes necessary — note it, do not add it pre-emptively.
- **Architecture in the bundle:** arm64 primary; a universal (arm64+x86_64) universal binary is optional and only
  after x86_64 is verified.
- **Gatekeeper/quarantine:** unsigned ad-hoc builds opened locally are fine; distributed builds must be notarized
  or users must clear quarantine.

## 10. CI and testing

- Add a **`macos` job on `macos-14`** (Apple Silicon): build the engine and launcher, run the no-GPU test suites
  (`runtime`, `os`, `graphics`, `cli`, launcher), run `nxrs-build doctor`, and package
  `nxrs-engine-macos-arm64.tar.gz` (`scripts/package_engine.py --platform macos`). Mirror `ci.yml:99-198`.
  This job is **unsigned** and needs no Apple secrets.
- Real-GPU verification is **manual** (as Linux's is): one library title to gameplay with sound on an Apple
  Silicon Mac, with screenshots and a frame-time note. Record it as the release gate (see §12).
- Optionally an x86_64 job (`macos-13` or cross-build) marked **best-effort**, not blocking.
- Keep the Windows and Linux jobs as the reference; macOS must not change their behaviour (§6.1).
- **Notarization is release-only.** A separate release job (or the release workflow's tag step) consumes
  `APPLE_ID` + `APPLE_TEAM_ID` + `APPLE_APP_PASSWORD` (or an App Store Connect API key) and fails closed when they
  are absent; PR CI never depends on them. Never write the credentials into `Info.plist` or an artifact.
- **APFS case-insensitivity:** CI and local macOS runs use case-insensitive APFS by default. Every host-path
  comparison goes through `model::path_text::same_path`; add a test with two names that differ only by case, and
  never compare raw host paths with `==`. Library ids stay case-sensitive (JSON keys).

## 11. Risks, open questions, gaps

| # | Risk / question | Impact | Mitigation / next step | Status |
|---|---|---|---|---|
| R1 | Chosen Vulkan driver lacks a **required** extension/feature (`device.rs:368-377,:494`) | Blocks all rendering | **Probe** both drivers (§5.3) before E-M7 | Open — *docs/46: resolved, 43 R1/R16 (MoltenVK)* |
| R2 | `VK_EXT_external_memory_host` behaviour on Metal is limited | Only `host` pool; correctness unknown | Use default copy/use-sync pools on macOS; keep `host` opt-in | Known, contained |
| R3 | No `userfaultfd`: write-watch push model harder | Frame-time regression if left on snapshot | Phase 1 use-sync (functional), Phase 2 `mprotect`+`SIGBUS` (§8 E-M6) | Plan |
| R4 | `ucontext` fibers unreliable on arm64 Darwin | Boot/stability | Custom `global_asm` context switch (§8 E-M4) | Plan — *docs/46: no risk; the asm switch already existed (`fiber.rs:416,522`)* |
| R5 | Mach-O symbol prefix/directives in asm | Link errors / crashes | Dedicated `target_os="macos"` asm arms (§8 E-M2) | Plan |
| R6 | FP/codegen differences vs Linux arm64 (contraction, `-mcpu`) | Guest bit-exactness | Verify `-ffp-contract`; use the same FPCR handling; diff translated C | Open |
| R7 | Media codecs on macOS (H.264/AAC fine; VP9/AV1 not in AVFoundation in all versions) | Some movies silent/black | VideoToolbox for H.264/HEVC + AudioToolbox; bundle FFmpeg only if a title needs more | Open |
| R8 | Input breadth (Switch Pro / Joy-Con BLE, raw HID) | Some controllers missing | GameController first; IOHID/CoreBluetooth for the rest (§8 E-M9) | Open |
| R9 | ~~No Apple-Silicon hardware in this session~~ **Resolved 2026-12-09:** the launcher was built and smoke-run on an Apple M5 | Cannot verify anything here (wrong) | Launcher L-M0…L-M3 verified; engine §5.3 probe remains the first engine step | Resolved for the launcher |
| R10 | Notarization/hardened-runtime + loading the game dylib | Release-only failures | Sign app+bundle+dylib with one identity; verify the signed launch; add the library-validation entitlement only if the gate fails (§9) | Gate |
| R11 | Intel Mac / Metal legacy | x86_64 path unproven | Best-effort only; arm64 is the release target | Accepted |
| R12 | Launcher font absence on macOS (`/usr/share/fonts` is Linux-only) | UI falls back / CJK missing | **Fixed:** macOS system + user font paths and egui bundled fallback (§7 L-M2) | Resolved |
| R13 | `scripts/play.py` assumes Windows named pipes and `taskkill` | Harness can't drive the game | AF_UNIX branch and `kill`/`os.killpg`; `python3` examples (§8 E-M11) | Known |
| R14 | No `MAP_FIXED_NOREPLACE`; a wrong reservation can overwrite a live mapping | Guest memory corruption | `mach_vm_region` check + `VM_FLAGS_FIXED`, or hint-and-verify (§8 E-M3) | Plan |
| R15 | `MADV_DONTNEED` is not a decommit on Darwin | RSS growth, wrong free-memory behaviour | `MADV_FREE_REUSABLE`/`MADV_FREE`; measure RSS (§8 E-M3) | Plan |
| R16 | No hard CPU affinity on macOS | Guest-thread pinning cannot be reproduced; tests may fail | Leave threads unpinned; Linux-only pin tests (§8 E-M5) | Accepted |
| R17 | AArch64 has no user-mode single step; write-watch is first-write-only (Linux today) | Diagnostic/parity expectations | Fault/`mprotect` re-arm loop or documented first-write behaviour (§8 E-M6) | Known |
| R18 | APFS case-insensitivity changes path identity | Duplicate/overwritten outputs, test flakes | `same_path` everywhere; case-pair test (§10) | Known |
| R19 | Scope creep (`oracle`, 3DS, web) | Time and review cost | Explicitly out of scope; the gate is an NSP/XCI title + launcher (§1) | Accepted |

**Open questions for the owner:** (a) confirm the **macOS floor** (14.4 vs 13.x); (b) accept **probe-then-pick**
for the driver, or choose KosmicKrisp up front; (c) is **x86_64** wanted at all, or arm64-only; (d) which title is
the **release gate** on Apple Silicon.

## 12. Milestone roadmap

| Milestone | Content | Gate |
|---|---|---|
| **MAC-0** | Capability probe on the owner's Mac (drivers, required exts/features) | Driver chosen and recorded (§5.3) |
| **MAC-1** | Engine crates build; `nxrs-build doctor`; no-GPU tests pass | CI `macos` job green |
| **MAC-2** | `nxrs-build build` emits loader + `_code.dylib`; a trivial/replay run reaches guest code | First translated calls execute |
| **MAC-3** | Launcher builds, imports, Build+Play spawns the engine | Launcher phase acceptance (§7). **Build/test/smoke part done 2026-12-09** (L-M0…L-M3); import/Build/Play still needs the engine bundle |
| **MAC-4** | Window + present: first rendered frame from a real title | Screenshot of a game scene |
| **MAC-5** | Memory/faults/fibers/threads stable through a title boot | No crash to gameplay |
| **MAC-6** | Audio, input, movies | Sound + pad + a playing video |
| **MAC-7** | Performance pass (write-watch, sampling) to a frame target | FPS note vs Linux arm64 |
| **MAC-8** | Packaging, signing, notarization, release | Notarized `.app` + engine bundle in a release |

**Documentation bookkeeping (finding 15):** when a phase lands, add its row to `docs/PORT_PLAN.md` and
`docs/INTERFACES.md`, record any decision in `docs/DECISIONS.md`, add the file to `PORT_MAP.tsv`, and add any new
host switch to `docs/env_switches.tsv`. The launcher's `src/launcher/PLAN.md` checklist is ticked per item. The
companion records for this port are `docs/41-MACOS-LEDGER.md` (decisions and their evidence) and
`docs/42-MACOS-HANDOFF.md` (state, next steps, commands).

## Appendix A — Windows→macOS file inventory (summary)

Covered in §4. The short list of files that must gain a macOS arm or a new sibling: `runtime/src/{asm,mem,fault,
fiber,profile,process,kernel,linux}.rs` (+ new `macos.rs`); `graphics/src/vk/{device,present,mem}.rs`,
`graphics/src/host_window.rs` and `os/src/wwatch.rs`; `front/src/{window_linux → window_macos,ctl}.rs`;
`os/src/media/*` and `os/src/input/*`; `cli/src/{cc,pipeline,mods}.rs`; `src/shaders/src/xlate.rs`; launcher
`services/platform/*`, `services/font_files.rs`, `ui/title_bar_install.rs`, `ui/chrome/{title_bar,caption}.rs`,
`cli/window.rs`, `constants/engine.rs`, `bin/fake_engine*`; CI: `ci.yml`, `launcher.yml`, `release.yml`; scripts:
`play.py`, `package_engine.py`.

## Appendix B — psxrs references

- Branch `macos`, HEAD `bf307c9161afe816f550d477c7de7cea50ef0b7b`, base `2153924d1edca5d21d7f142176c1d1e78cfc3a5e`
  (174 commits ahead, working tree clean).
- `P/docs/13-MACOS-PORT-PLAN.md` — full plan (rev 4): §0 goals/decisions, §1 crate coupling, §2 translator host-ISA,
  §3 runner/topology, §4 crate backends, §5 milestones, §6 output, §8 packaging, §9 risks.
- `P/docs/14-MACOS-LEDGER.md` — decisions D-M* (floor 14.4 D-M5; MoltenVK/KosmicKrisp D-M6; ad-hoc `.app` D-M2;
  no Rosetta D-M16b).
- `P/docs/15-MACOS-HANDOFF.md` — handoff state.

## Appendix C — glossary

- **AOT / static recompiler:** guest code is translated to C and compiled ahead of time; no run-time JIT.
- **AAPCS64:** the arm64 procedure-call standard (same on Linux and macOS; only symbol naming differs).
- **Mach-O:** macOS object/executable format (leading `_` on C symbols; `__TEXT,__text` section).
- **ICD:** Vulkan installable client driver (the JSON descriptor pointing at `MoltenVK`/`KosmicKrisp`).
- **MoltenVK / KosmicKrisp:** two Metal-backed Vulkan implementations.
- **`userfaultfd`:** Linux kernel write-fault notification used for pool write-watch; absent on macOS.
- **Mach exception ports / `sigaction`:** the macOS fault-delivery mechanisms used to replace Windows SEH.
