//! Pixel formats and layouts: the 8x8 morton tiles every PICA surface uses, the 14 texture formats
//! (ETC1/ETC1A4 included), the colour-buffer formats and the LCD / display-transfer formats
//! (Citra/Azahar `texture_decode.cpp`, `color.h`, `utils.h`; 3dbrew `GPU/Textures`). Memory row 0
//! of a surface is its top row (texture t = 1); every decode here returns rows top first.

/// the offset of a texel inside its 8x8 tile (bits interleaved x0 y0 x1 y1 x2 y2)
pub fn morton(x: u32, y: u32) -> u32 {
    (x & 1) | ((y & 1) << 1) | ((x & 2) << 1) | ((y & 2) << 2) | ((x & 4) << 2) | ((y & 4) << 3)
}

/// the texel index (in texels, not bytes) of (x, y) in a tiled surface `width` wide
pub fn tiled_index(x: u32, y: u32, width: u32) -> u32 {
    let tile = (y / 8) * (width / 8) + x / 8;
    tile * 64 + morton(x & 7, y & 7)
}

/// the PICA colour-buffer formats (`0x117`): RGBA8, RGB8, RGB5A1, RGB565, RGBA4
pub fn color_buffer_bpp(format: u32) -> u32 {
    match format {
        0 => 4,
        1 => 3,
        _ => 2,
    }
}

/// the LCD / display-transfer formats: RGBA8, RGB8, RGB565, RGB5A1, RGBA4
pub fn lcd_bpp(format: u32) -> u32 {
    match format & 7 {
        0 => 4,
        1 => 3,
        _ => 2,
    }
}

/// converts a PICA colour-buffer format to the LCD numbering (they differ in 2/3)
pub fn color_buffer_to_lcd(format: u32) -> u32 {
    match format {
        2 => 3,
        3 => 2,
        f => f,
    }
}

fn expand5(v: u32) -> u8 {
    ((v << 3) | (v >> 2)) as u8
}
fn expand6(v: u32) -> u8 {
    ((v << 2) | (v >> 4)) as u8
}
fn expand4(v: u32) -> u8 {
    (v * 17) as u8
}

/// one pixel in an LCD-numbered format -> RGBA8
pub fn decode_lcd_pixel(format: u32, b: &[u8]) -> [u8; 4] {
    match format & 7 {
        0 => [b[3], b[2], b[1], b[0]],
        1 => [b[2], b[1], b[0], 255],
        2 => {
            let v = u16::from_le_bytes([b[0], b[1]]) as u32;
            [expand5(v >> 11), expand6((v >> 5) & 0x3F), expand5(v & 0x1F), 255]
        }
        3 => {
            let v = u16::from_le_bytes([b[0], b[1]]) as u32;
            [expand5(v >> 11), expand5((v >> 6) & 0x1F), expand5((v >> 1) & 0x1F), if v & 1 != 0 { 255 } else { 0 }]
        }
        _ => {
            let v = u16::from_le_bytes([b[0], b[1]]) as u32;
            [expand4(v >> 12), expand4((v >> 8) & 0xF), expand4((v >> 4) & 0xF), expand4(v & 0xF)]
        }
    }
}

/// RGBA8 -> one pixel in an LCD-numbered format
pub fn encode_lcd_pixel(format: u32, c: [u8; 4], out: &mut [u8]) {
    let [r, g, b, a] = c.map(u32::from);
    match format & 7 {
        0 => out[..4].copy_from_slice(&[a as u8, b as u8, g as u8, r as u8]),
        1 => out[..3].copy_from_slice(&[b as u8, g as u8, r as u8]),
        2 => out[..2].copy_from_slice(&(((r >> 3) << 11 | (g >> 2) << 5 | (b >> 3)) as u16).to_le_bytes()),
        3 => out[..2]
            .copy_from_slice(&(((r >> 3) << 11 | (g >> 3) << 6 | (b >> 3) << 1 | (a >> 7)) as u16).to_le_bytes()),
        _ => out[..2].copy_from_slice(&(((r >> 4) << 12 | (g >> 4) << 8 | (b >> 4) << 4 | (a >> 4)) as u16).to_le_bytes()),
    }
}

/// a tiled colour buffer (PICA numbering) -> RGBA8 rows (top first)
pub fn decode_color_buffer(format: u32, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let lcd = color_buffer_to_lcd(format);
    let bpp = color_buffer_bpp(format);
    let mut out = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let at = (tiled_index(x, y, width) * bpp) as usize;
            if at + bpp as usize > data.len() {
                continue;
            }
            let px = decode_lcd_pixel(lcd, &data[at..]);
            let o = ((y * width + x) * 4) as usize;
            out[o..o + 4].copy_from_slice(&px);
        }
    }
    out
}

/// RGBA8 rows (top first) -> a tiled colour buffer (PICA numbering)
pub fn encode_color_buffer(format: u32, width: u32, height: u32, rgba: &[u8], data: &mut [u8]) {
    let lcd = color_buffer_to_lcd(format);
    let bpp = color_buffer_bpp(format);
    for y in 0..height {
        for x in 0..width {
            let at = (tiled_index(x, y, width) * bpp) as usize;
            if at + bpp as usize > data.len() {
                continue;
            }
            let o = ((y * width + x) * 4) as usize;
            encode_lcd_pixel(lcd, [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]], &mut data[at..]);
        }
    }
}

