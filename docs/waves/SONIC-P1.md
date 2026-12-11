# SONIC-P1: Sonic's second program starts on macOS (ledger A8)

**Branch** `SONIC-P1` (worktree `nxrs-sonic-p1`), base `a5cc4d1` on `macos`. **Title** SONIC X SHADOW GENERATIONS
(`01005EA01C0FC000`), macOS, one GPU (MoltenVK). No other wave runs.

**Goal.** Program 1 (Shadow Generations, `…C001`, started by ExecuteProgram from the game select) dies at 0.145 s with
`[nxrt] FATAL: memory: the kernel region 0x7f00000000+0x10000000 is taken`. Find what holds that range, fix the cause
in source, and show `scripts/play.py shadow` reaching Shadow Generations.

## Plan

1. Back up the title's `.ini` files and save folder under `build/backup/` (A6: a build deletes them).
2. Baseline: build the base (`a5cc4d1`), one `shadow` run with a warm cache, to reproduce the fatal line.
3. Diagnosis, in this order (each settles one hypothesis of the brief):
   - start `…_p1`'s binary by hand with no parent: does it fail alone? (b: spawn/inheritance; c: race with the parent)
   - what the process's map holds over `0x7f00000000..0x7f10000000` when the reservation is tried (`vmmap` of the
     process, or the Mach region query at the failure): (a).
   - the fatal line has no "(held by …)" part: `describe_taken` on macOS reads the runtime's own reservation table, so
     it cannot name a foreign mapping. It should ask the kernel (`mach_vm_region`).
4. The fix, depending on 3: the region is reserved because it is free at the time (order of reservation), or the
   macOS map places the kernel region where macOS allows. Windows and Linux stay byte for byte.
5. Tests for what is added (`cargo test --release -p runtime`, and every other crate changed).
6. Rebuild Sonic from this worktree, restore the `.ini`/save, warm-up run, then three `shadow` runs judged against
   the baseline; the first program unchanged.

## Files expected to change

`src/runtime/src/mem.rs` (the map, `describe_taken`), `src/runtime/src/macos.rs` (the region query); possibly
`src/os/src/services/oe.rs` (how the successor is started) and `src/translator/src/package/app.rs` (the loader), only
if the diagnosis points there.

## Baseline

`shadow` on the unmodified base build, warm cache: the fatal line, steps reached, exit code.

## Log

- 2026-12-11: wave opened; docs and source read. Observation before any run: the logged fatal has no "(held by …)"
  suffix, so the range is not one of the runtime's own reservations (macOS `query` is table-based): both
  `claim_fixed`'s and `Space::new`'s `mach_vm_map(VM_FLAGS_FIXED)` were refused by something the runtime does not
  track.

## Diagnosis (measured 2026-12-11, the lead's build of the base, macOS 27.2.1, Apple M5)

**What was run.** Program 1's binary started by hand from its own folder (`NXOS_SAVE` on a scratch copy of the
save, `NXRS_TEST_RUN=1`), with no parent process:

