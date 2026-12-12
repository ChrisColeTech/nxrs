# 43 - macOS port plan, part 2: coverage audit and corrected engine plan

**Status: plan and audit (2026-12-09), read-only.** One delegated planning agent. No engine source was changed, built
or run and no game was run. This document is the mechanical follow-up to `docs/40-MACOS-PORT-PLAN.md` (Part 1): it
census-checks the tree, gives every host-gated file a row, corrects Part 1 where its cites or conclusions are wrong,
and re-issues the engine phases as `P2-M*`. It **supersedes Part 1 §4 and §8 coverage where they differ**; Part 1's
decisions, the framework choices and the Vulkan driver probe still stand. `docs/41-MACOS-LEDGER.md` owns the
decisions (D-M1…D-M11) and `docs/42-MACOS-HANDOFF.md` the launcher state; this document does not restate them.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11).** R19's next steps (and 44 §5 / 45's phases) are
> superseded by docs/46 F1–F9: the black picture predates the side tables and the same in-place records rendered
> NSMBU on Windows, so the cause is open and backed-map-specific (F1); most "NVNtexture" guard hits were views and
> pools (F2). Notes in place mark R5, R9, R18, R19 and C15. Commit `19ebf88`'s subject says NSMBU reaches gameplay;
> its body says the boot reaches `nnMain` only.

Terminology follows Part 1: **arm64** = Apple Silicon = `aarch64`; **x86_64** = Intel Mac. Cites are into this repo
unless prefixed `P/` (psxrs, branch `macos`, verified HEAD `bf307c91`). Every line cite below was read in this
session. Where a cite is to the launcher, it is to commit `68f4ad0` ("launcher: macOS port (platform, chrome,
fonts, suffixes)") or later, because the launcher wave landed while this audit ran.

## 1. Why Part 2 exists

Part 1 is a phase-level narrative. Its formal coverage is **16 distinct `src/*.rs` paths**, measured by extracting
every `crate/src/...rs` path from `docs/40`:

```
cli/src/{cc,pipeline}.rs  front/src/{ctl,window_linux}.rs  graphics/src/{host_window,vk/device,vk/mem,vk/present}.rs
runtime/src/{asm,fault,fiber,kernel,linux,mem,process,profile}.rs
```

The tree has **118 files that contain a host gate** and **831 `.rs` files** in total. That is a 13/118 overlap for the
files the census can see, and three of Part 1's 16 cites (`runtime/src/linux.rs`, `front/src/window_linux.rs` and
`runtime/src/kernel.rs`) are not even in the 118: the first two are shell-gated by a `#[cfg] mod` in `lib.rs`, and
`kernel.rs` has no host gate at all. The two most important Unix files in the port are therefore invisible to the
census Part 1 implicitly used. That blind spot is the reason for this document.

**Completeness definition used here.**

1. A file is **in the mechanical set** if it contains at least one of the six host patterns (below).
2. A file is **in the extended set** if it is reachable only through a cfg-gated `mod`, `#[path]` or `include!`, so it
   carries no host pattern inside itself. `runtime/src/linux.rs` and `front/src/window_linux.rs` are the two that
   matter; §4.1 lists the twelve found.
3. A feature is **covered** when every file that implements it has a row in §4 or §4.1, and the row names a
   disposition, a phase and a risk. "Part 1 was right" is recorded as `cited`; silence is `missing`; a wrong or
   materially incomplete claim is `wrong`.

The reconciliation (§9) is: **118/118 mechanical files + 12/12 extended files = 130 accounted, 0 unaccounted.**

## 2. Method and census

Commands run in this checkout (branch `macos`). The launcher wave committed `68f4ad0` while this audit ran; the counts
below are from the post-commit tree (worktree clean), and the audit script reproduces them.

```sh
find src -name '*.rs' | wc -l
# 831

grep -rlE 'cfg\(windows\)|cfg\(unix\)|cfg\(target_os|windows_sys|windows::|std::os::windows' \
     --include='*.rs' src | wc -l
# 118

grep -rhoE 'cfg\(windows\)|cfg\(unix\)|cfg\(target_os|windows_sys|windows::|std::os::windows' \
     --include='*.rs' src | wc -l
# 925 raw token hits

grep -rlE 'cfg\(target_os = "linux"\)' --include='*.rs' src | wc -l
# 49
```

Then the same alternation scanned with non-overlapping matches (`python3 scripts/audit_macos_coverage.py`): **902
sites**. The arithmetic explains all three numbers:

| Count | Value | What it is |
|---|---|---|
| raw `grep -o` hits | 925 | every pattern occurrence; `std::os::windows::` also matches `windows::`, so 23 lines count twice |
| unique sites | **902** | 925 − 23 overlapping hits; this is the number every row in §4 sums to |
| the brief's 878 | 878 | 339 `cfg(windows)` + 13 `cfg(unix)` + 274 `cfg(target_os` + 229 `windows_sys` + 23 `std::os::windows` — i.e. **the five patterns other than `windows::`** |

So 878 is not a typo; it is the same census with `windows::` dropped because 47 of its hits are the tails of
`windows_sys::`/`std::os::windows::`. Dropping it also drops 24 genuine `windows::` sites (the `windows` crate:
`switch2_ble.rs:23-33`, `media/mf.rs:6-8`, `front/rec.rs:19-23`), which is why this document uses **902**. The audit
script prints both `host-cfg sites` (902) and the per-file counts that the table must match.

**The 49 Linux-only files are a subset of the 118** (`comm -12` is all 49). The union is therefore 118, not 167. The
49 is also incomplete as a "Linux-specific" measure: five engine files are Linux-only through a shell gate and are in
the extended set, not the 49 (`runtime/src/linux.rs`, `front/src/window_linux.rs`, `os/src/desk.rs`,
`os/src/media/ff.rs`, `front/src/rec_linux.rs`); with them the engine's Linux-specific surface is 54 files, 55 with
the launcher's `linux_process.rs`.

Per crate, the mechanical set is: `os` 34 files/239 sites, `graphics` 26/227, `launcher` 19/77, `runtime` 15/163,
`front` 9/132, `cli` 5/14, the 3DS lanes 7/41, `oracle` 1/1, `shaders` 1/5, `translator` 1/3.

## 3. Corrections to Part 1

Every row was checked against the tree. "Part 1" is `docs/40`; where `docs/41` already decided the corrected fact,
that is said rather than pretending it is new.

| # | Part 1 said | The tree says | Corrected fact / cite |
|---|---|---|---|
| C1 | E-M6: pool write-watch is `graphics/src/vk/mem.rs` (Windows `GetWriteWatch`; Linux `userfaultfd`) | There are **two** write-watch implementations. `os/src/wwatch.rs` is the debug one (`wpage`/`wtrace`): Windows `VirtualProtect` at `:228,:236`, Linux arm at `:290`, and both `arm` (`:277`) and `disarm` (`:312`) return user-facing code strings; `graphics/src/vk/mem.rs:620-622` is `GetWriteWatch`, `:786-787` the Linux `userfaultfd` watch. | Both need a macOS arm. §4.3's `wwatch.rs` row is a real file, not a helper of `mem.rs`. |
| C2 | E-M3: use `mmap` without `MAP_FIXED`; `MAP_FIXED_NOREPLACE` is Linux-only (`runtime/src/linux.rs:269-287`, `os/src/services/fsp.rs:586`) | `runtime/src/linux.rs:269-291` is exactly right. The `fsp.rs:586` cite is **inside `#[cfg(test)]`** (module at `:544`, Linux at `:573`): it is test scratch, not production. | macOS needs `mach_vm_map` with `VM_FLAGS_FIXED`/`VM_FLAGS_OVERWRITE` semantics, an explicit collision check, and avoidance of `__PAGEZERO`/the low 4 GiB. `os/src/services/fsp.rs:230-270` (production `free_space`) only needs `statvfs`, not a fixed mapping. |
| C3 | E-M3: decommit is `MADV_DONTNEED` on macOS | `runtime/src/linux.rs:362-370` does `MADV_DONTNEED` + `PROT_NONE`. Darwin's `MADV_DONTNEED` is a hint, not a release for anonymous pages. | Use `MADV_FREE_REUSABLE` (then `MADV_FREE`) plus `msync`/`madvise` ordering; keep the `PROT_NONE` step. This is D-M8 in `docs/41`. |
| C4 | E-M5: threads/sampler/process cap; affinity is "mostly cfg" | `runtime/src/linux.rs:519-535` calls `sched_setaffinity` for the process and every `/proc/self/task` thread. Darwin has no such call. | `thread_policy_set` + `THREAD_AFFINITY_POLICY` is a hint, not a hard pin; the honest macOS behaviour is **no pinning**, with `NXOS_HOST_CPUS` accepted and logged as unsupported. Keep the Linux test path Linux-only. |
| C5 | L-M0/L-M1: `services/platform/mod.rs` gates `linux_process` with `#[cfg(unix)]`, so L-M0 cannot precede L-M1 | At the parent commit `d0849db` that was true (`git show d0849db:src/launcher/src/services/platform/mod.rs` lines 21-26). At HEAD `68f4ad0` it is fixed: `#[cfg(target_os = "linux")]` at `:22-27` and `#[cfg(target_os = "macos")]` at `:28-33`, with `macos_process.rs` new. | The ordering error was real; the launcher wave has since removed it. Remaining launcher work is L-M4…L-M7 (§8), not L-M0…L-M3. |
| C6 | E-M12: the loader's `readlink("/proc/self/exe")` is the only `/proc/self/exe` | It is also emitted in **generated C**: `cli/src/mods.rs:225` (the mod-marker snippet, declarations at `:256`) reads it for the executable folder. `cli/src/cc.rs:1200-1201` is the loader. | Both need `_NSGetExecutablePath`/`dladdr`. `mods.rs` is the easier miss: it only builds on non-Windows (`if !cfg!(windows)` at `:221`). |
| C7 | E-M14: engine packaging is S | `scripts/package_engine.py:68-69` rejects arm64 on anything but Linux; `:79-84` also chooses `.a` names for Linux and `.lib` for everything else, so a macOS run would look for `nxfront.lib`; `release.yml:28-30,103` builds only Windows and Ubuntu; `scripts/build/build.ps1` is a Windows PowerShell script whose cargo lines (`:60-78`) target Windows hosts. | Packaging, CI and a macOS build script are three separate changes. E-M14 is **L**, not S. D-M9 already says `package_engine.py --platform macos` is the sole producer, but it needs a macOS branch for the archive, `.a` names and the ICD/loader payload. |
| C8 | E-M1: "engine crates build for aarch64-apple-darwin" with a manifest change | `src/os/build.rs` has Linux (`:18-21`) and web (`:26-27`) branches and otherwise falls through to the **Windows `third_party/` PE archives** (`:29-47`). A macOS build links PE objects today. | The phase must first choose **Apple clang/Xcode CLT vs a bundled LLVM**, and decide codecs (D-M7: AVFoundation, no FFmpeg by default). Until then `build.rs` should fail by name on macOS, not link PE files. |
| C9 | E-M1/finding 9: `std::arch` host intrinsics are a port blocker (`runtime/src/interp/fp.rs`, `os/src/media/crt.rs`, `cli/src/main.rs`) | `fp.rs:120-149` is correctly guarded by `target_arch = "x86_64"`; `crt.rs` is only compiled under `target_env = "msvc"` (`os/src/media/mod.rs:7-8`); `cli/src/main.rs:864-878` is guarded by `target_arch`. | This is **not** a compile blocker. The real residue is semantic: the doctor's x86-64-v3 check fails under Rosetta (`:864-870`), and `MARCH` (`cli/src/cc.rs:44-48`) is a Linux arm64 flag string, not a Darwin one. |
| C10 | E-M13: the shader tool needs only `build_dmsh_xlate.sh` | `src/shaders/src/xlate.rs:30-40` lowers child priority only on Linux; `:85-90` is `#[cfg(not(windows))]` and therefore pushes `build/tools/dmsh_xlate-linux` on macOS; `src/shaders/Cargo.toml:32-33` has a Linux-only `libc` block. | macOS needs a priority arm (QoS or a no-op) and a Darwin tool path; the Linux dep block must not be broadened blindly. |
| C11 | APFS is case-insensitive; affects RomFS/library lookup and content hashing | The in-package RomFS is byte-exact: `translator/src/package/romfs.rs:406-419` binary-searches `name.as_bytes()`. Extraction already refuses case twins (`translator/src/package/extract.rs:6,:44`) and also treats names as Windows-safe. Build content keys hash **bytes** (`cli/src/cc.rs:713`, `cli/src/pipeline.rs:2376-2381`), so they are unaffected. | The real exposure is **host-backed** trees (extracted `romfs/`, save folders, SD-card mounts): APFS case-insensitivity and NFC/NFD normalization can make a guest path resolve to the wrong file or collide. Add an APFS contract test; do not change the hash code. |
| C12 | Entitlements: none needed; library validation "passes without …" | No JIT is correct (AOT). The **launcher never loads a game dylib**: it spawns the built `<game>.app` as a child process; the loader inside the app loads its sibling `_code.dylib` (`cli/src/cc.rs:1198-1222`). The game dylib is loaded only by its own freshly built, local, ad-hoc-signed loader. | Hardened-runtime **library validation never applies between the launcher and the game**. Do not require same-team signing of the game dylib and do not add `disable-library-validation`; Developer ID/notarization is an optional distribution step for the launcher `.app` only. |
| C13 | Scope was implicit in Appendix A | `Cargo.toml:2` includes the 3DS lanes; `:5` excludes `src/oracle`; web is `cfg(target_os="emscripten")` in `runtime/src/lib.rs:20`, `os/src/lib.rs:34`, `graphics/src/lib.rs:18`. | `oracle`, the 3DS crates (`cia3ds`, `front3ds`, `os3ds`, `runtime3ds`, `translator3ds`) and the web build are **out of scope**; their Windows/Linux/web behaviour must not change. This is D-M1. |
| C14 | CI: add a macOS job | `.github/workflows/ci.yml` has windows (`:45`), ubuntu (`:101`) and ubuntu-arm (`:198`); `launcher.yml:36` is `[windows-latest, ubuntu-24.04]`; `release.yml:28,103,178` names only Windows/Linux assets. | Add `macos-14`, Developer ID + `notarytool` secrets (release only), macOS asset names, and record where the **Vulkan-on-Metal** loader/ICD comes from. This is D-M10. |
| C15 | Docs bookkeeping names `docs/PORT_MAP.tsv` *(docs/46: misattributed — Part 1 names the root `PORT_MAP.tsv`, 40:54/40:388)* | There is no `docs/PORT_MAP.tsv`; the file is `PORT_MAP.tsv` at the repo root (4085 lines). `docs/env_switches.tsv` exists (401 lines). | Update `docs/PORT_PLAN.md`, `docs/INTERFACES.md`, `docs/DECISIONS.md`, root `PORT_MAP.tsv`, `docs/env_switches.tsv` and the launcher checklist. D-M11 records this. |
| C16 | E-M11: `scripts/play.py` only needs an AF_UNIX branch | `play.py:119-157` hard-codes `\\.\pipe\nxrs_ctl_%d`; `:74-75` kills with `taskkill /PID … /T /F`; `:190` expects `<name>.exe`; the usage text says `py`. | macOS needs AF_UNIX with the engine's path rule, `os.killpg`/`SIGTERM`, an empty suffix, and `python3` in the usage. |


