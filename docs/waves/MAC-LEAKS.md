# MAC-LEAKS: the leak audit's fixes, verified in Sonic on macOS

**Branch** `leaks` (worktree `nxrs-leaks`), base `182b77d` on `macos`, carrying `04c89bb` (the audit agent's first
part, moved here by the lead). **Title** SONIC X SHADOW GENERATIONS (`01005EA01C0FC000`), macOS, the one GPU shared
with the A32-RESOLVE wave (NSMBU): the numbers here are indicative.

**Goal.** Fix the per-frame and per-object resource leaks the leak audit found, each with a unit test where one can
show the fix, and verify in Sonic that the growth is gone (RSS slope and image counts against a baseline run).

## Already done (`04c89bb`, reviewed and kept)

| Audit finding | Fix | Files |
|---|---|---|
| Cube/volume/slice twins forgotten on takeover | the old serial's twins dropped (decision: dropped, not moved to the new serial) | `graphics/src/vk/image.rs` |
| Image-creation failure paths leak the image or its memory | `create_image`, the bind at ~4369, `block_alias`, `present_rgba` give back what they made | `vk/image.rs`, `vk/exec.rs`, `vk/present.rs` |
| Empty `by_addr` keys kept for every storage address | `addr_forget` (with its test) | `vk/image.rs` |
| A submission keeps every descriptor pool its heaviest frame needed | `trim_free` keeps one | `vk/queue.rs` |
| `TABLE_ONLY` keeps every pool identity of the run | `gmem::forget_pool` at `mem::release` | `vk/gmem.rs`, `vk/mem.rs` |

## Plan (this wave)

| # | Audit finding | Fix | Files | Test |
|---|---|---|---|---|
| 1 | Fibers: `release()` only deletes the host fiber; a fiber released `New` or `Completed` keeps its `Arc` strong count (the one handed to the host fiber) and its `Cpu` Box | give back the host fiber's count for every state but `Started` (its suspended frames still hold theirs); free the `Cpu` when the `Fiber` drops, if no thread record names a fiber's `Cpu` (to be shown from `kernel.rs`) | `runtime/src/fiber.rs` | a released `New`/`Completed` fiber drops; a `Started` one stays |
| 2 | Audio renderers: slots never freed; after 4 open/close cycles every new renderer is silent | count only open renderers against `AR_MAX` (after checking `idx` never indexes anything sized `AR_MAX`) | `os/src/services/audren.rs` | 4 open, one closed: room for one more |
| 3 | Scheduler: the thread table only grows; `start()` can match a stale entry by handle (handles are reused, a closed handle's running thread keeps it) | `new_thread` reuses dead slots; entries keyed by the kernel's thread id (unique), not the handle, if that is clean | `os/src/sched.rs`, `runtime/src/kernel.rs`, `os/src/svc.rs` | a dead slot is reused; a reused handle does not find the old thread |
| 4 | Shader programs: `KEYS` and `DEVICE_COMPUTE` never removed (`prog_forget` is empty) | `forget_keys(serial)` beside both `prog_forget` calls | `graphics/src/nvn/prog.rs`, `nvn/prog2.rs` | a forgotten serial's records go |
| 5a | GetInfo type 24 counts every thread ever created | `96 - live` threads | `os/src/svc.rs`, `runtime/src/kernel.rs` | live count follows exit and free |
| 5b | Launcher children never reaped (zombies on Unix) | a waiter reaps each detached child | `launcher/src/services/platform/mod.rs`, `services/browser.rs` | a reaped child is gone (Unix) |
| 5c | `/tmp/nxrs_ctl_<pid>` removed only on the graceful exit | removed on every exit path the process controls (guest ExitProcess, fatal, the watchdog, relaunch, `end_process`) through a runtime exit hook; stale sockets of dead processes swept at start | `runtime/src/process.rs`, `runtime/src/rt.rs`, `runtime/src/fault.rs`, `front/src/ctl.rs`, `front/src/lib.rs` | stale-socket sweep |
| 5d | Relaunch/ExecuteProgram temp file never removed | the successor removes it once read | `os/src/services/oe.rs` | |
| 5e | Windows `swkbd` `AddFontMemResourceEx` once per keyboard | once per process (cfg-gated) | `os/src/services/swkbd.rs` | |
| 5f | `lazy.rs` `hist` never pruned | only if simple (the fault path reads `hist` to tell a page it once held) | `graphics/src/vk/lazy.rs` | |

Out of scope: `nvn/tex.rs`, `nvn/pool.rs` (A32-RESOLVE), `boot32.rs`, `runtime/src/macos.rs` `limit_cpus`,
`scripts/play*.py`, docs 40-46.

## Verification

- `cargo test --release` for `graphics`, `os`, `runtime` (and `front` if changed); the launcher: `cargo test`,
  `cargo clippy --all-targets -- -D warnings`.
- Baseline: Sonic on `182b77d` (before `04c89bb`), ~10 min with metrics on (`NXRS_METRICS`: frame time, stage splits,
  images new/reused, private MB), RSS sampled every 10 s; the same run after the work; slopes and counts compared;
  screenshots read.
- The control socket after a non-graceful exit.

## Result

Commits: `08c1612` (the leak fixes), `00c589c` (a blocker, below). Item 5f (`lazy.rs` `hist`) not done: the fault
handler reads `hist` to tell a page this module once held (`bring_back`), so pruning it changes fault handling; it is
bounded by the pool pages the GPU ever wrote, not by time.

**Blocker found and fixed (`00c589c`).** On the base (`182b77d`) Sonic aborted at every start: `e66ccb0` made the
sync SVCs refuse a word outside the runtime's region table and the heap, and Sonic's system allocator (MapPhysicalMemory
in the alias region, 0x100704200000) keeps its locks there (nn::diag 0xdc01). The kernel now also asks the os layer's
`mapped` (`nxrt::mem::set_os_mapped`). The baseline is therefore `182b77d` + `00c589c`.

**Runs** (Sonic, game-select menu with Left/Right every 30 s, 600 s, then A = ExecuteProgram to program 1; the GPU
shared with the A32-RESOLVE wave: indicative numbers; both relinks wiped the pipeline cache, so both started cold):

| | baseline `build/play/20261211-sonic-leaks-base` | after `build/play/20261211-sonic-leaks-after` |
|---|---|---|
| RSS at 120 s / 600 s | 2731 / 2735 MB | 2543 / 2546 MB |
| RSS slope after 120 s | 0.0 MB/min | -0.1 MB/min |
| `[vk] memory` at ~593 s | private 2734 MB, 1182 MB allocated, images 1789, parked 22 | private 2545 MB, 1182 MB allocated, images 1789, parked 22 |
| frame ms p50 / p95 / p99 (after 120 s) | 33.3 / 33.6 / 33.7 | 33.3 / 33.6 / 33.8 |
| pool sync ms a frame | 30.28 | 29.28 |
| socket after ExecuteProgram's exit | left | removed |

The menu does not grow on the base either, so this scenario cannot show the leaks' growth going away; it shows no
regression (same pictures, same image counts, same frame time). The 190 MB lower RSS of the after-run is not
explained by any counter (allocator and images equal) and is not claimed.

**Control socket.** After ExecuteProgram (relaunch path): removed (base: left). Program 1 lost the R15 start race and
died in `rt::fatal`: its socket removed. kill -9 (`build/play/20261211-sonic-leaks-kill`): left (nothing runs at
SIGKILL), removed by the next start's sweep (`1 left by ended runs removed`); a graceful quit removes its own. The
first after-run start swept 59 sockets of dead processes from `/tmp`.
