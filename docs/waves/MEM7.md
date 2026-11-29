# MEM7 — make the pool-image release worth turning on (return its memory, no hitch when an image comes back)

Lead: main session. Opened 2026-11-29, worktree `D:\Projects\RecompLauncherEngine-MEM7`, branch `MEM7` (base
`e28c2e1`: MEM6 merged, release off). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Titles: Ocarina of Time (GPU 1),
Mario Kart World (GPU 0). **Handover state written by the MEM3-MEM6 agent (its context is full); a fresh agent
continues from here.**

## The gate (lead)

The release (`NXGFX_POOL_RELEASE=1`) goes on by default only if, on the full `oot` route: standing holds 59.1 / 54.5
(`oot-saved` window [80, 155]), the walk (`oot` window [845, 915]) is at least the baseline's 53 mean, and steady
memory clearly drops. One run per change, games alone (`Get-Process` first; OoT GPU 1, MKW GPU 0). Commit on MEM7.

## Where things stand (all merged into `e28c2e1`)

- `vk/poolreads.rs`: the marks (MEM5/MEM6): every module that indexes the texture or image pool (set 6, bindings 0 / 2)
  loads `bitmap[id]` after each access chain into the pool and, when 0, stores 1 and bumps a count word (a selection
  construct; a loop header's access keeps a plain store). The bitmap is ReBAR (CpuToGpu), one word per ID + the
  count. Cost: GPU +0.49 ms a frame in OoT's house (the owner accepts 1-3 FPS).
- The release (`NXGFX_POOL_RELEASE=1`, off): every memory-line period (~10 s, `poolreads::line` ->
  `release_period`) the IDs read are noted; an image whose every slot was neither read through the pool nor bound by
  a draw (`poolreads::touch` from `exec::tex_view`, a frame stamp per ID) for 60 s since first seen is released
  (`image::release_unread`: CPU-filled, not alias / owner of aliases / sparse; slots -> zero stand-in, memory freed
  after the GPU's last use). Once a frame (`poolreads::frame`, from `queue.rs` at each present) the count word is
  read; when it moved, released IDs whose word is set are made again (`image::remake_unread`, one frame of stand-in:
  the owner accepts this for re-reads only). A bound use of a released ID makes it again before that draw
  (`poolreads::bound_use`, from `exec::tex_view_uncached`); a stand-in slot of a live image is repointed
  (`rebind_live`). A load (>= 256 waiting images made at once, `image::materialize_all` -> `note_load`) brings every
  released image back.

## What the last run showed (`D:\Projects\RecompLauncherEngine\build\play\20261129-172650-m6-release4-oot`)

Full `oot --faults`, release on, completed 6/6 on route, pictures right, 1 stand-in (the boot's known ID 0), 12
one-frame pool re-reads. Released 5,311 images (2,657 MB). Against MEM3's `070206-m3-final2-oot`:

| | MEM3 final2 | release4 |
|---|---|---|
| steady (200-830 s median) | 23,588 MB | 22,502 MB |
| walk window | 24,774 -> 25,409 MB, 53.1 / 38.4 FPS | 22,604 -> 23,309 MB, **33.1 / 9.0 FPS** |
| textures at the end | 5,910 MB | 3,910 MB |
| allocator blocks / allocated | 11,181 / 9,624 MB | 9,069 / 6,742 MB |

Two problems, the two steps of this wave:

1. **The memory does not come back.** ~2.3 GB of what was released stays as empty space inside the allocator's
   256 MB device blocks (`vk/mod.rs` `device_block_mb`, default back at 256 since `27f90a2`). The driver charges
   every byte of a VkDeviceMemory (MEM3 §1), so space inside a live block is still charged.
   - Do not go back to 64 MB blocks for everything: the lead measured that slower (OoT `oot-saved` 47.2 / 13.9: the
     house burst made 4x the device allocations).
   - Do not give each small image its own allocation: MEM3 measured the driver's overhead (`oot-saved` 8-16 MB class
     +2.5 GB; a probe's 4 MB allocation charged 5.9 MB).
   - Candidate: the images the release can let go (made by `materialize_all` for pool-indexing shaders, CPU-filled)
     placed in a separate allocation group (a second `gpu_allocator::Allocator` or its own memory blocks), and when a
     block of that group falls to a small live fraction, its remaining images moved (made again into another block:
     `remake_unread` already does a full make from the registration) so the block can be freed. Measure the burst's
     allocation count and the standing / post-load FPS.
2. **The walk hitches when released textures come back on a bind.** Link stands ~10 minutes in the house, so most
   of its textures are released; the walk then binds 865 of them again, each made (decoded and uploaded) in the
   frame that draws it (57-199 ms frames; descriptor-set time 18.5 ms a frame against ~14). Lead: make the image
   ahead of the frame. Candidates: start remaking a released image when a neighbouring ID (same texture pool region,
   same scene) is read or bound; keep a host copy of the decoded texels at release so the comeback is an upload
   without the decode; a longer interval for an ID a draw has bound before.

## Measuring

- Full route: `py scripts/play.py oot --faults --env NXGFX_GPU=1 --env NXGFX_POOL_RELEASE=1 --label <name>`; start it
  detached (`Start-Process -WindowStyle Hidden py ...`): a harness started inside a tool's background job died once
  at 247 s.
- The memory line every 600 frames carries `pool reads: ... ; release: ...` (released, IDs released now, read again
  through the pool, made again for a bound use, restored at a load); each pool re-read is logged as
  `pool release: ID N (serX, WxH) read again at frame F`.
- Standing: `oot-saved` (window [80, 155]); the release only starts at ~60 s after the house load, so standing there
  measures the marks; the walk after it measures comebacks.
- MKW `mkw-still` once at the end.

## Log
