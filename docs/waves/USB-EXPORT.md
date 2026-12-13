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