| Experiment | Result |
|---|---|
| 26 starts by hand (no parent; with and without `--metrics=1`, the launch parameter, the data-folder argument, the harness's environment) | 4 died with the same fatal line at ~0.13 s, 22 ran. No argument or variable decides it (a first one-start-each bisect pointed at `--metrics=1`; repeated, starts die with it and without it) |
| 14 of those stopped at 0.09 s (`kill -STOP`), `vmmap`, continued | the 13 that ran have `7f00000000-7f10100000` reserved (our early claim: kernel region + host functions). The one that died has **nothing** listed there: the early claim had already failed, and `vmmap` shows no holder |
| Baseline `shadow` run 1 (`build/play/20261211-100847-shadow`) | the **first** program died with the same line at 0.169 s: the failure is not program 1's |
| A 60-line C probe (scratchpad), 400 processes: `mach_vm_map(VM_FLAGS_FIXED)` of one page every 4 MiB over 448..512 GiB | every process has one refused span of exactly 24 GiB (0x6_0000_0000) at a random 32 MiB-aligned place, starts from 0x71_8200_0000 to 0x79_F000_0000, ends up to 0x7F_F000_0000 (and the allocator's first data segment at another random place in the window). 39 of 400 (9.8 %) cover the kernel region or the host-function window; `KERN_NO_SPACE`. None starts below 0x71_0000_0000 (the module window) |

**What holds the region.** libmalloc's own reservation, made before `main` in every process: its "pointer range"
(16 GiB with a 4 GiB guard on each side = 24 GiB, `VM_PROT_NONE` current and maximum, which is why `vmmap` does
not list it) at a random place, and its data segments from a second random place. The published libmalloc source
(`src/xzone_malloc/xzone_segment.c`, `CONFIG_MACOS_RANGES`) has this placement with the same sizes in 16..63 GiB;
on this macOS the window measured is 448..512 GiB (the L2 table after the GPU carve-out), where pthread also puts
its stacks (first fit from 0x70_0000_0000: the host threads' 256 MiB stacks follow the module window). XNU's own
ranges (`vm_map_range_configure`: a random 1 TiB data range in 0x61..0x7f TiB, nano malloc at 96 TiB) are far above.

**The hypotheses.** (a) is the cause, in its "the system's own reserved range" form: the range is not free at the
reservation in about one start in eight, and it is taken before our first instruction. (b) disproved: started by
hand with no parent it fails the same way, and the successor is a plain spawn (a new address space). (c)
disproved: no parent exists in those starts; the first program dies of it too. The "start race" of R15 and
MAC-LEAKS is a per-start draw of the allocator's random placement, not a race: `claim_fixed` cannot be early enough.

**The lead's 2 of 2.** Both recorded starts of program 1 died; at the 4 in 26 measured here that is bad luck (about 2 %), and
nothing measured here makes a spawned start different from one by hand. The fix is judged on repeated starts.

## The fix

macOS only (`cfg(target_os = "macos")`; Windows and Linux constants are the same literals as before):

- `runtime/src/mem.rs` `KERNEL_BASE` = `0x0FFF_0000_0000` and `runtime/src/hostfn.rs` `HOSTFN_BASE` =
  `0x0FFF_1000_0000`: right under the stack, heap and alias block (16 TiB, there since R15), outside the
  allocator's window. The order modules < kernel region < host functions < stack/heap/alias is unchanged, so every
  comparison against the two constants keeps its meaning. Both stay fixed and are still claimed first.
- `describe_taken` on macOS asks the kernel (`macos::kernel_region`, `mach_vm_region`) when the runtime's own
  table has nothing, so a "taken" error names the foreign mapping.

Tests (`cargo test --release -p runtime`: 72 pass, 69 before; `-p os` 197):

| Test (`mem::tests`) | Asserts | Against the old addresses |
|---|---|---|
| `macos_fixed_regions_are_outside_the_system_allocators_window` | both regions at or above 512 GiB, under the stack/heap block, host functions right after the kernel region | fails (`0x7f00000000: below 512 GiB is the system's`) |
| `macos_fixed_regions_are_free` | both can be reserved in the test process | failed in 11 of 80 processes, the message naming the holder (`0x7c45400000..0x7f44000000, 0x2fec00000 bytes, no access, at most no access`); with the new addresses 0 of 200 |
| `a_foreign_mapping_is_named` | `describe_taken` names an `mmap` made past the runtime, and still describes the runtime's own reservation | not run against the old function (it returned an empty string for any address outside the runtime's table) |

## Which program is which (found in the runs)

Shadow Generations runs in **program 0**: with Shadow selected, A opens "Shadow's Story" in the same process and
New Game starts Space Colony ARK there (no `exec:` line in any `shadow-mac` run). **Program 1 is Sonic
Generations** (the baseline's program 1 shows its "PRESS ANY BUTTON" title; the `sonic` scenario says "successor
process"). The `shadow` scenario reached ExecuteProgram on this Mac only because its presses are too early here:
the autosave notice is still up at 75 s and the title's music starts at ~91 s with a warm cache (the scenario
presses at 40-52 s), so the selection is still on Sonic Generations when its later A presses and `skip_hold.txt`
arrive, and the game starts program 1. The fatal line was program 1's (or program 0's) bad draw at that start; the
`shadow` route itself needs waits that fit this Mac, not program 1.

`scripts/scenarios.toml` `shadow-mac` (a proposal, `shadow` unchanged): the same presses, replays and shots with
this Mac's waits (title at 95 s, 32 s after `skip_hold.txt`), plus a shot of the Shadow's Story menu.

## Runs (2026-12-11; nothing else of nxrs ran; the builds and tests of this wave did not overlap a run)

Baseline (the lead's build of the base, `016f7f1` + docs, cache warm):

| Run | Result |
|---|---|
| `build/play/20261211-100847-shadow` | program 0 died at 0.169 s: `FATAL: memory: the kernel region 0x7f00000000+0x10000000 is taken` |
| `build/play/20261211-100904-shadow` | 29/29, exit -1 (the harness's quit of the successor); loading at 40 s and 52 s, game select on Sonic Generations at 120 s, `exec: program 0 -> program 1` at 123.3 s, program 1 started (this draw was good) and shows Sonic Generations' title from shot 09; 0 red lines; the FPS window is off the route |

Starts of program 1 by hand: base 4 dead of 26; fixed build (`5ca410d`) 0 dead of 56 that reached the first present.

Fixed build (`5ca410d`, Sonic rebuilt from this worktree, `build/play/relink-sonic-5ca410d.log`; the `.ini` files
and the save restored from `build/backup/20261211-sonic-p1-start` and equal to the lead's copy by `diff -rq`, also
after the runs). All sheets read.

`shadow`, unchanged (on this Mac its presses start program 1, the way A8 was seen):

| Run | Steps | ExecuteProgram | Program 1 | Red lines | FPS in [130, 202] (off the route) | Memory |
|---|---|---|---|---|---|---|
| `20261211-110323-shadow-fixed-1` | 29/29 | 123.3 s | first present 1.56 s after its start, Sonic Generations' title and menu in shots 08-11, graceful exit at 81 s | 0 | 27.4 | 2616 -> 2598 MB |
| `20261211-110648-shadow-fixed-2` | 29/29 | 123.3 s | first present 1.50 s, title in shots 07-11 | 0 | 27.4 | 2611 -> 2623 MB |
| `20261211-111014-shadow-fixed-3` | 29/29 | 124.3 s | first present 1.52 s, title in shots 07-11 | 0 | 25.3 | 2607 -> 2646 MB |

Exit code -1 in all three and in the baseline: the harness cannot read the exit code of a successor it did not
start (`play.py`); each log ends with the control pipe's quit and `Exit.`.

`shadow-mac` (Shadow Generations, program 0):

| Run | Steps | Reached | Red lines | FPS in the window | Stage only (290-350 s) | Memory over the window |
|---|---|---|---|---|---|---|
| `20261211-103257-warmup1` (cold cache, first waits) | 30/30 | game select on Shadow, Shadow's Story, the stage (rail, rings) | 3 (below) | 20.8 in [259, 331] | - | 3149 -> 3906 MB |
| `20261211-103909-shadowmac-1` (first waits) | 30/30 | the same; "title" at 75 s is the autosave notice, "rail" at 261 s is the loading screen | 3 | 23.3 in [259, 331] | - | 3241 -> 3679 MB |
| `20261211-104538-shadowmac-2` | 30/30 | title, game select on Shadow, Shadow's Story, the rail at 00:00, the stage through shot 11; "end" black | 3 | 24.6 in [278, 350] | 27.1 | 3624 -> 4100 MB |
| `20261211-105132-shadowmac-3` | 30/30 | the same, all stage shots drawn | 4 | 24.8 | 27.6 | 3682 -> 3977 MB |
| `20261211-105727-shadowmac-4` | 30/30 | the same, but the stage loaded ~9 s later (movie line at 239.0 s, 230.5 s in the two before): "rail" is the loading screen, "road" black | 3 | 17.8 | 19.9 | 3513 -> 3944 MB |

Red lines in every `shadow-mac` run, none of them this wave's: `movie: decoder … cannot decode: libvpx has no
macOS build (docs/43 P2-M10)` once (the intro: "new game" is black), and `texture ID 356: target 1 bound where
the shader samples target 2` 2-3 times in the stage (with `stand-in` lines for texture ID 0 and 356). The first
seconds of the stage stutter (gate: up to 158 segments translated again in 600 frames; 5 % low 8-10 FPS).

The first program is as in the lead's `-082227-shadow`: the same title ("PRESS ANY BUTTON") and the same game
select, 30 FPS in the menus.

## Left open

- The module window stays in 448..512 GiB. Nothing measured puts the allocator's reservation under
  0x71_8200_0000, but that bound is measured on one macOS version, not documented; pthread puts thread stacks
  from 0x70_0000_0000 up, so a thread started before `claim_fixed` could take the window's base (not seen).
- `shadow`'s waits do not fit this Mac (first program: title at ~91 s; stage ~71 s after New Game, +-9 s between
  runs). `shadow-mac` is the proposal; a scenario that waits for the game instead of the clock would hold better.
- Windows and Linux: the constants are the same literals under `cfg(not(target_os = "macos"))`; not built or run
  here.
- `graphics/src/vk/capture.rs` `GUEST_HI` and `os/src/gamefix/mkw.rs` `host_region` still speak of the 39-bit
  space below the kernel region; on macOS the heap was already above it. Not changed.
- A rebuild also removes `threads.txt`, the ASTC pack and the pipeline cache beside the `.ini` (A6).

Not changed: the module window (0x70_0000_0000, the translator's layout). It is below the allocator's lowest
measured start (0x71_8200_0000), so a module window under ~6 GiB is clear of it by measurement, not by a documented
bound.
