# USB-EXPORT · standalone A32 export

Base `5f42157`, USB1, CPU fixtures only. Format 1 builds signed native libraries;
docs/48A instead needs original NSOs and native-layout guest addresses as data.
The drive preflight found only 4,817 of 11,725 files. Require a complete, nonempty
inventory and fail on traversal or read errors.

## Plan before code

- `src/cli/src/main.rs`, `ios_folder.rs`: build-only portable layout, early
  target/sign validation, reuse folder metadata and artwork.
- `src/cli/src/pipeline.rs`, new `ios_portable.rs`: bypass compiler discovery and
  branch at A32 layout before translation. Use the real package/data and shader
  paths, write format 2 and a two-column module table with strict inventory.
- `src/cli` tests: actual synthetic export, damaged inputs, native layout regression.
  Run release tests and build nxrs-cli; smoke the command.
- `docs/LAUNCHER_CONTRACT.md`, docs/48A and this record: command and proof limits.
  Real export and play.py belong to the lead after USB-BOOT releases the title.

## Result

`build` accepts `--target ios --ios-layout portable` and skips compiler discovery,
code generation, engine lookup, signing and SDK checks. The shared A32 layout
supplies names and bases. The normal package path applies updates, writes RomFS,
control data and ExeFS, and the exporter restores original NSO bytes where the
native writer normalizes compression. It installs embedded and `--portable-dlc`
packages without stubs and runs shader prebuild/import. `cheats.rs` exposes its
existing NPDM ID reader for extracted folders. The 3DS sniff now skips directories.

`ios_portable/inventory.rs` hashes all regular files including dot assets, rejects
links, unrepresentable names, native libraries, Mach-O magic and read errors, then
checks the nonempty checksum file by reading it back. Its data totals feed the
shared manifest fields. A fresh folder prevents stale format-1 code or old assets
entering the inventory. A second export to the same folder fails rather than
overwriting it. A failed export removes only its newly created game folder.

## CPU evidence

- `cargo test --release -p nxrs-cli`: 86 unit and 4 integration passed, 3 opt-in
  ignored overall. An early filtered build caught edits in progress (missing
  module and argument); all five native `ios_folder` tests passed after wiring.
  New tests were added after implementation, not run red on the base.
- `src/cli/tests/ios_portable.rs` runs the CLI with an empty tool path, missing
  clang and invalid Apple bundle prefix. It checks the exact table (main 0x200000,
  subsdk2 0x600000 after a large BSS, sdk 0x800000; no rtld), original NSOs,
  control title/version, ACI0 ID, cover, RomFS, imported shader, legal notices,
  both JSON files and an independent hash walk. No C, objects, code directory,
  dylibs or signature fields. Also checks refusal of incompatible options, bad
  modules/ID/ISA, disguised Mach-O, missing shaders/DLC and existing exports.
  Inventory unit test covers empty, unreadable-as-directory, hidden, newline
  and symlink cases. Native app/folder, signing and host tests passed.
- `cargo build --release -p nxrs-cli`; `target/release/nxrs-build build --help`
  lists app, folder and portable. `build missing --target ios-sim --ios-layout
  portable` exits 2 naming `--target ios` before opening the source.
- Editing slip: direct `rustfmt --edition 2021 src/cli/src/ios_portable.rs`
  formatted that new file and its new child `ios_portable/inventory.rs` rather
  than using `cargo fmt` for a bulk format. Review both in `7fc7d73`.

## Lead handoff (after title release only)

Use the library's configured title directory `G`, output name `N`, base and update
paths `BASE` and `UPDATE`, and `NXRS_PROD_KEYS` as in IOS-IPA §8. `D` is the
portable sibling of IOS-LAUNCHER §4's native folder. Use a fresh destination.

```sh
D="$G/nxrs-ios-portable/$N"
target/release/nxrs-build build "$BASE" -o "$N" --update "$UPDATE" \
    --target ios --ios-layout portable --outdir "$D" \
    --shaders-from "$G/nxrs/$N/$N.app/Contents/MacOS/${N}_data" --machine
```

For separate add-ons include `--portable-dlc "$DLC"` per package. From
`$D/$N.nxrsgame` run `shasum -a 256 -c checksums.sha256` and inspect
`game.json`, `program/a32.tsv` and the tree for zero native payloads.
The native regression is `PYTHONDONTWRITEBYTECODE=1 python3 scripts/play.py nsmbu`
from the repo, then inspect route, anomalies and sheets. That is not portable boot
proof. Real package, update and DLC success, game execution, device and drive
behaviour remain unverified. No title, GPU, device, drive or benchmark used here.
