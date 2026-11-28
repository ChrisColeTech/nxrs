# CIA-W3 - Engine integration: an encrypted 3DS dump stages like a decrypted one

**Status: wave complete, awaiting lead acceptance (send-back corrections applied).** Brief: hook
`src/cia3ds` into the normal 3DS pipeline so `nxrs-build build <x> --no-build` stages exactly what
a decrypted dump stages, and the wrong-key paths are named. Plan:
`docs/37-CIA-DECRYPT-PORT-PLAN.md` sections 6, 7, 8 (W3 row), 9; protocol
`docs/31-DELEGATION-PROTOCOL.md`; `AGENTS.md`; W1/W2 wave docs; the merged crate `src/cia3ds`.
Base commit `22bc71b`, branch `CIA-W3`, worktree `D:\Projects\RecompLauncherEngine-CIA-W3`.

## Lead correction (2026-11-28)

The owner rejected the README edit and the key-file override. The corrections, quoted:

1. "i never said make any changes to the readme. that was out of scope"
2. "and i never said a key file should be able to replace my built in key"

Applied: `README.md` is restored to `22bc71b` and not edited; the 3DS key-file override path and
its CLI flag, parsing, warning and test are removed; production 3DS key loading is exactly
`KeyBag::builtin()`; the refusal names the built-in set and advertises no key file.
`NXRS_3DS_SEEDDB` stays (a seed is per-title data, not a key, and never replaces the built-in
set). The in-memory `*_with(&KeyBag)`/`*_with_seeddb` APIs stay for tests and the engine passes
the built-in bag. `--keys` remains the Switch `prod.keys` and is never a 3DS key source.

## Goal and boundary

The parser and decrypt-on-read source landed in W1/W2 with no consumer. W3 makes the engine
use them:

- `rom.rs`: a local `ReadAt` reader trait, a `Title` that owns its reader, `*_with` variants,
  the ExHeader-SHA-256 encryption probe in `from_ncch`, a `CiaExecutable` struct from
  `cia_executable`, and named refusals.
- `title.rs`: `open_with`/`open_with_seeddb`, `DumpFiles` sharing the opened reader (no second
  open that bypasses the opened key bag), and a key identity row in `romfs.source` for
  encrypted sources.
- CLI: built-in 3DS keys only, `NXRS_3DS_SEEDDB` (seeds are not keys), the `3DS keys: builtin`
  line when decrypting, the doctor line, and the R8 wording now that the built-in 3DS retail
  key set ships.
- Docs: the `docs/LAUNCHER_CONTRACT.md` 3DS paragraph. `README.md` is not touched.

**Unit boundary (owner directive).** `src/translator3ds` (`rom.rs`, `title.rs`, its tests),
`src/cli` (`pipeline.rs`, `main.rs`), `docs/LAUNCHER_CONTRACT.md`, root `Cargo.lock`, and this
doc. No launcher code, no ledger (`docs/32`), no `docs/36` or `docs/waves/3DS-W*`, no crate
redesign. A `cia3ds` bug found by the hook is reported, not fixed here; the send-back's error-text
change in `src/cia3ds/src/source.rs` is owner-directed. No `dist` rebuild.

## Pinned integration facts used

- The hook is `rom.rs::from_ncch`, not `title::open` (which only reads 0x200 for `kind_of`).
- **Encryption probe = the ExHeader SHA-256**, not `flags[3] != 0`: read 0x400 at
  `ncch + 0x200`, compare with header 0x160. A match (or `flags[7] & 0x04`, NoCrypto) keeps
  today's `Blob` path; otherwise build `cia3ds::DecryptingSource` with the built-in key bag,
  which re-verifies the ExHeader (and the ExeFS/RomFS hashes) before the title is read.
- `cia3ds` exposes a `File`-backed source; a local `ReadAt: Send + Sync` is implemented for
  `Blob` and for a thin wrapper over `DecryptingSource`. `Title` stores
  `Arc<dyn ReadAt + Send + Sync>`.
- Additive API: `Title::load/open/from_ncch` stay and delegate to
  `load_with/open_with/from_ncch_with` with the built-in key bag; `translator3ds::title::open`
  stays and `open_with` is added. The `*_with` methods take an in-memory `KeyBag` for tests and
  never read a user key file.
- `DumpFiles` shares the opened reader (`Arc<dyn ReadAt>` + the RomFS data offset), never a
  second `Title::open(Blob::open(path))`.
- `cia_executable` returns a struct (content-0 offset, title id, CBC marker). A CBC content's
  NCCH header is encrypted, so the source is opened before the header magic is trusted.
- `romfs.source` gains a `keys` row for encrypted sources, derived from the decrypted bytes
  (a key/seed change gives a different token, so a stale "current" copy is re-extracted).
- CLI: `--keys` keeps its Switch `prod.keys` meaning and is never read as a 3DS key source.
  `NXRS_3DS_SEEDDB` (else `<data>\keys\seeddb.bin`) supplies per-title seeds only.
