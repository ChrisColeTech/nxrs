# 37 - 3DS CIA decrypt port plan (encrypted `.cia`/`.3ds` read + decrypt inside nxrs)

**Status: plan, owner-directed 2026-11-28 (wave CIA-PLAN); independently reviewed 2026-11-28 and corrected; waves
CIA-W0..W4 merged (2026-11-28) - the decrypt track is closed.** The
3DS port (`docs/36`) reads **decrypted** dumps only; its D2 decision ("decrypted dumps only, no key lane") is
**superseded by this owner directive**: nxrs must read a retail `.cia` (and an encrypted `.3ds`/`.cxi`), decrypt
it with the 3DS key set, and hand the decrypted NCCH to the existing `translator3ds` pipeline exactly as a
decrypted dump today. The keys are **base64 in a constants file inside the module**, decoded at load (owner,
2026-11-28); the built-in set is used as-is (no external key file replaces it).

```text
game.cia �� CIA header/certs/ticket/TMD/content 0 ��� cia3ds �� decrypt-on-read NCCH regions
                                                           ������������������ ctr �� CIA content 0
                                                                                 �� seeddb �� seed titles
translator3ds (rom/title over the decrypting reader) �� gen �� C �� cc �� app     (unchanged pipeline below)
```

This is a **second 3DS track**. Another session owns the game-port waves `3DS-W4..W8` (`docs/36`,
`docs/waves/3DS-W*`). This track owns `docs/37`, `docs/waves/CIA-W*`, the new crate `src/cia3ds`, and the decrypt
hooks in `translator3ds` and the CLI. Shared files change in small additive hunks only (section 10).

**Review record.** Reviewed against the tree by an independent read-only agent (2026-11-28; verdict: fit with
corrections). Applied: the hook lives in `rom.rs::from_ncch` (not `title::open`); `DumpFiles` must share the
decrypting reader instead of re-opening the raw dump (`title.rs:217-224`); `--keys` stays `prod.keys` and is
never read as a 3DS key source; the launcher never depends on an engine crate (`AGENTS.md:53`,
`src/launcher/PLAN.md:531`) so it is out of this track's dependency graph; root `Cargo.lock` and `--locked` CI are
part of the file list; the "no keys included" user-facing text must change; and the encryption probe is the
ExHeader SHA-256, not `flags[3]`. **Owner corrections (2026-11-28):** README is out of scope (no README change); the built-in 3DS key set is used as-is - no key file replaces it.

## 1. Executive summary

What exists on each side:

- **nxrs** already reads a decrypted `.3ds`/`.cia`/`.cxi`: `translator3ds::rom::Title::open` locates content 0
  (`cia_executable`), reads NCCH/ExeFS/RomFS positionally through `translator::package::io::Blob`
  (`read_at`, no cursor, multi-GB safe), and `Title` serves `code()`/`icon()`/`read_romfs` to
  `programs()` and `write_data`. The CLI (`pipeline.rs::build_3ds`) and the launcher
  (`sources.rs::valid_source`) surface the donor refusals.
- **The 3DS crypto is a solved, published surface**: NCCH key slots, the 128-bit hardware key generator, AES-CTR
  counters v0/v1/v2, the CIA ticket title key (AES-CBC), seed crypto and the NCCH region hashes. This plan pins
  them (section 3) and records the end-to-end proof against the owner's Pokémon Moon dump (section 3.6).
- **The reference tool** (`D:\Projects\Batch-CIA-3DS-Decryptor-Redux`) is a batch wrapper around `ctrtool.exe`
  (jakcron/3DSGuy Project_CTR; its `KeyBag.cpp`, `NcchProcess.cpp`, `CtrKeyGenerator.cpp` are the algorithm
  sources, GPL-3.0 - read for facts, not copied) and two closed binaries. Its `makerom` repack step is **not**
  ported: nxrs stages ExeFS/RomFS, so decryption feeds the existing staging directly.

**Shape of the port:**

