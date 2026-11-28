# 3DS-CIAFIX — fix the .cia pipeline issues the 3DS-CIA review found

Brief: lead, 2026-11-28. Worktree `D:\Projects\RecompLauncherEngine-3DS-CIAFIX`, branch `3DS-CIAFIX`, base
`d002249` (gameplay-harness). Spec: `docs/waves/3DS-CIA.md` (R1-R14, issues C-01..C-13). Evidence:
`D:\Projects\RecompLauncherEngine\build\DS\CIAFIX\`. No game runs, no GPU. C-01 (3DS compile/link, the stale stop
message) is 3DS-RUN's; C-11 is by design; C-13 waits on C-01.

## Plan and files

| Issue | Fix | Files |
|---|---|---|
| C-02 | ticket title key at ticket data + 0x7F | `src/cia3ds/src/cia.rs`, fixture `src/cia3ds/tests/common/mod.rs` |
| C-03 | flags[3] 0x0A/0x0B -> KeyX 0x18/0x1B | `src/cia3ds/src/ncch.rs`, fixture, `tests/synthetic.rs` |
| C-04 | seeddb.bin: 0x10 header, 0x20 records | `src/cia3ds/src/seeddb.rs`, fixture |
| C-10 | one CIA walker (any signature type, TMD-order content walk, errors not panics) | `cia3ds/src/cia.rs` (`parse_layout`, `parse_tmd`, `tmd_section`), `translator3ds/src/rom.rs::cia_executable` |
| C-09 | an unparsable RomFS refuses by name | `translator3ds/src/rom.rs`, `title.rs::write_romfs` |
| C-12 | seeddb follows `NXRS_DATA_DIR`; fixed key by the title id's system bit | `src/cli/src/card3ds.rs` (new), `pipeline.rs` (body of `three_ds_seeddb` only), `cia3ds/src/ncch.rs` |
| C-05 | SMDH decode at 3dbrew offsets, 8x8 Morton untiling | `src/launcher/src/services/artwork_decode.rs`, `smdh_tests.rs` (new) |
| C-06 | card art at import (`nxrs-build smdh`, contract v2 verb) and after a build (`control.smdh`) | `src/cli/src/{main.rs,card3ds.rs}`, launcher `services/source_card.rs` (new), `flows/add.rs`, `flows/build_finish.rs`, `services/markers.rs`, fake engine `card.rs` |
| C-07 | the launcher checks the container shape only; the engine decrypts and judges | `services/sources.rs`, `constants/words_library.rs` (NOT_SOURCE, About; ENCRYPTED_3DS removed) |
| C-08 | display name = SMDH short title; format arm for `.3ds/.cia/.cxi/.app` | `services/sources.rs::retitle`, `model/game.rs` |

**pipeline.rs (C-12 only):** the body of `three_ds_seeddb()` (the 22 lines that built the `%LOCALAPPDATA%` path)
is replaced by `crate::card3ds::seeddb()`; its doc comment changes; nothing else in the file.

**Design decision (C-06), settled per docs/31 section 6:** the launcher never links an engine crate and cannot
decrypt, so import-time art needs a contract-v2 query; docs/37 section 6 named that path ("W3b, an artwork query").
The brief asks for import art, so it is built: `nxrs-build smdh <source> --out <file>` (additive; the contract
number stays 2, a launcher with an older engine just gets no card and a console line).

## Results

**Tests** (below-normal priority; logs in `build\DS\CIAFIX\tests-*.log`):
`cargo test --release -p cia3ds -p translator3ds -p nxrs-cli`: cia3ds 37 + 9 synthetic + 1 real (env-gated) ;
translator3ds 80 + 6 synthetic + 1 real ; nxrs-build 50 ; all pass. With `NXRS_3DS_REAL_CIA`/`NXRS_3DS_TITLE` =
the Moon .cia: `real_moon_cia_decrypts_and_verifies` ok, `a_real_title_reads_and_translates` ok. Launcher
`cargo test`: 118 pass (57 lib + 61 integration); `cargo clippy --all-targets -- -D warnings` clean; `cargo fmt`
clean. The fixtures that used to agree with the bugs (ticket offset, N3DS slots, seeddb, SMDH, an IVFC-magic-only
RomFS) are rebuilt from the 3dbrew layouts.

**Launcher on a copy of the library** (`build\DS\CIAFIX\data`, `NXRS_DATA_DIR`, nxrs-build of this worktree):

| Step | Result |
|---|---|
| `nxrs.exe --show-add <Moon .cia>` (`ui-add-t08-*`, `ui-add-t30-*`, 22 s apart; closed by PID 49404) | Display name **Pokémon Moon**, Format **3DS CIA**, Status Not built |
| `nxrs.exe --library <copy> --smoke-build <Moon .cia> --build-output library-builds\launcher` | entry `title "Pokémon Moon"`, `outputName "Pokemon Moon"`, cover `artwork\<id>-cover.smdh`; the build stops at C-01 (exit 1, 23 s), as before |
| `--select-title "Pokémon Moon" --show-properties --properties-tab 3` (`ui-lib-t08-*`, `ui-lib-t30-*`; closed by PID 49408) | the Moon card shows Moon's real icon and the title Pokémon Moon; status bar `Pokémon Moon · Build needed · 3DS CIA · vulkan`; Artwork tab names the cover |

**Moon rebuild** (`nxrs-build build <Moon .cia> --outdir library-builds\cli`, 26 s, `3DS keys: builtin`, 526/526
chunks, 75,361 functions, RomFS 665 files 3023.8 MB, then the C-01 stop): `exefs/code` `fbe0ce6d…`,
`control.smdh` `eec51f23…`, `exefs/exheader.bin` `80979209…` are byte-identical to the 3DS-CIA review's run;
`romfs.source` identical apart from its stamp row; 665 RomFS files in both. `nxrs-build smdh` on the .cia writes
the same `control.smdh` bytes (`moon-smdh-query.smdh`).

**Commits:** `63a0855` (cia3ds: C-02/03/04/10/12), `8337ea0` (translator3ds: C-09/C-10), `5bb5c80` (CLI: C-12
seeddb, `smdh` verb), `6c78b34` (launcher: C-05..C-08, contract doc), then this doc and the issues table.

**Not done / unproven:** no real seed-crypto, New 3DS-only, CBC (title-key) or ECDSA-signed CIA was available,
so C-02/C-03/C-04/C-10 are proven against 3dbrew-shaped fixtures only. Sonic's existing library entry keeps no
art until it is rebuilt or re-added (3DS-RUN owns Sonic).
