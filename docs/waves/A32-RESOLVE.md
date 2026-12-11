# A32-RESOLVE: how the 32-bit NVN lane resolves objects on macOS, measured and fixed (docs/46 F1–F5, F12, F18, F20)

Owner: one delegated wave agent. Lead: main session. Opened 2026-12-11, worktree
`/Users/chris/Projects/nxrs-a32-resolve`, branch `a32-resolve` (base `182b77d` on `macos`, plus `6d95a2f`: the
previous agent's F2/F3/F12 partial work). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title owned: New Super Mario
Bros. U Deluxe (`0100EA80032EA000`, v0 + the 1.0.2 update), built at
`/Users/chris/games/New Super Mario Bros U Deluxe [0100EA80032EA000][v0]/nxrs/…/*.app`. One GPU, shared with the
MAC-LEAKS wave (Sonic): every performance number here is indicative.

Hypothesis (docs/46 §1): the black screen is specific to the backed map, and the earlier evidence mixed views and
pools in with textures. Disproved if the clean dumps show texture-proc hits behaving as docs/44 §4 described.

## Plan

1. **Baseline**: one NSMBU run on the start state (`6d95a2f`), diagnostics on (`NXGFX_A32_GUARD=all`,
   `NXGFX_A32_GUARD_DUMP`), frame time, replay ms, the F3 counters, the image census.
2. **F12 (finish)**: `play_events` takes a screenshot's file name across both separators (the `Events`/`Events3ds`
   fixtures are Windows paths); `bind_to_harness` on POSIX starts an orphan watchdog that ends the game's process
   group (or the game) when the harness disappears. Gate: `scripts.test_play` green, a real `play.py` smoke run
   against NSMBU's `.app` with its shots and `report.md`.
3. **F4**: `tex32_fill` stops storing game-filled objects by address. A content-keyed cache `FILL32`, keyed by
   (pool, offset), holds the decoded entries matched on (descriptor, storage); `fill32_forget_pool(p)` releases
   their serials from `nvnMemoryPoolFinalize` under `a32::backed()`. `tex32_fill_with(t, pool_of)` is the testable
   core. `tex32_put` drops the replaced serial's tag (the TEX32_TAG leak on re-Initialize).
4. **F5**: the target at +0x4a is a u16.
5. **F18**: macOS `limit_cpus` returns false; the boot log says the CPUs were not pinned.
6. **F1 (code only)**: `NXRS_A32_BACKED=1` backs the 32-bit space off-identity on Linux and Windows (default off:
   nothing changes); the platform layers translate as macOS's do.
7. **F20**: `docs/env_switches.tsv` rows for `NXGFX_VULKAN_LIB`, `NXGFX_A32_GUARD`, `NXGFX_A32_GUARD_DUMP`,
   `NXRS_A32_BACKED`; the macOS rows in `docs/INTERFACES.md` / `PORT_MAP.tsv` where clear.
8. **F2/F3 verified in NSMBU**: the guard's per-kind hits (texture, view, pool apart), the `hostwrite` list per kind
   and offset, the per-frame resolution counters, a title-screen pass dump (do any passes write non-black texels?),
   and the docs/44 §4 object map rewritten below from the new dumps.
9. **Final run** against the baseline; F4's host-image balance over ≥600 frames.

Expected files: `scripts/play.py`, `scripts/play_events.py`, `src/graphics/src/nvn/tex.rs`,
`src/graphics/src/nvn/pool.rs`, `src/runtime/src/macos.rs`, `src/runtime/src/linux.rs`, `src/runtime/src/mem.rs`,
`src/runtime/src/a32/mod.rs`, `src/os/src/boot.rs`, `docs/env_switches.tsv`, `docs/INTERFACES.md`, this doc.

