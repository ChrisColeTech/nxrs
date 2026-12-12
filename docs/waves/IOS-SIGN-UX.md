# IOS-SIGN-UX - Choosing the iOS signing identity in the launcher

**Status: plan (2026-12-11); results in section 8 when built.** Branch `IOS-SIGN-UX`, worktree
`/Users/chris/Projects/nxrs-ios-sign-ux`, base `5ddbac7`. The launcher, one read-only engine verb and the
contract text. Wave IOS-IPA (docs/47) owns `nxrs-build --target ios`, the packaging and the act of signing; nothing
here signs, and nothing here writes to a keychain.

Owner's design (2026-12-12, "that works"): the owner chooses once which identity iOS builds are signed with, sees
that choice wherever an iOS build starts, and the launcher never picks between two certificates by itself. On this
Mac the certificates' names mislead (the personal team's common name carries a company e-mail, the company team's
is the owner's name), so the **team** leads every label and the choice is stored by the certificate's **SHA-1**.

## 1. Engine side (`src/cli`)

### 1.1 `nxrs-build ios-identities` (this wave)

Spelled as the other hyphenated verbs (`update-info`, `shader-xlate`, `pad-bridge`, IOS-IPA's `ios-probe`), not as
a group: `dlc` is the only group and it has four verbs. No `--json` flag: JSON is its only output, as `contract`
only prints. New module `src/cli/src/iosident.rs` (IOS-IPA has `ios.rs`); `main.rs` gets the `mod` line, the
`Cmd::IosIdentities` variant, its name in `SUBCOMMANDS` and one match arm.

It prints one JSON document on stdout and exits 0 whenever it can answer (also on Windows and Linux):

```json
{"format": 1, "build": false, "reason": "…", "identities": [
  {"sha1": "<40 upper-case hex>", "name": "<certificate CN>", "teamId": "<OU>", "teamName": "<O>",
   "notBefore": "2026-01-02T03:04:05Z", "notAfter": "2027-01-02T03:04:05Z",
   "valid": true, "expired": false, "problem": ""}]}
```

- `build`: **the capability signal.** True when this nxrs-build's `build --target` accepts `ios` (read from the
  command's own definition, so it turns true by itself when IOS-IPA adds the value) and the host is macOS. The
  launcher shows its iOS entries only then. An nxrs-build without the verb exits 2 (clap), which the launcher
  reads as no iOS.
- `reason`: one sentence when `build` is false or the keychain could not be read; else empty.
- `identities`: every code-signing identity `security find-identity -p codesigning` lists (a certificate with
  its private key), valid or not. `valid`: it is in that command's "Valid identities only" part. `expired`:
  `notAfter` is before now. `problem`: what `security` put in brackets after a refused one
  (`CSSMERR_TP_CERT_EXPIRED`), else empty. The subject and dates come from the certificate itself
  (`security find-certificate -a -Z -p`, matched by its `SHA-1 hash:` line, the DER read by a small reader in
  the module: no new crate).
- Read-only: two `security` runs that list; no private key is touched, nothing is signed, nothing is written, no
  prompt (checked on this Mac before building on it: both commands answer in 20 ms with no dialog).
- Not macOS: `{"format":1,"build":false,"reason":"iOS apps are built and signed on a Mac","identities":[]}`.

### 1.2 `--sign` (the spelling only; IOS-IPA implements it)

`build … --target ios --sign <sha1>|none`: `<sha1>` is the identity's 40 hex digits (any case), never a name;
`none` is the unsigned `.ipa` IOS-IPA builds today. With an identity nxrs-build signs with exactly that one and
fails (exit 1, `@result\terror\t<reason>`) when it is not a valid identity in the keychain or anything else
signing needs is missing (a provisioning profile); it never falls back to another identity or to unsigned.
Without `--sign` the build is unsigned. The launcher always passes it.

## 2. Contract additions (`docs/LAUNCHER_CONTRACT.md`)

A section "iOS builds (`--target ios`)" after "Web builds", and rows in "The invocations": the verb and its JSON,
the capability rule, `Build > iOS` = the build's arguments with `--outdir <iosDir>` (`<base>/nxrs-ios/<name>`,
docs/47 P6), `--shaders-from` as for web, then `--target ios --sign <sha1>|none` last; success is exit 0 and
`<iosDir>/<name>.ipa`; the log is `<iosDir>/<name>.build.log`; the native build and the library entry are not
touched (as web).

