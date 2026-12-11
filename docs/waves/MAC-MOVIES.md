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
| program 0, at ~64 s (123 packets) | `type 3 output 4 mode 1`, `Configure: MediaData 1280x720` | VP9 | NV12 into the client's buffer (CPU mode) |
| program 1 (Sonic Generations) intro, 1123 packets | `type 3 output 4 mode 1`, 1280x720 | VP9 | NV12, CPU mode |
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
