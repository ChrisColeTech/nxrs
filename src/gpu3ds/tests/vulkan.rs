//! The Vulkan executor end to end (opt-in: `GPU3DS_VK_TEST=1` and `NXGFX_GPU=<index>`; a plain
//! `cargo test` skips it and never opens a device). A PICA command list built here uploads a vertex
//! program, sets the TEV, the vertex loaders, a texture and an RGBA8 render target in "VRAM", and
//! draws two triangles: one with a vertex colour, one sampling an RGB565 texture whose top half is
//! red and bottom half green. The rendered pixels are read back from guest memory and checked
//! (colour, coverage, texture orientation); `GPU3DS_VK_OUT=<file.png>` also writes the target.

use gpu3ds::{tex, Gpu, Guest, Irq};
use std::sync::Mutex;

struct Flat {
    base: u32,
    bytes: Mutex<Vec<u8>>,
}

impl Guest for Flat {
    fn read(&self, address: u32, out: &mut [u8]) {
        let bytes = self.bytes.lock().unwrap();
        for (i, b) in out.iter_mut().enumerate() {
            *b = bytes.get((address.wrapping_sub(self.base)) as usize + i).copied().unwrap_or(0);
        }
    }
    fn write(&self, address: u32, data: &[u8]) {
        let mut bytes = self.bytes.lock().unwrap();
        for (i, b) in data.iter().enumerate() {
            if let Some(slot) = bytes.get_mut((address.wrapping_sub(self.base)) as usize + i) {
                *slot = *b;
            }
        }
    }
}

const VRAM: u32 = 0x1800_0000;
const LIST: u32 = VRAM;
const VERTICES: u32 = VRAM + 0x1_0000;
const TEXTURE: u32 = VRAM + 0x2_0000;
const COLOR: u32 = VRAM + 0x4_0000;
const DEPTH: u32 = VRAM + 0x8_0000;
const SIZE: u32 = 64;
const F24_32: u32 = 0x44_0000;
const DESC_IDENTITY: u32 = 0xF | (0x1B << 5) | (0x1B << 14) | (0x1B << 23);

fn mov(dst: u32, src: u32) -> u32 {
    (0x13 << 26) | (dst << 21) | (src << 12)
}

fn put(list: &mut Vec<u32>, id: u16, value: u32) {
    list.push(value);
    list.push(id as u32 | (0xF << 16));
}

