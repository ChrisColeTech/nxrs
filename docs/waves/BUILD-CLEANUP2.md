# BUILD-CLEANUP2 - every build and publish tool deletes its own temporary output

Base `0c5b4f8` on `macos`; worktree `nxrs-build-cleanup2`, branch `BUILD-CLEANUP2`. Rule: docs/31 "Build tools clean up
what they create". Deliverable: code, tests and a measured before/after.

## Plan (before code)

1. **Payload (iOS device build).** `<iosDir>/Payload/<name>.app` is the app the `.ipa` zips, and stays beside it
   (Odyssey: 6.4 GB beside a 4.9 GB `.ipa`). Consumers are being listed (launcher reads only `<name>.ipa`; the CLI
   prints a path inside Payload as the build result). After the `.ipa` is written and checked, and `build.json` is
   final, the device build removes `Payload/` (switch `NXRS_KEEP_PAYLOAD=1` keeps it). The printed result becomes the
   `.ipa`. Same for `ios-probe` and `ios-host` (`nxrs-probe.ipa`, `nxrs-host.ipa`). A failed build removes nothing of
   the previous output; a failed `.ipa` write removes its own `.ipa.part`.
2. **`<game>_build` folders.** Two different things carry that name: nxrs-build's `<outputName>_build` (generated C,
   objects, link record: the incremental cache and `relink`'s input) and `<TITLE ID>_build` at the root of a game's
   folder, written by the nxnative/kartnative `dm` scripts (extract, shader, run with saves, dmhost). The survey
   decides what is dead; nothing is deleted under the games drive.
3. **Other leftovers.** Survey each output location (macOS single and multi-program, iOS app/folder/portable/sim, web,
   3DS, probe, host). Fix what a failed or finished build leaves: a failed Mac publication's generation under
   `.nxrs/<id>` (a staged full copy), `<name>.app.tmp` after a failed codesign, `.ipa.part`.
4. Tests: a successful device build step leaves no Payload and a failed one leaves the previous `.ipa` and Payload
   intact; the keep switch; a failed Mac generation is removed, one under a journal is kept.
5. Docs: LAUNCHER_CONTRACT iOS section, `docs/env_switches.tsv` (one hand-inserted row).

## Expected files

`src/cli/src/ios.rs`, `pipeline.rs`, `ios_host.rs`, `main.rs`, `mac_publish.rs`, `programs/mac.rs`;
`docs/LAUNCHER_CONTRACT.md`, `docs/env_switches.tsv`, this file.
