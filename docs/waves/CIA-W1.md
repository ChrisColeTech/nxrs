# CIA-W1 - Crypto core: `src/cia3ds` proves the 3DS primitives (no consumer yet)

**Status: wave complete, awaiting lead acceptance.** Brief: the new crate `src/cia3ds` - keybag, keygen, AES-128 CTR/CBC, seeddb -
plus `scripts/3ds_keys_b64.py`, the root workspace member line and this doc. Plan: `docs/37-CIA-DECRYPT-PORT-PLAN.md`
sections 3, 4, 5, 8 (W1 row), 9; protocol `docs/31-DELEGATION-PROTOCOL.md`; `AGENTS.md`. Base commit `d06c9a0`,
branch `CIA-W1`, worktree `D:\Projects\RecompLauncherEngine-CIA-W1`.

## Goal and boundary

Deliver a pure, out-of-tree-testable crate that owns the 3DS crypto facts W2/W3 need, with **no consumer**:
`KeyBag` + parsers (`aes_keys.txt`, `boot9.bin`), the 128-bit key generator, AES-128 CTR (big-endian 128-bit
counter) / CBC, and the `seeddb.bin` parser + seed check. Tests pin NIST CTR (single + multi-block), the two
key-generator vectors, the ticket title-key vector and a synthetic `aes_keys.txt`/boot9/seeddb.

**Unit boundary (owner directive).** This wave touches only `src/cia3ds`, `scripts/3ds_keys_b64.py`, the root
`Cargo.toml`/`Cargo.lock` member line and this doc. It does not touch `translator3ds`, `src/cli`, the launcher,
`runtime3ds`/`os3ds`/`gpu3ds`/`front`, `docs/36`, any `docs/waves/3DS-W*`, or the ledger (`docs/32`, lead-owned).
No CIA/NCCH parsing, no decrypt-on-read source (W2), no network, no other titles. Cross-unit defects are reported,
not fixed.

## Expected files

| File | What |
|---|---|
| `src/cia3ds/Cargo.toml` | `publish = false`, edition 2021; deps `aes = "0.8"`, `sha2 = "0.10"`, `base64 = "0.22"` (all already in the root lock); no engine deps |
| `src/cia3ds/src/lib.rs` | crate docs naming W2/W3 consumers; exports `KeyBag`, `KeyError`, `generate_key`, `crypto`, `seeddb`; `builtin_keys` stays crate-private |
| `src/cia3ds/src/builtin_keys.rs` | generated `pub const AES_KEYS_B64: &str = "...";` - the **only** file with key material; one crate-internal doc line |
| `src/cia3ds/src/keys.rs` | `KeyBag` (KeyX/KeyY/KeyN per slot, `common0..5`, `generatorConstant`, ordered), `builtin()`, `parse_aes_keys`, `parse_boot9`, `generate_key`, `normal_key`, `common_key_y`, `title_key_decrypt`, named errors |
| `src/cia3ds/src/crypto.rs` | AES-128 block helpers over `aes`; CTR with big-endian 128-bit counter over arbitrary byte lengths; CBC decrypt/encrypt; NIST tests + CTR round-trip |
| `src/cia3ds/src/seeddb.rs` | 24-byte records (program id 8 bytes little-endian + 16-byte seed), lookup by program id, seed-check helper (`SHA-256(seed \|\| program_id)` first BE u32); synthetic-fixture test |
| `scripts/3ds_keys_b64.py` | reads an `aes_keys.txt`, extracts the `:AES` block, base64-encodes the UTF-8 text, **prints** the paste-ready constant to stdout; writes no file (`AGENTS.md:94`) |
| `Cargo.toml` (root) + `Cargo.lock` | member `src/cia3ds`; lock entry (root lock, `--locked` CI) |
| `build/DS/CIA/W1/` (untracked) | test log, verbose derived-value output, generator command + entry count |

## Pinned facts used as tests (lead-pinned; derived values allowed)

Key generator, 128-bit big-endian wrap:
`normal = ROR41( ((KeyX ROL 2) XOR KeyY) + 0x1FF9E9AAC5FE0408024591DC5D52768A )`, byte-wise 128-bit
ROL/XOR/add/ROR. (Reference facts only: ctrtool `CtrKeyGenerator.cpp`/`KeyBag.cpp` at 3DSGuy/Project_CTR, GPL-3.0,
not vendored; the implementation here is ours from the algorithm.)

