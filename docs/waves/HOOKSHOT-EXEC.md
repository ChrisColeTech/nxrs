# HOOKSHOT-EXEC — carrying out docs/38's plan (O1, M1, O10, O9 / M6)

Owner: the HOOKSHOT-AUDIT agent, now the wave agent. Lead: main session. Opened 2026-11-28.

- Worktree `D:\Projects\RecompLauncherEngine-HOOKSHOT-EXEC`, branch `HOOKSHOT-EXEC`, base `a518bc4`.
- Protocol `docs/31-DELEGATION-PROTOCOL.md` §4-§5.
- Titles: "The Legend of Zelda Ocarina of Time" (GPU 1) and "Mario Kart World" (GPU 0).
- Never two copies of one title at once. `Get-Process` is checked before each OoT run, since the owner may open OoT.
- Licence: Hookshot is GPL-3.0. Its designs are reimplemented here; none of its code is copied.

## Plan (written first)

Groups are taken in order. The lead gets a report after each group.

### 1. OOT-SETS (O1, M1)

0. **Baseline**: one `oot-saved-walk` run and one `oot-still` run.
   - Switches: `NXRS_HOST_PROF_STACK=1` on `vk replay`, with a PDB relink.
   - Read: the frames CSV (`replay_ms`, `prep_ms`, draws), the translate and pipelining lines.
   - Split `bind_sets` into its parts: key/resolve, cache and patch, descriptor writes, chunk binds, `gmem::bindings`.
1. **H-02**: a texture-view cache that outlives the submission.
   - Thread-local and direct-mapped, keyed by (texture ID, view type, storage).
   - Valid while the ID's `view_version` and a global image/view destroy generation are unchanged.
   - It sits in front of `Sub::memo_views` in `exec::tex_view`, and needs no lock on a hit.
   - Off switch: `NXGFX_VIEW_FAST=0`.
2. **H-03**: the present off the replay thread, on the **same** queue.
   - `submit_sub` hands the `PendingPresent` to a present thread.
   - That thread takes the queue lock only for `vkQueuePresentKHR`.
   - Presents keep their order; swapchain staleness is reported back as before.
   - Off switch: `NXGFX_PRESENT_THREAD=0`.
3. **H-01 step 2**: a changed-writes-only descriptor path, only if step 0's split puts the cost in writing and binding
   sets rather than in resolving. If the split says resolving, the resolve cost is cut instead, and the reason is
   written here.

### 2. MKW-HITCH (M1)

- Baseline: `mkw-still` and the race scenario.
- Per-frame counters: new render targets and the game's render size, beside the frames CSV.
- H-10's counter: the CPU-written ranges that change between submit and sync.
- Then the fix the numbers point to. Expected: a render-target pool by shape.

### 3. OOT-TAAU (O10)

- Full-resolution read-backs of the TAAU network's input and output, in one frame and in two consecutive frames.
- The 2x2 checker amplitude over the hair and grass in each.
- Then the fix at the stage that keeps the pattern.

### 4. OOT-MEM2 (O9, M6)

- **H-08**: a census of private memory by owner.
- **H-09**: the pipeline cache saved through a mapped file.
- **H-05**: if the census shows textures in private memory, evict CPU-uploaded textures that go unused.

### 5. SOFT-MARKS (H-07)

Only if groups 1-4 leave O1 or M1 short. It needs an OoT run and an MKW regression run.

### Disproof per item

docs/38 §4. In short: a change that moves nothing visible is taken out.

### Expected files

- `src/graphics/src/vk/exec.rs` (`tex_view`, `bind_sets` split counters)
- `src/graphics/src/vk/viewfast.rs` (new: the cache and its tests)
- `src/graphics/src/vk/present.rs`, `vk/queue.rs` (present thread)
- `src/graphics/src/vk/image.rs` (destroy generation, render-target counters, the pool, eviction)
- `src/graphics/src/vk/pcache.rs`, `vk/mem.rs` (H-10 counter)
- `docs/env_switches.tsv`, this document

## Log

### 1.0 Baseline (`build/play/20261128-183955-hx-base-walk`, base `a518bc4` code, OoT relinked with a PDB)

`oot-saved-walk`, GPU 1, `NXGFX_POOL_LOG=1`, host profile of `vk replay` with stacks over [170, 230] s (76,693
samples, 2,953 frames: 1 % of samples = 0.203 ms a frame). Completed, 5/5 on route; every sheet read (title, Load
list, black load, Link in his house standing, the three walks, the door): pictures right.

- report: [165, 233] **50.3 / 5 % low 31.3** (profiler on), peak 28,681 MB.
- frames CSV [170, 230]: 1,272 draws a frame, replay 9.28 ms, prep 6.15 (pool sync 5.77), GPU 8.36; replay thread
  busy 20.3-21.6 ms a frame (pipelining line).
- The window was resized three times during the walk (swap chains 940x476 at 205 s, 3516x2093 at 218 s, 940x476 at
  226 s): not this wave's doing; each remake shows in the present's profile share.

**The `bind_sets` split (H-01 step 1):** `bind_sets` is 17.97 % = **3.65 ms a frame** on the replay thread alone.
Inside it (shares of `bind_sets`):

