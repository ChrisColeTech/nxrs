use super::*;

#[test]
fn cached_integer_dsp_forms_match_scalar_and_preserve_faults() {
    let mut words = vec![
        0xe1a0_6740, 0xe1a0_3742, 0xe7df_171f, 0xe7df_271f, 0xe080_0721,
        0xe161_0182, 0xe002_0692, 0xe020_2093, 0xe799_2105,
        0xe797_3102, 0xe790_0000, 0xe020_0090, 0xe160_00e0,
        0xe28f_c604, 0xe1e0_1001, 0xe5bc_fbc8, 0xe5b9_f000,
        0xe787_0102, 0xe789_9105, 0xe789_9f89,
    ];
    for lo in 0..32 {
        words.push(0xe1a0_0040 | lo << 7);
        words.push(0xe080_0020 | lo << 7);
        for hi in lo..32 {
            words.push(0xe7c0_001f | hi << 16 | lo << 7);
        }
    }
    for word in words {
        assert!(lower(PC, word).kind != Kind::Extended, "{word:08x}");
        for x in [0, 1, 0x8000_ffff, 0x7fff_8000, u32::MAX, DATA, DATA + 1] {
            for cond in [0, 1, 14] {
                let word = word & 0x0fff_ffff | cond << 28;
                let mut s = entry();
                s.r[..15].fill(x);
                s.r[1] = x.rotate_left(13);
                s.r[2] = x.wrapping_mul(91);
                s.r[5] = x & 3;
                s.r[9] = DATA;
                s.c = true;
                s.v = true;
                let mut reference = s.clone();
                let mut bytes = *b"12345678";
                let mut expected = bytes;
                let run = execute(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), word);
                let slow = scalar::execute(&mut reference, &mut Window::new(DATA, &mut expected).unwrap(), word);
                assert_eq!(run, slow.map(|_| None), "{word:08x}");
                assert_eq!((s, bytes), (reference, expected), "{word:08x}");
            }
        }
    }
    for word in [0xe7c0_009f, 0xe7df_1710, 0xe1b0_0040, 0xe010_0090,
                 0xe020_0f90, 0xe16f_0182, 0xe7b9_2105, 0xe799_f105, 0xf799_2105,
                 0xe5bf_f000, 0xe1f0_1001, 0xe1e0_100f, 0xe787_f102, 0xe787_010f] {
        assert!(decode::cached_scalar(word).is_none(), "{word:08x}");
    }
}

#[test]
fn warm_indirect_slot_reloads_and_writes_ordered_samples() {
    let cache = Cache::default();
    let mut bytes = [0; 4 + 240 * 4];
    let mut expected = bytes;
    let mut s = entry();
    s.r[0] = DATA + 4;
    s.r[14] = PC + 64;
    s.c = true;
    s.saturated = true;
    let mut raw = s.clone();
    let fetch = |pc| match pc - PC {
        0 => Some(0xe5bc_f004),  // ldr pc,[ip,#4]!
        8 => Some(0xe1e0_1001),  // mvn r1,r1
        12 => Some(0xe780_1102), // str r1,[r0,r2,lsl #2]
        16 => Some(0xe12f_ff1e), // bx lr
        _ => None,
    };
    for i in 0..=242u32 {
        let target = match i {
            241 => PC + 19, // invalid target after successful writeback
            242 => PC + 64, // takeover
            _ => PC + 8 + (i & 1) * 4,
        };
        for state in [&mut s, &mut raw] {
            state.r[1] = i.wrapping_mul(0x91ab_2345);
            state.r[2] = i;
            state.r[12] = DATA - 4;
            state.r[15] = PC;
        }
        bytes[..4].copy_from_slice(&target.to_le_bytes());
        expected[..4].copy_from_slice(&target.to_le_bytes());
        let got = cache.dispatch(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(),
                                 fetch, |pc| pc == PC + 64);
        let mut mem = Window::new(DATA, &mut expected).unwrap();
        let want = loop {
            let pc = raw.r[15];
            if pc == PC + 64 {
                break Ok(None);
            }
            if pc == PC + 16 {
                raw.r[15] = raw.r[14];
                continue;
            }
            let Some(word) = fetch(pc) else { break Err(Error::Target(pc)) };
            if let Err(e) = scalar::execute(&mut raw, &mut mem, word) {
                break Err(e);
            }
        };
        assert_eq!(got, want, "sample {i}");
        assert_eq!((&s, bytes), (&raw, expected), "sample {i}");
    }
    // The warmed load cannot use a previously valid slot after permission loss.
    s.r[15] = PC;
    s.r[12] = DATA - 4;
    assert_eq!(cache.dispatch(&mut s, &mut Window::new(DATA, &mut []).unwrap(), fetch, |_| false),
               Err(Error::Memory { address: DATA, write: false }));
    assert_eq!((s.r[12], s.r[15]), (DATA - 4, PC));
}

