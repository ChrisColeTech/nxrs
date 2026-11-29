# MKW-SHRUB2 — Mario Kart World's roadside shrubs and cacti lit, not near-black

Owner: one delegated agent. Lead: main session. Opened 2026-11-28, worktree `D:\Projects\RecompLauncherEngine-mkwshrub2`,
branch `mkwshrub2` (base `gameplay-harness` `c534656`). Protocol `docs/31-DELEGATION-PROTOCOL.md`. Title: Mario Kart
World only, GPU 1 (`--env NXGFX_GPU=1`). Deadline 5 h.

Starting point: MKW-SHRUB (the shrub material's atlas entry is the game's "not placed" fallback: layer 0, level 11 at
(0, 0) of the three 8192x8192x68 sparse arrays) and MKW-ATLAS (that fallback is the game's design; nothing writes
level 11 of the sampled set; the page past each layer's tiles looked unmapped).

## Hypothesis (from the evidence before any code)

The brief's candidates (a) residency feedback, (b) a GPU feedback buffer, (c) a blocked streamer are not where this
starts: MKW-ATLAS showed the streamer is not stuck (it is a camera-centred clipmap that asks for nothing more), and the
fallback entry is the design. What the fallback reads is the open question, and the engine's sparse image layout
answers it:

- `tex::layout::tex_layout` (nvnTextureBuilderGetStorageSize) gives a sparse array layer **all its levels rounded up
  to 64 KiB**: for the 8192x8192 ASTC 8x8 arrays 341 tile pages (levels 0-4) + 1 page for levels 5-11 = **342 pages a
  layer**; storage 68 x 342 = 23,256 pages (BC6H 1,365 + 1 = 1,366; the D16 shadow array 10 + 1 = 11).
- `vk::sparse` uses **341** (the tile pages only) as the layer stride and treats the 68 pages left over as "past every
  layer" (`layers x stride + layer`), never mapped: the levels outside the tiles get private memory per image.
- The game's own mappings say 342: the BC7 pools' first request is `0x1500000+0x60000` (pages 336-341: levels 3-4 and
  the tail page of layer 0) and the next lands at `0x8040000` = page 2,052 = 6 x 342 (`20261127-143834-at-final-mkw`
  run.log, 6.53 s); the BC6H pools map `0x5400000+0x160000` (pages 1,344-1,365: levels 3-5 and the tail page).

So in the engine every layer L >= 1 is shifted by L pages (its level-3 tiles partly unbound, the tail page bound to the
next layer's level 0), and the tail page the game maps (and may alias across the two sets of arrays: the "first set"
gets the default texture in every level 0-11) is ignored, so the sampled set's level 11 reads private memory nothing
writes. On the console the sampled arrays' levels 5-11 are the physical page the game maps at each layer's tail page.
mkw-recomp has the same 341 stride (`vk_sparse.c`) and the same black bushes.

**Disproof:** the tail pages the game maps for the sampled set are not shared with anything that holds level 11, and
with the stride fixed and the tail bound to the mapped page the shrubs stay black.

## Plan

1. Baseline: build this worktree's `dist`, relink MKW from it (wait on the PID), `mkw-pop --faults` on GPU 1.
2. `vk/sparse.rs`: layer stride = the texture's NVN layer size in pages (tiles + tail pages); the levels outside the
   tiles (Vulkan blocks of levels below the NVN tiles, and the Vulkan mip tail) bound to slots keyed by the physical
   page mapped at the layer's tail page(s), like tiles, so images over the same physical pages share them; unmapped
   tail pages leave them unbound as unmapped tiles are. A log line for tails bound and shared.
3. Tests: the page → (layer, level, tile) rule with the 342-page stride, and the tail page of a layer.
4. Verify: `mkw-pop` and `mkw`; shrub shots before and after; route checks and anomalies; FPS against 58.5 / 53.5
   (`20261127-143834-at-final-mkw`) and 60.

Files expected: `src/graphics/src/vk/sparse.rs` (and its tests), maybe `src/graphics/src/tex/layout.rs` (a helper for
the layer size), `docs/env_switches.tsv` if a switch is added, this document.

**Outcome in one line: the shrubs and cacti are lit (green) in every race shot and at the title demo.** The hypothesis
held: the engine's sparse layer stride was 341 pages where NVN's (and the game's mappings') is 342.

## Built (`5c6ee8f`, `src/graphics/src/vk/sparse.rs`)

- The layer stride is the texture's NVN layer size in pages (`t.l.layer_size`), not the tile pages alone; a page is
  a tile, a layer's first tail page, or nothing (`page_role`, `tile_pages`).
- A layer's levels outside the NVN tiles (the Vulkan blocks below them and the Vulkan mip tail when it fits one 64 KiB
  slot) bind slots keyed by the physical page mapped at the layer's first tail page, as tiles do; unmapped: unbound.
  A layout with no tail page, or a mip tail larger than a slot or one for all layers, keeps memory of its own as before.
