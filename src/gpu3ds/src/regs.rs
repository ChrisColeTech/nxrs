//! PICA200 internal register ids and field decode (3dbrew `GPU/Internal Registers`; Citra/Azahar
//! `video_core/regs_*.h`). Register ids are word indices (the command list's 16-bit id).

pub const COUNT: usize = 0x300;

pub const FINALIZE: u16 = 0x010;
pub const CULL_MODE: u16 = 0x040;
pub const VIEWPORT_WIDTH: u16 = 0x041;
pub const VIEWPORT_HEIGHT: u16 = 0x043;
pub const DEPTH_SCALE: u16 = 0x04D;
pub const DEPTH_OFFSET: u16 = 0x04E;
pub const VS_OUTPUT_TOTAL: u16 = 0x04F;
pub const VS_OUTPUT_MAP: u16 = 0x050;
pub const SCISSOR_MODE: u16 = 0x065;
pub const SCISSOR_MIN: u16 = 0x066;
pub const SCISSOR_MAX: u16 = 0x067;
pub const VIEWPORT_CORNER: u16 = 0x068;
pub const DEPTHMAP_ENABLE: u16 = 0x06D;

pub const TEXTURE_CONFIG: u16 = 0x080;
/// the three texture units' first register (border colour); size +1, params +2, lod +3, address +4
pub const TEXTURE_UNIT: [u16; 3] = [0x081, 0x091, 0x099];
pub const TEXTURE_FORMAT: [u16; 3] = [0x08E, 0x096, 0x09E];
pub const LIGHTING_ENABLE: u16 = 0x08F;
pub const PROCTEX_ENABLE_BIT: u32 = 1 << 3;

pub const TEV_STAGE: [u16; 6] = [0x0C0, 0x0C8, 0x0D0, 0x0D8, 0x0F0, 0x0F8];
/// fog mode (bits 0-2: 5 fog, 7 gas), the combiner buffer update masks (8-15), fog flip (16)
pub const TEV_BUFFER_CONFIG: u16 = 0x0E0;
pub const FOG_COLOR: u16 = 0x0E1;
pub const FOG_LUT_INDEX: u16 = 0x0E6;
pub const FOG_LUT_DATA: u16 = 0x0E8; // .. 0x0EF
pub const TEV_BUFFER_COLOR: u16 = 0x0FD;

/// fragment lighting (Azahar `regs_lighting.h`): 8 sources of 0x10 words from `LIGHT_SOURCE`
pub const LIGHT_SOURCE: u16 = 0x140;
pub const LIGHT_GLOBAL_AMBIENT: u16 = 0x1C0;
pub const LIGHT_MAX_INDEX: u16 = 0x1C2;
pub const LIGHT_CONFIG0: u16 = 0x1C3;
pub const LIGHT_CONFIG1: u16 = 0x1C4;
pub const LIGHT_LUT_CONFIG: u16 = 0x1C5;
pub const LIGHT_DISABLE: u16 = 0x1C6;
pub const LIGHT_LUT_DATA: u16 = 0x1C8; // .. 0x1CF
pub const LIGHT_LUT_ABS: u16 = 0x1D0;
pub const LIGHT_LUT_INPUT: u16 = 0x1D1;
pub const LIGHT_LUT_SCALE: u16 = 0x1D2;
pub const LIGHT_SLOTS: u16 = 0x1D9;

pub const COLOR_OPERATION: u16 = 0x100;
pub const BLEND_FUNC: u16 = 0x101;
pub const LOGIC_OP: u16 = 0x102;
pub const BLEND_COLOR: u16 = 0x103;
pub const ALPHA_TEST: u16 = 0x104;
pub const STENCIL_TEST: u16 = 0x105;
pub const STENCIL_OP: u16 = 0x106;
pub const DEPTH_COLOR_MASK: u16 = 0x107;
pub const FRAMEBUFFER_INVALIDATE: u16 = 0x110;
pub const FRAMEBUFFER_FLUSH: u16 = 0x111;
pub const COLOR_BUFFER_WRITE: u16 = 0x113;
pub const DEPTH_BUFFER_WRITE: u16 = 0x115;
pub const DEPTH_FORMAT: u16 = 0x116;
pub const COLOR_FORMAT: u16 = 0x117;
pub const DEPTH_ADDRESS: u16 = 0x11C;
pub const COLOR_ADDRESS: u16 = 0x11D;
pub const FRAMEBUFFER_SIZE: u16 = 0x11E;

