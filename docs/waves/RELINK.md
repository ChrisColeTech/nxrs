# RELINK - a quick rebuild of a built game's host (2026-11-30)

Owner: "i need a way to just rebuild the host, and not a full build using the launcher. so when we change the host
or window it only needs a quick rebuild".

## What it is

- `nxrs-build relink --outdir <buildDir> -o <name> [--machine]` (`src/cli/src/relink.rs`): the code DLL linked again
  from the kept chunk objects with the engine libraries beside nxrs-build, the loader refreshed. No source package,
  no translation, no compile. The contract text is `docs/LAUNCHER_CONTRACT.md`, "Relink host".
- The link record `<name>_build\nxrs.link.json`, written by a full build once it linked (`pipeline::build`), removed
  when a full build translates anew and before it compiles.
- The launcher: **Relink host** in the game's context menu after Build (`flows/relink.rs`, `menu_model::relink`),
  disabled with its reason as its tooltip; `nxrs.exe --select-title <title> --relink` headless.

## Decisions

- **The same link command.** Relink calls the full build's `cc::link_dll` and `cc::link_exe`.
- **What "changes generated code" means here.** The gen key cannot be used: it hashes nxrs-build's own bytes, so it
  changes with every engine build, which is exactly when relink is wanted. What makes kept objects wrong for a new
  engine library is the interface they were compiled against, so the record keeps a key of the headers the generated
  C includes (`translator::aot::runtime_headers::HEADERS` and `nxrt.h`) and relink compares it with the key of the
  headers this nxrs-build would write. A translator change that leaves those headers alone does not refuse: the
  kept objects still link correctly, they are only not the newer translation (a full build gives that).
- **Which build folder.** A game built with and without an update keeps a folder for each (`_build`, `_build_v<N>`,
  `_build_base`); the newest record is the last full build's, which is what the DLL beside it was linked from.
- **The compiler version** is recorded and said when another one links; it does not refuse (the objects are valid).
  Another target (MSVC against llvm-mingw) refuses.
- **The launcher entry shows for every built nxrs game**, disabled with the reason when the build has no record,
  so the owner sees why a build from before today needs one full build first. Menu entries had no way to say why
  they are disabled: `Item::Command` gained `why` (the tooltip of a disabled entry).
- **A relink changes nothing in the library entry** (no `builtSource`, `lastBuilt`, INI): it is not a build of the
  game, and a cancelled relink leaves a whole build (the link writes `.part` files and renames).

- **3DS and 32-bit builds (2026-12-01).** They write the same record at their link. Its `engine` names the host
  (`nxfront3ds`, `nxfront32`), which decides the library, the objects' folder and the headers the ABI key covers:
  `recomp.h` for 3DS, `recomp.h` and `switch32.h` for 32-bit. A 32-bit title's module libraries hold no engine, so
  only its entry file is linked again.

## Left

- Linux builds: refused (`relink is built for Windows builds so far`); `link_so` would take the same record.
- Web builds have no relink (the web link is the whole module; `refresh_web_lib` already keeps its library current).
