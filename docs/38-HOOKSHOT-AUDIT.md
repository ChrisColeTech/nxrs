# 36 - Hookshot audit (wave HOOKSHOT-AUDIT, 2026-11-28)

**Status: findings, not decisions.** Written by the audit agent (`31-DELEGATION-PROTOCOL.md` §1). Code, tests,
the issue list and git history were not changed. Nothing here closes or changes an issue row: it names the rows each
finding is aimed at. Hookshot is evidence, not truth.

- nxrs as read: `D:\Projects\RecompLauncherEngine`, branch `gameplay-harness`, HEAD `0611497`.
- Hookshot as read: `D:\Projects\Hookshot`, cloned 2026-11-28 from `https://github.com/ItsNotRexed/Hookshot`,
  HEAD `38b90dfe70abcd9e9a9c09d17b70808c16f0153d` (2026-11-22).
- Nothing was built or run, in either tree. Every Hookshot number below is Hookshot's own, from its documents and code
  comments, on its testers' hardware (mostly a Ryzen 7 5700X3D + RX 9070 XT in `docs/cpu-profile.md`). Our machine
  (Core Ultra 9 285K, two RTX 5090) is faster per core. Ratios between the two projects carry that caveat.

Labels used throughout:
- **verified**: read in the code at the cited line, in both trees where both are cited;
- **doc**: stated in a document or a code comment, with no run of mine behind it;
- **inferred**: my reasoning from the above.

## 1. What Hookshot is

**Scope (verified, `readme.md:13-14,34-36`).** A static recompilation of *The Legend of Zelda: Ocarina of Time* for
Nintendo Switch 2 (program `0400486024DEC000`, update v131072, main build id `e0f3ccfa...`: `docs/design.md:181-190`).
It runs on Windows and Linux. It covers one title only. Its main build id is the one OoT build it supports (`readme.md:293`).

**Lineage (doc, `docs/design.md:5-6,13,37,43-52`).** Hookshot is a fork of **mkw-recomp** (Mario Kart World), taken at
`7336f0a` and synced from it since. Its CPU lifter is a64-kit, built on suyu's translator. Its shaders go through
Eden's SM86 recompiler. The same author lists sibling ports in the credits: BlueShell (MKW) and Skybound (TotK)
(`readme.md:1280`). So Hookshot's renderer is mkw-recomp's renderer plus OoT-specific work.

**Architecture (verified, `readme.md:1234-1241`; `docs/design.md:54-86`):**

| Hookshot | What it does | nxrs layer |
|---|---|---|
| `nx2/lift.py`, `nx2/insn.py`, `nx2/rtgen.py` (Python, a64-kit) | AArch64 to C, one C function per guest function, 64-bit guest window, lifted stores mark their page (§2 H-07) | `src/translator` (`xlate/lifter.rs`, `runtime/cpu.h`) |
| `nx2/build.py` | clang -O1, the hot functions -O2 with a play profile, PGO pieces | `src/cli` build, llvm-mingw |
| `host/` (C) | Horizon: threads, virtual cores, SVCs, memory, fs, hid, audio; `host/nvn_native.c` records NVN2 calls into an op stream | `src/runtime`, `src/os`, `src/graphics/src/nvn` |
| `gpu/vk/` (C++, `hookshot_vk.dll`) | replays the op stream on Vulkan 1.3: pool mirrors, captures, textures, descriptors, pipelines, present, DLSS/FSR/XeSS, frame generation, menu | `src/graphics/src/vk` |
| `gpu/vk/eden` | SM86 to IR to SPIR-V (Eden / Eglantine); HMMA to cooperative matrix | `src/shaders` + `dmsh_xlate` (nxnative / Ryujinx) |

**Licence (verified, `LICENSE`; `readme.md:1308-1314`; `docs/design.md:174`).** GPL-3.0-or-later. It includes Eden
and suyu code (GPL). Third-party parts keep their own licences. For us that means: **reimplement designs, never paste
code** (owner rule, `feedback-license-ideas-not-code`). `docs/33-REFERENCE-DELTA-ROADMAP.md` treats mkw-recomp as
MIT. Hookshot, its GPL fork, is not MIT: nothing from it may be marked PORT. Every finding below is REIMPLEMENT or
TEST/REFERENCE.