/// bits per texel of the texture formats 0..13
pub fn texture_bits(format: u32) -> u32 {
    match format {
        0 => 32,
        1 => 24,
        2..=6 => 16,
        7 | 8 | 9 => 8,
        10 | 11 => 4,
        12 => 4,
        13 => 8,
        _ => 0,
    }
}

/// the byte size of a texture
pub fn texture_size(format: u32, width: u32, height: u32) -> usize {
    (width as usize * height as usize * texture_bits(format) as usize) / 8
}

/// a tiled texture -> RGBA8 rows (memory order: row 0 = top = t 1). Unknown formats decode magenta.
pub fn decode_texture(format: u32, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    let byte = |i: usize| data.get(i).copied().unwrap_or(0);
    for y in 0..height {
        for x in 0..width {
            let texel: [u8; 4] = match format {
                12 | 13 => etc1_texel(format == 13, x, y, width, data),
                _ => {
                    let index = tiled_index(x, y, width) as usize;
                    match format {
                        0 => [byte(index * 4 + 3), byte(index * 4 + 2), byte(index * 4 + 1), byte(index * 4)],
                        1 => [byte(index * 3 + 2), byte(index * 3 + 1), byte(index * 3), 255],
                        2 => decode_lcd_pixel(3, &[byte(index * 2), byte(index * 2 + 1)]),
                        3 => decode_lcd_pixel(2, &[byte(index * 2), byte(index * 2 + 1)]),
                        4 => decode_lcd_pixel(4, &[byte(index * 2), byte(index * 2 + 1)]),
                        5 => {
                            let (a, i) = (byte(index * 2), byte(index * 2 + 1));
                            [i, i, i, a]
                        }
                        6 => [byte(index * 2 + 1), byte(index * 2), 0, 255],
                        7 => {
                            let i = byte(index);
                            [i, i, i, 255]
                        }
                        8 => [0, 0, 0, byte(index)],
                        9 => {
                            let v = byte(index) as u32;
                            let i = expand4(v >> 4);
                            [i, i, i, expand4(v & 0xF)]
                        }
                        10 | 11 => {
                            let v = byte(index / 2) as u32;
                            let n = expand4(if index & 1 != 0 { v >> 4 } else { v & 0xF });
                            if format == 10 {
                                [n, n, n, 255]
                            } else {
                                [0, 0, 0, n]
                            }
                        }
                        _ => [255, 0, 255, 255],
                    }
                }
            };
            let o = ((y * width + x) * 4) as usize;
            out[o..o + 4].copy_from_slice(&texel);
        }
    }
    out
}

/// ETC1 modifier tables (Ericsson Texture Compression, the PICA's ETC1)
const ETC1_MODIFIERS: [[i32; 2]; 8] =
    [[2, 8], [5, 17], [9, 29], [13, 42], [18, 60], [24, 80], [33, 106], [47, 183]];

/// one ETC1/ETC1A4 texel: 8x8 tiles of four 4x4 blocks (in 2x2 order), each block a little-endian
/// u64 (preceded by a u64 of 4-bit alphas for ETC1A4)
fn etc1_texel(alpha: bool, x: u32, y: u32, width: u32, data: &[u8]) -> [u8; 4] {
    let block_bytes = if alpha { 16 } else { 8 };
    let tile = ((y / 8) * (width / 8) + x / 8) as usize;
    let sub = ((x % 8) / 4 + 2 * ((y % 8) / 4)) as usize;
    let at = tile * 4 * block_bytes + sub * block_bytes;
    let read = |at: usize| -> u64 {
        let mut b = [0u8; 8];
        for (i, v) in b.iter_mut().enumerate() {
            *v = data.get(at + i).copied().unwrap_or(0);
        }
        u64::from_le_bytes(b)
    };
    let (x, y) = (x % 4, y % 4);
    let mut a = 255u8;
    let mut at = at;
    if alpha {
        let bits = read(at);
        let nibble = ((bits >> (4 * (x * 4 + y))) & 0xF) as u32;
        a = expand4(nibble);
        at += 8;
    }
    let block = read(at);
    let rgb = etc1_decode(block, x, y);
    [rgb[0], rgb[1], rgb[2], a]
}

/// the standard ETC1 block decode (the block as a big-endian u64 value)
pub fn etc1_decode(block: u64, x: u32, y: u32) -> [u8; 3] {
    let high = (block >> 32) as u32;
    let low = block as u32;
    let flip = high & 1 != 0;
    let diff = high & 2 != 0;
    let table1 = (high >> 5) & 7;
    let table2 = (high >> 2) & 7;
    let second = if flip { y >= 2 } else { x >= 2 };
    let channel = |shift: u32| -> u8 {
        if diff {
            let base = (high >> (shift + 3)) & 0x1F;
            let delta = ((high >> shift) & 7) as i32;
            let delta = if delta >= 4 { delta - 8 } else { delta };
            let v = if second { (base as i32 + delta) as u32 & 0x1F } else { base };
            ((v << 3) | (v >> 2)) as u8
        } else {
            let v = if second { (high >> shift) & 0xF } else { (high >> (shift + 4)) & 0xF };
            (v * 17) as u8
        }
    };
    let base = [channel(24), channel(16), channel(8)];
    let table = if second { table2 } else { table1 };
    let texel = x * 4 + y;
    let msb = (low >> (16 + texel)) & 1;
    let lsb = (low >> texel) & 1;
    let magnitude = ETC1_MODIFIERS[table as usize][lsb as usize];
    let modifier = if msb != 0 { -magnitude } else { magnitude };
    base.map(|c| (c as i32 + modifier).clamp(0, 255) as u8)
}
