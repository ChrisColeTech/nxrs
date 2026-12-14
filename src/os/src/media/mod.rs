//! The engine's media devices and codecs: the sound card (`sink`), the capture device (`mic`), libopus (`opus`), libvpx's VP9 (`vpx`), dav1d's AV1 (`av1`), Media Foundation's H.264 and AAC (`mf`; FFmpeg's on Linux, `ff`),
//! the pictures they decode (`yuv`),
//! and the C runtime pieces the codec archives expect (`crt`).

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
pub mod h264;
#[cfg(windows)]
pub mod mf;
// the web: the browser's WebCodecs (H.264 in the page's media worker; AAC not wired: it refuses to open, with the
// reason), under the same name
#[cfg(target_os = "emscripten")]
pub mod webcodec;
#[cfg(target_os = "emscripten")]
pub use webcodec as mf;
#[cfg(target_vendor = "apple")]
pub mod macos;
#[cfg(target_vendor = "apple")]
pub use macos as mf;
pub mod mic;
pub mod opus;
pub mod sink;
pub mod vpx;
pub mod yuv;
