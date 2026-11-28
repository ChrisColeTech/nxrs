# WEB-W10d: Mario Kart 8 Deluxe past its title menu in Chrome (input, H.264 through WebCodecs)

Branch `web-w10d` (from `gameplay-harness` 34db14c). Title: Mario Kart 8 Deluxe (0100152000022000), web folder
`P:\Games\Nintendo\DUMPS\Mario Kart 8 Deluxe\nxrs-web\Mario Kart 8 Deluxe 1G1U1D`. Chrome on GPU 1 only
(`--use-adapter-luid=0,113326`), one game Chrome on the machine at a time. Evidence `build/WEB/W10d`.

## Symptom (WEB-W10c, `build/WEB/W10c/mk8d/run3`)

The title menu (Single Player / Multiplayer / ...) from ~41 s at 59.5 FPS; X (the page's A) every 4 s is delivered
(`input: ... buttons 0x0001 (focus 1)`), but Single Player never opens.

## Diagnosis from the W10c logs (before any change)

- **Input reaches the game.** The A at 32.3 s is the one that left the title screen: the menu's movie decoder gets
  `Start` 21 ms later (32.366 s), as it does natively right after the A that leaves the title (native
  `build/play/20261128-022358-mk8d`: A at 15.1 s, `Start` at 18.1 s). The earlier A at 28.3 s came before the
  page had focus (`controllers: input enabled (focus=true)` at 28.375 s).
- **The menu's background is an H.264 movie (512x608, NV12 466,944 bytes a picture) and it never gets a picture
  on the web.** Native: one decoder, `Start` at 18.1 s, `AcquireOutputBufferIndex` from 18.14 s, a picture every
  16.7 ms, `Stop` at 47.5 s when the race loads; 17 lines of `SendInputBufferForDecode` traced. Web: `[RED] movie:
  ... cannot decode: H.264 / AAC decoding in a web build comes through the browser's WebCodecs, not wired yet`, then
  **521,783 packets fed in 90 s and 0 pictures out** (the game's movie player loops the file at ~5,800 packets a
  second looking for a picture, on one of its threads). The menu does nothing else differently from native while
  this happens, so the missing movie is the first difference after the input, and the brief's video item.
- Hypothesis: the menu's next screen waits on the movie (pictures or its timing). Disproved if the movie plays on the
  web and A on Single Player still does nothing; the next step then is `NXRS_CONTROLLER_TRACE=1` around a press.

## Plan

1. **WebCodecs H.264 decoding** (native: Media Foundation, `media/mf.rs`; the movie service is unchanged in shape):
   - `src/front/web/page/media-worker.js` (new): a worker of the page with the codecs. Requests come through a
     table of slots in linear memory, the I/O worker's design (doorbell, `Atomics.waitAsync`, slot state words the
     engine thread blocks on). Ops: open H.264, decode one access unit, take one decoded picture, drain (flush:
     every held picture out), reset, close. One `VideoDecoder` per open decoder, configured from the stream's SPS
     (`avc1.PPCCLL`), no `description` (Annex B), `optimizeForLatency: true`. Each `VideoFrame` is copied out
     (`copyTo`) and kept as tight NV12 (I420 interleaved), with its timestamp and colour space, until taken; the
     frame is closed at once.
   - `src/os/src/web/media.rs` (new): the engine's side of the table (published once through
     `nxweb_media_start`, `link/nxrs-lib.js`, to `Module.nxrsHost.media` in `boot.js`).
   - `src/os/src/media/webcodec.rs`: `H264` on that worker: parameter-set-only access units are held and sent with
     the next one carrying a slice (a WebCodecs chunk is one coded picture); a chunk is `key` when it holds an IDR
     slice; until a key chunk after open or reset, delta chunks are dropped and counted (WebCodecs rejects them).
     `decode` sends the unit and collects every picture that is ready; `drain` waits for all; `flush` resets.
     `poll` collects pictures that arrive after the last unit (WebCodecs decodes asynchronously; MF hands them out
     while the next input goes in).
   - `src/os/src/services/movie.rs`: the decoder thread, while H.264 pictures are still owed by the web decoder,
     wakes every few ms to collect them (native unchanged: `poll` is empty there and nothing is owed).
   - AAC (`AudioDecoder`): MK8D's movies carry no audio (one decoder, type 1); left refusing with its reason unless
     a W10 title needs it.
   - `src/cli/src/webhost.rs`: `media-worker.js` in `HOST_FILES`; `layout.rs` `WEB_HOST_PROTOCOL` 3 (the library
     calls a page function older pages lack).
