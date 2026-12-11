# MAC-MOVIES — movies decode on macOS (docs/46 F13, docs/43 P2-M10)

Wave agent's doc. Base `3efc84b` on `macos`; worktree `/Users/chris/Projects/nxrs-mac-movies`, branch `MAC-MOVIES`.
Title owned: SONIC X SHADOW GENERATIONS (program 0: game select and Shadow Generations; program 1: Sonic
Generations).

## Goal

The game's VP9 movies decode through libvpx on macOS, with libopus and dav1d linked the same way, built into the
engine as they are on Windows (archives in the repo) and in the Linux release (`linux-deps.sh codecs`). A movie
that cannot be decoded keeps its red line and never shows as a solid green picture.

## What the title uses (measured, before any change)

From `/Users/chris/Projects/nxrs/build/play/20261211-122734-shadow-mac/run.log` (program 0's logo movie and program
1's intro) and `…/20261211-105132-shadowmac-3/run.log` (Shadow Generations' new-game movie):

| Movie | Decoder line | Codec | Output |
|---|---|---|---|
| program 1 (Sonic Generations), the movie its title plays when left alone, 1123 packets (in that log first 123 packets until an A press, then again from its start) | `type 3 output 4 mode 1`, `Configure: MediaData 1280x720` | VP9 | NV12 into the client's buffer (CPU mode) |
| Shadow Generations new game, 592 packets | `type 3 output 4 mode 1` | VP9 | NV12, CPU mode |

No `movie::Decoder` of type 1 (H.264), 4 (AAC) or 5 (Vorbis) is made, and no nn::codec / hwopus decoder is opened in
either log: the movies' sound does not come through a host codec (the game's own audio path mixes it). So for this
title only libvpx's VP9 is exercised; **VideoToolbox / AudioToolbox H.264 and AAC (`media/macos.rs`) are not needed
by this title and stay out of this wave** (a ledger row for the lead). libopus and dav1d are linked and covered by
their unit tests and the ffmpeg-reference clip tests, not by this game.

## Why nothing decodes today

`src/os/build.rs` treats macOS as Linux (pkg-config probes of Homebrew's opus, vpx, dav1d, libavcodec, libavutil, and
`ffdec.c` compiled although `ff.rs` is not used on macOS), but `media/mod.rs` swaps `vpx.rs`, `opus.rs` and `av1.rs`
for stand-ins that refuse by name, and the game link (`cc.rs` `MACOS_ENGINE_LIBS`) names no codec library. The
libraries were never given to the engine on macOS.

## Why the screen is green (hypothesis, to be shown)

The game asks for NV12 in its own buffer. With no codec the decoder takes every packet, returns each input buffer and
never produces an output, and tells the client nothing: the error event the client registered (the fourth of
RegisterClientEvents) is never signalled. The game goes on playing a movie with no pictures and draws its
zero-filled NV12 buffer through its own YUV shader: Y = U = V = 0 is green. To be confirmed by reading the code and
by a run of the fixed build with the codec made to fail.

## Plan

