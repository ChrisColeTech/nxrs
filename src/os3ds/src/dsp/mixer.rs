//! The firmware's final stage (Azahar `audio_core/hle/mixers.cpp`): three intermediate quad mixes
//! (mix 0 by the master volume; mixes 1 and 2 through the aux buses, which hand the samples to the
//! application through the intermediate-mix structure when enabled and take its edited samples
//! back the next frame, by their return volumes), downmixed to stereo (or mono) into the final
//! frame. Plus the host side: the 32,728 Hz final frames resampled to the sink's 48 kHz.

use super::shared::{self, cfg, MIX_SAMPLES_SIZE, SAMPLES};
use super::source::{Frame, QuadFrame};

pub const MONO: u16 = 0;
pub const STEREO: u16 = 1;

pub struct Mixers {
    volume: [f32; 3],
    aux_enable: [bool; 2],
    output_format: u16,
    buffers: [QuadFrame; 3],
    /// delay/reverb configured with the effect enabled (not built: named in the ledger)
    pub effects_requested: bool,
}

impl Default for Mixers {
    fn default() -> Mixers {
        Mixers {
            volume: [0.0; 3],
            aux_enable: [false; 2],
            output_format: STEREO,
            buffers: [[[0; 4]; SAMPLES]; 3],
            effects_requested: false,
        }
    }
}

fn clamp16(v: i32) -> i16 {
    v.clamp(-32768, 32767) as i16
}

impl Mixers {
    /// parses the DSP configuration (returns whether its dirty word must be cleared), runs the
    /// aux return/send and the final mix. `read_mix`/`write_mix` are the two regions'
    /// intermediate-mix structures (2 x 4 x 160 little-endian s32, channel-major).
    pub fn tick(&mut self, config: &[u8], read_mix: &[u8], write_mix: &mut [u8], input: &[QuadFrame; 3]) -> (bool, Frame) {
        let dirty = shared::u32_at(config, cfg::DIRTY);
        if dirty != 0 {
            if dirty & cfg::AUX_BUS0_DIRTY != 0 {
                self.aux_enable[0] = shared::u16_at(config, cfg::AUX_BUS_ENABLE) != 0;
            }
            if dirty & cfg::AUX_BUS1_DIRTY != 0 {
                self.aux_enable[1] = shared::u16_at(config, cfg::AUX_BUS_ENABLE + 2) != 0;
            }
            if dirty & cfg::MASTER_VOLUME_DIRTY != 0 {
                self.volume[0] = shared::f32_at(config, cfg::MASTER_VOLUME);
            }
            if dirty & cfg::AUX_RETURN0_DIRTY != 0 {
                self.volume[1] = shared::f32_at(config, cfg::AUX_RETURN_VOLUME);
            }
            if dirty & cfg::AUX_RETURN1_DIRTY != 0 {
                self.volume[2] = shared::f32_at(config, cfg::AUX_RETURN_VOLUME + 4);
            }
            if dirty & cfg::OUTPUT_FORMAT_DIRTY != 0 {
                self.output_format = shared::u16_at(config, cfg::OUTPUT_FORMAT);
            }
            // delay/reverb: requested when an effect's enable word is set with its dirty bit
            let delay_on = |i: usize| shared::u16_at(config, cfg::DELAY_EFFECT + i * 20 + 2) != 0;
            if (dirty & cfg::DELAY0_DIRTY != 0 && delay_on(0)) || (dirty & cfg::DELAY1_DIRTY != 0 && delay_on(1))
                || dirty & (cfg::REVERB0_DIRTY | cfg::REVERB1_DIRTY) != 0
            {
                self.effects_requested = true;
            }
        }
        // aux return: the application's (possibly edited) samples from the read region
        for bus in 0..2 {
            if self.aux_enable[bus] {
                let base = bus * MIX_SAMPLES_SIZE;
                for s in 0..SAMPLES {
                    for c in 0..4 {
                        self.buffers[bus + 1][s][c] = shared::u32_at(read_mix, base + (c * SAMPLES + s) * 4) as i32;
                    }
                }
            }
        }
        // aux send: this frame's mixes 1/2 to the application (or straight to the final mix)
        self.buffers[0] = input[0];
        for bus in 0..2 {
            if self.aux_enable[bus] {
                let base = bus * MIX_SAMPLES_SIZE;
                for s in 0..SAMPLES {
                    for c in 0..4 {
                        shared::put_u32(write_mix, base + (c * SAMPLES + s) * 4, input[bus + 1][s][c] as u32);
                    }
                }
            } else {
                self.buffers[bus + 1] = input[bus + 1];
            }
        }
        let mut out: Frame = [[0; 2]; SAMPLES];
        for mix in 0..3 {
            let gain = self.volume[mix];
            for (s, q) in self.buffers[mix].iter().enumerate() {
                let (l, r) = if self.output_format == MONO {
                    let m = clamp16(((gain * q[0] as f32 + gain * q[1] as f32 + gain * q[2] as f32 + gain * q[3] as f32) / 2.0) as i32);
                    (m, m)
                } else {
                    (clamp16((gain * q[0] as f32 + gain * q[2] as f32) as i32), clamp16((gain * q[1] as f32 + gain * q[3] as f32) as i32))
                };
                out[s][0] = clamp16(out[s][0] as i32 + l as i32);
                out[s][1] = clamp16(out[s][1] as i32 + r as i32);
            }
        }
        (dirty != 0, out)
    }
}

/// linear resampling from the DSP's 32,728 Hz to the sink's 48 kHz, its phase carried from frame
/// to frame
pub struct Resampler {
    from: u32,
    to: u32,
    /// the position of the next output sample, in input samples (fixed point, `to` units)
    phase: u64,
    last: [i16; 2],
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler { from, to, phase: 0, last: [0; 2] }
    }

    /// one frame in; interleaved stereo out (about `len * to / from` frames)
    pub fn push(&mut self, input: &[[i16; 2]]) -> Vec<i16> {
        let mut out = Vec::with_capacity(input.len() * 2 * self.to as usize / self.from as usize + 4);
        let to = self.to as u64;
        let len = input.len() as u64;
        // sample k of the extended input: k = 0 is the previous frame's last sample
        let at = |k: u64| if k == 0 { self.last } else { input[(k - 1) as usize] };
        while self.phase < len * to {
            let k = self.phase / to;
            let frac = (self.phase % to) as i64;
            let (a, b) = (at(k), at(k + 1));
            for c in 0..2 {
                out.push((a[c] as i64 + (b[c] as i64 - a[c] as i64) * frac / to as i64) as i16);
            }
            self.phase += self.from as u64;
        }
        self.phase -= len * to;
        if let Some(&last) = input.last() {
            self.last = last;
        }
        out
    }
}
