//! Opt-in interpreter timing over loops of guest words sampled in NSMBU's
//! course (NSMBU-RT-COURSE), through the hosted path: backed guest pages,
//! live permission checks and the shared decode cache. Run alone:
//! `cargo test --release -p runtime --lib a32_loop_timing -- --ignored --nocapture`

use super::*;
use crate::a32::portable::Mapped;
use crate::a32::regions::{CODE_BASE, HEAP_BASE, STACK_BASE};
use crate::a32::{host_of, portable_space, run, Module32};

/// Each loop ends in a branch back to its first word and re-establishes its
/// pointers, so it stays inside its pages for any number of quanta.
fn loops() -> Vec<(&'static str, Vec<u32>)> {
    let close = |mut words: Vec<u32>| {
        let back = -(words.len() as i32) - 2;
        words.push(0xea00_0000 | (back as u32 & 0x00ff_ffff));
        words
    };
    vec![
        ("alu", close(vec![
            0xe280_0001, 0xe040_1002, 0xe1a0_2001, 0xe021_3002,
            0xe082_4103, 0xe350_0000, 0xe244_5001, 0xe1a0_6105,
        ])),
        ("load-store", close(vec![
            0xe598_1000, 0xe588_1004, 0xe5d8_2001, 0xe5c8_2008,
            0xe599_3010, 0xe589_3014, 0xe798_4105, 0xe788_4105,
        ])),
        ("stack", close(vec![
            0xe92d_4c70, 0xe28d_b010, 0xe58d_0000, 0xe59d_1000,
            0xe8bd_4c70, 0xe92d_4830, 0xe8bd_4830,
        ])),
        // 011c59a0: the renderer's Q31 mix (VMULL, VQRSHRN, VQADD, VLD1, VST1).
        ("neon-mix", close(vec![
            0xe1a0_0008, 0xf2e0_4ca1, 0xe240_2008, 0xf462_278f,
            0xf2e2_0974, 0xf262_20b0, 0xf2e0_4ca1, 0xf442_278f,
            0xf460_278f, 0xf2e2_0974, 0xf262_20b0, 0xf440_278f,
        ])),
        // 011cbf98: the renderer's ramped mix.
        ("neon-ramp", close(vec![
            0xe1a0_0008, 0xe1a0_1009, 0xf461_278d, 0xf460_378f,
            0xf2e2_4ca1, 0xf261_18a0, 0xf2f1_2974, 0xf263_20b2,
            0xf440_278d,
        ])),
        // 011c5500: the renderer's resampler body (SXTH, SMULBB, SMLABB, SSAT).
        ("resample", close(vec![
            0xe1a0_a00d, 0xe3a0_2000, 0xe7d7_5002, 0xe6bf_1079, 0xe163_0a81,
            0xe1a0_4e05, 0xe083_3054, 0xe6bf_4078, 0xe164_0a84,
            0xe101_4c81, 0xe00e_4c05, 0xe081_1054, 0xe281_1b01,
            0xe1a0_15c1, 0xe6af_8011, 0xe6bf_1078, 0xe103_3c81,
            0xe7aa_1182, 0xe1a0_35c3, 0xe6af_9013,
        ])),
        // 009de134: a sum of squares (LDRSH, SMULBB, ADDS, ADC).
        ("energy", close(vec![
            0xe288_3002, 0xe153_70f2, 0xe167_0787, 0xe097_0000,
            0xe1d3_70f0, 0xe2a1_1000, 0xe167_0787, 0xe097_0000,
            0xe2a1_1000,
        ])),
        ("vfp-compare", close(vec![
            0xed98_0a00, 0xedd8_0a01, 0xeeb4_0ae0, 0xeef1_fa10,
            0x4280_1001, 0xee30_0a20, 0xed88_0a02,
        ])),
        // Main thread: PC-relative literal loads and bit field forms.
        ("main-mix", close(vec![
            0xe3a0_0000, 0xe79f_0000, 0xe598_001c, 0xe1a0_1730,
            0xe7e0_21d1, 0xe009_2730, 0xe7e0_30d1, 0xe110_0411,
            0xe1d8_10b0, 0xe1c8_10b4,
        ])),
    ]
}

