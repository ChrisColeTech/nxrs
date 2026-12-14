# SXSG-VIS: skinned characters are not drawn on the Mac

Base `dcf4a61` (`macos`), branch `SXSG-VIS`, both SXSG programs, Mac GPU 0. Started 13 Dec 21:47, five hours.
87 GiB free at intake. Ledger SXSG2 (characters) and SXSG3 (Shadow route underruns).

## Where W3 left it

The character draws are issued with full buffers and finite world, bones, view and projection. Nothing is
rasterized, with depth, stencil and culling off or with a magenta pixel shader; a model-position vertex shader
shows the silhouette. The vertex shaders draw correctly on the title screen.

## Plan

1. Capture a White Space frame (`NXGFX_CAPTURE`) from the W3 merged app clone, with copied saves in an isolated
   home, and replay it here with `nxgfx-replay`, so the failing draw can be measured without the game.
2. At the failing draw, read what the vertex shader is given (attribute formats, streams, vertex data, constant
   banks) and evaluate the intermediate skinned position; compare with the same shader's working title draw.
3. Correct the translation or binding at its cause. A test in the changed crate that fails before the change.
4. Relink an APFS clone of the merged app (installed app untouched), run `sonic-mac` and `shadow-mac`, view White
   Space and the ARK prologue.
5. Shadow: first game-written progress save, full exit, restore into a fresh scratch home, Continue, movement.
6. `shadow-mac` underruns once on a quiet machine if one is available.

## Cause (23:20)

Not the shader translation. The engine bound the buffer for attributes the game leaves unset at the device's
highest vertex binding, 30 on MoltenVK. MoltenVK places vertex binding `b` in Metal buffer `30 - b`, so that buffer
went into Metal buffer 0, where the vertex stage's descriptor argument buffer is. When it was bound after the set,
every constant bank the vertex shader read was null: position collapsed to zero and nothing was rasterized. The
character shaders leave attributes 2 to 4 unset, which is why they were hit; the title screen's emblem was too.

Evidence, in order:

- CPU evaluation of the vertex SPIR-V on the dumped White Space draws gives on-screen positions, where Sonic's
  shadow is (`vis-gpu` run: GPU buffer contents also equal guest memory).
- A patched shader that places the model silhouette by uniform values showed `c3`, `c4` and `c6` all read as zero.
- Metal shader validation (`MTL_SHADER_VALIDATION=1`) reported vertex functions loading from GPU addresses 0x10 and
  0x20, a null constant-bank pointer.
- Ruled out on the way: pool upload (`NXGFX_POOL=host`), Metal fast math, descriptor pool sizing.

Fix: `zero_binding` in `src/graphics/src/vk/exec.rs` uses binding 16, the first past the sixteen NVN streams. Its
test failed with the old value (`Metal buffer 0 is a descriptor buffer's`). Game result: `20261213-231407-vis-fix`,
Sonic standing in White Space and both Sonics back in the title emblem.

Seen, not addressed here: the palm crowns and flowers in White Space have black triangles, unchanged by the fix.

## Routes with the fix (lightly loaded machine, load average 3 to 6)

The fault hid more than characters: any vertex shader reading an unset attribute drew nothing.

- `shadow-mac` `20261213-233227-vis-shadow-mac`: 37/37, normal exit. The ARK road, station and Shadow are drawn;
  earlier runs showed the rail and lights in empty space. 4 underruns, 1.1 s slowed (SXSG3: 10 before the W3
  merge, 16 / 48 / 45 after). `09-ledge` reads off route (0.658) because its reference was captured with the
  fault, so the 23.9 FPS is not comparable with earlier figures.
- `sonic-mac` `20261213-232257-vis-sonic-mac`: 43/43, Sonic in the movies and Green Hill, the sky no longer
  black. 30.3 FPS (5% low 27.0), 0 underruns. `16-run_2` reads off route (0.318 against 0.3), same reason.
- Both references in `scripts/checkpoints.json` need re-capturing from a fixed run.
- Release tests of `graphics`: all passed.

## Final build (`6508eca` engine, 14 Dec)

- Sonic Continue, `20261214-004825-vis-continue`: the W3 game-written save loads (slot 1, 15:27), Sonic stands in
  White Space, runs right and left and jumps, visible in every gameplay shot. 0 underruns.
- **Shadow save: not obtained.** Two sessions driven over the control socket (`20261213-234156-vis-shadow-progress`,
  `20261214-001723-vis-long2`) played about eight minutes of the prologue with Shadow visible: rails, homing
  attacks, the springs, Chaos Control past the rolling drums, the hook lift. Both stayed in the prologue stage; the
  last one kept falling at the second drum gap. The game wrote only `system/systemdata` (hash `32946f1242f8...`,
  the same as the seed), so there is no progress save to restore and Continue. A person with a controller on a
  copied home is still the way to get it. No engine fault was seen that stops the stage.

Expected files: this record, `src/graphics/src/vk/*` (or `src/shaders/src/*`) at the cause, their tests, and
scenario lines only if the Shadow route needs one.
