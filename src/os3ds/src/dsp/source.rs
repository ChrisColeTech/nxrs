//! One of the 24 voices of the audio firmware (Azahar `audio_core/hle/source.cpp`, `codec.cpp`,
//! `interpolate.cpp`, `filter.cpp`): it reads its configuration's dirty fields, keeps a buffer
//! queue (the embedded buffer and the 4 queued slots, played lowest id first, looping buffers
//! re-queued), reads PCM8/PCM16/GC-ADPCM samples out of guest memory as it plays them, resamples
//! by its rate (linear or none), runs its simple/biquad filters and reports its status.
//!
//! Samples are read from guest memory when they are played, not decoded at dequeue: a looping
//! stream buffer the title refills while it plays is heard as refilled.

use super::shared::{self, src, SAMPLES};
use super::Bus;

pub type Frame = [[i16; 2]; SAMPLES];
pub type QuadFrame = [[i32; 4]; SAMPLES];

pub const PCM8: u16 = 0;
pub const PCM16: u16 = 1;
pub const ADPCM: u16 = 2;

const ONE: u64 = 1 << 24;

/// buffers dropped because no memory backs their address (the boot log's DSP line), and the
/// last such address
pub static DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static LAST_DROPPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// PCM samples read from guest memory per fetch
const CHUNK: u32 = 256;

#[derive(Debug, Clone, Copy, Default)]
pub struct Buffer {
    pub address: u32,
    pub length: u32,
    pub adpcm_yn: [i16; 2],
    pub adpcm_dirty: bool,
    pub looping: bool,
    pub id: u16,
    pub stereo: bool,
    pub format: u16,
    pub from_queue: bool,
    pub play_position: u32,
    pub has_played: bool,
}

/// the buffer being played and where in it
struct Playing {
    buffer: Buffer,
    /// the next sample to fetch
    pos: u32,
    cache: Vec<[i16; 2]>,
    cache_start: u32,
    /// the ADPCM frame being decoded (index, its 8 bytes)
    adpcm_frame: Option<(u32, [u8; 8])>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
    Polyphase,
    Linear,
    None,
}

#[derive(Clone, Copy)]
struct SimpleFilter {
    b0: i32,
    a1: i32,
    y1: [i16; 2],
}

#[derive(Clone, Copy)]
struct BiquadFilter {
    a1: i32,
    a2: i32,
    b0: i32,
    b1: i32,
    b2: i32,
    x1: [i16; 2],
    x2: [i16; 2],
    y1: [i16; 2],
    y2: [i16; 2],
}

impl SimpleFilter {
    fn reset() -> SimpleFilter {
        SimpleFilter { b0: 1 << 15, a1: 0, y1: [0; 2] }
    }
    fn sample(&mut self, x: [i16; 2]) -> [i16; 2] {
        let mut y = [0i16; 2];
        for c in 0..2 {
            let v = (self.b0 * x[c] as i32 + self.a1 * self.y1[c] as i32) >> 15;
            y[c] = v.clamp(-32768, 32767) as i16;
        }
        self.y1 = y;
        y
    }
}

