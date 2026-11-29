//! The PPF copy engine on the GPU (3DS-W5e): a compute shader that runs a display transfer, or
//! encodes a read-back, straight from a GPU-resident colour target into guest-layout bytes. The
//! CPU path (`transfer::display_transfer` over guest memory, after the target was read back and
//! encoded by `tex::encode_color_buffer`) is the reference: the shader computes the same bytes.
//!
//! One invocation writes one 32-bit word of the output: for each of its bytes, the output pixel
//! that byte belongs to (linear or tiled order), that pixel's colour (the average of its scale
//! block of input pixels, flipped or not), encoded in the output format. An input pixel is read
//! where the CPU path would read it in guest memory: its index in the transfer's input layout is a
//! texel index in the target's tiled layout, inverted to the image texel. Its colour goes through
//! the input format (encode then decode), as the guest bytes would.

use crate::tex;
use crate::transfer::DisplayTransfer;

/// the push constants (16 words)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Params {
    /// the resident image (its tiled layout gives input indices their texels)
    pub target_w: u32,
    pub target_h: u32,
    /// input pixels that exist (the CPU path reads zero past them)
    pub in_pixels: u32,
    /// the input line length in pixels
    pub line: u32,
    /// the output size after the downscale
    pub out_w: u32,
    pub out_h: u32,
    /// bit 0 tiled input, bit 1 tiled output, bit 2 vertical flip
    pub flags: u32,
    pub scale_x: u32,
    pub scale_y: u32,
    /// LCD-numbered formats
    pub in_format: u32,
    pub out_format: u32,
    pub out_bytes: u32,
}

pub const TILED_IN: u32 = 1;
pub const TILED_OUT: u32 = 2;
pub const FLIP: u32 = 4;
/// invocations per work group
pub const GROUP: u32 = 64;

impl Params {
    pub fn words(&self) -> [u32; 16] {
        [
            self.target_w,
            self.target_h,
            self.in_pixels,
            self.line,
            self.out_w,
            self.out_h,
            self.flags,
            self.scale_x,
            self.scale_y,
            self.in_format,
            self.out_format,
            self.out_bytes,
            0,
            0,
            0,
            0,
        ]
    }

    /// the work groups a dispatch needs
    pub fn groups(&self) -> u32 {
        self.out_bytes.div_ceil(4).div_ceil(GROUP)
    }

    /// a read-back: the target's whole image encoded in its own format and tiled layout (what
    /// `tex::encode_color_buffer` writes), when its size is whole tiles
    pub fn encode(width: u32, height: u32, color_format: u32) -> Option<Params> {
        if width == 0 || height == 0 || width % 8 != 0 || height % 8 != 0 {
            return None;
        }
        let format = tex::color_buffer_to_lcd(color_format);
        Some(Params {
            target_w: width,
            target_h: height,
            in_pixels: width * height,
            line: width,
            out_w: width,
            out_h: height,
            flags: TILED_IN | TILED_OUT,
            scale_x: 1,
            scale_y: 1,
            in_format: format,
            out_format: format,
            out_bytes: width * height * tex::color_buffer_bpp(color_format),
        })
    }

    /// a display transfer whose input is the resident target `key` (address, colour format,
    /// width, height), when the GPU can compute exactly what the CPU path would: the input starts
    /// at the target, lies inside it, is tiled and in the target's own format, and the output
    /// does not overlap the target
    pub fn display_transfer(t: &DisplayTransfer, key: (u32, u32, u32, u32)) -> Option<Params> {
        let (address, color_format, width, height) = key;
        let (in_w, in_h) = (t.input_dims & 0xFFFF, t.input_dims >> 16);
        let (scale_x, scale_y) = match t.scaling() {
            1 => (2, 1),
            2 => (2, 2),
            _ => (1, 1),
        };
        let (out_w, out_h) = ((t.output_dims & 0xFFFF) / scale_x, (t.output_dims >> 16) / scale_y);
        if in_w == 0 || in_h == 0 || out_w == 0 || out_h == 0 || t.is_texture_copy() {
            return None;
        }
        let target_bytes = width * height * tex::color_buffer_bpp(color_format);
        let (is, ie) = t.input_range();
        let (os, oe) = t.output_range();
        let tiled_in = !t.input_linear() && !t.dont_swizzle();
        let tiled_out = t.input_linear() && !t.dont_swizzle();
        let usable = is == address
            && ie <= address + target_bytes
            && tiled_in
            && !tiled_out
            && width % 8 == 0
            && height % 8 == 0
            && t.input_format() == tex::color_buffer_to_lcd(color_format)
            && (oe <= address || os >= address + target_bytes);
        if !usable {
            return None;
        }
        // every input line is the input width long, crop or not (see `transfer::pixels`)
        let line = in_w;
        Some(Params {
            target_w: width,
            target_h: height,
            in_pixels: in_w * in_h,
            line,
            out_w,
            out_h,
            flags: TILED_IN | if t.flip() { FLIP } else { 0 },
            scale_x,
            scale_y,
            in_format: t.input_format(),
            out_format: t.output_format(),
            out_bytes: out_w * out_h * tex::lcd_bpp(t.output_format()),
        })
    }
}

