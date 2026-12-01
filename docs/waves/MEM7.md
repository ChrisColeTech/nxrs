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

All runs full `oot --faults` on GPU 1, games alone (one exception noted), folders under
`D:\Projects\RecompLauncherEngine-MEM7\build\play\`. Steady = median private MB of the memory lines in [200, 830] s.

### 1. Step 1: pool arenas (`37e3bf7`), `20261129-181659-m7-arena1`

Images made for a shader that indexes the pool and filled from storage (`materialize_all`, `remake_unread`) get
device memory from arenas (`vk/arena.rs`): each its own `gpu_allocator::Allocator` taking allocations up to one
256 MB block, then sealed. A sealed arena whose last allocation is freed is dropped with its block. A sealed arena
under 40 % live has its images moved into the open arena (`image::compact_arenas` at the start of a submission:
new image, `vkCmdCopyImage` in `sub.pre`, slots rewritten, old image released after use; at most 48 a submission;
aliases and their owners stay). Frees route to the owning arena (`destroy_released`).

- Completed 6/6 on route, sheets right, 1 stand-in (the boot's ID 0), 6 one-frame pool re-reads.
- 13 of 16 arenas dropped (1,567 images, 1,114 MB moved); allocator 5,357 MB of blocks for 5,057 allocated
  (release4: 9,069 / 6,742). **Steady 20,205 MB** (MEM3 final2 23,588; release4 22,501).
- Walk [845, 915] **53.9 / 44.4** (baseline 53.1 / 38.4), window 21,367 -> 21,948 MB.
- A bound comeback's remake costs 0.06 ms typical, 4.3 ms worst, 11 ms for 286 in all: allocating from an arena is
  cheap where the shared allocator's ~40 fragmented blocks were not.
- Slip: the step-2 code was compiled while this run stood in the house (~300-330 s).

### 2. Cohort ahead (`6074f01`, taken out in `0044358`), `20261129-183459-m7-ahead1`

A bound comeback queued the released IDs a draw bound within 300 frames of it (and its ID neighbours) to be made at
the next presents, 32 a present. It brought back 740 at once (all bound-before IDs share the intro's frames), the
walk drifted to the vine wall and stalled (27.5 / 0.9). Taken out: remakes are cheap now (run 1), and it only added
work and ~0.7 GB live.

### 3. On by default (`0044358`), `20261129-185524-m7-default1`

Steady 20,462 MB; walk 42.8 / 2.0: 50-57 FPS until 884 s, then frames of 0.4-0.8 s at the vine wall with the whole
process slowed (guest CPU, waits and every thread's CPU down to a third, `audio_slowed_frames` thousands a second).
The same signature is in release4 at 865-882 s and never in MEM3's final2: the release causes it. Cause found in
`poolreads::frame`: whenever the mark count moved it read every released ID's bitmap word (~5,000) one by one from
the ReBAR mapping (uncached reads over the bus) on the present path; where many new IDs are read every frame the
count moves every frame.

### 4. Ring of new marks (`cd246cb`), `20261129-191943-m7-ring1`

Each new mark also writes its ID into a ring after the count (65,536 entries); `frame` reads the count and only the
new entries; the period scan copies the bitmap out in one block and remakes released IDs read through a loop
header's mark (no count there). 19 of OoT's pool-indexing modules marked this way pass `spirv-val`. Result: worse
(46.6 / 23.0; standing disrupted at 86-222 and 584-712 s): the ring took 4.19 million entries (3.9 s of reads).
The mark's load-then-store races: every invocation of a wave that reads a new ID sees 0, so each counted and
appended.

### 5. Compare-exchange mark (`514b69d`)

The `then` block claims the word with `OpAtomicCompareExchange` 0 -> 1; only the invocation that set it counts and
appends (a nested selection). 19 modules pass `spirv-val`.

- `20261129-194250-m7-cas2` (first run of this build): ring 4,035 entries (6.3 ms in all); standing clean (no
  present-interval changes 59-845 s); steady **18,933 MB**; walk 42.5 / 28.0, from one 5.2 s frame at the walk's
  start that made 43 pipelines (10.2 s of compile: the marked modules' bytes changed, so the walk's pipelines missed
  OoT's pipeline cache) and a 0.95 s one after it.
- `20261129-195855-m7-cas3-warm` (same build, cache warm): walk **54.2 / 47.0** (baseline 53.1 / 38.4), window
  20,429 -> 21,067 MB, steady **18,807 MB**, 6 one-frame pool re-reads, 1 stand-in (boot's ID 0), 3 arenas left.
  **But standing fell to 1-2 FPS (0.8-1.2 s frames, whole process slowed) from 190 to 330 s**, after the release
  and the moves had finished (173 s). `cas2` (same code) did not do it. Another project's `cargo test`
  (`dump_ps5_full_tests`) ran on the machine during both runs. Not explained.

The release is back off by default (`NXGFX_POOL_RELEASE=1` on) until that stall is explained.

### 6. Quiet pair (lead's request), merged build `5abd18e`, OoT and MKW relinked

- `20261129-203523-m7-quiet-saved`: the harness process died at ~65 s with no error; the orphaned game (my run's) was
  stopped by PID; invalid.
- `20261129-203654-m7-quiet-saved2` (`oot-saved --faults`, `NXGFX_POOL_RELEASE=1`, GPU 1; another project's cargo
  seen in 1 of ~25 samples): completed, 5/5 on route, 1 stand-in (boot's ID 0), 12 one-frame pool re-reads; standing
  [80, 155] **57.1 / 50.0** (bar 59.1 / 54.5); ring 1,300 entries (1.7 ms), scans worst 20.8 ms. **The walk stalls
  again**: 12, 4 and 0 FPS in [220, 245] with ~0.5 s frames, so the stall is the release's, not the shared machine's.
  No VRAM pressure seen (the hot-copy import failures are in MEM3's baseline too; no `VRAM:` lines).
- Not run: the full `oot` and `mkw-still` (the gate already fails on standing and the stall).