Two Part 1 claims that **do** hold and are not in the table: the non-Windows/Linux graphics path already falls back to
use-sync (`graphics/src/vk/mem.rs:932-934`), so E-M6 phase 1 is free; and `runtime/src/asm.rs` differs from Linux
aarch64 only in Mach-O naming/directives, so the AAPCS64 instruction sequences can be shared.

## 4. Full file inventory

**Dispositions.** `portable` = the file stays where it is; at most a `cfg` arm or a broadening of an existing Unix
arm (no new backend file). `new macos.rs sibling` = a new file/module beside the Windows/Linux one. `rewrite` = the
existing file's structure changes (event-loop ownership, surface, capture, build layout, an instruction-sequence
arm). `out of scope` = the lane is declared out (D-M1) or the feature is hidden with a reason if its host backend
cannot exist.
**Risk** is port risk: S = mechanical, M = a backend with a known API mapping, L = architectural or multi-file.
**Part 1**: `cited` = named and substantially right, `missing` = not named, `wrong` = named but materially wrong.

### 4.1 Extended surface: files the six-pattern census cannot see

These fifteen have no host token inside; they are selected by a cfg-gated `mod`/`#[path]`/`include!`. They are the
blind spot that made Part 1's "16 vs 118" understate the work. Sites are 0 by definition; the audit script checks
membership, not a count.

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/runtime/src/linux.rs` | 0 | Linux platform layer: fixed reservations, `userfaultfd`, faults, threads, affinity | new macos.rs sibling | P2-M2 | L | cited |
| `src/front/src/window_linux.rs` | 0 | winit game window (X11/Wayland) on a worker thread | rewrite | P2-M7 | L | cited |
| `src/front/src/window_macos.rs` | 0 | winit game window (AppKit) on the main thread, CAMetalLayer | rewrite | P2-M7 | L | missing |
| `src/os/src/desk.rs` | 0 | Linux desktop dialogs via zenity/kdialog/xdg-open | rewrite (NSAlert/`open`/osascript) | P2-M8 | M | missing |
| `src/os/src/media/ff.rs` | 0 | Linux H.264/AAC over FFmpeg's libavcodec | out of scope (AVFoundation replaces it) | P2-M10 | L | missing |
| `src/front/src/rec_linux.rs` | 0 | F7 writer via the `ffmpeg` command line | out of scope (AVFoundation replaces it) | P2-M9 | L | missing |
| `src/front/src/rec_macos.rs` | 0 | F7 writer on macOS: an honest refusal until AVFoundation lands | new macos.rs sibling | P2-M9 | M | missing |
| `src/os/src/media/crt.rs` | 0 | MinGW runtime shims, compiled only under `target_env = "msvc"` | out of scope (never macOS) | — | S | missing |
| `src/os/src/media/webcodec.rs` | 0 | WebCodecs H.264 for the web build | out of scope (web) | — | S | missing |
| `src/os/src/web/mod.rs` | 0 | Web data/save I/O | out of scope (web) | — | S | missing |
| `src/runtime/src/web.rs` | 0 | Web linear-memory map | out of scope (web) | — | S | missing |
| `src/graphics/src/web/mod.rs` | 0 | WebGPU backend | out of scope (web) | — | S | missing |
| `src/os/src/desk_macos.rs` | 0 | macOS desktop dialogs via `osascript`/`open` | portable | P2-M8 | S | missing |
| `src/os/src/media/macos.rs` | 0 | VideoToolbox/AudioToolbox H.264/AAC (refuses until wired) | new macos.rs sibling | P2-M10 | L | missing |
| `src/os/src/media/opus_macos.rs` | 0 | libopus refuse-by-name sibling (no libopus on macOS) | new macos.rs sibling | P2-M10 | S | missing |
| `src/os/src/media/vpx_macos.rs` | 0 | libvpx refuse-by-name sibling (no libvpx on macOS) | new macos.rs sibling | P2-M10 | S | missing |
| `src/os/src/media/av1_macos.rs` | 0 | dav1d refuse-by-name sibling (no dav1d on macOS) | new macos.rs sibling | P2-M10 | S | missing |
| `src/runtime/src/macos.rs` | 0 | Mach memory, faults, threads, process cap | new macos.rs sibling | P2-M2 | L | missing |
| `src/launcher/src/services/platform/linux_process.rs` | 0 | Launcher process layer on Linux | portable | L-M4 | S | missing |
| `src/launcher/src/services/platform/macos_process.rs` | 0 | Launcher process layer on macOS (landed at `68f4ad0`) | portable | L-M1 | S | missing |

### 4.2 runtime (15 files, 163 sites)

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/runtime/src/asm.rs` | 3 | Machine-code boundary (Win64, SysV, AAPCS64, Mach-O) | rewrite | P2-M3 | L | cited |
| `src/runtime/src/boundary.rs` | 1 | Rust side of the generated-code boundary; no panic crosses | portable | P2-M1 | S | missing |
| `src/runtime/src/cpu.rs` | 1 | Guest CPU state ABI mirror of `cpu.h` | portable | P2-M1 | S | missing |
| `src/runtime/src/fault.rs` | 23 | Crash reporter: SEH/sigaction/Mach thread state, guest report, minidump | rewrite | P2-M2 | L | cited |
| `src/runtime/src/fiber.rs` | 8 | `nn::os` fibers with a custom context switch | rewrite | P2-M4 | L | cited |
| `src/runtime/src/hostprof.rs` | 20 | Host sampling profiler (`NXRS_HOST_PROF`) | new macos.rs sibling | P2-M4 | M | missing |
| `src/runtime/src/lib.rs` | 5 | Module gates (`linux`/`macos`/`web`, `sys` alias) | portable | P2-M1 | S | missing |
| `src/runtime/src/mem.rs` | 37 | Guest memory: reserve/commit/decommit/protect/write-watch | new macos.rs sibling | P2-M2 | L | cited |
| `src/runtime/src/process.rs` | 6 | Loader-to-run: claim space, load modules, bind, start | rewrite | P2-M2 | M | cited |
| `src/runtime/src/profile.rs` | 22 | Guest CPU profiler: suspend/sample/resume | rewrite | P2-M4 | M | cited |
| `src/runtime/src/rt.rs` | 5 | Runtime services, logging, fatal, backtrace | portable | P2-M1 | S | missing |
| `src/runtime/src/a32/code.rs` | 7 | 32-bit module code libraries | portable | P2-M2 | S | cited |
| `src/runtime/src/a32/mod.rs` | 2 | the A32 process: `Space::a32` reserved at the guest addresses; macOS backs the map instead (R19) | portable | P2-M2 | S | cited |
| `src/runtime/src/bin/low4g_probe.rs` | 5 | Low-4GiB address-space probe tool | portable | P2-M2 | S | missing |
| `src/runtime/src/bin/nxrt_dev.rs` | 1 | Development build glue and homebrew tests | portable | P2-M1 | S | missing |
| `src/runtime/src/interp/mod.rs` | 1 | Interpreter trampoline (`nxrt_interp_owner`) | rewrite | P2-M3 | M | missing |

