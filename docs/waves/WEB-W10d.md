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

(after the work)
