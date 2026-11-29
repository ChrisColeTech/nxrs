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
        let start = self.output_address();
        (start, start.saturating_add((w / sx) * (h / sy) * lcd_bpp(self.output_format())))
    }

    /// where the output's first byte lands. The crop flag never changes how the input is read
    /// (every line is `input width` long; the output takes its first `output width` pixels), but
    /// with a vertical flip the hardware shifts the output by (input width - output width) x
    /// (output height - 1) pixels, which titles rely on (Azahar `SwBlitter::DisplayTransfer`)
    pub fn output_address(&self) -> u32 {
        let (in_w, _) = dims(self.input_dims);
        let (out_w, out_h) = dims(self.output_dims);
        if self.flip() && self.crop() {
            let skew = in_w.saturating_sub(out_w) * out_h.saturating_sub(1) * lcd_bpp(self.output_format());
            self.output.wrapping_add(skew)
        } else {
            self.output
        }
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
    // 3DS-W5d: the pixel loop specialised per (input, output) format, so the per-pixel format
    // match folds away (the per-frame LCD and capture transfers cost ~0.75 ms each)
    let shape = Shape { t, in_w, out_w, out_h, scale_x, scale_y };
    macro_rules! by_output {
        ($i:literal) => {
            match t.output_format() {
                0 => pixels::<$i, 0>(&shape, &input, &mut output),
                1 => pixels::<$i, 1>(&shape, &input, &mut output),
                2 => pixels::<$i, 2>(&shape, &input, &mut output),
                3 => pixels::<$i, 3>(&shape, &input, &mut output),
                _ => pixels::<$i, 4>(&shape, &input, &mut output),
            }
        };
    }
    match t.input_format() {
        0 => by_output!(0),
        1 => by_output!(1),
        2 => by_output!(2),
        3 => by_output!(3),
        _ => by_output!(4),
    }
    guest.write(t.output_address(), &output);
    format!(
        "display transfer {:#x} {in_w}x{in_h} fmt {} -> {:#x} {out_w}x{out_h} fmt {} (flags {:#x})",
        t.input,
        t.input_format(),
        t.output_address(),
        t.output_format(),
        t.flags
    )
}

/// a display transfer's geometry (sizes after the downscale)
struct Shape<'a> {
    t: &'a DisplayTransfer,
    in_w: u32,
    out_w: u32,
    out_h: u32,
    scale_x: u32,
    scale_y: u32,
}

/// the transfer's pixels: each output pixel the average of its scale block of input pixels
/// (tiled or linear, flipped or not), from input format `I` to output format `O`
fn pixels<const I: u32, const O: u32>(s: &Shape, input: &[u8], output: &mut [u8]) {
    let t = s.t;
    let (in_bpp, out_bpp) = (lcd_bpp(I) as usize, lcd_bpp(O) as usize);
    let (out_w, out_h, scale_x, scale_y) = (s.out_w, s.out_h, s.scale_x, s.scale_y);
    // every input line is the input width long, crop or not (Azahar `SwBlitter::DisplayTransfer`:
    // the tiled stride is `input_width`); 3DS-MOON3: reading `output width` lines sheared
    // Pokémon Moon's 256-wide targets into 240-wide screens
    let line = s.in_w;
    let tiled_in = !t.input_linear() && !t.dont_swizzle();
    let tiled_out = t.input_linear() && !t.dont_swizzle();
    let flip = t.flip();
    let pixel_at = |x: u32, y: u32| -> [u8; 4] {
        let index = if tiled_in { (y & !7) * line + (x & !7) * 8 + morton(x & 7, y & 7) } else { y * line + x };
        let at = index as usize * in_bpp;
        match input.get(at..at + in_bpp) {
            Some(b) => decode_lcd_pixel(I, b),
            None => [0, 0, 0, 0],
        }
    };
    let n = scale_x * scale_y;
    for y in 0..out_h {
        for x in 0..out_w {
            let px = if n == 1 {
                pixel_at(x, if flip { out_h.saturating_sub(1 + y) } else { y })
            } else {
                let mut sum = [0u32; 4];
                for dy in 0..scale_y {
                    for dx in 0..scale_x {
                        let source_y = y * scale_y + dy;
                        let source_y = if flip { (out_h * scale_y).saturating_sub(1 + source_y) } else { source_y };
                        let px = pixel_at(x * scale_x + dx, source_y);
                        for c in 0..4 {
                            sum[c] += px[c] as u32;
                        }
                    }
                }
                sum.map(|v| (v / n) as u8)
            };
            let index = if tiled_out { (y & !7) * out_w + (x & !7) * 8 + morton(x & 7, y & 7) } else { y * out_w + x };
            let at = index as usize * out_bpp;
            if let Some(out) = output.get_mut(at..at + out_bpp) {
                encode_lcd_pixel(O, px, out);
            }
        }
    }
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
