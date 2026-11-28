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

(filled in as the work lands)
