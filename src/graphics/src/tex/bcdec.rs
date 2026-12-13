//! BC1-BC5 and BC7 decoded on the CPU, for a device whose GPU has no BC formats (docs/47 C2.1, C2.7).
//!
//! Switch games ship most of their textures block-compressed as BC. Desktop GPUs and Apple silicon Macs sample
//! them directly; an iPhone or iPad GPU below the A17 Pro / M1 has only ASTC and ETC (the first iPad run, an A14:
//! `format BC3_UNORM_BLOCK … is not supported by the device`, and every such texture black). There the image is made
//! RGBA8 and each level is decoded here when it is uploaded (`vk::image`), the way a 3-component format is expanded.
//!
//! A block's texels are four bytes each: BC4 as (r, 0, 0, 1) and BC5 as (r, g, 0, 1), which is what sampling the
//! block format gives. The image keeps only the channels the format has (`decode_packed`): `R8` for BC4, `R8G8`
//! for BC5, RGBA8 for the rest; sampling `R8` gives (r, 0, 0, 1) and `R8G8` (r, g, 0, 1) too, so no shader or
//! swizzle changes with it. The signed forms give signed bytes (for the `_SNORM` formats). The cost is memory:
//! 2 times the block format's for BC4, 4 for BC5, 8 for BC1 and 4 for BC2, BC3 and BC7. (BC4 and BC5 were RGBA8
//! at first: NSMBU's 1024x1024x63 BC4 array alone was 252 MB on a 4 GB iPad instead of 63.)
//!
//! BC7's two-subset partitions and anchors are the encoder's (`shaders/bc7_encode.comp`); the three-subset ones are
//! the format's fixed tables. The GPU tests hold every decoder to a GPU's own (`tests/bcdec.rs`).

use ash::vk;

/// A block format this module decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bc {
    /// 3- or 4-colour blocks, index 3 transparent black in the 3-colour form
    Bc1,
    /// explicit 4-bit alpha
    Bc2,
    /// interpolated alpha
    Bc3,
    Bc4 {
        signed: bool,
    },
    Bc5 {
        signed: bool,
    },
    Bc7,
}

impl Bc {
    /// The decoder of a Vulkan block format (the sRGB forms decode the same bytes); None for any other format
    /// (BC6H included: there is no decoder for it here).
    pub fn of(f: vk::Format) -> Option<Bc> {
        use vk::Format as F;
        Some(match f {
            F::BC1_RGB_UNORM_BLOCK
            | F::BC1_RGB_SRGB_BLOCK
            | F::BC1_RGBA_UNORM_BLOCK
            | F::BC1_RGBA_SRGB_BLOCK => Bc::Bc1,
            F::BC2_UNORM_BLOCK | F::BC2_SRGB_BLOCK => Bc::Bc2,
            F::BC3_UNORM_BLOCK | F::BC3_SRGB_BLOCK => Bc::Bc3,
            F::BC4_UNORM_BLOCK => Bc::Bc4 { signed: false },
            F::BC4_SNORM_BLOCK => Bc::Bc4 { signed: true },
            F::BC5_UNORM_BLOCK => Bc::Bc5 { signed: false },
            F::BC5_SNORM_BLOCK => Bc::Bc5 { signed: true },
            F::BC7_UNORM_BLOCK | F::BC7_SRGB_BLOCK => Bc::Bc7,
            _ => return None,
        })
    }

    /// The uncompressed format a decoded image has: the format's own channels (R8 for BC4, R8G8 for BC5, RGBA8
    /// for the rest), sRGB where the block format is, signed where it is.
    pub fn decoded_format(f: vk::Format) -> Option<vk::Format> {
        use vk::Format as F;
        if !packed() {
            // `NXGFX_BC_PACK=0`: four bytes a texel for every format, as at first
            return Some(match (Bc::of(f)?, f) {
                (Bc::Bc4 { signed: true } | Bc::Bc5 { signed: true }, _) => F::R8G8B8A8_SNORM,
                (
                    _,
                    F::BC1_RGB_SRGB_BLOCK
                    | F::BC1_RGBA_SRGB_BLOCK
                    | F::BC2_SRGB_BLOCK
                    | F::BC3_SRGB_BLOCK
                    | F::BC7_SRGB_BLOCK,
                ) => F::R8G8B8A8_SRGB,
                _ => F::R8G8B8A8_UNORM,
            });
        }
        Some(match (Bc::of(f)?, f) {
            (Bc::Bc4 { signed: true }, _) => F::R8_SNORM,
            (Bc::Bc4 { signed: false }, _) => F::R8_UNORM,
            (Bc::Bc5 { signed: true }, _) => F::R8G8_SNORM,
            (Bc::Bc5 { signed: false }, _) => F::R8G8_UNORM,
            (
                _,
                F::BC1_RGB_SRGB_BLOCK
                | F::BC1_RGBA_SRGB_BLOCK
                | F::BC2_SRGB_BLOCK
                | F::BC3_SRGB_BLOCK
                | F::BC7_SRGB_BLOCK,
            ) => F::R8G8B8A8_SRGB,
            _ => F::R8G8B8A8_UNORM,
        })
    }

