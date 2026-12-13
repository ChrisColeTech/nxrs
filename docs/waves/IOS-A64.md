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
