//! The engine's media devices and codecs: the sound card (`sink`), the capture device (`mic`), libopus (`opus`), libvpx's VP9 (`vpx`), dav1d's AV1 (`av1`), Media Foundation's H.264 and AAC (`mf`; FFmpeg's on Linux, `ff`),
//! the pictures they decode (`yuv`),
//! and the C runtime pieces the codec archives expect (`crt`).

// dav1d's AV1; on macOS the vendored dav1d is not linked, so a refuse-by-name sibling stands in (docs/43 P2-M10)
#[cfg(not(target_os = "macos"))]
pub mod av1;
#[cfg(target_os = "macos")]
#[path = "av1_macos.rs"]
pub mod av1;
// the MinGW runtime pieces exist under their own names in a gnullvm (MinGW) link
#[cfg(target_env = "msvc")]
pub mod crt;
// Linux: H.264 and AAC through FFmpeg's libavcodec (`ff`), under the Windows module's name so its users are the same
#[cfg(target_os = "linux")]
pub mod ff;
#[cfg(target_os = "linux")]
pub use ff as mf;
pub mod annexb;
#[cfg(windows)]
pub mod mf;
// the web: the browser's WebCodecs (H.264 in the page's media worker; AAC not wired: it refuses to open, with the
// reason), under the same name
#[cfg(target_os = "emscripten")]
pub mod webcodec;
#[cfg(target_os = "emscripten")]
pub use webcodec as mf;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub use macos as mf;
pub mod mic;
// libopus; on macOS not linked, so a refuse-by-name sibling stands in (docs/43 P2-M10)
#[cfg(not(target_os = "macos"))]
pub mod opus;
#[cfg(target_os = "macos")]
#[path = "opus_macos.rs"]
pub mod opus;
pub mod sink;
// libvpx's VP8/VP9; on macOS not linked, so a refuse-by-name sibling stands in (docs/43 P2-M10)
#[cfg(not(target_os = "macos"))]
pub mod vpx;
#[cfg(target_os = "macos")]
#[path = "vpx_macos.rs"]
pub mod vpx;
pub mod yuv;