**Program keys differ (verified).** Hookshot names a program by `hash_bytes` over its control block and code
(`gpu/vk/vk_shader.cpp:161-163`). nxrs uses its own shader keys. Hookshot's OoT program keys (for example the gameplay
TAAU `fd029a317a9a4b94` and the tree-shadow pass `3427a1dbefd5e02c`) appear nowhere in our tree, docs or run logs
(searched `src`, `docs`, `scripts`). To use them, a wave first finds the same program by its shape: its stage, its
HMMA use and its targets.

## 2. Findings, ranked by expected effect on the open rows

The ranking weighs the expected effect on O1 first (the owner's goal, open), then M1, O10, O9 and M8.

### H-01 (gap, enhancement): the per-draw descriptor path costs several times Hookshot's

- **Hookshot (verified + doc):**
  - Each draw builds its plain `VkWriteDescriptorSet`s (`build_descriptors`, `gpu/vk/vk_draw.cpp:4868`).
  - It pushes them with `VK_KHR_push_descriptor`. When the layout and command buffer are the same as the last push,
    it pushes **only the writes whose words changed** (`bind_descriptors`, `vk_draw.cpp:5477-5530`). There is no set
    key, no set cache, no patch and no descriptor-buffer chunk.
  - Measured cost (`docs/cpu-profile.md`, inclusive shares turned into ms a frame):
    - Hyrule Field, 2,932 draws a frame at 51 fps: `build_descriptors` ~2.5 ms + `bind_descriptors` 0.33 ms
      (`:231,242`), about **1 us a draw**. The whole `mkwvk::draw` is ~6 ms (`:234`), ~2 us a draw. The whole replay
      runs single-threaded at 15.4 ms (`:151-152`), on a Ryzen 5700X3D.
    - Kokiri Forest, 866 draws: ~1.3 ms of descriptor work (`:580,594`).
- **nxrs (verified):**
  - `bind_sets` (`src/graphics/src/vk/exec.rs:6876-6990`) works per stage: it computes a `set_key` (which resolves
    the bindings), looks the key up in the set cache, falls back to `patch_set` (`exec.rs:5532`), then falls back to
    `stage_set` (`exec.rs:4890`). It writes `vkGetDescriptorEXT` descriptors into a descriptor-buffer chunk and
    rebinds the buffers at each chunk change.
  - Measured on the replay thread alone (its own segments; the lanes do the rest):
    - OOT-FPS2 (`docs/waves/OOT-FPS2.md:56-64`), 1,478 draws: `bind_sets` **5.35 ms** a frame (`stage_set` 4.43, of
      it `tex_view` 1.48 and `gmem::bindings` 1.25; `patch_set` 2.21).
    - OOT-FPS3, under load (`docs/waves/OOT-FPS3.md:61-63`): `bind_sets` 4.55 ms.
- **Rows:** O1 (the 2,100-draw translation-bound stretch at 42-45 FPS; walking 53.4), M1.
- **Expected effect, confidence:**
  - Inferred: if our per-draw set cost came near Hookshot's (~1 us a draw, single-threaded), the 2,100-draw stretch
    would lose several ms of translation on the replay thread and its lanes. That is the size of gap between 21-24 ms
    busy and the 16.9 ms needed.
  - Confidence **low-medium**. The profiles are not like for like: another CPU, a sampler on, our profile partly under
    load, per-stage versus per-draw sets. Part of our cost is resolving bindings under `g.mem`
    (`gmem::bindings` walks, `mem::room`), which push descriptors alone would not remove.
- **Cost:** large. Push descriptors next to the descriptor-buffer pool set need `bufferlessPushDescriptors`
  (descriptor-buffer push) or a classic layout for the per-draw set. `docs/waves/REF-ARCH.md:168-171` already names
  push descriptors as an option. Hookshot adds a measurement of that design in a shipping OoT port.
- **How a wave verifies it:**
  1. No behaviour change first: split `bind_sets` by its parts on `oot-still` and `oot-saved-walk` with
     `NXRS_HOST_PROF_STACK=1` and a PDB relink (TRANSLATE-COST's method). The parts are: key resolve,
     cache/patch, descriptor writes, chunk binds, `gmem::bindings`. This tells which part a delta push would remove.
  2. Then A/B on the same scenarios. Read the frames CSV `replay_ms` at matched draw counts, `bind_sets` ms in the
     profile, and `NXGFX_TRANSLATE_CHECK=1` (0 differences).
- **What would disprove it:** the split shows the cost is in resolving (pool lock, `mem::room`, `gmem` walks) rather
  than in writing and binding sets. Then a push-descriptor rewrite moves nothing; cut the resolve instead (TRANSLATE-COST's
  "for the lead" items on `mem.rs`).

### H-02 (enhancement): a texture-view cache that lives as long as the thread, checked by slot version

- **Hookshot (verified, `vk_draw.cpp:4030,4067-4087`):**
  - The cache is a thread-local, direct-mapped array of 1,024 entries (`view_fast`).
  - The key is (texture slot, view type, use, storage format). A hit is valid when the slot's registration version
    (`texture_slot_version`) and a global destroy generation are unchanged.
  - A hit needs no lock and no map. The cache lives across draws, submissions and frames.
  - Behind it sits a map (`handle_hits`), then the slow path under `ParLock`.
  - Cost: `texture_view_of` is ~0.25-0.64 ms a frame inclusive, 818-2,932 draws (`docs/cpu-profile.md:249,602,939`).
- **nxrs (verified):**
  - `tex_view` (`exec.rs:3943-3964`) memoizes in `Sub::memo_views`, a `HashMap` per submission
    (`queue.rs:65,863`). The memo is cleared at every submission and child (`queue.rs:1719,1762`) and on image
    changes (`image.rs:3907,4109`).
  - The run's shared memo (`gate::view_get`) found ~3 % of misses in MKW (`docs/waves/TRANSLATE-COST.md`, report,
    change 5).
  - `tex_view` costs 1.46-1.48 ms a frame on the replay thread alone (`OOT-FPS2.md:63,172`). Its misses take the
    images' lock in `tex_view_uncached` (`exec.rs:4222`).
  - The version check already exists per ID (`g.tables.view_version(id)` with `NXGFX_VIEW_ID_KEY`); only the cache's
    lifetime and shape differ.
- **Rows:** O1, M1.
- **Expected effect:** inferred, -0.5 to -1.2 ms a frame of replay-thread translation, plus fewer images-lock waits in
  the lanes. Confidence **medium**.
- **Cost:** small to medium. One thread-local array per translating thread. The invalidation stays the existing
  `view_version` plus a global "an image or view was destroyed" generation, which is the risk: a stale view after
  `scrub_slots`.
- **Verify:** `oot-saved-walk` and `oot-still`, host profile `tex_view` ms a frame, frames CSV `replay_ms`,
  `NXGFX_TRANSLATE_CHECK=1`, `--faults` (0 white flashes), sheets read.
- **Disproof:** `tex_view` ms unchanged (then the misses are first uses, not repeats), or any stale-view picture fault.

### H-03 (enhancement): present off the replay thread

- **Hookshot (doc, `docs/design.md:298-314`):**
  - The frame is one loop through two threads.
  - The present waits ~2.4 ms in `vkQueuePresentKHR` for the GPU.
  - On a presenter thread (`RX_VK_PRESENT_THREAD=1`) the game's present call returns in 0.07-0.10 ms instead of
    2.0-2.1 ms, and the frame went from 22.1-22.9 ms to 19.0-20.1 ms (alternating runs).
  - Kept opt-in (`gpu/vk/switches.def:836`). With its own queue plus frame generation it lost the device on a tester's
    RTX 5080 (`design.md:356-362`).
- **nxrs (verified):**
  - `submit_sub` calls `present::queue_present` on the replay thread, inside the queue lock
    (`queue.rs:1295-1297`; `present.rs:709-724`).
  - `present_locked` runs the present's pool sync there too (`queue.rs:3134-3139`), unless `NXGFX_PRESENT_LEAN`
    skips it.
  - A presenting thread already exists for generated frames (`framegen.rs:1029`).
  - Measured cost: presents were ~13 % of the replay thread in OOT-COMBO's profile (`OOT-MEM.md:108`), and
    `vkQueuePresentKHR` 5.8 % (~1.2 ms) in MKW (`TRANSLATE-COST.md`, profile).
  - `REF-ARCH.md:162` lists this already. Hookshot adds a measured gain.
- **Rows:** O1 (standing at 59.3 needs frames at or under 16.9 ms every frame; walking 53.4), M1.
- **Expected effect:** inferred, -1 to -2 ms a frame on the replay thread, more in frames whose present waits on the GPU.
  Confidence **medium**.
- **Cost:** medium. One present thread on the **same** graphics queue, taking the queue lock only for the call. That
  avoids Hookshot's second-queue fault. Swapchain recreation and `stale` handling move with it. Reusing framegen's
  thread is the cheap form.
- **Verify:** `oot-saved`, `oot-saved-walk`, `mkw-still`. Read frame ms p50/p95, the pipelining line's replay busy
  ms, `vkQueuePresentKHR` share in the host profile, and that the window shot (H1 fix) still shows each frame
  once. `--faults` on `oot-house`.
- **Disproof:** replay busy unchanged (the present call does not wait in our case), or new tearing or out-of-order
  presents.

### H-04 (gap, hypothesis): O10's one-pixel alternation is what the game's TAAU should average away

- **Hookshot (verified + doc):**
  - OoT's tree-shadow pass (`3427a1dbefd5e02c`, Hookshot's key) rebuilds a normal from a gather of neighbouring
    depths. On grass blades and leaf edges the neighbours flip between blade and ground with the camera's sub-pixel
    jitter, so pixels flip lit/shadowed every frame. "The console's TAAU averages them away" (`vk_draw.cpp:9209-9214`).
  - The gameplay TAAU is an HMMA.16816.F16 network (`fd029a317a9a4b94`).
  - Hookshot runs it natively as `OpCooperativeMatrixMulAddKHR`, after measuring the device's element order at start
    (`gpu/vk/vk_coopmat.cpp:1-10`). It does so only where that works (NVIDIA). Elsewhere it stands the network in with
    a linear upscale + FXAA: no temporal AA (`vk_draw.cpp:10760-10771`).
  - An early translation of the network "loses the blue channel, the yellow cast over every scene" (`:10761`).
