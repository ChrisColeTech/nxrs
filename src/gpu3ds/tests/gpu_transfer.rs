//! 3DS-W5e: display transfers out of a GPU-resident target run on the GPU copy engine
//! (`shader::transfer`). The pure tests check the shader builds and which transfers qualify; the
//! Vulkan test (opt-in: `GPU3DS_VK_TEST=1 NXGFX_GPU=<index>`) draws a gradient into a 48x64 RGBA8
//! target, runs transfers of every output format, flip, crop and downscale on the GPU, then reads
//! the target back and runs the same transfers on the CPU path: the bytes must be equal.

use gpu3ds::shader::transfer::{Params, FLIP, TILED_IN, TILED_OUT};
use gpu3ds::transfer::{display_transfer, DisplayTransfer};
use gpu3ds::{tex, Gpu, Guest};
use std::sync::Mutex;

#[test]
fn the_copy_shader_builds() {
    gpu3ds::shader::compile(&gpu3ds::shader::transfer::glsl(), naga::ShaderStage::Compute).expect("the copy shader compiles");
}

const TARGET: (u32, u32, u32, u32) = (0x1837_0800, 0, 240, 400);

fn lcd_transfer(flags: u32, output: u32) -> DisplayTransfer {
    DisplayTransfer { input: TARGET.0, output, input_dims: 240 | (400 << 16), output_dims: 240 | (400 << 16), flags }
}

#[test]
fn the_lcd_transfer_qualifies_with_the_cpu_paths_geometry() {
    // Sonic's top screen: RGBA8 target -> RGB8 LCD, flipped, linear output
    let p = Params::display_transfer(&lcd_transfer(1 | (1 << 12), 0x1800_0000), TARGET).expect("qualifies");
    assert_eq!((p.out_w, p.out_h, p.line, p.in_pixels), (240, 400, 240, 240 * 400));
    assert_eq!(p.flags, TILED_IN | FLIP);
    assert_eq!((p.in_format, p.out_format, p.out_bytes), (0, 1, 240 * 400 * 3));
    // a 2x2 downscale halves the output, the output size register is the size before it
    let p = Params::display_transfer(&lcd_transfer(2 << 24, 0x1840_0000), TARGET).expect("qualifies");
    assert_eq!((p.out_w, p.out_h, p.scale_x, p.scale_y, p.out_bytes), (120, 200, 2, 2, 120 * 200 * 4));
}

#[test]
fn transfers_the_gpu_cannot_read_exactly_stay_on_the_cpu() {
    // a linear input, another input format, an input past the target's start, an output over it
    assert_eq!(Params::display_transfer(&lcd_transfer(2, 0x1800_0000), TARGET), None);
    assert_eq!(Params::display_transfer(&lcd_transfer(1 << 8, 0x1800_0000), TARGET), None);
    let mut t = lcd_transfer(0, 0x1800_0000);
    t.input += 0x100;
    assert_eq!(Params::display_transfer(&t, TARGET), None);
    assert_eq!(Params::display_transfer(&lcd_transfer(0, TARGET.0 + 0x1000), TARGET), None);
    // the texture-copy flag is the copy path's
    assert_eq!(Params::display_transfer(&lcd_transfer(8, 0x1800_0000), TARGET), None);
}

#[test]
fn a_read_back_encodes_the_targets_own_tiled_layout() {
    let p = Params::encode(240, 400, 2).expect("whole tiles");
    assert_eq!(p.flags, TILED_IN | TILED_OUT);
    assert_eq!((p.in_format, p.out_format), (3, 3), "PICA RGB5A1 is LCD format 3");
    assert_eq!(p.out_bytes, 240 * 400 * 2);
    assert_eq!(Params::encode(20, 16, 0), None, "a partial tile stays on the CPU path");
}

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
const VERTICES: u32 = VRAM + 0x1_0000;
const COLOR: u32 = VRAM + 0x4_0000;
const DEPTH: u32 = VRAM + 0x8_0000;
const OUT: u32 = VRAM + 0x10_0000;
const W: u32 = 48;
const H: u32 = 64;
const F24_32: u32 = 0x44_0000;
const DESC_IDENTITY: u32 = 0xF | (0x1B << 5) | (0x1B << 14) | (0x1B << 23);

fn put(list: &mut Vec<u32>, id: u16, value: u32) {
    list.push(value);
    list.push(id as u32 | (0xF << 16));
}