/// the compute shader (GLSL; binding 0 the target image, 1 a nearest sampler, 2 the output words)
pub fn glsl() -> String {
    format!(
        r#"#version 450
layout(local_size_x = {GROUP}) in;
layout(set = 0, binding = 0) uniform texture2D target_image;
layout(set = 0, binding = 1) uniform sampler target_sampler;
layout(set = 0, binding = 2, std430) buffer Out {{ uint words[]; }};
layout(push_constant) uniform Push {{
    uint target_w; uint target_h; uint in_pixels; uint line;
    uint out_w; uint out_h; uint flags; uint scale_x;
    uint scale_y; uint in_format; uint out_format; uint out_bytes;
    uint p12; uint p13; uint p14; uint p15;
}} pc;

uint bpp(uint f) {{ return f == 0u ? 4u : (f == 1u ? 3u : 2u); }}

uint morton(uint x, uint y) {{
    return (x & 1u) | ((y & 1u) << 1) | ((x & 2u) << 1) | ((y & 2u) << 2) | ((x & 4u) << 2) | ((y & 4u) << 3);
}}

uvec2 demorton(uint m) {{
    uint x = (m & 1u) | ((m >> 1) & 2u) | ((m >> 2) & 4u);
    uint y = ((m >> 1) & 1u) | ((m >> 2) & 2u) | ((m >> 3) & 4u);
    return uvec2(x, y);
}}

uint encode(uint f, uvec4 c) {{
    if (f == 0u) {{ return c.a | (c.b << 8) | (c.g << 16) | (c.r << 24); }}
    if (f == 1u) {{ return c.b | (c.g << 8) | (c.r << 16); }}
    if (f == 2u) {{ return ((c.r >> 3) << 11) | ((c.g >> 2) << 5) | (c.b >> 3); }}
    if (f == 3u) {{ return ((c.r >> 3) << 11) | ((c.g >> 3) << 6) | ((c.b >> 3) << 1) | (c.a >> 7); }}
    return ((c.r >> 4) << 12) | ((c.g >> 4) << 8) | ((c.b >> 4) << 4) | (c.a >> 4);
}}

uint x5(uint v) {{ return (v << 3) | (v >> 2); }}
uint x6(uint v) {{ return (v << 2) | (v >> 4); }}

uvec4 decode(uint f, uint v) {{
    if (f == 0u) {{ return uvec4(v >> 24, (v >> 16) & 255u, (v >> 8) & 255u, v & 255u); }}
    if (f == 1u) {{ return uvec4((v >> 16) & 255u, (v >> 8) & 255u, v & 255u, 255u); }}
    if (f == 2u) {{ return uvec4(x5(v >> 11), x6((v >> 5) & 63u), x5(v & 31u), 255u); }}
    if (f == 3u) {{ return uvec4(x5(v >> 11), x5((v >> 6) & 31u), x5((v >> 1) & 31u), (v & 1u) != 0u ? 255u : 0u); }}
    return uvec4(((v >> 12) & 15u) * 17u, ((v >> 8) & 15u) * 17u, ((v >> 4) & 15u) * 17u, (v & 15u) * 17u);
}}

// an input pixel as the CPU path reads it from guest memory (zero past the input)
uvec4 input_pixel(uint x, uint y) {{
    uint index = (pc.flags & 1u) != 0u
        ? (y & ~7u) * pc.line + (x & ~7u) * 8u + morton(x & 7u, y & 7u)
        : y * pc.line + x;
    if (index >= pc.in_pixels) {{ return uvec4(0u); }}
    uint tile = index >> 6;
    uint tiles = pc.target_w >> 3;
    uvec2 m = demorton(index & 63u);
    ivec2 at = ivec2(int((tile % tiles) * 8u + m.x), int((tile / tiles) * 8u + m.y));
    vec4 v = texelFetch(sampler2D(target_image, target_sampler), at, 0);
    uvec4 c = uvec4(round(clamp(v, 0.0, 1.0) * 255.0));
    return decode(pc.in_format, encode(pc.in_format, c));
}}

uvec4 output_pixel(uint p) {{
    uint x;
    uint y;
    if ((pc.flags & 2u) != 0u) {{
        uint tile = p >> 6;
        uint tiles = pc.out_w >> 3;
        uvec2 m = demorton(p & 63u);
        x = (tile % tiles) * 8u + m.x;
        y = (tile / tiles) * 8u + m.y;
    }} else {{
        x = p % pc.out_w;
        y = p / pc.out_w;
    }}
    bool flip = (pc.flags & 4u) != 0u;
    uint n = pc.scale_x * pc.scale_y;
    if (n == 1u) {{
        return input_pixel(x, flip ? pc.out_h - 1u - y : y);
    }}
    uvec4 sum = uvec4(0u);
    for (uint dy = 0u; dy < pc.scale_y; dy++) {{
        for (uint dx = 0u; dx < pc.scale_x; dx++) {{
            uint sy = y * pc.scale_y + dy;
            if (flip) {{ sy = pc.out_h * pc.scale_y - 1u - sy; }}
            sum += input_pixel(x * pc.scale_x + dx, sy);
        }}
    }}
    return sum / n;
}}

void main() {{
    uint word = gl_GlobalInvocationID.x;
    uint first = word * 4u;
    if (first >= pc.out_bytes) {{ return; }}
    uint size = bpp(pc.out_format);
    uint value = 0u;
    uint pixel = 0xFFFFFFFFu;
    uint bits = 0u;
    for (uint b = 0u; b < 4u; b++) {{
        uint at = first + b;
        if (at >= pc.out_bytes) {{ break; }}
        uint p = at / size;
        if (p != pixel) {{
            pixel = p;
            bits = encode(pc.out_format, output_pixel(p));
        }}
        value |= ((bits >> (8u * (at % size))) & 255u) << (8u * b);
    }}
    words[word] = value;
}}
"#
    )
}