## 3. Launcher: where the answer lives

- `services::ios_identities::ask` runs the verb (5 s limit) where the launcher already looks for its tools, on the
  worker thread of `App::refresh_tools` (as psxrs-build's `doctor`); the answer is `Toolchain::ios`
  (`model::ios_identity::IosEngine`: `build`, `reason`, `identities`). No answer, another exit code or text that is
  not the document: no iOS. It gates nothing else.
- Settings keys: one top-level key of `library.json` this launcher writes only when something is set, as
  `psxrsBuild`: `"iosSigning": {"identity": "<SHA-1>" | "none", "hidden": ["<SHA-1>", …]}`; no `identity`: nothing
  chosen. `Library::ios` (`model::ios_signing::IosSigning`).
- No team id, fingerprint or name is in source; tests use invented identities.

## 4. The surfaces

### 4.1 Settings > iOS (a sixth rail entry, last; copies Settings > Engine)

Shown only when `Toolchain::ios.build`. The rail window, Groups, Rows and info marks of `settings_tabs.rs`; the
immediate action is a ghost button under a readout's place, as Engine's *Check again*.

```
[tile] Signing (i)
Signing identity (i)   [ select ]
<status line>
[Refresh]
────
[tile] Identities (i)
<Team name (TEAMID)> (i)   [Never use]  <common name> · expires 2027-12-10
…
▸ Hidden (n)                                   (collapsed)
    <Team name (TEAMID)> (i)   [Use again]  <common name> · expires …
```

- **Signing identity** (`select.rs`'s combo, drawn here because it needs a placeholder): first **Don't sign
  (unsigned .ipa)**, then every valid identity that is not hidden, each `Team name (TEAMID) — common name —
  expires YYYY-MM-DD`. Nothing chosen shows *Not chosen*; a saved identity that is expired, refused or gone shows
  as that (`… — expired 2025-01-01`, `Not in the keychain (ABCD…1234)`) and is not an option.
- **Status line** (`form::status`, red for the stopping states), only what the launcher knows:

| State | Line |
|---|---|
| nothing chosen | Nothing is chosen yet: the first iOS build asks. |
| unsigned | iOS builds are not signed: a sideloading tool signs the .ipa when it installs it. |
| chosen, valid | iOS builds are signed as *Team (ID)* with “*CN*”, which expires *date*. |
| chosen, expired | (red) The chosen identity, *Team (ID)* “*CN*”, expired on *date*. iOS builds stop until you choose another. |
| chosen, refused by the keychain | (red) The chosen identity, *Team (ID)* “*CN*”, is not valid for signing (*problem*). iOS builds stop … |
| chosen, gone | (red) The chosen identity (*ABCD…1234*) is no longer in the keychain. iOS builds stop … |
| zero identities | No signing identity was found in the keychain: an iOS build can only be unsigned. Create one in Xcode (Settings > Accounts > Manage Certificates), then press Refresh. (after the line of the choice, when there is one; the engine's `reason` after it when it gave one) |

- **Refresh** finds the tools again (the same worker; disabled while it runs).
- **Identities**: every identity the keychain has, hidden ones apart. *Never use* moves one to **Hidden** (a
  collapsed header; *Use again* brings it back) and, when it was the chosen one, sets the choice back to nothing
  chosen. Hidden identities are never options and never asked about. The marks are part of the Draft: **Apply**
  saves them with the choice, the X discards them. Each button's accessible name carries the identity
  (`Never use <Team (ID)>, <CN>`).
- Engine without iOS: no rail entry; `Action::Settings(5)` shows Play.

### 4.2 Build (the Native / Web chooser, `flows/target.rs`)

With the capability the Build chooser has a third equal button, **iOS**, its heading "Build {game} natively, for
the web or for iOS?" and one more sentence. Disabled with its reason like the others (another build, no source, no
nxrs-build, a psxrs entry). Play is unchanged (nothing here installs or runs an iOS build).

### 4.3 iOS pressed: what the build will use (Choices boxes, `message::choices`)

| Saved choice | What opens |
|---|---|
| identity, valid | **Build** / "Build {game} for iOS?" / "Signing as *Team (ID)*" + the certificate's name and expiry + where the .ipa goes. Buttons **Change signing…** (opens Settings > iOS) and **Build**. |
| unsigned | the same with "Unsigned: a sideloading tool signs the .ipa when it installs it." |
| nothing chosen (or the chosen one hidden) | **Build** / "How should iOS builds be signed?" / each offered identity as a line, the note that the answer is remembered. One button per identity (`Team (ID)`) and **Don't sign**; with more than two identities, or two of one team (the buttons could not tell them apart), **Choose in Settings…** and **Don't sign**; with none, **Don't sign** alone and the zero-identities sentence. The answer is saved, then the build starts. |
| expired / refused / gone | an error message, **Build** / "Cannot build for iOS" / the status line's sentence + "Choose another in File > Settings > iOS." Nothing starts. |

The same rule is in the build itself (`check_build`): an iOS build with nothing chosen, or an identity that is not
valid now, does not start whatever asked for it. The build's console starts with its `Signing:` line.

## 5. Files

| File | What |
|---|---|
| `src/cli/src/iosident.rs` (new), `main.rs` (4 places) | the verb |
| `docs/LAUNCHER_CONTRACT.md`, `src/launcher/PLAN.md`, this file | the contract and plan text |
| `constants/ios.rs`, `words_ios.rs` (new); `words_settings.rs`, `words_target.rs`, `timing.rs` | names and words |
| `model/ios_identity.rs`, `ios_signing.rs`, `ios_tests.rs` (new); `args.rs`, `library.rs`, `library_json.rs` | the answer, the choice, its JSON, `build_ios` |
| `services/ios_identities.rs` (new); `toolchain.rs` | the run, `Toolchain::ios` |
| `flows/ios.rs` (new); `action.rs`, `dispatch.rs`, `target.rs`, `build.rs`, `build_engine.rs`, `build_finish.rs`, `runs.rs`, `relink.rs`, `web.rs`, `settings.rs`, `tools.rs` | the build's target becomes Native / Web / Ios; the ask, the refusal, the finish |
| `ui/windows/settings_ios.rs` (new); `settings.rs`, `mod.rs`, `ui/widgets/rail.rs` (a phone icon) | the tab |
| `cli/startup.rs`, `flags.rs` | `--show-window ios-settings` (captures) |
| `src/bin/fake_engine/ios.rs` (new), `fake_engine.rs` | `ios-identities` from `ios-identities.json` beside it (none: exit 2), `--target ios` writes `<name>.ipa` naming its `--sign` |
| `tests/ios_sign.rs`, `tests/ui_ios.rs` (new) | below |

## 6. Tests

- Engine (`iosident.rs`): `security` text with two valid identities whose names mislead, an expired one and
  none; certificates made for the test (invented teams) read for O, OU, CN and dates; the JSON; the capability
  from a command with and without `ios` among `--target`'s values.
- Model (`ios_tests.rs`): the answer parsed (and text that is not it: no iOS); the choice's round trip through
  `library.json` by fingerprint, untouched when nothing is set; every state's status line; hide and use again.
- Flow (`tests/ios_sign.rs`, the fake engine): the answer asked from a real process; `--sign <sha1>` and
  `--sign none` reach the engine; expired and gone refuse with the message and start nothing; nothing chosen
  asks, remembers and never takes the first; zero identities offer only unsigned; an engine without the verb or
  with `build` false has no iOS anywhere.
- Window (`tests/ui_ios.rs`, kittest): the tab in each state of 4.1 by its visible text; Never use / Use again;
  the chooser's iOS button and the "Signing as" box; no iOS entry or button with an engine that lacks it.

## 7. Verification

`cargo test` and `cargo clippy --all-targets -- -D warnings` in `src/launcher` against the base counts; file
lengths of every file added or changed; `cargo test -p nxrs-cli`; `cargo check -p nxrs-cli` for
`x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`; the real `nxrs-build ios-identities` on this Mac with
`security find-identity -v -p codesigning` compared before and after; pictures of the tab (chosen, expired) from
the launcher's own `--screenshot` with the fake engine and a scratch data folder.

## 8. Results

(filled in when built)
