# 46 — Consolidated fix plan (2026-12-11)

This doc comes from a review of docs 40–45 against the code on `macos` (HEAD `d560f4b`), the
git history, the evidence under `build/play/20261211-nsmbu-guard/`, and the nxnative-main
checkout. It **supersedes the next-step sections** of 42, 43 (R19), 44 (§5–§6) and 45 (the
phases). Those docs stay as history, but §4 lists the corrections they need. Work items carry
IDs **F1–F21**, and each one has a gate that can be checked.

## 1. What the review changed

1. **The black-screen root cause named in 44 §2 and 45 §2.1 is not established.**
   - The same in-place 64-bit NVN record design rendered NSMBU on Windows: title, file
     select, the opening, and Acorn Plains-1 at 59.7 fps (`docs/waves/A32-W8.md:114-130`,
     merge `4d527d9`, routes in `scripts/scenarios.toml:705-712`).
   - On macOS the picture was black *before* the side-table commits (the R19 3600-frame run
     at the `eb435b4` era).
   - The real difference between the lanes is that macOS uses the **backed** 32-bit map
     (BACKING = `0x7000000000`); Windows/Linux use the identity map. So the cause is
     specific to macOS and the backed map, and it is still open.
2. **Most of the guard's "texture" evidence comes from other object types.**
   - `guarded_kind` (`src/os/src/boot32.rs:96`) classifies any proc with the
     `starts_with("nvnTexture")` prefix as `NVNtexture`. That includes `nvnTextureView*` (a
     16-byte view) and `nvnTexturePool*`.
   - The hits in `build/play/20261211-nsmbu-guard/*.log` break down as:
     `nvnTextureViewSetLevels` 965, `nvnTextureViewSetDefaults` 681,
     `nvnTexturePoolRegisterTexture` 85, and only 56 from a real texture proc.
   - The "game-filled D32 depth texture" at `0x8f389434` was only ever seen at
     `nvnTextureViewSetLevels`.
   - The object map in 44 §4, the `tex32_fill` decode, and 45's phases all rest on this
     evidence.
3. **nxnative does not follow the "side-table only" rule** that 44 §5 and 45 credit to it.
   - It keeps records in place and corrects their layouts (`nvn_obj.h:2`;
     `aarch32-plan.md:189,204,436`).
   - It has no NVN ABI32, token, host-slot or guard implementation
     (`aarch32-plan.md:93`: "Missing").
   - Its A32 files were added locally on 2026-12-02/03 and are partly ports of nxrs
     (`hle32.c:2`, `hle_a32rt.c:4`, `translate.py:2-3`).
   - Side-table-only may still be the right choice, but it is **nxrs's own decision**. It
     is not a port, so it needs its own justification (F7).
4. **The headline numbers are not comparable between runs.**
   - `red_once` prints once per object address, so the miss count grows with run length
     (231 → 274 → 315 → 191 across the logs).
   - The "no render target bound" fault goes through a `std::sync::Once`
     (`exec.rs:3474`), so its rate is unknown.
5. **Three cited hashes no longer exist on any branch.** A rewrite replaced them:
   `370a508` → `4c1eb2a`, `ed1dabd` → `ce367d8`, `7ea598d` → `7b35da5`.

## 2. Work items

### P0 — the A32 black screen on macOS (do these in this order)

**F1 — Locate the cause: backed map or identity map.** Do this first, before any record
rewrite.
- **Do:** add a debug switch that backs the 32-bit space off-identity on Linux, then run
  NSMBU on Linux once identity and once backed. If Linux is not practical, diff the first 300
  frames' pass, draw and texture lists between a Windows identity run and a macOS run.
- **Suspect:** a host pointer (high word `0x70`) stored in a guest-visible object, or a
  4-byte guest pointer that the host reads as 8 bytes and that only works under identity.
- **Gate:** backed is black and identity renders (or the reverse), and the first diverging
  record or pointer is named in this doc.