| Vector | Input | Expected (derived) |
|---|---|---|
| KeyGen primary | builtin `slot0x2CKeyX`, keyY `27dca9c1f694db57d4748ce22bfc8f5a` | `d8f641024f70f07452d235f989d5f9dd` |
| KeyGen secondary | builtin `slot0x25KeyX`, same keyY | `a43f502d8f9e1eda8bfdc978fae14a76` |
| Ticket title key | AES-CBC decrypt `52696b754b48332a2a52696b754b4833`, key = keygen(`slot0x3DKeyX`, `common0`), IV = title id `0004000000175e00` BE + 8 zero bytes | `d4016c1ecdd2ba5e2a2c6f88e9b3040e` |
| NIST AES-128-CTR (SP 800-38A F.5.1) | key `2b7e151628aed2a6abf7158809cf4f3c`, counter `f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff`, plaintext `6bc1bee22e409f96e93d7e117393172a` (and 4-block continuation) | `874d6191b620e3261bef6864990db6ce` ... |
| NIST AES-128-CBC (F.2.1) | key `2b7e...4f3c`, IV `000102030405060708090a0b0c0d0e0f` | first block `7649abac8119b246cee98e9b12e9197d` (decrypt back to plaintext) |
| Seed check | synthetic seed + program id (see `seeddb.rs` test) | first BE u32 of SHA-256(seed \|\| LE program id) |

The owner's `aes_keys.txt` was inspected structurally only (labels, lengths, section names - no values) to write the
parser: `:AES`/`:RSA`/`:ECC` section lines, `#` comments, blank lines, `key=hex` (parser also accepts `key: hex`
and whitespace inside a value). Default generator constant is the public value above; the file's
`generatorConstant` equals it (verified by equality, not printed).

## Builtin key set and parsing

- `:AES` block contents: `generatorConstant`, `slot0xXXKeyX/Y/N`, `common0..5`, plus OTP/movable/New3DS extras the
  parser ignores. Recognised entry counts in the owner's file (no values): 32 KeyX, 16 KeyY, 50 KeyN, 6 common,
  1 generatorConstant.
- `KeyBag::builtin()` base64-decodes `AES_KEYS_B64`, parses it, and requires the entries W2 needs by name: KeyX
  0x2C/0x25/0x3D and `common0..5` (named errors otherwise). The bag stores ordered maps and exposes counts for the
  test ("expected entry set by name/count, never by value").
- `parse_aes_keys` accepts a full file (skips `:RSA`/`:ECC` and comments) or a bare `:AES` block, so the override
  path can reuse it unchanged.
- `parse_boot9` reads the retail KeyX table: 3dbrew `Bootloader` "Boot9 image data memory layout" pins the image data
  section at `0xffffb088` (file `0xb088`) and the 0x400-byte retail `aes-keyinit` table at `0xffffd860`
  (**file `0xd860`**) = 64 x 16-byte KeyX slots, slot index = position. The dev-unit table at `0xffffdc60` (file
  `0xdc60`) is recorded but not selected (no dev-unit evidence in this wave); the parser requires a boot9-sized
  image (`>= 0xdc60`) and returns KeyX-only. Synthetic fixture only; no real `boot9.bin` is opened.

## Key-material discipline

- Key material from the owner's `aes_keys.txt` lands only in `src/cia3ds/src/builtin_keys.rs` (generated once). No
  value from that file is printed in logs, evidence, tests, this doc or commit messages; tests assert
  presence/counts and derived values only.
- The one non-derived key input outside `builtin_keys.rs` is the pinned Moon keyY `27dca9c1f694db57d4748ce22bfc8f5a`
  in the vector table and the keygen test: those are the public NCCH signature bytes the lead supplied as a test
  input, not a value read from the owner's key file.
- The generator prints to stdout and writes nothing (`AGENTS.md:94` forbids scripts that write `.rs`); the constant
  is pasted by hand. Base64 is obfuscation, not protection (plan R1, owner-directed).
- Derived keys (keygen/title-key outputs) are allowed as expected test values and evidence; no raw KeyX/KeyY/KeyN/
  common value from the key file is ever written outside `builtin_keys.rs`.