    /// The format of a view of a decoded image (`image`, what `decoded_format` gave it) that the game asks for as
    /// `asked`: a block format's decoded form (BC3 sRGB over a BC3 image is RGBA8 sRGB), never the block format
    /// itself, which the device does not have and the image's memory is not. Anything else keeps the image's, and
    /// so does a block format whose decoded texel is not the image's size (a BC3 view of a BC4 texture's R8 image).
    pub fn decoded_view_format(image: vk::Format, asked: vk::Format) -> vk::Format {
        use vk::Format as F;
        let bytes = |f: vk::Format| match f {
            F::R8_UNORM | F::R8_SNORM => 1,
            F::R8G8_UNORM | F::R8G8_SNORM => 2,
            _ => 4,
        };
        Bc::decoded_format(asked)
            .filter(|&f| bytes(f) == bytes(image))
            .unwrap_or(image)
    }

    pub fn block_bytes(self) -> usize {
        match self {
            Bc::Bc1 | Bc::Bc4 { .. } => 8,
            _ => 16,
        }
    }
}

impl Bc {
    /// Bytes a texel of the decoded image has (`decoded_format`): the channels the block format carries.
    pub fn texel_bytes(self) -> usize {
        match self {
            Bc::Bc4 { .. } if packed() => 1,
            Bc::Bc5 { .. } if packed() => 2,
            _ => 4,
        }
    }
}

/// Whether BC4 and BC5 are decoded into `R8` and `R8G8` (the default) or, with `NXGFX_BC_PACK=0`, into RGBA8 as
/// every other format is (to tell the two apart on a device).
fn packed() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_BC_PACK").as_deref() != Ok("0"))
}

/// Decodes one level: `blocks` holds block rows of `row_bytes` each (a row of 4x4 blocks, left to right), for a
/// level `w` x `h` texels. Returns `w * h * 4` bytes, rows top first. Blocks missing from a short buffer decode as
/// zero.
pub fn decode(bc: Bc, blocks: &[u8], row_bytes: usize, w: u32, h: u32) -> Vec<u8> {
    decode_n(bc, blocks, row_bytes, w, h, 4)
}

/// The same level as the decoded image holds it: `texel_bytes` a texel, the first channels of `decode`'s four.
pub fn decode_packed(bc: Bc, blocks: &[u8], row_bytes: usize, w: u32, h: u32) -> Vec<u8> {
    decode_n(bc, blocks, row_bytes, w, h, bc.texel_bytes())
}

fn decode_n(bc: Bc, blocks: &[u8], row_bytes: usize, w: u32, h: u32, n: usize) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let bb = bc.block_bytes();
    let mut out = vec![0u8; w * h * n];
    for by in 0..h.div_ceil(4) {
        for bx in 0..w.div_ceil(4) {
            let at = by * row_bytes + bx * bb;
            let Some(block) = blocks.get(at..at + bb) else {
                continue;
            };
            let texels = block_texels(bc, block);
            for (i, t) in texels.iter().enumerate() {
                let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                if x < w && y < h {
                    out[(y * w + x) * n..][..n].copy_from_slice(&t[..n]);
                }
            }
        }
    }
    out
}

