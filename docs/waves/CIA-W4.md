# CIA-W4 - Verification: encrypted 3DS input through the installed workflow

Plan: `docs/37-CIA-DECRYPT-PORT-PLAN.md` §6-§8 (W4 row). Lead-run verification wave (no code).
Base `1ba691a`. Worktree `D:\Projects\RecompLauncherEngine-CIA-W4`, branch `CIA-W4`.

## Goal

Close the decrypt track with evidence that the decryptor is part of the normal workflow:

1. the **installed** `nxrs-build` (rebuilt `dist`) reads the owner's encrypted Moon `.cia` and stages it
   exactly like a decrypted dump (`3DS keys: builtin`, `exefs/code`, `romfs/`, `control.smdh`, `romfs.source`);
2. the decrypted 3DS titles stage unchanged (Sonic vs the W1 baseline; Ultra Moon and Star Fox as new runs);
3. the ledger/plan close W0-W4 and name what remains unproven.

No engine code changes in this wave; commits are the wave doc and (after the merge) the ledger/plan closure.

## Titles and checks

| Title | Input | Checks |
|---|---|---|
| Pokemon Moon | `P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon Moon-USA-RF-Retail.cia` | dist CLI `--no-build`; `3DS keys: builtin`; `exefs/code` and `control.smdh` hashes vs W2/W3; RomFS count/bytes; `romfs.ds` + `keys` row |
| Sonic Generations | `...\Sonic Generations (3ds)\Sonic Generations (USA) Decrypted.3ds` | stage; compare `exefs/code`/`control.smdh` and RomFS count with `build/DS/W1/sonic/Sonic_data` |
| Pokemon Ultra Moon | `...\Pokemon Ultra Moon (3ds)\Pokemon Ultra Moon (USA) ... .3ds` | stage; record `exefs/code`, `exefs/exheader.bin`, `control.smdh` hashes; RomFS count/bytes |
| Star Fox 64 3D | `...\Star Fox 64 3D (3ds)\Star Fox 64 3D (USA) (En,Fr,Es) (Rev 3).3ds` | same as Ultra Moon |

The wrong-key / no-key refusals were proven in W3 (test-only foreign bag; the CLI has no key-file override) and
are not re-run here.

## Verification

1. `pwsh -NoProfile -File scripts/build/build.ps1 -SkipGnu -KeepCache` (the installed engine carries the
   decryptor), then the runs above with `dist\nxrs\nxrs-engine\nxrs-build.exe`.
2. Hashes/counts logged under `build/DS/CIA/W4/` (text only; no decrypted game data committed; `build/` is not
   committed).
3. Disk checked before the 4 GB title's staging; staged trees deleted after the counts if space is needed.

## Outcome

- `dist` rebuilt with `scripts/build/build.ps1 -SkipGnu -KeepCache` (1m26s); every run below used the installed
  `dist\nxrs\nxrs-engine\nxrs-build.exe`.
- **Moon `.cia`** (encrypted): `3DS keys: builtin`; 526 chunks / 75,361 functions; RomFS 665 files / 3023.8 MB
  in 6.0 s; `exefs/code` `fbe0ce6d…adba1` and `control.smdh` `eec51f23…efaf` identical to W3/ctrtool;
  `romfs.source` has `marker romfs.ds` and `keys 84f26b…5b46`.
- **Sonic `.3ds`** (decrypted): `exefs/code` `85daa8d5…`, `exefs/exheader.bin` `54f991d3…`, `control.smdh`
  `f8b4cb19…`, RomFS 22 files / 598.8 MB - all identical to `build/DS/W1/sonic/Sonic_data` (no regression).
- **Ultra Moon `.3ds`**: code `0aa12056…`, exheader `4838d274…`, smdh `8b97e977…`, RomFS 747 files /
  3500.6 MB.
- **Star Fox `.3ds`**: code `0ee44ad5…`, exheader `c5f15665…`, smdh `8c7fdfbb…`, RomFS 14,868 files / 532.5 MB.
- Evidence: `build/DS/CIA/W4/{moon,sonic,ultramoon,starfox}.log`, `evidence.txt` (text/hashes only), plus the W2/W3
  folders.
- **Track closed:** W0-W4 merged. Named gaps: real seed-crypto / CBC-layer / TWL / dev-unit titles (synthetic
  only); full RomFS byte-for-byte compare; a full build/play still depends on the game-port runtime (3DS-W5b+);
  the historical `Claude`-footer strip is deferred while the other session is active.
