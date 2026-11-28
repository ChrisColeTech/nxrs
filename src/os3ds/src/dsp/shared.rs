//! The audio firmware's shared memory: two 0x8000-byte regions of DSP RAM the application and the
//! DSP exchange every audio frame (Azahar `audio_core/hle/shared_memory.h`). Offsets are bytes
//! from a region's start; the DSP-word address the Audio pipe reports is `0x8000 + offset / 2`.
//!
//! The DSP is a 16-bit machine: its 32-bit fields appear to the ARM11 with the two halves swapped
//! ("middle-endian", `dsp_u32`); floats, the dirty words and the intermediate mix samples are
//! plain little-endian.

/// the DSP RAM as the application maps it
pub const DSP_RAM: u32 = 0x1FF0_0000;
pub const DSP_RAM_SIZE: u32 = 0x8_0000;
/// the two regions (app virtual = DSP physical)
pub const REGION0: u32 = DSP_RAM + 0x5_0000;
pub const REGION1: u32 = DSP_RAM + 0x7_0000;
pub const REGION_SIZE: usize = 0x8000;

pub const SOURCES: usize = 24;
pub const SAMPLES: usize = 160;
/// the DSP's output rate (Azahar `native_sample_rate`)
pub const RATE: u32 = 32_728;

// the 15 structures, in memory order
pub const DSP_STATUS: usize = 0x800;
pub const DSP_DEBUG: usize = 0x820;
pub const FINAL_SAMPLES: usize = 0xA80;
pub const SOURCE_STATUS: usize = 0xD00;
pub const COMPRESSOR: usize = 0xE20;
pub const DSP_CONFIG: usize = 0x2860;
pub const INTERMEDIATE: usize = 0x2924;
pub const SOURCE_CONFIG: usize = 0x3D24;
pub const ADPCM_COEFFS: usize = 0x4F24;
pub const UNKNOWN10: usize = 0x5224;
pub const UNKNOWN11: usize = 0x5424;
pub const UNKNOWN12: usize = 0x55A4;
pub const UNKNOWN13: usize = 0x58A4;
pub const UNKNOWN14: usize = 0x58B8;
pub const FRAME_COUNTER: usize = 0x7FFE;

pub const SOURCE_CONFIG_SIZE: usize = 192;
pub const SOURCE_STATUS_SIZE: usize = 12;
pub const BUFFER_SIZE: usize = 20;
/// one intermediate mix (4 channels x 160 s32)
pub const MIX_SAMPLES_SIZE: usize = 4 * SAMPLES * 4;

/// the Audio pipe's reply: the structure count, then each structure's DSP-word address, in the
/// firmware's pipe order (frame counter, source configurations, source statuses, ADPCM
/// coefficients, DSP configuration, DSP status, final samples, intermediate mix samples,
/// compressor, debug, unknown 10-14)
pub fn struct_addresses() -> [u16; 15] {
    [
        FRAME_COUNTER,
        SOURCE_CONFIG,
        SOURCE_STATUS,
        ADPCM_COEFFS,
        DSP_CONFIG,
        DSP_STATUS,
        FINAL_SAMPLES,
        INTERMEDIATE,
        COMPRESSOR,
        DSP_DEBUG,
        UNKNOWN10,
        UNKNOWN11,
        UNKNOWN12,
        UNKNOWN13,
        UNKNOWN14,
    ]
    .map(|offset| 0x8000 + (offset / 2) as u16)
}

// source configuration fields (offsets inside one 192-byte entry)
pub mod src {
    pub const DIRTY: usize = 0;
    pub const GAIN: usize = 4;
    pub const RATE: usize = 52;
    pub const INTERPOLATION: usize = 56;
    pub const FILTERS_ENABLED: usize = 58;
    pub const SIMPLE: usize = 60;
    pub const BIQUAD: usize = 64;
    pub const BUFFERS_DIRTY: usize = 74;
    pub const BUFFERS: usize = 76;
    pub const ENABLE: usize = 160;
    pub const SYNC_COUNT: usize = 162;
    pub const PLAY_POSITION: usize = 164;
    pub const ADDRESS: usize = 172;
    pub const LENGTH: usize = 176;
    pub const FLAGS1: usize = 180;
    pub const ADPCM_PS: usize = 182;
    pub const ADPCM_YN: usize = 184;
    pub const FLAGS2: usize = 188;
    pub const BUFFER_ID: usize = 190;