| part | share | ms a frame |
|---|---|---|
| `tex_view` (views, mostly its misses: images' lock, `prepare_image`, lookups) | 36.6 % | 1.34 |
| contended locks (`lock_contended`; under `tex_view`, `materialize`, the pool images) | 27.8 % | 1.01 |
| `materialize` / `materialize_all` / `prepare_pool_images` (lazy images made at a bound use, the pool's waiting images) | 14.8 / 10.0 / 11.1 % | ~0.9 together |
| `QState::banks`, `resolve_cached`, `room_cached` (uniform and storage ranges) | 8.5 / 5.0 / 3.2 % | ~0.6 |
| descriptor writes in the driver (`nvoglv64`), `set_key`, `store_version` | 2.7 / 0.6 / 0.5 % | ~0.14 |

So the cost is in **resolving** what a set names (views, lazy images, the locks they take), not in writing and
binding sets. A changed-writes-only push (H-01 step 2) would remove ~0.15 ms: **not done** (docs/38's disproof
condition for H-01 holds). H-02 targets the largest part.

Present: `present_now` 5.96 % (1.21 ms a frame) on the replay thread, of it `vkQueuePresentKHR` 0.55 ms; the harness's
PNG writes at shots 0.3 ms; the swap chain remakes above.

The replay thread's largest single cost is not translation but the pool sync: `begin_submit_ex` 27.8 % = 5.66 ms a
frame (`watch::take` 1.15, the fence waits of `land_first` ~0.8, `prehash`/`page_hash` ~0.5, the rest the per-pool
pass), then waiting at lane joins (`par::run`) 2.08 ms.

### 1.1 Changes

- **H-03** (`8d62f6f`, `NXGFX_PRESENT_THREAD`, default on): `submit_sub` hands a frame's single present to a `vk present`
  thread, which calls `vkQueuePresentKHR` under the queue lock in hand-over order. The presented count and the
  "remake the swap chain" flag are atomics, so the present thread never takes the presenter's lock (which
  `present_image` holds across its acquire: a present waiting for that lock while the acquire waits for that present
  would deadlock). The swap chain is remade (and the window closed) only after every handed present was made
  (`drain_presents`). New `presents up to frame N` line: ms a frame inside `vkQueuePresentKHR` and on which thread.
- **H-02** (`72d5dfc`, `NXGFX_VIEW_FAST`, default on): `vk/viewfast.rs`. Each translating thread keeps (ID, view
  type, storage) -> view, used while the ID's `view_version` and the image's own generation hold. The generation
  moves under the images' lock wherever an image is made or inserted, taken over, released, re-backed
  (`replace_backing`), promoted, or found due for an upload (the five `needs_upload = true` sites), so a due image still
  reaches `prepare_image`. Only the plain success of `tex_view_uncached` is kept: never a stand-in, a twin view
  (copied once per submission) or a probe. The generation is read before the image is prepared, so a move during the
  lookup leaves an older stamp. New `kept views` line.
- **H-01 step 2: not done**: the split above puts the cost in resolving, not in set writes (0.15 ms).
- Frame columns `images_new`, `images_reused` (for MKW-HITCH) and the H-10 counter (`34b58bc`, a `pool syncs ... by
  the game's presents queued behind them` line).

### 1.2 Runs (all `oot-saved-walk` / `oot-saved`, GPU 1; other sessions' load sampled every 10 s, `scratchpad/load-*.txt`)

| run | build / switches | [window] FPS / 5 % low | draws a frame | replay / prep at 800-1,199 draws | present on the replay thread | other load |
|---|---|---|---|---|---|---|
| `183955-hx-base-walk` | base | 50.3 / 31.3 | 1,272 | 8.12 / 6.08 | 1.21 ms (`vkQueuePresentKHR` 0.55) | not sampled |
| `184902-hx-v1-walk` | H-02 + H-03 | 37.6 / 27.7 | 1,801 | 9.41 / 7.51 | 0.61 ms (present call 0.11 on the present thread) | not sampled |
| `185417-hx-v1b-walk` | H-02 + H-03 | 38.0 / 27.0 | 1,825 | 10.36 / 7.59 | 0.50 ms | kyty 1 core, clang 2-3 cores at 60-160 s |
| `185844-hx-diag-vf0-walk` (diagnostic) | `NXGFX_VIEW_FAST=0` | 39.9 / 27.0 | 1,314 | 9.74 / 8.67 | 0.65 ms | nxrs-build 2.5 cores at 200-220 s |
| `190312-hx-diag-pt0-walk` (diagnostic) | `NXGFX_PRESENT_THREAD=0` | 43.8 / 29.9 | 1,022 | 10.27 / 8.10 | 0.56 ms | rustc up to 8 cores at 160-225 s |
| **`190807-hx-v1-saved`** (`--faults`) | H-02 + H-03 | **59.0 / 54.0** [80, 155] | 694 | frame 16.95 ms, replay 6.79, prep 5.84, GPU 8.40 | 0.09 ms present call on the present thread | kyty 1 core |

All completed, 5/5 on route; every sheet read (title, Load list, load black, Link standing in his house, the walks, the
door): pictures right in all. `--faults`: 8 captures, all `no-target` (the known empty pixel shader), 0 white or black
flashes.

**Reading.** Every run after the baseline was slower at matched draw counts, **with either change switched off as
well** (the two diagnostic runs): prep (the pool sync, which neither change touches) rose from 6.1 to 7.5-8.7 ms in
all of them. So the walk's FPS moved with the machine (other sessions' compilers and emulator) and the walk's draws
(1,022-1,825 a frame), not with these changes. What each change did to the stage it targets:

- H-03: the replay thread's present went from 0.55 ms in `vkQueuePresentKHR` to none. That call now costs 0.09-0.12 ms
  on the present thread. The rest of `present_now` (1.21 -> 0.5-0.65 ms) is the swap chain remakes and screenshots.
- H-02: about 63-69 % of view lookups hit the kept table (2,200-3,150 found, 1,100-1,400 looked up again a frame).
  `tex_view` per draw: 0.97-1.00 us with it, 1.07-1.24 us without. A ~0.2-0.3 ms a frame cut, under this machine's
  noise.