### 4.3 os (34 files, 239 sites)

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/os/src/boot.rs` | 4 | Game process entry, data/save directory setup | rewrite | P2-M13 | M | missing |
| `src/os/src/cheats.rs` | 3 | Atmosphère cheat VM | portable | P2-M1 | S | missing |
| `src/os/src/guest.rs` | 2 | Guest memory and argument helpers for host functions | portable | P2-M1 | S | missing |
| `src/os/src/hle32.rs` | 5 | 32-bit host-function entry points | portable | P2-M2 | S | missing |
| `src/os/src/input/hidio.rs` | 28 | Raw HID: SetupAPI (Windows), hidraw (Linux), macOS refusal pending IOHID | new macos.rs sibling (IOHIDManager) | P2-M11 | L | missing |
| `src/os/src/input/mod.rs` | 1 | Controller discovery, slots, input thread | rewrite | P2-M11 | L | missing |
| `src/os/src/input/switch2_ble.rs` | 27 | Switch 2 pads over BLE (WinRT); macOS refusal pending CoreBluetooth | new macos.rs sibling (CoreBluetooth) | P2-M11 | L | missing |
| `src/os/src/input/web.rs` | 2 | Page keyboard/gamepads | out of scope (web) | — | S | missing |
| `src/os/src/input/winmm.rs` | 15 | WinMM joysticks; SDL2 on Linux; macOS refusal | new macos.rs sibling | P2-M11 | M | missing |
| `src/os/src/input/xinput.rs` | 17 | XInput; SDL2 controllers on Linux; macOS refusal pending GameController | new macos.rs sibling (GameController) | P2-M11 | L | missing |
| `src/os/src/lib.rs` | 3 | Module gates (`desk` Linux/macOS, `web`) | portable | P2-M1 | S | missing |
| `src/os/src/media/av1.rs` | 2 | dav1d AV1 decoder | rewrite (build/link) | P2-M10 | M | missing |
| `src/os/src/media/mf.rs` | 6 | Media Foundation H.264/AAC | new macos.rs sibling (VideoToolbox) | P2-M10 | L | missing |
| `src/os/src/media/mic.rs` | 1 | `cpal` capture device | portable | P2-M10 | S | missing |
| `src/os/src/media/mod.rs` | 10 | Media backend gates (VideoToolbox arm added; opus/vpx/av1 refuse-by-name siblings on macOS) | rewrite | P2-M10 | S | missing |
| `src/os/src/media/opus.rs` | 2 | libopus decoder | portable | P2-M10 | S | missing |
| `src/os/src/media/sink.rs` | 3 | `cpal` output, mixing and pacing | portable | P2-M10 | S | missing |
| `src/os/src/media/vpx.rs` | 1 | libvpx VP8/VP9 decoders | rewrite (build/link) | P2-M10 | M | missing |
| `src/os/src/mem.rs` | 11 | Process heap served on the runtime's space | new macos.rs sibling | P2-M2 | M | missing |
| `src/os/src/mods.rs` | 3 | Runtime mod switches (`mods.tsv`) | portable | P2-M1 | S | missing |
| `src/os/src/nvn/mod.rs` | 1 | NVN bootstrap binding to graphics | portable | P2-M1 | S | missing |
| `src/os/src/services/fs.rs` | 12 | `nn::fs`: mounts, save transactions, host folders | rewrite | P2-M13 | L | missing |
| `src/os/src/services/fsp.rs` | 5 | `fsp-srv` host file service | rewrite | P2-M13 | M | missing |
| `src/os/src/services/misc.rs` | 1 | Vsync thread and remaining SDK calls | portable | P2-M1 | S | missing |
| `src/os/src/services/movie.rs` | 1 | SDK movie decoder (H.264/AAC/Vorbis) | rewrite | P2-M10 | L | missing |
| `src/os/src/services/codec_video.rs` | 1 | the macOS codec refusals' test (vp9-as-ffmpeg refuses by name) | portable (c3d8599, 3ba8ae1) | P2-M10 | S | cited |
| `src/os/src/services/notice.rs` | 4 | Error applet and offline page | rewrite | P2-M8 | M | missing |
| `src/os/src/services/oe.rs` | 1 | `oe::ExecuteProgram` / relaunch: the successor's loader (macOS resolves it inside `<name>_p<N>.app`, R17) | portable | P2-M13 | S | missing |
| `src/os/src/services/swkbd.rs` | 10 | Software keyboard (`nn::swkbd`) | rewrite | P2-M8 | M | missing |
| `src/os/src/services/system.rs` | 5 | `psm` battery/charger, hostname | new macos.rs sibling (IOKit) | P2-M11 | M | missing |
| `src/os/src/services/time.rs` | 3 | `nn::time` clocks and calendar | new macos.rs sibling | P2-M2 | S | missing |
| `src/os/src/services/vi.rs` | 2 | Display/layer objects for NVN | portable | P2-M5 | S | missing |
| `src/os/src/ui.rs` | 9 | Controller-support prompt, Home-quit, user picker | rewrite | P2-M8 | L | missing |
| `src/os/src/webdata.rs` | 1 | Web data folder reader | out of scope (web) | — | S | missing |
| `src/os/src/wwatch.rs` | 16 | Debug write watch (`wpage`/`wtrace`), `arm`/`disarm` strings | new macos.rs sibling | P2-M6 | M | missing |
| `src/os/third_party/renhdrum/src/ipc.rs` | 5 | HD-rumble shared-memory protocol | portable | P2-M11 | S | missing |
| `src/os/third_party/renhdrum/src/dualsense/opus_codec.rs` | 1 | Switch 2 DualSense Bluetooth haptics' Opus encoder (refused on macOS, which links no libopus) | portable | P2-M11 | S | missing |

### 4.4 graphics (26 files, 227 sites)

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/graphics/src/host_window.rs` | 4 | Fallback host window: winit event loop on a worker (macOS refuses by name) | rewrite | P2-M7 | M | wrong |
| `src/graphics/src/lib.rs` | 2 | Module gates (`nvn`, `tex`, `vk`, `web`) | portable | P2-M1 | S | missing |
| `src/graphics/src/nvn/abi32.rs` | 2 | NVN wrappers for an AArch32 caller | portable | P2-M2 | S | missing |
| `src/graphics/src/nvn/vpool.rs` | 4 | Virtual pool backing (VirtualAlloc / mmap) | new macos.rs sibling | P2-M5 | M | missing |
| `src/graphics/src/tex/astc_cache.rs` | 6 | ASTC→BC7 append-only disk cache | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/capture.rs` | 8 | Frame capture and replay | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/census.rs` | 11 | Committed-memory census by owner | new macos.rs sibling (`mach_vm_region`) | P2-M5 | M | missing |
| `src/graphics/src/vk/chain_trace.rs` | 2 | Frame-chain trace | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/device.rs` | 5 | Instance, physical/logical device, required features | rewrite | P2-M5 | L | cited |
| `src/graphics/src/vk/image.rs` | 2 | NVN textures as Vulkan images | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/lazy.rs` | 23 | GPU write-back on demand | rewrite | P2-M6 | M | missing |
| `src/graphics/src/vk/live.rs` | 4 | Live shader translation | portable | P2-M12 | S | missing |
| `src/graphics/src/vk/mem.rs` | 65 | NVN pools, placement, write watch | rewrite | P2-M6 | L | cited |
| `src/graphics/src/vk/mod.rs` | 6 | Backend module map; physical-memory total per host | portable | P2-M1 | S | missing |
| `src/graphics/src/vk/pcache.rs` | 5 | Incremental pipeline cache on disk | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/perf.rs` | 6 | Replay counters and frame telemetry | new macos.rs sibling (`proc_pid_rusage`) | P2-M5 | S | missing |
| `src/graphics/src/vk/pipe.rs` | 12 | Graphic/compute pipelines | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/present.rs` | 17 | Surface creation and present pacing (Metal surface on macOS) | rewrite | P2-M5 | L | cited |
| `src/graphics/src/vk/queue.rs` | 2 | Timeline-semaphore submissions | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/rtclass.rs` | 9 | Real-time thread class of frame threads | new macos.rs sibling (`THREAD_TIME_CONSTRAINT_POLICY`) | P2-M4 | M | missing |
| `src/graphics/src/vk/screen.rs` | 6 | Screen refresh matched to frame rate | new macos.rs sibling (`CVDisplayLink`) | P2-M5 | S | missing |
| `src/graphics/src/vk/seal.rs` | 14 | Sealed pools and chunk tracking | rewrite | P2-M6 | M | missing |
| `src/graphics/src/vk/shader.rs` | 7 | Translated SPIR-V library | portable | P2-M12 | S | missing |
| `src/graphics/src/vk/submission_safety.rs` | 2 | CPU-only submission ownership | portable | P2-M5 | S | missing |
| `src/graphics/src/vk/vmstacks.rs` | 1 | Windows VM-commit stack diagnostic | portable (no-op on macOS) | P2-M5 | S | missing |
| `src/graphics/tests/common/mod.rs` | 6 | Shared GPU test device and guest-like memory | portable | P2-M5 | S | missing |

### 4.5 front (9 files, 132 sites)

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/front/src/capture.rs` | 18 | Screenshots: `PrintWindow`/BitBlt (Win), read-back (Linux) | rewrite | P2-M9 | M | missing |
| `src/front/src/ctl.rs` | 21 | Control channel: named pipe (Win), AF_UNIX (Linux) | new macos.rs sibling | P2-M13 | M | cited |
| `src/front/src/help.rs` | 26 | F1 help and controls page | rewrite | P2-M8 | M | missing |
| `src/front/src/lib.rs` | 21 | `nxfront_main`, `nxfront32_main`, `start`, window module selection | rewrite | P2-M7 | L | cited |
| `src/front/src/lsfg.rs` | 6 | Frame generation via the player's `Lossless.dll` | out of scope (hide with reason) | P2-M9 | S | missing |
| `src/front/src/metrics.rs` | 11 | Per-second CSV metrics (CPU, private memory) | new macos.rs sibling | P2-M9 | S | missing |
| `src/front/src/rec.rs` | 15 | F7 video recording | rewrite | P2-M9 | L | missing |
| `src/front/src/screen_window.rs` | 4 | 3DS split-screen second window (Win32) | out of scope (3DS) | — | S | missing |
| `src/front/src/window.rs` | 14 | Win32 game window and its message loop | new macos.rs sibling | P2-M7 | L | missing |

### 4.6 cli, shaders, translator (7 files, 22 sites)

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/cli/src/cc.rs` | 5 | C compile, object cache, link, emitted loaders | rewrite | P2-M12 | L | cited |
| `src/cli/src/main.rs` | 8 | `nxrs-build` verbs and `doctor` | rewrite | P2-M12 | M | cited |
| `src/cli/src/mods.rs` | 3 | Generated mod-marker C (contains `/proc/self/exe`; `_NSGetExecutablePath` on macOS) | rewrite | P2-M12 | S | missing |
| `src/cli/src/pipeline.rs` | 4 | Build layout: loader/data/module suffixes; the `.app` bundle and codesign on macOS | rewrite | P2-M12 | M | cited |
| `src/cli/src/priority.rs` | 5 | Build process below normal priority | new macos.rs sibling (QoS) | P2-M12 | S | missing |
| `src/shaders/src/xlate.rs` | 5 | `dmsh_xlate` runner, batching, child priority | rewrite | P2-M12 | S | cited |
| `src/translator/src/package/io.rs` | 3 | Positional ranged reads from package files | portable | P2-M1 | S | missing |

### 4.7 launcher (23 files, 92 sites)

The launcher wave landed L-M0…L-M3 at `68f4ad0`; these rows record the state and the residual work, not a plan to redo
it. `docs/41` has the evidence.

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/launcher/src/constants/engine.rs` | 7 | Contract names, build folder, module suffix, game `.app` shape | portable (done) | L-M3 | S | cited |
| `src/launcher/src/model/layout_tests.rs` | 3 | Build-folder layout tests | portable | L-M4 | S | missing |
| `src/launcher/src/model/model_tests.rs` | 1 | Model rules and engine-line tests | portable | L-M4 | S | missing |
| `src/launcher/src/services/browser.rs` | 1 | Finds a Chromium browser for web builds | new macos.rs sibling (`open -a`) | L-M5 | S | missing |
| `src/launcher/src/services/font_files.rs` | 8 | System UI/CJK/mono font paths | portable (done) | L-M2 | S | cited |
| `src/launcher/src/services/platform/mod.rs` | 20 | Platform selection by `target_os` | portable (done) | L-M1 | S | wrong |
| `src/launcher/src/model/game.rs` | 2 | Game artifact/executable resolution (the `.app` inner binary) | portable (launcher wave) | L-M4 | S | missing |
| `src/launcher/src/services/build_paths.rs` | 6 | Build folders and the game `.app` path | portable (launcher wave) | L-M4 | S | missing |
| `src/launcher/src/services/data_dir.rs` | 2 | `~/Library/Application Support/nxrs` and the Qt-style data folder | portable (launcher wave) | L-M3 | S | missing |
| `src/launcher/src/services/library_ops.rs` | 1 | Library read/write and the Qt format | portable (launcher wave) | L-M4 | S | missing |
| `src/launcher/src/services/platform/windows_caption.rs` | 4 | Windows client-drawn caption | portable (Windows-only) | L-M2 | S | missing |
| `src/launcher/src/services/platform/windows_caption/messages.rs` | 7 | Caption window procedure and hit test | portable (Windows-only) | L-M2 | S | missing |
| `src/launcher/src/services/platform/windows_caption/regions.rs` | 1 | Caption part rectangles | portable (Windows-only) | L-M2 | S | missing |
| `src/launcher/src/services/platform/windows_process.rs` | 5 | Windows process lookup and close | portable (Windows-only) | L-M1 | S | missing |
| `src/launcher/src/services/platform/windows_registry.rs` | 1 | One registry value (default browser) | portable (Windows-only) | L-M1 | S | missing |
| `src/launcher/src/services/platform/windows_tree.rs` | 8 | Job object around an engine run | portable (Windows-only) | L-M1 | S | missing |
| `src/launcher/src/ui/chrome/caption.rs` | 7 | Caption buttons and window state | portable (done) | L-M2 | S | missing |
| `src/launcher/src/ui/chrome/title_bar.rs` | 1 | Title bar row and wordmark | portable (done) | L-M2 | S | cited |
| `src/launcher/src/ui/shell.rs` | 2 | Main window layout | portable | L-M2 | S | missing |
| `src/launcher/src/ui/title_bar_install.rs` | 1 | Caption takeover (no-op on macOS) | portable (done) | L-M2 | S | cited |
| `src/launcher/tests/common/mod.rs` | 1 | Test fixtures and fake engine | portable | L-M1 | S | missing |
| `src/launcher/tests/migrate.rs` | 2 | `--migrate-builds` test | portable | L-M4 | S | missing |
| `src/launcher/tests/ui_scaffold.rs` | 1 | Dialog scaffold test | portable | L-M2 | S | missing |