- Wording R8: the built-in retail 3DS key set ships; Switch titles still need the user's
  `prod.keys`; encrypted 3DS dumps are read with the built-in set.
- The refusal: `the built-in 3DS key set cannot decrypt this title (<region> SHA-256
  mismatch)`; the donor line `the dump is encrypted, it has to be decrypted first (...)` is
  kept for the no-probe case.

## Files

| File | Change |
|---|---|
| `src/translator3ds/Cargo.toml` | dependency `cia3ds`; `sha2` for the probe/token |
| `src/translator3ds/src/lib.rs` | re-export `cia3ds` for the CLI (no CLI `Cargo.toml` edge) |
| `src/translator3ds/src/rom.rs` | `ReadAt`, source-owned `Title`, `*_with`, `CiaExecutable`, probe/hook, refusals, tests |
| `src/translator3ds/src/title.rs` | `open_with`/`open_with_seeddb`, shared `DumpFiles`, `keys` row, tests |
| `src/translator3ds/src/testfix.rs` | encrypted fixtures with a real RomFS tree (wraps the `cia3ds` W2 fixtures) |
| `src/cia3ds/src/source.rs` | the hash-mismatch wording names the built-in set, no key-file flag |
| `src/cli/src/pipeline.rs` | built-in key bag, seeddb loading, `3DS keys: builtin`, R8 banner |
| `src/cli/src/main.rs` | help/about, doctor line (no 3DS key flag) |
| `docs/LAUNCHER_CONTRACT.md` | encrypted-3DS input paragraph |
| `Cargo.lock` | the translator3ds dependency edges (`--locked`) |
| `docs/waves/CIA-W3.md` | this doc |

## Tests

`cargo test --release -p translator3ds`, `cargo test --release -p nxrs-cli`,
`cargo test --workspace --exclude renhdrum --locked`.

- `rom.rs`: the plaintext fixture now stores its ExHeader SHA-256, so the probe keeps reading
  it; a dump decrypted with its flags left alone still loads; an unreadable ExeFS is told
  straight.
- `rom.rs`: an encrypted bare NCCH (`.cxi`) opens with a test-only in-memory key bag, reads the
  same `.code`/ExHeader/RomFS file/icon, and the built-in set / a wrong in-memory key bag is
  refused with `the built-in 3DS key set cannot decrypt this title (ExHeader SHA-256 mismatch)`.
- `title.rs`: an encrypted `.cia` (including the CBC/ticket content layer) opens through the
  TMD path; an encrypted `.3ds` opens through the NCSD partition and stages; the old
  content-bit-only fixture is replaced by the crate fixtures.
- `title.rs`: `write_data` on an encrypted `.cia` with an in-memory test key bag stages
  `exefs/code`, `exefs/exheader.bin`, `romfs/...`, `control.smdh` and a `romfs.source` with
  `marker romfs.ds` and a `keys` row (the DumpFiles regression: the second open would use the
  built-in set and fail).
- `cli`: no key-file flag/parser; production loading is `KeyBag::builtin()`.

## Evidence

`build/DS/CIA/W3/` (not committed): the normal CLI `--no-build` staging of the owner's Moon
`.cia` with the built-in keys, timed; a listing; SHA-256 of `exefs/code` against ctrtool's
extracted `code.bin`; `control.smdh` magic; the `romfs.source` rows; and the wrong-key refusal
from the test-only foreign in-memory bag (no CLI flag). No key values.

```powershell
cargo test --release -p translator3ds
cargo test --release -p nxrs-cli
cargo test --workspace --exclude renhdrum --locked
cargo clippy -p translator3ds -p nxrs-cli --all-targets -- -D warnings
cargo fmt -p translator3ds -p nxrs-cli -- --check
```

## Outcome

Landed and verified against the owner's Moon dump, then corrected per the send-back above.

**Built:**