    // dirty bits
    pub const FORMAT_DIRTY: u32 = 1 << 0;
    pub const MONO_STEREO_DIRTY: u32 = 1 << 1;
    pub const ADPCM_COEFFS_DIRTY: u32 = 1 << 2;
    pub const PARTIAL_EMBEDDED_DIRTY: u32 = 1 << 3;
    pub const PARTIAL_RESET: u32 = 1 << 4;
    pub const ENABLE_DIRTY: u32 = 1 << 16;
    pub const INTERPOLATION_DIRTY: u32 = 1 << 17;
    pub const RATE_DIRTY: u32 = 1 << 18;
    pub const QUEUE_DIRTY: u32 = 1 << 19;
    pub const LOOP_DIRTY: u32 = 1 << 20;
    pub const PLAY_POSITION_DIRTY: u32 = 1 << 21;
    pub const FILTERS_ENABLED_DIRTY: u32 = 1 << 22;
    pub const SIMPLE_DIRTY: u32 = 1 << 23;
    pub const BIQUAD_DIRTY: u32 = 1 << 24;
    pub const GAIN0_DIRTY: u32 = 1 << 25;
    pub const SYNC_DIRTY: u32 = 1 << 28;
    pub const RESET: u32 = 1 << 29;
    pub const EMBEDDED_DIRTY: u32 = 1 << 30;
}

// DSP configuration fields
pub mod cfg {
    pub const DIRTY: usize = 0;
    pub const MASTER_VOLUME: usize = 4;
    pub const AUX_RETURN_VOLUME: usize = 8;
    pub const OUTPUT_FORMAT: usize = 22;
    pub const AUX_BUS_ENABLE: usize = 40;
    pub const DELAY_EFFECT: usize = 44;
    pub const REVERB_EFFECT: usize = 84;

    pub const AUX_BUS0_DIRTY: u32 = 1 << 8;
    pub const AUX_BUS1_DIRTY: u32 = 1 << 9;
    pub const DELAY0_DIRTY: u32 = 1 << 10;
    pub const DELAY1_DIRTY: u32 = 1 << 11;
    pub const REVERB0_DIRTY: u32 = 1 << 12;
    pub const REVERB1_DIRTY: u32 = 1 << 13;
    pub const MASTER_VOLUME_DIRTY: u32 = 1 << 16;
    pub const AUX_RETURN0_DIRTY: u32 = 1 << 24;
    pub const AUX_RETURN1_DIRTY: u32 = 1 << 25;
    pub const OUTPUT_FORMAT_DIRTY: u32 = 1 << 26;
}

/// little-endian field reads/writes over a region image
pub fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

pub fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

pub fn f32_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(bytes, at))
}

/// a DSP 32-bit field: the 16-bit halves swapped
pub fn dsp_u32_at(bytes: &[u8], at: usize) -> u32 {
    u32_at(bytes, at).rotate_left(16)
}

pub fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

pub fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put_dsp_u32(bytes: &mut [u8], at: usize, value: u32) {
    put_u32(bytes, at, value.rotate_left(16));
}

/// which region the DSP reads this frame: the one with the higher frame counter, unless the
/// counter wrapped (0xFFFF beside anything but 0xFFFE means the other one is newer)
pub fn read_region(counter0: u16, counter1: u16) -> usize {
    if counter0 == 0xFFFF && counter1 != 0xFFFE {
        return 1;
    }
    if counter1 == 0xFFFF && counter0 != 0xFFFE {
        return 0;
    }
    if counter0 > counter1 {
        0
    } else {
        1
    }
}