The two diagnostic runs, each with one switch off, ran only to rule this wave's own changes out of the regression.
The protocol forbids switch-off "control" runs; the lead accepted these two as attribution and said not to repeat
them. Reported as a slip.

**Order after group 1 (lead, 2026-11-28):** MKW-HITCH, then SOFT-MARKS (H-07) with the pool sync's per-pool pass,
then OOT-TAAU, then OOT-MEM2.

Standing `oot-saved` is at target: 59.0 / 54.0 (OOT-FPS3's v3: 59.3 / 54.0). Walking is still bound by the pool sync
(5.7-8 ms) and the lane joins (2-4 ms), which group 1 does not touch: that is H-07's ground (`watch::take` ~1.2 ms of it),
and the joins are translation's.

### 2.0 MKW-HITCH baseline and diagnosis (group 1's build, `deec16d` merged; MKW relinked with a PDB; GPU 0)

| run | what | [250, 325] FPS / 5 % low | notes |
|---|---|---|---|
| `20261128-191923-hx-mkw-base` | baseline, `NXGFX_POOL_LOG=1` | 52.7 / 35.9 | 3/3 on route, sheets read (race, items, HUD right); load: kyty 1-4 cores, rustc/nxrs-build of other sessions from 260 s |
| `20261128-192633-hx-mkw-prof` | + host profile of `vk replay` [245, 330] | 54.1 / 38.0 | 3/3 on route |
| `20261128-193253-hx-mkw-lanes` | + host profile of the five `vk translate` lanes | | 3/3 on route |

**What a hitch is.** Frames CSV of the baseline over the window: 3,958 frames, mean 18.95 ms (1,861 draws, GPU 4.42,
replay 11.45, prep 3.30). 185 frames over 25 ms:

- 90 of them made new images (30-72 in a frame against 0.85 on average) and 93 uploaded textures (3-35 ms of
  `tex_upload_ms`, 1,438 ms in one frame). The new images are **streamed textures** uploaded from storage: `images_reused`
  stays ~0, and the uploads line names 1024x1024 ASTC textures. They are not render targets made by a dynamic
  resolution (docs/38 H-06's hypothesis: **disproved**).
- The rest are frames of 30-45 ms with an ordinary replay (8-10 ms). They are the frame step's late frames: 1,703 of
  1,800 frames counted late, debt paid back, the hold at 1 vsync. The game's interval toggles 1 <-> 2 (532 times in the
  window) are its step following the paid-back debt (MATCH_FRAME_STEP). Pacing stays at the frame step's hold (the
  forced interval), so the toggles do not show on screen.