### 4.8 Other lanes (8 files, 42 sites) — out of scope by D-M1

| Path | Sites | Purpose | Disposition | Phase | Risk | Part 1 |
|---|---|---|---|---|---|---|
| `src/cia3ds/src/source.rs` | 3 | CIA decrypt-on-read source | out of scope (3DS) | — | S | missing |
| `src/front3ds/src/lib.rs` | 1 | the 3DS game's entry: a macOS arm (the boot on a worker beside the AppKit event loop) | out of scope (3DS), builds on macOS now | — | S | cited |
| `src/front3ds/src/present.rs` | 13 | 3DS present and fault captures (macOS: the software present onto the window's layer) | out of scope (3DS), builds on macOS now | — | S | cited |
| `src/os3ds/src/bin/boot3ds_os.rs` | 1 | 3DS headless harness | out of scope (3DS) | — | S | missing |
| `src/os3ds/src/bin/window/present.rs` | 5 | 3DS windowed harness | out of scope (3DS) | — | S | missing |
| `src/runtime3ds/src/dispatch.rs` | 8 | 3DS DLL tables and dispatch (macOS: dlopen/dlsym and RTLD_DEFAULT for the exe-linked tables, R19's 3DS run) | out of scope (3DS), runs on macOS now | — | S | cited |
| `src/gpu3ds/src/vk.rs` | 2 | the 3DS GPU's Vulkan: the loader search, the portability driver and the device fallback (R19's 3DS run) | out of scope (3DS), runs on macOS now | — | S | cited |
| `src/runtime3ds/src/mem.rs` | 10 | 3DS 32-bit guest memory | out of scope (3DS) | — | S | missing |
| `src/translator3ds/src/compile.rs` | 5 | 3DS C compile/link | out of scope (3DS) | — | S | missing |
| `src/oracle/src/main.rs` | 1 | T-lane oracle (dynarmic) | out of scope (developer tool) | — | S | missing |

## 5. Feature inventory

Every user-facing capability the brief names, plus the ones the census exposed. "Today" is the current host backend;
the owning files are the ones a macOS change actually touches.

| Capability | Today | macOS disposition | Owning files | Phase | Risk |
|---|---|---|---|---|---|
| Screenshots (F3 window, F8 full-res) | Win32 `PrintWindow`/`BitBlt` (`capture.rs:69`); Linux reads the presented picture back (`:198-217`) | Reuse the Linux read-back; no screen-recording permission, no `CGWindowListCreateImage` (obsoleted in macOS 15). Retina is 2×: points vs pixels. | `front/src/capture.rs`, `graphics/src/vk/shot*` | P2-M9 | M |
| Fault captures (`NXGFX_FAULT_SHOTS`) | graphics' present read-back (`vk/shot/fault.rs:50-62`) | Portable; only the output folder and PNG writer change | `graphics/src/vk/shot/fault.rs`, `front3ds/src/present.rs` | P2-M9 | S |
| F7 video recording | Media Foundation sink writer (`rec.rs:136-307`); Linux spawns `ffmpeg` (`rec_linux.rs:1-8`) | New `rec_macos.rs`: `AVAssetWriter` + VideoToolbox for H.264, AAC audio; or hide F7 with a reason. Never ship FFmpeg by default (D-M7). | `front/src/rec.rs`, `front/src/rec_linux.rs` | P2-M9 | L |
| Desktop dialogs / file pickers | zenity/kdialog/xdg-open (`desk.rs:1-8`) | `NSAlert`/`NSOpenPanel`, `open`, `osascript` fallback; same "no tool → log, don't fake" rule | `os/src/desk.rs`, `front/src/help.rs`, `os/src/services/{swkbd,notice}.rs`, `os/src/ui.rs` | P2-M8 | M |
| Menu bar | Game window has no menu bar; launcher draws in-window File/Game/Keys/View/Help (`title_bar.rs`) | Keep the shared in-window menus. Native `NSMenu` is optional; if added, it is main-thread and must not duplicate shortcuts. **2026-12-11 (owner, FPS-MENU): the game window has one native menu, `Frame Rate` (Native / 30 / 60, 120 with `fps_max 120`), appended to winit's main menu on the main thread, no key equivalents; `docs/waves/FPS-MENU.md`.** | launcher `ui/chrome/title_bar.rs`, `ui/shell.rs`; game window `front/adapter/menu.m`, `front/src/menu_macos.rs` | L-M5 | S |
| Keyboard/mouse mapping | Physical keys → Windows VK codes (`window_linux.rs:258-335`); mouse as right stick (`keys.rs`) | Portable mapping. **Cmd vs Ctrl**: `Super`/Command is unmapped today (only Ctrl at `:334`), so Ctrl stays the controller modifier; Command is left to the system. Offer `cmd_as_ctrl` only if a title needs it. | `front/src/{keys.rs,window_macos.rs}` | P2-M11 | S |
| Controllers: GameController / IOHID / CoreBluetooth | XInput + HID (Win), SDL2 + hidraw (Linux), WinRT BLE (`switch2_ble.rs`) | GameController first (Xbox/PS/Switch Pro), IOHIDManager for raw hidraw-equivalent reports, CoreBluetooth for Switch 2 pads. Keep the `PADS` interface. | `os/src/input/{mod,xinput,hidio,winmm,switch2_ble}.rs` | P2-M11 | L |
| Rumble / motion | HD rumble over HID output reports (`rumble.rs`), fusion in `motion.rs`, protocol in `renhdrum` | GameController haptics for standard pads; IOHID output report for HD rumble; motion from GameController/IOHID. `renhdrum` is portable. | `os/src/input/{rumble,motion}.rs`, `os/third_party/renhdrum` | P2-M11 | M |
| Audio out + mic | `cpal` WASAPI/ALSA (`media/sink.rs`, `media/mic.rs`) | `cpal`'s CoreAudio backend is expected to need nothing; verify device names, 48 kHz resampling, and the pre-slowdown tap. | `os/src/media/{sink,mic}.rs` | P2-M10 | S |
| Movie playback | Media Foundation H.264/AAC (Win), libavcodec (Linux) (`services/movie.rs:169-171`) | VideoToolbox H.264/HEVC + AudioToolbox AAC via a new `media/macos.rs` aliased as `mf`; VP9/AV1 are not system codecs — refuse by name. | `os/src/services/movie.rs`, `os/src/media/{mod,mf,ff}.rs` | P2-M10 | L |
| HID service | `services/hid.rs` publishes pads from `input` | Portable: it consumes the input layer's slots; no host API of its own. | `os/src/services/hid.rs`, `os/src/input/mod.rs` | P2-M11 | S |
| BSD sockets / net | Deliberately offline: no host socket is opened (`socket.rs:1-8`); loopback UDP and eventfds only | No `SO_NOSIGPIPE`/`MSG_NOSIGNAL` work today (grep finds neither). If host sockets are ever added, Darwin has `SO_NOSIGPIPE`. | `os/src/services/{socket,net}.rs` | P2-M13 | S |
| Save data + filesystem paths | `<data>/save` or `NXOS_SAVE` (`boot.rs:227-251`); transactional `.work`/`.new`/`.old` (`fs.rs:7-15,208-238`) | Same layout; `rename` is atomic on one APFS volume. Add the APFS case/Unicode contract (NFD/NFC) and a case-twin test. | `os/src/services/{fs,fsp}.rs`, `os/src/boot.rs` | P2-M13 | L |
| Control channel | Named pipe (Win), `$XDG_RUNTIME_DIR`/tmp AF_UNIX (Linux) (`ctl.rs:22-30`) | AF_UNIX under `~/Library/Application Support/nxrs` or `/tmp`; `sun_path` is 104 bytes — fall back to a short path and log it. | `front/src/ctl.rs` | P2-M13 | M |
| `play.py` harness | Windows pipe path (`:119-157`), `taskkill` (`:74-75`), `.exe` (`:190`) | AF_UNIX by PID, `os.killpg`, empty suffix, `python3`; report/sheets unchanged. | `scripts/play.py` | P2-M13 | M |
| `nxrs-build doctor` | CPU/toolchain/linker checks (`main.rs:858-996`; the Linux branch is `:932-942`) | Add a macOS toolchain/linker branch; do not claim x86-64-v3 on Apple Silicon; Rosetta must fail the AVX2 check honestly. | `cli/src/main.rs`, `cli/src/cc.rs` | P2-M12 | S |
| CLI verbs | `build`, `update-info`, `dlc`, `doctor`, `contract` (`main.rs:620-626`) | Portable verbs; `build` gains the macOS suffix/link path. | `cli/src/{main,pipeline,cc}.rs` | P2-M12 | M |
| Packaging | `package_engine.py` windows/linux only (`:68-69`) | `--platform macos --arch arm64`: loader, dylib support, shader tool, Vulkan loader + ICD, licence files. | `scripts/package_engine.py`, `release.yml` | P2-M14 | L |
| Crash / minidump reporting | SEH handler + `MiniDumpWriteDump` (`fault.rs:216-255`), launcher panic hook (`platform/mod.rs:81-94`) | `sigaction(SIGSEGV/SIGBUS/SIGILL/SIGFPE)` + `ucontext` `ARM_THREAD_STATE64`; there is no MiniDump API — decide between a text/JSON report + core and a Crashpad-style helper. | `runtime/src/fault.rs`, launcher `platform/mod.rs` | P2-M2 | M |
| Frame generation (LSFG) | Player's `Lossless.dll` (`lsfg.rs:1-12`) | Out of scope: hide with the reason "Lossless Scaling has no macOS build". | `front/src/lsfg.rs` | P2-M9 | S |
| 3DS split screen | Win32 second window (`screen_window.rs:1-20`) | Out of scope (3DS lane); do not build a macOS second window for it. | `front/src/screen_window.rs` | — | S |
| Shader translation | `dmsh_xlate` child process; Linux-only priority and tool path | macOS build of the tool, Darwin path, priority arm. | `shaders/src/xlate.rs`, `shaders/Cargo.toml` | P2-M12 | S |
| Host prompts (controller support, Home-quit, user picker) | Own topmost Win32 window on a thread (`ui.rs:368-390`) | Main-thread `NSWindow`/`NSPanel` or an in-window overlay; the state machines stay portable. | `os/src/ui.rs` | P2-M8 | L |
| Metrics CSV | CPU/private memory per second (`metrics.rs`) | `proc_pid_rusage`/`task_info`; same CSV. | `front/src/metrics.rs` | P2-M9 | S |

## 6. Per-crate deep dive

### 6.1 runtime

- **Memory (`mem.rs` + new `macos.rs`).** `mem.rs` implements each operation twice, `#[cfg(windows)]` and
  `#[cfg(target_os = "linux")]` (`:271-322`), with **no fallback**: a macOS build has no `reserve`, `commit`,
  `written_pages`, etc. Add a `macos` arm that mirrors `linux.rs`'s bookkeeping (`pstate`/`track`/
  `allocation_of`). Reservation is `mach_vm_allocate` with `VM_FLAGS_FIXED` or `mmap` at a hint followed by an
  exact-address check (Darwin has no `MAP_FIXED_NOREPLACE`); decommit is `MADV_FREE_REUSABLE` + `msync` +
  `PROT_NONE`; `written_pages` uses the snapshot compare until P2-M6; `readable` uses `mach_vm_region`.
- **Faults (`fault.rs`).** Windows is `AddVectoredExceptionHandler` (`:289-291`); Linux is `sigaction` (`:296-409`).
  Add `target_os = "macos"` to the Linux-shaped arm but decode `ucontext_t` with `ARM_THREAD_STATE64` (arm64) and
  `x86_THREAD_STATE64` (x86_64). `write_minidump` (`:232-255`) is Windows-only; give macOS a named report format and
  make `NXRT_MINIDUMP=0` still work.
