//! libvpx on macOS: not wired (docs/43 P2-M10). The VP8/VP9 decode path (`nn::codec` video / movie playback) has no
//! decoder here yet, so each decoder refuses by name (`vp8` / `vp9` return an error the caller reports) and the key
//! frame helpers stay so their callers compile unchanged. The vendored libvpx is not linked on macOS, so none of its
//! symbols are referenced.

use super::yuv::Picture;

/// The decoder implementation name (the codec applet reports this; "no codec" until a decoder lands).
pub fn version() -> String {
    "libvpx (not linked on macOS; docs/43 P2-M10)".into()
}

/// A VP8 or VP9 decoder; its construction always fails on macOS (no libvpx).
pub struct Vpx {
    pub name: &'static str,
}

impl Vpx {
    pub fn vp8(w: u32, h: u32) -> Result<Vpx, String> {
        let _ = (w, h);
        Err("libvpx has no macOS build (docs/43 P2-M10)".into())
    }

    pub fn vp9(w: u32, h: u32) -> Result<Vpx, String> {
        let _ = (w, h);
        Err("libvpx has no macOS build (docs/43 P2-M10)".into())
    }

    pub fn decode(&mut self, _data: &[u8], _pts: i64) -> Result<Option<Picture>, String> {
        Err("libvpx has no macOS build (docs/43 P2-M10)".into())
    }
}

/// A VP9 key frame's size from its uncompressed header (as in `vpx.rs`, shared).
pub fn key_frame_size(p: &[u8]) -> Option<(u32, u32)> {
    let mut bit = 0usize;
    let mut rb = |k: usize| -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..k {
            let b = *p.get(bit >> 3)?;
            v = v << 1 | ((b >> (7 - (bit & 7))) & 1) as u32;
            bit += 1;
        }
        Some(v)
    };
    if rb(2)? != 2 {
        return None;
    }
    let (lo, hi) = (rb(1)?, rb(1)?);
    let prof = hi << 1 | lo;
    if prof == 3 {
        rb(1)?;
    }
    if rb(1)? != 0 || rb(1)? != 0 {
        return None;
    }
    rb(2)?;
    if rb(24)? != 0x49_8342 {
        return None;
    }
    if prof >= 2 {
        rb(1)?;
    }
    if rb(3)? != 7 {
        rb(1)?;
        if prof == 1 || prof == 3 {
            rb(3)?;
        }
    } else if prof == 1 || prof == 3 {
        rb(1)?;
    }
    let w = rb(16)? + 1;
    let h = rb(16)? + 1;
    Some((w, h))
}

/// A VP8 key frame's size (as in `vpx.rs`, shared).
pub fn vp8_key_frame_size(p: &[u8]) -> Option<(u32, u32)> {
    if p.len() < 10 || p[0] & 1 != 0 || p[3..6] != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let w = u16::from_le_bytes([p[6], p[7]]) as u32 & 0x3fff;
    let h = u16::from_le_bytes([p[8], p[9]]) as u32 & 0x3fff;
    (w > 0 && h > 0).then_some((w, h))
}