/// Many short distinct functions called in a scrambled order, like the main
/// guest thread: a taken branch every few instructions and no sequence short
/// enough for the host to learn.
fn short_blocks(functions: usize, calls: usize) -> Vec<u32> {
    const BODY: [u32; 18] = [
        0xe280_0001, 0xe041_1002, 0xe1a0_2001, 0xe021_3002, 0xe082_4103, 0xe598_1000,
        0xe588_1004, 0xe598_3010, 0xe5d8_2001, 0xe350_0000, 0x03a0_5001, 0x11a0_6000,
        0xe7e0_21d1, 0xe009_2730, 0xe110_0411, 0xe1a0_1730, 0xe023_1092, 0xe1d8_10b0,
    ];
    let mut seed = 0x9e37_79b9u32;
    let mut random = move |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    let mut words = vec![0u32; calls + 1];
    let mut starts = vec![];
    for _ in 0..functions {
        starts.push(words.len());
        let frame = random(3) == 0;
        if frame {
            words.push(0xe92d_4010);
        }
        for _ in 0..2 + random(5) {
            words.push(BODY[random(BODY.len() as u32) as usize]);
        }
        if random(2) == 0 {
            // CMP r0, #n; BEQ over one instruction.
            words.push(0xe350_0000 | random(4));
            words.push(0x0a00_0000);
            words.push(BODY[random(BODY.len() as u32) as usize]);
        }
        words.push(if frame { 0xe8bd_8010 } else { 0xe12f_ff1e });
    }
    let branch = |from: usize, to: usize| (to as i64 - from as i64 - 2) as u32 & 0x00ff_ffff;
    for at in 0..calls {
        let to = starts[random(functions as u32) as usize];
        words[at] = 0xeb00_0000 | branch(at, to);
    }
    words[calls] = 0xea00_0000 | branch(calls, 0);
    words
}

#[test]
#[ignore = "timing; run alone"]
fn a32_loop_timing() {
    let _space = portable_space().unwrap();
    let code = CODE_BASE;
    let (heap, stack) = (HEAP_BASE, STACK_BASE);
    const TEXT: u64 = 0x10_0000;
    let pages = [(code, TEXT), (heap, 65536), (stack, 65536)];
    for &(base, size) in &pages {
        assert!(crate::mem::commit(base, size));
    }
    let mut loops = loops();
    loops.push(("short-blocks", short_blocks(600, 900)));
    // A code footprint past the first-level data cache, as the main thread's is.
    loops.push(("cold-blocks", short_blocks(5000, 3000)));
    // The small loops have a 4 KiB page each; the last two span many.
    let offset = |i: usize| if i < 10 { i * 4096 } else { 0x1_0000 * (i - 8) };
    for (i, (_, words)) in loops.iter().enumerate() {
        assert!(offset(i) + words.len() * 4 <= TEXT as usize);
        for (j, &word) in words.iter().enumerate() {
            let at = code + (offset(i) + j * 4) as u64;
            // SAFETY: the just-committed code page; no guest thread is running.
            unsafe { (host_of(at) as *mut u32).write(word) };
        }
    }
    let mut mapped = Mapped::new(&[Module32 {
        name: "timing".into(),
        base: code as u32,
        size: TEXT as u32,
        image: crate::loader::Image {
            text: (0, TEXT),
            rodata: (0, 0),
            data: (0, 0),
            bss: 0,
            bytes: vec![],
            build_id: [0; 32],
        },
        dynamic: Default::default(),
    }]);
    let (read, write) = run::page_tables(&pages, &pages[1..]);
    mapped.bind_pages(&read, &write);
    mapped.resize(65536);
    // `NXRS_A32_TIMING=name` runs one loop for long enough to sample it.
    let only = std::env::var("NXRS_A32_TIMING").ok();
    let quanta = if only.is_some() { 200_000 } else { 2000 };
    for (i, (name, words)) in loops.iter().enumerate() {
        if only.as_deref().is_some_and(|o| o != *name) {
            continue;
        }
        let mut s = entry();
        s.r[8] = heap as u32 + 256;
        s.r[9] = heap as u32 + 1024;
        s.r[7] = heap as u32 + 2048;
        // "resample" writes below-to-above from SP; "stack" pushes below it.
        s.r[13] = stack as u32 + 32768;
        s.r[15] = code as u32 + offset(i) as u32;
        s.r[5] = 3;
        s.q[8] = [0x1234_5678, 0x9abc_def0, 0x4000_0000, 0x2000_0000];
        // Warm the decode cache outside the timed region.
        assert_eq!(mapped.run(&mut s, |_| false), Ok(None), "{name}: {:x?}", s.r);
        let start = std::time::Instant::now();
        for _ in 0..quanta {
            assert_eq!(mapped.run(&mut s, |_| false), Ok(None), "{name}");
        }
        let ns = start.elapsed().as_nanos() as f64 / (quanta * 16384) as f64;
        eprintln!("{name:12} {ns:6.2} ns/instruction ({} words)", words.len());
    }
}