- **asm boundary (`asm.rs`).** Four arms: Win64 (`:65-66`), SysV x86-64 (`:263-264`), AAPCS64 Linux (`:490-491`) and
  the Linux dispatcher (`:709`). Add Mach-O spellings (`_` prefix, `__TEXT,__text`, `.globl`/`.p2align`) and a
  `target_os = "macos"` dispatcher. Keep the instruction sequences identical; the ABI is the same.
- **Fibers (`fiber.rs`).** Linux uses `swapcontext` (`:418-523`) and a per-arch asm save (`:497`). macOS must not use
  `ucontext`; write the arm64 `stp`/`ldp` switch (callee-saved + `sp`) and a small x86_64 one if x86_64 is kept.
- **Profiler (`profile.rs`, `hostprof.rs`).** Windows suspends threads (`:154-160`); Linux samples with `SIGPROF`
  (`:293-313`). For the process's own threads, `thread_suspend`/`thread_get_state` needs no `task_for_pid` privilege;
  otherwise reuse `pthread_kill(SIGPROF)`. `hostprof.rs` samples a host thread; add the same mechanism.
- **Clock, page checks, interpreter trampoline.** `rt.rs:293-343` has Windows, Linux and web `now_ns`/`qpc` and no
  macOS arm; `cheats.rs:749-775`'s `writable` and `guest.rs:250-272`'s `host_readable` have Linux/web/Windows arms
  only; `interp/mod.rs:478-518` has the Win64 trampoline and `:520+` the Linux x86-64 one. These are the small
  `cfg` arms that make a "portable" row non-trivial; the interpreter needs a real arm64 Mach-O arm (P2-M3).
- **Process (`process.rs`).** Linux uses `fork`/`posix_spawn` and `RLIMIT_AS` (`:222+`). macOS: `posix_spawn`,
  `setrlimit`, and `task_info` for the cap. `kernel.rs` has no host cfg and only needs the thread stack size; it is
  not in the 118 but is still a phase file.
- **A32.** `a32/code.rs:140-167` has Windows/not-Windows arms; the low-4 GiB probe (`bin/low4g_probe.rs`) is
  Windows-only. On macOS the low 4 GiB must be reserved before the GPU driver, exactly as `nxfront_main` does for
  64-bit space (`front/src/lib.rs:551-576`).

### 6.2 os

- **Module gates.** `os/src/lib.rs:10-11` compiles `desk` only on Linux; `media/mod.rs:7-22` compiles `crt` (msvc),
  `ff` (Linux) and `webcodec` (web) with no macOS arm. Add `macos` modules and keep the names stable (`use macos as
  mf`, as Linux does with `ff` at `:10-13`).
- **Input.** Every backend has Windows and Linux arms and no macOS fallback: `xinput.rs` (XInput/SDL2),
  `hidio.rs` (SetupAPI/hidraw), `winmm.rs` (WinMM/SDL2), `switch2_ble.rs` (WinRT). A macOS build fails at the
  unresolved `Joy`/`state`/`enumerate` symbols. Add one `input/macos.rs` (or three focused files) implementing the
  same surface with GameController, IOHIDManager and CoreBluetooth; do not cfg-broaden the Linux SDL2 path unless
  SDL2 is an explicit dependency.
- **Media.** `sink.rs`/`mic.rs` are `cpal` and should port; `av1.rs`/`vpx.rs` are linked C libraries and depend on
  `os/build.rs`. `movie.rs` calls `mf` (`:169-171`), so the macOS `mf` alias (VideoToolbox) is the whole movie port.
- **Filesystem.** `fs.rs` documents the save transaction (`:7-15`) and uses `std::fs::rename` (`:217,237-238`).
  `free_space` is Windows/Linux-only (`fsp.rs:230-270`); broaden the `statvfs` arm to `cfg(unix)`. Add the APFS
  contract: case-insensitive lookup and NFD/NFC equivalence for **host-backed** trees; the package RomFS stays
  byte-exact (`romfs.rs:406-419`).
- **Host UI.** `ui.rs` has `linux`/`emscripten`/`windows` `mod window` (`:423,476,485`) and no macOS; `swkbd.rs`
  likewise (`:343,369,379`); `notice.rs` has Linux/Windows branches (`:65,69,127,131`). All three must go through
  the main-thread UI queue (§7).
- **Debug write watch.** `wwatch.rs` needs a macOS arm beside Windows `VirtualProtect` (`:228,236`) and Linux
  (`:290`); `arm`/`disarm` keep returning the human-readable code strings (`:277,312`).

### 6.3 graphics

- **Device.** The instance extension list starts with `win32_surface` unconditionally (`device.rs:236-239`) and adds
  X11/XCB/Wayland on Linux (`:243-248`). Add portability (`VK_KHR_portability_enumeration` +
  `ENUMERATE_PORTABILITY`), `VK_EXT_metal_surface`, and the device's `VK_KHR_portability_subset`. The required
  device set (`:369-373`, depth-clip feature `:494`) is unchanged and is the probe's acceptance list.
- **Present.** `create_surface` has Windows (`:129-135`), Linux (`:137-160`) and web arms; `set_window_raw` handles
  Win32/Xlib/XCB/Wayland (`:73-112`) and ends in `Err("no Vulkan surface for this window")`. Add an AppKit arm that
  creates a `CAMetalLayer` surface through `VK_EXT_metal_surface` (or the driver's MVK entry point) and pass the
  `RawWindowHandle::AppKit` from the main thread.
- **Memory / write watch.** Phase 1 is already correct: `mem.rs:932-934` returns the whole range and `:869-887`
  borrows guest bytes. Phase 2 means implementing `mprotect` + `SIGBUS` and wiring `lazy.rs`/`seal.rs` to it; the
  chunk logic is portable, the arming primitive is not.
- **Threads and display.** `rtclass.rs` is explicitly written for the macOS/iOS time-constraint policy (`:1-9`), so
  the macOS arm is `thread_policy_set(THREAD_TIME_CONSTRAINT_POLICY)` rather than the Windows MMCSS path. `screen.rs`
  has a Windows arm and a no-op `not(windows)`; add `CVDisplayLink` if the refresh match matters.
- **Diagnostics.** `census.rs` (`:72-102,176-250`) and `perf.rs` read process memory/CPU through Windows or `/proc`;
  add `mach_vm_region`/`proc_pid_rusage`. `vmstacks.rs` is Windows-only and correctly no-ops elsewhere.
- **vpool.** `nvn/vpool.rs:60-74` reserves with `VirtualAlloc` or `mmap`; add the `mach_vm` arm so virtual pools do
  not collide with the fixed guest map.

### 6.4 front

- **Window ownership** is the architectural item (§7). `front/src/lib.rs:20-26` selects `window.rs` on Windows and
  `window_linux.rs` on Linux; there is **no macOS `window` module at all**, so `front` does not compile. Add
  `#[cfg(target_os = "macos")] #[path = "window_macos.rs"] pub mod window;` and make its `open` a main-thread
  runner, not a spawn.
- **Entry.** `nxfront_main` claims fixed regions, calls `start()` (which opens the window on a worker and waits),
  then runs `nxos_main_with` on the calling thread (`front/src/lib.rs:551-576`). Invert that on macOS: the calling
  thread is the event loop; the guest main moves to a worker with a 16 MB stack.
- **`front_loop`.** It is a worker thread (`:545-548`) that updates the window title/state/cursor; on macOS those
  calls must be posted to the main thread. Enumerate them when writing `window_macos.rs`.
- **Capture / record.** `capture.rs` already has a Linux read-back path (`:198-217`); reuse it and add a macOS
  `stamp` (`libc::localtime_r` works). `rec.rs` needs a macOS `Writer`; if it is hidden, F7 must say why.
- **Control.** `ctl.rs` adds a macOS `socket_path` and `serve` beside the Linux one (`:22-30,52-60`); the protocol
  and the `nxconfig::ctl` registry are portable.
- **Metrics.** `metrics.rs` samples CPU/private memory; use `proc_pid_rusage` and keep the CSV columns.

### 6.5 cli, shaders, translator, config/profiles

- **Codegen.** `cc.rs` has three targets and no Darwin one: `target()` returns `TARGET` (MSVC) on macOS
  (`:247-256`). Add `TARGET_MACOS`, a per-target `MARCH` (`-mcpu=apple-m1` or an Apple-clang-accepted
  `-march`), `-dynamiclib` + `-install_name @rpath/<name>_code.dylib`, and the framework list. `pipeline.rs` picks
  the suffix with `cfg!(target_os = "linux")` and otherwise `.exe`/`.dll` (`:1885-1888`); make that data-driven from
  one `MODULE_SUFFIX` (the launcher already has the `_code.dylib` arm at `constants/engine.rs:86-87`).
- **Generated C.** `cc.rs:1200` is the loader's `/proc/self/exe`; `mods.rs:225` is the same read inside generated
  mod-marker C. Both need `_NSGetExecutablePath` (`<mach-o/dyld.h>`) and a Darwin include/declaration block.
- **Doctor.** `main.rs:858-996` (the Linux branch is `:932-942`) prints Linux/MSVC toolchain text and an x86-64-v3 check; add a macOS branch
  (Apple clang, `ld64`/`lld`, Metal frameworks) and do not pass the AVX2 check under Rosetta.
- **Priority and shader tool.** `priority.rs` and `xlate.rs:30-40` use `setpriority`; that call exists on Darwin, so
  broadening the arm to `cfg(unix)` is the minimal change. `xlate.rs:85-90` must stop choosing `dmsh_xlate-linux` on
  macOS; add the Darwin tool path and update `shaders/Cargo.toml:32-33`.
- **Translator/config/profiles.** No host gate in `src/config` or `src/profiles`; they are portable. The one
  translator change is semantic, not a cfg: `extract.rs:44` already rejects case twins for Windows folders; macOS
  needs the same check for APFS, plus an NFD/NFC lookup test.

## 7. The main-thread event loop (the biggest architectural change)

**The fact.** `front/src/window_linux.rs:599-622` opens the window on a named worker thread and calls
`EventLoop::builder().with_any_thread(true).build()` (`:606`). `graphics/src/host_window.rs:148-171` does the same
(`:157`). Both are illegal on macOS: winit's AppKit backend panics with **"on macOS, `EventLoop` must be created on
the main thread!"** (winit 0.30.13, `src/platform_impl/macos/event_loop.rs:221` — a dependency cite into the cargo
registry copy, not this repo). `with_any_thread` is not even in
the macOS builder API — it exists only in the X11, Windows and Wayland extension traits (winit
`src/platform/{x11,windows,wayland}.rs`), so `window_linux.rs:17`'s unconditional `use
winit::platform::x11::EventLoopBuilderExtX11` is a second, independent macOS compile error. This is not a `cfg`
edit; it changes who owns the process's main thread.

**Who owns the main thread.** On macOS the **process entry thread** (`nxfront_main`, called from the loader's C
`main`) becomes the event loop and stays in `run_app` for the life of the game. The guest's main thread
(`nxos::boot::nxos_main_with`) moves to a worker. Today it is the reverse: `start()` opens the window on a worker and
waits (`front/src/lib.rs:536-549`), then `nxfront_main` boots the game on the calling thread (`:551-576`).

**Current flow (all hosts)**

```text
loader main -> nxfront_main -> claim_fixed_regions -> start()
                                                     |- window::open() -> spawn("window") -> EventLoop::run_app
                                                     |                     (blocks until the window exists)
                                                     |- input/ctl/metrics/lsfg/front_loop (workers)
                                                     `- nxos_main_with(...)   <-- guest main on this thread
```

**macOS flow**

```text
loader main -> nxfront_main -> claim_fixed_regions -> setup()
                                                     |- spawn("guest main", stack 16 MiB)
                                                     |    `- wait(window ready) -> input/ctl/metrics/front_loop
                                                     |       -> nxos_main_with(...)
                                                     `- window::run_main(title, ready_tx)   <-- main, never returns
                                                          |- EventLoop::build() (main thread)
                                                          |- resumed(): create Window, set_window_raw(AppKit),
                                                          |             store Arc<Window>, ready_tx.send(())
                                                          |- user_event(Task::*) -> prompt/help/quit
                                                          `- event_loop.exit() -> return EXIT_CODE