- The sparse image line logs tile pages a layer and tail entries; the bind line counts tail entries bound and shared.

What the fix run shows (`20261128-102338-s2-fix1-pop` run.log): all 68 layers of the first set (`ser33398/33401/33404`,
the default texture in every level) have their tail page mapped at creation; when the sampled set
(`ser33391/33393/33395`) appears at 13.5 s, **340 of its tail entries share a slot already bound** — every layer of all
three arrays aliases the first set's tail. So the sampled set's level 11 (the shrubs' fallback) is the default
texture's level 11, as on the console.

## Tests

`cargo test --release -p graphics`: lib 331 passed, 6 ignored. New: `layer_stride_is_nvn_layer_size_with_its_tail_page`
(ASTC 8x8 and a 16-byte 4x4 8192x8192x68 array: 341 / 1365 tile pages, stride = tiles + 1 = NVN layer size, storage
68 x stride, layer 1's level 3 at stride + 336 / 1344 as the game maps it, tail pages of layers 0 and 1, past the
layers; under the old 341 stride the layer-1 level-3 page reads as tile 1, so it fails), and
`no_tail_page_without_one_in_the_layout`.

## Runs (GPU 1; the OoT wave built and ran on GPU 0 meanwhile)

| run (`build/play/`) | build | scenario | FPS / 5 % low (window) | route | anomalies | exit |
|---|---|---|---|---|---|---|
| `20261128-101022-s2-base-pop` | base `c534656` | `mkw-pop --faults` | 49.2 / 33.8 [245, 290] | 2/2 on | 1 stand-in (known boot one), 0 skipped draws, 6 captures (timestamp red line, boot white flashes) | normal |
| `20261128-102338-s2-fix1-pop` | `5c6ee8f` | `mkw-pop --faults` | **51.2 / 40.0** | 2/2 on | same set (1 stand-in, 6 captures, no new kind) | normal |
| `20261128-102947-s2-fix1-mkw` | `5c6ee8f` | `mkw` | **55.9 / 50.0** [250, 325] | 3/3 on | 1 stand-in (known), no new red line | normal |

`mkw` against MKW-ATLAS's `20261127-143834-at-final-mkw` 58.5 / 53.5 (GPU 0, another day's load): 2.6 lower; no own
`mkw` baseline on GPU 1 was taken (the brief's baseline is `mkw-pop`, which moved up 2.0 / 6.2). Run peak memory
18.45 GB vs 17.70 GB in the base `mkw-pop`.

## Pictures (before: base `mkw-pop`; after: fix `mkw-pop`; game time drifts, so spots are close, not identical)

| what | before | after |
|---|---|---|
| title demo / grid, roadside shrubs | `20261128-101022-s2-base-pop/18-title.png` (black clumps left of the road) | `20261128-102338-s2-fix1-pop/20-grid.png` (green bush right), `03-02.png` (green shrubs) |
| horizon shrubs past the first turn | `…base-pop/23-pop.png` (black) | `…fix1-pop/23-pop.png` (green) |
| near roadside bush, pit straight | `…base-pop/34-pop.png` (dark brown) | `…fix1-pop/32-pop.png`, `57-pop.png` (green, lit) |
| dirt climb, cacti and shrubs on the ridge | `…base-pop/63-pop.png` (black) | `…fix1-pop/63-pop.png`, `64-pop.png` (green) |

Every sheet of the three runs read. Shadows (the sparse D16 shadow array now binds its tail through its tail pages:
101 entries) are present in every race shot.