**F2 — Fix the guard's object-kind classification and add a host-write audit.**
- **Do:**
  - Classify by proc family plus which argument is the object.
  - Add the kinds `NVNtextureView` (16 B), `NVNtexturePool` and `NVNsamplerPool`.
  - Add `NXGFX_A32_GUARD=hostwrite`: snapshot the object before each host call and diff it
    after. Today's guard diffs bytes *between* host calls, so it cannot see host writes
    (`boot32.rs:82-85`).
- **Gate:**
  - Re-run the dump. `NVNtexture` hits appear only at `nvnTexture*` procs that take a
    texture.
  - Rewrite the object map in 44 §4 from the new dumps (texture, view and pool, separately).

**F3 — Count per frame, not once per process.**
- **Do:**
  - Add per-frame counters for draws with no render target, record misses, Compare misses
    and ambiguous "descriptor-matched … took the earliest" matches.
  - Replace the `Once` at `exec.rs:3474` and `red_once` with these counters, and add them
    to the run report.
  - Take a pass dump on the title screen (`NXGFX_DUMP_AT_S`, `NXGFX_PASS_RING`).
- **Gate:** the run report shows the per-frame counts, and the pass dump answers one
  question: do any passes write non-black texels? That separates "draws produce nothing"
  from "present/capture shows the wrong image".

**F4 — Fix the stale cache in `tex32_fill`.**
- **Bug:**
  - `tex32_fill` calls `tex32_put` (`tex.rs:226`) for game-filled objects and byte copies.
    Each entry is keyed by address, gets a new serial, and is never finalized.
  - `tex32_get` runs first (`tex.rs:138`). So a stack copy at a reused address gets the
    stale texture, and the host images leak.
- **Do:** resolve copies and game-filled objects per call, with no `tex32_put`. If you keep
  a cache, key it by address plus content and invalidate it.
- **Gate:** a unit test reuses one stack address for two different textures and gets the
  second texture back; the host-image (HOW) counters balance over a 600-frame run.

**F5 — Fix the target width in `tex32_fill`.**
- **Bug:** `tex.rs:186` reads the target at +0x4a as a u32. The field is a u16: the dumps
  show `01 00 00 02`, which today reads as `0x02000001` and only falls back to T2D by
  accident.
- **Gate:** a unit test decodes the dump bytes to T2D because the u16 is read correctly,
  not through the fallback.

**F6 — Stop the full-object overwrite at Initialize.**
- **Bug:**
  - `tex.rs:472` (`*(t as *mut tex_t) = tex_t { d, ..zeroed() }`) zeroes the game's
    +0x2c..+0x7f, including the +0x7c counter.
  - It also kills the tag that `tex32_put` wrote at +0x00 (`tex.rs:89`), so the tag path
    described in 44:54 and 45:69 is dead.
  - `TexDesc` is 0x28 bytes and is written at +0x04, so `pkg_layout` lands on the game's
    pool pointer at +0x28.
- **Do:** write only the bytes that F2's evidence shows the host owns. If F7 picks side
  tables only, write none.
- **Depends on:** F1, F2.
- **Gate:** F2's host-write audit shows no host writes outside the agreed bytes, and
  `pkg_layout` is never read from guest bytes on the backed lane.

**F7 — Decide the record convention (in place or side tables), as nxrs's own decision.**
- **Do:**
  - Record the choice in `docs/DECISIONS.md`, with F1's result as its justification.
  - Apply it to every record: tex, buf, win (`tex[4]`), prog (`sd`), ev (`val`),
    **`view_t`** (dropped by 44 and 45 although 43 R19 planned it), the **builders** (the
    `tb(b).d` descriptor and the 8-byte host pointer `SetDevice` writes at +0x00,
    `tex.rs:322-345`), and the `NVNbufferRange` arrays.