**Where an upload hitch goes** (lane profile, `prepare_image_in` inside `tex_view` on a lane, under the images' lock):
`astc::dispatch` 54 %, of it the ASTC -> BC7 pack's `get` 41 %. That is a synchronous file read **holding the pack's one
lock**, which the cache writer thread also held for every append. The rest is guest reads (`guest_bytes`) 16 %, the
driver's allocations ~15 % and page hashes 7.5 %. The replay thread itself is idle 28 % of the window and the lanes
79 %: on average MKW is not bound by the replay thread. The 19 ms mean frame lies elsewhere: the game's threads or
their waits, to be read with `NXRS_WAIT_ACCT`.

### 2.1 Change: the ASTC pack read and written outside its lock (`23d8512`)

`tex/astc_cache.rs`: the pack's file is shared. A lookup takes the lock only for the index entry. The read is
positional (`seek_read`) without the lock. The writer reserves its offset under the lock, writes the blocks and the
index record without it, and makes the entry visible only after its blocks are written. New test
`readers_and_the_writer_share_the_pack`. New `ASTC pack up to frame N: levels read, ms reading` line.

### 2.2 Runs after the change (build `665abc5`, MKW relinked, GPU 0)

| run | course | [250, 325] FPS / 5 % low | draws a frame | frames over 25 ms | upload ms per new image | other sessions' load |
|---|---|---|---|---|---|---|
| `191923-hx-mkw-base` (before) | Mario Bros. Circuit | 52.7 / 35.9 | 1,861 | 185 (90 with new images) | **0.75** (3,383 images) | kyty 1-4, compilers from 260 s |
| `194823-hx-mkw-v2` (+ `NXRS_WAIT_ACCT=1`) | another course: the menus' A presses landed elsewhere | 56.9 / 50.2 | 1,482 | 70 | | light |
| `195501-hx-mkw-v2b` | Mario Bros. Circuit | 51.4 / 37.0 | 1,814 | 257 (157 with new images) | **0.40** (4,843 images) | rustc up to 6.5 cores, nxrs-build up to 7.7, kyty 2 |

All 3/3 on route; sheets read (race, items, HUD, scenery right). ASTC pack reads in `v2b`'s window: 1,790 levels in
259 ms, 0.14 ms a level.

**Reading.**
- The change moved its stage: the upload time per new streamed image fell from 0.75 to 0.40 ms on the same course.
- It did not remove the hitches. `v2b` streamed more new images (1.25 a frame against 0.85) and ran under the heaviest
  load of these runs. Upload frames are still ~60 % of the frames over 25 ms: a burst of 30-70 new textures in one
  frame still costs 12-28 ms.
- `v2` (another course, light load) is not comparable.
- The remaining classes in `v2`'s slow frames: two pipeline compiles (70-73 ms), two pool-sync spikes (50-57 ms of
  prep), and frames whose replay was 9-15 ms but which took 120-190 ms (the game's own waits).
- The H-10 counter: 167-177 of ~180 pool syncs per 600 frames ran with no present queued behind them, 3-14 with one,
  none with two. The replay rarely lags a whole frame, so a write-ahead read of guest memory has little room.

**The 19 ms mean frame** (`v2`'s wait accounting, main thread `0x1001`, 290-310 s, ms a second):

| wait | ms a second |
|---|---|
| its job threads (address `0x2edb49b84`, ended by `0x1063`/`0x1064`/`0x1065`) | 336-373 |
| `nvnSyncWait` on GPU fences | 297-327 (~5.5 ms a frame) |
| the virtual core | 42-47 |
| `mutex 0x1336085c8` (ended by `0x1004`) | 26-89 |

The replay thread itself is idle 28 % (profile) and GPU time is 4.3-6 ms a frame. So the main thread waits on the
latency of submission -> replay -> GPU -> fence, not on the replay thread's throughput.

**Next step for M1, not built.** The remaining upload hitches need the streamed textures' CPU work done before their
first draw. The game registers them seconds before. Their storage read, deswizzle and pack lookup could run on a worker
thread at registration and be checked against the storage's page hashes at first use, as `decode_unlocked` does. The
fence latency is a separate, larger item.

### 3. SOFT-MARKS (H-07): dropped, not safe in nxrs

Lifted-store marks see only the translated game's stores. Guest addresses are host addresses here, and ~200 sites in
`src/os`, `src/runtime` and `src/graphics` write guest memory directly: file reads into game buffers (streamed texture
data into GPU pools among them), services, codecs, cheats. The OS write watch catches those today. Marks would miss
them unless each one were marked by hand, as Hookshot's own host does (`hos_mark_written`). A missed one is stale data
on the GPU. nxrs already has the safe equivalent: sealed pools and chunk tracking (`vk/seal.rs`) catch the first write,
guest or host, by a page fault. Dropped by the lead; docs/38 H-07 is marked so.

### 4. WB-CHUNKS: write-back pools under chunk tracking, and the per-pool pass split (plan, written first)

What the OoT walk's pools line says (`185417-hx-v1b-walk`): write-watch scan 3.1-3.5 ms a frame and per-pool pass
3.0-3.2 ms. What the scans still walk: 665 tracked pools' open chunks (269 MB) and **69 write-back pools (503 MB)**,
about 2 scans a frame. A landing unseals its pool whole (`mem.rs` `apply_writebacks`: `seal::remove`, `tracked =
false`), and `seal_eligible` refuses a pool with a landing in the last `quiet` frames. So a pool the GPU writes ~1.5 MB
of a frame is walked whole, every scan.

1. **The change** (`NXGFX_WB_CHUNKS`, default on).
   - A landing into a tracked pool opens only the chunks it writes (`seal::host_write` over its range, before its
     bytes land) instead of unsealing the pool. The pool stays tracked; the landing's own stores are reset from the write
     watch as now, so they are no CPU write. Its chunks close again when quiet (`close_quiet`).
   - With chunk tracking, `seal_eligible` lets a pool with landings be armed.
   - **Lazy write-back's held pages:** they are kept out of every chunk this mechanism protects or opens.
     - A pool holding pages held on the device is not armed while it holds any.
     - A held page's protection stays lazy's: arming never protects a range lazy holds, and opening a chunk never
       unprotects one.
   - Expected files: `vk/mem.rs` (`apply_writebacks`, `seal_eligible`, `seal_some`), `vk/seal.rs` (chunk opening that
     skips held pages if needed), `vk/lazy.rs` (a query), tests in `mem.rs` / `seal.rs`, `docs/env_switches.tsv`.
2. **Tests:**
   - a landing opens only its chunks;
   - a host write into a write-back pool is caught by the fault;
   - lazy write-back's held pages stay protected.
3. **Per-pool pass split** (diagnosis): its parts timed in the pools line (`land_first`'s fence waits, `prehash`, the
   staged uploads, the `Vec` growth, the per-pool loop), then cut the largest if it is ours to cut.
4. **Verify:**
   - `--faults` runs of `oot-saved` and `oot-saved-walk` (GPU 1), against group 1's baseline pools line (scanned
     bytes, scan ms, per-pool ms) and FPS;
   - an MKW regression (`mkw`, GPU 0).

Disproof: the scanned bytes and scan ms don't fall, or a fault capture or a sheet shows stale or white data.

### 4.1 What was built (`5024e51`, `ba85301`, `0984dbe`)

**Landings** (`mem.rs` `apply_writebacks`):
- A landing into a tracked pool calls `seal::open_for_landing(a, n)`. That opens (read-write) only the chunks of the
  landing's range that are closed and wakes the pool; the pool stays tracked.
- A chunk the GPU lands into keeps its open frame refreshed, so it is not closed and reopened at every landing. The
  first version (`5024e51`) counted landed chunks as quiet: about 160 protection changes each way a frame in OoT's
  walk. `0984dbe` fixed it.
- Pools with landings are armed under chunk tracking (`seal_eligible_with`).

**Lazy write-back's held pages:**
- A page held on the device is made only during a landing, whose chunks are open. So **held pages live only in open
  chunks**, and every protection change here leaves open chunks alone:
  - `close_quiet` never closes a chunk that holds a held or returning page;
  - `host_write` and `open_for_landing` do not reprotect a chunk that is already open;
  - `remove` (unsealing a pool whole, at its release or replacement) opens everything but the held pages, which
    `lazy::touch` then brings back;
  - the seal's fault handler leaves a fault in an open chunk alone: it retries when the page is writable (a race with
    the opening) and otherwise leaves the fault to lazy's handler.
