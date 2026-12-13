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