| Piece | Decision |
|---|---|
| Crypto/format module | New crate **`src/cia3ds`**, pure (no engine deps): keybag, keygen, AES-128 CTR/CBC, CIA/TMD/ticket/NCCH/seeddb parsers, a **decrypt-on-read source** |
| Keys | **Base64 constants file in the crate** (owner directive), decoded at load; generated from the owner's `P:\Games\Nintendo\aes_keys.txt`; the built-in set is used as-is (no external key file replaces it). `NXRS_3DS_SEEDDB`/data-folder `seeddb.bin` supplies seeds only |
| Hook | `rom.rs::from_ncch` decides after its refusals: probe the ExHeader SHA-256, then decrypt+verify; `Title` reads through a local `ReadAt` source; `DumpFiles` shares the same reader, never re-opens the dump |
| CLI | `build_3ds` reports `3DS keys: builtin`; `--keys` stays the Switch `prod.keys`; the rest of the pipeline is unchanged (no new steps, no temp decrypted copy) |
| Launcher | **No engine dependency** (`AGENTS.md:53`). It already accepts an encrypted `.cia` by the TMD bit (`sources.rs:130-132`); the build now succeeds because the engine decrypts. SMDH art for imported sources is a pre-existing gap (no source gets art today) and is not this track's exit criterion |
| Memory | Decrypt on read: 16-byte-aligned region windows, no 3 GB buffer, no decrypted temp file; the NCCH hashes verify the result once per source |

**Reused unchanged:** the whole translator/codegen/cc/staging pipeline, `write_data`, the `romfs.source` record,
the launcher's library/build flow, the web lane. **Not ported:** `makerom`/CCI repacking, `decrypt.exe`, the batch
script, `ctrtool`'s CLI surface.

## 2. The formats (pinned)

**Scope:** NCCH format versions 0 and 2 with `flags[6] = 0` (media unit 0x200) - the Moon dump and the common
case. Version 1 (`PROTOTYPE`) and unit-shifted images are named refusals in this track; `rom.rs` hardcodes
`MEDIA_UNIT = 0x200`, so a decrypting reader cannot repair offsets computed outside it (risk R10).

### 2.1 CIA

All fields little-endian. Sections are laid out sequentially and **each section starts on a 64-byte boundary
measured from file offset 0** (the header's own 0x2020 size is padded to 0x2040 - the bug that makes naive
`header + sizes` arithmetic land 0x50 early on real files):

| Offset | Size | Field |
|---|---|---|
| 0x00 | 4 | Archive header size (0x2020) |
| 0x04 | 2 | Type |
| 0x06 | 2 | Version |
| 0x08 | 4 | Certificate chain size |
| 0x0C | 4 | Ticket size |
| 0x10 | 4 | TMD size |
| 0x14 | 4 | Meta size |
| 0x18 | 8 | Content size |
| 0x20 | 0x2000 | Content index (bitmap) |

Section offsets: `cert = align64(0x2020)`, `ticket = align64(cert + cert_size)`,
`tmd = align64(ticket + ticket_size)`, `content = align64(tmd + tmd_size)`; contents follow at `align64` each.
The executable is content 0. TMD content records: at `tmd + 0x140 + 0xC4 + 64*0x24`; each is
`content_id u32 BE, index u16 BE, type u16 BE (bit 0 = an extra AES-CBC layer over the content),
size u64 BE, SHA-256`.

Ticket: signature block 0x140 (type 4 + RSA-2048 0x100 + pad 0x3C; RSA-4096 0x240, ECDSA 0x80), ticket data
after it; relative to the ticket data: encrypted title key at +0x7F (absolute ticket +0x1BF for RSA-2048), title id
at +0x9C, common-keyY index at +0xB1 (3DS-CIAFIX C-02: this line once listed "+0x1BF" among data-relative offsets). Title key = AES-CBC-decrypt(title key, key =
keygen(KeyX 0x3D, `common<index>`), IV = title id big-endian, 8 zero bytes). The Moon dump uses the dev
placeholder `RikuKH3**RikuKH3` there; its content uses the **two-keyslot NCCH scheme** (KeyX 0x2C/0x25 with
keyY = signature), so the ticket is not needed for it (the port still implements the ticket path for CIAs whose
TMD sets the CBC bit).

### 2.2 NCCH

Header 0x200 bytes; regions after it. Offsets in media units (`1 << (flags[6] + 9)` for v0/v2; `1` for v1 - out
of scope, section 2):

