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

(filled as the work lands)
