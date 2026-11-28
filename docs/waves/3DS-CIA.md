# 3DS-CIA — review and end-to-end test of the .cia pipeline

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-E2E`, branch `3DS-E2E`, base
`6ebff06` (gameplay-harness). Subject: the `.cia` input only (no `.3ds` is built, staged or run; Sonic is
3DS-RUN's). The file: `P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon Moon-USA-RF-Retail.cia`
(3,204,266,304 bytes, read-only). Evidence: `D:\Projects\RecompLauncherEngine\build\DS\CIA\` (the files named
below; the `W1`..`W4` subfolders there belong to the CIA-W waves). No GPU, no game run (gameplay waits for
3DS-RUN and the lead).

## Plan

1. Review the `.cia` plan (`docs/36` §2/§7/§10 D2, and `docs/37`, which superseded D2 on 2026-11-28) against
   `src/translator3ds/src/{rom.rs,title.rs,lib.rs}`, `src/cia3ds/src/*`, the 3DS branch of
   `src/cli/src/{pipeline.rs,main.rs}` and the launcher's `.cia` source check and SMDH decode
   (`src/launcher/src/services/{sources.rs,artwork_decode.rs}`), against 3dbrew's CIA, TMD, Ticket, NCCH,
   ExeFS, RomFS, SMDH and seeddb layouts: multi-content CIAs, title-key encryption, NCCH crypto (original,
   7.x, New 3DS slots, seed), offsets past u32, error messages. Findings with file:line and severity.
2. Tests: `cargo test --release -p translator3ds -p nxrs-cli -p cia3ds`, the opt-in real-file tests with their
   env, the launcher `cargo test`; counts, and whether a real-shaped (multi-content) CIA is exercised.
3. The real `.cia` through the normal paths: launcher import on a library copy (`NXRS_DATA_DIR`, PrintWindow
   captures ≥ 20 s apart, closed by PID), then `nxrs-build build <the .cia>` into the copy's build folder; per
   stage time and output; where it stops, the exact message, whether the stop is correct.
4. Encryption: verify the earlier claims with my own reads (header, sections, alignment, TMD records, each
   content's NCCH flags, ExeFS/RomFS, ticket title key) and whether detection judges by the flag alone.
   Docs/37 shows the decrypt lane is already in-tree (built-in retail key set, owner directive 2026-11-28), so
   the brief's step 4 becomes: check that lane on the real file and record its gaps; no new key lane is
   designed against an owner decision (docs/37 §4: no key-file override).
5. The issues table below; commit on `3DS-E2E`.

Expected files: this document only (findings are reported, not fixed: the brief asks for review, test and an
issues list).

## The brief's premise, checked first

The brief says W1 and the lead found the `.cia` "can therefore only be refused". That was true at W1
(2026-11-27); since then the owner superseded D2 (2026-11-28) and the CIA decrypt track (CIA-W0..W4, merged,
`docs/37`, ledger rows 78-82) put a decrypt-on-read source (`src/cia3ds`) with a built-in retail key set into
the normal pipeline. On this base the `.cia` is not refused: it decrypts, verifies and stages (below). The
encryption facts the earlier claim rested on are all correct (my reads, next section); the conclusion is
outdated. Step 4 of the brief (design a user-keys lane) is therefore not done: an owner decision
(docs/37 §4: "the built-in set is used as-is; no key-file override") excludes it (docs/31 §6), and the lane
it would have unblocked already exists. Its remaining gaps are issues below.

## Encryption verdict: my own reads

Read-only structural reads of the file (scratch script, no keys involved; output
`build\DS\CIA\moon-structure.txt`):

| What | Read |
|---|---|
| CIA header | size 0x2020, type 0, version 0; cert 0xA00, ticket 0x350, TMD 0xB64, meta 0, content size 0xBEFD0000; file 0xBEFD3940 |
| Sections | cert 0x2040, ticket 0x2A40, TMD 0x2DC0, contents 0x3940; every section 64-byte aligned from file offset 0 (naive header+sizes would put the TMD at 0x2D70); contents end exactly at the file end (no meta) |
| Content bitmap | indices 0 and 1 present |
| Ticket | sig 0x00010004 (RSA-2048), issuer `Root-CA00000003-XS0000000c`, title id 0004000000175E00, common-key index 0; the title-key field (ticket data +0x7F = ticket +0x1BF) holds the `RikuKH3…` placeholder (a repack, no real title key) |
| TMD | sig 0x00010004, issuer `Root-CA00000003-CP0000000b`, title id 0004000000175E00, title version 0, **2 content records** |
| Record 0 | id 0, index 0, type 0x0000 (no CIA-level/title-key encryption), size 0xBEDD7000, at 0x3940, NCCH |
| Record 1 | id 1, index 1, type 0x0000, size 0x1F9000, at 0xBEDDA940, NCCH `CTR-P-CTAP` (partition 0005000000175E00: the e-manual) |
| Content 0 NCCH | v2, program id 0004000000175E00, `CTR-P-BNEA`, flags `00 00 00 01 01 03 00 00`: **flags[3]=0x01 (7.x secondary key, slot 0x25), flags[6]=0, flags[7]=0x00** (not NoCrypto, not fixed key, not seed); seed check 0 |
| Content 0 regions | ExHeader 0x400 at +0x200: stored SHA-256 does **not** match the raw bytes; ExeFS +0x2E00 size 0x631000 (hash region 0x200): header bytes are not names, superblock hash does not match raw; RomFS +0x634000 size 0xBE7A3000: first bytes not `IVFC`. **Ciphertext throughout.** RomFS ends at 0xBEDDA940 (past 2 GiB, under 4 GiB) |
| Content 1 NCCH | v0, flags[3]=0x00 (original key), flags[7]=0x00, no ExHeader/ExeFS, RomFS +0x1000 size 0x1F8000: ciphertext |

So: content 0 is not title-key encrypted, NCCH flags[3]=1, flags[7]=0, ExeFS ciphertext — every earlier
point holds. With the in-tree built-in keys the decrypting source opens it and all three stored NCCH hashes
verify (opt-in real test below, and the E2E build).

**Detection by the flag alone?** No, on this base. `rom.rs:455-461` decides by the stored ExHeader SHA-256:
plaintext when it matches (or flags[7] has NoCrypto), else the decrypting source. Sonic's decrypted `.3ds`
(header read only, `build\DS\CIA\sonic-header.txt`): flags `00 00 00 00 01 03 00 00` (flags[7]=0) yet the
ExHeader hash matches the raw bytes, the ExeFS header reads `.code`, the superblock hash matches and the RomFS
starts `IVFC` — the probe takes the plaintext path. The **launcher** still judges by the flags
(`sources.rs:72`, issue C-07).

## Review: plan and code against 3dbrew

Sources: 3dbrew CIA, TMD, Ticket, NCCH, ExeFS, RomFS, SMDH and "Seed database" pages (as summarised in
docs/37 §2-3, which is itself right on every point below except where noted), checked against the real file's
bytes above. Severity: **High** = wrong result on a real input class; **Medium** = wrong/misleading behaviour
or a silent loss; **Low** = robustness, wording.

| # | Sev | Where | Finding |
|---|---|---|---|
| R1 | High | `src/cia3ds/src/cia.rs:31,500` | The ticket's encrypted title key is read at ticket data **+0x1BF** (absolute ticket +0x2FF). 3dbrew: ticket data +0x7F (absolute +0x1BF with the 0x140 RSA-2048 signature block). docs/37 §2.1 lists "+0x1BF" in a list of data-relative offsets, which is where the mix-up came from. On Moon the real field (ticket +0x1BF) holds `RikuKH3…`; cia3ds reads 16 zero bytes. Every CIA whose content record sets the CBC bit (eShop/CDN-built CIAs) would derive a wrong title key and fail as "SHA-256 mismatch". Moon is unaffected (type 0). The unit test (`cia.rs:625`) writes its fixture at the same wrong offset. |
| R2 | Medium | `src/cia3ds/src/ncch.rs:563-570` | `flags[3]` → slot maps `2 → 0x18`, `3 → 0x1B`. 3dbrew (and docs/37 §3.2 itself: "10 → 0x18, 11 → 0x1B"): the values are **0x0A** and **0x0B**. New 3DS-only titles are refused "flags[3] = 10 does not map to a known secondary crypto slot" although the built-in set has KeyX 0x18 and 0x1B (names checked, values not printed). `tests/synthetic.rs:317` tests slots 0, 2, 3, so it agrees with the bug. |
| R3 | Medium | `src/cia3ds/src/seeddb.rs:3-15,66-80` | The seeddb parser expects headerless 24-byte records. The `seeddb.bin` that GodMode9/ctrtool/Citra use has a 0x10-byte header (u32 count + 12 padding) and 0x20-byte records (title id, 16-byte seed, 8 padding). A real file is refused as "not a multiple of 24" or misparsed; every seed-crypto title then fails. Synthetic test only. Not reachable with Moon (no seed). |
| R4 | Medium | `src/launcher/src/services/artwork_decode.rs:36-78` | SMDH decode is off layout: titles read from 0x10 (3dbrew: 0x08) with fields 0x40/0x80/0x40 bytes (3dbrew: 0x80/0x100/0x80); the large icon read linearly at 0x2480 (3dbrew: **0x24C0**, 8×8 tiles in Morton order). Real results: Moon's short title decodes as `mon Moon` (should be `Pokémon Moon`), Sonic's as `C GENERATIONS` (W1 reported this string without noticing), long title and publisher empty; the icon is noise (`build\DS\CIA\smdh-moon-launcher.png`) where the 3dbrew decode is the Moon icon (`smdh-moon-3dbrew.png`). The test fixture (`sources3ds_tests.rs:12-31`) is built with the same wrong offsets and a single-colour icon, so tiling and offset are invisible to it. |
| R5 | Medium | `src/launcher/src/services/sources.rs:63-76,130-132`, `constants/words_library.rs:17-18` | The launcher still refuses by header flags, not the engine's probe: an NCCH with `flags[3] != 0` and no NoCrypto is "encrypted" (a 7.x/N3DS `.3ds`/`.cxi`, encrypted *or* decrypted-without-NoCrypto, is refused though the engine opens both), an NCCH with `flags[3] = 0` and real ciphertext is accepted, and a CIA whose record has the CBC bit is refused though the engine has that path. The words say "nxrs needs a decrypted dump … no keys are included" and NOT_SOURCE says "a decrypted 3DS dump" — both false since docs/37. (The Moon `.cia` passes only because its record type is 0.) |
| R6 | Medium | `src/launcher/src/services/sources.rs:137-152`, `flows/add.rs:51-74` | A source import never sets `cover`, and no build flow adopts the staged `control.smdh` (`build_cover` is called only from `game_from_executable`, `sources.rs:185`). A `.cia` added from its file shows no card art before or after a build. The W1 row's "launcher imports .3ds/.cia with SMDH card art" holds only for *Import build* of a built exe — and with R4 that art is noise. docs/37 §6 records "source art" as a pre-existing gap. |
| R7 | Medium | `src/cli/src/pipeline.rs:1015-1020` | Without `--no-build` the 3DS branch stops with "nxrs cannot run 3DS games yet: the 3DS engine runtime is a later wave (3DS-W2/W3), so there is nothing to compile against". W2-W5b are merged (runtime3ds/os3ds/gpu3ds; Sonic draws its menu); the stop is right (no compile/link wiring for 3DS exists in `build_3ds`) but the reason is stale. The launcher's normal Build always hits it, so a launcher build of a 3DS title always ends as a failure. Owner of the wiring: 3DS-RUN. |
| R8 | Medium | `src/translator3ds/src/rom.rs:526-528`, `title.rs:223-228` | `read_romfs(...).ok()`: a RomFS that fails to parse (no `IVFC`, bad level-3 header) becomes "no RomFS"; staging then says "RomFS: <path> has none", leaves an empty `romfs/` and the build continues. A damaged or mis-decrypted RomFS should refuse by name. (For encrypted dumps the RomFS superblock hash catches wrong keys first; a plaintext dump has no such gate.) |
| R9 | Low | `src/translator3ds/src/rom.rs:319-360` vs `src/cia3ds/src/cia.rs:300,467` | Two CIA walkers: `rom.rs::cia_executable` honours the TMD signature type and the content bitmap; `cia3ds::CiaFormat::parse` hard-codes an RSA-2048 TMD (title id at 0x18C, records at 0x140+0xC4+0x900) and a 0x140 ticket signature. Retail TMDs/tickets are RSA-2048, so no real failure is known; the two can disagree on a hand-built CIA (the caller then reports "content 0 is at … by the TMD but … by the reader"). `cia_executable` also indexes the TMD buffer without bounds checks (`rom.rs:325-352`: a short TMD panics instead of refusing). |
| R10 | Low | multi-content | Content 1 (the e-manual, Moon) and any DLP child (index 2) are ignored by design (docs/37 §7). The content-offset walk skips them correctly by the bitmap and aligned sizes (Moon: content 1 at 0xBEDDA940, read matches). Update/DLC CIAs are refused by title-id family (`rom.rs:336-339`); a v0 update CIA cannot be built with its game (`--update` refused, `pipeline.rs:868-870`). Nothing verifies a content's TMD SHA-256 (the NCCH hashes are the gate). |
| R11 | Low | offsets past u32 | All container/NCCH/RomFS offsets are u64 (`cia.rs`, `ncch.rs:parse_span`, `rom.rs` media-unit products, `RomFs::data`, `FileEntry::data_offset`); Moon's RomFS crosses 2 GiB and its files read correctly (665 files staged). ExeFS entry offsets/sizes are u32 by format. The launcher's `cia()` reads only the prefix. No u32 truncation found. |
| R12 | Low | `src/cia3ds/src/ncch.rs:768-772` | The fixed-key family list (`0x00040000/02/0E` → zero key, else the system key) leaves out other application-like families (e.g. 0x00040001 DLP children); 3dbrew picks the system key by the title id's system bit. Only matters for fixed-key (flags[7]&1) titles, rare. |
| R13 | Low | `src/cli/src/pipeline.rs:827-848` | The seeddb fallback is `%LOCALAPPDATA%\nxrs\keys\seeddb.bin` regardless of `NXRS_DATA_DIR` (the launcher's data folder can be elsewhere). |
| R14 | Low | `src/cia3ds/src/source.rs:593`, `cia.rs` doc | `cia3ds::source::smdh(path, keys)` exists for an artwork caller but nothing calls it; the launcher must not depend on engine crates (AGENTS.md), so source art needs a contract-v2 query (docs/37 §6 "W3b, deferred"). |

**Error messages.** The refusals are specific and name the region or field (`the built-in 3DS key set cannot
decrypt this title (ExHeader SHA-256 mismatch)`, `NCCH format version 1 is unsupported…`, `this .cia is an
update, not a game`, the TWL refusal, the missing-seed line naming `NXRS_3DS_SEEDDB`). Two are misleading in
practice: R2's N3DS line blames the title, not the mapping; R5's launcher line tells the user to decrypt a dump
the engine would decrypt.

## Tests

All run at below-normal priority in this worktree; logs in `build\DS\CIA\tests-*.log`.

| Suite | Result |
|---|---|
| `cargo test --release -p translator3ds -p nxrs-cli -p cia3ds` (default) | cia3ds 34 + 9 synthetic + 1 real (skipped without env) + doc; translator3ds 78 + 6 synthetic + 1 real (skipped) ; nxrs-build 49; web_fp 1 ignored (opt-in) — **all pass, 0 failed** |
| the same real tests with `NXRS_3DS_REAL_CIA`/`NXRS_3DS_TITLE` = the Moon `.cia` | `real_moon_cia_decrypts_and_verifies` ok (0.47 s; ExHeader/ExeFS/RomFS hashes verify; the ctrtool byte-compare half skipped: no `NXRS_3DS_EXEFS_DUMP`); `a_real_title_reads_and_translates` ok (0.75 s) |
| launcher `cargo test` | 55 lib + 59 integration = **114 pass, 0 failed**; `sources3ds_tests`: `three_ds_sources_accept_and_refuse`, `cia_sources_accept_and_refuse`, `smdh_decodes_icon_and_titles`, `the_real_dumps_import_when_present` (runs: the Moon and Sonic paths exist) |

**Real-shaped CIA coverage.** No synthetic test builds a multi-content CIA: the cia3ds, translator3ds and
launcher fixtures all have one content record (`cia.rs:647`, `sources3ds_tests.rs:55-74`, title.rs
`cia_content`). The only multi-content input exercised is the real Moon file, and only through the opt-in
tests and the launcher's when-present test. Three fixtures agree with the code's bugs instead of the format:
the ticket title-key offset (R1), the N3DS slot values (R2), the SMDH layout (R4). The seeddb fixture uses the
non-standard 24-byte layout (R3).

## The real .cia end to end

Library copy: `build\DS\CIA\data\library.json` (copied from `%LOCALAPPDATA%\nxrs`, `outputRoot` set to
`build\DS\CIA\library-builds`; the real folder untouched), `NXRS_DATA_DIR` pointing at it. Binaries: this
worktree's `target\release\nxrs.exe` and `nxrs-build.exe` (built 13:21-13:23).

| Stage | Path | Time | Result |
|---|---|---|---|
| Import (UI) | `nxrs.exe --library <copy> --show-add <cia>` | — | Add game window opens, no refusal. Display name `Pokemon Moon-USA-RF-Retail` (the file name; SMDH title not used), **Format `EXTRACTED`** (wrong: a .cia), Status `Not built`, no art (`ui-add-t30-0.png`; `ui-add-t06-*` is the same window seconds earlier, cropped by a non-DPI-aware capture). Closed by PID 41684. |
| Open + decrypt | `nxrs-build build <cia> --outdir library-builds\cli` | < 1 s | `3DS keys: builtin`; hashes verified at open |
| Programs | same | — | exe at 0x00100000 (4.6 MB) + 115 CROs listed |
| Translate | same | 20 s | `C generated: 526/526 chunks`, `C code: 526 files, 721.5 MB, 75361 functions` |
| Stage | same | 7.9 s | `RomFS: extracted into romfs/ (665 files, 3023.8 MB)`; `exefs/code` and `control.smdh` SHA-256 identical to CIA-W3's ctrtool-checked staging; `romfs.source` names `marker romfs.ds` + key token |
| Build | same | — | **stops**, exit 1, 28 s wall: `… translated and its data folder is staged, but nxrs cannot run 3DS games yet: the 3DS engine runtime is a later wave (3DS-W2/W3), so there is nothing to compile against. Build with --no-build until then.` (`moon-cli-build.log`) |
| Import + build (launcher flow) | `nxrs.exe --library <copy> --smoke-build <cia> --build-output library-builds\launcher` | 30 s | entry saved (`cover: ""`, `builtSource: ""`), same stages, same stop reported as `@result error` / `Build failed (exit 1)` (`library-builds\launcher\Pokemon Moon-USA-RF-Retail.build.log`) |
| Library (UI) | `--select-title … --show-properties --properties-tab 3` | — | card shows "Add artwork" + the failed-build mark; status bar `Build needed · EXTRACTED · vulkan`; Artwork tab empty (`ui-lib-t08-*`, `ui-lib-t30-*`, 22 s apart). Closed by PID 43752. |
| Launch / gameplay | — | — | not reached (no exe; gameplay waits for 3DS-RUN and the lead) |

**Is the stop correct?** Yes in effect: `build_3ds` has no compile/link step, so stopping beats faking a
game. The reason it gives is stale (R7), and the launcher reports a staged title as a failed build.

## Keys lane (brief step 4)

Not designed or built, by docs/31 §6: the owner's 2026-11-28 directive (docs/37 §4, ledger CIA rows) chose a
built-in retail key set with **no key-file override**. A user-keys lane (boot9 / `aes_keys.txt`) is excluded
and would not unblock anything for this file, which already decrypts. What the shipped lane still lacks is in
R1-R3 and R13. No key value was printed; the presence check only listed key *names* in the built-in set
(`slot0x18/1B/25/2C/3DKeyX`, `common0-5`: all present). No 3DS key files were found in
`%LOCALAPPDATA%\nxrs\keys` (only `prod.keys`), and no `seeddb.bin` either.

## Issues

| id | stage | symptom | evidence | cause | owner | status |
|---|---|---|---|---|---|---|
| C-01 | build | `.cia` build always ends `nxrs cannot run 3DS games yet … (3DS-W2/W3)`, exit 1; launcher shows a failed build | `moon-cli-build.log`, `library-builds\launcher\*.build.log` | `build_3ds` has no compile/link; message predates W2-W5b (`pipeline.rs:1015-1020`) | 3DS-RUN (compile/link + exe); wording with it | **fixed** by 3DS-RUN; verified on Moon by 3DS-MOON (launcher add + build: 527 units, 386 s compile, `Pokemon Moon_code.dll` 308 MB, link 1 s) |
| C-02 | decrypt | title-key CIAs (record type bit 0) would fail `SHA-256 mismatch` | `moon-structure.txt` (placeholder at ticket +0x1BF; cia3ds reads zeros at +0x2FF) | ticket title key read at data+0x1BF instead of data+0x7F (`cia3ds/src/cia.rs:31,500`) | fix row (CIA track) | **fixed** 3DS-CIAFIX `63a0855` (data+0x7F; 3dbrew-shaped ticket test, any signature type) |
| C-03 | decrypt | New 3DS titles (flags[3]=0x0A/0x0B) refused "does not map to a known secondary crypto slot" | code; 3dbrew; docs/37 §3.2 | slot map uses 2/3 (`ncch.rs:563-570`), test agrees | fix row (CIA track) | **fixed** 3DS-CIAFIX `63a0855` (0x0A/0x0B; unit + synthetic decrypt tests) |
| C-04 | decrypt | a real `seeddb.bin` is refused or misparsed; seed titles cannot open | code; 3dbrew seeddb layout | 24-byte headerless records assumed (`seeddb.rs:15,66-80`) | fix row (CIA track) | **fixed** 3DS-CIAFIX `63a0855` (0x10 header + 0x20 records; no real seed title tried) |
| C-05 | input (launcher) | SMDH art is noise; titles `mon Moon` / `C GENERATIONS` | `smdh-moon-launcher.png` vs `smdh-moon-3dbrew.png`, `smdh-decode.txt` | wrong offsets (0x10, 0x2480), half-size fields, no 8×8 Morton untiling (`artwork_decode.rs:36-78`); fixture matches the bug | launcher fix row | **fixed** 3DS-CIAFIX `6c78b34` (Moon's real SMDH matches `smdh-moon-3dbrew.png`; card seen in `CIAFIX\ui-lib-t30-1.png`) |
| C-06 | input (launcher) | a `.cia` added from its file never gets card art, before or after a build | `ui-lib-t30-1.png`, `ui-add-t30-0.png` | sources set no cover; builds do not adopt `control.smdh` (`sources.rs:137-152,185`) | launcher fix row (needs C-05) | **fixed** 3DS-CIAFIX `5bb5c80` + `6c78b34` (`nxrs-build smdh` at import; build's `control.smdh` adopted after a build; seen in the UI) |
| C-07 | input (launcher) | encrypted/decrypted acceptance by flags: 7.x/N3DS `.3ds/.cxi` refused, CBC `.cia` refused, words say "needs a decrypted dump; no keys are included" | code; `words_library.rs:17-18` | launcher check predates docs/37 (`sources.rs:63-76,130-132`) | launcher fix row | **fixed** 3DS-CIAFIX `6c78b34` (shape only; the engine decides; words updated) |
| C-08 | input (launcher) | display name is the file name (`Pokemon Moon-USA-RF-Retail`), format shown as `EXTRACTED` | `ui-add-t30-0.png`, `ui-lib-t30-1.png` status bar | name from the file name; `model/game.rs:104-118` has no `.3ds/.cia/.cxi/.app` arm, so the format falls through to `"EXTRACTED"` | launcher fix row | **fixed** 3DS-CIAFIX `6c78b34` (title "Pokémon Moon", format "3DS CIA", seen in `CIAFIX\ui-add-t30-0.png`) |
| C-09 | stage | a RomFS that fails to parse stages as "has none" and the build continues | code (`rom.rs:526-528`, `title.rs:223-228`) | `read_romfs(..).ok()` | fix row (translator3ds) | **fixed** 3DS-CIAFIX `8337ea0` (refused by name; test) |
| C-10 | input | CIA walkers disagree on non-RSA-2048 TMD/tickets; short TMD panics in `cia_executable` | code (`rom.rs:319-360`, `cia.rs:300,467`) | two parsers, one hard-coded | fix row, low | **fixed** 3DS-CIAFIX `63a0855` + `8337ea0` (one walker in cia3ds; short TMD is an error) |
| C-11 | input | e-manual / DLP contents and update CIAs not used; `--update` refused for 3DS | `moon-structure.txt` (content 1 = manual) | by design (docs/37 §7) | later 3DS wave (updates/DLC, D3) | by design |
| C-12 | decrypt | seeddb fallback ignores `NXRS_DATA_DIR`; fixed-key family list narrow | code (`pipeline.rs:827-848`, `ncch.rs:768-772`) | hard-coded paths/families | fix row, low | **fixed** 3DS-CIAFIX `5bb5c80` (seeddb under `NXRS_DATA_DIR`) + `63a0855` (system key by the title id's system bit) |
| C-13 | launch, gameplay | not reached | — | blocked by C-01 | 3DS-RUN, then the lead | superseded by 3DS-MOON (C-14 onward) |
| C-14 | boot | Moon never draws: 0 frames, thread 0 spins at `pc 0x1074c0` from 1.6 s on, no svc, no gap (`ldr r2,[r4]; cmp r2,#0; beq` waiting on a break hook) | `build\play\20261128-145918-moon3ds` (report.md, sheets all black, `threads`) | os3ds fixed APPMEMALLOC at 64 MiB (Old 3DS Prod); Moon's exheader asks for mode 3 (Dev2, 80 MiB: local caps flag0 0x34). Its heap init at 0x10482c computes `APPMEMALLOC - used - 0x46E8000` < 0 and calls the SDK panic (0x1074bc) | 3DS-MOON | **fixed** `cac7588` (`launch::memory_mode`: APPMEMTYPE/APPMEMALLOC/SYSMEMALLOC from the exheader, heap region and the commit resource limit follow; tests) |
| C-15 | boot (RomFS) | `[RED] 3ds: the dump named in romfs.source is not readable`: every SelfNCCH RomFS read refused | same run, run.log 0.48 s | `romfs.source` names the `.cia`; `launch::romfs_image_range` knows NCSD/NCCH only and reads the file raw, but a CIA's container is neither and a retail CIA's RomFS is encrypted | 3DS-MOON | **fixed** `cac7588` (`hle::ImageReader`; front3ds serves an encrypted dump through cia3ds' `DecryptingSource`, built-in keys; plaintext dumps unchanged; test) |
| C-16 | boot (ldr:ro) | every RO command gap-refused (`LoadCRO refused: CRO mapping/relocation is not built`); Moon's code is 115 CROs | `ldr_ro.rs` (W3) | CRO loading was never built | 3DS-MOON | **fixed** `34ea2bd` (Initialize/LoadCRO/LoadCRO_New/UnloadCRO/LinkCRO/UnlinkCRO/Shutdown: rebase, relocations, link both ways, module list, fix, per Azahar `cro_helper.cpp`; the module base placed for the recompiled code; tests) |
| C-17 | boot (C++ constructors) | after C-14/C-15: 0 frames, 170k interpreted blocks a second from 1.5 s, all at 0x100f00 with `lr 0x100f03`, `r0 1` (3.4M by 20 s); 7 interpreted starts | `build\play\20261128-152302-moon3ds` run.log, `discovered.tsv` | the init-array loop (Thumb, 0x100efc: `ldr r0,[r4]; adds r0,r4; blx r0`) calls ARM constructors the translator had not found (PC-relative pointers); they ran in the interpreter, whose ARM `LDM` to pc did `& !3` and stayed ARM (no ARMv5T interworking), so `pop {r4,pc}` to 0x100f03 resumed ARM at 0x100f00 and re-ran `blx r0` with the result (1) forever. Thumb `BLX Rm` also linked +4 and always went ARM | 3DS-MOON | **fixed** `e13efbb` (`jump_arm` for LDM pc and Thumb BLX, link +2; golden test fails before, passes after); the 7 starts go to the next build as hints |
| C-19 | boot (C++ constructors) | after C-17 and the hints: the constructors run (53 interpreted starts), then 40 guest faults (last at 0x3) and a loop at Thumb 0x103ee8 with `lr 0x103ec0` (bit 0 clear), 170k interpreted blocks a second, 0 frames | `build\play\20261128-153834-moon3ds` run.log 1.5 s | the interpreter's Thumb `BL`/`BLX` pair linked `next | 0` for BLX; the ARM callee (0x30299c) returned with `bx lr` into ARM state at 0x103ec0 and ran Thumb halfwords as ARM | 3DS-MOON | **fixed** `c166256` (LR bit 0 set for both; golden test fails before, passes after) |
| C-20 | boot (fs) | after C-19: srv, APT (Initialize, the wakeup parameter), ndm and two threads run; then `fs: command 0x00000861 / 0x00000862 not implemented` and `err:f Throw: type 0, result 0xd8e007f0` (our invalid-command answer): the title stops itself, 36 guest faults after the throw, 0 frames | `build\play\20261128-155641-moon3ds` run.log 1.5 s | fs:USER `InitializeWithSdkVersion` (0x0861) and `SetPriority` (0x0862) were not served (3dbrew FS:USER) | 3DS-MOON | **fixed** `a2a5973` (both, plus GetPriority 0x0863; test) |
| C-21 | run (hints) | the hints builds took the recorded starts (`52 of the places … start new functions`) but some still run in the interpreter on the next run: Thumb 0x103e84, 0x103ed0, 0x2fe2ac, 0x101284 and ARM 0x51085c, 0x4d0c20 | `discovered.tsv` (`0x00103E84` …), runs `20261128-155641-moon3ds`, `20261128-163355-moon3ds` (`interpreter entry`) | for the Thumb ones: the feed records starts without the Thumb bit, so the translator takes them as ARM; for the ARM ones: not found (the translator may refuse the function, e.g. for its VFP or guard pattern) | 3DS-MOON2 | **fixed** `8491490`. Proven causes: (Thumb) `run.rs` passed `r15` without the mode and `prof::Recorder::hint` cleared bit 0, so Moon's file held 56 even lines and the build made ARM decodes of Thumb code (`f_00101284`); (ARM) `hints::new_functions` dropped a hint that a found function *held* as an instruction: `0x51085C` sat inside `f_00510800`, a gap-scan "function" starting in the constructor's ASCII data, with no entry there. Now: starts recorded `r15 \| thumb`, miss sites out of the hints, the merge drops an old even line once its Thumb twin is recorded (`prof::merge_hints`), and a hint counts as owned only when it is a *label*. Verified: `0x51085C`/`0x4D0C20` entries after the first build; after the next run + hints build, **0 interpreted blocks** in the whole run (`20261128-180813-moon3ds`) |
| C-22 | boot (srv) | after C-20: fs initializes, the SelfNCCH RomFS reads real (decrypted) data (IVFC header, then the directory/file tables, 40..39692 bytes), four threads start; then `srv: command 0x00000009 not implemented` and the same fatal `err:f Throw … 0xd8e007f0`; 0 frames | `build\play\20261128-160510-moon3ds` run.log 1.5 s | SRV `Subscribe` (0x0009) not served (3dbrew SRV notifications) | 3DS-MOON | **fixed** `f45345d` (Subscribe/Unsubscribe/ReceiveNotification/PublishToSubscriber; nothing publishes system notifications here; test) |
| C-23 | boot (cfg, frd, boss) | after C-22: srv Subscribe, **ldr:ro Initialize maps the CRS** (`CRS at 0x869000 (0x57000 bytes, from 0x81c6000)`), 8 threads, the RomFS streams, **frame 1 presented**; then `srv:GetServiceHandle: "frd:u" is not registered`, `boss:U: command 0x0001 refused`, `cfg: command 0x00000004 not implemented`, and the fatal `err:f Throw … 0xd8e007f0` | `build\play\20261128-161025-moon3ds` run.log 1.5 s | cfg `GetRegionCanadaUSA` (0x0004) not served (the call right before the throw); frd:u was not a registered service; boss:U refused its InitializeSession handshake | 3DS-MOON | **fixed** `ef19fdf` (cfg 0x0004; frd:u registered with `SetClientSdkVersion`; boss:U `InitializeSession`; the rest of frd/boss stays a named gap; test) |
| C-24 | boot (cfg) | after C-23: frd:u (0x0008, 0x0011, 0x0005) and boss:U (0x0030) refused without stopping the title; then `cfg: config block 0x000b0001 (2048 bytes) is not held` and `err:f Throw … 0xd8e007ee` (our block refusal) | `build\play\20261128-161300-moon3ds` run.log 1.5 s | the country-name block (0x000B0001: 16 UTF-16 names of 0x80 bytes) was not held; the province-name block (0x000B0002) is the same shape | 3DS-MOON | **fixed** `0865dd2` + `24c38c8` (both blocks; test) |
| C-25 | boot (frd) | after C-24: no throw; every cfg block read answers (country/province names, coordinates); then a formatter loop (0x2fe2ac -> putc 0x101284) over an unmapped pointer, 300k guest faults and 180k interpreted blocks a second (`last at 0x5910521`); the harness calls it hung at 32 s | `build\play\20261128-161853-moon3ds` report.md, run.log | frd:u `GetMyPresence` (0x0008), `GetFriendKeyList` (0x0011) and `GetMyFriendKey` (0x0005) were refused just before, leaving the title's output buffers unset; the garbage pointer is the likely result (not proven) | 3DS-MOON | **fixed** `9c5f27e` (the three answered as Azahar does: no account, empty presence, no friends; test); verification in the next run |
| C-26 | boot (**the furthest boundary**) | after C-25: frd answers, no gap but `apt AppletUtility 0x7/0x4` and `boss:U 0x0030`; then the same formatter loop over `0x5910521`: 300k guest faults and 180k interpreted blocks a second (0x2fe2ac getc -> 0x2ffbe0 formatter -> 0x101284 putc, Thumb), one presented frame (black), harness "hung" at 32 s; no ldr:ro LoadCRO reached yet | `build\play\20261128-163355-moon3ds` (report.md, sheet-1), probe run `20261128-163529-moon3ds` (`RUNTIME3DS_PROBE=1`) | not found. The frd hypothesis (C-25) is disproved: with frd answered the loop is unchanged. Lead: the **first** fault is earlier, 16 reads at `0x1000000f` (above thread 0's stack top) inside the constructor at 0x51085c, which still runs in the interpreter after the hints build (guard variables, `blx` to Thumb `__cxa_guard_acquire` 0x302988, VFP `vldr/vstr`); an interpreter defect there could leave the bad pointer | 3DS-MOON2 | **fixed** `1c48d0c` (+ C-21). Cause: the Thumb interpreter swapped the register fields of format 4 (alu: Rm is bits 5:3, Rdn bits 2:0) and formats 9/10 (ldr/str/ldrb/strb/ldrh/strh immediate: Rn bits 5:3, Rt bits 2:0). Moon's putc 0x101284 (`strb r0, [r2]`) stored at the character's value and `cmp r2, r3` compared the other way: the `0x5910521` "pointer" is a character code; the 16-24 faults at `0x1000000f` were the same swap. The old golden `cmp r4, r2` checked only Z, which the swap keeps. Also: high-register `add` set NZCV (ARMv6 leaves them). With the Thumb starts recompiled (C-21) the loop was already gone (0 faults); the interpreter fix keeps any interpreted Thumb code right (Sonic too). Tests: `moon_formatter_putc_getc_and_the_clear_loop`, `thumb_alu_and_halfword_fields_are_not_swapped` (both fail before, pass after) |
| C-18 | build (hints) | a rebuild with 7 `discovered.tsv` hints (2 new functions) recompiled all 527 units (441 s) instead of the few chunks that hold them | `Pokemon Moon.build.log` 15:26 (`7 of the places the last run interpreted start new functions`, `527 of 527 units compiled`) | three causes: every object's key hashed **all** generated headers (a new prototype in `functions.h` missed every unit); bodies indexed `recomp_starts/stale[n]` by the unit-wide ordinal; files were cut by a running count and named `codeNNN.c` | 3DS-MOON2 | **fixed** `8491490` + `20910c2`: code files declare what they use (no `functions.h`), index `recomp_first_<file> + k`, are cut at content-defined boundaries (entry hash, 2.5k-10k instructions, never across units) and named after their first function; `units3ds` keys each object by the headers its file includes; stale C files are removed; the gen key includes `codegen::LAYOUT`. Measured on Moon: hints build **6 of 475 units, compile 5.2 s, whole build 31 s** (before: 527/527, 441 s); a second hints build 3 of 475 (4.0 s); the one-time layout change compiled 475/475 (335 s). Left: the translate step still regenerates all C (~24 s) |
| C-27 | boot (fs) | after C-26: `fs: command 0x00000845 not implemented`, then `err:f Throw … 0xd8e007f0`; 1 frame | `build\play\20261128-180813-moon3ds` run.log 1.5 s | fs:USER GetFormatInfo (0x0845) not served; a first boot asks the save data's format | 3DS-MOON2 | **fixed** `27cb602` (GetFormatInfo for save data: a host format file, NotFormatted 0xC8A04554 when never formatted, a save from before counts as formatted; FormatSaveData 0x084C empties it and writes the format, keeping `extdata`/`sysdata`; test) |
| C-28 | boot (fs) | after C-27: `fs: GetFormatInfo of archive 0x6 not implemented` (ExtData id 0x1648); thread 0 ends in the halt loop `0x3e9fb0` (`nop; b .`) | `20261128-181258-moon3ds` (the `-182449` run had the old DLL: see 3DS-MOON2 slips) | ExtData format info and CreateExtSaveData not served | 3DS-MOON2 | **fixed** `ede0bfa` (GetFormatInfo for ExtData, CreateExtSaveData 0x0851, DeleteExtSaveData 0x0852 over the one `extdata` folder; test) |
| C-29 | boot (fs) | after C-28: `GetFormatInfo 0x4/0x6: not formatted`, no FormatSaveData, the same halt loop | `20261128-182709-moon3ds` | OpenArchive succeeded for never-formatted save data and never-created ExtData, which the hardware refuses (Azahar SaveData/ExtSaveData factories: NotFormatted / NotFound 0xC8804478); the title treats "opened but not formatted" as broken | 3DS-MOON2 | **fixed** `16a76e4` (OpenArchive refuses both until formatted/created; then Moon calls FormatSaveData (512 blocks) and CreateExtSaveData (15 dirs, 829 files) itself; test). Touches Sonic only for an empty save folder (an existing save counts as formatted) |
| C-30 | **render (the furthest boundary)** | after C-29 the title runs the whole scenario: 325 s, 88/88 steps, **30.4 FPS** (5% low 30.0), 9816 frames, 0 guest faults, 8 interpreted blocks, no gap past 1.5 s; gpu3ds executes ~17k draws per 45 s (6-vertex textured quads into `0x18000000` 256x512, display transfers to both screens) but **every shot of both screens is one flat gray** (boot, logos, title, menu, opening 1-6) | `build\play\20261128-183350-moon3ds` (sheet-1/2, `gfx` reply, `3ds gpu: draw shape` notes: tex0 formats 10/11/13 with averages ~0) | not found. Leads: the textures the draws sample read ~0 (formats I4/A4/ETC1A4, `avg 000000ff`/`00000000`), so either their memory is not yet written when decoded or the decode/address is wrong; or the quads' positions miss the target. Needs a render-target/texture dump of one logo draw | next 3DS GPU wave, after W5d (gpu3ds is W5d's now) | **open** |
