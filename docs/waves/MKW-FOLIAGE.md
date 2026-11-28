# MKW-FOLIAGE — Mario Kart World foliage not drawn since the pop-in fix (issue M8)

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-mkwfoliage`,
branch `mkwfoliage` (base `gameplay-harness` `fb9196c`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart
World only, GPU 1 (`--env NXGFX_GPU=1`). Deadline 5 h.

Owner (2026-11-28, main build relinked 14:24 with MKW-FLICK merged): no pop-in, FPS steady, but some foliage is not
drawn at all. MKW-FLICK's own report: "fewer shrubs on the sand slopes" after its fix, read then as extras that were
other kinds' instances.

## What is known before any run

- nxrs's instance rule is the same as mkw-recomp's: the translator writes the VS `InstanceId` as
  `InstanceIndex - BaseInstance` (mkw-recomp `sm86/translate/glsl/mem.py`), and `spvfix::draw_params` makes a VS read of
  c0 0x644 the `BaseInstance` built-in (mkw-recomp `core.py` `const`: `uint(gl_BaseInstance)`, VS only, not task/mesh).
  MKW's 139 readers: 65 compute `InstanceIndex - BaseInstance + c0[0x644]` (the shrub shader `def3f05b1930ac56`), 74
  read c0 0x644 with no instance built-in at all (the base instance used as an index, `16 + c0[0x644]` and similar).
- Direct draws pass the draw's `base_instance` as Vulkan's `firstInstance` (`exec::draw`, `draw_idx`); indirect records
  are copied whole by the clamp. The device does **not** enable `drawIndirectFirstInstance` (`device.rs`), so a
  non-zero `firstInstance` in an indirect record is outside the Vulkan contract (NVIDIA honours it: MKW-FLICK's change
  had an effect).
- mkw-recomp splits the first-invocation reset of only **four** programs, only literal-constant stores, only **direct**
  dispatches of the shape its test covers (`first_store.py`, `vk_exec_ops.c first_store_pre`). nxrs's MKW-FLICK
  extended `spvfix::first_store` to 11 programs: stores of preamble values, `-lid == wg << k` tests, three-axis
  conjunctions, and indirect dispatches.

## Plan

1. Pictures first: name the missing objects at fixed spots from MKW-FLICK's span frames before (`span_b1`, 284-298 s)
   and after (`span_g1`), and the pop sheets (`-102338-s2-fix1-pop` vs `-140751-fl-fix2-pop2`).
2. Isolate (diagnostic runs, current library build = main with MKW-FLICK): span 284-298 with the build as is, with
   `NXGFX_FIRST_STORE=0`, and with `NXGFX_DRAW_PARAMS=0`; the same spots compared. `NXGFX_INDIRECT_LOG` for the
   foliage draws' instance counts / base instances when the pictures point at (a).
3. Fix the cause in source (`spvfix.rs` / `exec.rs` / `device.rs` as the evidence says), with a test that fails without
   the fix.
4. Relink from this worktree's `dist`; after: `mkw-pop --faults`, `mkw`, a span run counting pops; side-by-side crops of
   the same spots before MKW-FLICK, after it, after this fix.

## Files expected

- `src/graphics/src/vk/spvfix.rs` and/or `src/graphics/src/vk/exec.rs`, `src/graphics/src/vk/shader.rs`
- `src/graphics/src/vk/device.rs` (only if the indirect first-instance feature is part of the cause)
- `docs/env_switches.tsv` only if a switch's text changes
- this document

## Results

**Outcome: neither MKW-FLICK change drops foliage the game selects to draw. No engine source change.** The shrubs that
are gone were shrub meshes the old rule drew at other kinds' places (60 % of the shrubs drawn before MKW-FLICK). M8
stays open for the owner to point at a place; see Questions.

All runs on the library build relinked 14:24 from main (= base `fb9196c`), GPU 1, worktree `build/play/`. Machine
shared throughout: other sessions' cargo/clang builds, an nxrs-build and Pokemon Moon running at 15:00.

### 1. The instance rule (candidate a) is right

- MKW's 139 vertex shaders that read c0 0x644: 65 as `InstanceIndex - BaseInstance + c0[0x644]` (the translator's
  `InstanceId`), 74 read the word with no instance built-in at all. After `draw_params` the first form is
  `InstanceIndex`, the second the draw's base instance. **No fragment, task or mesh shader of MKW reads the word** (0 of
  7,329 disassembled), so no stage still reads the CPU's 0.
- The same rule in all three references: mkw-recomp (`core.py` `const`: VS c0 0x644 = `gl_BaseInstance`; `mem.py`
  `InstanceId` = `gl_InstanceIndex - gl_BaseInstance`), nxnative (`docs/reference/shaders.md`, "The base instance of
  indirect draws comes from Metal": `c0[100].y` = `[[base_instance]]`), Ryujinx (`DrawParametersReplace`).
- Direct draws: `exec::draw` / `draw_idx` pass the NVN call's base instance as `firstInstance` (`DrawArraysInstanced`,
  `DrawElementsInstanced`); unchanged values for the 19 direct-drawn c0-only shaders. Indirect records are copied
  whole by the clamp (word 4 untouched); MKW issues no multi-draws.
- **Coverage of the culled list** (scratchpad `cover.py` over every indirect scenery draw's record, per frame): each
  kind/LOD record owns `[firstInstance, +instanceCount)` of the frame's list.

  | log (scratchpad) | frames | slots | new rule: slots no draw reads | old rule `[0, n)`: never drawn / drawn by 2+ kinds' meshes |
  |---|---|---|---|---|
  | MKW-FLICK `indlog3` (driving, 284-294 s) | 71 | 7,868 | **0** | 3,712 / 1,115 |
  | `ind_still_diag3_main` (`-154648-fo-diag3-ind-still`, start line) | 125 | 14,750 | **0** | 10,500 / 3,625 |

  Every record is drawn twice, by a depth pre-pass program and by a colour program (e.g. shrub `58b6435d3b9c6feb` and
  `def3f05b1930ac56` / `cb0bfd018d46e25c`), so every slot the culling fills reaches a colour pass.
- What the old rule drew with the shrub mesh (`indlog3`, 71 frames, 4,156 shrub-mesh instances): **1,657 at shrub
  places (40 %), 533 at grass-tuft places** (kinds `7303d6aa2c36a66a` / `875bafcef267f262`, 12 indices: crossed
  quads), **1,966 at other kinds' places**. The rows of bushes along fences and ledges before MKW-FLICK were these;
  now the tufts and other kinds are drawn there with their own meshes, and the shrubs at the shrubs' own places.

### 2. The first-store split (candidate b) adds instances, it does not lose them

Same still view (`mkw-still`, below), indirect logs 280-284 s:

| run | split | culling input list (`e04783bda5a52269` s0 word 0) | culled list | slots no draw covers |
|---|---|---|---|---|
| `20261128-154648-fo-diag3-ind-still` | on | 690 | 118 | 0 in 125 frames |
| `20261128-155142-fo-diag3-indfs0-still` | `NXGFX_FIRST_STORE=0` | 690 | 117 | **47 in 119 frames** (the reset race), the grass kind 28 instances instead of 29 |

Span pictures agree: `-151153-fo-diag-fs0-span` (split off) shows no shrubs on the far ledges either, like
`-150611-fo-diag-main-span`. MKW-FLICK's additions that run per frame: only `0823b08c2027a38d` (indirect), whose record
`[2 2 z]` is written by `9d65b36d2c14177f` (split since MKW-TEXLIFE; `-155957-fo-diag-watch` bindings); z is 0 while
driving and 1 at the start line in both modes.

### 3. Pictures

- `docs/images/mkw-foliage/matched-before-after.png`: MKW-FLICK's span frames before (`span_b1`, run
  `-122819-fl-base-span1`) and after (`span_g1`, `-134257-fl-fix2-span1`) paired by the closest view (scratchpad
  `match.py`, scene region, HUD masked): 10270/13183 and 10264/13177 (tunnel exit: no shrubs before, small tufts after),
  10193/13105 (steel road: the cactus and its shrub in both). The views that differ are the wide ones over far ledges,
  where the old rule's shrub meshes stood at other kinds' places and flickered as the culling's order changed.
- No exactly repeatable view between runs: span seconds drift with FPS and items, the opening's shots too, and the
  new `mkw-still` holds the camera within a run but the menus' pace decides how far the start-line A presses move the
  kart (`-152838-fo-diag-main-still` stopped at the start gate, `-153334-fo-diag-dp0-still` at the first turn).

### Built

- `scripts/scenarios.toml` `[mkw-still]`: as `mkw` to the race, then no driving; shots every 2 s of a held camera
  (the indirect-log A/B above). Harness checks pass (`py -m unittest scripts.test_play`, 13 OK).
- No engine source change: no defect found in either suspected change; the brief forbids reverting a correct fix.

### Tests

`cargo test --release -p graphics --lib`: 343 passed, 8 ignored (the base; no graphics change, so no new
failing-before test). MKW-FLICK's `draw_params_tests` already pin the rule.

### Side findings (issue-list rows, suspected)

- The device does not enable `drawIndirectFirstInstance` (`device.rs` `en_base`), yet MKW's indirect records carry
  non-zero `firstInstance` (Vulkan: must be 0 without the feature). NVIDIA honours it (MKW-FLICK's change had its
  effect); another driver may read 0 and bring the pop-in back. Enabling the queried feature is the fix; no visible
  change on this machine, so not made here.
- Two quad kinds (6 indices) never get an instance in any log, before or after MKW-FLICK: `a4fbd548709aefdc` /
  `fb5fe7700661783f` (filled by `0823b08c2027a38d`, whose appends are gated on a value >= 0.01 and stay 0 even when it
  runs) and `1a4feb8f91d876d9` / `f71e1bf32acb95bb` (`e8b67edbc1c57f9d`'s dispatch is `[2 2 0]` every frame). What they
  draw is not known (2D-array textures; could be decals, not foliage). The shrub kind's LOD1-3 also never get an
  instance while other kinds' lower LODs do.

## Unproven / next

- Whether the owner's "foliage not drawn" is the removed shrub meshes (this report's reading) or a place this wave's
  runs did not reach. Next: the owner's picture or place, then the same `mkw-still`-style held view there.
- The two zero-instance quad kinds and the shrub kind's unused far LODs (side findings): whether the real game draws
  them on Mario Bros. Circuit.
