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

All runs 2026-12-11 under this worktree's `build/play/`, the `nsmbu` scenario through
`/opt/homebrew/bin/python3 scripts/play.py nsmbu --exe <the .app's loader>`. The lead's Sonic relink ran during the
baseline; nothing else of ours ran during the later runs as far as this agent could see (`pgrep`), so the frame
times are indicative.

### Result in one paragraph

NSMBU shows its picture on macOS: the title, the file select, the opening, the world map and Acorn Plains-1, with
every route reference on route and 0 draws without a render target. Three causes were found and corrected, in the
order they hid each other: (1) the backed map's texture tables were keyed by the object's address, and the game
moves its textures with memcpy; (2) on MoltenVK the depth clip range was never set, so the game's blit quads at
z = -w were clipped away; (3) a reused TLS region was zeroed at its raw guest address, a fault at ~181 s. The
brief's hypothesis held in its second form (the host's lookup failed for records that were initialized through a
proc the host handles: the key was the address), and its "disproved if" did not trigger for the targets — but the
picture stayed black after they resolved, for cause (2), which is not a 32-bit matter at all.

### Backup and the build command

`build/backup/20261211-a32-targets/` holds the title's `.ini` (10097 bytes, identical to the lead's copy) and
`threads.txt`; the title had no save folder. `nxrs-build relink --outdir <title's build folder> -o <name>` refuses
on macOS ("holds no build of it (<name>_data is missing)": it looks for `<name>_data` beside the `.app`, and the
data is inside `<name>.app/Contents/MacOS/`), so every relink here was the full
`nxrs-build build <base .nsp> --outdir <folder> -o <name> --update <update .nsp>` (26–29 s: the objects are reused).
That build replaces the `.app` whole: the `.ini` comes back as a 4-line stub each time (and a save folder would be
gone). `scratchpad/a32t-relink.sh` copied the `.ini` to `build/backup/<stamp>-pre-relink/` before each build and
restored it after, checked with `diff -rq` (10 builds through the script, each "ini restored ok"; the first build,
before the script, was restored by hand from the dated backup, same hash). After the last run the title's `.ini`
is byte-identical to the first backup. Not fixed here (lead's instruction); both are side findings.

### Baseline (`4171426`, unmodified): `20261211-071333-base`

`NXGFX_A32_GUARD=all`, `NXGFX_A32_GUARD_DUMP`, `NXRS_WAIT_ACCT=1`, 90 s (as `20261211-060126-final2`).

- Boots, presents (4566 frames in the report's count), no hang this time; **black on all 7 shots** (sheet read),
  OFF-ROUTE at the title (0.937) and after start (0.913).
- Per frame at frame 4560: **284.3 draws with no render target, 883.9 record misses**, 0 Compare / other / ambiguous
  in the steady state (736334 / 4026648 / 322 / 4062 / 1335 in all); 29.0 draws, 29.0 passes; 30 `record: texture …
  never initialized` objects. The same as `final2` (284.3 / 883.9; 29 draws, 29 passes).
- No fault that `final2` did not have: the red lines are the guard's own (hostwrite and game-write lines), the 30
  record objects, the TextureCompare objects and the "descriptor-matched … took the earliest" lines, as before.
  Memory 869 → 1599 MB over the run (final2: 872 → 1627).

### The decode (runs `-rtdump`, `-rtdump2`, `-fix1c`, `-inplace3`; temporary instrumentation, not committed)

What the ~30 objects are. Each is the `NVNtexture` inside one of the game engine's texture holders. A holder
(lengths from `main.patched.bin`, main at 0x200000):

| holder offset | what |
|---|---|
| +0x00, +0x04 | the storage: `NVNmemoryPool *`, offset |
| +0x18.. | the texture's description (u16 width, height at +0x18, +0x1a; format u16 at +0x1e; target at +0x22; +0x3c a u16 kind) |
| +0x40 | **the `NVNtexture`, 0xC0 bytes** — the pointer SetRenderTargets, Compare, Finalize, RegisterTexture get |
| +0x100, +0x104 | the texture's id in the texture pool (-1: none); a flag byte, bit 0 "this holder owns the texture" |
| +0x110 | a spin word (`ldrex`/`strex`) |
| +0x130 | the `NVNtextureView` (16 bytes) |

How a holder gets its texture (all calls through the NVN proc table, i.e. the host):

- `f_00B20BBC` (and two siblings ending at `0xb20994`, `0xb20b70`; this one's Initialize returns to `0xb20c5c`):
  `bzero(temp, 0xC0)` on the stack, a 0x80 builder beside it filled from holder +0x18 (`f_00B72534`),
  `nvnTextureBuilderSetStorage(builder, holder[0], holder[4])`, **`nvnTextureInitialize(temp, builder)`**, then
  `f_00B17844(holder + 0x40, temp, 0, holder[0x108], 1)`; when that returns 0, `nvnTextureFinalize(temp)`.
- `f_00B17844(held, temp, …)`: `nvnTextureCompare(temp, held)` (`f_00B1671C`); equal → return 0 (the holder keeps
  what it has, the caller finalizes the temporary). Otherwise: if the holder has an id, its reference count runs out
  (`f_00B16A94`) and it owns the texture → `nvnTextureFinalize(held)`; then `nvnTexturePoolRegisterTexture` of the
  temporary (`f_00B16740`), the id into held +0xC0, and **`memcpy(held, temp, 0xC0)`** (`0xbad550`).
- Holders are copied the same way: `f_00B176C0` (copy construction) and `f_00B17754` (assignment) memcpy the 0xC0
  bytes, register the copy under an id of its own, and later Finalize that copy alone (`lr 0x00b177a4`,
  1835 times in 30 s on one holder).
- `f_00B1A2xx` (the SetRenderTargets caller, `lr 0x00b1a314`) passes `holder + 0x40` and `holder + 0x130` for each
  colour slot and the depth; `lr 0x00b16de0` is the depth-only form.

So the game treats `NVNtexture` as 0xC0 opaque bytes that it zeroes, moves and copies; every later call names a copy,
never the address Initialize saw; and a copy is finalized without its siblings. The bytes the earlier waves read as
"the game's arm32 driver fields" (pool pointer, u16 dimensions, format, target) are the holder's own header, 0x28
bytes before the texture; "the game writes +0x04 of a texture" was the host's own Initialize on a reused stack slot.

Why the host missed them. On the backed map `nvnTextureInitialize` put its state in `TEX32`, keyed by the object's
address — the stack temporary's. The next Initialize in that slot replaced the entry and released the old host
image. The moved copy carried only the descriptor (the tag at +0x00 was cleared by the record's own write, docs/46
F6), so it resolved, if at all, by descriptor to some other live texture ("took the earliest"), and the scene's
1920×1080 colour and depth targets, whose descriptors no live entry shared, did not resolve: `record: texture …
never initialized`, and their passes had no render target.

A first correction kept the tables and keyed them by a tag that travels in the object (run `-fix1`): 0 draws without
a target and 0 record misses, but 878 "ambiguous descriptor" resolutions a frame — a copy finalized through one
holder took the entry from its siblings, which the identity map's in-place record does not do. So the record went
back into the object, as on every other lane (run `-inplace1`: no red line at all, 206 draws, 43 passes), which is
D1's wording ("records stay in place … what rendered NSMBU on Windows") and removes a `backed()` switch (D2).

The second cause. With the targets resolved the shots were still black. The title's pass dump (`-inplace2`,
`diag-inplace1/`, frame 658, 77 passes) showed the scene drawn in every 1920×1080 pass up to the last one into
`ser323`, and the two kinds of pass that stayed empty were the engine's blits: the last pass, `ser323` into the
window's image, and the 1200×150 / 600×75 chain. Their vertex shader (`dfc8b55e6b4c6d1b`) builds the position from
a matrix whose third row is `[0, 0, 0, -1]`: z = -w, the near plane of NVN's default depth mode. The host sets that
mode with `vkCmdSetDepthClipNegativeOneToOneEXT`, only where the driver has the dynamic state; MoltenVK 1.4.2 here
reports `extendedDynamicState3DepthClipNegativeOneToOne = false` beside `depthClipControl = true` (`vulkaninfo`),
and the pipelines had no `VkPipelineViewportDepthClipControlCreateInfoEXT`, so they clipped z to [0, w] and those
quads were clipped away whole. The bind calls' addresses were checked first (all GPU addresses carry the 0x70 high
word; nothing truncated).

### What changed

- `src/graphics/src/nvn/tex.rs`, `pool.rs`: the texture and builder records are in the object on the backed map as
  on the identity map; `TEX32`, `TEX32_TAG`, `TXB32`, `FILL32`, `tex32_copy`, `tex32_fill`, `fill32_forget_pool` and
  their three tests are gone (docs/46 F4 and F5 corrected code that no longer exists). `tex_view` and
  `tex_view_or_say` keep their signatures. The identity map's code path is the one that was already there, unchanged.
- `src/graphics/src/vk/pipe.rs`, `exec.rs`: `GfxKey::clip` (0 dynamic, `CLIP_MINUS_ONE`, `CLIP_ZERO`), set at the
  draw where the driver lacks the dynamic state, chained into the viewport state of the whole pipeline and of the
  pre-rasterization library part; not persisted (as `vin`, `blend`). Drivers with the dynamic state get key 0 and
  the same bytes as before.
- `src/runtime/src/mem.rs`: `alloc_tls` zeroes a reused region through `a32::host_of`.
- `src/os/src/boot32.rs`, `docs/env_switches.tsv`: `NXGFX_A32_CALLERS=<prefix>`.
- Comments in `perf.rs` and `a32/mod.rs` that named the removed tables.

### Results against the baseline

Three full `nsmbu` runs of the final code (240 s scenario, `NXRS_WAIT_ACCT=1`, the guard off), sheets read:

| | baseline `-071333-base` (90 s) | `-075400-final` | `-075941-final2` | `-080334-final3` |
|---|---|---|---|---|
| code | `4171426` | texture record + clip range | + the TLS line (`aac7413`) | `aac7413`, no relink before it (warm caches) |
| outcome | black, OFF-ROUTE | 50/83 steps, **SIGSEGV at ~181 s** (cause 3) | 83/83, normal exit | 83/83, normal exit |
| draws with no render target, per frame | 284.3 | 0 (0 in all) | 0 (0 in all) | 0 (0 in all) |
| record misses, per frame | 883.9 | 0 | 0 | 0 |
| red lines | 959 (310 kinds; the guard was on) | 0 | 0 | 0 |
| draws / skipped a frame, guest 5–85 s | 33.8 / 171.2 | 214.8 / 0 | 205.9 / 0 | 200.9 / 0 |
| passes a frame, guest 5–85 s | 33.5 | 44.8 | 47.4 | 46.3 |
| GPU / replay ms a frame, guest 5–85 s (frames csv) | 0.45 / 0.57 | 2.90 / 2.11 | 2.98 / 1.89 | 2.71 / 3.17 |
| frame ms, guest 5–85 s: median / mean / p95 | 16.72 / 17.02 / 19.4 | 16.66 / 18.10 / 19.5 | 16.66 / 17.90 / 19.4 | 16.66 / 19.17 / 19.5 |
| frame ms, guest 172–185 s (the course) | — | 16.67 / 17.00 / 19.5 | 16.66 / 17.10 / 19.5 | 16.66 / 17.67 / 19.5 |
| report FPS in [172, 185] s | invalid (off route) | 58.8 mean, 5 % low 51.9 | 58.6 (reported invalid: one check off) | 54.6 mean, 5 % low 31.0 |
| route: title / after_start / map / course / hop_1 | 0.937 / 0.913 / — | 0.153 / 0.004 / 0.013 / 0.007 / 0.024: all on route | 0.152 / **0.609 off** / 0.012 / 0.007 / 0.094 | 0.038 / 0.003 / 0.013 / 0.009 / 0.021: all on route |
| memory, run peak | 1599 MB | 2795 MB | 2943 MB | 2935 MB |
| host images live at the end | 52 | 622 | 616 | 647 |

- The pictures: the title (flower field, the four characters, the logo and "Press L + R to start" once it has
  flown in), the file select, the character choice, the opening (castle, airships, the tree, the flight), the Acorn
  Plains map, Acorn Plains-1 with Mario walking, jumping, taking coins and a mushroom, losing a life to the
  Waddlewing and coming back through the map — as the scenario's comment describes the Windows run.
- `final2`'s `02-after_start` is the title screen with its logo, not the file select: the scenario presses L+R at
  15 s, and in the two runs made straight after a relink (cold pipeline cache) the title had not finished its
  entrance at 15 s (`01-title` there shows the characters still flying in, 0.15 from the reference); the press was
  taken in `final` and not in `final2`. In the warm run the title is complete at 15 s (0.038). The later A presses
  reach the game either way, and the map, course and hop references are on route in all three. A timing matter of
  the scenario against this machine's cold start, not a picture fault; not changed here.
- One black cell: `final2`'s `05-menu_3` at 59 s (the cut between the castle scene and the airships; `final` and
  `final3` caught the scenes on either side). Not chased.