- **Depends on:** F1, F2, F6.
- **Gate:**
  - Per record, the host-write audit is clean.
  - 235 draws, 43 passes and 143 pipelines per frame still hold.
  - **NSMBU on Windows/Linux identity still passes `play.py nsmbu`.** This regression gate
    is new.
  - Settle 45's internal contradiction: 45:172 says it "deletes two-mode", while 45:314
    and 45:357 say "A32-lane only".

**F8 — Decode the arm32 `nn::gfx` wrapper layout.**
- **Why:** the empty wrappers are all-zero objects the host never saw, so no token or
  registry can resolve them. Their layout has to be decoded.
- **Do:** disassemble the sdk module's `nn::gfx::TextureImpl` and `ColorTargetViewImpl`
  accessors. The guard lines' callers (lr `0x00b1ad74`, `0x00b16998`) are the way in.
- **Depends on:** F2.
- **Gate:** a table mapping wrapper offsets to NVN objects or views, confirmed by F3's
  counter for draws with no render target falling to 0 per frame.

**F9 — Get a non-black picture.**
- **Depends on:** F7, F8, F12.
- **Gate:** `title.png` is non-black through both `fullres` and `shot`, and the
  `nsmbu.checks` route references (title, after_start, map, course) pass on macOS.

### P1 — A32 hygiene (45 rows 5 and 6 hold up on their own)

**F10 — One `guest_span(a, len, writable)` choke point for guest memory.**
- **Gate:** the existing cross-page (`run.rs:791,969`) and sync-SVC tests pass, and a new
  test shows that a span crossing into an unmapped region is refused.

**F11 — A separate Switch32 ABI number.**
- **Gate:** a library built against a stale ABI number is refused, and the error names it.

### P1 — macOS lane infrastructure

**F12 — `play.py` on macOS (43 C16).**
- **Do:**
  - Use the AF_UNIX socket `/tmp/nxrs_ctl_<pid>` instead of the hard-coded Windows pipe
    (`play.py:125`).
  - Use `killpg` instead of `taskkill` (`:75`).
  - Use the `.app/Contents/MacOS/…` path instead of `.exe` (`:190`).
- **Gate:** `python3 scripts/play.py smoke --exe <app>` finishes with two shots. F9 depends
  on this.

**F13 — Movies (Gate 2).**
- **Do:** VideoToolbox H.264/AAC first, then dav1d and VP9/opus. `media/macos.rs:1-25`
  currently refuses by name.
- **Gate:** Sonic's intro decodes and `_p1.app` proceeds.

**F14 — Sonic gameplay (Gate 3).**
- **Depends on:** F13.
- **Gate:** captures from "PRESS ANY BUTTON" through gameplay match the references.

**F15 — Input (E-M9).**
- **Do:** implement the GameController/IOHID path. `xinput.rs:475-487` and
  `hidio.rs:508-524` are empty stubs.
- **Gate:** a pad shows as connected, and the input test drives a menu.

**F16 — Performance (Gate 4).**
- **Baselines:** Moon about 26 fps; Sonic's pool prep about 57 ms per frame. The
  update-after-bind descriptor-pool churn is the unexamined suspect.
- **Gate:** a profiled run accounts for the frame time, using the per-frame columns.

**F17 — Write-watch phase 2 (E-M6).**
- **Do:** implement it; `macos.rs:519` and `:535` are no-ops today.
- **Gate:** Sonic's frame time matches use-sync.

**F18 — Stop logging CPU pinning that never happens.**
- **Bug:** `macos.rs:515` makes `limit_cpus` return `true`, so `boot.rs:149-152` logs
  "host CPUs limited to N" although nothing is pinned.
- **Do:** return `false` and log "unsupported/unpinned", per 43 C4.
- **Gate:** the boot log on macOS says the CPUs were not pinned.

### P2 — release and housekeeping

