# 44 — A32 (Switch32) lane handoff (2026-12-11)

The 32-bit (AArch32) lane's state at the end of 2026-12-11, for whoever picks it up next. It
follows `docs/43-MACOS-PORT-PLAN-PART-2.md` (R15–R19 are the macOS lane's rows; R19 is this
lane's), `docs/reference/arm32.md` §3.6 in nxnative for the record convention, and the
`docs/43` briefs for the delegated waves. All work below is on `macos`, `b5895ce` → `7b35da5`
(this doc); nothing pushed.

> **Corrected in `docs/46-CONSOLIDATED-FIX-PLAN.md` (2026-12-11).** Three hashes here were rewritten away
> (filter-branch, amend) and are fixed in place: `370a508` → `4c1eb2a`, `ed1dabd` → `ce367d8`, `7ea598d` →
> `7b35da5`. §2's root cause is unproven (the same in-place records rendered NSMBU on Windows, A32-W8/W9, and the
> macOS picture was black before the side tables — docs/46 F1); §4's map mixes texture, view and pool objects
> (docs/46 F2); §5's convention is nxrs's own decision, not nxnative's (nxnative keeps records in place and
> corrects layouts, `aarch32-plan.md:189,204,436`); §5's ranked steps are superseded by docs/46 F1–F9.

## 1. Goal and where it stands

**Goal** (the 43 briefs' Gate 1): New Super Mario Bros. U Deluxe (`0100EA80032EA000`, the
32-bit title, v1.0.2 applied) rendering on macOS — title screen captured non-black, then
gameplay — and the honest report of what else remains.

**Now** (`build/play/20261211-nsmbu-guard/`, the state at `4c1eb2a`):