- `gate` lines (segments translated again) are the only anomaly kind, as in the baseline.

### Tests

`cargo test --release -p graphics`: 397 passed (base 397: three tests of the removed tables out, three in), 9
ignored; `-p os`: 197 passed (base 196, one in); `-p runtime`: all pass (the existing TLS reuse test covers the
identity map; the backed translation has no unit test — `BACKING` is process-global — and is shown by `final2` and
`final3` running past 181 s).

### Side findings (not fixed)

1. `nxrs-build relink` does not find a macOS build's data folder (inside the `.app`), and `nxrs-build build`
   replaces the `.app` whole: the `.ini` is reset and a save folder would be deleted (the lead measured the same on
   Sonic).
2. Memory (ledger A3): the run peak is now 2.8–2.9 GB against 1.6 GB at 90 s in the baseline; the scene's images
   exist now (616–647 live host images, ~208 MB of them with memory), which does not account for the rest.
3. The buffer record is still in a table keyed by the object's address on the backed map (`pool.rs` `BUF32`,
   `buf_view`). No buffer miss was logged in any run here, but it is the same shape as the texture tables were:
   a game that moves an `NVNbuffer` by value would miss. It is also the last `backed()` switch in the record layer
   (D2).
4. `docs/44` §4 and `docs/46` F4, F5, F6, F8: the "game-filled object" was the holder's header read 0x28 bytes
   early; F6's overwrite and the dead tag are moot with the tables gone; F8's "wrapper" is the game engine's own
   holder in `main`, not `nn::gfx`, and the table above is its layout.
5. The static clip range applies to every title on a driver without the dynamic state: Sonic on this Mac gets
   z in [-w, w] now where it had [0, w]. Not run here (the lead owns Sonic); the lead's Sonic regression run on the
   merged branch is the check.
6. The scenario's "wait 15" before L+R is too short for a cold start on this machine (above).