```

**The concrete API change.** `window::open(&str)` becomes two functions:

```rust
// window_macos.rs
pub enum Task {
    Prompt(Prompt),      // title + text + buttons; reply on a channel
    Text(TextRequest),   // swkbd: title, default, max; reply on a channel
    Help,                // F1 page (an NSWindow or an in-window overlay)
    Quit,
    Title(String),
}

/// Run the AppKit event loop on the calling thread. `ready` fires once the window
/// exists and has been handed to graphics. Returns the guest's exit code after
/// Task::Quit. Must be called on the process main thread.
pub fn run_main(title: String, ready: std::sync::mpsc::SyncSender<()>) -> i32;

/// Post work to the main thread from any worker (front_loop, os::ui, swkbd, notice).
pub fn post(task: Task);
```

`std::sync::mpsc` is enough for `ready`; `post` uses `EventLoopProxy<Task>` (winit's `user_event`) stored in a
`OnceLock<EventLoopProxy<Task>>`. Both are stdlib/winit, no new framework wrapper.

**Sequence and ownership rules**

1. `nxfront_main` does `setup(&args)` (ini, environment, title) **before** the loop, because the reader may need the
   data dir. It does not create a window.
2. It spawns the guest-main worker with `std::thread::Builder::new().stack_size(16 << 20)`, matching the Linux
   loader's 16 MB intent (`cli/src/cc.rs:1203-1212`). The worker blocks on `ready`.
3. The main thread calls `window::run_main`. In `resumed()` it creates the `Window`, calls
   `nxgfx::set_window_raw(raw_display, raw_window)` with the AppKit handles, stores the `Arc<Window>` in the module's
   `OnceLock` (the front loop and graphics read it from there), and sends `ready`.
4. The worker unblocks, starts `nxos::input::start()`, `ctl::start()`, `metrics::start()` and the 60 Hz `front_loop`,
   then calls `nxos_main_with`. The guest main runs on this worker for the whole game.
5. `front_loop` never touches AppKit directly. Its title/state/cursor/fullscreen calls become `Task`s. The main
   thread applies them in `user_event`.
6. `os::ui::show/hide`, `swkbd::input`, `notice::error` and `help::show` post a `Task` and block on a reply channel
   when they are synchronous (swkbd, prompts). The state machines stay where they are; only the window is main.
7. `ctl quit`, `Esc`, the window's close button and the guest returning all end in `Task::Quit`: the guest worker
   stores its exit code, the main loop calls `event_loop.exit()`, `run_main` returns it, and the loader's `main`
   returns it after flushing the log.
8. **Present**: the surface is created on main after the layer exists; submission/present may stay on the replay
   thread if the chosen driver is thread-safe. This is a probe item for both MoltenVK and KosmicKrisp (P2-M5); if
   not, present moves to a `Task` and the replay submits without presenting.

**Why not `run_on_main`/`NSApplication` from a worker?** winit gives no supported way to hand a running guest thread's
stack to AppKit. Running the loop on main and the guest on a worker is the only shape that satisfies AppKit, keeps
the guest's 16 MB stack, and leaves the existing `nxos_main_with` contract unchanged.

**Consequences**

| Area | Consequence |
|---|---|
| CLI / headless / `doctor` / `build` | Unaffected: they never call `window::open` and never construct an `EventLoop`. `nxrs-build doctor` must still pass on a machine with no display. |
| `scripts/play.py` | Unaffected by the thread change: it talks to the control socket by PID. Only the transport changes (P2-M13). The game is still one child process. |
| `front/src/window.rs` (Windows) | Keeps its own thread. Do not "unify" it: the Windows message loop is happy on a worker, and the Windows build must not regress. |
| Linux | Keeps `window_linux.rs` and its worker. The macOS file is a sibling, not a rewrite of the Linux one. |
| 3DS window (`graphics/src/host_window.rs`, `os3ds/.../present.rs`) | Also constructs an `EventLoop`; on macOS it must use the same `run_main` or fail by name. The 3DS lane is out of scope, so the minimum is a clean refusal, not a panic. |
| Tests | Unit tests never open a window. Add `debug_assert!(pthread_main_np() == 1)` at the top of `run_main` (libc; no entitlement). |
| Crash reporter | Signal handlers are process-wide; installing them from the guest worker is fine. The main thread must not hold a lock the handler needs. |

## 8. Corrected phased plan

Dependency-first. "Effort" is S/M/L, not hours. Each gate is an observable result on an Apple Silicon Mac; the
real-GPU gate stays manual (Part 1 §10).

| Phase | Work | Depends on | Effort | Acceptance gate |
|---|---|---|---|---|
| **P2-M1** | Build graph and portable core: macOS target dependency blocks, `os/build.rs` Darwin decision (Xcode CLT vs bundled LLVM; codecs per D-M7), `lib.rs` module gates, fail-by-name stubs | — | M | `cargo check -p config -p profiles -p translator` passes on macOS; `os/build.rs` refuses macOS by name until P2-M10, so no PE archive is handed to rustc; `runtime`/`os`/`graphics`/`front`/`cli` fail only at the named macOS stubs |
| **P2-M2** | Runtime memory and faults: new `runtime/src/macos.rs`, `mem.rs` dispatch, `fault.rs` `sigaction` + `ARM_THREAD_STATE64`, `process.rs`, `os/src/mem.rs`, `services/time.rs` | P2-M1 | L | Fixed-address reserve/commit/decommit works; a deliberate bad access produces the guest report; the minidump/report format is recorded |
| **P2-M3** | Mach-O asm boundary: `runtime/src/asm.rs` arms, dispatcher, host-call bridge | P2-M2 | M | The boundary test suite passes; a lifted function calls a host function and returns |
| **P2-M4** | Fibers, threads, profiler, real-time class: `fiber.rs`, `profile.rs`, `hostprof.rs`, `vk/rtclass.rs`, `kernel.rs` stack | P2-M3 | L | Fiber switch and completion; profiler samples; `threads` dump; `NXOS_HOST_CPUS` accepted and logged as unpinned |
| **P2-M5** | Vulkan on Metal: probe, `device.rs` portability/metal surface, `present.rs`, `vpool.rs`, `census.rs`, `screen.rs` | P2-M1 + probe | L | Probe recorded (driver + required extensions/features); a clear frame presents from a window; device selection fails with the missing name |
| **P2-M6** | Write-watch phase 2: `mprotect` + `SIGBUS` re-arm for `mem.rs`/`lazy.rs`/`seal.rs`; `os/wwatch.rs` arm | P2-M2, P2-M5 | L | A written page is seen and re-armed; no lost writes; frame-time parity with the use-sync path on the same title |
| **P2-M7** | Main-thread event loop and window (§7): `window_macos.rs`, `front/lib.rs` entry inversion, `graphics/host_window.rs` | P2-M3, P2-M5 | L | Window opens on main, guest main runs on a worker, Quit/Esc/close exit cleanly; Windows and Linux unchanged |
| **P2-M8** | Host UI on the main thread: `help.rs`, `swkbd.rs`, `notice.rs`, `os/ui.rs`, `desk.rs` replacement | P2-M7 | L | F1 page, text box, error box, user picker and controller prompt all open, answer and close without deadlock |
| **P2-M9** | Capture, recording, metrics: `capture.rs` read-back, `rec_macos.rs` (or an honest hide), `metrics.rs`, LSFG hide | P2-M7 | M | F3/F8 PNGs; F7 produces an MP4 or is absent with a reason; metrics CSV has CPU/private memory |
| **P2-M10** | Audio, media, movies: `cpal` verification, `media/macos.rs` as `mf`, `services/movie.rs`, `os/build.rs` codecs | P2-M1, P2-M7 | L | Sound and mic open; an H.264/AAC movie plays; a missing codec is refused by name |
| **P2-M11** | Input, HID, rumble, motion: GameController, IOHIDManager, CoreBluetooth, `system.rs`, `nxinput` | P2-M7 | L | A pad drives the game, rumble and motion work, `nxinput list/read` shows the same players as Windows |
| **P2-M12** | CLI codegen, link, loader, doctor, shader tool: `cc.rs`, `pipeline.rs`, `mods.rs`, `main.rs`, `priority.rs`, `xlate.rs` | P2-M3 | L | `nxrs-build build` emits `<name>` + `<name>_code.dylib`; the loader dlopens it and runs; `doctor` passes; shaders translate |
| **P2-M13** | Control channel, harness, saves, APFS: `ctl.rs`, `scripts/play.py`, `fs.rs`, `fsp.rs`, `boot.rs` | P2-M7, P2-M12 | M | `play.py` drives a run and writes a report/sheets; save commit/rollback survives a kill; a case-twin/NFD fixture is refused or resolved by contract |
| **P2-M14** | Packaging and CI: `package_engine.py`, `release.yml`, `ci.yml`, `launcher.yml`, macOS build script, Vulkan loader/ICD bundle | P2-M12 | L | `nxrs-engine-macos-arm64.tar.gz` is produced by one command; `macos-14` builds/tests/packages in CI; asset names are stable |
| **P2-M15** | Signing, notarization, docs, release gate: ad-hoc signing for local use; Developer ID + `notarytool` only for a distributed launcher `.app`; `Info.plist`; bookkeeping | P2-M14 | M | App + engine + game `.app` run after ad-hoc signing; a distributed launcher is optionally notarized; the release-gate title reaches gameplay; docs/PORT_MAP/env switches updated |

**Launcher residual** (L-M0…L-M3 are done; `docs/41` has the evidence):

| Phase | Work | Depends on | Effort | Gate |
|---|---|---|---|---|
| L-M4 | Engine discovery and bundle layout: `services/toolchain.rs`, `model/game.rs` | P2-M14 | S/M | A release launcher finds `nxrs-build` in `nxrs-engine/`, builds and plays `<name>` + `_code.dylib` |
| L-M5 | Menus/update path: `.app`/zip shape or an explicit disable with a reason; native menu decision (the game window's part decided 2026-12-11: one native menu, `Frame Rate`, wave FPS-MENU; the launcher's own menus are still this row's) | P2-M15 | S | No control is shown that cannot work |
| L-M6 | `.app` bundle, `Info.plist`, ad-hoc signing | P2-M15 | M | `nxrs.app` launches, opens projects, spawns the engine |
| L-M7 | Launcher CI on `macos-14` (unsigned; no Apple secrets) | L-M4 | S | Build + tests + smoke start are green |

## 9. Reconciliation result

**2026-12-09, implementation wave; 2026-12-10, front window + Vulkan-on-Metal present wave; 2026-12-10 (later), the
game lane.** The engine port added
`runtime/src/macos.rs`, `os/src/desk_macos.rs`, `os/src/media/macos.rs` and the macOS arms in `runtime`, `os` and
`graphics`; the launcher wave added four host-gated files. The front-window wave added `front/src/window_macos.rs`,
`front/src/rec_macos.rs` and `front/build.rs`, gave `device.rs` the portability/metal-surface arms and the static
vertex-input fallback, and broadened several Linux arms to `unix`/`any(linux, macos)`. The CLI/game wave added the
Apple-clang codegen and `.app` bundle (`cc.rs`, `pipeline.rs`, `mods.rs`), and refuse-by-name codec siblings
(`opus_macos`, `vpx_macos`, `av1_macos`) plus the renhdrum BT-encoder gate for the media link. The game lane added:
the A32 lane's Apple-clang module-dylib link and `.app` packaging (`cc.rs link_code_dll`, `pipeline.rs build_a32`,
A32-W5's dlopen module loading); `nxfront32_main` and `nxfront3ds_main` macOS arms (AppKit main-thread shape);
the 3DS software present (`metal_layer.m nxrs_ds_present`, one CGImage onto the window's layer); the control
socket broadened to `unix` (`ctl.rs`); the doctor's macOS toolchain/Vulkan checks (portability enumeration);
the Vulkan loader's well-known-path probe (`device.rs vulkan_entry`, NXGFX_VULKAN_LIB); and eds3's blend trio as a
capability (`caps.blend_dyn`) with the static per-pipeline blend fallback — MoltenVK supports the extension but not
the three blend features (measured). The current tree is
**125 host-gated files / 902 sites / 37 exact Linux-only files / 20 shell-gated files** (841 `.rs` files). The §4 rows
and this note carry the new totals; the 118/130 numbers above are the plan-time audit and are kept as history.

Measured by `python3 scripts/audit_macos_coverage.py` after §4 was updated:

```text
nxrs macOS coverage audit
  .rs files under src  841
  host-gated files     125
  host-cfg sites       902
  Linux-only files     37
  union (host + linux) 125
  shell-gated extra    20
  inventory rows       125
  extended rows        20