- Lock order: `seal::close_quiet` asks `lazy::holds_any` under the seal registry's lock. `lazy::bring_back` therefore no
  longer asks `seal::holds` under its own lock.

**Diagnostics.** The pools line adds:
- the per-pool pass split: prehash, taking CPU writes, binding and uploading, pools worked on;
- `write-watch scan bytes` (every `watch::take`);
- `opened for landings` in the chunk-tracking part.

**Switch:** `NXGFX_WB_CHUNKS` (default on with chunk tracking; `0`: landings unseal whole, as before).

### 4.2 Runs (GPU 1 for OoT, GPU 0 for MKW; other sessions' load sampled)

OoT, against group 1's runs (same scenarios, same diagnostics):

| run | pools not sealed | scan ms a frame | per-pool pass ms | prep (pool sync) ms | FPS / 5 % low | load |
|---|---|---|---|---|---|---|
| `183955-hx-base-walk` (group 1 baseline) | 665 tracked (269 MB) + **69 write-back pools (503 MB) scanned whole** | 2.07-2.32 | 1.87-2.28 | walk 6.08 at 800-1,199 draws | 50.3 / 31.3 | not sampled |
| `190807-hx-v1-saved` (group 1, standing) | the same | 1.77-2.15 | 2.02-2.29 | **5.84 (5.69)** | 59.0 / 54.0 | kyty 1 core |
| `201802-hx-wbc-walk` (`5024e51`, churn) | 732 tracked (771 MB), none whole | 1.38-1.82 | 1.94-2.53 | | 44.4 / 30.0 | kyty 2 |
| `203129-hx-wbc2-walk` (`0984dbe`) | 732 tracked, none whole | **1.41-1.75** | 1.94-2.44 | 6.70 at 800-1,199 draws | 48.1 / 36.4 | rustc 13 cores at 160-180 s, kyty 2 |
| **`203527-hx-wbc2-saved`** (standing) | the same | **1.35-1.59** | 1.83-2.08 | **4.85 (4.72)** | 57.9 / 49.3 | kyty 3-4 cores in the window |

- All runs `--faults`, 5/5 on route, every sheet read (house, walks, the door): pictures right.
- 8 captures each, all `no-target` (the known empty pixel shader); no white or black flash.
- The census: after the change no pool is left out as "write-backs"; the 503 MB are tracked by chunks.
- Landing chunks after `0984dbe`: 0.0 opened a frame (they stay open), 2.7-3.9 chunks opened and closed a frame.

**Reading.**
- On the standing scene (matched: 694-695 draws, the same camera) the pool sync fell **5.69 -> 4.72 ms** and prep
  **5.84 -> 4.85 ms a frame**: the write-watch scan -0.5 ms, the pass -0.15 ms.
- FPS did not move with it: 57.9 / 49.3 against 59.0 / 54.0, with the emulator of another session at 3-4 cores
  through the window. The replay thread's busy time was 12.3-16.6 ms a frame in both, and its idle time rose.
- The walk runs differ in draws (`wbc2-walk` stayed at 400-1,199 draws) and ran under heavy load: not a comparison.

**Per-pool pass split** (`wbc2-saved`, a frame), out of ~2.0 ms over ~694 pools:

| part | ms |
|---|---|
| binding and uploading (`bind_written`, the upload skip's compares and staged copies, hot copies) | 1.1 |
| prehash | 0.37-0.49 |
| taking CPU writes | 0.11-0.13 |
| the rest of the loop (~694 pools) | ~0.4 |

The next cut there is binding and uploading. It is not done in this group.

### 4.3 MKW regression (`20261128-204219-hx-mkw-wbc`, `mkw --faults`, GPU 0, `0984dbe`)

Mario Bros. Circuit, the baseline's course (1,841 draws a frame against 1,861); 3/3 on route; sheets read: opening,
title, grid, race, items, lap 2.

| | `191923-hx-mkw-base` (group 2 baseline) | `204219-hx-mkw-wbc` |
|---|---|---|
| [250, 325] FPS / 5 % low | 52.7 / 35.9 | **58.5 / 51.3** |
| frame ms / prep / pool sync | 18.95 / 3.30 / 3.14 | 17.12 / **2.67 / 2.57** |
| write-watch scan / per-pool pass, ms a frame | 1.19-1.45 / 1.15-1.42 | **0.84-1.04 / 0.86-1.38** |
| pools not sealed | 328 tracked (102 MB) + **243 write-back pools (56 MB) whole** + 9 with lazy pages | 510 tracked (399 MB), none whole |
| other sessions' load | kyty 1-4, compilers from 260 s | kyty 1.7 to 290 s, one rustc at 321 s |

`--faults` caught 10 captures:
- 4 `flash-white`: at 22.4 s, the opening's sky pan (bright clouds), and at 109.6 s, a sunlit roof in the course
  fly-over. The detector's own follow-up line says the white area stays at the next present ("1-9 % of the white area
  is gone again (it stays)"). That is picture content, not a one-frame flash; the captures were read.
- 1 `red`: a submission used its 256 timestamp queries, at 12.5 s, during boot.
- 1 `stand-in`: texture ID 0, nothing registered, at boot.
- 4 `at` lines: the follow-ups of the flash captures.

The FPS gain is larger than the pool sync's ~0.6 ms alone explains. Part of it is load and part the run, so it is
indicative only.

### 4.4 The lead's flag: OoT standing 57.9 / 49.3 after WB-CHUNKS against 59.0 / 54.0 before

The pools lines over the standing window [80, 160] s of the two runs:

- **Faults:** wakes by a store are 0.01-0.04 a frame in both runs, and by a host write 0.00 in both.
- **Chunks:** with WB-CHUNKS, 1.6-1.8 chunks are opened and closed a frame and none for landings. The ~2,950 chunks
  (146 MB) the GPU lands into stay open, scanned ~250 MB a frame where the whole 503 MB of write-back pools were before.
- **Completion thread's pool lock:** 0.5-1.8 ms a frame against 0.9-5.4 before.
- **Frames:** frames with prep over 8 ms fell from 810 to 342.

The extra long frames (over 20 ms: 103 -> 195) are frames of **15.7 ms GPU time** on average (8.4 before), with
replay 8.2 and prep 7.9 in them, both lower than before. Nothing WB-CHUNKS does is GPU work: it changes page
protection and which pages are scanned, not what is uploaded or drawn.

Another session's emulator (`kyty_emulator`) ran at 3-4 CPU cores through that window. `nvidia-smi` lists it on GPU 0,
not OoT's GPU 1, so it does not explain GPU time directly. What lengthened those frames' GPU time is not settled.
The next OoT runs (OOT-TAAU) are read for it. If it repeats under a quiet machine, it becomes a row.

### 5. MKW decode-ahead (`texahead`, `NXGFX_TEX_AHEAD`)

**Built.**
- At an ASTC texture's lazy registration (`image` `reg_tex`), its upload's CPU part is queued to two worker threads
  (`vk/texahead.rs`, `image::ahead_decode`): the storage's page hashes first, then the storage read and laid out,
  then each level's ASTC -> BC7 pack lookup.
- At the texture's first use, `Gpu::take_ahead` (in `tex_view_uncached`, under the images' lock, before
  `prepare_image`) hands the result to the upload only when the image is the shape decoded (memory, description,
  layers, levels, BC7 choice) and its storage still hashes as before the read. Otherwise the upload reads the storage
  as before.
