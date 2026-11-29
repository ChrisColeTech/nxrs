# MKW-AUDIT — what mkw-recomp has fixed or found that nxrs is missing (texture pop-in first)

Audit agent (protocol `docs/31-DELEGATION-PROTOCOL.md` §1: read, compare, run, write; no code or test changed).
Opened 2026-11-28 ~10:35, main checkout `gameplay-harness`, Mario Kart World on GPU 1. Comparison: mkw-recomp upstream
`D:\Projects\mkw-recomp` at `0c1732a` (295 commits since 2026-11-19), read with `git log` / `git show` only. Upstream is
evidence, not truth; where it is wrong too, that is said.

Part 2 (fixes in shaders, sync, memory and OS services outside textures) was read by a sub-agent
under my brief, against the translator source nxrs builds (`build/tools/dmsh_xlate_src/ryujinx/src/Ryujinx.Graphics.Shader`,
written `R/` below; for SM86 it is nxnative's Ampere emitter, `R/Instructions/InstEmitAmpere*.cs`). I checked its top
claims myself (FSWZADD, the heap commit); the others are marked "agent's read".

## Summary

The owner's "textures popping in and out" was not caught in a picture by this audit. I ran two `mkw-pop` races
(GPU 1), including **98 consecutive presents** mid-race, and found **no one-frame pop** there. The race had no stand-in
the harness logs, and the sparse terrain binds do not churn. So the cause is not a per-frame flicker on the main
straight. The candidates are things that happen once in a while, to some textures or objects. The code comparison
found three engine mechanisms that fit "in and out" and that mkw-recomp avoids, plus a fourth that both projects share:

1. **A released texture the game still references becomes a silent zero stand-in 8 frames after its release**, and
   stays so until the game registers that ID again (nxrs `exec.rs:3885` returns the stand-in for a slot marked
   placeholder before the MKW-RENDER remake path is reached; `image.rs:1364` parks released images only 8 frames).
   It is not logged, so every report's "stand-ins: 1" is blind to it. mkw-recomp resolves the slot again at every
   lookup and makes the image from the descriptor whenever it is needed.
2. **Released GPU-written images lose their contents after 8 frames.** The same park limit applies, and GPU-written
   textures are not written back to storage by default (`NXGFX_TEX_WB` off). A re-initialisation later uploads stale
   bytes. mkw-recomp keeps released GPU-written textures (up to 2,048 entries and 2 GiB) until another image is written
   over their memory (`92fe818`). In run 2, **93 % of released images were destroyed** (9,790 of 10,517) and only 726
   reused.
3. **Scenery objects dropped at random, frame to frame** (`00ae28b`). Four MKW compute programs reset an append
   counter from the dispatch's first invocation only. Nothing orders that reset before the other workgroups' appends,
   so the scenery lists lose trees and bushes. nxrs has no counterpart: neither the translator nor the runtime splits
   these dispatches.
4. **(Shared)** A sparse slot's texels are lost when its last virtual mapping goes. A re-map of that physical page
   then reads zeros. This is unlikely in the race itself, because MKW barely remaps there.

## Runs (GPU 1)

| run (`build/play/`) | build | scenario | FPS / 5 % low [245, 290] | route | anomalies | what it showed |
|---|---|---|---|---|---|---|
| `20261128-104517-audit-pop1` | library MKW after the lead's relink (10:45) | `mkw-pop --faults` | 13.7 / 4.4 (**invalid as a number**: CPU 93 % busy with 3DS cargo builds, a workspace `cargo test`, the OoT wave's run on GPU 0 and a PS5 emulator; the replay thread was idle 50-88 ms a frame, so the game's own threads were starved) | 2/2 on | the known set: 1 stand-in (boot, ID 0), 6 captures (timestamp red line, boot white flashes), gate 180, held-back-frame 50 (none in the window) | every race sheet read (`sheet-2..9`): nothing missing, no visible stand-in, roadside shrubs green; consecutive 0.5 s shots cannot separate pop from camera motion |
| `20261128-105124-audit-span2` | same | `mkw-pop --faults`, `NXGFX_SHOT_SPAN=258-270` | 40.1 / 7.8 (the per-present PNGs slow it; machine still loaded) | 2/2 on | same set; held-back-frame 30, none in the window | **98 consecutive presents** (10282-10379, main straight with item boxes, signs, karts): **0 one-frame pops** by mkw-recomp's `tools/imagen/pops.py` rule (10x10 blocks of a 640-wide frame, k far from k±1 while k-1 ≈ k+1), at the default and at a looser threshold (3 blocks, Δ25). Frames kept only in my scratchpad (2 GB) |

Census over run 2 (`image census` lines): released 10,517, destroyed 9,790, parked reused 726, made new 13,877;
during the race window of the earlier `20261128-102338-s2-fix1-pop`: made new +2,465, destroyed +2,419, parked
reused +299 in 60 s.

---

## 1. Pop-in and pop-out findings (ranked)

### P1. A released-but-still-referenced texture binds a silent zero stand-in once its parked image is evicted (8 frames)

- **Symptom it explains:** a texture that is shown, then missing (black / transparent / zero) when its object comes
  back into view after a short absence, and back only when the game registers that ID again. The owner sees this as
  pop-out, then pop-in. MKW-RENDER fixed the first-use case (remakes) but not this one.
- **Evidence, nxrs:**
  - `image.rs:1364` `PARK_FRAMES = 8`, `PARK_MAX = 512`. `tex_release_now` parks the image (`image.rs:3450-3461`),
    and `evict_parked` destroys it after 8 frames (`:3524-3544`).
  - `scrub_slots` (`:4051-4077`) then points every slot that still names it at the zero stand-in and calls
    `tables.mark_placeholder(id)`.
  - `exec::tex_view_uncached` (`exec.rs:3885-3887`) returns `dummy_view` for a placeholder slot **before**
    `materialize` and before `remake_released` (`:3904-3911`), and **without the stand-in log**
    (`:4043-4067`: that log covers only the fall-through path). The harness's stand-in count therefore never sees it.
  - The 8-frame window applies to MKW-RENDER's own remakes too. `sweep_remade` releases them 60 frames after their make
    (`image.rs:3218`, `remade::KEEP = 60` at `:874`). A remade texture next used more than 8 frames after that sweep
    hits the placeholder.
  - The scrub logs only its first 4 occurrences (`texture pool: N slot(s) ... name the zero stand-in`: 4 lines in
    every run). How often it happens in the race is therefore **not measured**.
- **Evidence, mkw-recomp:**
  - `runtime/gfx/vk/tex/vk_tex_slots.c:62-114` `slot_resolve`: a slot keeps its descriptor. A released entry follows
    the live texture at the same storage, and otherwise `entry_of(&s->t)` makes the entry again, at any time. No
    permanent stand-in.
  - Released entries are kept by count and memory, not by frames (`vk_tex_evict.c:188-212`: `RELEASED_MAX` 2048, and
    `MKW_TEX_RELEASED_MIB`, a twelfth of the VRAM budget clamped to 256 MiB-2 GiB, so 2 GiB on the 32 GB card).
- **Confidence:** high that the path exists, medium that it is what the owner sees (frequency unmeasured).
- **Fix it suggests:**
  1. A bound use of a placeholder slot whose registration is in `Images::released` goes through `remake_released`
     (check the remake before the placeholder return), as mkw-recomp's slot resolve does.
  2. Count and log placeholder binds like stand-ins (fault-capture trigger included), so reports see them.
  3. Keep parked images by a byte and count budget (mkw-recomp's 2,048 / VRAM÷12), not 8 frames.

  First measure step 2 alone, on `mkw-pop`: placeholder binds in the race window.

### P2. Released GPU-written images keep their contents 8 frames; after that a re-initialisation uploads stale storage

- **Symptom it explains:** render-to-texture content (targets the game draws once and samples later, e.g. cached
  impostors or UI / map renders, shadow or probe targets re-initialised over the same memory) shows stale, garbage or
  black content after a pause, until the game draws it again: a pop of the texture's content.
- **Evidence, nxrs:**
  - Same park limit (`image.rs:1364`). `ensure_image` takes a parked image back with its contents only while it is
    parked (`:2305-2343`). After eviction a new object over that memory is "made new" and uploaded from storage.
  - The storage never received the GPU's texels: `NXGFX_TEX_WB` (`exec.rs:2616`, `:3640`) is off by default
    ("`K2-mkw16`'s race washed out with it").
  - The census shows how often eviction wins: run 2 released 10,517, destroyed 9,790, reused 726.
  - Not measured: how many of the destroyed ones were GPU-written and later re-initialised (no counter).
- **Evidence, mkw-recomp:**
  - `92fe818` "drop released textures a later image was written over" and `vk_tex_evict.c:216-232`: released
    GPU-written entries are kept "for what was drawn in them, which the console keeps in the same memory", past the
    memory cap, and dropped only once a later write covers their memory (`drop_overwritten`).
  - Recreatable (CPU-sourced) ones go first.
- **Confidence:** medium-low until counted.
- **Fix it suggests:**
  1. A counter first: "made new over the storage and identity of a GPU-written image destroyed within the last N
     seconds".
  2. If it is non-zero in the race, park GPU-written images under a byte budget, dropping them when a newer image is
     written over their range (mkw-recomp's rule), not after 8 frames.

### P3. A first-invocation counter reset races the other workgroups: trees and bushes dropped frame to frame (`00ae28b`)

- **Symptom it explains:** scenery objects (trees, bushes, cacti) missing for a frame or a few, at random. Seen by eye
  this reads as things popping in and out.
- **Evidence, mkw-recomp:** `00ae28b` (2026-11-17; `sm86/translate/glsl/first_store.py`,
  `runtime/gfx/vk/exec/vk_exec_ops.c`, `vk_pipe_keys.c`).
  - Programs `0fde431b`, `cff04c3e` (32x1), `ded3fdf9` and `6f3e6d7b` (8x4) reset an append counter in their preamble
    from the dispatch's first invocation only; every workgroup appends to it later with atomics.
  - A workgroup that appends before the reset loses its entries: "the scenery lists they build drop trees and bushes
    at random, frame to frame". nxnative found the same and measured 50 % of a rebuild lost on Apple GPUs.
  - Upstream's fix: the guarded stores under a specialization constant. One workgroup runs them, then a barrier, then
    the full dispatch runs the rest (`MKW_FIRST_STORE`, on).
- **Evidence, nxrs:**
  - Nothing equivalent in `src/graphics`, `src/shaders` or the translator (searched for first-invocation, first-store
    and append-counter handling).
  - The one append-counter rule, `exec.rs:1242` (`NXGFX_APPEND_RESET`), is a different case: Donkey Kong Bananza's
    draw-argument counters, reset per frame.
  - Not verified on a picture: run 2's straight has no dense scenery, and the four programs' nxrs keys (16-hex
    `manifest.tsv`) were not mapped from upstream's 8-hex names.
- **Confidence:** medium. The race is real in the program; how often it fires on NVIDIA's scheduling is unknown, and is
  likely rarer than on Apple / AMD.
- **Fix it suggests:**
  1. Find the four programs among MKW's compute shaders by the preamble pattern in
     `tests/translator/test_first_store.py` (`PRE_1D`, `PRE_2D`).
  2. Split their dispatches (first workgroup alone with the guarded stores, barrier, then the rest) through a
     specialization constant added in `spvfix` or the translator.
  3. Measure with a `NXGFX_SHOT_SPAN` over a stretch with roadside scenery, counted by the pop rule.

### P4. Checked and ruled out (or not the race's cause)

| mechanism (mkw-recomp reference) | nxrs | verdict |
|---|---|---|
| Sparse tile binds racing the frame or churning (`vk_sparse.c` ordering) | Binds before each submission on the sparse timeline (`sparse.rs:923-1127`). `s2-fix1-pop` log: bind calls 1-32 by 15.3 s, the 64th at 286.6 s; 27.3 k tiles live, steady | not churning in the race; no pop from binds |
| ASTC shown provisionally, then replaced (`vk_astc.c`, `MKW_TEXPRE`) | `tex/astc.rs`: decode or encode, or disk-cache blocks, recorded in the submission of first use; no provisional image | no |
| CPU writes to a range a GPU write is pending on, held back a frame: indirect-drawn objects missing a frame (`MKW_SHADOW_MERGE`, `vk_mem_merge.c`) | `mem.rs:2418-2446` (`NXGFX_WB_GUARD`): a page under an in-flight write-back is held a frame; landings copy only the words the GPU changed (`wbdiff`) | same class, but **0 held-back syncs inside the race window** in all three runs read (`held-back-frame` lines stop before 245 s or fall outside it); keep an eye on it |
| Samples-passed results read late (`MKW_SUBMIT_CATCHUP=report`) | `occl.rs` (`NXGFX_OCCL_LAG=1`) | MKW issues no samples-passed reports on nxrs ("0 occlusion", no `occl` diagnosis line) |
| Uniform snapshot taken after the game wrote the next frame (`MKW_USNAP_AT_SUBMIT`, `vk_usnap_take.c`) and registrations applied at once (`MKW_REG_QUEUED`, `vk_backend.c:892`) | Registration writes the slot at once (`tables.rs` header, `image.rs:3120`); the race frame is the game's own fence chain (MKW-AHEAD) | both upstream switches are off by default and called measurements; nothing seen here; low |
| Texture made at first draw: hitches, not pops (`b2aa929` `MKW_TEX_PREFETCH`, opt-in upstream) | made and uploaded in the submission of first use | a hitch source (MKW-SPIKE), not a pop |
| LOD distance (`MKW_DETAIL_DISTANCE`, `romfs_res.c`) | `gamefix/mkw_romfs.rs`, unset = the console's 2 | not changed by nxrs |

---

## 2. Other mkw-recomp fixes nxrs lacks (ranked by likely effect on MKW's picture or stability on nxrs)

| # | mkw-recomp | what | nxrs | confidence / effect |
|---|---|---|---|---|
| 1 | `1bd32ff` (`sm86/translate/glsl/thread.py`) | FSWZADD: SM86's codes 1 and 2 are swapped against Maxwell (code 2 = c − a, nvdisasm "NP") | **Checked by me:** `R/Instructions/InstEmitAmpereAlu.cs:981-985` passes the raw mode to Ryujinx's Maxwell tables `xLut {1,-1,1,0}`, `yLut {1,1,-1,1}` (`R/CodeGen/Spirv/Instructions.cs:1312-1313`); no fix in `spvfix` | medium-high: a fixed math error in the 37 MKW programs that use it (cross-quad derivatives), on every GPU. Cross-check with `src/shaders/tools/crosscheck_sm86.py` before swapping in `AFswzadd` |
| 2 | `00ae28b` | first-invocation counter reset | missing | see P3 |
| 3 | `a9835ca` (`vk_tex_twin.c`) | an R32_SFLOAT texture bound to a shadow (compare) sampler: Vulkan compares only on depth formats, so the result is undefined; upstream samples a D32 copy | no depth-compare twin in `src/graphics/src/vk/` (agent's read) | low-medium: free roam (fs `e58f1f90bbda8c9f`) |
| 4 | `36f5aae` (`core.py`, `thread.py`) | an EXIT before BAR.SYNC: exited lanes no longer count on the console; in Vulkan the workgroup can hang | `AExit` emits a plain return, `ABar` a plain barrier (`InstEmitAmpere.cs:566-592`, `InstEmitAmpereMem.cs:784`; agent's read) | low on NVIDIA (behaves like the console); a hang risk on Intel / AMD |
| 5 | `3cd0d74` (HADD2.SAT), dst_f | a NaN saturates to 0 on the console; GLSL `FClamp` of a NaN is undefined | `FPSaturate` = `FClamp`, FMNMX = `FMin` / `FMax` (agent's read) | low on NVIDIA |
| 6 | `6b8e8ea` | point size | the translator writes a constant 1.0; nxrs records SetPointSize (`exec.rs:11573`) but never applies it (agent's read) | low |
| 7 | `4d8830f`, `6434213` | integer images read as float (VUID 07753) | missing (agent's read) | low (Intel Arc only drew wrong) |
| 8 | `2f0d51f` | warp-32 semantics on 64-wide subgroups | no subgroup-size control (agent's read) | not on NVIDIA; AMD wave64 risk |

**An nxrs-only risk found on the way** (checked by me):
- `src/os/src/mem.rs:156-169` `commit_rw` (Windows) runs `VirtualAlloc(MEM_COMMIT, PAGE_READWRITE)` over a whole range.
  `first_touch` (`:197-212`) commits the 64 KiB group around a fault, and `prepare` (`:172-180`) commits before a
  kernel write.
- That makes already-committed pages in the range read-write. The function warns the sealed pools
  (`seal::host_write`) but not the lazy write-back (`vk/lazy.rs`).
- A page lazy write-back holds `PAGE_NOACCESS` (the GPU has its newest bytes) and that shares a 64 KiB group with an
  uncommitted page can therefore become readable without being brought back. The CPU then reads stale bytes, and a
  host write lands unseen.
- Medium-low, not reproduced. The fix: `commit_rw` asks `lazy` to bring back (or skip) its held pages in the range
  first, as it does for `seal`.

Already in nxrs (agent's read, spot-checked where marked):
- FMUL scale (`74b2fd4`), four registers per colour target (`df42f33`), MEMBAR, ISETP.EX (`89bdb91`), switch jump
  tables (`e3f3b99`), position (0,0,0,1) (`b4f386a`).
- KILL as demote (`a2beff7`, `spvfix::kill_demote`), IABS (`0f7038e`), integer colour targets (`6c9b416`), push
  constants.
- No depth_clip_control conversion needed (`9ae8906`).
- Queue event ordering (`7cee225`), merged write-back (`90dffe3` = `land_changed` + `wbdiff`).
- Guest longjmp and thread exit (`5dbc49d`, `27f67c0`), WaitForAddress type 3 (`a826b68`).
- Not applicable to nxrs's design: `b049f1c`, `83baa44`, `fa77a07`, `22f588e`, mkw-recomp's recorder bookkeeping,
  Adreno, Intel memory types, audio guards.

---

## 3. Bugs both projects share, or where upstream is wrong too

| what | mkw-recomp | nxrs | note |
|---|---|---|---|
| **A sparse slot's texels are lost when its last mapping goes.** On the console a physical page keeps its bytes while unmapped; a later map of the same page shows them | `vk_sparse.c:382-391` `slot_reap` frees the slot; `slot_get` (`:303-368`) zero-fills a reused one | `sparse.rs:942-962` (frees at the fence after the unbind); `slot_get` `:617-627` queues a zero fill for a reused slot | Would read zeros (black / transparent tiles) if the game re-maps a physical page it wrote earlier without rewriting it. MKW's race barely remaps (P4), so low there; a real gap for any game that recycles tile pages. Fix: keep a freed slot's key (`pa, sub, fmt`) until its memory is needed, and give the same key back its slot |
| The sparse layer stride, 341 pages instead of NVN's 342 (the black shrubs) | still 341 in `vk_sparse.c` (header: "the layer stride is those pages and nothing else") | fixed (MKW-SHRUB2, `5c6ee8f`) | upstream wrong |
| Registrations applied at once while the replay may be behind (`MKW_REG_QUEUED` off upstream, "a measurement until the flicker it targets is shown gone") | at once | at once (`tables.rs`: "an ID the GPU still reads must not be rewritten by the game") | both rely on the game's fences; nothing seen; unproven either way |
| `a9835ca`'s D32 twin clamps texels to [0, 1]; Maxwell compares raw floats | upstream's fix is approximate | missing | if ported, compare without the clamp (e.g. a compare done in the shader) |
| `36f5aae` keeps exited lanes running loads and loops (indices past the count) | upstream's fix avoids the hang, not exactly the console | missing | port with care |
| `a2beff7`, `86e4204` | upstream: not verified on NVIDIA | nxrs adopted `a2beff7` | - |

---

## 4. What would settle the open points

1. **P1:** log placeholder binds (`exec.rs:3885`) as stand-ins, with ID, serial and frame, then run `mkw-pop` once.
   A non-zero count in the race window confirms P1 as a pop-out source, and the fault captures show which object.
   That is one log line, in a wave, not an audit.
2. **P2:** a counter of images made new over a destroyed GPU-written image's storage and identity (within e.g. 10 s),
   with one `mkw-pop` run.
3. **P3:** map the four programs (preamble pattern) and add `NXGFX_SHOT_SPAN` over a stretch with dense roadside
   scenery (the desert climb at ~285-300 s of `mkw-pop`). Count one-frame pops with mkw-recomp's rule (my copy:
   scratchpad `tools/pops.py`; worth adding to `scripts/` as a harness report section).
4. **The owner's own sighting:** where on the course and which object. A screen recording of one pop names the
   class: a texture gone means P1 or P2, an object gone means P3.
5. **FPS:** run 1's 13.7 FPS is machine load. Run 2's 40.1 has the per-present PNGs on top. A quiet-machine `mkw`
   run by the lead is the regression check for the relink made at 10:45.
