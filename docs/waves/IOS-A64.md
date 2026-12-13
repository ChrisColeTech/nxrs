# IOS-A64 — native iOS AOT app, Odyssey (base 9c93008)

Plan before code: use docs/47 §B2 option 1, the lead's device measurement (5 GiB fixed at
12 GiB, 6 GiB aggregate; §8k is absent at this base). Size the original NSP and translated
modules including NROs, reserve early without replacing existing mappings, bound the pool,
stack, alias, modules, kernel and host calls, and reuse Darwin write watch and file backing.
Use a simulator-specific base if its system reservations require it. Keep guest pages data;
link generated objects into the signed app. Preserve the desktop and A32 branches.

Expected files: translator loader/layout, runtime mem/hostfn and Darwin backing as needed,
CLI pipeline/ios/cc, tests, contract and this document. Check the registered paths before
building; only new iOS outputs in the Odyssey library. Release-test changed crates, cross-build
front, build via nxrs-build, inspect IPA, try play.py on simulator GPU 0 with isolated save,
read captures/logs. Keep incremental disk below 45 GiB. Hardware verification belongs to lead.

Source (owner correction): `/Users/chris/games/Super Mario Odyssey [0100000000010000]/Super Mario Odyssey [0100000000010000][v0].nsp`.
Baseline `nxrs-build build` on this NSP with `--target ios --sign none` exited 1: only
32-bit titles supported. No existing build folder is a build input.

## Layout and build

`nxrs-build build "<NSP above>" --keys "/Users/chris/games/App Keys/prod.keys" -o SuperMarioOdyssey --target ios --sign none`
(simulator: `--target ios-sim`, omit `--sign`). Both outputs are new default directories
beside the NSP. Version 1.0.0, main `3ca12dfaaf9c82da064d1698df79cda1`, title-only match
to the v393216 profile. From this build's `layout.json`:

| Module | Device base | Image size |
|---|---:|---:|
| main | `0x400000000` | `0x25a8000` |
| subsdk0 | `0x402600000` | `0x6bb000` |
| sdk | `0x402e00000` | `0xa11000` |

Module span `0x3811000`, rounded to `0x3820000` by the runtime. 115,558 functions,
125 objects. 27,210 shaders from 4,636 files, 0 failures. The translator already accepts
an arbitrary base. Key it in the CLI; check the resulting layout including NROs and stubs;
use iOS clang, SDK and the existing static link and signing path, no desktop capture boot.

At 12 GiB on device (448 GiB on simulator), claim 4096 MiB for stack, heap and alias,
256 MiB for modules plus shared views, 256 MiB for the kernel, 1 MiB for inaccessible
host-call addresses. Total 4609 MiB, leaving 1535 MiB of the measured 6 GiB for other
allocations, **not** a guarantee those allocations fit. ASLR ends before the kernel.
The original program's META system resource is zero, unlike the profile default;
its `0xcd500000` pool needs a large heap. Stack/heap/alias = 256/3328/512 MiB;
for virtual-address-memory programs the latter two swap. Reject oversized pools.
Use the A32 file policy on the A64 low block only after claiming it without overwrite.
Darwin uses snapshot comparisons, no push write watch. Partial file-page releases clear
the freed guest bytes and preserve neighbours. Discovery output goes to Documents.

## First simulator run

`build/play/20261213-072228-ios-a64-odyssey` (smoke, GPU 0, render diagnostics):
read report and log. No metrics, shots, checks or anomaly counts. The simulator reports
zero available memory, so the automatic policy chose anonymous pages. 240,996 relocations,
350 host bindings, heap 3.36 GB. Fatal null read at SDK+`0x14f724` in `nninitStartup`.
The NSP's dynamic symbols and generated C identify `oe::EnableGamePlayRecording`:
after creating 96 MiB transfer memory it calls `am::GetApplicationFunctions` through GOT
`sdk+0x9143f0` and reads its vtable. The engine owns `oe::Initialize`; no console
application-functions object exists. The iOS A64 host must own this API too: report
recording unsupported, log void requests, never claim the guest's buffer.

## Verification

Release tests: `cargo test --release -p nxrs-cli -p runtime -p os`, then the affected
packages after changes. CLI 92 passed / 3 ignored, runtime 111 passed / 1 ignored
(including ABI and doc test), OS 237 passed. New tests cover the selected SDK and
triple, crossed target bases and module overflow, both memory splits and ASLR limit,
partial-page unmap and reuse, NPDM precedence and the iOS recording capability.
They were added with the changes, not run red beforehand. The old CLI refusal and
the pre-fix SDK fault above were observed on the NSP. Cross-build:
`cargo build --release -p front --target aarch64-apple-ios --target aarch64-apple-ios-sim`.

Simulator iPad (A16), iOS 26.0, no pre-existing container for this title. All runs
`scripts/play.py smoke --ios-sim 033DF7FE-BC8B-4641-BEB4-C066E631F028 --exe "<sim app>" --env NXGFX_GPU=0`.
`build/play/20261213-072513-ios-a64-oe` added `--env NXRS_GUEST_FILE=1 --env NXRT_TRACE=host --diag render`.
The log confirms four 1 GiB files, 351 bindings, all three initializers, `nnMain`,
mounting the RomFS and initializing graphics. The report has one pipeline anomaly
at 2.54 s: `nvnDeviceInitialize` fails on the simulator GPU (384 samplers required vs
16; 1912 resources vs 62). Then a fatal read at `0x30` near main+`0x775bc8`.
No metrics or frames, nothing near screenshots, no route checks. No save existed.

`build/play/20261213-072735-ios-a64-final` after limiting the recording API to A64:
normal simulator defaults, anonymous; same result (one pipeline line, 1.83 s).
Final layout claims **one** contiguous 4609 MiB reservation before the Darwin page
state allocation can take a later span. `build/play/20261213-073046-ios-a64-window`
(`--env NXRS_GUEST_FILE=1 --diag render`) verified the single claim with file backing:
`nnMain` at OS 1.909 s, same simulator limit (one pipeline line at graphics 1.71 s)
and same fatal read. Read all reports and logs: neither run presented a frame or
produced a screenshot, sheet, route check or metrics. Simulator Documents contained
only the ini, no saves; returned simulator to shutdown. No physical device used.

## Device handoff

`/Users/chris/games/Super Mario Odyssey [0100000000010000]/nxrs-ios/SuperMarioOdyssey/SuperMarioOdyssey.ipa`
from `a4e2e63`, 5,291,250,932 bytes. The unpacked app is beside it in `Payload`.
`unzip -tq` passed. ZIP64, 59,155 unique entries, executable 0755, no dylibs or
build objects. `vtool`: IOS 17.0 arm64; bundle `com.nxrs.t0100000000010000`.
Unsigned per `--sign none`: ad-hoc executable with increased-memory-limit entitlement,
no team or resource seal (`ios::finish_app` removes it intentionally). `codesign`
verified the executable with `--ignore-resources`; strict device bundle verification
fails without that seal. The simulator bundle passed strict verification. Lead must
sign the complete device app with its profile before installing. Check `[mem] iOS A64`,
guest file decision, host thread reservations and first present. Hardware VA availability,
memory pressure, rendering, audio and gameplay remain unproven.

Final evidence: `build/{cross,device,sim,test}-window.log`, `build/test-{cli,oe}.log`,
`build/ipa-test.log` and the run directories above. Disk: about 32 GiB including the
installed simulator app (target 6.4 GiB, device 12 GiB, simulator build 6.9 GiB,
installed app 6.4 GiB); 93 GiB free at finish vs 123 GiB at start on the shared disk.
