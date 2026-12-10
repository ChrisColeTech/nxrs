//! libopus on macOS: not wired (docs/43 P2-M10). The decoded-audio path (`nn::codec` Opus / multi-stream) has no
//! decoder here yet, so every decoder refuses by name (`new` / `multi` return an error the caller reports) and the
//! framing helper stays so its callers compile unchanged. The vendored libopus is not linked on macOS, so none of its
//! symbols are referenced.

/// The decoder implementation name (the codec applet reports this; "no codec" until a decoder lands).
pub fn version() -> String {
    "libopus (not linked on macOS; docs/43 P2-M10)".into()
}

/// A decoder; its construction always fails on macOS (no libopus), so the fields exist only for the callers.
pub struct Decoder {
    pub rate: i32,
    pub channels: i32,
    pub streams: i32,
    pub stereo: i32,
}

impl Decoder {
    pub fn new(rate: i32, channels: i32) -> Result<Decoder, i32> {
        let _ = (rate, channels);
        Err(-1)
    }

    pub fn multi(
        rate: i32,
        channels: i32,
        streams: i32,
        stereo: i32,
        mapping: &[u8],
    ) -> Result<Decoder, i32> {
        let _ = (rate, channels, streams, stereo, mapping);
        Err(-1)
    }

    pub fn size(channels: i32) -> u64 {
        let _ = channels;
        0
    }

    pub fn multi_size(streams: i32, stereo: i32) -> u64 {
        let _ = (streams, stereo);
        0
    }

    pub fn reset(&mut self) {}

    pub fn decode(&mut self, _packet: &[u8], _pcm: &mut [i16]) -> Result<usize, i32> {
        Err(-1)
    }
}

/// The Switch's Opus framing (as in `opus.rs`, shared): an 8-byte header, then the packet.
pub fn frame(input: &[u8]) -> Option<(&[u8], usize)> {
    if input.len() < 8 {
        return None;
    }
    let n = u32::from_be_bytes(input[0..4].try_into().unwrap()) as usize;
    if n == 0 || 8 + n > input.len() {
        return None;
    }
    Some((&input[8..8 + n], 8 + n))
}