impl BiquadFilter {
    fn reset() -> BiquadFilter {
        BiquadFilter { a1: 0, a2: 0, b0: 1 << 14, b1: 0, b2: 0, x1: [0; 2], x2: [0; 2], y1: [0; 2], y2: [0; 2] }
    }
    fn sample(&mut self, x: [i16; 2]) -> [i16; 2] {
        let mut y = [0i16; 2];
        for c in 0..2 {
            let v = (self.b0 * x[c] as i32
                + self.b1 * self.x1[c] as i32
                + self.b2 * self.x2[c] as i32
                + self.a1 * self.y1[c] as i32
                + self.a2 * self.y2[c] as i32)
                >> 14;
            y[c] = v.clamp(-32768, 32767) as i16;
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

pub struct Source {
    pub id: usize,
    pub enabled: bool,
    sync_count: u16,
    rate: f32,
    interpolation: Interpolation,
    gain: [[f32; 4]; 3],
    gain_ramp_start: [[f32; 4]; 3],
    gain_ramp_active: [bool; 3],
    stereo: bool,
    format: u16,
    adpcm_coeffs: [i16; 16],
    adpcm_yn: [i16; 2],
    simple_enabled: bool,
    biquad_enabled: bool,
    simple: SimpleFilter,
    biquad: BiquadFilter,
    queue: Vec<Buffer>,
    playing: Option<Playing>,
    // the resampler: two input samples and the 24-bit fractional position between them
    prev: [i16; 2],
    cur: [i16; 2],
    frac: u64,
    // status
    current_buffer_id: u16,
    last_buffer_id: u16,
    buffer_update: bool,
    pub frame: Frame,
}

/// what a config parse changed in the region (written back by the caller)
pub struct Parsed {
    pub clear_dirty: bool,
    pub clear_buffers_dirty: bool,
}

impl Source {
    pub fn new(id: usize) -> Source {
        Source {
            id,
            enabled: false,
            sync_count: 0,
            rate: 1.0,
            interpolation: Interpolation::Polyphase,
            gain: [[0.0; 4]; 3],
            gain_ramp_start: [[0.0; 4]; 3],
            gain_ramp_active: [false; 3],
            stereo: false,
            format: ADPCM,
            adpcm_coeffs: [0; 16],
            adpcm_yn: [0; 2],
            simple_enabled: false,
            biquad_enabled: false,
            simple: SimpleFilter::reset(),
            biquad: BiquadFilter::reset(),
            queue: Vec::new(),
            playing: None,
            prev: [0; 2],
            cur: [0; 2],
            frac: 0,
            current_buffer_id: 0,
            last_buffer_id: 0,
            buffer_update: false,
            frame: [[0; 2]; SAMPLES],
        }
    }

    pub fn reset(&mut self) {
        *self = Source::new(self.id);
    }

    /// one frame: parse the configuration (from the read region), play, report the status
    pub fn tick(&mut self, bus: &dyn Bus, config: &[u8], coeffs: &[u8]) -> (Parsed, [u8; 12]) {
        let parsed = self.parse(bus, config, coeffs);
        if self.enabled {
            self.generate(bus);
        } else {
            self.frame = [[0; 2]; SAMPLES];
        }
        (parsed, self.status())
    }

    fn parse(&mut self, _bus: &dyn Bus, c: &[u8], coeffs: &[u8]) -> Parsed {
        let dirty = shared::u32_at(c, src::DIRTY);
        let mut parsed = Parsed { clear_dirty: dirty != 0, clear_buffers_dirty: false };
        if dirty == 0 {
            return parsed;
        }
        if dirty & src::RESET != 0 {
            self.reset();
        }
        if dirty & src::PARTIAL_RESET != 0 {
            self.queue.clear();
        }
        if dirty & src::ENABLE_DIRTY != 0 {
            self.enabled = c[src::ENABLE] != 0;
        }
        if dirty & src::SYNC_DIRTY != 0 {
            self.sync_count = shared::u16_at(c, src::SYNC_COUNT);
        }
        if dirty & src::RATE_DIRTY != 0 {
            let rate = shared::f32_at(c, src::RATE);
            // the firmware produces garbage for a non-positive rate; Azahar plays at 1.0
            self.rate = if rate > 0.0 && rate.is_finite() { rate } else { 1.0 };
        }
        if dirty & src::ADPCM_COEFFS_DIRTY != 0 {
            for i in 0..16 {
                self.adpcm_coeffs[i] = shared::u16_at(coeffs, i * 2) as i16;
            }
        }
        for mix in 0..3 {
            if dirty & (src::GAIN0_DIRTY << mix) != 0 {
                self.gain_ramp_start[mix] = self.gain[mix];
                self.gain_ramp_active[mix] = true;
                for ch in 0..4 {
                    self.gain[mix][ch] = shared::f32_at(c, src::GAIN + (mix * 4 + ch) * 4);
                }
            }
        }
        if dirty & src::FILTERS_ENABLED_DIRTY != 0 {
            let enabled = shared::u16_at(c, src::FILTERS_ENABLED);
            self.simple_enabled = enabled & 1 != 0;
            self.biquad_enabled = enabled & 2 != 0;
            if !self.simple_enabled {
                self.simple = SimpleFilter::reset();
            }
            if !self.biquad_enabled {
                self.biquad = BiquadFilter::reset();
            }
        }
        if dirty & src::SIMPLE_DIRTY != 0 {
            self.simple.b0 = shared::u16_at(c, src::SIMPLE) as i16 as i32;
            self.simple.a1 = shared::u16_at(c, src::SIMPLE + 2) as i16 as i32;
        }
        if dirty & src::BIQUAD_DIRTY != 0 {
            let at = |i: usize| shared::u16_at(c, src::BIQUAD + i * 2) as i16 as i32;
            self.biquad.a2 = at(0);
            self.biquad.a1 = at(1);
            self.biquad.b2 = at(2);
            self.biquad.b1 = at(3);
            self.biquad.b0 = at(4);
        }
        if dirty & src::INTERPOLATION_DIRTY != 0 {
            self.interpolation = match c[src::INTERPOLATION] {
                1 => Interpolation::Linear,
                2 => Interpolation::None,
                _ => Interpolation::Polyphase,
            };
        }
        let flags1 = shared::u16_at(c, src::FLAGS1);
        if dirty & (src::FORMAT_DIRTY | src::EMBEDDED_DIRTY) != 0 {
            self.format = (flags1 >> 2) & 3;
        }
        if dirty & (src::MONO_STEREO_DIRTY | src::EMBEDDED_DIRTY) != 0 {
            self.stereo = flags1 & 3 == 2;
        }
        let play_position =
            if dirty & src::PLAY_POSITION_DIRTY != 0 { shared::dsp_u32_at(c, src::PLAY_POSITION) } else { 0 };
        let flags2 = shared::u16_at(c, src::FLAGS2);
        if dirty & src::PARTIAL_EMBEDDED_DIRTY != 0 {
            // the title extends (or re-loops) the buffer being played: its length and loop flag
            if let Some(playing) = self.playing.as_mut() {
                playing.buffer.length = shared::dsp_u32_at(c, src::LENGTH);
                playing.buffer.looping = flags2 & 2 != 0;
                playing.cache.clear();
            }
        }
        if dirty & src::EMBEDDED_DIRTY != 0 {
            let length = shared::dsp_u32_at(c, src::LENGTH);
            // a negative length (a title's underflowed computation) is not played (Azahar)
            if (length as i32) >= 0 {
                self.queue.push(Buffer {
                    address: shared::dsp_u32_at(c, src::ADDRESS),
                    length,
                    adpcm_yn: [
                        shared::u16_at(c, src::ADPCM_YN) as i16,
                        shared::u16_at(c, src::ADPCM_YN + 2) as i16,
                    ],
                    adpcm_dirty: flags2 & 1 != 0,
                    looping: flags2 & 2 != 0,
                    id: shared::u16_at(c, src::BUFFER_ID),
                    stereo: self.stereo,
                    format: self.format,
                    from_queue: false,
                    play_position,
                    has_played: false,
                });
            }
        }
        if dirty & src::QUEUE_DIRTY != 0 {
            let mask = shared::u16_at(c, src::BUFFERS_DIRTY);
            for i in 0..4 {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let b = src::BUFFERS + i * shared::BUFFER_SIZE;
                let length = shared::dsp_u32_at(c, b + 4);
                if (length as i32) < 0 {
                    continue;
                }
                self.queue.push(Buffer {
                    address: shared::dsp_u32_at(c, b),
                    length,
                    adpcm_yn: [shared::u16_at(c, b + 10) as i16, shared::u16_at(c, b + 12) as i16],
                    adpcm_dirty: c[b + 14] != 0,
                    looping: c[b + 15] != 0,
                    id: shared::u16_at(c, b + 16),
                    stereo: self.stereo,
                    format: self.format,
                    from_queue: true,
                    play_position: 0,
                    has_played: false,
                });
            }
            parsed.clear_buffers_dirty = true;
        }
        parsed
    }

    /// the next buffer (lowest id first); false when the queue is empty
    fn dequeue(&mut self, bus: &dyn Bus) -> bool {
        let Some(index) = (0..self.queue.len()).min_by_key(|&i| self.queue[i].id) else {
            return false;
        };
        let mut buffer = self.queue.remove(index);
        if buffer.adpcm_dirty {
            self.adpcm_yn = buffer.adpcm_yn;
        }
        // the DSP's DMA ignores the low two address bits
        buffer.address &= !3;
        let start = if buffer.has_played { 0 } else { buffer.play_position };
        self.current_buffer_id = buffer.id;
        self.last_buffer_id = 0;
        self.buffer_update = buffer.from_queue && !buffer.has_played;
        if buffer.looping {
            let mut again = buffer;
            again.has_played = true;
            self.queue.push(again);
        }
        let mut probe = [0u8; 1];
        if !bus.read_phys(buffer.address, &mut probe) {
            DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            LAST_DROPPED.store(buffer.address, std::sync::atomic::Ordering::Relaxed);
            // an address no memory backs: the buffer is dropped (Azahar logs and moves on)
            return true;
        }
        self.playing = Some(Playing { buffer, pos: 0, cache: Vec::new(), cache_start: 0, adpcm_frame: None });
        for _ in 0..start {
            if self.fetch(bus).is_none() {
                break;
            }
        }
        true
    }

    /// the next sample of the buffer being played, read from guest memory
    fn fetch(&mut self, bus: &dyn Bus) -> Option<[i16; 2]> {
        let coeffs = self.adpcm_coeffs;
        let playing = self.playing.as_mut()?;
        let b = playing.buffer;
        if playing.pos >= b.length {
            return None;
        }
        let pos = playing.pos;
        playing.pos += 1;
        match b.format {
            ADPCM => {
                let frame = pos / 14;
                let within = pos % 14;
                if playing.adpcm_frame.map(|f| f.0) != Some(frame) {
                    let mut bytes = [0u8; 8];
                    bus.read_phys(b.address + frame * 8, &mut bytes);
                    playing.adpcm_frame = Some((frame, bytes));
                }
                let bytes = playing.adpcm_frame.unwrap().1;
                let header = bytes[0] as i32;
                let byte = bytes[1 + (within / 2) as usize];
                let nibble = if within % 2 == 0 { byte >> 4 } else { byte & 0xF };
                let sample = adpcm_sample(nibble, header, &coeffs, &mut self.adpcm_yn);
                Some([sample, sample])
            }
            format => {
                let channels = if b.stereo { 2 } else { 1 };
                let width = if format == PCM8 { 1 } else { 2 };
                if pos < playing.cache_start || pos >= playing.cache_start + playing.cache.len() as u32 {
                    let count = CHUNK.min(b.length - pos);
                    let mut raw = vec![0u8; (count * channels * width) as usize];
                    bus.read_phys(b.address + pos * channels * width, &mut raw);
                    playing.cache = decode_pcm(&raw, format, b.stereo);
                    playing.cache_start = pos;
                }
                playing.cache.get((pos - playing.cache_start) as usize).copied()
            }
        }
    }

    /// the next input sample, moving to the next buffer when this one ends
    fn next_input(&mut self, bus: &dyn Bus) -> Option<[i16; 2]> {
        if let Some(sample) = self.fetch(bus) {
            return Some(sample);
        }
        self.playing = None;
        if self.dequeue(bus) {
            return self.fetch(bus);
        }
        None
    }

    fn generate(&mut self, bus: &dyn Bus) {
        self.frame = [[0; 2]; SAMPLES];
        // a looping PCM buffer is re-read every frame (the title may refill it while it plays)
        if let Some(playing) = self.playing.as_mut() {
            playing.cache.clear();
        }
        if self.playing.is_none() {
            if self.dequeue(bus) {
                return;
            }
            self.enabled = false;
            self.buffer_update = true;
            self.last_buffer_id = self.current_buffer_id;
            self.current_buffer_id = 0;
            return;
        }
        let step = (self.rate as f64 * ONE as f64) as u64;
        let mut out = 0;
        'frame: while out < SAMPLES {
            self.frame[out] = match self.interpolation {
                Interpolation::None => self.prev,
                _ => {
                    let mut s = [0i16; 2];
                    for c in 0..2 {
                        let delta = (self.cur[c] as i64 - self.prev[c] as i64).clamp(-32768, 32767);
                        s[c] = (self.prev[c] as i64 + (self.frac as i64 * delta) / ONE as i64) as i16;
                    }
                    s
                }
            };
            out += 1;
            self.frac += step;
            while self.frac >= ONE {
                self.frac -= ONE;
                self.prev = self.cur;
                match self.next_input(bus) {
                    Some(sample) => self.cur = sample,
                    None => break 'frame,
                }
            }
        }
        if self.simple_enabled || self.biquad_enabled {
            for s in self.frame.iter_mut() {
                if self.simple_enabled {
                    *s = self.simple.sample(*s);
                }
                if self.biquad_enabled {
                    *s = self.biquad.sample(*s);
                }
            }
        }
    }

    /// this voice's frame into one intermediate quad mix (gains ramped over the frame after a
    /// change): q0 += g0 L, q1 += g1 R, q2 += g2 L, q3 += g3 R
    pub fn mix_into(&mut self, dest: &mut QuadFrame, mix: usize) {
        let gains = self.gain[mix];
        if !self.enabled {
            self.gain_ramp_start[mix] = gains;
            self.gain_ramp_active[mix] = false;
            return;
        }
        let ramp = self.gain_ramp_active[mix];
        let start = self.gain_ramp_start[mix];
        let scale = 1.0 / (SAMPLES - 1) as f32;
        for (i, sample) in self.frame.iter().enumerate() {
            let p = i as f32 * scale;
            let g = |c: usize| if ramp { start[c] + (gains[c] - start[c]) * p } else { gains[c] };
            dest[i][0] += (g(0) * sample[0] as f32) as i32;
            dest[i][1] += (g(1) * sample[1] as f32) as i32;
            dest[i][2] += (g(2) * sample[0] as f32) as i32;
            dest[i][3] += (g(3) * sample[1] as f32) as i32;
        }
        if ramp {
            self.gain_ramp_start[mix] = gains;
            self.gain_ramp_active[mix] = false;
        }
    }

    /// the status entry (12 bytes): enabled, buffer-id dirty, sync count, position, current and
    /// last buffer ids
    pub fn status(&mut self) -> [u8; 12] {
        let mut s = [0u8; 12];
        s[0] = self.enabled as u8;
        s[1] = self.buffer_update as u8;
        self.buffer_update = false;
        shared::put_u16(&mut s, 2, self.sync_count);
        let position = self.playing.as_ref().map(|p| p.pos).unwrap_or(0);
        shared::put_dsp_u32(&mut s, 4, position);
        shared::put_u16(&mut s, 8, self.current_buffer_id);
        shared::put_u16(&mut s, 10, self.last_buffer_id);
        s
    }

    /// `id:format/buffer@position+queued` while enabled (the boot log's voice line)
    pub fn summary(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let (buffer, position, length) =
            self.playing.as_ref().map(|p| (p.buffer.id, p.pos, p.buffer.length)).unwrap_or((0, 0, 0));
        Some(format!(
            "{}:{}{}/{buffer}@{position}of{length}+{}",
            self.id,
            ["pcm8", "pcm16", "adpcm", "?"][(self.format & 3) as usize],
            if self.stereo { "s" } else { "" },
            self.queue.len()
        ))
    }

    pub fn playing_id(&self) -> Option<u16> {
        self.playing.as_ref().map(|p| p.buffer.id)
    }
}

/// one GC-ADPCM nibble: `y = (x * scale << 11 + 0x400 + c1 y1 + c2 y2) >> 11`, clamped
pub fn adpcm_sample(nibble: u8, header: i32, coeffs: &[i16; 16], yn: &mut [i16; 2]) -> i16 {
    let signed = if nibble >= 8 { nibble as i32 - 16 } else { nibble as i32 };
    let scale = 1 << (header & 0xF);
    let idx = ((header >> 4) & 7) as usize;
    let (c1, c2) = (coeffs[idx * 2] as i32, coeffs[idx * 2 + 1] as i32);
    let value = (((signed * scale) << 11) + 0x400 + c1 * yn[0] as i32 + c2 * yn[1] as i32) >> 11;
    let value = value.clamp(-32768, 32767) as i16;
    yn[1] = yn[0];
    yn[0] = value;
    value
}

/// PCM8 (`s << 8`) / PCM16 little-endian, mono duplicated to both channels
pub fn decode_pcm(raw: &[u8], format: u16, stereo: bool) -> Vec<[i16; 2]> {
    let samples: Vec<i16> = if format == PCM8 {
        raw.iter().map(|&b| ((b as u16) << 8) as i16).collect()
    } else {
        raw.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
    };
    if stereo {
        samples.chunks_exact(2).map(|c| [c[0], c[1]]).collect()
    } else {
        samples.iter().map(|&s| [s, s]).collect()
    }
}