#[test]
fn dsp_chains_match_raw_steps_at_page_and_fault_boundaries() {
    let start = PC + 4096 - 16;
    let mut seed = 0x63b4_34a9u32;
    for cond in 0..15 {
        for half in 0..4 {
            let cache = Cache::default();
            let words = [
                0x01a0_3742,             // asr r3,r2,#14
                0x07df_171f,             // bfc r1,#14,#18
                0x0161_0182 | half << 5, // smulxy r1,r2,r1
                0x0002_0692,             // mul r2,r2,r6
                0x0020_0093,             // mla r0,r3,r0,r0
                0x0080_0721,             // add r0,r0,r1,lsr #14
                0x0799_9105,             // ldr r9,[r9,r5,lsl #2]
            ].map(|w| w | cond << 28);
            for flags in 0..16 {
                for index in [0, 1, 2, u32::MAX] {
                    let mut s = entry();
                    for r in &mut s.r[..15] {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        *r = seed;
                    }
                    s.r[5] = index;
                    s.r[9] = DATA;
                    s.r[15] = start;
                    s.n = flags & 8 != 0;
                    s.z = flags & 4 != 0;
                    s.c = flags & 2 != 0;
                    s.v = flags & 1 != 0;
                    s.saturated = true;
                    s.fpscr = 0x8100_001f;
                    s.exclusive = Some((DATA, 4, 0x0403_0201));
                    let mut reference = s.clone();
                    let mut bytes = [1, 2, 3, 4, 5, 6, 7, 8];
                    let mut expected = bytes;
                    let mut raw = Window::new(DATA, &mut expected).unwrap();
                    let result = words.iter().try_for_each(|&word| {
                        scalar::execute(&mut reference, &mut raw, word)
                    });
                    let got = cache.dispatch(
                        &mut s,
                        &mut Window::new(DATA, &mut bytes).unwrap(),
                        |pc| words.get(((pc - start) / 4) as usize).copied(),
                        |pc| pc == start + words.len() as u32 * 4,
                    );
                    assert_eq!(got, result.map(|_| None), "cond {cond}, NZCV {flags}, index {index}");
                    assert_eq!((s, bytes), (reference, expected), "cond {cond}, half {half}, NZCV {flags}");
                }
            }
        }
    }
}

#[test]
fn sequential_pc_reaches_raw_operands_links_and_mid_page_takeovers() {
    let cache = Cache::default();
    let code = [
        0xe281_1001, // add r1,r1,#1
        0xe1a0_000f, // mov r0,pc (raw: observes PC+4+8)
        0xeb00_0001, // bl PC+20
        0xe281_1001, // add r1,r1,#1
        0xef00_0007, // taken over
        0xe281_1001, // add r1,r1,#1
        0xe12f_ff1e, // bx lr
    ];
    let mut mem = Window::new(DATA, &mut []).unwrap();
    for warm in [false, true] {
        let mut s = entry();
        let fetch = |pc: u32| {
            assert!(!warm || pc == PC + 16);
            code.get(((pc - PC) / 4) as usize).copied()
        };
        let special = |pc| pc == PC + 16;
        assert_eq!(cache.dispatch(&mut s, &mut mem, fetch, special), Ok(None));
        assert_eq!(
            (s.r[0], s.r[1], s.r[14], s.r[15]),
            (PC + 12, 3, PC + 12, PC + 16)
        );
        assert_eq!(
            cache.dispatch(&mut s, &mut mem, fetch, special),
            Ok(Some(7))
        );
        assert_eq!(s.r[15], PC + 20);
    }
}