1. `scripts/build/macos-deps.sh codecs`: static arm64 opus 1.5.2, libvpx v1.14.0 (VP8 / VP9 decoders only) and dav1d
   1.5.1, the versions of `linux-deps.sh`, for macOS 12.0. **Owner decision relayed by the lead on 2026-12-11 (it
   replaces the brief's "no binaries committed"):** the archives are committed under
   `src/os/third_party/{opus,vpx,dav1d}/macos-arm64/` beside the Windows ones, in a commit of their own, with the
   script kept to rebuild them and their record in `src/os/third_party/MACOS-ARCHIVES.md`.
2. `src/os/build.rs`: a macOS arm of its own: those archives linked `static=` so rustc bundles them into the engine's
   static library; a missing archive fails the build. No pkg-config, no Homebrew, no `ffdec.c` on macOS. The Windows
   and Linux arms are not touched.
3. `media/mod.rs`: the real `vpx.rs`, `opus.rs`, `av1.rs` on macOS; the three stand-ins are deleted. The tests that
   were compiled out on macOS (`movie_vp9_clip_decodes_as_ffmpeg`, `vp9_clip_decodes_as_ffmpeg`,
   `av1_clip_decodes_as_ffmpeg`, the decoders' own `opens` / `decodes_a_packet`) run.
4. `cc.rs`: the macOS game link needs nothing added if the archives are inside `libnxfront.a`; check with
   `otool -L` on the built game.
5. The green screen: fix by the cause found (see above), with a test.
6. Harness: scenarios that let the movies play (`sonic-mac`, a movie variant of `shadow-mac`) without changing the
   existing ones.

## Files expected to change

`scripts/build/macos-deps.sh` (new), `src/os/build.rs`, `src/os/src/media/mod.rs`, `src/os/src/media/{vpx,opus,av1}_macos.rs`
(deleted), `src/os/src/services/movie.rs`, `src/os/src/services/codec_video.rs` (the macOS test gates),
`src/cli/src/cc.rs` (comment or link line), `src/os/README.md`, `docs/reference/movies.md`, `scripts/scenarios.toml`,
`docs/env_switches.tsv` if a switch is added, this doc.

## Baseline

The lead's `20261211-122734-shadow-mac` (base build, cold): `[RED] movie: decoder … cannot decode: libvpx has no macOS
build`, `1123 packets in, 0 pictures out, 0 of them not black`, shots 04-12 solid green. To be confirmed that the
title's build is still that one before using it; otherwise a run of my own on the unmodified base.

## Log

- 2026-12-11: read the protocol, the plans and the media sources; measured the codec list above from the two run
  logs; wrote this plan.
- 2026-12-11: the lead relayed the owner's decision to commit the macOS archives (plan item 1). Built them with
  `scripts/build/macos-deps.sh` (meson installed with Homebrew as a build tool); a first pair of runs gave two
  different libvpx hashes (its `vpx_config.c` holds the configure line with the temporary prefix), so the script
  works in the fixed folder `/tmp/nxrs-macos-codecs`: two runs then give the same three SHA-256.
- 2026-12-11: baseline `build/play/20261211-124003-shadow-mac` (the library's build of `856ea12`, same code as the
  base, warm, nothing else running; also the lead's regression run): 30/30, Shadow Generations' stage reached, shot
  04 (the movie) black, `[RED] movie: … cannot decode: libvpx has no macOS build`, `617 packets in, 0 pictures out`.
  The green baseline is the lead's `20261211-122734-shadow-mac` (program 1: `1123 packets in, 0 pictures out`, shots
  04-12 green).
- 2026-12-11: engine built with the archives; `cargo test --release -p os`: the AV1 clip test, compiled out on macOS
  until now, gave 9 pictures of 72. Cause: `av1.rs` compared dav1d's result with -11 (EAGAIN on Windows and Linux);
  macOS's EAGAIN is 35, so "needs more data" was taken for an error. Fixed; 215 tests pass.
- 2026-12-11: Sonic rebuilt three times from this worktree (commit `19cd94a`, an experiment build, the final build);
  before each the two `.ini` and the save folder were checked against the backup
  (`build/backup/20261211-mac-movies/`, identical to the lead's `20261211-pre-acceptance`), after each restored and
  checked with `diff -rq`.
- 2026-12-11: first decoded movies (build of `19cd94a`): `…-132817-sonicmac-explore` and
  `…-133436-shadowmovie-explore`. `sonic` as it is (`…-132303-sonic-try1`): 31/31 steps but its presses at 40 s are
  in the loading screens; program 1 starts at 104 s and the run ends on Sonic Generations' title.
- 2026-12-11: the green screen, measured (below). The USM files are encrypted (ffmpeg reads no VP9 frame from them),
  so the reference decode is of the packets the game hands the decoder: `NXOS_MOVIE_DUMP` now also writes them.

## The green screen: cause, what was tried, what was kept

**Cause (measured).** The game (CRI's player inside it) asks for NV12 in its own buffer. A decoder with no codec
took every packet, returned each input buffer, produced no output and told the client nothing. The game went on
"playing": it fed all 1123 packets over ~82 s and drew its picture buffer the whole time. That buffer is the game's
own memory and nothing ever wrote it: Sonic Generations' is zeros (Y = U = V = 0 through its YUV shader is solid
green), Shadow Generations' shows black. The host never presents a picture of its own in this mode, so there is no
host surface to clear: what can change is only what the decoder tells the game.

Runs with `NXOS_MOVIE_NO_CODEC=1` (every codec refuses) on an experiment build with a switch for what the decoder then
tells the client (the switch was removed again; `sonic-mac` and `shadow-movie-mac` / `shadow-mac`):

| What the client is told | Sonic Generations (title movie) | Shadow Generations (intro) |
|---|---|---|
| nothing, format event sent (the base's behaviour) | solid green for the movie's length (lead's `-122734-shadow-mac`) | black (`-124003-shadow-mac`, shot 04) |
| nothing, and no format event either | still solid green, all 1123 packets taken in 82 s, A leaves it (`-142857-sonic-mac-fail2`) | black, 2901 packets taken in 145 s (the movie is 97 s), still black at the run's end (`-143517-shadow-movie-mac-fail2`) |
| **the error event** (kept) | the game stops feeding after 4 packets and shows its white backdrop, no green; it stays there until A, which returns to the title; the menu and Green Hill follow (`-144133-sonic-mac-fail1`; the same without the format event, `-144755-sonic-mac-fail3`) | 4 packets, black; holding A skips it and the stage plays as in the baseline (`-145421-shadow-mac-fail1`); with no input the screen is black with the movie's subtitles going by (slower than the movie: "Rouge: Shadow? This is Rouge" at 313 s against 283 s decoded), and the last shot at 374 s is the loading screen after it: the game goes on by itself (`-150015-shadow-movie-mac-fail1`) |

So the hypothesis of the plan held in its first half (the client is told nothing) and failed in a second idea tried
on the way (withholding the format event changes nothing: the game draws its buffer whether or not it was told a
format). **Kept:** a decoder whose codec cannot be opened signals the client's error event (the fourth it
registered) and answers GetLastError with a failure; the red line stays. Nothing is faked: no stand-in pictures, no
skipped movie, no forced end. The cost, stated plainly: Sonic Generations' title does not leave such a movie by itself any
more (told nothing it "played" the green movie to its end, 82 s instead of 38 s); it waits on its own white backdrop
for the player's button. Shadow Generations' intro still goes on by itself. After this wave that path is reached on macOS only by H.264 / AAC movies (`media/macos.rs` still refuses) and
by `NXOS_MOVIE_NO_CODEC=1`; this title's movies decode.

## What changed

| Item | Files |
|---|---|
| The macOS archives, their script and record (a commit of their own, `66396ec`) | `src/os/third_party/{opus,vpx,dav1d}/macos-arm64/lib*.a`, `scripts/build/macos-deps.sh`, `src/os/third_party/MACOS-ARCHIVES.md`, `.gitattributes` |
| The engine links them on macOS | `src/os/build.rs` (a `macos()` arm; the Windows and Linux arms are unchanged text) |
| The real decoders on macOS, stand-ins removed | `src/os/src/media/mod.rs`, `vpx_macos.rs`, `opus_macos.rs`, `av1_macos.rs` (deleted) |
| dav1d's EAGAIN on macOS | `src/os/src/media/av1.rs` |
| The error event for a decoder without a codec, GetLastError, `NXOS_MOVIE_NO_CODEC`, the packet and NV12 dump | `src/os/src/services/movie.rs`, `docs/env_switches.tsv` |
| Tests un-gated on macOS, version checks | `movie.rs`, `codec_video.rs`, `codec.rs`, `vpx.rs`, `opus.rs`, `av1.rs` |
| Scenarios | `scripts/scenarios.toml` (`shadow-movie-mac`, `sonic-mac`; `shadow`, `shadow-mac`, `sonic` unchanged) |
| Docs | `docs/reference/movies.md`, `src/os/README.md`, `src/cli/src/cc.rs` (a comment: the macOS link names no codec library) |

Not changed: `.github/workflows/*` (no macOS job exists there; packaging is F19), `linux-deps.sh`, the Windows
archives. H.264 / AAC on macOS (`media/macos.rs`) still refuses by name: this title does not use them.

## Verification (the final build: Sonic rebuilt from the engine of commit `cbe9b37`)

The shipped shape: `otool -L` on the four built binaries (`…v0US`, `…_code.dylib`, `…_p1`, `…_p1_code.dylib`) lists
`/usr/lib/libSystem.B.dylib`, `libiconv`, `libobjc`, `libresolv` and 16 system frameworks, nothing else; the code
dylibs hold `v1.14.0`, `libopus 1.5.2` and `1.5.1`. Every object of the three archives has `minos 12.0`. (The game
binaries themselves say `minos 26.0`: the game link sets no deployment target, F19.)

| Run (`build/play/`) | Scenario | Result |
|---|---|---|
| `20261211-124003-shadow-mac` | baseline, base build | 30/30, stage reached, shot 04 black, `617 packets in, 0 pictures out`, red: the movie line + 2x texture 356; FPS [278, 350] 27.1, menu 30.0 |
| `20261211-153239-final-sonic-1` | `sonic-mac` | 41/41. Program 1's title, then its movie: shots 04-06 movie pictures, 07 its white end, 08-09 the title, 10 the movie again, A leaves it, the menu, then Green Hill in play (shots 13-17, timer 0:21 to 1:09, 30 rings). `1123 packets in, 1122 pictures out (1120 not black)`, 2.96 ms a packet, longest 17.3 ms; second play stopped by A at 634 pictures. 31.5 FPS through the movie (program 1's metrics, 65-101 s). 0 red lines |
| `20261211-153859-final-shadowmovie-1` | `shadow-movie-mac` | 28/28. Shots 04-10 the intro (the ARK lab, Maria, Gerald, Shadow, subtitles), 11 the loading screen, 12 the stage. `2901 packets in, 2900 pictures out (2900 not black)`, 3.22 ms a packet, longest 29.9 ms; 30.0 FPS in [232, 262]. 0 red lines |
| `20261211-155757-final-shadowmac` | `shadow-mac` (the regression route) | 30/30, shot 04 is now a movie picture, skipped at 250 s after 580 pictures, the stage as in the baseline; FPS [278, 350] 26.4 (baseline 27.1), menu 30.0; red: 2x texture 356 only (A9) |
| `20261211-160351-final-sonic-nocodec` | `sonic-mac`, `NXOS_MOVIE_NO_CODEC=1` | the red line with "the client's error event is signalled", 4 packets, shots 04-10 the game's white backdrop (no green), A returns to the title, the menu and Green Hill follow |
| `20261211-161012-final-shadowmac-nocodec` | `shadow-mac`, `NXOS_MOVIE_NO_CODEC=1` | the red line, 4 packets, black, the skip works and the stage plays (FPS 26.8) |
| `20261211-161609-final-sonic-3` | `sonic-mac`, second run on its route | 41/41, shots 04-07 and 10 movie pictures, 1122 pictures out (1120 not black), 2.92 ms a packet, 31.5 FPS through the movie, the menu, Green Hill (30.2 FPS in the window; the stage restarted once: the replay is not tuned to it). 0 red lines |
| `20261211-162229-final-shadowmovie-3` | `shadow-movie-mac`, second run on its route | 28/28, shots 04-10 the intro, 2900 pictures out (2900 not black), 3.19 ms a packet, 30.0 FPS in [232, 262], the stage after it. 0 red lines |
| `20261211-154515-final-sonic-2`, `20261211-155141-final-shadowmovie-2` | runs between them | **off their routes**: the first program took 256 s and 180 s to act on the presses instead of ~105 s (see below); the second still decoded program 1's movie twice (1122 pictures each) |

**Against a reference decode.** The game's USM files are encrypted, so the reference is ffmpeg's own VP9 decoder (not
libvpx) on the packets the game handed over (`NXOS_MOVIE_DUMP`'s `movie-<id>.ivf`), compared byte for byte with the
NV12 buffers the game was given (`*.nv12`, the first 8 and every 100th): Sonic Generations' movie 25 of 25 identical
(ffmpeg decodes 1122 and 634 pictures from the two streams, the decoder's own counts), Shadow Generations' intro 36
of 36 identical (2900 pictures). The colours on screen are the game's own shader over that buffer: the shots match
the dumped PNGs by eye (sky, skin, Sonic's blue, the green of the grass; upright, not mirrored).

**Sound.** The movies' sound does not come through a host codec. The log's sound lines during Shadow Generations'
intro: every 5 s period has output (RMS 0.025-0.058, none silent), 0 underruns up to the movie's end. Nobody
listened to it.

**The slow starts.** Three of the wave's warm runs went off their routes because the first program reached its
title late (the two above and `20261211-134716-shadow-movie-mac-nocodec`). In them the frames before the title are
"slow frame … prep (pools 5x ms)" at ~18-20 FPS instead of 28-30 (1102 such lines before the title against 190), and
the pipeline cache loaded at start was 132-185 MB instead of 31-45 MB. This is the base's behaviour (the lead's
`-123329-shadow-mac` looks the same) and outside this wave (docs/46 F16); it makes timed routes unreliable.

**`sonic` on this Mac** (`20261211-132303-sonic-try1`): 31/31 steps, but its two A presses at 40 s and 48 s are in
the loading screens (the title is up at ~94 s); hold_a then starts program 1 at 104 s and the run ends on Sonic
Generations' title. `sonic-mac` is the proposal with this Mac's waits: it reaches Green Hill and plays it.