- **nxrs (verified):**
  - HMMA is translated per lane with subgroup shuffles
    (`build/tools/dmsh_xlate_src/ryujinx/src/Ryujinx.Graphics.Shader/Instructions/InstEmitAmpereTensor.cs:10-13`;
    `build/` is local, not in git).
  - Our own Orin comparison lists `hmma_16816_f16` / `hmma_1688_f16` as approximate (compared, never failed). It
    lists `HMMA.16816.F32` ("the f32 accumulator does not add as the tensor core does") and `MUFU.TANH` (not
    implemented) as known deltas (`src/graphics/tests/ampere_orin.rs:31-34,57,87-90`).
  - OOT-GRID found the one-pixel checker in hair and lit grass **in the game's own frame** (fullres read-back), cause
    open, no reference compared (`docs/waves/OOT-GRID.md:15-18,97,133`).
- **Rows:** O10.
- **Hypothesis (inferred):** one of three things holds.
  - (a) Our run of the TAAU network does not converge: precision, a mistranslated op, or history not carried.
  - (b) Its input has no frame-to-frame flip: jitter or the frame index frozen.
  - (c) The pattern comes after the TAAU.

  Hookshot's note says (a) or (b) would leave exactly a per-pixel lit/shadow alternation in grass and thin geometry.