Lead note (2026-12-11, `docs/DECISIONS.md` §11 at `def46c5`): records stay in place (D1); no new record behaviour
switches on `backed()` (D2). Chosen here: `fill32_forget_pool` runs at every nvnMemoryPoolFinalize, on both maps; it
is inert on the identity map, where nothing fills (`tex32_fill` is reached only from the backed lane's `tex_view`).
F5's decode is a pure function of the object's bytes, the same on both maps. F1 stays code only.

## Log

All runs under `build/play/` of this worktree, `NXGFX_A32_GUARD=all`, `NXGFX_A32_GUARD_DUMP`,
`NXGFX_DUMP_AT_S=15`, `NXRS_WAIT_ACCT=1`, the `nsmbu` scenario cut at 90 s. The machine was shared with MAC-LEAKS
(Sonic builds and runs): the frame-time numbers are indicative only.

### Baseline (start state `6d95a2f`): `20261211-054936-base2` (passes in `diag-base/`)

- Black on every shot (sheet read: 7 black cells); OFF-ROUTE from the title on.
- Guest 5–85 s: 1357 frames, frame 33.9 ms median (50.3 mean, p95 122.5), replay 1.03 ms median, GPU 0.91 ms; 39
  draws, 113 skipped, 39 passes a frame.
- F3 counters at frame 1500, per frame: **219.4 draws with no render target, 885.1 record misses**, 0 TextureCompare,
  0 other proc misses, 0 ambiguous matches in the steady state (all run: 147634 / 1320185 / 321 / 1731 / 1022).
- The first baseline attempt, `20261211-054304-base`, hung at ~1.4 s of game time (after the first queue submit):
  no control reply for 160 s, the log's clock frozen until the quit. The same happened to the first final attempt
  (`20261211-055921-final`, ~1.0 s). Not reproduced in four other runs with the same or lighter guard modes; not
  sampled while hung. Reported, not chased (out of scope).

### F2: the guard by kind (both runs alike)

Game writes between calls (one line per kind and offset): `NVNtexture` only at `nvnTextureWriteTexels` (lr
`0x00b16fa4`; offsets +0x04, +0x08, +0x14, +0x18, +0x1c); `NVNtextureView` at `nvnTextureViewSetDefaults` (9
offsets); `NVNwindow` at `nvnWindowAcquireTexture` (11); `NVNsync` at `nvnSyncWait` (3). No texture hit at a view or
pool proc: the F2 gate holds.

Host writes (`hostwrite`), per kind and offset:

| kind | proc | offsets the host writes |
|---|---|---|
| NVNtexture | nvnTextureInitialize | +0x04, +0x08, +0x0c, +0x14..+0x16, +0x18..+0x1a, +0x1c, +0x20, **+0x28** (the `TexDesc` written at +0x04; its `pkg_layout` lands on +0x28) |
| NVNtextureView | SetDefaults / SetLevels / SetLayers / SetFormat / SetSwizzle / SetTarget / SetDepthStencilMode | +0x00..+0x10 (the whole 16-byte `view_t`) |
| NVNtexturePool | nvnTexturePoolInitialize | +0x00..+0x05, +0x0a, +0x10..+0x12 |
| NVNsamplerPool | nvnSamplerPoolInitialize | +0x00..+0x05, +0x11 |
| NVNmemoryPool | Initialize / MapVirtual / Finalize | +0x00..+0x30 (Initialize), +0x09..+0x0d and +0x20 (MapVirtual), +0x00..+0x04 (Finalize) |
| NVNbuffer | nvnBufferInitialize | +0x00..+0x28 |
| NVNcommandBuffer | Initialize and most recording procs | 117 offset lines at Initialize alone |
| NVNwindow, NVNsampler, NVNprogram, NVNqueue, NVNsync, NVNdevice | their Initialize (and AcquireTexture, SetShaders) | as logged |

### The object map, rewritten from the clean dumps (replaces docs/44 §4)

**Texture (0x80).** The one texture object the guard saw change (`0x64b5db70`, then `0x42549b70` in the final run,
at `nvnTextureWriteTexels`): +0x04..+0x23 hold the host's `TexDesc` (format 0x25 at +0x08, 4×1×1, 1 level), and
**+0x00..+0x03 and +0x24..+0x7f are zero**, before and after. Between two calls the game wrote **3 at +0x04** (the
`TexDesc` target field), nothing else. No real texture object showed the "driver fields" of docs/44 §4 (pool
pointers at +0x28/+0x30, u16 dimensions at +0x40, format at +0x46, target at +0x4a, a use counter at +0x7c): those came
from views and pools read as 0x80-byte textures under the old prefix class. The host's own writes at Initialize cover
+0x04..+0x28 (the descriptor and `pkg_layout`); the tag at +0x00 is not there (Initialize's whole-object write after
`tex32_put` clears it — docs/46 F6).

**View (16).** The host owns all 16 bytes through the Set* procs (`view_t`). Between calls the game writes the whole
view too: at `SetDefaults` the dumps show stack views (`0x400f…`) holding stale stack bytes (pointers such as
`0x708d61ffd8`), the game's own descriptors (`3f 01 00 01 01 …`, `0f 01 00 01 25 …`) zeroed by SetDefaults, and
`10 20 00 83 70 …` patterns — the views are game-built 16-byte records reused on its stack and heap.

**Pools.** Texture and sampler pools: the host writes +0x00..+0x05 (an 8-byte host pointer, `10 82 .. 83 70`) and
small fields at +0x0a/+0x10..+0x12/+0x11; no game write was seen between calls. Memory pools: the host writes the
whole `pool_t` (+0x00..+0x30) at Initialize; no game write was seen.

**Hypothesis (docs/46 §1):** not disproved. The clean dumps do not show texture-proc hits behaving as docs/44 §4
described; the §4 map was view and pool evidence. What the texture evidence does show is the game writing the
host's descriptor bytes (+0x04) and the host's descriptor reaching +0x28: F6's question.

### F3: the counters and the pass dump

Per frame at the end of the final run (frame 5100): **284.3 draws with no render target, 883.9 record misses**, 0
TextureCompare and other proc misses and ambiguous matches in the steady state (all run: 851636 / 4512632 / 325 /
4910 / 1821). The record misses are ~30 distinct objects (`record: texture 0x708f389344 never initialized …`, 30
red lines), every frame.

Title-screen pass dump (frame 468 baseline, 832 final; 51 passes each): **yes, passes write non-black texels.**
38 passes into a 48×48 B10G11R11 target (35 fully non-black, the others 25–61 %), 12 passes into a 2048×512 RGBA8
target (97 % non-black, max 255). The last pass, into the window's 1920×1080 image (ser4/ser6), samples one texture,
`ser323` (1920×1080 RGBA8), and comes out **entirely black (0 of 2 073 600 texels)**: no pass of the frame targets
`ser323`. The scene's own passes are the ~220–280 draws a frame skipped for "no render target". So the draws that
reach the GPU produce pictures; the main scene's draws never reach it, and the present/capture path shows what it
is given. The next fact is which objects the game's SetRenderTargets passes (the ~30 record misses a frame): docs/46
F8.

### Final (`20261211-060126-final2`, passes in `diag-final2/`)

- Black on every shot (sheet read: 7 black cells); OFF-ROUTE as the baseline.
- Guest 5–85 s: 4589 frames, frame 16.95 ms median (17.4 mean, p95 19.5), replay 0.51 ms median, GPU 0.78 ms; 35
  draws, 170 skipped, 34 passes a frame. The frame time halved against the baseline, but the machine load differed
  (MAC-LEAKS) and nothing changed here targets it; the F3 counters did not move. Not claimed.
- F4's host images over 600+ frames: the census holds **52 live images from 43.7 s to 85.3 s** (presents ~2400 to
  ~4850), "made new" flat at 76, parked-reused and released both +20 every 10 s: balanced, no growth.
- F12: `20261211-060346-smoke` (`python3 scripts/play.py smoke --exe <the .app's loader>`) completed, 2 shots,
  `report.md` and `sheet-1.png` (black, as every NSMBU picture here); a harness killed with SIGKILL mid-run ended its
  game within a second (the watchdog), and no watchdog was left behind.
- F18: NSMBU's 32-bit boot does not read `NXOS_HOST_CPUS` (only `boot.rs`, the 64-bit boot, does), so its log has no
  CPU line; the gate needs a 64-bit title (Sonic, the lead's acceptance run).
