# A32-TARGETS: NSMBU's main scene gets its render targets on macOS (ledger A1; docs/46 F8, F9)

Owner: one delegated wave agent. Lead: main session. Opened 2026-12-11, worktree
`/Users/chris/Projects/nxrs-a32-targets`, branch `A32-TARGETS` (base `4171426` on `macos`). Protocol
`docs/31-DELEGATION-PROTOCOL.md`. Title owned: New Super Mario Bros. U Deluxe (`0100EA80032EA000`, v0 + the 1.0.2
update). One GPU (Apple silicon, MoltenVK); the lead's Sonic relink shares the CPU at the start of the wave, so the
frame-time numbers are indicative.

**Behaviour.** NSMBU boots, runs and presents, but every shot is black. A32-RESOLVE measured: the small passes draw
(48×48, 2048×512), the main scene's ~220–280 draws a frame are skipped for "no render target" (284 a frame), and
~884 record misses a frame come from ~30 distinct objects `record: texture 0x… never initialized`.

**Hypothesis (the brief's).** The colour and depth textures the game passes to `nvnCommandBufferSetRenderTargets`
for the main scene are records the host never saw initialized through the path it resolves by: built inside the
game's own `nn::gfx` wrapper objects, or lost by the host's lookup for a 32-bit record (the tag at +0x00 cleared by
Initialize's whole-object write, docs/46 F6; the game writing the descriptor bytes at +0x04).

**Disproved if** the missing addresses are initialized through a proc the host handles (then the miss is the lookup
key), or the no-target draws persist once the records resolve (then the target list itself is misread).

## Plan

1. **Backup** the title's `.ini` files and save to `build/backup/<date>/` in this worktree; checked after each relink.
2. **Baseline** on the unmodified base `4171426`: build, relink NSMBU, one `play.py nsmbu` run with the diagnostics
   on (`NXGFX_A32_GUARD=all`, `NXGFX_A32_GUARD_DUMP`). Reported also as the lead's acceptance run for the two merges
   on `macos`: boot, presents, faults against `20261211-060126-final2`, the counters.
3. **Decode the ~30 missing objects**: for each address in `record: texture … never initialized`, what the bytes
   are (a diagnostic dump of the object and its neighbourhood at the first miss, with the caller's lr), which guest
   code passes it (`a32dis.py` / capstone over `main.patched.bin`, from the lr of the SetRenderTargets call sites),
   and which NVN procs, if any, the host saw at that address or at the object the address lies inside.
4. **Fix** so the host resolves them: the right key or the right decode, per D1 (records in place, host data in
   serial-keyed side tables) and D2 (nothing switches on `backed()` beyond what already does; anything that changes
   the identity map's behaviour is named in the report as needing the Windows run).
5. **Tests** for each behaviour added (graphics crate; os if the guard changes).
6. **Final run** against the baseline: NoTargetDraws and RecordMisses per frame, draws and passes per frame, the
   sheets, the `nsmbu.checks` route, frame time.

Expected files: `src/graphics/src/nvn/tex.rs` (the 32-bit record lookup), `src/graphics/src/nvn/abi32.rs` and
`cmd.rs` (SetRenderTargets, if the list is misread), `src/os/src/boot32.rs` (guard diagnostics, if needed),
`docs/env_switches.tsv` (any new switch), this doc.

Not in this wave: the ~1 s hang (A2), memory growth (A3), movies, input, performance, F1's tests, packaging.

## Log