| Offset | Field |
|---|---|
| 0x00 | RSA-2048 signature (the first 16 bytes are the keyY input) |
| 0x100 | `NCCH` magic |
| 0x104 | Content size (media units) |
| 0x108 | Partition id (= title id, bytes stored little-endian) |
| 0x112 | Format version (u16; 0/2 and 1 differ in the CTR, below) |
| 0x118 | Program id |
| 0x130 | Logo hash |
| 0x150 | Product code |
| 0x160 | ExHeader SHA-256 (over 0x400 at 0x200) |
| 0x180 | ExHeader size (0x400) |
| 0x188 | Flags: [3] secondary keyslot, [6] unit shift, [7] fixed(0x1)/no-romfs(0x2)/no-crypto(0x4)/seed(0x20) |
| 0x190 | Plain region offset/size; 0x198 logo offset/size |
| 0x1A0 | ExeFS offset/size/hash-region size |
| 0x1B0 | RomFS offset/size/hash-region size |
| 0x1C0 | ExeFS superblock SHA-256; 0x1E0 RomFS superblock SHA-256 |

Regions: ExHeader at 0x200 (0x400); ExeFS at `exefs_off * unit`; RomFS at `romfs_off * unit`; plain region and
logo are **plaintext**. ExeFS header (0x200): 10 entries `name[8], offset u32, size u32` at `0x00 + 16*n`, hashes
at `0xA0 + 32*n`; entry offsets are relative to `exefs + 0x200`; `icon`/`banner` use the primary key, `.code`/
`.firm` the secondary. Repacks may carry a **zeroed per-file hash table** (the Moon dump does): only the
NCCH-wide hashes are mandatory.

## 3. The crypto (pinned and proven)

### 3.1 Key generator

128-bit big-endian wrap-around:
`normal = ROR41( ((KeyX ROL 2) XOR KeyY) + 0x1FF9E9AAC5FE0408024591DC5D52768A )`.
The constant is public; `CtrKeyGenerator.cpp` (ctrtool) and Azahar's `key.cpp` agree. Ours was validated
byte-for-byte against ctrtool's printed keys (3.6).

### 3.2 Key selection

| Region | Key | KeyY |
|---|---|---|
| ExHeader, ExeFS header, `icon`, `banner` | **primary** = keygen(KeyX slot 0x2C, keyY) | NCCH signature[0x00..0x10] |
| `.code`/`.firm`, RomFS | **secondary** = keygen(KeyX slot per flags[3], keyY) | same keyY (or seed-derived) |

Secondary slot: `flags[3] = 0 -> 0x2C`, `1 -> 0x25`, `10 -> 0x18`, `11 -> 0x1B`. `flags[7] & 0x1` = the zero
fixed key (applications) or the system fixed key `52 7c e6 30 a9 ca 30 5f 36 96 f3 cd e9 54 19 4b` (system
titles) - **not** Moon's case. `flags[7] & 0x4` = plaintext. `flags[7] & 0x20` = seed crypto.

### 3.3 AES-CTR counters

- **v0/v2**: 16-byte counter = `title_id` big-endian (the stored little-endian bytes reversed, e.g.
  `0004000000175E00`) + one type byte (1 ExHeader, 2 ExeFS, 3 RomFS) + 7 zero bytes; the AES counter increments
  as a big-endian 128-bit value.
- **v1**: partition id as stored + 4 zero bytes + the region's byte offset big-endian at [12..16]. Out of scope
  (section 2).

Per-region streams start at counter offset 0 at the region start; an ExeFS file's stream is the ExeFS stream
seeked to `(file_offset + 0x200) / 16` blocks.

### 3.4 Seed crypto

`keyY_secondary = SHA-256(keyY_primary || seed)[0..16]`. Seeds come from a `seeddb.bin`: a 0x10-byte header
(u32 record count + 12 padding) then 0x20-byte records (`program id` 8 bytes stored little-endian, 16 seed bytes,
8 padding; 3DS-CIAFIX C-04 corrected an earlier "24-byte records"); the header's seed-check field (0x114)
equals the first big-endian u32 of `SHA-256(seed || program_id)` for seeded titles. A missing seed is a named
refusal, never a silent wrong key. Seeddb search: `NXRS_3DS_SEEDDB`, then `<data>\keys\seeddb.bin` (the launcher
data folder pattern); no `--seed` flag in this track.

### 3.5 The CIA content layer

