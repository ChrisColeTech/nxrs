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

Not changed: the module window (0x70_0000_0000, the translator's layout). It is below the allocator's lowest
measured start (0x71_8200_0000), so a module window under ~6 GiB is clear of it by measurement, not by a documented
bound.