| | start of 2026-12-11 (`b5895ce`) | now (`4c1eb2a`) |
|---|---|---|
| boot | SDK `DT_INIT` → `nnMain` → NVN device → the stop `nvnTexturePoolRegisterTexture` | **3600–8580 frames presented at 60 fps pacing**; audren 67.5 s; 13 guest threads synchronized |
| a frame | 0 draws | 235 draws / 43 passes / 143 pipelines; replay 2.6 ms of 16.67 ms; GPU 1.4–2.4 ms; present 0.01 ms |
| the picture | — | **black** (the fullres and window captures, `tex32*.png`, `g*.png`, `f*.png`) |
| texture-copy misses | 6368 | 191 (171 of them the game's empty wrapper copies passed to `TextureCompare`, harmless) |

The game runs its frame loop end to end: `nvnQueueSubmitCommands: 3621`, `PresentTexture:
5362` = `AcquireTexture: 5362`, `SetRenderTargets: 2,591,719` (483 a frame — its many small
passes into the acquired image), zero crash reports after the boundary fixes. The capture is
black, and the remaining cause is named to the field (§4).

## 2. The root cause, named

The game's arm32 `nn::gfx` wrapper **writes its own fields over the host's 64-bit records in
place**. The host's object structs (`nvn/obj.rs`, the `fits!` family) are the arm64 layouts;
the arm32 wrapper's fields land at different offsets and clobber the host's state:

- **`tex_t`**: everything past the descriptor — the layout (`l`, +0x30), storage (`mem`,
  +0x58), pool (+0x60), offset (+0x68), packaged layout (+0x70), and **the serial (+0x78) the
  replay keys host images by** (the guard saw it change `0x15 → 0x16` under the game's pen).
  Evidence: `build/play/20261211-nsmbu-guard/dumps.txt` (the guard's per-kind before/after
  byte dumps, `NXGFX_A32_GUARD_DUMP`), the per-kind/per-offset first-change list in every
  run log (`a32 guard:` lines).
- **`buf_t`**: the arm32 `NVNbuffer`'s 4-byte pool pointer puts offset/size at +0x10/+0x18
  (the host reads +0x18/+0x20 — the assert in `obj.rs` names the arm64 layout).

The consequence: descriptors built from clobbered fields, host images unresolvable by serial,
uploads landing nowhere — the frame draws nothing.

## 3. What changed (commits, in order)

| commit | what |
|---|---|
| `e66ccb0` | **The "0xFFF write" was a host bug**: the cross-page fallbacks computed a byte's page as `(a>>12) + (a&0xfff) + i` in one sum (the carry = 4096 page indices) — a heap store at `0x8db93ffd` read its page entry from page `0x8e` and wrote at `0 + 0xffd`, a host SIGSEGV retried for ever through the fault hooks (the macOS crash report named `host_write32+120`, `f_00B14574`; the registers held `a>>12` and `a&0xfff`). `cross_page_byte` takes `(a+i)>>12`, with a regression test. |
| `a41a470` | The sync-SVC boundary: `svc 0x1B` ArbitrateUnlock never translated (it dereferenced the raw guest address and hung the kernel in a fault storm); the sync arms (0x1A/0x1B/0x1C/0x1D/0x34/0x35) now check the word's region and answer `R_INVALID_MEMORY` (0xDC01, Horizon's own) instead of faulting — the SDK's assert then aborts with the result named, which is the diagnosis the guard was wired for. `a32::backable`: faults below the backing refuse (a raw guest pointer cannot be committed). `WaitSynchronization`'s guest handle array translates. |
| `eb435b4` | The object guard extended (textures, windows, syncs, events, queues) + `NXGFX_A32_GUARD_DUMP=<path>` (per-kind before/after byte images); docs/43 R19's first evidence. |
| `6b07438` | **The texture record's host state → side tables** (`TEX32` keyed by object address; `TXB32` for the builder, consumed at `Initialize`): on the backed 32-bit map the host writes nothing into the object but a u32 tag at +0x00 (the serial's low word — the object's head is free), and `tex_view`/`tex_view_or_say` build the 64-bit payload at snap time. `SetRenderTargets`' depth pointers translate (abi32); DLSS/window/query/pool reads route through the view. |
| `6594530` | The descriptor written into the object's shared region (+0x04..+0x2b) at Initialize: the game's **memcpy'd** byte copies carry it and resolve through `tex32_fill` (their pool pointer +0x28 and offset +0x2c are the game's own and survive). Copy-resolution misses 6368 → 191; the WriteTexels uploads resolve. |
| `6d9c2c3` | **The buffer record** (`BUF32` mirroring the texture's): on the backed map the object gets the arm32 fields (magic, the pool's guest address at +4, offset +0x10, size +0x18) and the host keeps pool/offset/size in the side table; `BufferGetAddress`/`Map`/`Get*`/the flush procs read `buf_view`. |
| `4c1eb2a` (committed; was `370a508` before the rewrite) | **`tex32_fill` decodes the game-filled objects** — the game's arm32 nn::gfx code fills its own textures past the descriptor (its packaged and transient textures skip the Initialize proc): dimensions as u16s at +0x40, format as a u16 at +0x46, the target at +0x4a, the storage's pool at +0x28 and its offset at +0x2c. The formats validate against the host's own NVN table (0x34 = `D32_SFLOAT` — the 1920×1080 game-filled object is the depth buffer; 0x3f = `B10G11R11` — the 48×48 colour textures). |
| `ce367d8`, `e227da6`, `4dc8645` | docs/43 R19 updated at each step (the counts, the object map, the results). |

## 4. The arm32 object map (what the dumps established)

For a 0x80 texture object:

| range | owner | content |
|---|---|---|
| +0x00..+0x28 | **free** (zero on live objects and the game's copies alike) | the host's tag (+0x00, the serial's low word) |
| +0x28, +0x30/+0x34 | the game | guest pointers into its pools (the virtual pool's `0x8c608048` and offset `0x04b5fa00` seen at +0x28/+0x2c) |
| +0x40 | the game | dimensions as two u16s (`1920×1080`, `48×48` seen) |
| +0x46 | the game | format as a u16 (`0x34` = D32_SFLOAT, `0x3f` = B10G11R11 — both in the host's NVN table) |
| +0x4a | the game | the target (`1` = T2D) |
| +0x44..+0x5f | the game | levels/samples/flags and packed tile parameters |
| +0x7c | the game | a use counter the wrapper increments per call (the first tag attempt put the host's serial there and died — the counter is the game's) |

Three object kinds flow through the texture procs: **Initialized** ones (side-tabled, fully
working); **game-filled** ones (the arm32 driver fields, decoded by `tex32_fill` since
`4c1eb2a`); and **empty wrapper copies** (all zeros but the +0x7c counter — the game's own
nn::gfx wrappers passed to `TextureCompare` and once as a colour target; ~171 misses, the
one `a draw with no render target bound (1 colour slots, 0 with a texture)` fault at 0.89 s).
Their identity lives in the arm32 wrapper geometry this pass has not decoded.

*docs/46 (F2, F6): this map is not reliable as stated. The guard classed every `nvnTexture*` proc's r0 as a
texture, so most hits (965 `nvnTextureViewSetLevels`, 681 `nvnTextureViewSetDefaults`, 85
`nvnTexturePoolRegisterTexture`, 56 real texture procs) are views and pools; the 1920×1080 object `0x8f389434` was
only seen at `nvnTextureViewSetLevels`. "+0x00..+0x28 free" contradicts the code: the host writes the tag at
+0x00 (`tex.rs:89`) and, since `6594530`, the whole 0x80 object at Initialize (`tex.rs:472`), whose `TexDesc`
(+0x04..+0x2b) overlaps the game's pool pointer at +0x28 and kills the tag. The target at +0x4a is a u16. The
no-render-target fault is reported through a `Once`, so "the one fault" is one report, not one draw.*

## 5. Why the shape is wrong (the owner's stop call)

The per-field patching converges slowly because the **object bytes remain the game's to
write**: every host field placed in a guest-visible byte can be clobbered, and every copy
shape (memcpy'd, member-wise, fresh-filled) preserves a different subset of them. The landed
side tables work for the flows that pass through `Initialize`/`Set*` procs, but the game's
own wrappers (its packaged textures, its transient targets, its bind/compare handles) need
the host to reach them **through identity, not through bytes**.

**Ranked next steps:**

1. **Port nxnative's convention in full** (`docs/reference/arm32.md:60`): the objects are
   opaque host-side state reached through the 32-bit token/host-slot indirection — host
   bookkeeping **never in guest-visible bytes** (drop the tag at +0x00, the descriptor write
   at +0x04, and the arm32 field writes at +0x10/+0x18/+0x28..; keep the side tables as the
   only state), and explicit conversions **only** for the pointer-bearing records on the
   short list: `NVNshaderData` (done, abi32's `shader_data`), the render-target/view/buffer
   pointer arrays (done: `widen` for the colour array, the window builder; the depth pointers
   at `a41a470`), the virtual-map requests (done), and `ptrdiff_t*` outputs (done). The
   pointer-bearing guest structs that remain unconverted: the vertex-buffer arrays the game
   binds (`BindVertexBuffer` takes the address by value — fine; any `NVNbufferRange` arrays
   keep the arm32 stride).
2. **The empty wrappers**: resolve them through the token indirection (what the wrapper *is* —
   the game's handle to a host-registered object — not its bytes). This is the piece the
   in-place model cannot express and the likely last black-screen cause (the one colour slot
   with no texture).
3. **Then the remaining shift audit per kind** with the guard's dumps as the checklist —
   `win_t`'s texture array (the arm32 window's 4-byte pointers), `prog_t`'s `NVNshaderData`
   in-object writes, `ev_t`'s pointer — each verified against the dumps, converted only where
   the game's bytes reach.
4. **Then the picture**: the gate is the title screen captured non-black (`fullres` through
   the control socket, as in §6), then gameplay scenes (`scripts/play.py nsmbu` — the
   scenario exists with its route checks).

## 6. Evidence inventory

| path | what it proves |
|---|---|
| `build/play/20261211-nsmbu-guard/run3600.log` (=`fix7.log`) | the 3600-frame run: 235 draws/frame, 43 passes, 143 pipelines, replay 2.6/16.67 ms, audren 67.5 s, 13 threads, `window: closed` end |
| `build/play/20261211-nsmbu-guard/tex32i-run.log`, `fill-run.log`, `buf32-run.log` | the side-table runs: the misses 6368 → 191, the uploads resolving, frames to 8580, present 0.01 ms |
| `build/play/20261211-nsmbu-guard/dumps.txt` | the guard's before/after byte images (the arm32 object map, §4) |
| `build/play/20261211-nsmbu-guard/fault-run.log` | the named fault: `a draw with no render target bound (1 colour slots, 0 with a texture)` |
| `build/play/20261211-nsmbu-guard/*.png` | the black captures (title.png, tex32*.png, g*.png, f*.png — the fullres/window paths, all black) |
| `build/play/20261210-final/sonic_title_rendered.png` | Sonic (the 64-bit lane) rendering on macOS — the reference the 32-bit lane is walked toward |
| `build/play/20261211-moon/` | Moon's frames (the perf baseline ~26 fps) |
| `build/play/20261211-ultra/` | Ultra's boot/lang/next captures |
| `build/play/20261210-nsmbu/` | the earlier NSMBU runs (runs 4–15, pre-R19) |
| the game's `trace32.log` | the SVC/host-call trace (bounded at 20k lines; the run log carries the exit summary) |

The launch helper `build/play/20261211-nsmbu-guard/run.sh` (waits for the build's `.app.tmp`
swap, relaunches while the process sits below 50 MB — a launch that races the staging hangs
in exec at ~96 KB) and `daemon.py` (double-fork + the guard/wait-acct env) are the way to run
it: `run.sh <name>.log`, then `fullres <path>` / `shot <path>` through
`/tmp/nxrs_ctl_<pid>`.

## 7. Everything else still open (unchanged from the standing mandate)

- **Movies** (Gate 2): VideoToolbox-first (H.264/AAC) + vendored dav1d + `macos-deps.sh`
  (VP9/opus) into `os/src/media`'s macOS module, wired into `services/movie.rs`. Gate:
  Sonic's intro decodes, `_p1.app` proceeds.
- **Sonic gameplay** (Gate 3): "PRESS ANY BUTTON" → intro → `_p1.app` → gameplay scenes,
  captured. Reference: `20261210-final/sonic_title_rendered.png`.
- **Performance** (Gate 4): Moon ~26 fps and Sonic pool prep ~57 ms/frame baselines stand;
  NSMBU's replay CPU side is measured (2.6 of 16.67 ms) — the GPU/present side confirmed
  small here too (GPU 1.4–2.4 ms, present 0.01 ms). The suspect (UAB descriptor pool churn)
  is unexamined.
- **dmsh_xlate provenance** (R18): the pinned nxnative source is still not on this machine —
  the local export (2026-11-14) predates its A32 NVN work, which is why the arm32 record
  decode has no reference implementation to port; the rebuild-from-pinned-checkout owner
  decision stands. *(docs/46: "predates its A32 NVN work" is misleading — no A32 NVN code exists in nxnative at
  all (`aarch32-plan.md:93` "Missing"); its A32 files were added locally 2026-12-02/03, partly ported from nxrs.)*
- docs/43 R16–R18 (the descriptor limits, the guest-memory reads, the shader toolchain) are
  resolved there and were not touched this session.

## 8. Method notes for the next wave

- The object guard (`NXGFX_A32_GUARD=1` + `NXGFX_A32_GUARD_DUMP`) is the ground truth for
  every layout question: run once per change, read the per-kind/per-offset first-change list
  and the before/after dumps, and let each finding correct the design (nxnative's
  AARCH32-PLAN rule).
- The macOS crash reports (`~/Library/Logs/DiagnosticReports/*.ips`) carry the guest's
  faulting frame and registers — they named the cross-page bug when the log could not.
- `sample <pid> 3` on a hung process resolves the generated C frames (`f_00B14574`) and the
  host frames in one tree; `NXRS_WAIT_ACCT=1` says which thread spins.
- The guest-only stall watch (this session, `run.rs`) names a thread's pc/lr after 3 s of
  guest-only execution — the spin diagnosis without a sampler.
- Every diagnosis here came from evidence first (crash reports, samples, dumps) and the fix
  second; the same order is the fastest route through the remaining records.