2. **Input**, if Single Player still does not open with the movie playing: trace npad reads around a press.
3. Rebuild MK8D's web build with this branch's nxrs-build (below normal priority, backup first), run it in Chrome on
   GPU 1 with W10c's driver (`build/WEB/W10c/tools/drive.mjs`), take it to the first race, read every capture,
   measure FPS against 60 and native.
4. If time remains: W10, the next library title in the browser, one docs/35 row per title.

Tests: node `src/front/web/tests/media-worker.test.js` (codec string from an SPS, chunk kind, I420/NV12 packing,
the slot protocol against a fake `VideoDecoder`); Rust `cargo test --release -p os --lib annexb` for the access-unit
rules (`src/os/src/media/annexb.rs`, host-built).

Expected files: `src/front/web/page/{media-worker,boot}.js`, `src/front/web/link/nxrs-lib.js`,
`src/front/web/tests/media-worker.test.js`, `src/os/src/web/{media,mod}.rs`, `src/os/src/media/{webcodec,annexb,
mod}.rs`, `src/os/src/services/movie.rs`, `src/cli/src/webhost.rs`, `src/translator/src/loader/layout.rs`, this
document, `docs/35-WEB-TARGET-PLAN.md` (W10d row).

## Pinned facts (sources)

- WebCodecs (W3C Working Draft, https://www.w3.org/TR/webcodecs/): `VideoDecoder` is exposed in Window and
  DedicatedWorker; outputs arrive through the `output` callback as tasks of the decoder's event loop, so a thread that
  never returns to its event loop (an Emscripten pthread running the engine) never receives them: the decoder lives
  in a worker of its own. After `configure()` or `reset()` the first chunk must be `type: "key"` or `decode()` throws
  a `DataError`. `flush()` resolves after every pending output was emitted. `VideoFrame.copyTo(destination, options)`
  takes an `AllowSharedBufferSource` and resolves to the planes' `PlaneLayout`s (offset, stride), in the frame's
  `format` (`I420`, `NV12`, ...), the visible rectangle by default. A `VideoFrame` holds decoder memory until
  `close()`.
- AVC in WebCodecs (https://www.w3.org/TR/webcodecs-avc-codec-registration/): codec string `avc1.PPCCLL` (profile_idc,
  constraint flags, level_idc in hex, from the SPS); without `description` the chunks are Annex B with the parameter
  sets in band; an `EncodedVideoChunk` is one access unit.
- MDN `VideoDecoderConfig.optimizeForLatency`: a hint to output each frame as soon as possible (fewer held frames).
- Native reference: `media/mf.rs` (NV12 out, presentation order, the timestamp the unit carried, cropped to the
  display size).

## Results

### Built

1. **H.264 through WebCodecs (as planned).** `src/front/web/page/media-worker.js` (new; `VideoDecoder` per decoder,
   configured from the SPS, Annex B, `optimizeForLatency`; frames copied out as tight NV12 and closed; ops open /
   decode / take / drain / reset / close over slots in linear memory, the I/O worker's design);
   `src/os/src/web/media.rs` (new: the engine's slots, published through `nxweb_media_start`,
   `link/nxrs-lib.js` -> `boot.js` `startMedia`); `src/os/src/media/webcodec.rs` (`H264` on it: parameter-set units
   held for the next picture, key = IDR, the last SPS/PPS put before a key unit that lacks them, delta units before a
   key unit not sent and counted with a red line; `owed`/`poll`); `src/os/src/media/annexb.rs` (new, host-built NAL
   rules); `services/movie.rs` (the decoder thread collects owed pictures every 4 ms while the web decoder owes
   some; `mf.rs`/`ff.rs` `owed() == false`, so native is unchanged); `cli/src/webhost.rs` (`media-worker.js` a host
   file); `translator/.../layout.rs` `WEB_HOST_PROTOCOL` 3; `scripts/web/dev_server.py` (`--live` serves it). AAC:
   still refused with its reason (MK8D's movies have no audio track; no AAC decoder was opened).
2. **Input: no change was needed.** With the movie decoding, A on Single Player opens the next screens in run1 (see
   Verified): the menu was waiting on its movie, not on input.
3. **Next blockers found and fixed on the way to the race** (each from the run's own WebGPU messages):
   - `gpu-worker.js` `clearRect`: a clear of colour attachment 1+ used a fragment output at location 0 with the
     target's write mask 15 (`Color target has no corresponding fragment stage output`): the module now writes at
     the cleared attachment's location.
   - `attView`: a slice of a 3D texture was attached through a 2D view (`TextureViewDimension::e2D ... e3D`): a 3D
     view of one mip, the slice as `depthSlice`.
   - One subresource attached as two colour attachments of a pass (MK8D: an `rgb10a2unorm` 1920x1080 target as
     colour 3 and 4; `read-write or write-write conflict`): the later slot draws into a scratch texture of its format
     and size (red line once). Which slot the game really writes is not known per draw (Gaps).
   - `rg11b10ufloat` views of an `rgb10a2unorm` texture: format shadow added to the `BITS` table (the 11/11/10-bit
     unsigned floats pass through `pack2x16float` / `unpack2x16float` exactly).
   - **Storage buffers at offsets that are not multiples of 256** (WebGPU's `minStorageBufferOffsetAlignment`; the
     race binds them 32-byte aligned: `bind group ...: Offset (173600) ... does not satisfy ... (256)`, every frame's
     command buffer invalid, the screen frozen on the last loading frame while the race ran):
     `shaders/src/wgsl.rs` `soff_slot` / `storage_arrays` / `storage_offsets`: every index into a storage buffer's
     array adds that binding's offset (in elements) from a new uniform at group 3 binding 2 (`nx_soff`, 64 slots:
     vertex/compute group 0 and fragment group 1, by the shared layout's bindings 32 + k), `arrayLength` less it;
     `graphics/src/web/submit.rs` binds from the offset rounded down to 256 and writes the rest into the slot (a
     third dynamic offset into the uniform ring). naga writes `s5b1` as `s5b1_`; both spellings are matched.
   - Storage bindings span to the end of their pool, so two buffers of one pool overlap (`Writable storage buffer
     binding aliasing`): `clip_aliasing` ends a binding where the next one of the same buffer starts. When two
     compute bindings start at the same 256-byte base (MK8D: `s5b38/39/40` over `s5b35`), the later ones are left
     out of the group and the module reads them through the first (`wgsl::alias_storage`, a module per alias set,
     red line once), each with its own offset slot.

### Tests

- Node (`build\tools\emsdk\node\...\node.exe src\front\web\tests\*.test.js`): new `media-worker.test.js` (codec
  string from an SPS; I420 and padded NV12 packed tight; colour bits; the slot protocol against a fake asynchronous
  `VideoDecoder`: open, a key unit configures `avc1.64001f` with `optimizeForLatency`, nothing before the output
  callback, -2 + needed size for a small buffer, the picture's bytes / size / time / colour, the frame closed once
  copied, delta + drain, reset reconfigures on the next key unit, close): passes. gpu-worker 4, hid-rumble 5,
  pad-bridge 5: pass.
- Rust: `cargo test --release -p os -p graphics -p front -p runtime -p shaders --lib`: front 11, graphics 343, os 183
  (new `media::annexb` 2), runtime 54, shaders 87 (new `storage_indexes_take_the_binding_offset`,
  `an_aliased_storage_buffer_is_read_through_the_other`): all pass. `cargo test --release -p nxrs-cli --bins`: 50 pass
  (`webhost` tests updated for the 13th host file). The new tests are of new code (nothing to fail before).

### Verified: MK8D in Chrome (GPU 1), `build/WEB/W10d/mk8d/run1..run5` (driver: W10c's `drive.mjs`, X = A every 4 s
(run1/2) or 2 s (run3-5) from 30 s; captures read)

- **run1** (video only): the movie decodes (`media: decoder 1: avc1.4d4020 through WebCodecs`; decoder closed at
  `Stop`: 319 units in, 318 pictures out); **A on Single Player now works**: t60 the kart customisation screen
  (Standard Kart, Standard tyres, Super Glider, Mario on the turntable), t80-t220 the race loading screen. FPS on the
  menus 56-60. From 90 s the race ran behind the loading screen at ~7 FPS with every command buffer invalid
  (storage alignment, the attachment conflict, the clear's write mask).
- **run2** (+ clear, 3D attach, duplicate attachment; `--live` page): 0 WebGPU errors through the menus, 59-60 FPS;
  **t90 the Mushroom Cup / Mario Kart Stadium intro fly-over, t120 the race grid** (Mario 12th, Lakitu with the start
  lights, HUD coins 5 lap 1/3, minimap), complete textures; t120 = t180 (frozen: storage alignment errors, ~2 a
  frame).
- run3 (+ storage offsets, before the naga-name fix): alignment errors gone, writable-aliasing errors instead; still
  the grid. (The end of run3 overlapped my own `web.ps1` build: its last minute's numbers are not clean.)
- run4 (+ clip): the remaining aliasing was three compute bindings on one 256-byte base.
- **run5 (all of the above): 0 WebGPU errors to 225 s; the race starts and runs**: t145 the field gone ahead (Mario
  12th, the others on the minimap), t245 Mario past the start gate, the karts of Peach/Bowser/Toad/Inkling on the
  minimap ahead, lap 1/3, the stadium fully textured, HUD and minimap correct. No missing textures or broken screens
  seen in the captures of runs 2-5; pop-in cannot be judged from stills 25 s apart. At 229 s a new error: `Non-
  comparison sampler ... incompatible with comparison sampler binding` (92 errors to 247 s) with `[RED] a rgba8unorm
  texture bound where the shader reads depth`.
- **FPS** (the page's present rate): menus and kart select 56-60 (target 60; native 59.9 in the race window of
  `build/play/20261128-022358-mk8d`); **race 10.4-13.6 FPS** (native 59.9). The race is CPU-bound in the web replay:
  `slow frame`: 80-135 ms a frame, `sets` 57-78 ms and `vertex input` 43-58 ms of it, 1,250-1,480 draws a frame, the
  translation lanes 117-158 ms a frame together ("waiting for locks ... 70 ms at resolves"). The other wave's native
  games ran on GPU 1 between my runs, never during one (each run waited for no `play.py` and no other game Chrome).

### Video path

H.264 decodes in the page's media worker through WebCodecs into the movie service's NV12 slots, the pictures in
presentation order with their own times (318 of 319 and 127 of 128 units came out as pictures; the one left is the
held reorder tail at `Stop`). The game consumed them as natively (`GetOutputBuffer ... 466944 bytes`, released in
turn). Where the 512x608 movie shows on the menu is not identified in the captures (the menu art is static
textures; the movie is likely a menu tile or effect texture). The movie service's own "pictures out" count (24, 55)
counts only pictures that left with a packet; pictures collected by the poll are not counted there (native counts
the same way, it rarely uses that path). AAC is not wired.

### Gaps and next blockers

- **Race FPS ~11 against 60**: the web replay's CPU cost per draw (descriptor sets and vertex input); next step is a
  profile of the replay thread and lanes in the race (`--cpu`), not more correctness work.
- **Comparison sampler** at 229 s (a shadow lookup with a non-comparison sampler; and a colour texture where depth is
  read): bind groups refused, so frames are lost again from then on. Not diagnosed.
- The duplicate colour attachment keeps the lower slot; if the game writes only the higher one, that target loses
  its writes (no visible fault in the captures).
- Graphics storage buffers that share a 256-byte base in a vertex/fragment stage are not aliased (only compute was
  seen); a red line names any `offset WebGPU cannot bind` outside slots 32..63.
- `2d-array` views of 3D textures (8 slices of an 8x8x8 `rg11b10ufloat` volume) fail to be created; harmless while
  they are only attached (the 3D attach path), wrong if sampled.
- Red lines also seen: `vertex stride of 1/2`, `B5G6R5_UNORM_PACK16 not supported`, `occlusion queries`, `more than 8
  vertex buffers`, `uniform bank c3 ... in no memory pool` (all present before this wave).
- **W10, first library title: New Super Mario Bros. U Deluxe** (0100EA80032EA000, library entry never built
  natively). Built with this branch's nxrs-build, the launcher's arguments (`--target web`, no update: the entry has
  none chosen), into `...\New Super Mario Bros U Deluxe [0100EA80032EA800][v131072][US]\nxrs-web\New Super Mario Bros
  U Deluxe` (66 s; `build/WEB/W10d/nsmbud/build1.log`). The package reading looks wrong before anything web: only
  `main` and `sdk` (no rtld / subsdk), `main: 631 functions (1 seeds)`, 2,291,625 traps (388,838 unsupported), 0
  relocations, a 9.2 MiB module. In Chrome (`nsmbud/run1`): `FATAL: os boot: the modules do not define
  _init_libc0`, exit 70 at 0.7 s. Next: a native build of the same NSP (not done here: nothing under P:\ but
  `nxrs-web` folders may be written) to tell the package reader from the web lane; likely the base v0 NSP's ExeFS
  (the 1.0.2 update NSP is beside it and was not passed, as the launcher does not pass it either).

### Files

`src/front/web/page/{media-worker,boot,gpu-worker}.js`, `src/front/web/link/nxrs-lib.js`,
`src/front/web/tests/media-worker.test.js`, `src/os/src/web/{media,mod}.rs`, `src/os/src/media/{webcodec,annexb,
mod,mf,ff}.rs`, `src/os/src/services/movie.rs`, `src/shaders/src/wgsl.rs`, `src/graphics/src/web/submit.rs`,
`src/cli/src/webhost.rs`, `src/translator/src/loader/layout.rs`, `scripts/web/dev_server.py`, this document,
`docs/35-WEB-TARGET-PLAN.md`. MK8D's previous web files: `build/WEB/W10d/mk8d/backup-before`; build logs
`build/WEB/W10d/mk8d/build{1..4}.log`.