- Bounded: 256 queued at most and 256 MB of results kept (the oldest go). A line `textures decoded ahead` rides on the
  uploads line.
- Test: `decode_in_tests::a_texture_decoded_ahead_fits_its_image_only_while_unchanged`.

**Run** `20261128-205717-hx-mkw-ahead` (`mkw --faults`, GPU 0, Mario Bros. Circuit, 3/3 on route, sheets read):

| | `191923` base | `195501` v2b | `204219` wbc | **`205717` ahead** |
|---|---|---|---|---|
| FPS / 5 % low | 52.7 / 35.9 | 51.4 / 37.0 | 58.5 / 51.3 | **58.8 / 53.0** |
| frames over 25 ms | 185 / 3,958 | 257 / 3,859 | 134 / 4,380 | **117 / 4,412** |
| upload ms per new image | 0.75 | 0.40 | 0.25 | **0.20** |

- Over the run: 10,756 registrations queued, 1,689 taken by a first use, **0 refused** (no stale result reached an
  upload), 8,942 dropped (queue full at the loads, or aged out unused). The workers spent 21-214 ms per 600 frames.
- Faults: the same four `flash-white` captures as the WB-CHUNKS run. They are the opening's clouds and the menu's
  item-box burst, content that stays at the next present. Plus the boot red line and stand-in.
- Load: kyty_emulator 1.6-2 cores; one rustc at 301 s.

**Reading.** The stage moved (upload per new image 0.25 -> 0.20 ms) and no refusal or picture fault came with it.
Upload-led hitches remain in about 40 % of the frames over 25 ms. Most registrations are dropped: the queue fills at
loads with textures never drawn. Prioritising registrations made during the race is the next lever if M1 needs it.

### 6. OOT-TAAU (O10): where the one-pixel checker comes from (diagnosis)

**Run** `20261128-210724-hx-taau-dump`: `oot-saved`, GPU 1, with these switches:
- `NXGFX_DUMP_AT_S=150,150`: pass dumps of two consecutive frames, 6644 and 6645, with Link standing in his house;
- `NXGFX_DUMP_RAW=1`: raw texels.

The dumps took ~13 s, so the harness stopped the run as hung at 176 s. This run is diagnostic only; its FPS is not used.
The 3 GB of dumps went to the title's build folder (`captures/`, the default `NXGFX_DUMP_DIR`). They were moved out to
the scratchpad (`taau1/`), and the build folder is as it was.

**Measured** (scratch `checker_raw.py`): on every 2560x1440 target of the two frames, paired from the end of each frame,
the 2x2 checker term `(a - b - c + d) / 4` of luminance, relative to the local mean, over:
- Link's hair (0.475-0.52, 0.49-0.56 of the frame);
- the lit grass (0.31-0.44, 0.67-0.77);
- a lamp (0.60-0.66, 0.10-0.20).

For each target, also the correlation of the checker term between the two frames:
- static pattern: +1;
- flipping: -1.