**F19 — Packaging, CI and release.**
- **Do:**
  - Let `package_engine.py` accept macOS arm64 (`:68-69,79-84`).
  - Drop `spirv-val` from `build_macos.sh:6,47` (the tool was removed in `e79694f`).
  - Bundle the Vulkan loader, the MoltenVK ICD and the ICD JSON, and stop depending on the
    Homebrew paths (`device.rs:214-237`).
  - Set a deployment floor (the binaries report minos 11.0; owner Q-M1).
  - Add a macOS runner to `ci.yml`, `launcher.yml` and `release.yml`.
- **Gate:** a clean checkout produces a populated `dist/nxrs/nxrs-engine/` (including
  `libnxfront3ds.a`), the launcher's L-M4 install gate passes from it, and CI builds it.

**F20 — Register the env switches and fix the stale hashes in the docs.**
- **Do:**
  - Add `NXGFX_VULKAN_LIB`, `NXGFX_A32_GUARD`, `NXGFX_A32_GUARD_DUMP` and F2's
    `hostwrite` mode to `docs/env_switches.tsv`.
  - Add the macOS rows to `docs/INTERFACES.md` and `PORT_MAP.tsv` (D-M11).
  - Replace the dead hashes in 43 and 44 (§1.5).
- **Gate:** `git cat-file -e` succeeds for every hash cited in docs 40–46, and every
  `NXGFX_`/`NXRS_` switch found by grep is in the table.

**F21 — R18 provenance.**
- **Do:** rebuild `dmsh_xlate` from `DMSH_COMMIT 7ebb76e` once that checkout is available.
  Doc 45 claims to resolve R18; it does not.

## 3. Order of work

```
F1 ─┐
F2 ─┼─> F6 ─> F7 ─┐
F3 ─┘      F8 ────┼─> F9
F4, F5 (any time) │
F12 ──────────────┘
F13 ─> F14 ;  F15, F16, F17, F18 independent ;  F10, F11, F19–F21 any time
```

Start F1–F5 and F12 in parallel. **Do not start 45's Phase A deletions until F1, F2 and F7
are done.** Phase A removes the `tex32_fill`/`tex32_copy` resolution and has no replacement
for identifying game-created objects. Its gate, "zero host ranges in the guard", cannot be
measured until F2 adds the host-write audit.

## 4. Corrections the old docs need

Apply these as short "superseded by 46" notes, not rewrites.

### Doc 40
- **Fibers:** 40:28, 86-87, 154 and R4 (40:352) say fibers use `swapcontext`/`ucontext`.
  The code uses the custom asm `nxrt_ctx_switch` (`fiber.rs:416,522`).
- **Base hash:** doc 40 cites `2153924d` correctly, as psxrs's `origin/main`. Docs 41:3 and
  42:8 misuse it as nxrs's base; the nxrs base is `d0849db`.
- **Vulkan requirements:** `vertex_input_dynamic_state` is optional (`device.rs:439`); the
  eds3 blend trio has a fallback (`device.rs:555`); MoltenVK, not KosmicKrisp, is what was
  measured and what runs.
- **Output layout:** the game output is `<name>.app/Contents/MacOS/…`, ad-hoc signed
  (`pipeline.rs:2409-2471`), not a flat binary plus dylib.
- **Signing:** 43 C12 is right; the launcher never loads the game's code library.
- **D-M1 scope:** the 3DS and A32 lanes were ported after all (`dac8243`, `19ebf88`,
  `35abe97`).
- **Status:** E-M1/2/3/4/5/7/12/13 are done in code.

### Doc 41
- Every E-M row is still `plan`. Point the ledger to 43's P2-M rows.
- D-M5: the output is an `.app`.
- D-M6 / Q-M2: answered by measurement, MoltenVK.
- D-M8: the code relies on `VM_FLAGS_FIXED` failing on collision (`macos.rs:250-257`), not
  a `mach_vm_region` pre-check.
- D-M9: `build_macos.sh` is a second producer.
- rfd is 0.18, not 0.37 (`launcher/Cargo.toml:33`).
- Q-M5: closed (L-M6 is done).

