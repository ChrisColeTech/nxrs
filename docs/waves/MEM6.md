# MEM6 — release the pool-indexed images no shader reads (the owner's go-ahead after MEM5)

Owner: one delegated agent. Lead: main session. Opened 2026-11-29, worktree `D:\Projects\RecompLauncherEngine-MEM6`,
branch `MEM6` (base `eca1ddc`: MEM5 merged). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Titles: Ocarina of Time
(GPU 1), Mario Kart World (GPU 0).

The owner accepted a one-frame placeholder **on a re-read only** (an image released after a minute unread, read
again); never on a texture's first use after a load.

## Plan (written first)

1. **Cheap marks** (`vk/poolreads.rs`): the mark reads the bitmap word first and stores only when it is 0 (a selection
   construct after each pool access chain; blocks that hold an `OpLoopMerge` keep the plain store). Accepted only if
   OoT `oot-saved` standing FPS holds at 59.1 / 54.5, the window right after the load included.
2. **The release**: with the marks on, a pool-indexed image whose IDs no shader read for ~60 s is released (parked,
   its memory freed, its registration kept); a later read seen in the bitmap makes it again at the next submission.
   Images made at a load stay until they have been unread for the whole interval after it, so a first use after a
   load never finds a released image.
3. **Measure**: the full `oot` route with `--faults`: re-read placeholders counted (each logged), the frames shown,
   memory before / after; `oot-saved` standing FPS; `mkw-still`.

Housekeeping: OoT's pipeline cache (594 MB, MEM5's marked pipelines in it) backed up to the scratchpad and deleted;
the first run rebuilds it. Baseline: MEM4's `20261129-150956-m4-v1-saved` (58.9 / 54.0, window 21.4-21.5 GB) and the
lead's 59.1 / 54.5.

## Log

### 1. Cheap marks (`f752e72`): built, does not hold the FPS bar

The mark after each pool access now loads the word and stores (and counts) only when it is 0: a selection construct
splits the block there; the split block's successors' OpPhi name its last part; a loop header's access keeps the
plain store. 25 of OoT's pool-reading modules marked this way pass `spirv-val --target-env vulkan1.3`. Tests:
`the_mark_stores_only_when_unset_and_a_split_block_keeps_its_phis_right` and MEM5's.

Runs (`oot-saved`, GPU 1, alone, `NXGFX_POOL_READS=1`; OoT's pipeline cache deleted first, so the first run rebuilt it):

| run | standing [80, 155] FPS | standing frame mean / p95 | GPU a frame (standing) | after the load [55, 80] mean / p95 |
|---|---|---|---|---|
| MEM4 `150956-m4-v1-saved` (no marks) | 58.9 / 54.0 | 16.98 / 20.44 ms | **8.06 ms** | 23.52 / 33.30 ms |
| MEM5 plain store `161841-m5-reads-cost-saved` | 56.6 / 47.8 | 17.67 / 20.91 | **9.13** | 24.57 / 32.02 |
| `163449-m6-warm-saved` (cache rebuilt in it) | 58.1 / 50.3 | 17.18 / 19.70 | 8.55 | 23.47 / 33.27 |
| `163851-m6-marks-saved` | 56.3 / 47.0 | 17.76 / 20.93 | **8.55** | 24.07 / 33.30 |

The load-first mark halves the GPU cost (+1.07 -> +0.49 ms a frame) and the window after the load is unchanged, but
standing FPS is 56.3-58.1 / 47.0-50.3 against the bar of 59.1 / 54.5: **step 1 stops here**, as the brief says. The
remaining cost is a load and a branch at every pool access of every invocation.

### 2. The release (`d886cc8`): built, off by default (`NXGFX_POOL_RELEASE=1`), not run

Not run because step 1 did not pass. What it does: once a period (the memory line, ~10 s) the IDs read are noted;
an image whose every slot went unread for 60 s since it was first seen or last read, CPU-filled, not an alias or a
sparse image, is released (`image::release_unread`: its slots name the zero stand-in, its memory freed after the
GPU's last use; at most 1,024 a period). Once a frame the host reads the mark count; when it moved, the released IDs'
words are read and each one read is made again (`remake_unread`) for the next submission: the one-frame placeholder
the owner accepted for re-reads. A load (≥ 256 waiting images made at once) brings every released image back, so a
first use after a load never finds one gone. Each re-read is logged.

The owner then said the marks' 1-3 FPS is acceptable, so step 2 ran:

- `20261129-165607-m6-release-oot` (full `oot`, `--faults`, `NXGFX_POOL_RELEASE=1`; stopped by PID at ~260 s): the
  release took live images from ~6,400 (5.4 GB) to 618 (1.8 GB) by 186 s, but **bound the zero stand-in 6,988
  times**: textures a draw binds directly (a stage binding, which the CPU resolves; the marks see only pool-indexed
  reads) were released too, and their next bind found the placeholder (`exec::tex_view_uncached`). Not a re-read
  placeholder: a missing picture. Stopped.
- Fixed (`5e348c0`): a bound use of a released ID makes the image again before that draw (`poolreads::bound_use`),
  and counts as a read. A parallel segment off the gate's frontier gives up and is translated again in order, as for
  an image not made yet. `20261129-170320-m6-release2-oot` (its harness exited at 247 s; the game was stopped by
  PID): to 200 s, 1 stand-in in the log (the boot's known ID 0), released 6,294 images (4.6 GB) and made 967 again for
  bound uses; pool re-reads 0.