## Verification

```powershell
cargo test --release -p cia3ds
cargo test --workspace --exclude renhdrum
cargo clippy -p cia3ds --all-targets -- -D warnings
py scripts/3ds_keys_b64.py P:\Games\Nintendo\aes_keys.txt   # paste output; record command + entry count only
```

Evidence under `build/DS/CIA/W1/`: `cargo-test.log` (the release test run, `--nocapture` so the derived
keygen/ticket/seeddb values are recorded), `generator.txt` (command line + entry counts, no values), `clippy.log`.
No `dist` rebuild (nothing ships yet).

## Outcome (filled at the end)

Landed as planned, no consumer linked yet:

- `src/cia3ds/Cargo.toml` (`publish = false`, edition 2021, `aes`/`sha2`/`base64` only), root member line and
  `Cargo.lock` entry. `cargo test --release -p cia3ds` runs 19 tests green: NIST CTR single + four blocks, NIST CBC
  encrypt/decrypt, CTR unaligned round trip, big-endian counter increment/wrap, both keygen vectors, the ticket
  title-key vector, `aes_keys.txt` synthetic parse (section filtering, `:`/spaced values, named structural
  failures), builtin entry counts + required slots, boot9 synthetic table, seeddb parse/lookup/check/verified, and
  the named-error checks.
- `cargo test --workspace --exclude renhdrum` green (67 `test result: ok` blocks, no failures; the existing
  renhdrum link defect at the root is why the flag is required and is untouched).
- `cargo clippy -p cia3ds --all-targets -- -D warnings` clean. Clippy is not the engine's norm in `AGENTS.md`; it
  ran because the crate is new and it is cheap, and is recorded as an extra.
- `scripts/3ds_keys_b64.py` generated `AES_KEYS_B64` (7384 base64 chars from the 147-line `:AES` section); the
  constant in `builtin_keys.rs` equals a fresh generator run. Entry counts: 32 KeyX, 16 KeyY, 50 KeyN, 6 common,
  1 generatorConstant. No key values in this doc, the evidence, tests or commits; derived values appear only in the
  pinned table above and in the test log.
- Evidence: `build/DS/CIA/W1/cargo-test.log` (release test run with `--nocapture`, so the derived keygen/ticket/
  seeddb outputs are recorded), `workspace-test.log`, `clippy.log`, `generator.txt` (command + counts). `build/` is
  not committed. No `dist` rebuild.

Deviations from the brief, each deliberate:

1. **boot9 is implemented, retail table only.** 3dbrew's `Bootloader` page pins the image-data section at
   `0xffffb088`/file `0xb088` and the 0x400-byte retail `aes-keyinit` table at file `0xd860` (64 x 16-byte KeyX,
   slot = position); `parse_boot9` requires an image through `0xdc60` and reads that table. The dev-unit table at
   `0xdc60` is documented in the source but not selected (no dev-unit evidence in this wave, and the plan's
   override path does not need it yet). Only a synthetic fixture proves it; no real `boot9.bin` was opened.
2. **`seed_check` hashes the program id in its stored little-endian bytes** (`seed || program_id.to_le_bytes()`),
   matching plan section 3.4's "stored little-endian" record layout; the synthetic check words are precomputed
   outside the crate (`0x268831E4`, `0xFD42294B`) so the test is not self-referential.
3. **`KeyBag::builtin()` is strict about the entries W2 needs** (KeyX 0x2C/0x25/0x3D, `common0..5`); `parse_aes_keys`
   itself stays permissive (unknown names ignored, `=` or `:` accepted, whitespace inside a value ignored) so the
   same parser serves an override `aes_keys.txt`.
4. **The generator normalizes line endings to LF** (`splitlines` then an LF join) so the constant does not depend on
   the owner's CRLF checkout; the script still prints only the const and writes nothing.
5. **A NIST AES-128-CBC vector was added** beyond the brief's CTR/ticket tests because CBC already exists for the
   ticket and the content layer (W2).

Goes to W2: `cia`/`ncch`/`source` modules, the decrypt-on-read source, hash verification, and the seed-derived
secondary keyY (`SHA-256(keyY || seed)[0..16]`), none of which this crate exports yet.