- **Confidence:** low-medium (the symptom fits; no capture of ours inspected).
- **Cost:** diagnosis small. The fix is unknown until the capture says which.
- **Verify (diagnostic, no change):**
  - On `oot-grid` / `oot-saved` take full-resolution read-backs of the TAAU network's input and output images in the
    same frame, and the input in two consecutive frames.
  - Measure OOT-GRID's 2x2 checker amplitude over the hair/grass boxes in each.
  - Read the result:
    - the input flips between frames but the output keeps the checker: the network or its history (a);
    - the input is identical across frames: the jitter (b);
    - the output is clean: after the TAAU (c).
  - Find the network by shape: a compute program with HMMA whose output is the scene-size target the tone map reads.
- **Disproof:** the TAAU output is clean, or the checker is already in the input with the jitter moving and the output
  resolves it. Then O10 is downstream (sharpening/present), or the title's look.

### H-05 (enhancement): evict textures uploaded from memory that go unused (O9)

**Not safe in nxrs without GPU-side use feedback** (HOOKSHOT-EXEC §7). OoT's shaders index the texture pool, so no
texture is known to be unused. The census did confirm that device-local memory, textures included, is charged to our
private bytes.

- **Hookshot (verified + doc):**
  - The texture cache has a budget by the card (`gpu/vk/texture_budget.h:13-35`).
  - Textures over it are evicted once unused for 60 frames and made again from guest memory on their next use
    (`gpu/vk/vk_texture.cpp:1610-1611`).
  - A BC-block cache keyed by the ASTC bytes' hash makes re-creation cheap (`:1608-1615`).
  - The textures' budget also gives commit back near Windows' commit limit, because "every VRAM block is charged to
    the process's commit" (`host/mkw_glue.c:50-53`; `gpu/vk/commit_room.h:1-10`).