#[test]
fn renders_a_coloured_and_a_textured_triangle() {
    if std::env::var("GPU3DS_VK_TEST").is_err() || std::env::var("NXGFX_GPU").is_err() {
        eprintln!("skipped: set GPU3DS_VK_TEST=1 and NXGFX_GPU=<index> to run the Vulkan test");
        return;
    }
    let guest = Flat { base: VRAM, bytes: Mutex::new(vec![0; 0x10_0000]) };
    // vertices: position (4 floats), colour (4 floats), texcoord (2 floats); stride 40
    let vertex = |p: [f32; 2], c: [f32; 4], t: [f32; 2]| -> Vec<f32> { vec![p[0], p[1], -0.5, 1.0, c[0], c[1], c[2], c[3], t[0], t[1]] };
    let blue = [0.0, 0.0, 1.0, 1.0];
    let white = [1.0; 4];
    let mut floats = Vec::new();
    // draw 1: lower-left half, blue
    floats.extend(vertex([-1.0, -1.0], blue, [0.0, 0.0]));
    floats.extend(vertex([1.0, -1.0], blue, [1.0, 0.0]));
    floats.extend(vertex([-1.0, 1.0], blue, [0.0, 1.0]));
    // draw 2: upper-right half, textured
    floats.extend(vertex([1.0, 1.0], white, [1.0, 1.0]));
    floats.extend(vertex([-1.0, 1.0], white, [0.0, 1.0]));
    floats.extend(vertex([1.0, -1.0], white, [1.0, 0.0]));
    let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
    guest.write(VERTICES, &bytes);
    // the texture: RGB565 8x8, memory rows 0-3 (the top, t near 1) red, rows 4-7 green
    let mut texture = vec![0u8; 128];
    for y in 0..8 {
        for x in 0..8 {
            let value: u16 = if y < 4 { 0xF800 } else { 0x07E0 };
            let at = (tex::tiled_index(x, y, 8) * 2) as usize;
            texture[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
    }
    guest.write(TEXTURE, &texture);
    // the target starts black (opaque)
    let black: Vec<u8> = [0xFFu8, 0, 0, 0].repeat((SIZE * SIZE) as usize);
    guest.write(COLOR, &black);

    let mut list = Vec::new();
    // the vertex program: o0 = v0, o1 = v1, o2 = v2
    put(&mut list, 0x2CB, 0);
    for word in [mov(0, 0), mov(1, 1), mov(2, 2), 0x22 << 26] {
        put(&mut list, 0x2CC, word);
    }
    put(&mut list, 0x2D5, 0);
    put(&mut list, 0x2D6, DESC_IDENTITY);
    put(&mut list, 0x2BA, 0);
    put(&mut list, 0x2BD, 0b111);
    put(&mut list, 0x2BB, 0x210);
    put(&mut list, 0x04F, 3);
    put(&mut list, 0x050, 0x0302_0100);
    put(&mut list, 0x051, 0x0B0A_0908);
    put(&mut list, 0x052, 0x1F1F_0D0C);
    // vertex input: 3 attributes (float x4, float x4, float x2), one loader, stride 40
    put(&mut list, 0x200, VERTICES / 8);
    put(&mut list, 0x201, 0xF | (0xF << 4) | (0x7 << 8));
    put(&mut list, 0x202, 2 << 28);
    put(&mut list, 0x203, 0);
    put(&mut list, 0x204, 0x210);
    put(&mut list, 0x205, (40 << 16) | (3 << 28));
    // rasteriser and target
    put(&mut list, 0x041, F24_32);
    put(&mut list, 0x043, F24_32);
    put(&mut list, 0x068, 0);
    put(&mut list, 0x04D, 0xBF_0000);
    put(&mut list, 0x04E, 0);
    put(&mut list, 0x113, 0xF);
    put(&mut list, 0x115, 0);
    put(&mut list, 0x107, 0xF00);
    put(&mut list, 0x100, 0xE4_0000);
    put(&mut list, 0x102, 3);
    put(&mut list, 0x116, 3);
    put(&mut list, 0x117, 0);
    put(&mut list, 0x11C, DEPTH / 8);
    put(&mut list, 0x11D, COLOR / 8);
    put(&mut list, 0x11E, SIZE | ((SIZE - 1) << 12));
    // TEV: stage 0 replace with the primary colour; stages 1-5 pass the previous result
    for (i, &stage) in [0x0C0u16, 0x0C8, 0x0D0, 0x0D8, 0x0F0, 0x0F8].iter().enumerate() {
        put(&mut list, stage, if i == 0 { 0 } else { 0x000F_000F });
        put(&mut list, stage + 1, 0);
        put(&mut list, stage + 2, 0);
        put(&mut list, stage + 3, 0);
        put(&mut list, stage + 4, 0);
    }
    put(&mut list, 0x080, 0);
    // draw 1
    put(&mut list, 0x25E, 0);
    put(&mut list, 0x228, 3);
    put(&mut list, 0x22A, 0);
    put(&mut list, 0x22E, 1);
    // draw 2: texture unit 0 (8x8 RGB565, nearest), TEV stage 0 replace with texture 0
    put(&mut list, 0x080, 1);
    put(&mut list, 0x082, 8 | (8 << 16));
    put(&mut list, 0x083, 0);
    put(&mut list, 0x085, TEXTURE / 8);
    put(&mut list, 0x08E, 3);
    put(&mut list, 0x0C0, 0x0003_0003);
    put(&mut list, 0x22A, 3);
    put(&mut list, 0x22E, 1);
    put(&mut list, 0x010, 0x1234_5678);
    let words: Vec<u8> = list.iter().flat_map(|w| w.to_le_bytes()).collect();
    guest.write(LIST, &words);

    let gpu = Gpu::new(true);
    eprintln!("device: {}", gpu.device);
    let irqs = gpu.process_command_list(&guest, LIST, words.len() as u32);
    eprintln!("{}", gpu.stats());
    for (gap, count) in gpu.gaps() {
        eprintln!("gap [{count}x] {gap}");
    }
    assert_eq!(irqs, vec![Irq::P3d]);
    // 3DS-W5d: the target stays on the GPU after the list (no read-back) until the guest reads it
    let mut target = vec![0u8; (SIZE * SIZE * 4) as usize];
    guest.read(COLOR, &mut target);
    assert_eq!(target, black, "no read-back at the end of the list");
    gpu.sync_read(&guest, COLOR, COLOR + SIZE * SIZE * 4, gpu3ds::vk::WHY_CACHE);
    guest.read(COLOR, &mut target);
    let rgba = tex::decode_color_buffer(0, SIZE, SIZE, &target);
    if let Ok(path) = std::env::var("GPU3DS_VK_OUT") {
        let file = std::fs::File::create(&path).expect("the PNG");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), SIZE, SIZE);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
    // PICA window coordinates (y up) -> rows top first
    let px = |x: u32, y: u32| {
        let o = (((SIZE - 1 - y) * SIZE + x) * 4) as usize;
        [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
    };
    assert_eq!(px(8, 8), [0, 0, 255, 255], "draw 1: the vertex colour in the lower-left half");
    assert_eq!(px(56, 56), [255, 0, 0, 255], "draw 2: t near 1 samples the texture's top rows (red)");
    assert_eq!(px(60, 10), [0, 255, 0, 255], "draw 2: t near 0 samples the bottom rows (green)");
}