Unaccounted / mismatched:
  0 unaccounted; 0 site mismatches
```

- **125/125** mechanical files have a row in §4.2…§4.8; the row's site count is compared with a fresh scan and all
  125 match.
- **20/20** shell-gated files have a row in §4.1; the script discovers them from `#[cfg] mod`/`#[path]`/`include!`
  and would name any it could not find in that table.
- **37/37** exact `cfg(target_os = "linux")` files are a subset of the 125; files whose Linux arm was broadened to
  `any(linux, macos)` (this wave: `front/src/ctl.rs`, the control socket) now count as host-gated, not Linux-only.
- **0 unaccounted.** The script exits `1` if the document is missing, a file is unaccounted, a site count differs, a
  doc row names a file that is gone, or an extended file is missing from §4.1.

Re-run with no arguments:

```sh
python3 scripts/audit_macos_coverage.py        # exit 0 = reconciled
```

The census is deliberately reproducible with `grep`, but the script's number is authoritative because it uses
non-overlapping matches: `grep -o` counts `std::os::windows::` twice (once as `windows::`), which is how the brief's
878 and the raw 925 arise.

## 10. Risks, open questions, decisions needed

| # | Risk / question | Impact | Next step | Status |
|---|---|---|---|---|
| R1 | Chosen Vulkan driver lacks a required extension/feature (`device.rs:369-373,494`) | No rendering | **Measured 2026-12-09:** MoltenVK 1.4.2 (loader 1.4.363, Apple M5, apiVersion 1.4.357) has swapchain, extended_dynamic_state2/3, depth_clip_control; **`VK_EXT_vertex_input_dynamic_state` is missing** — resolved by the static vertex-input fallback (docs/43 R1). **Measured 2026-12-10:** eds3's blend trio (enable/equation/write mask) is also missing — resolved the same way (`caps.blend_dyn`, the static per-pipeline blend fallback). **The render blocker is resolved (R16):** the shared layout's per-stage needs (320 samplers / 160 UBOs / 160 SSBOs) fit MoltenVK's per-stage **update-after-bind** limits (500000 / 1000000 / 1000000, Metal argument buffers) once the stage sets are update-after-bind; VK_EXT_descriptor_buffer stays absent, KosmicKrisp unavailable (docs/13 §0.3). | Resolved — the game renders (R16) |
| R2 | Present thread safety on MoltenVK/KosmicKrisp | Main-thread design blocked | Probe `vkQueuePresentKHR` from the replay thread; if unsafe, present becomes a `Task` | Open, new |
| R3 | Host UI on the main loop can deadlock if a worker holds a lock the main thread needs | F1/swkbd/notice freeze | Audit every prompt's lock order; all replies through channels, no shared `Mutex` held across a post | Open, new |
| R4 | No `userfaultfd`: the push write-watch is a re-arm loop | Frame time | P2-M6 gate is parity with use-sync, not "as fast as Linux" | Plan (Part 1 R3) |
| R5 | `ucontext` is unreliable on arm64 Darwin | Crashes | Custom `stp`/`ldp` switch (P2-M4) | Plan (Part 1 R4) — *docs/46: no risk; the asm `nxrt_ctx_switch` was already the Linux path (`fiber.rs:416,522`)* |
| R6 | Minidump has no Darwin equivalent | Worse crash triage | Decide text/JSON + core vs a Crashpad-style helper in P2-M2 | Open, new |
| R7 | APFS case-insensitivity and NFD/NFC | Wrong file or collision in host-backed trees | Add a fixture with `A`/`a` and NFC/NFD names; define the contract (refuse or normalize) | Open, new |
| R15 | **Guest address layout vs Darwin's VM** | The 39-bit guest window cannot be built after dyld/malloc: this macOS reserves 63 GiB..448 GiB (`vmmap`: `fc0000000-7000000000`, 385 GiB), and the main binary sits at 4 GiB. The implementation moved the stack/heap/alias block above the modules (1 TiB) and raised `ADDRESS_LIMIT` to `1<<47` for macOS. Production needs an early loader-side reservation or an owner decision on the macOS layout. | Decide early reservation vs a Darwin-specific guest layout; verify with a real title. | **Verified 2026-12-10 in a real game:** Sonic X Shadow Generations boots with the whole map — `vmmap` shows the guard `fc0000000-7000000000`, the module window at `7000000000`, the kernel region at `7f00000000` and the stack/heap/alias block at `100000000000` (76 GB). One start in three lost the kernel region to a late system mapping (the race `claim_fixed` documents); the other two held it. **SONIC-P1, 2026-12-11:** that was not a race: libmalloc reserves 24 GiB at a random place in 448..512 GiB before `main` in every process, over 508 GiB in about one start in eight; the kernel region and the host-function window are now at `fff00000000` and `fff10000000`, right under the block at `100000000000` (`docs/waves/SONIC-P1.md`). The low 4 GiB itself is unreachable — `mach_vm_map`/`mach_vm_allocate`/`mmap` fixed at 0x200000…0x100000000 all refuse (`KERN_INVALID_ADDRESS`), which is why the A32 guest=host map cannot exist on macOS. | Resolved for the 64-bit lane |
| R8 | Codec coverage: VP9/AV1 are not system codecs | Some movies silent/black. Also `cargo test -p renhdrum` does not link on macOS (its dualsense tests need libopus; the crate is vendored third_party and is not modified — 2026-12-10): the whole-workspace `cargo test` fails at that link alone. | Refuse by name; only bundle FFmpeg with an owner-approved size/licence (D-M7). The renhdrum test gate follows the P2-M10 codec work (build libopus, or a non-macos gate without touching the vendored source). | Accepted |
| R9 | `sun_path` 104 bytes vs `~/Library/Application Support/nxrs` | Control channel fails on long user names | Short-path fallback (`/tmp/nxrs-<uid>/`) with the path in the run log | Open, new — *docs/46: closed; `ctl.rs:22-29` uses `$XDG_RUNTIME_DIR` else `/tmp/nxrs_ctl_<pid>` (macOS: `/tmp`)* |
| R10 | Cmd vs Ctrl | Mac users expect Cmd; games use Ctrl as a controller key | Keep Ctrl; do not map Command by default; add `cmd_as_ctrl` only on request | Decision needed |
| R11 | Native menu bar | A Mac app without a menu feels wrong; adding one duplicates shortcuts | Keep the in-window menus for now; decide at L-M5. **Game window, 2026-12-11 (owner): a native `Frame Rate` menu exists (wave FPS-MENU, `docs/waves/FPS-MENU.md`): no key equivalents, so no shortcut is duplicated and F4 stays as it is.** | Decided for the game window's Frame Rate menu; the launcher's menus still open |
| R12 | x86_64 / Rosetta | Doctor fails the AVX2 check; codegen untested | Best-effort only, as D-M2; do not make it a gate | Accepted |
| R13 | Developer ID/notarization for distribution | Optional, not a port gate | Ad-hoc `codesign -s -` covers arm64 execution locally; Developer ID + notarization only for a distributed launcher `.app` (no game-dylib boundary) | Accepted |
| R14 | Notarization secrets | Release job fails closed | `macos-14` PR CI stays unsigned; release job uses `APPLE_ID`/`APPLE_TEAM_ID`/`APPLE_APP_PASSWORD` or an API key (D-M10) | Plan |
| R16 | **The shared pipeline layout vs MoltenVK's per-stage descriptor limits** | The 6 stage sets of 176 bindings (880 descriptors a stage) count against Metal-backed plain per-stage limits (16 samplers / 31 UBOs / 31 SSBOs / 256 sampled images / 287 resources) while the stage sets are plain sets, and `fit()` refuses the device by name — the boot blocker of 2026-12-10. | **Done (2026-12-10):** the stage sets are update-after-bind where the device has every descriptor type's feature (`caps.stage_uab`: MoltenVK and NVIDIA both do) — a pipeline layout with any update-after-bind set is held to the update-after-bind limits alone, which MoltenVK reports at argument-buffer size (500000 samplers, 1000000 buffers and resources a stage; `vulkaninfo`) and psxrs proves with kept tables (`crates/gpu/src/services/platform/table_limits.rs`, the same pattern). `device.rs` enables the two buffer update-after-bind features it was missing; `queue.rs`'s per-submission pools carry `VK_DESCRIPTOR_POOL_CREATE_UPDATE_AFTER_BIND_BIT`; `fit()` counts everything against the update-after-bind limits then (the pool set sizes itself to 249778 textures / 16384 samplers on MoltenVK). The plain-set path stays for devices without the features. | Resolved — Sonic X Shadow Generations renders (captures in `build/play/20261210-*`) |
| R17 | **macOS guest-memory reads fault, and Metal's 31 vertex buffers** | Two first-frame crashes after the shaders land: the texture checks' page hashes read a PROT_NONE guard or unmapped sparse page directly (`guest_bytes`/`committed` had placeholder macOS arms — SIGBUS in `image::hashes_of`), and the unused attributes' fallback vertex buffer was Vulkan binding 31, one past MoltenVK's `maxVertexInputBindings` 31 (Metal asserts `bufferIndex must be < 31` — a successor (program 1) crash at ~47 s). Also `oe::ExecuteProgram`'s successor loader was resolved flat beside the executable, which macOS's `.app` nesting hides (`<name>_p1.app/Contents/MacOS/<name>_p1`), ending the run at the game's mode switch. And `D24_UNORM_S8_UINT` has no MoltenVK format (the successor's depth targets refused). | **Done (2026-12-10):** `graphics/vk/mem.rs`'s `guest_bytes`/`committed` grew macOS arms over `nxrt::macos::read_nofault` (mach_vm_read_overwrite) and `committed_runs` — the same shape as the Linux arms; the vertex fallback binding is `maxVertexInputBindings - 1` (`VinLayout::zero_bind`: 31 on NVIDIA, 30 on MoltenVK); `oe.rs::program_exe` resolves a successor inside its `.app` on macOS; `image.rs` falls back D24S8→D32S8 and D16/X8D24→D32 where the device lacks the mapped format. | Resolved — both programs render |
| R18 | **dmsh_xlate on macOS (the shader tool)** | Without the tool the build's shader prebuild and the runtime's live translator both refuse (`dmsh_xlate not found`) and every draw skips — the game presents but renders nothing. | **Done (2026-12-10), provenance recorded:** the tool builds on macOS with `dotnet publish -r osx-arm64` (`C10`'s resolution: the `shaders` crate's child priority arm is now `cfg(unix)` — the same BSD `setpriority` — and the tool path finds `build/tools/dmsh_xlate`). The pinned nxnative source (`DMSH_COMMIT` 7ebb76e) is not on this machine: the local `nxnative-main` export (no `.git`, dated 2026-11-14) had `dmsh_xlate.patch` applied by hand — its Ryujinx hunk applies cleanly, its Program.cs hunks were merged onto the drifted context with the patch's own `+` lines, and ray-tracing programs refuse by name (`RayTracingProgram` is not in that source). The chain the prebuild records is the tool's own `--source-sha 8b1afbf6f6ddc499`. **Owner decision open:** rebuild from the pinned checkout when available and re-run the prebuild. | Resolved with a provenance caveat — *docs/46 F21: still open; docs/45's claim to resolve it does not (the A32 files in `nxnative-main` were added locally 2026-12-02/03; the pinned `7ebb76e` is still absent)* |
| R19 | **The A32 lane on macOS: the rebased map (nxnative's convention)** | NSMBU Deluxe (AArch32) builds but could not boot: its guest=host identity map needs the low 4 GiB, which macOS cannot reserve (`mach_vm_map`/`mach_vm_allocate`/`mmap` fixed all refuse, R15). **Measured before rewriting (the owner's ask):** nxrs's A32 generated code needed nothing — every access already goes through recomp.h's `mem_span_in` page tables (`switch32.h` ABI, verbatim; the identity property lived only in the runtime's table population, `run.rs`'s `page_tables`), so the rebase is the tables plus the host boundaries, not a memory-contract rewrite. The predecessor's lane (nxnative `hle_a32rt.c`, same convention) was consulted for the shape, not ported line by line: nxrs's translator is the fuller one. | **Implemented (2026-12-10, owner decision):** one 4 GiB host window backs the whole 32-bit space (`a32::BACKING`, reserved `reserve_anywhere`); a guest address is `guest + BACKING` while it is set — `Space::a32`'s reserves become no-ops over it, `macos.rs`'s reserve/commit/decommit/protect/readable translate, `page_tables` fills the offset, and the host boundaries translate deliberately (`host_of`): the loader's image copies, the run loop's stack pushes and cross-page fallbacks, the kernel's lock/condvar/address SVCs (one translation at each arm, the waiters' keys consistent), QueryMemory/OutputDebugString (runtime and os), `os::guest`'s helpers (the whole services + IPC layer follows), hle32's output slots, the a32 IPC TLS, and the graphics crate's guest reads, pool imports and CPU views; the NVN 32-bit boundary (`entry.rs` Arg32 pointer impls, `abi32.rs`'s per-entry wrappers) translates guest pointers and keeps the guest's own code addresses. Windows and Linux keep the identity map (BACKING 0). Layout constants were already once (`translator/src/loader/layout.rs` `pub mod a32`, matching nxnative's table). **Bring-up (2026-12-11):** the boot passes SDK `DT_INIT` → `nnMain` → the Vulkan device on MoltenVK; the virtual pool's map requests translated (the record's 4-byte pool pointer → its backing byte), and the stop is now `nvnTexturePoolRegisterTexture` — the 32-bit SDK writes the texture objects' pointer fields as 4 bytes at 32-bit offsets while the 64-bit record layer reads the 64-bit layout: the NVN records boundary, record by record next (nxnative's parity matrix's Missing row). the "0xFFF write" was not the records: the run loop's cross-page fallbacks computed a byte's page as `(a>>12) + (a&0xfff) + i` in one sum — the offset's carry is 4096 page indices, so a heap store at 0x8db93ffd read its page entry from index 0x8e (zero) and wrote at 0 + 0xffd — a host SIGSEGV in the fallback, retried for ever through the fault hooks (the macOS crash report names `host_write32+120`, `f_00B14574` — the registers hold `a>>12` and `a&0xfff`). `cross_page_byte` takes `(a+i)>>12` and the offset from it, with a regression test. With that gone the game's nn::os lock on a garbage pointer reached the kernel, whose unlock (`svc 0x1B`) dereferenced the raw guest address (the arm never translated — the other sync arms did) and faulted in a storm: the sync arms (0x1A/0x1B/0x1C/0x1D/0x34/0x35) now check the word's region is mapped read-write (`Space::query`; the heap's lazy commit means the region decides, not the page; a module's data segment is as good as the heap) and answer `R_INVALID_MEMORY` (0xDC01, Horizon's own) instead — the SDK's assert then aborts with the result named (`the game aborted (nn::diag): Result 0xdc01`), the diagnosis the guard was wired for. A thread running guest-only past 3 s names its pc/lr in the trace (`guest-only …`), one line a second. **The records boundary's first evidence (2026-12-11, later):** past the boundary bugs the game runs — `nvnQueueSubmitCommands`, 3600 frames presented at 60 fps pacing (235 draws a frame, 43 passes, 143 pipelines, the replay 2.6 ms CPU a frame of 16.67), audren rendering 67.5 s, 13 guest threads, `window: closed by the user or the system` ended the run (no crash) — and the picture is black. The object guard (`NXGFX_A32_GUARD=1`, now also over textures, windows, syncs, events, queues; `NXGFX_A32_GUARD_DUMP=<path>` dumps the first of each kind's bytes before/after) shows the 32-bit SDK writing its own fields over the host's 64-bit records: the nn::gfx wrapper's `TEX\0`/`SMP\0` magics, floats and 4-byte guest pointers at +0x40..+0x71 of pool and texture objects, and — the black picture — **the host's `tex_t` serial at +0x78 (the replay finds the host image by it) is inside the game's fields: the guard saw it change 0x15→0x16, and the game's by-value texture copies (the stack objects at `nvnTextureWriteTexels`) carry the changed serial, so the replay cannot match the image.** The 32-bit record shape therefore follows nxnative's: the game's arm32 objects are the layout; the host's own bookkeeping (serial, and any field the game's writes reach — the guard's per-kind, per-offset first-change list is the map) moves to a side table keyed by the object's address (`prog`'s side table is the pattern in-tree); the record payloads keep the 64-bit `tex_t` converted from the side table at snap time. The arm32 NVN layout itself is derivable from the guard's writes plus the sdk module's generated `nn::gfx` field stores; the one `fits!` constraint to re-derive per object is the arm32 reserved size. Open: the same pass for `view_t` (the render targets' views), the builders the host reads at Initialize, and whichever object the next non-black frame's replay names. **The arm32 object map (2026-12-11, from the guard's before/after dumps — `NXGFX_A32_GUARD_DUMP` now keys per kind+address, 24 entries):** the 0x80 texture object's head **+0x00..+0x28 is free** (zero on live objects and the game's copies alike — the host's tag lives there now), and the game's own driver fields run **+0x28..+0x7f**: pointers into its pools (two, at +0x28 and +0x30/+0x34), dimensions as two u16s at +0x40 (48×48 seen), format-class bytes at +0x44..+0x4b, packed tile parameters at +0x4c..+0x57, and a **use counter at +0x7c** the wrapper increments per call (the first tag attempt put the host's serial there and died — the counter is the game's). Three object kinds flow through the texture procs: Initialized ones (side-tabled ✓), game-filled ones (the desc at +0x04..+0x2b in the host's TexDesc offsets — shared, the guard's write values land on them), and **empty wrapper copies** (all zeros but the +0x7c counter — the game's Compare/Register calls on its own nn::gfx wrappers, ~20k misses; their identity lives in the arm32 driver fields this pass has not decoded). Decoding them needs the arm32 SDK's nvn.h — the pinned nxnative source is not on this machine (R18's provenance note) — or a disassembly pass over the game's nn::gfx object accesses. **The descriptor-in-object iteration (2026-12-11, latest):** with the host writing the descriptor to +0x04..+0x2b at Initialize, the game's memcpy'd copies resolve through `tex32_fill` (their pool pointer +0x28 and offset +0x2c are the game's own and survive) — the misses drop 6368 → 191 (171 of them the game's empty wrapper copies passed to TextureCompare, harmless), and the WriteTexels uploads resolve. The picture stays black; the next record it names is **`buf_t`**: the arm32 NVNbuffer's 4-byte pool pointer shifts its offset/size to +0x10/+0x18 (the host reads +0x18/+0x20 — the arm64 layout), so every vertex-buffer binding's range is wrong by one field. The same shift audit across the remaining 28 objects is the rest of the campaign. **The buf_t iteration (2026-12-11, latest):** the arm32 buffer's fields written and side-tabled (above), the colour render targets decoded (tex32_fill's +0x40/+0x46 path — a 1920×1080 D32 depth buffer and 48×48 colour textures seen), and the picture stays black with the fault named once more: `a draw with no render target bound (1 colour slots, 0 with a texture)` — the game's SetRenderTargets passes its own nn::gfx wrapper objects whose arm32 geometry has the NVN texture at an offset this pass has not decoded (the empty wrappers: all zeros but the wrapper's +0x7c use counter — 171 Compare misses and the colour-target slot on them). The next decode: the arm32 nn::gfx::Texture wrapper's geometry — where its NVN object sits, or what the game passes exactly — from the arm32 SDK headers (not on this machine) or a disassembly pass over its nn::gfx. **docs/46 corrections:** the head "+0x00..+0x28 is free" contradicts the descriptor at +0x04..+0x2b (and `tex.rs:89,472` write both); the texture-kind guard hits were mostly `nvnTextureView*`/`nvnTexturePool*` objects (F2); the `view_t` and builder items move to F7; the "~20k"/"6368 → 191" miss counts are per-address `red_once` lines, not comparable between runs (F3). | In progress — the NVN records boundary; *next steps superseded by docs/46 F1–F9* |

**Decisions needed from the owner:** (a) the macOS floor (14.4 vs 13.x, D-M2); (b) the driver after the probe
(R1); (c) F7: AVFoundation MP4 or an honest hide for the first release; (d) Cmd-as-Ctrl and the native menu bar;
(e) the release-gate title.

## 11. Appendices

### A. Census raw output

```text
831  .rs files under src
118  files with cfg(windows)|cfg(unix)|cfg(target_os|windows_sys|windows::|std::os::windows
902  non-overlapping sites (sum of the per-file counts in §4)
925  raw grep -o hits (23 `std::os::windows::` lines also match `windows::`)
878  the five-pattern sum without `windows::`
49   files with cfg(target_os = "linux")
118  union of the 118 and the 49 (the 49 are a subset)
12   shell-gated files outside the 118 (§4.1)
130  total accounted
```

Per crate (from the audit script):

```text
os            34 files  239 sites
graphics      26 files  227 sites
runtime       15 files  163 sites
front          9 files  132 sites
launcher      19 files   77 sites
runtime3ds     2 files   16 sites
cli            5 files   14 sites
front3ds       1 files   11 sites
os3ds          2 files    6 sites
shaders        1 files    5 sites
translator3ds  1 files    5 sites
cia3ds         1 files    3 sites
translator     1 files    3 sites
oracle         1 files    1 site
```

Top files by site count: `graphics/src/vk/mem.rs` 63, `runtime/src/mem.rs` 45, `os/src/input/hidio.rs` 32,
`graphics/src/vk/lazy.rs` 29, `runtime/src/profile.rs` 28, `runtime/src/fault.rs` 28,
`os/src/input/switch2_ble.rs` 28, `front/src/help.rs` 25, `os/src/wwatch.rs` 22, `front/src/ctl.rs` 22.

### B. psxrs references

- Branch `macos`, HEAD `bf307c91`, working tree clean (verified this session). Docs `13`, `14`, `15`.
- `P/docs/13-MACOS-PORT-PLAN.md:227-228` — the `front`/`input` coupling table.
- `P/docs/13-MACOS-PORT-PLAN.md:751-782` — AppKit window/event loop/capture/control socket; the in-process read-back
  (no `CGWindowListCreateImage`), the `sun_path` 104-byte fallback, and the Python-client change.
- `P/docs/13-MACOS-PORT-PLAN.md:783-800` — the thin C-ABI adapter for NSApplication/NSWindow/CAMetalLayer; ad-hoc
  signing on arm64.
- `P/docs/14-MACOS-LEDGER.md` — D-M* decisions (floor, driver, ad-hoc `.app`, no Rosetta).
- `P/docs/15-MACOS-HANDOFF.md` — handoff state.
- This document deliberately **flips** psxrs's driver default (KosmicKrisp preferred) because nxrs's required
  extension set is stricter; that decision is Part 1 §5.3 and D-M6, not a psxrs inheritance.

### C. Glossary

- **AOT / static recompiler:** guest code is translated to C and compiled ahead of time; no runtime JIT, so no
  `allow-jit`/`MAP_JIT` entitlement.
- **AAPCS64:** the arm64 procedure-call standard; the same on Linux and macOS, only symbol naming differs.
- **Mach-O:** macOS object format; C symbols carry a leading `_` and text is `__TEXT,__text`.
- **`mach_vm_*`:** the Mach virtual-memory API used for fixed reservations and region queries; `VM_FLAGS_FIXED` /
  `VM_FLAGS_OVERWRITE` replace Linux's `MAP_FIXED_NOREPLACE`.
- **`MADV_FREE_REUSABLE` / `MADV_FREE`:** Darwin's anonymous-page release; `MADV_DONTNEED` is only a hint.
- **`THREAD_TIME_CONSTRAINT_POLICY`:** the Mach real-time thread policy `rtclass.rs` is modelled on.
- **ICD:** Vulkan installable client driver (the JSON pointing at MoltenVK/KosmicKrisp).
- **Library validation:** the hardened-runtime check that a loaded dylib is signed by the same team; the game
  `_code.dylib` must satisfy it or the app needs `disable-library-validation`.
- **APFS normalization:** macOS filesystems compare case-insensitively by default and normalize Unicode (NFD/NFC),
  unlike the Switch's byte-exact paths.
- **Shell-gated file:** a file with no host token inside, selected only by a cfg-gated `mod`/`#[path]`/`include!`;
  `runtime/src/linux.rs` and `front/src/window_linux.rs` are the two that matter.