- **nxrs (verified):**
  - `vram_budget` frees only **parked** images when the device-local heaps pass 90 % of their budget
    (`image.rs:3568-3600`).
  - Live CPU-uploaded textures are never evicted.
  - OOT-MEM's census:
    - the forest's ~3,600 textures stay alive in the house, because their pools are live;
    - textures are 5.1-5.8 GB of a 26.4-27.3 GB private peak;
    - the allocator reserves 11-12 GB for 9-10 GB used.
- **Rows:** O9 (28-30 GB peak), M6.
- **Expected effect:** inferred. The peak falls by the part of the ~5-6 GB of textures unused for N frames, **if** the
  device-local images count toward our private bytes on this driver. Hookshot says they count toward commit. I have not
  checked how our harness's "peak private" is made up. Confidence **medium-low**.
- **Cost:** medium. Re-upload on revisit costs hitches (Hookshot's BC cache exists for that). Only textures whose
  guest storage still holds their bytes (never GPU-written) are safe to drop.
- **Verify:**
  - Full `oot` route: peak private from report.md, the memory line's textures GB, and re-created-after-eviction
    counts.
  - FPS on `oot-saved-walk` (hitches: 5 % low).
  - Sheets for missing or black textures.
- **Disproof:** private peak unchanged as textures drop (they are not in our commit, so look at the allocator or
  driver instead), or visible re-upload hitches.

### H-06 (gap, diagnostic first): MKW's one-frame hitches and render-target churn under dynamic resolution (M1)

- **Hookshot (verified, `gpu/vk/vk_replay.cpp:2480-2493`; doc `docs/design.md:112-115`):**
  - Its counter reports are written as the replay records them, so the real clock gave "the replay's time and its
    lag".
  - In MKW the game's dynamic resolution then "moved every frame (each new size a new set of ~20 render targets ...
    20-25 ms of replay a frame)". Hookshot scales the reported time by 0.1.
  - Separately, a render-target pool by shape bounds the churn's cost: reuse after a present or two, idle out after
    8 presents, a twelfth of the allowance (`gpu/vk/target_pool.h:1-30`).
- **nxrs (verified):**
  - Timestamps are real GPU timestamps (`vkCmdWriteTimestamp2`, written back on completion), not the replay's clock
    (`exec.rs:11976-12000`). That is the better design.
  - DIRECT-MEM saw MKW churn ~320 render targets a second once GPU time rose (`docs/waves/DIRECT-MEM.md:64,97`).
  - TRANSLATE-REUSE judged the churn no frame cost at 5 ms GPU (`TRANSLATE-REUSE.md:58`).
  - `REF-ARCH.md:163-167` lists render-target recycling.
