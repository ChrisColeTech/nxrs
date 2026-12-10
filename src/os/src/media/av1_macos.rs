//! dav1d (AV1) on macOS: not wired (docs/43 P2-M10). The AV1 decode path (`nn::codec` video) has no decoder here
//! yet, so each decoder refuses by name (`new` returns an error the caller reports) and the fields stay for the
//! callers. The vendored dav1d is not linked on macOS, so none of its symbols are referenced.

use super::yuv::Picture;

/// The decoder implementation name (the codec applet reports this; "no codec" until a decoder lands).
pub fn version() -> String {
    "dav1d (not linked on macOS; docs/43 P2-M10)".into()
}

pub struct Av1 {
    pub bad_units: u32,
    pub bad_frames: u32,
    pub last_error: i32,
    pub threads: i32,
}

impl Av1 {
    pub fn new(threads: i32, frames: i32) -> Result<Av1, i32> {
        let _ = (threads, frames);
        Err(-1)
    }

    pub fn feed(&mut self, _data: &[u8], _pts: i64) -> Vec<Picture> {
        Vec::new()
    }

    pub fn drain(&mut self) -> Vec<Picture> {
        Vec::new()
    }

    pub fn flush(&mut self) {}
}