pub const ATTRIB_BASE: u16 = 0x200;
pub const ATTRIB_FORMAT_LOW: u16 = 0x201;
pub const ATTRIB_FORMAT_HIGH: u16 = 0x202;
pub const ATTRIB_LOADER: u16 = 0x203;
pub const INDEX_ARRAY: u16 = 0x227;
pub const VERTEX_COUNT: u16 = 0x228;
/// use_gs (bits 0-1: 2 = the geometry shader runs), variable_primitive (bit 31)
pub const GEOMETRY_CONFIG: u16 = 0x229;
pub const GS_EXCLUSIVE: u16 = 0x244;
/// the vertex program's output count - 1 when a geometry shader follows
pub const VS_OUTPUT_TOTAL_A: u16 = 0x24A;
/// mode (bits 0-7: 0 point, 1 variable primitive, 2 fixed primitive), fixed vertex count - 1
/// (8-11), stride - 1 (12-15), start uniform (16-23)
pub const GS_CONFIG: u16 = 0x252;
pub const GS_MAIN_VERTICES: u16 = 0x254;
pub const VERTEX_OFFSET: u16 = 0x22A;
pub const DRAW_ARRAYS: u16 = 0x22E;
pub const DRAW_ELEMENTS: u16 = 0x22F;
pub const FIXED_ATTRIB_INDEX: u16 = 0x232;
pub const FIXED_ATTRIB_DATA: u16 = 0x233;
pub const CMDBUF_SIZE: [u16; 2] = [0x238, 0x239];
pub const CMDBUF_ADDRESS: [u16; 2] = [0x23A, 0x23B];
pub const CMDBUF_JUMP: [u16; 2] = [0x23C, 0x23D];
pub const PRIMITIVE_CONFIG: u16 = 0x25E;

/// the vertex shader unit's base; the geometry shader unit is the same layout at `GS_BASE`
pub const VS_BASE: u16 = 0x2B0;
pub const GS_BASE: u16 = 0x280;
/// offsets from a shader unit's base
pub const SH_BOOL: u16 = 0x0;
pub const SH_INT: u16 = 0x1;
pub const SH_INPUT_COUNT: u16 = 0x9;
pub const SH_ENTRY: u16 = 0xA;
pub const SH_INPUT_MAP_LOW: u16 = 0xB;
pub const SH_INPUT_MAP_HIGH: u16 = 0xC;
pub const SH_OUTPUT_MASK: u16 = 0xD;
pub const SH_FLOAT_INDEX: u16 = 0x10;
pub const SH_FLOAT_DATA: u16 = 0x11; // .. 0x18
pub const SH_CODE_INDEX: u16 = 0x1B;
pub const SH_CODE_DATA: u16 = 0x1C; // .. 0x23
pub const SH_DESC_INDEX: u16 = 0x25;
pub const SH_DESC_DATA: u16 = 0x26; // .. 0x2D

/// a float24 (1 sign, 7 exponent bias 63, 16 mantissa) as f32 (Citra `float24::FromRaw`)
pub fn f24(raw: u32) -> f32 {
    let raw = raw & 0xFF_FFFF;
    let sign = (raw >> 23) << 31;
    if raw & 0x7F_FFFF == 0 {
        return f32::from_bits(sign);
    }
    let exponent = (raw >> 16) & 0x7F;
    let mantissa = raw & 0xFFFF;
    let bits = if exponent == 0x7F {
        sign | (0xFF << 23) | (mantissa << 7)
    } else {
        sign | ((exponent + 64) << 23) | (mantissa << 7)
    };
    f32::from_bits(bits)
}