- **Rows:** M1 (53-58 with one-frame hitches); possibly O1's 5 % lows.
- **Hypothesis (inferred):** a hitch is a frame where MKW's controller steps its size and we create (and upload from
  storage) a new set of targets.
- **Confidence:** low (no hitch has been matched to a size change).
- **Cost:** diagnosis small. The pool: medium.
- **Verify:**
  - On `mkw` / `mkw-still`, log the game's render size and new render-target images per frame beside the frames CSV.
  - Match each frame over 25 ms with what happened in it.
- **Disproof:** hitches with no new targets (look at pipeline compiles or texture uploads instead).
- **Not proposed:** scaling the reported GPU time as Hookshot does. It is a fake answer to the game, against the
  real-I/O rule.

### H-07 (enhancement, lower gain than it looks): soft write marks instead of `GetWriteWatch`

> **Not safe in nxrs: host writes** (HOOKSHOT-EXEC, 2026-11-28; dropped by the lead). Guest addresses are host
> addresses here, and ~200 sites in `src/os`, `src/runtime` and `src/graphics` write guest memory directly (file reads
> into game buffers, services, codecs, cheats). Lifted-store marks would not see those writes; Hookshot marks its own
> host writes by hand (`hos_mark_written`), and nxrs has no such audit. A missed host write is stale data on the GPU.
> nxrs already has the safe equivalent: sealed pools and chunk tracking (`vk/seal.rs`) catch a first write, guest or
> host, by a page fault. The scan cost that remained went to that mechanism instead (WB-CHUNKS,
> `docs/waves/HOOKSHOT-EXEC.md`). Do not re-chase.

- **Hookshot (verified):**
  - Every lifted store also stores a mark byte for its 4 KB page. With `A64_MARK_BITMAP` (default) it does so only
    when a per-page "GPU page" bit is set (`nx2/rtgen.py:55-80`; `nx2/build.py:1188-1195`). Host-side writes mark
    through `hos_mark_written` (`host/rx_backend.c:83,187-193`).
  - The scan is a vectorized walk of the merged GPU ranges, 256 pages per test (`host/rx_backend.c:96-171`).
  - Reason (doc, `nx2/build.py:1188-1190`): GetWriteWatch over MKW's 6 GB took ~20 ms a scan.
- **Measured, the same-name cost:** `collect_in` still costs **0.67-1.17 ms a frame** (`docs/cpu-profile.md:228,575,909`).
  Hookshot's own next idea is a summary level over the marks (`:340,676`).
  A variant that reads the mark before writing it cost game threads +1.1 ms a frame (`nx2/rtgen.py:56-57`).
- **nxrs (verified):**
  - The pool sync batches `GetWriteWatch` per run of touching pools (`mem.rs:508-620`, `mem.rs:4180-4186`). It
    already has `seal` / chunk tracking to skip read-only pools.
  - Lifted stores are plain `ST8..ST64` macros (`src/translator/runtime/cpu.h:109-116`), so a mark would go there and
    in the SIMD and atomic stores.
  - Measured cost: `watch::take` 1.24-1.45 ms a frame (`OOT-FPS3.md:61,133`); "write-watch scan" 2.2 ms in the pools
    line after OOT-FPS3 (`OOT-FPS3.md:131`).
- **Rows:** O1 (prep / pool sync 4.4-5.2 ms), M1 (MKW prep 7.6-8.7 ms).
- **Expected effect:** inferred, -0.5 to -1.5 ms of replay-thread pool sync. Some of the cost moves onto game threads
  (a load and a store per store to GPU pages). Confidence **low-medium**: Hookshot's scan is not much cheaper than
  ours per frame.
- **Cost:** large. Translator, runtime header, every host write into guest memory, every title relinked.
- **Verify:** `oot-saved` and `mkw-still`. Read the pools line's write-watch ms and prep ms, game-thread CPU
  (`NXRS_WAIT_ACCT=1` blocks), `--faults` (a missed page is a stale-data flash).
