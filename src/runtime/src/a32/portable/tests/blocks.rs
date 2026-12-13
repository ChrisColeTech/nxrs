use super::*;

#[test]
fn cached_blocks_match_steps() {
    // Vary the working set independently of the instruction mix. Each eight-word
    // block branches to another; odd stride visits every block before repeating.
    let integer = [
        0xe590_1000, // ldr r1,[r0]
        0xe081_1182, // add r1,r1,r2,lsl #3
        0xe281_1001, // add r1,r1,#1
        0xe151_0002, // cmp r1,r2
        0x3021_1002, // eorlo r1,r1,r2
        0xe580_1000, // str r1,[r0]
        0xe084_4001, // add r4,r4,r1
    ];
    let fp = [
        0xed90_0a00, // vldr s0,[r0]
        0xee11_0a02, // vnmls.f32 s0,s2,s4
        0xee30_3a01, // vadd.f32 s6,s0,s2
        0xee23_3a02, // vmul.f32 s6,s6,s4
        0xed80_3a01, // vstr s6,[r0,#4]
        0xe590_1004, // ldr r1,[r0,#4]
        0xe084_4001, // add r4,r4,r1
    ];
    for (name, body, count) in [
        ("small", integer, 16),
        ("spread", integer, 2048),
        ("float", fp, 16),
    ] {
        let mut code = Vec::new();
        for i in 0..count {
            code.extend(body);
            let target = ((i + 37) % count) * 8;
            code.push(0xea00_0000 | (target as u32).wrapping_sub(code.len() as u32 + 2) & 0xffffff);
        }
        let fetch = |pc: u32| code.get(((pc - PC) / 4) as usize).copied();
        let mut cpu = entry();
        cpu.r[0] = DATA;
        cpu.r[2] = 0x1234_5678;
        cpu.q[0][2] = 3f32.to_bits();
        cpu.q[1][0] = 4f32.to_bits();
        let mut bytes = 0x4000_0000u64.to_le_bytes();
        let mut reference = cpu.clone();
        let mut expected = bytes;
        let mut cache = Cache::default();
        let mut misses = 0;
        let slices = if std::env::var_os("NXRS_TEST_A32_TIMING").is_some() {
            1024
        } else {
            3
        };
        let mut elapsed = std::time::Duration::ZERO;
        for i in 0..slices {
            let start = std::time::Instant::now();
            let mut mem = Window::new(DATA, &mut bytes).unwrap();
            let run = cache.dispatch(
                &mut cpu,
                &mut mem,
                |pc| {
                    misses += 1;
                    fetch(pc)
                },
                |_| false,
            );
            elapsed += start.elapsed();
            assert_eq!(run, Ok(None));
            if i < 3 {
                let mut mem = Window::new(DATA, &mut expected).unwrap();
                for _ in 0..16384 {
                    let pc = reference.r[15];
                    let word = fetch(pc).unwrap();
                    if word >> 24 == 0xea {
                        reference.r[15] = (pc + 8).wrapping_add(((word << 8) as i32 >> 6) as u32);
                    } else {
                        scalar::execute(&mut reference, &mut mem, word).unwrap();
                    }
                }
                assert_eq!(cpu, reference);
                assert_eq!(bytes, expected);
            }
        }
        eprintln!("{name}: {elapsed:?}, {misses} fetches, r4={}, {bytes:?}", cpu.r[4]);
    }
}
