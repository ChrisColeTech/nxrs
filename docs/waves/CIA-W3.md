# CIA-W3 - Engine integration: an encrypted 3DS dump stages like a decrypted one

**Status: in progress.** Brief: hook `src/cia3ds` into the normal 3DS pipeline so
`nxrs-build build <x> --no-build` stages exactly what a decrypted dump stages, and the
no-key/wrong-key paths are named. Plan: `docs/37-CIA-DECRYPT-PORT-PLAN.md` sections 6, 7, 8
(W3 row), 9; protocol `docs/31-DELEGATION-PROTOCOL.md`; `AGENTS.md`; W1/W2 wave docs; the
merged crate `src/cia3ds`. Base commit `22bc71b`, branch `CIA-W3`, worktree
`D:\Projects\RecompLauncherEngine-CIA-W3`.

## Goal and boundary

The parser and decrypt-on-read source landed in W1/W2 with no consumer. W3 makes the engine
use them:

- `rom.rs`: a local `ReadAt` reader trait, a `Title` that owns its reader, `*_with` variants,
  the ExHeader-SHA-256 encryption probe in `from_ncch`, a `CiaExecutable` struct from
  `cia_executable`, and named refusals.
- `title.rs`: `open_with`/`open_with_seeddb`, `DumpFiles` sharing the opened reader (no second
  open that bypasses the override keybag), and a key identity row in `romfs.source` for
  encrypted sources.
- CLI: `--3ds-keys`, `NXRS_3DS_KEYS`, `NXRS_3DS_SEEDDB`, the `3DS keys:` line when
  decrypting, the doctor line, and the R8 wording now that the built-in 3DS retail key set
  ships.
- Docs: the `docs/LAUNCHER_CONTRACT.md` 3DS paragraph and the README key sentence.

**Unit boundary (owner directive).** Only `src/translator3ds` (`rom.rs`, `title.rs`, its
tests), `src/cli` (`pipeline.rs`, `main.rs`), `docs/LAUNCHER_CONTRACT.md`, the README key
sentence, root `Cargo.lock`, and this doc. No launcher code, no ledger (`docs/32`), no
`runtime3ds`/`os3ds`/`gpu3ds`/`front`, no `docs/36` or `docs/waves/3DS-W*`, no crate
redesign. A `cia3ds` bug found by the hook is reported, not fixed here. No `dist` rebuild.

## Pinned integration facts used

- The hook is `rom.rs::from_ncch`, not `title::open` (which only reads 0x200 for `kind_of`).
- **Encryption probe = the ExHeader SHA-256**, not `flags[3] != 0`: read 0x400 at
  `ncch + 0x200`, compare with header 0x160. A match (or `flags[7] & 0x04`, NoCrypto) keeps
  today's `Blob` path; otherwise build `cia3ds::DecryptingSource`, which re-verifies the
  ExHeader (and the ExeFS/RomFS hashes) before the title is read.
- `cia3ds` exposes a `File`-backed source; a local `ReadAt: Send + Sync` is implemented for
  `Blob` and for a thin wrapper over `DecryptingSource`. `Title` stores
  `Arc<dyn ReadAt + Send + Sync>`.
- Additive API: `Title::load/open/from_ncch` stay and delegate to
  `load_with/open_with/from_ncch_with` with the built-in key bag; `translator3ds::title::open`
  stays and `open_with` is added.
- `DumpFiles` shares the opened reader (`Arc<dyn ReadAt>` + the RomFS data offset), never a
  second `Title::open(Blob::open(path))`.
- `cia_executable` returns a struct (content-0 offset, title id, CBC marker). A CBC content's
  NCCH header is encrypted, so the source is opened before the header magic is trusted.
- `romfs.source` gains a `keys` row for encrypted sources, derived from the decrypted bytes
  (a key/seed change gives a different token, so a stale "current" copy is re-extracted).
  This is the plan's "decrypt identity" intent; the output is identical when two key sets
  both decrypt the same title, so re-extraction is only forced when it matters.