- **Disproof:** sync gain under ~0.5 ms, or game threads slower by as much.
- **Order:** do this after H-01..H-03. It touches every title.

### H-08 (enhancement, diagnostic): a memory census by owner (O9, M6)

- **Hookshot (verified, file heads):**
  - `HOS_MEM_SPLIT` (`host/hos_memsplit.c:1-5`): the guest window's resident pages by region and inside/outside GPU
    pools.
  - `HOS_HEAP_SPLIT` (`host/hos_heapsplit.c:1-12`): the game's heaps.
  - `HOS_HOST_SPLIT` (`host/hos_hostsplit.c:1-20`): every committed page of the process given an owner (engine tags,
    C/Windows heaps, thread stacks, images, the guest window, driver allocations), reconciled with the working set and
    private commit.
- **nxrs (verified):** OOT-MEM's census counts images, scratch and staging (`image.rs:2274` `image_census`). The rest
  of the ~27 GB is not attributed (`OOT-MEM.md:104-106`).
- **Rows:** O9, M6. It chooses between H-05, the allocator's slack and the driver's share before code is changed.
- **Cost:** small to medium (diagnostic only).
- **Verify:** one `oot` and one `mkw` run. The census must add up to the peak private within a few percent.
- **Disproof:** n/a. It is a measurement.

### H-09 (enhancement, small): save the pipeline cache through a mapped file (O9's spike)

- **Hookshot (doc, `docs/pipeline-cache-storage.md:1-25`):** `vkGetPipelineCacheData` writes into a mapped,
  pre-sized temporary file, atomically renamed. No cache-sized heap buffer.
- **nxrs (verified):** `pcache.rs:134-145` reads the cache into a heap buffer (391 MB in OoT). OOT-MEM saw the save
  spike private memory at ~680 s (`OOT-MEM.md:42,106`).
- **Rows:** O9 (peak, not the plateau).
- **Effect:** -0.4 GB or more at the save's moment. Confidence medium.
- **Cost:** small.
- **Verify:** `oot` route, report.md peak private and the memory line around the save.

### H-10 (risk, diagnostic): we read guest memory at replay time; Hookshot's rule is submit-time captures

- **Hookshot (doc, `docs/design.md:107-110`):** "Nothing the replay reads comes from live guest memory. Games write
  per-frame data ahead of the GPU: every read is from submit-time captures."
- **nxrs (verified):**
  - `queue::submit` only flattens the records and queues them (`queue.rs:2392-2440`). The pool sync reads guest
    memory later, on the replay thread (`mem::begin_submit_ex`, `mem.rs:4007`; `queue.rs:3134-3139`).
  - Hot pools are read later still, at the GPU's copy (`NXGFX_HOT_COPY`, OOT-FPS3).
  - Fenced data is protected: a sync fenced in the submission covers it at submit (`queue.rs:2413-2420`).
- **Rows:** none open is shown to come from this. It is a candidate for any remaining one-frame wrong-data form, such
  as O4's displaced-props form, never caught (`32-REMAINING-WORK-PLAN.md`, O4).
- **Confidence:** low (inferred; the pictures read in OOT-FPS3 were right).
- **Cost:** a small diagnostic. Hash a sample of each submission's CPU-written ranges at submit and again at its sync,
  and count the ranges that changed between: the game wrote ahead of our replay.
- **Verify:** `oot-saved-walk`, `mkw`. The count should stay ~0.
- **Disproof:** count ~0.

## 3. What Hookshot does worse, or what we already have (do not re-chase)

- **Base instance from c0 0x644.** Hookshot maps it to Vulkan's BaseInstance in the recompiler
  (`vk_shader.cpp:590-619`). We do it too (`spvfix::draw_params`, MKW-FLICK). Nothing to take for M8.