/// The 16 texels of one block, row-major.
pub fn block_texels(bc: Bc, b: &[u8]) -> [[u8; 4]; 16] {
    let mut t = [[0u8, 0, 0, 255]; 16];
    match bc {
        Bc::Bc1 => colour(&b[..8], false, &mut t),
        Bc::Bc2 => {
            colour(&b[8..16], true, &mut t);
            for (i, x) in t.iter_mut().enumerate() {
                x[3] = ((b[i / 2] >> (4 * (i % 2))) & 15) * 17;
            }
        }
        Bc::Bc3 => {
            colour(&b[8..16], true, &mut t);
            let a = ramp(&b[..8], false);
            for (x, a) in t.iter_mut().zip(a) {
                x[3] = a;
            }
        }
        Bc::Bc4 { signed } => {
            let r = ramp(&b[..8], signed);
            for (x, r) in t.iter_mut().zip(r) {
                *x = [r, 0, 0, if signed { 127 } else { 255 }];
            }
        }
        Bc::Bc5 { signed } => {
            let (r, g) = (ramp(&b[..8], signed), ramp(&b[8..16], signed));
            for (i, x) in t.iter_mut().enumerate() {
                *x = [r[i], g[i], 0, if signed { 127 } else { 255 }];
            }
        }
        Bc::Bc7 => t = bc7(b),
    }
    t
}

/// A BC1 colour block (two 5:6:5 colours and sixteen 2-bit indices) into the RGB of `t`; alpha only where the
/// 3-colour form's fourth index makes transparent black. `four`: always the 4-colour form (BC2, BC3).
fn colour(b: &[u8], four: bool, t: &mut [[u8; 4]; 16]) {
    let (c0, c1) = (
        u16::from_le_bytes([b[0], b[1]]),
        u16::from_le_bytes([b[2], b[3]]),
    );
    let rgb = |c: u16| -> [u32; 3] {
        let (r, g, b) = ((c >> 11) as u32, ((c >> 5) & 63) as u32, (c & 31) as u32);
        [
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
        ]
    };
    let (a, z) = (rgb(c0), rgb(c1));
    let mut pal = [[0u8, 0, 0, 255]; 4];
    for ch in 0..3 {
        pal[0][ch] = a[ch] as u8;
        pal[1][ch] = z[ch] as u8;
        if four || c0 > c1 {
            pal[2][ch] = ((2 * a[ch] + z[ch] + 1) / 3) as u8;
            pal[3][ch] = ((a[ch] + 2 * z[ch] + 1) / 3) as u8;
        } else {
            pal[2][ch] = ((a[ch] + z[ch]) / 2) as u8;
        }
    }
    if !(four || c0 > c1) {
        pal[3] = [0, 0, 0, 0];
    }
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, x) in t.iter_mut().enumerate() {
        *x = pal[((idx >> (2 * i)) & 3) as usize];
    }
}

/// A BC4 block (two end values and sixteen 3-bit indices): the 16 values, as unsigned bytes or as signed ones.
fn ramp(b: &[u8], signed: bool) -> [u8; 16] {
    let (a, z, lo, hi) = if signed {
        (
            (b[0] as i8).max(-127) as i32,
            (b[1] as i8).max(-127) as i32,
            -127,
            127,
        )
    } else {
        (b[0] as i32, b[1] as i32, 0, 255)
    };
    let mut pal = [a, z, 0, 0, 0, 0, lo, hi];
    // rounded to nearest, toward zero at a half for the signed form's symmetry
    let div = |n: i32, d: i32| {
        if n >= 0 {
            (n + d / 2) / d
        } else {
            -((-n + d / 2) / d)
        }
    };
    if a > z {
        for i in 1..7 {
            pal[i as usize + 1] = div((7 - i) * a + i * z, 7);
        }
    } else {
        for i in 1..5 {
            pal[i as usize + 1] = div((5 - i) * a + i * z, 5);
        }
    }
    let bits = u64::from_le_bytes([b[2], b[3], b[4], b[5], b[6], b[7], 0, 0]);
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = pal[((bits >> (3 * i)) & 7) as usize] as u8;
    }
    out
}