When the TMD content record's type bit 0 is set, the whole content is additionally AES-CBC encrypted with the
ticket title key, IV = content index big-endian u16 padded with zeros. Moon's record is type 0, so only the NCCH
layer applies; the port implements the CBC branch and tests it with a synthetic fixture.

### 3.6 Hash verification (the wrong-key detector) and the proof

After decryption: ExHeader SHA-256 over 0x400 at 0x200 vs header 0x160; ExeFS hash-region SHA-256 vs header
0x1C0; RomFS hash-region SHA-256 vs header 0x1E0. All three are **stored in the file**, so a wrong key, a
truncated dump or a corrupted repack is detected with a precise message. Per-file ExeFS hashes are checked
**when non-zero** only (repacks zero them).

Proof against the owner's dump (`P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon Moon-USA-RF-Retail.cia`,
3.2 GB, content 0 `0xBEDD7000`, NCCH at 0x3940, ExeFS at +0x2E00, RomFS at +0x634000, flags
`0000000101030000`):

- the implementation's keygen reproduces ctrtool `-v`'s derived `Key0`/`Key1` exactly;
- ExHeader hash, ExeFS header hash and RomFS superblock hash all verify; the RomFS plaintext starts `IVFC`;
- `.code`, `banner`, `icon` decrypt **byte-identical** to `ctrtool --exefs` output (ctrtool's own decryption);
- NIST AES-128-CTR vector and the ticket title-key vector (CBC, IV = title id) pass in the same harness.

The dump is a repack: ExeFS per-file hashes are zero, the ticket title key is the dev placeholder string; neither
affects the NCCH path. Evidence (scripts/logs) under `build/DS/CIA/` when the waves land.

## 4. Keys and policy (owner directive 2026-11-28)

- **Built-in keys are base64 in a constants file**: `src/cia3ds/src/builtin_keys.rs` with
  `pub const AES_KEYS_B64: &str = "..."`. It is generated once from the owner's
  `P:\Games\Nintendo\aes_keys.txt`; because `AGENTS.md:94` forbids scripts that write `.rs`, the generator
  (`scripts/3ds_keys_b64.py`) **prints** the constant to stdout and a human/agent pastes it (the wave doc records
  the command). The module decodes and parses it at `KeyBag::builtin()`; no network.
- **No key-file override**: the built-in set is used as-is; there is no flag or env path by which an external
  `aes_keys.txt`/`boot9.bin` replaces it (owner correction, 2026-11-28). `--keys` keeps its Switch meaning
  (`prod.keys`) and is never read as a 3DS key source.
- **Seeddb**: `NXRS_3DS_SEEDDB`, else `<data>\keys\seeddb.bin`; a seed is per-title data, not a key, and never
  replaces the built-in key set.
- `src/cia3ds/Cargo.toml` is `publish = false` (it carries key material). The implementation is from the
  documented formats/algorithms (3dbrew + observed behaviour), not copied from GPL code.
- The repo is public; base64 is obfuscation, not protection. Recorded as risk R1 - owner-directed. User-facing
  "no keys included" wording is updated in the engine banners/doctor and the contract (README is out of scope).

## 5. The module: `src/cia3ds` (pure format/crypto)

New workspace member, **no dependency on `translator`/`translator3ds`**, `publish = false`:

| File | What |
|---|---|
| `Cargo.toml` | `aes = "0.8"`, `sha2 = "0.10"`, `base64 = "0.22"` (all already in the engine lock); no engine deps; `publish = false` |
| `src/lib.rs` | crate root; `KeyBag`, `CiaFormat`, `Ncch`, `DecryptingSource`, error lines |
| `src/builtin_keys.rs` | the base64 key constants (generated; the only file with key material) |
| `src/keys.rs` | `KeyBag` (slots, common keyYs, generator constant), `KeyBag::builtin()`, `parse_aes_keys`, `parse_boot9`, `generate_key`, lookup with named errors |
| `src/crypto.rs` | AES-128 CTR and CBC over `aes` (block API), BE counter increment, 16-byte chunking; NIST tests |
| `src/cia.rs` | `CiaFormat` (header/sections/content offsets, TMD records, ticket parse + title-key decrypt, content CBC layer); `smdh(path)` convenience for a future artwork caller |
| `src/ncch.rs` | `Ncch` header/flags parse, media unit, region map, primary/secondary key selection, counter build, seed hook |
| `src/seeddb.rs` | seeddb parser + lookup + seed check |
| `src/source.rs` | `DecryptingSource::open(&Path, &KeyBag)`: positional `read_at(offset, len)` over its own `File`, decrypting encrypted ranges on demand; one-shot verification of the three NCCH hashes; bounded memory; `Send + Sync` |
| `tests/` | unit vectors and synthetic fixtures (section 8) |

`cia3ds` exposes its own `File`-backed source; `rom.rs` adapts it behind a local trait. The source maps
**absolute dump offsets**, so `Title`'s existing arithmetic is untouched: the source knows the content-0 offset,
the NCCH region map and the keybag, and returns plaintext for any read; reads outside encrypted regions pass
through.

## 6. Pipeline integration (the "drops in like other file types" requirement)

- **translator3ds**:
  - `rom.rs` gains a local `pub trait ReadAt: Send + Sync { fn read_at(&self, offset: u64, len: u64) ->
    Result<Vec<u8>, Error>; }`, implemented for `Blob` and for a `cia3ds::DecryptingSource` wrapper; `Title`
    stores `Box<dyn ReadAt + Send + Sync>` (no `Blob` clone exists; `dyn` keeps the public signatures' shape).
  - **The hook is `from_ncch`**, after its current refusals (`rom.rs:307-320`): read the 0x200 header, check the
    ExHeader SHA-256 (hash over `ncch+0x200` vs header 0x160). If it matches plaintext, the dump is already
    decrypted (use `Blob` as today). If not and keys are available, build the `DecryptingSource`, verify the
    ExHeader hash through it, then continue; if no key applies, keep the donor line plus the keys hint. The
    existing `.code` name lookup (`rom.rs:331-351`) stays the fallback for flagged-but-plain dumps and is reused
    through the source - no second scan.
  - `cia_executable` returns a struct (`offset`, `title_id`, `ticket`/CBC info) instead of a bare `u64`, so the
    source can build the content layer.
  - Additive API: `Title::load_with(path, &Keys)`, `Title::open_with(blob, &Keys)`,
    `Title::from_ncch_with(blob, ncch, &Keys)`; the existing `load/open/from_ncch` call them with `None`
    (builtin). `translator3ds::title::open_with(path, &Keys)` is the CLI entry; `open(path)` stays.
  - `DumpFiles` (`title.rs:217-224`) must **share** the same reader/Titles (`Arc<Title>` or the `Arc` source),
    not `Title::open(Blob::open(&self.path))` - the re-open would bypass the keybag.
  - `romfs.source` gains a **key identity token** for encrypted sources (W3 derives it from the decrypted
    bytes: the ExHeader plus the first RomFS bytes), so a changed engine key set forces a re-extract instead of
    a stale "current" record.
- **CLI** (`pipeline.rs`, `main.rs`): `build_3ds` prints `3DS keys: builtin` when decryption runs; `--keys`
  help stays `prod.keys`. The doctor line (`main.rs:849`) and the "No games or keys included" banners
  (`pipeline.rs:840,1003`) get the 3DS wording (R8). Everything downstream (module lines, gen key over
  decrypted bytes, staging, `--target web` still W7) is unchanged.
- **Launcher**: **unchanged code**. It already accepts an encrypted `.cia` by the TMD bit
  (`sources.rs:130-132`); the build now succeeds. Source SMDH art is a pre-existing gap (no source import sets
  `cover` today) and is not in this track; if the owner wants it, contract v2 gains an artwork query in a later
  wave (W3b, deferred) - never a crate dependency.
- **Docs**: `docs/LAUNCHER_CONTRACT.md` gains the "encrypted 3DS input is decrypted with the built-in key set"
  line; README is out of scope and stays untouched.

## 7. Errors, gaps and limits

| Case | Behaviour |
|---|---|
| No key material for a title | `the built-in 3DS key set cannot decrypt this title (<region> SHA-256 mismatch)` |
| Missing seed for a seed-crypto title | named refusal naming `seeddb.bin`/`NXRS_3DS_SEEDDB`; no silent wrong key |
| NCCH v1 / `flags[6] != 0` | named refusal ("unsupported NCCH version/media unit") |
| TWL (DSi) CIAs | refuse by title-id family (`0x00048004`, `0x00048005`, `0x0004800f`) |
| DLC/patch CIAs | first version: content 0 only (the exe); a patch's replaced content 0 follows the same path; extra contents named as out of scope |
| Dev-unit CIAs | the built-in set is retail; a dev-unit dump is refused by the hash check (out of scope) |
| Repacks with zeroed ExeFS hashes | NCCH-wide hashes only; per-file hashes checked when non-zero |
| 3 GB RomFS | decrypt-on-read, bounded buffers; no temp copy; measure the Moon staging time in W3 evidence |
| Wrong/partial keys | first hash mismatch aborts with the region named; nothing is staged |
| Existing refusal tests | `rom.rs:665-683` and `title.rs:308-333` change outcomes with the probe/ticket path; update them and keep the donor lines for the no-key case |

## 8. Wave plan

Each wave: wave doc first (`docs/waves/CIA-W<n>.md`), tests with `cargo test --release -p <crate>`, evidence under
`build/DS/CIA/`, commits on the wave branch `CIA-W<n>`, never `gameplay-harness`, never push (docs/31). The lead
adds the ledger rows under a new **"3DS CIA decrypt - 2026-11-28"** section of `docs/32-REMAINING-WORK-PLAN.md`.

| Wave | Outcome | Exit criterion (measured) |
|---|---|---|
| **CIA-W0 Plan + review** | This doc reviewed against the architecture; corrections applied | Done 2026-11-28 (review record above); the plan names the crate, the streaming source, the key policy and every touched file; no code |
| **CIA-W1 Crypto core** | `src/cia3ds` skeleton: builtin base64 keys generator (prints to stdout), keybag parsers, keygen, AES-128 CTR/CBC, seeddb parser | `cargo test -p cia3ds` green: NIST CTR vector, keygen matches ctrtool's `D8F6../A43F..` pair, ticket title-key vector (`D401..`), `aes_keys.txt`/`boot9.bin` parse, seeddb lookup; no consumer yet; `Cargo.lock` updated (root) |
| **CIA-W2 CIA+NCCH source** | CIA/TMD/ticket/NCCH parsers, region map, decrypt-on-read source, hash verification, failure messages; synthetic encrypted CIA/.3ds/seed/CBC fixtures | On the real Moon dump, streamed content 0 decrypts with **all three NCCH hashes verifying** and `.code`/`banner`/`icon` byte-identical to ctrtool's dump; memory bounded; synthetic seed and CBC fixtures pass; no workspace consumer yet |
| **CIA-W3 Engine integration** | `rom.rs::from_ncch` hook + `ReadAt` + `Title::*_with` + `DumpFiles` sharing + CLI (keys line, doctor/wording) + tests + contract line | `nxrs-build build "<Moon>.cia" --no-build` through the normal 3DS branch stages the same tree a decrypted dump stages (byte-compared vs the source's own decrypted reads), prints the keys line; an encrypted `.3ds` also stages; wrong-key/no-key messages as section 7; `cargo test --workspace --exclude renhdrum --locked` green; Switch untouched; `DumpFiles` regression test (test-only keybag) |
| **CIA-W4 Verification + ledger** | Real-title evidence, doc closure, optional launcher wording | Evidence folder lists the checks; `docs/32` rows updated; the D2 supersession noted; the remaining named titles tried (Ultra Moon/Star Fox/Sonic) with evidence or a named reason |

Dependencies: W0 -> W1 -> W2 -> W3 -> W4 (W1 is the natural split: the crypto verifies alone). W3b (launcher
source-art through contract v2) is **deferred**, owner-gated, and not part of the exit criteria. No wave touches
`runtime3ds`/`os3ds`/`gpu3ds`/`front` or the other session's waves.

## 9. The complete file list

**New crate `src/cia3ds`:** `Cargo.toml` (`publish = false`), `src/lib.rs`, `src/builtin_keys.rs`,
`src/keys.rs`, `src/crypto.rs`, `src/cia.rs`, `src/ncch.rs`, `src/seeddb.rs`, `src/source.rs`, `tests/`.

**Changed files:**

| File | Change |
|---|---|
| `Cargo.toml` (root) + `Cargo.lock` | member `src/cia3ds`; lock entry (`--locked` CI) |
| `src/translator3ds/Cargo.toml` | dependency `cia3ds` |
| `src/translator3ds/src/rom.rs` | `ReadAt`, the `from_ncch` probe/hook, `cia_executable` struct, `*_with` variants, refusal/tests |
| `src/translator3ds/src/title.rs` | `DumpFiles` shares the reader; `open_with`; key identity in `romfs.source` |
| `src/translator3ds/src/testfix.rs` | encrypted `.cxi`/`.cia`/`.3ds` fixtures (test-only key bags) |
| `src/translator3ds/src/lib.rs` | re-export `cia3ds` for the CLI |
| `src/cli/src/pipeline.rs` | keys line, wording/banner |
| `src/cli/src/main.rs` | `--keys` help, doctor line (849) |
| `docs/LAUNCHER_CONTRACT.md` | encrypted 3DS input line |
| `src/launcher/src/constants/words_library.rs` | only if a wording line is needed (no code, no dependency) |
| `scripts/3ds_keys_b64.py` | prints the base64 constant to stdout (AGENTS.md:94) |
| `docs/32-REMAINING-WORK-PLAN.md` | lead: the CIA-W0..W4 rows |

**Wave docs:** `docs/waves/CIA-W1.md`, `CIA-W2.md`, `CIA-W3.md` (and `CIA-W4` if split).

## 10. Risks, decisions and coordination

| # | Risk / question | Recommendation |
|---|---|---|
| R1 | Keys in a public repo (base64 is obfuscation) | Owner-directed; one generated constants file; never in tests/logs/evidence; key material never printed |
| R2 | Wrong-key UX | The NCCH hashes are the gate; the error names the region and the built-in key set |
| R3 | Launcher boundary | `AGENTS.md:53`: the launcher never depends on an engine crate. No launcher code; its encrypted-`.cia` acceptance already works. Source art is a separate, later contract-v2 question |
| R4 | CIA content CBC layer and TWL/DLC breadth | CBC: implement + synthetic test; TWL: refuse by title-id family; DLC/patch: content 0 only in the first waves, named |
| R5 | Seeddb coverage | Parse + verify the check word; a missing seed refuses; path/env fixed in section 4 |
| R6 | Two sessions on 3DS work | This track owns `docs/37`, `docs/waves/CIA-W*`, `src/cia3ds`, the small hooks; never edit `docs/36` or `docs/waves/3DS-W*`; shared files in small additive hunks, rebased on `gameplay-harness` before merge; ledger gets a separate section |
| R7 | Throughput on a 3 GB RomFS | Block CTR over `aes`; decrypt only requested ranges; no temp copy; measure Moon staging in W3 |
| R8 | "No keys included" text becomes false | Update `pipeline.rs:840,1003`, `main.rs:849`, About/words, `docs/LAUNCHER_CONTRACT.md`; README stays untouched (out of scope); state that the built-in retail key set ships |
| R9 | `romfs.source` currency ignores keys | Add the key-identity token for encrypted sources (section 6) |
| R10 | NCCH v1 / unit-shifted images | Out of scope; named refusal (section 2) |
| R11 | The 3DS port plan's D2 says "no key lane" | This directive supersedes it; `docs/37` and the ledger record it; the other session's lead may update `docs/36` when it next touches that doc |

**Decisions recorded:** module = new crate `src/cia3ds` (pure, `publish = false`); keys = base64 constants
(owner), built-in only (no key-file override); decryption = decrypt-on-read, no temp file; pipeline = the
existing 3DS branch, no new steps; no launcher dependency; first test title = the owner's Pokémon Moon `.cia`;
verification = stored NCCH hashes + byte-compare against ctrtool's decryption.

**UNVERIFIED / later:** the CIA CBC layer, seed-crypto titles beyond a synthetic, TWL titles, DLC/patch extra
contents, dev-unit key sets, NCCH v1/unit-shifted images, throughput on a full 3 GB staging, and launcher source
art. Everything in section 3 is verified as of 2026-11-28 against the owner's dump and ctrtool 1.2.1 (ctrtool's
`KeyBag.cpp`, `NcchProcess.cpp`, `CtrKeyGenerator.cpp` at `3DSGuy/Project_CTR`).
