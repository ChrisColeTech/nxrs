# 3DS-MOON - Pokémon Moon (.cia) through the whole pipeline to gameplay

Brief: lead, 2026-11-28 (the owner asked how far the `.cia` gets with the build and gameplay, with every issue
documented). Worktree `D:\Projects\RecompLauncherEngine-3DS-MOON`, branch `3DS-MOON`, base `34db14c`
(gameplay-harness). Title: Pokémon Moon, `P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon
Moon-USA-RF-Retail.cia` (read-only). GPU: `NXGFX_GPU=1`. Evidence: this worktree's `build\MOON\` (logs) and
`build\play\` (runs). Issues: `docs/waves/3DS-CIA.md`'s table, C-14 onward.

## Plan

1. **Library + build.** Moon is not in the owner's library. Add it through the launcher's own add + build path
   (`nxrs.exe --library <the real library.json> --build-output <its default folder> --smoke-build <the .cia>`,
   as 3DS-RUN added Sonic), `NXRS_BUILD` pointing at this worktree's `nxrs-build` (env only), below-normal
   priority. Record the time, the sizes (C, objects, DLL), and every compile/link/size issue.
2. **Run.** `[moon3ds]` in `scripts/scenarios.toml`: boot, logos, title, the opening and new-game screens,
   then character creation / first movement as far as it goes, with shots. `py scripts/play.py moon3ds --env
   NXGFX_GPU=1 --faults`; read report.md and the sheets; one rebuild with the `discovered.tsv` hints, re-run.
3. **Push to first controllable gameplay.** Small contained defects with a clear spec get fixed with tests
   (expected first: `ldr:ro`, refused today: Moon ships 115 CROs and loads them at run time; then services
   Sonic never opened: cecd, frd, boss, nim, am, ...). Real CRO loading if Moon needs it (3dbrew `CRO0`,
   `RO Services`; Citra/Azahar `cro_helper.cpp` as the reference). Larger engine/GPU blockers go in the table
   with evidence and an owner wave.
4. **Issues** C-14.. in `3DS-CIA.md`; outcome here (run folders, report.md excerpts).

## Expected files

| File | What |
|---|---|
| `src/os3ds/src/services/ldr_ro.rs` (+ a `cro` module if loading is built) | CRO loading |
| `src/os3ds/src/services/*.rs`, `hle.rs` | services/commands Moon needs |
| `src/front3ds`, `src/gpu3ds`, `src/runtime3ds` | only what a Moon blocker proves |
| `scripts/scenarios.toml`, `scripts/checkpoints.json` | `[moon3ds]` |
| `docs/waves/3DS-CIA.md` | issues C-14.. |
| this document | plan and outcome |

## Outcome

### Library (what changed in `%LOCALAPPDATA%\nxrs\library.json`)

One entry, added by the launcher's own add + build path (no hand edit):
`D:\Projects\RecompLauncherEngine\dist\nxrs\nxrs.exe --library "%LOCALAPPDATA%\nxrs\library.json" --build-output
"P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\nxrs\Pokemon Moon" --smoke-build "<the .cia>"` with `NXRS_BUILD` = this
worktree's `nxrs-build.exe` (env only), started below normal. Entry: id `22ef0d74-5477-4063-9949-bd66fdd84199`,
title **Pokémon Moon** (the SMDH short title), source and builtSource the `.cia`, buildDir
`P:/Games/Nintendo/DUMPS/Pokemon Moon (cia)/nxrs/Pokemon Moon` (the launcher's default layout), cover
`artwork\22ef0d74-…-cover.smdh`, renderer vulkan, lastBuilt 2026-11-28T14:56:31. A diff against a copy taken before
the add shows nothing else changed (21 -> 22 games, no other key or entry). Relinks:
`nxrs.exe --library … --select-title "Pokémon Moon" --build` (from PowerShell: a `.cmd` cannot pass the `é`).

### Build

`build\MOON\moon-smoke-build.log`, the build folder's `Pokemon Moon.build.log`:

| Stage | Time | Output |
|---|---|---|
| open + decrypt | < 1 s | `3DS keys: builtin`, exe at 0x00100000 (4.6 MB) + 115 CROs |
| translate | 17.2 s | 526 C files, 721.5 MB, 75,361 functions (188,111 entry points in the table) |
| data | 5.9 s | RomFS 665 files, 3023.8 MB extracted into `Pokemon Moon_data\romfs` |
| compile (clang, 3DS flags, 8 jobs, below normal) | 386.2 s | 527 units |
| link | 1.0 s | `Pokemon Moon_code.dll` 308 MB + `Pokemon Moon.exe` 11 KB |
| whole add + build | 6 min 50 s wall | `@result ok`, "Build complete" |

No compile error, no link error, no size limit hit: the 721 MB of C and 308 MB DLL built on the first try. A relink
after an engine change reuses every object (3 s). C-01 is closed by 3DS-RUN's link on a real `.cia`. A rebuild that
takes new `discovered.tsv` hints recompiles all 527 units (6-7.5 min; C-18).

### Runs (`py scripts/play.py moon3ds --env NXGFX_GPU=1 --faults`, this worktree's `build\play\`)

Every run waited until no other wave's game and no GPU Chrome was running (other sessions' Switch waves and MKW runs
shared the machine; builds ran beside them).

| run | engine | how far | stop |
|---|---|---|---|
| `20261128-145918-moon3ds` (baseline) | base + CRO loading not yet linked | 0 frames; thread 0 spins at 0x1074c0 from 1.6 s | C-14 (64 MiB memory mode -> SDK panic), C-15 (RomFS image of the .cia not readable) |
| `20261128-152302-moon3ds` | C-14, C-15, C-16 fixed | heap init passes ("memory mode 3, 80 MiB"), RomFS image decrypted on read (`+0x638940, 0xbcfd1f8f bytes`), C++ constructors start; 0 frames, 170k interpreted blocks/s at 0x100f00 | C-17 (interpreter interworking) |
| `20261128-153834-moon3ds` | + C-17, 7 hints | 53 constructors run; 40 guest faults then a loop at 0x103ee8 | C-19 (Thumb BLX link) |
| `20261128-155641-moon3ds` | + C-19, 53 hints | srv, APT Initialize + the wakeup parameter, ndm, 2 threads; 8 interpreted blocks in all | C-20 (fs 0x0861/0x0862) -> `err:f Throw` |
| `20261128-160510-moon3ds` | + C-20 | fs up, the SelfNCCH RomFS read (decrypted) for the IVFC header and tables, 4 threads | C-22 (srv Subscribe) -> Throw |
| `20261128-161025-moon3ds` | + C-22 | **ldr:ro Initialize maps the CRS** (0x869000), 8 threads, **frame 1 presented** (black) | C-23 (cfg 0x0004; frd:u, boss:U) -> Throw |
| `20261128-161300-moon3ds` | + C-23 | frd/boss refusals no longer stop it | C-24 (cfg block 0x000B0001) -> Throw |
| `20261128-161610-moon3ds` | + C-24 (first half) | the same | cfg block 0x000B0003 -> Throw (C-24, second half: the whole Azahar default set) |
| `20261128-161853-moon3ds` | + C-24 | no throw; all cfg reads answered | C-25: a formatter loop over pointer 0x5910521 (300k faults/s) after the refused frd reads; "hung" at 32 s |
| `20261128-163355-moon3ds` (final) | + C-25, 52 more hints | frd answered; the loop is unchanged | **C-26 (open)** |
| `20261128-163529-moon3ds` (diagnostic, 40 s) | final, `RUNTIME3DS_PROBE=1` + `RUNTIME3DS_PC` | first fault: 16 reads at 0x1000000f in the interpreted constructor 0x51085c | (diagnosis only) |

report.md of the final run:

```
# moon3ds: hung
- ran 32.6 s, steps 5/88
- exit: still running when stopped (killed)
- FPS in [60, 400] s: mean 0.0, 5% low 0.0, min 0.0 (target 30); 1 frames
| fault | 31 | 0 | 1.8 | 31.9 | - | `3ds guest fault: 353096 new, 353096 in all (last at 0x5910521)` |
| capture | 1 | 0 | 0.5 | 0.5 | - | `3ds fault capture 1: a black frame at present 1: …\faults\fault-01-p1.png (400x480)` |
| gap | 3 | 0 | 1.8 | 1.8 | - | `3ds gap: apt: AppletUtility 0x7 has no applet manager behind it (answered 0)` |
| interp | 5612872 | 0 | 1.8 | 31.9 | 179985 / 211847 at 2 s | `frames 0-1: 211847 interp` |
```

### Sheets read

Every run's `sheet-1.png` (and the baseline's two): all shots black. The baseline never presented (0 frames);
from `20261128-161025` on there is exactly one present (frame 1), black in the shot and in the fault capture
`fault-01-p1.png` (the first buffer swap, a clear). No logo, title, menu or opening was drawn; no scenario step past
`02-logos` matters yet. Stills prove nothing here beyond "nothing drawn".

### How far it got

Boot, not gameplay. In order, Moon now: maps at the 80 MiB memory mode, inits its heap, runs its C++ constructors
(interpreted where untranslated), brings up srv (EnableNotification, Subscribe), APT (Initialize, the wakeup
parameter, AppletUtility), fs (InitializeWithSdkVersion, SetPriority), reads its RomFS through the decrypting
reader (IVFC header, directory and file tables, many data reads), maps its CRS through **ldr:ro Initialize**
(0x869000, 0x57000 bytes), starts 8 threads, presents one (black) frame, reads every cfg block it asks for
(country/province names, coordinates, …), opens frd and boss, and then loops in a string formatter over an
unmapped pointer (C-26). It has not yet called LoadCRO, so the CRO loader is proven only by its unit tests and by
Initialize on the real CRS.

### Fixes (each with its test; all in os3ds/runtime3ds/front3ds, no shared crate touched)

| issue | fix | test |
|---|---|---|
| C-16 | real CRO loading: `services/cro.rs` (Rebase/Link/Unlink/Register/Unregister/Fix/ClearRelocations/Unrebase over guest memory, per Azahar `cro_helper.cpp`), `ldr_ro.rs` (Initialize, LoadCRO/LoadCRO_New, UnloadCRO, LinkCRO, UnlinkCRO, Shutdown; the buffer copied to the mapping address read-only, back at unload; the module base placed for the recompiled code) | `cro_tests.rs`: a synthetic CRS + two CROs laid out per 3dbrew: rebase (segments, .data/.bss buffers, internal relocation into the image's .data), unresolved imports, link to the CRS, an earlier module's import resolved by a later module's export, unlink, register/unregister lists, fix level 3, unrebase, two format errors; `devices.rs`: RO's own refusals |
| C-14 | `launch::memory_mode` from the exheader; config page, heap region and the commit resource limit follow it | `the_memory_mode_comes_from_the_exheader`, `resource_limits_match_the_application_category` |
| C-15 | `hle::ImageReader`; `front3ds/src/romfs.rs` serves an encrypted dump/.cia through `DecryptingSource` | `the_romfs_range_reads_through_a_reader_at_the_ncch`, `fs_paths` SelfNCCH test on the reader |
| C-17 | interpreter: ARM `LDM` to pc and Thumb `BLX Rm` interwork; BLX links +2 | `thumb_blx_and_arm_pop_pc_interwork` (fails before, passes after) |
| C-19 | interpreter: Thumb BL/BLX pair links bit 0 | `thumb_blx_immediate_links_a_thumb_return` (fails before, passes after) |
| C-20 | fs InitializeWithSdkVersion/SetPriority/GetPriority | `initialize_with_sdk_version_and_the_priority_answer` |
| C-22 | srv Subscribe/Unsubscribe/ReceiveNotification/PublishToSubscriber | `notification_subscriptions_answer` |
| C-23 | cfg GetRegionCanadaUSA; frd:u registered (SetClientSdkVersion); boss:U InitializeSession | `moon_boot_handshakes_answer_and_the_rest_stays_refused` |
| C-24 | cfg: Azahar's whole default block set (names 0x800, coordinates, …) | `the_country_and_province_name_blocks_are_held` |
| C-25 | frd GetMyFriendKey/GetMyPresence/GetFriendKeyList as Azahar answers them | the same devices test |

Not fixed (owner rows): C-18 (hints recompile all), C-21 (hinted starts stay interpreted), C-26 (the stop).

Final test run (below normal, `build\MOON\test-final.log`): `cargo test --release -p os3ds -p runtime3ds -p
front3ds`: **128 passed, 0 failed**; `py -m unittest scripts.test_play`: 13 OK. No shared crate (`os`, `front`,
`graphics`, `runtime`) was changed, so their suites were not re-run. `scripts/checkpoints.json` has no moon3ds
reference yet: nothing is drawn to check a route against.

### Unproven / next

- **Next blocker: C-26.** Trace the interpreted constructor 0x51085c (its 16 reads at 0x1000000f) against the
  translated code and the ARM ARM; find the formatter's caller (a stack dump at 0x2ffbe0) and where 0x5910521 comes
  from. C-21 (why 0x51085c stays interpreted after the hints) is the cheaper half: once it is translated the
  interpreter is out of that path.
- LoadCRO on a real CRO, UnloadCRO and the CRO code running from its mapping: unit-tested only (Moon has not reached
  its first LoadCRO).
- The CRO mapping is a copy, not an alias: the title's buffer and the mapping diverge while loaded (RO owns the
  buffer then, so a title has no reason to touch it); the bytes go back at unload.
- frd/boss beyond the answered commands, apt AppletUtility 0x7/0x4, gsp::Lcd, ac:u, http:C, and everything
  graphical (Moon's GPU demands are not reached yet).