/// The 64 two-subset partitions: bit i set = texel i (row-major) is in subset 1 (`shaders/bc7_encode.comp`).
const P2: [u16; 64] = [
    0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80, 0xc800, 0xffec, 0xfe80, 0xe800,
    0xffe8, 0xff00, 0xfff0, 0xf000, 0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce,
    0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c, 0xaaaa, 0xf0f0, 0x5a5a, 0x33cc,
    0x3c3c, 0x55aa, 0x9696, 0xa55a, 0x73ce, 0x13c8, 0x324c, 0x3bdc, 0x6996, 0xc33c, 0x9966, 0x0660,
    0x0272, 0x04e4, 0x4e40, 0x2720, 0xc936, 0x936c, 0x39c6, 0x639c, 0x9336, 0x9cc6, 0x817e, 0xe718,
    0xccf0, 0x0fcc, 0x7744, 0xee22,
];
/// The anchor texel of subset 1 in a two-subset partition (subset 0's is texel 0).
const A2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];
/// The 64 three-subset partitions: two bits a texel (texel i at bits 2i), its subset. Read off a GPU's own BC7
/// decoder (`tests/bcdec.rs`, `three_subset_partitions_from_the_gpu`), which every block of the tests is then held to.
pub const P3: [u32; 64] = [
    0xaa685050, 0x6a5a5040, 0x5a5a4200, 0x5450a0a8, 0xa5a50000, 0xa0a05050, 0x5555a0a0, 0x5a5a5050,
    0xaa550000, 0xaa555500, 0xaaaa5500, 0x90909090, 0x94949494, 0xa4a4a4a4, 0xa9a59450, 0x2a0a4250,
    0xa5945040, 0x0a425054, 0xa5a5a500, 0x55a0a0a0, 0xa8a85454, 0x6a6a4040, 0xa4a45000, 0x1a1a0500,
    0x0050a4a4, 0xaaa59090, 0x14696914, 0x69691400, 0xa08585a0, 0xaa821414, 0x50a4a450, 0x6a5a0200,
    0xa9a58000, 0x5090a0a8, 0xa8a09050, 0x24242424, 0x00aa5500, 0x24924924, 0x24499224, 0x50a50a50,
    0x500aa550, 0xaaaa4444, 0x66660000, 0xa5a0a5a0, 0x50a050a0, 0x69286928, 0x44aaaa44, 0x66666600,
    0xaa444444, 0x54a854a8, 0x95809580, 0x96969600, 0xa85454a8, 0x80959580, 0xaa141414, 0x96960000,
    0xaaaa1414, 0xa05050a0, 0xa0a5a5a0, 0x96000000, 0x40804080, 0xa9a8a9a8, 0xaaaaaa44, 0x2a4a5254,
];
/// The anchor texels of subsets 1 and 2 in a three-subset partition.
const A3A: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];
const A3B: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

const W2: [u32; 4] = [0, 21, 43, 64];
const W3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn weight(bits: u32, k: u32) -> u32 {
    match bits {
        2 => W2[k as usize],
        3 => W3[k as usize],
        _ => W4[k as usize],
    }
}