/// a PICA float of `mantissa` + `exponent` bits and a sign as f32 (Citra `Float<M, E>::FromRaw`:
/// bias 128 - 2^(E-1) into f32's, no denormals, all-ones exponent is inf/nan)
pub fn pica_float(raw: u32, mantissa: u32, exponent: u32) -> f32 {
    let width = mantissa + exponent + 1;
    let raw = raw & ((1u32 << width) - 1);
    let sign = (raw >> (mantissa + exponent)) << 31;
    if raw & ((1 << (width - 1)) - 1) == 0 {
        return f32::from_bits(sign);
    }
    let mut e = (raw >> mantissa) & ((1 << exponent) - 1);
    e = if e == (1 << exponent) - 1 { 0xFF } else { e + 128 - (1 << (exponent - 1)) };
    f32::from_bits(sign | ((raw & ((1 << mantissa) - 1)) << (23 - mantissa)) | (e << 23))
}

/// float16 (10-bit mantissa, 5-bit exponent): light positions
pub fn f16(raw: u32) -> f32 {
    pica_float(raw, 10, 5)
}

/// float20 (12-bit mantissa, 7-bit exponent): distance attenuation bias and scale
pub fn f20(raw: u32) -> f32 {
    pica_float(raw, 12, 7)
}

/// a light colour word (b bits 0-9, g 10-19, r 20-29; 255 is 1.0) as rgb
pub fn light_color(w: u32) -> [f32; 4] {
    [((w >> 20) & 0x3FF) as f32 / 255.0, ((w >> 10) & 0x3FF) as f32 / 255.0, (w & 0x3FF) as f32 / 255.0, 0.0]
}

/// a lighting LUT entry (value 0.0.12 in bits 0-11, difference 0.0.11 in 12-22, its sign in 23)
pub fn light_lut_entry(raw: u32) -> [f32; 2] {
    let diff = ((raw >> 12) & 0x7FF) as f32 / 2047.0;
    [(raw & 0xFFF) as f32 / 4095.0, if raw & (1 << 23) != 0 { -diff } else { diff }]
}

/// a fog LUT entry (difference 1.1.11 signed in bits 0-12, value 0.0.11 in 13-23)
pub fn fog_lut_entry(raw: u32) -> [f32; 2] {
    let diff = ((raw as i32) << 19 >> 19) as f32 / 2047.0;
    [((raw >> 13) & 0x7FF) as f32 / 2047.0, diff]
}

/// four float24 values packed in three words, w first (uniform and fixed-attribute uploads):
/// returns [x, y, z, w]
pub fn unpack_f24x4(words: &[u32; 3]) -> [f32; 4] {
    let w = words[0] >> 8;
    let z = ((words[0] & 0xFF) << 16) | (words[1] >> 16);
    let y = ((words[1] & 0xFFFF) << 8) | (words[2] >> 24);
    let x = words[2] & 0xFF_FFFF;
    [f24(x), f24(y), f24(z), f24(w)]
}

/// a command-list header (3dbrew `GPU/Internal Registers`, "command header")
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub id: u16,
    pub mask: u32,
    pub extra: u32,
    pub consecutive: bool,
}

impl Header {
    pub fn decode(word: u32) -> Header {
        Header {
            id: (word & 0xFFFF) as u16,
            mask: (word >> 16) & 0xF,
            extra: (word >> 20) & 0xFF,
            consecutive: word >> 31 != 0,
        }
    }
}

/// the byte-enable mask as a bit mask
pub fn expand_mask(mask: u32) -> u32 {
    (0..4).filter(|i| mask & (1 << i) != 0).fold(0, |m, i| m | (0xFF << (i * 8)))
}

/// the framebuffer's (width, height) from `FRAMEBUFFER_SIZE`
pub fn framebuffer_size(word: u32) -> (u32, u32) {
    (word & 0x7FF, ((word >> 12) & 0x3FF) + 1)
}

/// the PICA compare functions (never, always, eq, ne, lt, le, gt, ge) as GLSL operators
pub fn compare_glsl(func: u32) -> Option<&'static str> {
    match func & 7 {
        2 => Some("=="),
        3 => Some("!="),
        4 => Some("<"),
        5 => Some("<="),
        6 => Some(">"),
        7 => Some(">="),
        _ => None,
    }
}