/// a command list drawing two triangles over the whole W x H target with a colour (and alpha)
/// gradient from the vertex colours
fn gradient_list(guest: &Flat) -> Vec<u8> {
    let corners = [
        ([-1.0f32, -1.0], [1.0f32, 0.0, 0.1, 1.0]),
        ([1.0, -1.0], [0.0, 1.0, 0.3, 0.2]),
        ([-1.0, 1.0], [0.2, 0.1, 1.0, 0.6]),
        ([1.0, 1.0], [0.9, 0.8, 0.0, 0.9]),
    ];
    let mut floats = Vec::new();
    for i in [0, 1, 2, 3, 2, 1] {
        let (p, c) = corners[i];
        floats.extend([p[0], p[1], -0.5, 1.0, c[0], c[1], c[2], c[3]]);
    }
    let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
    guest.write(VERTICES, &bytes);
    let mut list = Vec::new();
    // o0 = v0, o1 = v1
    put(&mut list, 0x2CB, 0);
    for word in [(0x13 << 26) | (0 << 21), (0x13 << 26) | (1 << 21) | (1 << 12), 0x22 << 26] {
        put(&mut list, 0x2CC, word);
    }
    put(&mut list, 0x2D5, 0);
    put(&mut list, 0x2D6, DESC_IDENTITY);
    put(&mut list, 0x2BA, 0);
    put(&mut list, 0x2BD, 0b11);
    put(&mut list, 0x2BB, 0x10);
    put(&mut list, 0x04F, 2);
    put(&mut list, 0x050, 0x0302_0100);
    put(&mut list, 0x051, 0x0B0A_0908);
    put(&mut list, 0x200, VERTICES / 8);
    put(&mut list, 0x201, 0xF | (0xF << 4));
    put(&mut list, 0x202, 1 << 28);
    put(&mut list, 0x203, 0);
    put(&mut list, 0x204, 0x10);
    put(&mut list, 0x205, (32 << 16) | (2 << 28));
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
    put(&mut list, 0x11E, W | ((H - 1) << 12));
    for (i, &stage) in [0x0C0u16, 0x0C8, 0x0D0, 0x0D8, 0x0F0, 0x0F8].iter().enumerate() {
        put(&mut list, stage, if i == 0 { 0 } else { 0x000F_000F });
        put(&mut list, stage + 1, 0);
        put(&mut list, stage + 2, 0);
        put(&mut list, stage + 3, 0);
        put(&mut list, stage + 4, 0);
    }
    put(&mut list, 0x080, 0);
    put(&mut list, 0x25E, 0);
    put(&mut list, 0x228, 6);
    put(&mut list, 0x22A, 0);
    put(&mut list, 0x22E, 1);
    put(&mut list, 0x010, 0x1234_5678);
    list.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn gpu_transfers_equal_the_cpu_path() {
    if std::env::var("GPU3DS_VK_TEST").is_err() || std::env::var("NXGFX_GPU").is_err() {
        eprintln!("skipped: set GPU3DS_VK_TEST=1 and NXGFX_GPU=<index> to run the Vulkan test");
        return;
    }
    let guest = Flat { base: VRAM, bytes: Mutex::new(vec![0; 0x20_0000]) };
    guest.write(COLOR, &[0xFFu8, 0, 0, 0].repeat((W * H) as usize));
    let words = gradient_list(&guest);
    guest.write(VRAM, &words);
    let gpu = Gpu::new(true);
    gpu.process_command_list(&guest, VRAM, words.len() as u32);
    let dims = W | (H << 16);
    // (flags, output dims): every output format, flip, crop, 2x1 and 2x2 downscales
    let cases = [
        (1 << 12, dims),
        (1 | (1 << 12), dims),
        (1 | (2 << 12), dims),
        (3 << 12, dims),
        (1 | (4 << 12), dims),
        (2 << 24, dims),
        (1 | (3 << 12) | (1 << 24), dims),
        (1 | (2 << 24) | (1 << 12), dims),
        (4 | (1 << 12), (W / 2) | (H << 16)),
    ];
    let transfer = |i: usize, flags: u32, out_dims: u32| DisplayTransfer { input: COLOR, output: OUT + i as u32 * 0x4000, input_dims: dims, output_dims: out_dims, flags };
    for (i, &(flags, out_dims)) in cases.iter().enumerate() {
        gpu.display_transfer(&guest, &transfer(i, flags, out_dims));
    }
    let line = gpu.profile_since_last();
    assert!(line.contains(&format!("on the GPU {}", cases.len())), "every case ran on the GPU: {line}");
    // the CPU path: the target read back into guest memory (the GPU encode), the same transfers
    gpu.sync_read(&guest, COLOR, COLOR + W * H * 4, gpu3ds::vk::WHY_CACHE);
    let mut target = vec![0u8; (W * H * 4) as usize];
    guest.read(COLOR, &mut target);
    let rgba = tex::decode_color_buffer(0, W, H, &target);
    // rows top first: window y up, so the top row is y = H - 1 (the (-1, 1) corner's colour)
    let top_left = &rgba[..4];
    assert!(top_left[2] > 200 && top_left[0] < 80, "the top-left corner is the blue vertex: {top_left:?}");
    let cpu = Flat { base: VRAM, bytes: Mutex::new(guest.bytes.lock().unwrap().clone()) };
    for (i, &(flags, out_dims)) in cases.iter().enumerate() {
        let t = transfer(i, flags, out_dims);
        let (os, oe) = t.output_range();
        let mut from_gpu = vec![0u8; (oe - os) as usize];
        guest.read(os, &mut from_gpu);
        let reference = DisplayTransfer { output: OUT + 0x8_0000, ..t };
        display_transfer(&cpu, &reference);
        let mut from_cpu = vec![0u8; (oe - os) as usize];
        cpu.read(reference.output, &mut from_cpu);
        let differ = from_gpu.iter().zip(&from_cpu).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "case {i} (flags {flags:#x}): {differ} of {} bytes differ", from_cpu.len());
    }
}