/// One BC7 block: the mode is the position of the lowest set bit of the first byte. A block with none (reserved)
/// is transparent black, as the format says.
fn bc7(b: &[u8]) -> [[u8; 4]; 16] {
    let v = u128::from_le_bytes(b[..16].try_into().unwrap());
    let mode = (b[0] as u32).trailing_zeros();
    if mode > 7 {
        return [[0; 4]; 16];
    }
    // subsets, partition bits, rotation bits, index-selection bit, colour bits, alpha bits, a p-bit per endpoint,
    // a p-bit shared by a subset's two endpoints, index bits, second index bits
    const MODES: [[u32; 10]; 8] = [
        [3, 4, 0, 0, 4, 0, 1, 0, 3, 0],
        [2, 6, 0, 0, 6, 0, 0, 1, 3, 0],
        [3, 6, 0, 0, 5, 0, 0, 0, 2, 0],
        [2, 6, 0, 0, 7, 0, 1, 0, 2, 0],
        [1, 0, 2, 1, 5, 6, 0, 0, 2, 3],
        [1, 0, 2, 0, 7, 8, 0, 0, 2, 2],
        [1, 0, 0, 0, 7, 7, 1, 0, 4, 0],
        [2, 6, 0, 0, 5, 5, 1, 0, 2, 0],
    ];
    let [ns, pb, rb, isb, cb, ab, epb, spb, ib, ib2] = MODES[mode as usize];
    let mut at = mode + 1;
    let mut rd = |n: u32| -> u32 {
        if n == 0 {
            return 0;
        }
        let r = ((v >> at) & ((1u128 << n) - 1)) as u32;
        at += n;
        r
    };
    let part = rd(pb) as usize;
    let rot = rd(rb);
    let sel = rd(isb);
    let mut e = [[0u32; 4]; 6];
    for ch in 0..3 {
        for ep in e.iter_mut().take(2 * ns as usize) {
            ep[ch] = rd(cb);
        }
    }
    for ep in e.iter_mut().take(2 * ns as usize) {
        ep[3] = rd(ab);
    }
    let mut p = [0u32; 6];
    if epb == 1 {
        for x in p.iter_mut().take(2 * ns as usize) {
            *x = rd(1);
        }
    } else if spb == 1 {
        for s in 0..ns as usize {
            let x = rd(1);
            p[2 * s] = x;
            p[2 * s + 1] = x;
        }
    }
    let pbit = epb + spb;
    let widen = |x: u32, p: u32, bits: u32| -> u32 {
        let n = bits + pbit;
        let f = if pbit == 1 { (x << 1) | p } else { x };
        (f << (8 - n)) | (f >> (2 * n - 8))
    };
    for (i, ep) in e.iter_mut().enumerate().take(2 * ns as usize) {
        for (ch, x) in ep.iter_mut().enumerate() {
            let bits = if ch < 3 { cb } else { ab };
            *x = if bits == 0 {
                255
            } else {
                widen(*x, p[i], bits)
            };
        }
    }
    let subset = |i: usize| -> usize {
        match ns {
            2 => ((P2[part] >> i) & 1) as usize,
            3 => ((P3[part] >> (2 * i)) & 3) as usize,
            _ => 0,
        }
    };
    let anchor = |i: usize| -> bool {
        i == 0
            || (ns == 2 && i == A2[part] as usize)
            || (ns == 3 && (i == A3A[part] as usize || i == A3B[part] as usize))
    };
    let mut k1 = [0u32; 16];
    for (i, k) in k1.iter_mut().enumerate() {
        *k = rd(if anchor(i) { ib - 1 } else { ib });
    }
    let mut k2 = [0u32; 16];
    if ib2 > 0 {
        for (i, k) in k2.iter_mut().enumerate() {
            *k = rd(if i == 0 { ib2 - 1 } else { ib2 });
        }
    }
    let mut out = [[0u8; 4]; 16];
    for (i, t) in out.iter_mut().enumerate() {
        let s = subset(i);
        // the colour and the alpha indices: one set for both, or two sets (modes 4 and 5), swapped by the
        // index-selection bit
        let (kc, bc, ka, ba) = if ib2 == 0 {
            (k1[i], ib, k1[i], ib)
        } else if sel == 0 {
            (k1[i], ib, k2[i], ib2)
        } else {
            (k2[i], ib2, k1[i], ib)
        };
        for ch in 0..4 {
            let (k, bits) = if ch < 3 { (kc, bc) } else { (ka, ba) };
            let w = weight(bits, k);
            t[ch] = (((64 - w) * e[2 * s][ch] + w * e[2 * s + 1][ch] + 32) >> 6) as u8;
        }
        if rot > 0 {
            t.swap(3, rot as usize - 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_of_a_decoded_image_never_names_a_block_format() {
        use vk::Format as F;
        // the game's view names the block format (the image's own, or its sRGB twin): the view is RGBA8 of that kind
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_UNORM, F::BC3_UNORM_BLOCK),
            F::R8G8B8A8_UNORM
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_UNORM, F::BC3_SRGB_BLOCK),
            F::R8G8B8A8_SRGB
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_SRGB, F::BC1_RGBA_UNORM_BLOCK),
            F::R8G8B8A8_UNORM
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_UNORM, F::BC7_SRGB_BLOCK),
            F::R8G8B8A8_SRGB
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8_UNORM, F::BC5_SNORM_BLOCK),
            F::R8G8_SNORM
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8_UNORM, F::BC4_UNORM_BLOCK),
            F::R8_UNORM
        );
        // a block format of another texel size than the image's keeps the image's (the view would not fit it)
        assert_eq!(
            Bc::decoded_view_format(F::R8_UNORM, F::BC3_UNORM_BLOCK),
            F::R8_UNORM
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_UNORM, F::BC4_UNORM_BLOCK),
            F::R8G8B8A8_UNORM
        );
        // a format with no decoder (BC6H) or no blocks keeps the image's
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_UNORM, F::BC6H_UFLOAT_BLOCK),
            F::R8G8B8A8_UNORM
        );
        assert_eq!(
            Bc::decoded_view_format(F::R8G8B8A8_SRGB, F::R8G8B8A8_UNORM),
            F::R8G8B8A8_SRGB
        );
        // every block format this module decodes gives a view that is not a block format
        for f in (131..=146).map(F::from_raw) {
            assert!(
                Bc::of(Bc::decoded_view_format(F::R8G8B8A8_UNORM, f)).is_none(),
                "{f:?}"
            );
        }
    }

    #[test]
    fn bc1_gives_its_two_colours_the_thirds_and_transparent_black() {
        // c0 = pure red (0xf800) > c1 = pure blue (0x001f): four colours; indices 0, 1, 2, 3 in the first row
        let b = [0x00, 0xf8, 0x1f, 0x00, 0b1110_0100, 0, 0, 0];
        let t = block_texels(Bc::Bc1, &b);
        assert_eq!(t[0], [255, 0, 0, 255]);
        assert_eq!(t[1], [0, 0, 255, 255]);
        assert_eq!(t[2], [170, 0, 85, 255]);
        assert_eq!(t[3], [85, 0, 170, 255]);
        // c0 <= c1: three colours, the fourth index transparent black
        let b = [0x1f, 0x00, 0x00, 0xf8, 0b1110_0100, 0, 0, 0];
        let t = block_texels(Bc::Bc1, &b);
        assert_eq!(t[2], [127, 0, 127, 255]);
        assert_eq!(t[3], [0, 0, 0, 0]);
    }

    #[test]
    fn bc4_and_bc5_ramps_and_the_level_layout() {
        // 255 > 0: eight steps; index 0 = 255, 1 = 0, 2 = 219 (6/7)
        let mut b = [255u8, 0, 0, 0, 0, 0, 0, 0];
        b[2] = 0b10_001_000; // texel 0: 0, texel 1: 1, texel 2: low bits of 2
        let t = block_texels(Bc::Bc4 { signed: false }, &b);
        assert_eq!((t[0], t[1]), ([255, 0, 0, 255], [0, 0, 0, 255]));
        assert_eq!(t[2][0], 219);
        // 0 <= 255: six steps, then 0 and 255
        let b = [0u8, 255, 0b11_110_000 & 0xff, 0b1, 0, 0, 0, 0];
        let t = block_texels(Bc::Bc4 { signed: false }, &b);
        assert_eq!((t[1][0], t[2][0]), (0, 255));
        // a 6x5 level of two block rows of two blocks: 32 bytes a row with padding, 120 bytes out
        let blocks = vec![0u8; 2 * 40];
        assert_eq!(
            decode(Bc::Bc5 { signed: false }, &blocks, 40, 6, 5).len(),
            6 * 5 * 4
        );
        assert_eq!(
            Bc::decoded_format(vk::Format::BC3_SRGB_BLOCK),
            Some(vk::Format::R8G8B8A8_SRGB)
        );
        assert_eq!(
            Bc::decoded_format(vk::Format::BC5_SNORM_BLOCK),
            Some(vk::Format::R8G8_SNORM)
        );
        assert_eq!(
            Bc::decoded_format(vk::Format::BC4_UNORM_BLOCK),
            Some(vk::Format::R8_UNORM)
        );
        assert_eq!(Bc::decoded_format(vk::Format::BC6H_UFLOAT_BLOCK), None);
        // the image holds only the channels the format has: BC5 two bytes a texel, BC4 one, the first of the four
        let mut one = [0u8; 16];
        one[0] = 200; // red: every texel 200
        one[8] = 100; // green: every texel 100
        let rg = decode_packed(Bc::Bc5 { signed: false }, &one, 16, 4, 4);
        assert_eq!(rg.len(), 4 * 4 * 2);
        assert!(rg.chunks(2).all(|t| t == [200, 100]));
        let r = decode_packed(Bc::Bc4 { signed: false }, &one[..8], 8, 4, 4);
        assert_eq!(r, vec![200u8; 16]);
        assert_eq!(decode_packed(Bc::Bc1, &one[..8], 8, 4, 4).len(), 4 * 4 * 4);
        assert_eq!(
            (Bc::Bc4 { signed: true }.texel_bytes(), Bc::Bc5 { signed: true }.texel_bytes(), Bc::Bc7.texel_bytes()),
            (1, 2, 4)
        );
    }

    #[test]
    fn bc7_mode_6_solid_block() {
        // mode 6 (bit 6), endpoints r 127 g 0 b 127 a 127 both, p-bits 1: every texel (255, 1, 255, 255)
        let mut v: u128 = 1 << 6;
        let mut at = 7;
        for val in [127u128, 127, 0, 0, 127, 127, 127, 127] {
            v |= val << at;
            at += 7;
        }
        v |= 0b11 << at;
        let t = block_texels(Bc::Bc7, &v.to_le_bytes());
        assert!(t.iter().all(|x| *x == [255, 1, 255, 255]), "{:?}", t[0]);
    }
}
