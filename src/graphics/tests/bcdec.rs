//! `tex::bcdec` (the CPU decoders a device without BC formats gets) against the GPU's own decoders of the same
//! blocks, on a GPU that has them: random blocks of BC1, BC2, BC3, BC4, BC5 and every BC7 mode.
//! `cargo test --release -p graphics --features gpu-tests --test bcdec -- --test-threads=1`.
#![cfg(feature = "gpu-tests")]

use ash::vk;
use nxgfx::tex::bcdec::{self, Bc};

/// One GPU test at a time (they share the process's device). The other GPU tests' `common` module is not used:
/// its guest-memory helper has no macOS form, and these tests need none.
mod common {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    pub fn setup() -> std::sync::MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn gpu() -> &'static nxgfx::vk::Gpu {
    // the back end comes up with a device: initialize one through NVN as a game would
    let mut dev = nxgfx::nvn::types::NVNdevice::boxed();
    let mut db = nxgfx::nvn::types::NVNdeviceBuilder::boxed();
    unsafe {
        nxgfx::nvn::device::nvnDeviceBuilderSetDefaults(&mut *db);
        assert_eq!(nxgfx::nvn::device::nvnDeviceInitialize(&mut *dev, &*db), 1);
    }
    std::mem::forget(dev);
    nxgfx::vk::Gpu::get().unwrap()
}

/// A small generator (xorshift): the same blocks every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next() >> 24) as u8).collect()
    }
}

/// `count` blocks side by side (a 4-texel-high strip): the CPU's texels and the GPU's, and the largest difference
/// of any channel.
fn against_the_gpu(format: vk::Format, blocks: &[u8]) -> (u8, usize) {
    let bc = Bc::of(format).unwrap();
    let n = blocks.len() / bc.block_bytes();
    let (w, h) = (n as u32 * 4, 4);
    let cpu = bcdec::decode(bc, blocks, blocks.len(), w, h);
    let hw = nxgfx::tex::astc::bc_hw_decode(gpu(), format, blocks, w, h)
        .expect("the GPU decodes this format");
    assert_eq!(cpu.len(), hw.len());
    let mut worst = (0u8, 0usize);
    for (i, (a, b)) in cpu.iter().zip(&hw).enumerate() {
        let d = a.abs_diff(*b);
        if d > worst.0 {
            worst = (d, i);
        }
    }
    worst
}

#[test]
fn bc1_to_bc5_match_the_gpu() {
    let _l = common::setup();
    let mut rng = Rng(0x9e3779b97f4a7c15);
    for (format, tolerance) in [
        // the two interpolated colours of a BC1 block may be rounded either way by a decoder (the format allows it)
        (vk::Format::BC1_RGBA_UNORM_BLOCK, 3),
        (vk::Format::BC2_UNORM_BLOCK, 3),
        (vk::Format::BC3_UNORM_BLOCK, 3),
        // a GPU interpolates a BC4 ramp at more than 8 bits and the read-back rounds it: up to 2 of 255 apart
        // from the 8-bit ramp (measured on an Apple M5)
        (vk::Format::BC4_UNORM_BLOCK, 2),
        (vk::Format::BC5_UNORM_BLOCK, 2),
    ] {
        let bc = Bc::of(format).unwrap();
        let blocks = rng.bytes(bc.block_bytes() * 512);
        let (d, at) = against_the_gpu(format, &blocks);
        assert!(
            d <= tolerance,
            "{format:?}: a channel differs by {d} (byte {at})"
        );
    }
}

/// Random blocks of each BC7 mode (the mode's bit set over random bits): exact, as BC7 decoding is.
#[test]
fn bc7_every_mode_matches_the_gpu() {
    let _l = common::setup();
    let mut rng = Rng(0x243f6a8885a308d3);
    for mode in 0..8u32 {
        let mut blocks = rng.bytes(16 * 1024);
        for b in blocks.chunks_mut(16) {
            b[0] = (b[0] & !((1u8 << mode) - 1) & !(1 << mode)) | (1 << mode);
            b[0] &= !((1u16 << mode) - 1) as u8;
        }
        let (d, at) = against_the_gpu(vk::Format::BC7_UNORM_BLOCK, &blocks);
        assert_eq!(
            d,
            0,
            "mode {mode}: block {} texel {} differs by {d}",
            at / 64,
            (at / 4) % 16
        );
    }
}

/// How `bcdec::P3` was made, and that it is what this GPU decodes: for each of the 64 partitions a mode-2 block
/// whose three subsets are black, red and green with every index 0; the picture says which texel is in which.
#[test]
fn three_subset_partitions_from_the_gpu() {
    let _l = common::setup();
    let mut blocks = Vec::new();
    for part in 0..64u128 {
        // mode 2: bit 2, then 6 partition bits, then R of the six endpoints (5 bits each), G, B
        let mut v: u128 = 1 << 2 | part << 3;
        let at = 9;
        v |= 31 << (at + 5 * 2) | 31 << (at + 5 * 3); // R of subset 1's two endpoints
        v |= 31 << (at + 30 + 5 * 4) | 31 << (at + 30 + 5 * 5); // G of subset 2's
        blocks.extend_from_slice(&v.to_le_bytes());
    }
    let hw = nxgfx::tex::astc::bc_hw_decode(gpu(), vk::Format::BC7_UNORM_BLOCK, &blocks, 64 * 4, 4)
        .unwrap();
    let mut table = [0u32; 64];
    for (part, t) in table.iter_mut().enumerate() {
        for i in 0..16 {
            let (x, y) = (part * 4 + i % 4, i / 4);
            let px = &hw[(y * 256 + x) * 4..][..4];
            let s = if px[0] > 128 {
                1
            } else if px[1] > 128 {
                2
            } else {
                0
            };
            *t |= s << (2 * i);
        }
    }
    let text: Vec<String> = table.iter().map(|v| format!("{v:#010x}")).collect();
    println!("P3 from this GPU:\n{}", text.join(", "));
    assert_eq!(table, bcdec::P3, "bcdec::P3 is not what this GPU decodes");
}