- **Host-imported pools.** Hookshot imports pools as host memory (`docs/design.md:83-84`; `vk_memory.cpp:529`
  `import_pool`). We disproved importing (OOT-HOST: GPU frame doubled). Our hot copy, a GPU copy from an import into
  VRAM, is the better design. Do not re-propose.
- **Chunk-hash diff of mirror syncs.** Hookshot turns it on only on PCIe links at or under 8 GB/s
  (`vk_memory.cpp:5789-5808`). On our links the hashing is the cost OOT-FPS3 removed. Nothing to take.
- **Parallel replay.** Hookshot's is opt-in and off (`switches.def:782`). It replays single-threaded at 15.4 ms for
  2,932 draws on a 5700X3D. That argues for a cheaper per-draw path (H-01, H-02), not for dropping our lanes.
- **Occlusion and timestamp answers.** Hookshot answers every samples-passed report with 4096 and scales
  timestamps by 0.1 (`vk_replay.cpp:2484-2500`). Both are fake answers. We use real queries (OOT-OCC) and real
  timestamps (`exec.rs:11976-12000`). Keep ours.
- **Draws left out by program key** (fog boxes, noise volumes, `vk_draw.cpp:9540-9575`), the TAAU stand-in off
  NVIDIA, and the mesh-as-compute fallback for cards without mesh shaders. These are skipped draws or other-hardware
  paths, excluded by our rules or not needed on the RTX 5090s.
- **Memory.** Hookshot's top open problem is RAM/VRAM growth to OOM (`docs/worklist.md:26`, S0). Only its budgets
  (H-05), its census (H-08) and its pcache save (H-09) are worth taking.
- **Not compared in depth (time):** its 20 us spin before sleeping, its virtual cores and its mutex object table
  (`docs/cpu-profile.md:333-356`). Its own estimates are under 1 ms a frame each, on game threads, and O1 is bound by
  the replay thread. Its native zstd loop for loading (`nx2/oot_patches.py:383-435`) is a loading-stutter item, not
  an open row.

## 4. Execution plan

Titles belong to one wave at a time. OoT waves run in sequence. The MKW wave runs beside them on the other GPU.

| Order | Wave (suggested id) | Title | Findings | Deliverable |
|---|---|---|---|---|
| 1 | **OOT-SETS** | OoT | H-01 step 1 (the profile split), H-02 (view cache), H-03 (present thread) | replay busy and frame ms down on `oot-still` / `oot-saved-walk`; split numbers that decide H-01 step 2 |
| 2 | **OOT-TAAU** | OoT | H-04 (diagnostic captures, then the fix it points to) | O10 cause named with pictures; a fix if (a) or (b) |
| 3 | **OOT-SETS2** (only if step 1's split says so) | OoT | H-01 step 2 (delta push descriptors or the resolve cut) | the 2,100-draw stretch toward 59 |
| 4 | **OOT-MEM2** | OoT | H-08 (census), H-09 (pcache save), then H-05 if the census puts textures in our private bytes | O9 peak down, attributed |
| 5 | **SOFT-MARKS** | OoT, then MKW regression | H-07 | prep down without game-thread cost; touches every title, so last |
| beside 1-4 | **MKW-HITCH** | MKW | H-06 (diagnostic, then the render-target pool if hitches match size changes); H-10's diagnostic | M1 hitches explained, and removed if they are churn |

H-10's diagnostic fits in OOT-SETS or MKW-HITCH as a side counter. It becomes a row (suspected) only if its count is
non-zero.

**What would disprove each (summary):**

| Finding | Disproved by |
|---|---|
| H-01 | the split puts `bind_sets` in resolving, not in set writes and binds |
| H-02 | `tex_view` ms unchanged with the cache, or a stale view |
| H-03 | replay busy and frame ms unchanged, or present order faults |
| H-04 | the TAAU output is clean, or the input does not flip and the jitter is right |
| H-05 | peak private unchanged as textures drop, or re-upload hitches |
| H-06 | hitches without new render targets |
| H-07 | sync gain under ~0.5 ms, or game threads slower by as much |
| H-08 | n/a (measurement) |
| H-09 | no spike at the save in the memory line |
| H-10 | the changed-between count is ~0 |