- `src/translator3ds/src/rom.rs`: `ReadAt` (for `Blob` and the `Decrypted` wrapper, chunked at
  the crate's 16 MiB cap), a `Title` that owns `Arc<dyn ReadAt>`, `load_with`/`open_with`/
  `from_ncch_with` (+ `*_with_seeddb`), the ExHeader-SHA-256 probe in `from_ncch`, the
  `CiaExecutable` struct (offset, title id, CBC marker; a CBC content opens the source and
  checks the TMD/NCCH agreement), `is_encrypted`/`key_token`, and the refusal
  `the built-in 3DS key set cannot decrypt this title (<region> SHA-256 mismatch)`; the donor
  line is kept for the no-probe case. NCCH v1, unit-shifted images, TWL and missing-seed
  refusals pass through from `cia3ds` verbatim.
- `src/translator3ds/src/title.rs`: `open_with`/`open_with_seeddb`; `DumpFiles` holds the
  opened `Arc<dyn ReadAt>` and the RomFS data offset, never re-opens the dump; `romfs.source`
  gains a `keys <hex>` row for encrypted sources.
- `src/translator3ds/src/testfix.rs`: the W2 `cia3ds` fixture keys wrapped around the
  translator's plaintext `.cxi`, whose RomFS tree is real, producing encrypted
  `.cxi`/`.cia`/`.3ds`.
- `src/translator3ds/src/lib.rs`: re-exports `cia3ds` so `nxrs-cli` needs no new Cargo edge.
- `src/cia3ds/src/source.rs`: the hash-mismatch text names the built-in set and no key file.
- `src/cli/src/pipeline.rs`: production loading is `KeyBag::builtin()`, `NXRS_3DS_SEEDDB`/
  `<LOCALAPPDATA>\nxrs\keys\seeddb.bin` for per-title seeds, the `3DS keys: builtin` line when
  decrypting, and the R8 banner.
- `src/cli/src/main.rs`: help/about and the doctor line say the built-in set; no 3DS key flag.
- `docs/LAUNCHER_CONTRACT.md`: builtin-only policy, seeddb stated as seeds-not-keys.
- `README.md`: unchanged from `22bc71b` (owner correction).

**Tests:** `cargo test --release -p translator3ds` (78 lib, 1+6+1 integration), `cargo test
--release -p nxrs-cli` (49 + 1 ignored; the removed override test is gone),
`cargo test --workspace --exclude renhdrum --locked` all green. One earlier workspace run failed
on the pre-existing, untouched `os::ipc::tests::sm_and_dispatch` (order/race; it passes in
isolation and in the final run), the same class as the graphics race W2 recorded. The
new/changed tests: the ExHeader-hash probe (a dump decrypted with its flags left alone still
loads, a broken ExeFS is told straight), an encrypted `.cxi` with a test-only in-memory key bag
vs. the built-in/wrong bag, a `.cxi` with no stored ExHeader digest (the donor line is kept),
an encrypted `.3ds` through partition 0 (opened and staged), an encrypted `.cia` (including the
CBC/ticket layer) vs. the built-in set, and `write_data` on an encrypted `.cia` with an in-memory
test bag (the `DumpFiles` regression) with the `keys` row.

**Verified (evidence `build/DS/CIA/W3/`, not committed):**

- Fresh `nxrs-build build "<Moon>.cia" --no-build` through the normal 3DS branch with the
  built-in keys: 25.2 s total (translate 19.6 s, data 5.5 s; 665 RomFS files, 3023.8 MB in
  5.5 s), printed `3DS keys: builtin`; the second run finds the RomFS current. Staged tree:
  `exefs/code`, `exefs/exheader.bin`, `romfs/` (665 files), `control.smdh` (`SMDH`),
  `romfs.source` (`marker romfs.ds`, `extracted`, `stamp`, `keys …`).
- `exefs/code` SHA-256 equals ctrtool 1.2.1's decompressed `code.bin`; `control.smdh` equals
  ctrtool's `icon.bin`; `exheader.bin` equals ctrtool's `--exheader` output's first 0x400
  (ctrtool also writes the 0x400 access descriptor, so its file is 0x800).
- A test-only in-memory foreign key bag is refused with the new built-in-set message; no
  user key file and no CLI flag exists.

**Deviations, each deliberate:**

1. **The `keys` token is derived from decrypted bytes** (the ExHeader plus the first 0x200 of
   the decrypted RomFS), not a hash of the built-in constants. No user key file exists; the
   decrypted bytes change whenever the key/seed does.
2. **`*_with_seeddb` variants** are added beside the pinned `*_with(&KeyBag)` ones, so the
   CLI can use `NXRS_3DS_SEEDDB` and the crate's missing-seed refusal is surfaced; the pinned
   methods delegate with no seeddb.
3. **`cia3ds` is re-exported from `translator3ds`** instead of adding a `src/cli/Cargo.toml`
   dependency.
4. **The W2 CBC fixture's TMD signature type is zero**; the engine honors the signature type
   (RSA-2048 vs RSA-4096), so the test patches the fixture's TMD to `0x00010004` before
   opening it. The real Moon TMD is RSA-2048; the crate's own parser hardcodes 0x140.
5. **`cargo clippy ... --all-targets -- -D warnings` is clean for our files** but the exact
   command reports pre-existing lints in `src/translator`, `graphics`, `os`, `src/cli/cc.rs`,
   `fpsfind.rs`, `profile.rs` and `stubgen.rs` (untouched; base fails the same way). Our two
   crates are clean with `--no-deps`.
6. **`cargo fmt --check` cannot pass for the crates as a whole**: the base commit's engine
   files are not rustfmt-1.10-clean (`git show HEAD:src/translator3ds/src/arm.rs | rustfmt
   --check` shows diffs). The changed files (`rom.rs`, `title.rs`, `testfix.rs`, `pipeline.rs`)
   pass `rustfmt --check`; reformatting the whole crates was reverted to keep the diff small.

No `dist` rebuild: the engine change ships with the lead's release build. Switch code is
untouched; the full workspace suite is the gate.