#[test]
fn decoded_vfp_matches_scalar_for_aliases_predicates_and_faults() {
    let mut words = vec![
        0xed90_faff, // vldr s30,[r0,#1020]
        0xed40_fa01, // vstr s31,[r0,#-4]
        0xedd0_fa00, // vldr s31,[r0]
        0xed80_0a00, // vstr s0,[r0]
    ];
    for op in [0, 1, 2, 3, 8, 9, 10] {
        for sign in [0, 64] {
            if op == 8 && sign != 0 {
                continue;
            }
            for fields in [0x0001_0a02, 0x004f_faaf, 0x0040_ea2f, 0x000f_0a81] {
                words.push(0xee00_0000 | op << 20 | fields | sign);
            }
        }
    }
    for word in words {
        assert!(decode::cached_scalar(word).is_some(), "{word:08x}");
        for (base, x) in [
            (DATA, 0x7f80_0000),
            (DATA + 1, 0x7fc0_1234),
            (DATA + 4, 0x7f80_1234),
            (DATA - 1020, 0x8000_0000),
            (u32::MAX, 0x3f80_0001),
        ] {
            for cond in [0, 1, 14] {
                let word = word & 0x0fff_ffff | cond << 28;
                let mut s = entry();
                s.r[0] = base;
                s.q[0] = [x, x, 0xbf7f_ffff, 0];
                s.q[1][0] = 0x3f80_0001;
                s.q[7] = [x, 1, 0x8000_0001, x];
                let mut reference = s.clone();
                let mut bytes = *b"12345678";
                let mut expected = bytes;
                let run = execute(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), word);
                let slow = scalar::execute(
                    &mut reference,
                    &mut Window::new(DATA, &mut expected).unwrap(),
                    word,
                );
                assert_eq!(run, slow.map(|_| None), "{word:08x}");
                assert_eq!((s, bytes), (reference, expected), "{word:08x}");
            }
        }
    }
    // Conditional extension space, zero comparison, reserved divide, double,
    // PC-relative transfer and writeback remain with the existing interpreter.
    for word in [
        0xfe00_0a00,
        0xeeb5_0a40,
        0xee80_0a40,
        0xee00_0b00,
        0xed9f_0a00,
        0xedb0_0a01,
    ] {
        assert!(decode::cached_scalar(word).is_none());
    }
}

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
    let dsp = [
        0xe1a0_1742, // asr r1,r2,#14
        0xe7df_171f, // bfc r1,#14,#18
        0xe163_0182, // smulbb r3,r2,r1
        0xe024_4391, // mla r4,r1,r3,r4
        0xe790_5106, // ldr r5,[r0,r6,lsl #2]
        0xe002_0594, // mul r2,r4,r5
        0xe082_2724, // add r2,r2,r4,lsr #14
    ];
    let indirect = [
        0xe28f_c000, // add ip,pc,#0
        0xe5bc_f018, // ldr pc,[ip,#24]!
        0xffff_ffff, // must skip
        0xe1e0_1001, // mvn r1,r1
        0xe084_4001, // add r4,r4,r1
        0xe780_4106, // str r4,[r0,r6,lsl #2]
        0xe281_1003, // add r1,r1,#3
    ];
    for (name, body, count) in [
        ("small", integer, 16),
        ("spread", integer, 2048),
        ("float", fp, 16),
        ("dsp", dsp, 16),
        ("indirect", indirect, 1),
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
        if matches!(name, "dsp" | "indirect") {
            cpu.r[6] = 1;
        }
        cpu.q[0][2] = 3f32.to_bits();
        cpu.q[1][0] = 4f32.to_bits();
        let mut bytes = 0x4000_0000u64.to_le_bytes();
        if name == "indirect" {
            cpu.r[0] = PC + 32;
            bytes[..4].copy_from_slice(&(PC + 12).to_le_bytes());
        }
        let base = cpu.r[0];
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
            let mut mem = Window::new(base, &mut bytes).unwrap();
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
                let mut mem = Window::new(base, &mut expected).unwrap();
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
        assert_eq!(misses, code.len() - usize::from(name == "indirect"));
        eprintln!(
            "{name}: {elapsed:?}, {misses} fetches, r4={}, {bytes:?}",
            cpu.r[4]
        );
    }
}