| stage (frame 6644's pass) | hair | lit grass | frame-to-frame correlation (hair / grass) |
|---|---|---|---|
| lighting passes 99-113 | 0.040-0.044 | 0.016 -> **0.085** at 105 | +0.82 / +0.97 |
| 141 (the scene composite, `ser236439`, before the chain below) | 0.045 | 0.046 | +0.80 / +0.96 |
| **142** (after the four compute dispatches below, written to `ser6128`) | **0.111** | **0.103** | +0.81 / +0.95 |
| 145 (the final RGBA8 picture) | 0.084 | 0.061 | +0.83 / +0.95 |

**What sits between 141 and 142.** Four compute dispatches, the game's **NDSR** chain:
- `f8965bffbdf51d78` and `d17eefaff4f0bc23` (`agl_ndsr_vr.pck`), then `6ff8c24d9f590be2`, then `8df148d58b7cbe8e`
  (`agl_ndsr_vr_light.pck`). The manifest names them.
- They read the scene (`ser236439`) and a 640x360 reduction of it. They write an RGBA8 map, a 2560x1440 intermediate,
  and the scene target `ser6128`.
- Their SPIR-V needs subgroup capabilities. This is the tensor-core network that our translator expands per lane with
  shuffles (`InstEmitAmpereTensor`). Our own Orin comparison lists `HMMA.16816.F16` as approximate and the F32
  accumulator as different (`src/graphics/tests/ampere_orin.rs`).

**Reading.**
- The checker is already in the scene before the network: it is the content of hair and grass at the pixel pitch.
- The NDSR chain makes it **2.2-2.5 times stronger**.
- It is **static from frame to frame**, before the network and after (correlation +0.8 to +0.97). No previous-frame
  texture is among the chain's inputs, so this network is spatial, not temporal.
- On the console the scene is jittered from frame to frame (Hookshot notes the tree-shadow pass's lit/shadowed flips
  "the console's TAAU averages away", docs/38 H-04). A static checker in our lighting passes says either:
  - no per-frame jitter reaches our scene (the camera constants printed in the dump log agree to three decimals
    between the frames, too coarse to show a sub-pixel jitter); or
  - the console's own picture has it too.
- Not settled here:
  - whether the network's amplification is the console's design (a sharpening super-resolution at 1x) or our
    per-lane HMMA's numbers;
  - whether the console jitters this scene.

**Next steps (not built).**
1. Read the projection constants exactly (`NXGFX_DUMP_RAW` keeps a constant bank once per address: dump two frames
   with fresh addresses, or compare the bytes of the camera's bank across frames) to settle the jitter.
2. Run the GPU-side Orin comparison of `HMMA.16816.F16` (the opt-in `ampere_orin` test against the recorded rows) on
   the NDSR programs' exact forms.
3. If both are right, O10 is the title's look and closes as such.

No source change was made for O10.

**Step 1, the jitter (lead, 2026-11-28): present or lost? Not lost: the game does not jitter.**
- The camera's constant bank of each frame was kept by the dump (`NXGFX_DUMP_RAW` keeps each address once; the game's
  ring gave the two frames different addresses: `cbuf-25ebce500-3500.bin` and `cbuf-25ebcb000-3500.bin`). They were
  compared byte for byte (scratch `cbdiff.py`).
- **The projection matrix** at +0x1c0 is `[1.206285 0 0 0; 0 2.144507 0 0; 0 0 -1.000008 -0.200001; 0 0 -1 0]` in
  both frames. P[0][2] and P[1][2], where a sub-pixel jitter goes, are exactly 0.
- **Bit-identical across the frames:** everything from +0x000 to +0x13f (the view-projection the draws use) and
  +0x150 to +0x22f (view, projection, inverse view).
- **What differs (103 of 3,392 floats):**
  - +0x140-0x14c: time counters (+1/600, +1/3600, +1/120 a frame);
  - a few far-plane-sized derived values at +0x230-0x27c (changes of 1e-5 relative), not the projection;
  - scratch data past +0x31b0.
- **Hookshot agrees** (code read, not copied): `nx2/oot_jitter.py` says "the game's cameras do not move so". Hookshot
  injects a Halton jitter into P[0][2] / P[1][2] at the game's projection loads (main+0x6bc520) only when its own
  DLSS / FSR runs (`host/rx_backend.c` `hos_dlss_jitter_clip`); "It is none (the game as shipped) unless DLSS or an
  FSR runs".
- So no frame counter, coalesced bank or dropped projection offset of ours removes a jitter. The shipped game does not
  jitter this scene, and the NDSR chain here takes no previous frame (§6 above): it is a spatial pass.
- The static one-pixel checker is the scene's content, made stronger by the game's spatial NDSR.

**Step 2 parked as an O10 note.** Whether NDSR's 2.2-2.5x amplification is the console's or our per-lane HMMA
(approximate for F16, the F32 accumulator different: `ampere_orin.rs`) needs the GPU-side Orin comparison on the
NDSR programs' exact forms. No fix is indicated until that comparison shows a difference.

**The GPU-time question** (the lead's flag, §4.4). This run's standing window [80, 148] s, before the dumps:
- mean frame 18.17 ms, GPU 7.93 ms; the frames over 20 ms average **GPU 8.0 ms**;
- the 15.7 ms GPU frames of `203527-hx-wbc2-saved` did not come back. Those frames' cost here was replay 10.3 and
  prep 9.9 ms, with another session's rustc at up to 4 cores from 120 s.

So the GPU spikes were that run's, not WB-CHUNKS'. The pool-log and other diagnostics in this run make its CPU
numbers not comparable either; a quiet-machine standing run is the lead's own check.

### 7. OOT-MEM2 (O9): census (H-08), mapped pipeline-cache save (H-09), eviction (H-05) not taken

**Built** (`496f1b1`, `c2576f3`, `8ddd802`):

- `vk/census.rs` (new), `NXGFX_MEM_CENSUS=<s>` (diagnostic, off by default). It runs on its own thread. Every
  committed region (`VirtualQuery`) gets an owner:
  - the guest regions (nested ones counted once);
  - this layer's host-visible Vulkan blocks (`note_block` / `drop_block` in `Gpu::buffer` / `free_buffer`);
  - the process heap and the other heaps (`HeapWalk`: segments and large blocks);
  - thread stacks (guard pages);
  - writable image / copy-on-write data;
  - "other private", with the largest allocations and a size histogram.

  The line reconciles the regions found with `PrivateUsage`. A one-time probe allocates and frees 256 MB of
  device-local, not host-visible memory and reads both around it.
- `pcache.rs` `write_mapped`. The driver writes `vkGetPipelineCacheData` into a mapped view of the pre-sized
  temporary file. The file is cut to the written length, flushed and atomically renamed. A cache that grew between
  the calls is tried again. `NXGFX_PCACHE_MAPPED=0` saves through the heap buffer as before; the buffer path is also
  the fallback if the mapped save fails.
- `runtime` kernel: `try_get` already existed and is used as is.

**Tests:**

- `census::tests::each_owner_is_found_and_the_census_adds_up`: a guest range, a noted block, a 36 MB heap block and
  a plain VirtualAlloc are each found where they are. The regions are the charge within 5 %.
- `census::tests::nested_guest_regions_count_each_byte_once`.
- `pcache::tests::the_mapped_save_writes_the_cache_and_follows_its_growth`: the cache grows after the first size
  query and the write is short; also an empty cache.

**Runs** (GPU 1, census on; machine shared, so FPS is not read from these):

| run | what | result |
|---|---|---|
| `20261128-213348-hx-mem2-oot` (`c2576f3`) | full `oot` route, census every 30 s | completed 907 s, route 6/6. Peak 29,378 MB at 57.9 s; plateau 26.6 GB from 80 s; end 27,490 MB |
| `20261128-215200-hx-mem2-saved` (`8ddd802`) | `oot-saved`, census every 20 s, probe, histogram | completed 70/70, peak 28,684 MB |

The `oot` run's title went straight into Link's house: its `02-story` shot at 104 s is the house, not the opening
the reference shows. The game's save copy seems to have held a file, so A at the title continued it. The six house
checks are on route. As a result, the scene burst ("a shader indexing the texture pool made 4,410 waiting ones")
came at 49 s, not at ~200 s as in `of-final2` and `oot-regr`. That run's memory timeline is the house's from 50 s,
not the fresh route's.

**The census (house plateau, `hx-mem2-oot` at 141 s; MB):**

- private regions 26,926 of 26,985 charged: 58 MB is charged with no region;
- guest: heap 2,831, alias 2,675, modules + stack 120;
- this layer's host-visible blocks: 1,024;
- process heap (Rust and C): 1,762;
- thread stacks: 9; writable image data: 34;
- **other private: 18,467**.

The probe and histogram (`hx-mem2-saved`) show what "other" is:

- **Device-local memory is charged to our private bytes on this driver.** 256 MB of a device-local, non-host-visible
  type raised private bytes by 271 MB and private regions by 258 MB, so it appears as committed private regions.
- Freeing it gave back only 34 MB right away (measured at 24 s, during loading, so this is noisy). The driver
  appears to keep freed device memory charged.
- "Other" by size: 387 allocations of 32-64 MB = 12,858 MB; 113 of 8-16 MB = 1,137; 376 of 4-8 MB = 1,504; three of
  ~1 GB = 3,058; one of 261 MB; others small.
- The Vulkan allocator's blocks total 11,757 MB, 10,797 MB of them device-local. Those, plus the pools' device-local
  granules, are the 32-64 MB class.
- The three ~1 GB allocations and the 4-16 MB classes (~5.7 GB) have no owner yet. They are not ours by any path the
  census knows, so they are probably the driver's own.

So textures (4.9-5.3 GB device-local) are in the private bytes, and so are all device-local render targets, pools
and scratch. Hookshot's note ("every VRAM block is charged to the process's commit") holds here too.

**H-09 verified.** The full route made five saves through the mapped file: 4.5, 28.1, 61.7, 837.8 and 906.2 s, each
382 MB in 537-559 ms.

- At 837.8 s private went 26,733 -> 26,738 MB, and at 906.2 s 27,489 -> 27,490 MB. Neither save shows a spike.
- OOT-MEM saw the buffer save spike at ~680 s.
- The 28.1 s and 61.7 s saves fall inside the load's own growth.

**H-05 not taken: not safe in nxrs.** The census supports it (textures are in our private bytes), but OoT's shaders
index the texture pool itself.

- The log says "a shader indexing the texture pool made 4,410 waiting ones" (`image.rs` `materialize_all`). Every
  registered texture can be read by any frame, so the CPU side cannot know that a texture went unused for N frames.
- Evicting one leaves its pool slot naming a stand-in that the next pool-indexed read samples. That is OOT-MEM's
  retire attempt (`NXGFX_RETIRE_OVERLAP`, reverted), whose scene went black.
- Hookshot can evict because its replay sees each texture's use. Doing it here needs GPU-side use feedback
  (instrumented sampling or residency queries): its own design item, not this group.

**Where O9's peak is now.** The peak is the scene burst, not a save: 29.4 GB at 57.9 s against a 26.6 GB plateau.
All of the house's ~6,200 textures are made in one frame (`NXGFX_LAZY_ALL_FRAME=0`), while their uploads' staging
and the driver's charge for new device memory are both live, followed by a 9.6 s stall.

Candidates for the next memory row, not done here:

- a frame budget for that burst. The switch exists, but a cap measured slower on Jamboree's opening;
- the three ~1 GB driver allocations;
- the driver's charge for freed device memory.

**Census cost:** 311-478 ms per line, of which 119-228 ms is the heap walk under each heap's lock. It is a
diagnostic and stays off by default. In `hx-mem2-saved` the dips in frames per second line up roughly with the
census times, and that run went at 30 per second while the machine idled at 48 % CPU without a game.

**O10 step 1** (jitter): see §6. The game does not jitter; step 2 is parked.
