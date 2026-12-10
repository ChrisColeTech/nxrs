//! H.264 and AAC on macOS: the VideoToolbox/AudioToolbox decoders (docs/43 P2-M10).
//!
//! The command structure is in place; the decoder bodies are the P2-M10 TODO. Until they land, `new` refuses with the
//! framework name rather than returning silence or pictures: a title whose movie needs H.264/AAC is refused by name,
//! never played black.

use super::yuv::Picture;

/// The decoder implementation name (the movie applet reports this).
pub fn version() -> String {
    "VideoToolbox (macOS decoder not wired yet, docs/43 P2-M10)".into()
}

pub struct H264 {
    pub out: std::collections::VecDeque<Picture>,
    pub errors: u32,
}

impl H264 {
    pub fn new() -> Result<H264, String> {
        Err("macOS H.264 decoder (VideoToolbox) is not wired yet (docs/43 P2-M10)".into())
    }

    pub fn decode(&mut self, _au: &[u8], _pts_us: i64) -> Result<(), String> {
        Err("macOS H.264 decoder is not wired yet".into())
    }

    pub fn owed(&self) -> bool {
        !self.out.is_empty()
    }

    pub fn poll(&mut self) {}

    pub fn drain(&mut self) {}

    pub fn flush(&mut self) {}
}

pub struct Aac {
    pub channels: u32,
    pub rate: u32,
}

impl Aac {
    pub fn new(_rate: u32, _channels: u32, _asc: &[u8]) -> Result<Aac, String> {
        Err("macOS AAC decoder (AudioToolbox) is not wired yet (docs/43 P2-M10)".into())
    }

    pub fn decode(&mut self, _frame: &[u8]) -> Result<Vec<u8>, String> {
        Err("macOS AAC decoder is not wired yet".into())
    }

    pub fn flush(&mut self) {}
}

/// The AudioSpecificConfig a movie's AAC stream carries, as the SDK writes it (2 bytes, AAC-LC).
pub fn aac_lc_config(rate: u32, channels: u32) -> [u8; 2] {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let fi = RATES.iter().position(|&r| r == rate).unwrap_or(3) as u8;
    [
        (2 << 3) | (fi >> 1),
        ((fi & 1) << 7) | (((channels & 15) as u8) << 3),
    ]
}
