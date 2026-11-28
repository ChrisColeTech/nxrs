//! The PPF copy engine: display transfers (tiled <-> linear with format conversion, optional
//! vertical flip and 2x1 / 2x2 downscale) and texture copies (strided byte copies). Citra/Azahar
//! `gpu.cpp` (`DisplayTransfer`, `TextureCopy`), 3dbrew `GPU/External Registers`. Done on the CPU
//! over guest memory, so the result is what the title (or the LCD) reads next.

use crate::tex::{decode_lcd_pixel, encode_lcd_pixel, lcd_bpp, morton};
use crate::Guest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayTransfer {
    pub input: u32,
    pub output: u32,
    /// (width, height) packed width low 16, height high 16
    pub input_dims: u32,
    pub output_dims: u32,
    pub flags: u32,
}

impl DisplayTransfer {
    pub fn flip(&self) -> bool {
        self.flags & 1 != 0
    }
    pub fn input_linear(&self) -> bool {
        self.flags & 2 != 0
    }
    pub fn crop(&self) -> bool {
        self.flags & 4 != 0
    }
    pub fn is_texture_copy(&self) -> bool {
        self.flags & 8 != 0
    }
    pub fn dont_swizzle(&self) -> bool {
        self.flags & 0x20 != 0
    }
    pub fn input_format(&self) -> u32 {
        (self.flags >> 8) & 7
    }
    pub fn output_format(&self) -> u32 {
        (self.flags >> 12) & 7
    }
    pub fn scaling(&self) -> u32 {
        (self.flags >> 24) & 3
    }

    /// the guest bytes the transfer reads: [start, end)
    pub fn input_range(&self) -> (u32, u32) {
        let (w, h) = dims(self.input_dims);
        (self.input, self.input.saturating_add(w * h * lcd_bpp(self.input_format())))
    }

    /// the guest bytes the transfer writes (the output size is the size before the downscale)
    pub fn output_range(&self) -> (u32, u32) {
        let (w, h) = dims(self.output_dims);
        let (sx, sy) = match self.scaling() {
            1 => (2, 1),
            2 => (2, 2),
            _ => (1, 1),
        };
        (self.output, self.output.saturating_add((w / sx) * (h / sy) * lcd_bpp(self.output_format())))
    }
}

/// the guest bytes a texture copy reads and writes: ([start, end) in, [start, end) out), the gaps
/// between lines included
pub fn texture_copy_ranges(input: u32, output: u32, size: u32, in_wg: u32, out_wg: u32) -> ((u32, u32), (u32, u32)) {
    let span = |base: u32, wg: u32| {
        let (width, gap) = ((wg & 0xFFFF) * 16, (wg >> 16) * 16);
        let size = size & !0xF;
        if width == 0 {
            return (base, base);
        }
        let lines = size.div_ceil(width);
        (base, base.saturating_add(lines.saturating_mul(width + gap).saturating_sub(gap)))
    };
    (span(input, in_wg), span(output, out_wg))
}

fn dims(word: u32) -> (u32, u32) {
    (word & 0xFFFF, word >> 16)
}