- CLI: `--3ds-keys` and `NXRS_3DS_KEYS` (`aes_keys.txt`/`boot9.bin`), `NXRS_3DS_SEEDDB`;
  `--keys` keeps its Switch `prod.keys` meaning and is never read as a 3DS key file. A file
  without 3DS markers is ignored with a warning and the built-in set stays in effect.
- Wording R8: the built-in retail 3DS key set ships; Switch titles still need the user's
  `prod.keys`; encrypted 3DS dumps are read with the built-in set (override available).

## Files

| File | Change |
|---|---|
| `src/translator3ds/Cargo.toml` | dependency `cia3ds`; `sha2` for the probe/token |
| `src/translator3ds/src/lib.rs` | re-export `cia3ds` for the CLI (no CLI `Cargo.toml` edge) |
| `src/translator3ds/src/rom.rs` | `ReadAt`, source-owned `Title`, `*_with`, `CiaExecutable`, probe/hook, refusals, tests |
| `src/translator3ds/src/title.rs` | `open_with`/`open_with_seeddb`, shared `DumpFiles`, `keys` row, tests |
| `src/translator3ds/tests/common/mod.rs` | encrypted fixtures with a real RomFS tree (wraps the `cia3ds` W2 fixtures) |
| `src/cli/src/pipeline.rs` | 3DS key/seed loading, `3DS keys:` line, `--3ds-keys` plumbing, R8 banner |
| `src/cli/src/main.rs` | `--3ds-keys` (v1 and v2), help/about, doctor line |
| `docs/LAUNCHER_CONTRACT.md` | encrypted-3DS input paragraph |
| `README.md` | key sentence |
| `Cargo.lock` | the translator3ds dependency edges (`--locked`) |
| `docs/waves/CIA-W3.md` | this doc |

## Tests

`cargo test --release -p translator3ds`, `cargo test --release -p nxrs-cli`,
`cargo test --workspace --exclude renhdrum --locked`.

- `rom.rs`: the plaintext fixture now stores its ExHeader SHA-256, so the probe keeps reading
  it; a dump decrypted with its flags left alone still loads; an unreadable ExeFS is told
  straight; a tampered ExHeader (hash mismatch) is refused with the donor line plus the
  `--3ds-keys`/`NXRS_3DS_KEYS` hint.
- `rom.rs`: an encrypted bare NCCH (`.cxi`) opens with the synthetic key bag, reads the same
  `.code`/ExHeader/RomFS file/icon, and refuses with the built-in set (no-key path) and with
  wrong primary/secondary key bags.
- `title.rs`: an encrypted `.cia` (including the CBC/ticket content layer) opens through the
  TMD path; an encrypted `.3ds` opens through the NCSD partition; the old content-bit-only
  fixture is replaced by the crate fixtures.
- `title.rs`: `write_data` on an encrypted `.cia` with an override key bag stages
  `exefs/code`, `exefs/exheader.bin`, `romfs/...`, `control.smdh` and a `romfs.source` with
  `marker romfs.ds` and a `keys` row (the DumpFiles regression: the second open would use the
  built-in set and fail).
- `cli`: the 3DS key-loading helper picks the override, ignores a marker-less file with a
  warning, and reports `builtin` otherwise.

## Evidence

`build/DS/CIA/W3/` (not committed): the normal CLI `--no-build` staging of the owner's Moon
`.cia`, timed; a listing; SHA-256 of `exefs/code` against ctrtool's extracted `code.bin`;
`control.smdh` magic; the `romfs.source` rows; and a wrong/foreign `--3ds-keys` run naming the
failure. No key values.

```powershell
cargo test --release -p translator3ds
cargo test --release -p nxrs-cli
cargo test --workspace --exclude renhdrum --locked
cargo clippy -p translator3ds -p nxrs-cli --all-targets -- -D warnings
cargo fmt -p translator3ds -p nxrs-cli -- --check
```

## Outcome (filled at the end)
