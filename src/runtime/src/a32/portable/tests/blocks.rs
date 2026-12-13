use super::*;

#[test]
fn threads_share_decodes_across_directories_but_not_registers_or_data() {
    let cache = Cache::default();
    let start = 0x3f_fff8;
    let code = [
        0xe280_0001, // add r0,r0,#1
        0xe581_0000, // str r0,[r1]
        0xe251_2000, // subs r2,r1,#0
        0x0f00_0001, // svceq (skipped)
        0xef00_0007,
    ];
    let run = |id: u32, warm: bool| {
        let mut s = entry();
        s.r[0] = id;
        s.r[1] = DATA;
        s.r[15] = start;
        let mut bytes = [0; 4];
        let mut mem = Window::new(DATA, &mut bytes).unwrap();
        assert_eq!(
            cache.dispatch(
                &mut s,
                &mut mem,
                |pc| {
                    assert!(!warm);
                    code.get(((pc - start) / 4) as usize).copied()
                },
                |_| false,
            ),
            Ok(Some(7))
        );
        assert_eq!(s.r[15], start + 20);
        assert_eq!(s.r[2], DATA);
        assert_eq!(bytes, (id + 1).to_le_bytes());
    };
    std::thread::scope(|scope| {
        for id in 0..4 {
            scope.spawn(move || run(id, false));
        }
    });
    run(5, true);
}

#[test]
fn extended_pc_write_restarts_chain_and_cold_faults_remain_precise() {
    let cache = Cache::default();
    let mut mem = Window::new(DATA, &mut []).unwrap();
    for target in [PC + 8, PC + 12, PC + 2, PC + 16] {
        let mut s = entry();
        s.r[0] = target;
        let result = cache.dispatch(
            &mut s,
            &mut mem,
            |pc| match pc - PC {
                0 => Some(0xe1a0_f000), // mov pc,r0
                4 => panic!("fetched untaken fallthrough"),
                8 => Some(0xe281_1001),
                12 => Some(u32::MAX),
                _ => None,
            },
            |_| false,
        );
        let error = if target == PC + 8 || target == PC + 12 {
            Error::Unsupported {
                pc: PC + 12,
                word: u32::MAX,
            }
        } else {
            Error::Target(target)
        };
        assert_eq!(result, Err(error));
        let added = u32::from(target == PC + 8);
        assert_eq!(s.r[1], added);
        assert_eq!(s.r[15], target + 4 * added);
    }
}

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
        let cache = Cache::default();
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
        assert_eq!(misses, code.len());
        eprintln!(
            "{name}: {elapsed:?}, {misses} fetches, r4={}, {bytes:?}",
            cpu.r[4]
        );
    }
}