/// runs a display transfer (both addresses physical); returns a description for the log
pub fn display_transfer(guest: &dyn Guest, t: &DisplayTransfer) -> String {
    let (in_w, in_h) = dims(t.input_dims);
    let (out_w, out_h) = dims(t.output_dims);
    if in_w == 0 || in_h == 0 || out_w == 0 || out_h == 0 {
        return format!("display transfer with an empty size ({in_w}x{in_h} -> {out_w}x{out_h})");
    }
    let (in_bpp, out_bpp) = (lcd_bpp(t.input_format()), lcd_bpp(t.output_format()));
    let mut input = vec![0u8; (in_w * in_h * in_bpp) as usize];
    guest.read(t.input, &mut input);
    let (scale_x, scale_y) = match t.scaling() {
        1 => (2, 1),
        2 => (2, 2),
        _ => (1, 1),
    };
    // the output size register is the size before the downscale (Azahar `DisplayTransfer`:
    // output_width >> horizontal_scale). 3DS-W5c: writing the unscaled size, Sonic's per-frame
    // 2x2 capture chain overran into the stage textures after it in VRAM, which sampled as zero
    let (out_w, out_h) = (out_w / scale_x, out_h / scale_y);
    if out_w == 0 || out_h == 0 {
        return format!("display transfer downscaled to nothing ({in_w}x{in_h}, flags {:#x})", t.flags);
    }
    let mut output = vec![0u8; (out_w * out_h * out_bpp) as usize];
    // the visible output: the crop flag uses the output width as the input line length
    let line = if t.crop() { out_w * scale_x } else { in_w };
    let tiled_in = !t.input_linear() && !t.dont_swizzle();
    let tiled_out = t.input_linear() && !t.dont_swizzle();
    let pixel_at = |x: u32, y: u32| -> [u8; 4] {
        let index = if tiled_in {
            let coarse = (y & !7) * line + (x & !7) * 8;
            coarse + morton(x & 7, y & 7)
        } else {
            y * line + x
        };
        let at = (index * in_bpp) as usize;
        if at + in_bpp as usize > input.len() {
            return [0, 0, 0, 0];
        }
        decode_lcd_pixel(t.input_format(), &input[at..])
    };
    for y in 0..out_h {
        for x in 0..out_w {
            let mut sum = [0u32; 4];
            for dy in 0..scale_y {
                for dx in 0..scale_x {
                    let source_y = y * scale_y + dy;
                    let source_y = if t.flip() { (out_h * scale_y).saturating_sub(1 + source_y) } else { source_y };
                    let px = pixel_at(x * scale_x + dx, source_y);
                    for c in 0..4 {
                        sum[c] += px[c] as u32;
                    }
                }
            }
            let n = scale_x * scale_y;
            let px = sum.map(|v| (v / n) as u8);
            let index = if tiled_out {
                let coarse = (y & !7) * out_w + (x & !7) * 8;
                coarse + morton(x & 7, y & 7)
            } else {
                y * out_w + x
            };
            let at = (index * out_bpp) as usize;
            if at + out_bpp as usize <= output.len() {
                encode_lcd_pixel(t.output_format(), px, &mut output[at..]);
            }
        }
    }
    guest.write(t.output, &output);
    format!(
        "display transfer {:#x} {in_w}x{in_h} fmt {} -> {:#x} {out_w}x{out_h} fmt {} (flags {:#x})",
        t.input,
        t.input_format(),
        t.output,
        t.output_format(),
        t.flags
    )
}

/// a texture copy: `size` bytes, read in lines of `in_width` bytes skipping `in_gap`, written in
/// lines of `out_width` skipping `out_gap` (widths/gaps in 16-byte units in the command)
pub fn texture_copy(guest: &dyn Guest, input: u32, output: u32, size: u32, in_wg: u32, out_wg: u32) -> String {
    let in_width = (in_wg & 0xFFFF) * 16;
    let in_gap = (in_wg >> 16) * 16;
    let out_width = (out_wg & 0xFFFF) * 16;
    let out_gap = (out_wg >> 16) * 16;
    let size = size & !0xF;
    if size == 0 || in_width == 0 || out_width == 0 {
        return format!("texture copy with a zero size/width ({size:#x}, {in_width}, {out_width})");
    }
    let mut bytes = Vec::with_capacity(size as usize);
    let mut at = input;
    while (bytes.len() as u32) < size {
        let chunk = in_width.min(size - bytes.len() as u32);
        let mut line = vec![0u8; chunk as usize];
        guest.read(at, &mut line);
        bytes.extend_from_slice(&line);
        at += in_width + in_gap;
    }
    let mut at = output;
    let mut done = 0usize;
    while done < bytes.len() {
        let chunk = (out_width as usize).min(bytes.len() - done);
        guest.write(at, &bytes[done..done + chunk]);
        done += chunk;
        at += out_width + out_gap;
    }
    format!("texture copy {input:#x} -> {output:#x} ({size:#x} bytes)")
}