### Doc 42
- Drop `tools/spirv-val` (removed in `e79694f`).
- Step 2 was never re-run, so the L-M4 gate is unverified.
- Restore the lost §5 traps from `git show 68f4ad0:docs/42-MACOS-HANDOFF.md`: the
  `#[cfg(unix)]`/pidfd trap, `kinfo_proc`, `with_decorations(cfg!(windows))`, and "don't
  build the launcher from the repo root".

### Doc 43
- R19's object head contradicts itself (head "free" against the descriptor at
  +0x04..+0x2b).
- R19's `view_t` and builder items move to F7.
- R5: the same ucontext error as doc 40.
- C15: Part 1 named the root `PORT_MAP.tsv`, not `docs/PORT_MAP.tsv`.
- R9: closed (`ctl.rs:22-29` falls back to `/tmp/nxrs_ctl_<pid>` on macOS).
- R18: still open (F21).
- The `19ebf88` subject claims gameplay; its body says the game only boots to `nnMain`.

### Doc 44
- §1 and §2's hashes, per §1.5 above. 44:57 is no longer "WIP".
- §2: the root cause is unproven (F1).
- §4: the map mixes object types, and "+0x00..+0x28 free" contradicts `tex.rs:89,472`.
- §5: the convention is not nxnative's.
- §7: nxnative-main has no A32 NVN code, so "predates its A32 work" is misleading.

### Doc 45
- The premise and provenance about nxnative, per §1.3 above.
- "The pinned checkout" contradicts 43 R18.
- `translate.py` lowers scalar VFP and FP-ARMv8 (`translate.py:1136+`); its docstring is
  stale. Not porting it is still right.
- `dm_a32_query_memory` is a hard-coded approximation, not a reference for boundary tests.
- Wrong line cites:
  - `aarch32-plan.md`: `:202-203` and `:203` are `:204`; `:435-436` is `:436`; `:444`
    (takeovers) is `:526` or `:288`.
  - `hle_nvn.c` is at `dm/gfx/nvn/`, not `dm/host`; the top-5 line is at `:2666-2670`.
  - nxrs `svc.rs:159-170` is `:151-152`, and row 12's "pointer switch" does not exist.
- §2.7: nxrs already has `env_switches.tsv`; the A32 rows are what is missing.
- The Phase A gate cannot be measured until F2 exists.

## 5. Not verified

- The test pass counts in 41.
- The RSS gate for decommit.
- Audio (E-M8) on macOS.
- Whether Windows NSMBU still renders at the current HEAD. The side-table code is gated on
  `backed()`, so it should, but F7's regression gate is what would confirm it.
- The minimum macOS version of clang-built game dylibs.
- `pkg_layout`/+0x28: F6 confirms it with the host-write audit.

## 6. Owner decisions (2026-12-11)

D1–D5 are recorded in `docs/DECISIONS.md` §11.
- **F7 is decided:** records stay in place, and host-only data goes in serial-keyed tables.
- **F1 is reframed.** An identity map is impossible for native arm64. Two tests replace it:
  - **Test A:** a debug switch that zeroes the high word of host values the game can see. The sites are the
    8-byte `SetDevice` stores at `tex.rs:338,691`, `pool.rs:217,287`, `queue.rs:27`, `window.rs:144` and
    `prog2.rs:73`, and the GPU addresses at `pool.rs:262-270,332-335` and `tex.rs:549+`.
  - **Test B:** an x86_64 build under Rosetta with shadPS4's link recipe.
- **F8 is unblocked.** The call sites are in `main`, not the sdk. The tools are capstone and
  `llvm-objdump --triple=armv7a`, over `main.patched.bin`. The first decode places the wrapper's
  `NVNtextureView` at +0x130.
- **F21 is unblocked.** The source is `github.com/seedds/nxnative` at `7ebb76e`, which `ci.yml:164-170`
  already fetches.
- **Every macOS merge is validated on both Sonic and NSMBU** (DECISIONS §11).
