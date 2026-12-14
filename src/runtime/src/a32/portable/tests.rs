use super::*;
mod blocks;
mod forms;
mod timing;

const PC: u32 = 0x20_0000;
const DATA: u32 = 0x5000;

fn entry() -> State {
    let mut s = State::default();
    s.r[15] = PC;
    s
}

#[test]
fn cached_scalar_loop_matches_single_steps() {
    // Each slice ends inside the loop. Compare all state and bytes at each yield.
    let words = [
        0xe5901000, // ldr r1,[r0]
        0xe1a02001, // mov r2,r1
        0xe0811182, // add r1,r1,r2,lsl #3
        0xe2811001, // add r1,r1,#1
        0xe1510002, // cmp r1,r2
        0x30211002, // eorlo r1,r1,r2
        0xe5801000, // str r1,[r0]
        0xe5d03002, // ldrb r3,[r0,#2]
        0xe0844003, // add r4,r4,r3
        0xe2444001, // sub r4,r4,#1
        0xe5c04004, // strb r4,[r0,#4]
        0xeafffff3, // b start
    ];
    let mut cpu = entry();
    cpu.r[0] = DATA;
    let mut reference = cpu.clone();
    let mut data = [0; 5];
    let mut expected = data;
    let cache = Cache::default();
    let fetch = |pc: u32| words.get(((pc - PC) / 4) as usize).copied();
    let slices = if std::env::var_os("NXRS_TEST_A32_TIMING").is_some() {
        1024
    } else {
        3
    };
    let mut elapsed = std::time::Duration::ZERO;
    for i in 0..slices {
        let start = std::time::Instant::now();
        let mut mem = Window::new(DATA, &mut data).unwrap();
        assert_eq!(
            cache.dispatch(&mut cpu, &mut mem, fetch, |_| false),
            Ok(None)
        );
        elapsed += start.elapsed();
        if i < 3 {
            let mut mem = Window::new(DATA, &mut expected).unwrap();
            for _ in 0..16384 {
                let word = fetch(reference.r[15]).unwrap();
                if word == 0xeafffff3 {
                    reference.r[15] = PC;
                } else {
                    scalar::execute(&mut reference, &mut mem, word).unwrap();
                }
            }
            assert_eq!(cpu, reference);
            assert_eq!(data, expected);
        }
    }
    eprintln!(
        "{slices} slices: {elapsed:?}, r4={}, data={data:?}",
        cpu.r[4]
    );
}

#[test]
fn cached_forms_match_scalar_flags_aliases_and_faults() {
    for word in [
        0xe30f_1fff, // movw
        0xe34f_1abc, // movt
        0xe1a0_1002, // mov
        0xe1a0_1f81, // lsl #31
        0xe081_1f82, // add with lsl #31
        0xe041_2002, // sub
        0xe021_1002, // eor
        0xe151_0002, // cmp
        0xe5d0_0001, // ldrb into base
        0xe5c0_1001, // strb
        0xe550_1001, // ldrb negative offset
        0xe540_2001, // strb negative offset
    ] {
        assert!(decode::cached_scalar(word).is_some());
        for cond in [0, 1, 14] {
            let word = word & 0x0fff_ffff | cond << 28;
            for a in [DATA, DATA + 1, DATA + 2, u32::MAX] {
                for x in [0, 1, 0x7fff_ffff, 0x8000_0000, u32::MAX] {
                    let mut cpu = entry();
                    cpu.r[..3].copy_from_slice(&[a, x, !x]);
                    cpu.z = x == 0;
                    cpu.c = true;
                    cpu.v = true;
                    let mut reference = cpu.clone();
                    let mut bytes = [0xaa, 0xbb, 0xcc];
                    let mut expected = bytes;
                    let result =
                        execute(&mut cpu, &mut Window::new(DATA, &mut bytes).unwrap(), word);
                    let slow = scalar::execute(
                        &mut reference,
                        &mut Window::new(DATA, &mut expected).unwrap(),
                        word,
                    );
                    assert_eq!(result, slow.map(|_| None), "{word:08x}");
                    assert_eq!((cpu, bytes), (reference, expected), "{word:08x}");
                }
            }
        }
    }
    // Unconditional extension space, PC, flag-setting, register shift and writeback.
    for word in [
        0xf301_1001,
        0xe1a0_f001,
        0xe1a0_100f,
        0xe1b0_1001,
        0xe081_1213,
        0xe5f0_1001,
    ] {
        assert!(decode::cached_scalar(word).is_none());
    }
}

#[test]
fn warm_byte_ops_observe_permission_changes_from_another_thread() {
    // Exercise live portable permissions without installing a process-wide guest mapping.
    struct Heap<'a>(&'a Mapped, Window<'a>);
    impl Memory for Heap<'_> {
        fn read<const N: usize>(&self, a: u32) -> Option<[u8; N]> {
            self.0.allowed(a as u64, N as u64, false).then_some(())?;
            self.1.read(a)
        }
        fn write<const N: usize>(&mut self, a: u32, bytes: [u8; N]) -> Option<()> {
            self.0.allowed(a as u64, N as u64, true).then_some(())?;
            self.1.write(a, bytes)
        }
    }
    let base = crate::a32::regions::HEAP_BASE;
    let pages = Mapped::new(&[]);
    pages.resize(4096);
    let mut bytes = [7, 0];
    let mut heap = Heap(&pages, Window::new(base as u32, &mut bytes).unwrap());
    let cache = Cache::default();
    let mut s = entry();
    s.r[0] = base as u32;
    let code = [0xe5d0_1000, 0xe5c0_1001, 0xef00_0001]; // ldrb; strb; svc
    let fetch = |pc: u32| code.get(((pc - PC) / 4) as usize).copied();
    assert_eq!(
        cache.dispatch(&mut s, &mut heap, fetch, |_| false),
        Ok(Some(1))
    );
    assert_eq!(heap.read(base as u32), Some([7, 7]));
    heap.write(base as u32, [9]).unwrap();
    for (perm, write) in [(1, true), (0, false)] {
        std::thread::scope(|scope| {
            scope.spawn(|| pages.mark(base, 4096, Some(perm), false));
        });
        s.r[15] = PC;
        let result = cache.dispatch(&mut s, &mut heap, |_| panic!("cache miss"), |_| false);
        let address = base as u32 + u32::from(write);
        assert_eq!(result, Err(Error::Memory { address, write }));
        assert_eq!(s.r[15], PC + 4 * u32::from(write));
    }
    assert_eq!(bytes, [9, 7]);
}

#[test]
fn cached_dispatch_respects_host_takeovers_and_service_boundaries() {
    let mut s = entry();
    let mut mem = Window::new(DATA, &mut []).unwrap();
    let cache = Cache::default();
    let callback = PC + 16;
    let mut fetched = vec![];
    let mut fetch = |pc| {
        fetched.push(pc);
        match pc - PC {
            0 => Some(0xeb000002),  // BL callback
            4 => Some(0xef000029),  // SVC GetInfo
            8 => Some(0xe12fff13),  // BX r3
            16 => Some(0xe12fff1e), // BX lr in the original definition
            _ => None,
        }
    };
    let host = |pc| pc == callback;
    for _ in 0..2 {
        s.r[15] = PC;
        assert_eq!(cache.dispatch(&mut s, &mut mem, &mut fetch, host), Ok(None));
        assert_eq!((s.r[15], s.r[14]), (callback, PC + 4));
        assert_eq!(
            cache.dispatch(&mut s, &mut mem, &mut fetch, host),
            Ok(Some(0x29))
        );
        assert_eq!(s.r[15], PC + 8);
    }
    s.r[3] = PC + 1;
    assert_eq!(
        cache.dispatch(&mut s, &mut mem, &mut fetch, host),
        Err(Error::Target(PC + 1))
    );
    assert_eq!(fetched, [PC, callback, PC + 4, callback, PC + 8, PC + 1]);
}

#[test]
fn negative_accumulate_and_interleaved_lane_load() {
    let mut s = entry();
    let mut data = [1, 0, 2, 0, 3, 0, 4, 0];
    let mut mem = Window::new(DATA, &mut data).unwrap();
    for (word, expected) in [(0xee110a02, 10.0f32), (0xee110a42, -14.0)] {
        s.q[0] = [2f32.to_bits(), 0, 3f32.to_bits(), 0];
        s.q[1][0] = 4f32.to_bits();
        execute(&mut s, &mut mem, word).unwrap();
        assert_eq!(s.q[0][0], expected.to_bits());
    }
    s.r[14] = DATA;
    execute(&mut s, &mut mem, 0xf4ae870f).unwrap();
    assert_eq!(s.q[4], [1, 0, 2, 0]);
    assert_eq!(s.q[5], [3, 0, 4, 0]);
    assert_eq!(s.r[14], DATA);
}

#[test]
fn signed_mix_and_sticky_saturation() {
    let mut s = entry();
    let mut mem = Window::new(DATA, &mut []).unwrap();
    s.q[8] = [(-7i32) as u32, 3, 2, (-9i32) as u32];
    execute(&mut s, &mut mem, 0xf2e04ca1).unwrap(); // vmull.s32 q10,d16,d17
    assert_eq!(
        s.q[10],
        [(-14i32) as u32, u32::MAX, (-27i32) as u32, u32::MAX]
    );
    s.q[8] = [1, 2, i32::MAX as u32, 3];
    execute(&mut s, &mut mem, 0xf26220b0).unwrap(); // vqadd.s32 d18,d18,d16
    assert_eq!(s.q[9][..2], [1, 2]);
    s.q[0][2..].copy_from_slice(&[(-3i32) as u32, 5]);
    s.q[8] = [2, 0, 10, 0];
    execute(&mut s, &mut mem, 0xf2e202c1).unwrap(); // vmlal.s32 q8,d18,d1[0]
    assert_eq!(s.q[8], [u32::MAX, u32::MAX, 4, 0]);
    execute(&mut s, &mut mem, 0xf2e202e1).unwrap(); // d1[1]
    assert_eq!(s.q[8], [4, 0, 14, 0]);
    s.r[5] = 0x12345678;
    execute(&mut s, &mut mem, 0xe6af5015).unwrap();
    assert_eq!(s.r[5], 32767);
    assert!(s.saturated);
}

#[test]
fn halfword_multiply_accumulate_sets_q_on_overflow_only() {
    const SMLABB: u32 = 0xe101_4c81; // smlabb r1,r1,r12,r4
    let mut mem = Window::new(DATA, &mut []).unwrap();
    for (factor, accumulate, sum, q) in [
        (1i32, i32::MAX - 1, i32::MAX, false),
        (1, i32::MAX, i32::MIN, true),
        (-1, i32::MIN + 1, i32::MIN, false),
        (-1, i32::MIN, i32::MAX, true),
    ] {
        let mut s = entry();
        (s.r[1], s.r[12], s.r[4]) = (factor as u32, 1, accumulate as u32);
        let mut reference = s.clone();
        execute(&mut s, &mut mem, SMLABB).unwrap();
        scalar::execute(&mut reference, &mut mem, SMLABB).unwrap();
        for s in [&s, &reference] {
            assert_eq!((s.r[1], s.saturated), (sum as u32, q), "{accumulate:#x}");
        }
        // Q is sticky.
        (s.r[1], s.r[4], s.saturated) = (0, 0, true);
        execute(&mut s, &mut mem, SMLABB).unwrap();
        assert!(s.saturated);
    }
}

#[test]
fn lazy_call_stack_literals_and_fault() {
    let mut s = entry();
    let mut bytes = [0u8; 32];
    bytes[24..28].copy_from_slice(&0x12345678u32.to_le_bytes());
    let mut mem = Window::new(PC, &mut bytes).unwrap();
    s.r[13] = PC + 16;
    s.r[14] = 0x7e000000;
    s.r[4] = 0xabcd;
    for w in [
        0xe92d4010, // push {r4,lr}
        0xe59f400c, // ldr r4,[pc,#12]
        0xe1a00104, // mov r0,r4,lsl #2
        0xe8bd8010, // pop {r4,pc}
    ] {
        assert_eq!(execute(&mut s, &mut mem, w), Ok(None));
    }
    assert_eq!(s.r[0], 0x48d159e0);
    assert_eq!((s.r[4], s.r[13], s.r[15]), (0xabcd, PC + 16, 0x7e000000));
    let bad = 0xe7f000f0;
    assert_eq!(
        execute(&mut s, &mut mem, bad),
        Err(Error::Unsupported {
            pc: 0x7e000000,
            word: bad
        })
    );
    assert_eq!(s.r[15], 0x7e000000);
}

#[test]
fn media_and_vector_boot_words() {
    let mut s = entry();
    let mut bytes = [0u8; 16];
    let mut mem = Window::new(DATA, &mut bytes).unwrap();
    s.r[6] = 7;
    execute(&mut s, &mut mem, 0xe7c1601f).unwrap();
    assert_eq!(s.r[6], 4);
    s.r[4] = 0xfffe;
    s.r[9] = 10;
    execute(&mut s, &mut mem, 0xe1039684).unwrap();
    assert_eq!(s.r[3], 2);
    s.q[8] = [1; 4];
    execute(&mut s, &mut mem, 0xf2c00050).unwrap();
    assert_eq!(s.q[8], [0; 4]);
    s.q[0] = [0, 0, 2.0f32.to_bits(), (-2.0f32).to_bits()];
    s.q[1] = [1.0f32.to_bits(), 0, 0, 0];
    execute(&mut s, &mut mem, 0xf2224f01).unwrap();
    assert_eq!(s.q[2][..2], [1.0f32.to_bits(), (-2.0f32).to_bits()]);
    s.q[0][0] = 17;
    s.q[4][2] = 22;
    for (z, want) in [(true, 22), (false, 17)] {
        s.z = z;
        execute(&mut s, &mut mem, 0xfe301a09).unwrap();
        assert_eq!(s.q[0][2], want);
    }
}

#[test]
fn exclusives_fail_on_interference_and_clear_after_store() {
    let mut s = entry();
    let mut bytes = [0u8; 4];
    let mut mem = Window::new(DATA, &mut bytes).unwrap();
    s.r[0] = DATA;
    s.r[3] = 123;
    execute(&mut s, &mut mem, 0xe1901f9f).unwrap();
    mem.write(DATA, 9u32.to_le_bytes()).unwrap();
    execute(&mut s, &mut mem, 0xe1802f93).unwrap();
    assert_eq!(s.r[2], 1);
    execute(&mut s, &mut mem, 0xe1901f9f).unwrap();
    assert_eq!(s.r[1], 9);
    execute(&mut s, &mut mem, 0xe1802f93).unwrap();
    assert_eq!(s.r[2], 0);
    assert_eq!(mem.read(DATA), Some(123u32.to_le_bytes()));
    assert!(s.exclusive.is_none());
}

#[test]
fn switch32_thread_and_counter_service() {
    use crate::{a32::svc, rt};
    // translator3ds/tests/switch32.rs 0x9c prefix, then GetSystemTick and store r1:r0.
    let words = [
        0xee1d_0f70,
        0xee0d_1f50,
        0xee1d_2f50,
        0xee1e_3f10,
        0xec55_4f0e,
        0xec57_6f1e,
        0xef00_001e,
        0xe508_0008,
        0xe508_1004,
        0xe518_9008,
        0xef00_000a,
    ];
    let p = Program::decode(PC, &words).unwrap();
    let mut s = entry();
    s.tls = 0x0abc_0000;
    s.r[1] = 0x1234_5678;
    s.r[8] = DATA + 8;
    let mut bytes = [0; 8];
    let mut mem = Window::new(DATA, &mut bytes).unwrap();
    let start = rt::rt_ticks();
    let (Stop::Svc(number), 7) = p.run(&mut s, &mut mem, 100).unwrap() else {
        panic!("missing service");
    };
    assert_eq!(number, 0x1e);
    assert_eq!(s.r[..4], [s.tls, 0x1234_5678, 0x1234_5678, rt::tick_hz()]);
    assert_eq!(s.tpidrurw, s.r[1]);
    let physical = s.r[4] as u64 | (s.r[5] as u64) << 32;
    let virtual_count = s.r[6] as u64 | (s.r[7] as u64) << 32;
    let ticks = rt::rt_ticks();
    assert!(start <= physical && physical <= virtual_count && virtual_count <= ticks);
    svc::dispatch(number, &mut s.r, &mut |x| x[0] = ticks).unwrap();
    assert_eq!(p.run(&mut s, &mut mem, 4), Ok((Stop::Svc(10), 4)));
    assert_eq!(s.r[9], ticks as u32);
    assert_eq!(bytes, ticks.to_le_bytes());
}

#[test]
fn transform_matches_native_at_service_boundaries() {
    // VLD1/VST1 from translator3ds/tests/neon.rs; VADD aliases its first input.
    let code = [
        0xe590_3000, // ldr r3,[r0]
        0xe084_4003, // add r4,r4,r3
        0xf420_0a8f, // vld1.32 {d0,d1},[r0]
        0xf220_0842, // vadd.i32 q0,q0,q1
        0xf400_0a8d, // vst1.32 {d0,d1},[r0]!
        0xe582_4004, // str r4,[r2,#4]
        0xe251_1001, // subs r1,r1,#1
        0x1aff_fff7, // bne start
        0xef00_1234, // fixture service: population count of checksum
        0xe280_0001, // add r0,r0,#1
        0xef00_0007, // ExitProcess
    ];
    let program = Program::decode(PC, &code).unwrap();
    for count in [1usize, 2, 7, 33] {
        let mut bytes: Vec<u8> = (0..count * 16 + 9).map(|i| (i * 173 + 67) as u8).collect();
        let mut s = entry();
        s.r[0] = DATA + 1;
        s.r[1] = count as u32;
        s.r[2] = DATA + 1 + count as u32 * 16;
        s.q[1] = [u32::MAX, 0x8000_0000, 37, 0xeeee_eeee];
        let mut expected = s.clone();
        let mut output = bytes.clone();
        let mut sum = 0u64;
        for vector in output[1..1 + count * 16].chunks_exact_mut(16) {
            for (i, lane) in vector.chunks_exact_mut(4).enumerate() {
                let value = u32::from_le_bytes(lane.try_into().unwrap());
                if i == 0 {
                    sum += value as u64;
                    expected.r[3] = value;
                }
                let result = (value as u64 + expected.q[1][i] as u64) as u32;
                lane.copy_from_slice(&result.to_le_bytes());
                expected.q[0][i] = result;
            }
        }
        output[5 + count * 16..].copy_from_slice(&(sum as u32).to_le_bytes());
        expected.r[0] = s.r[2];
        expected.r[1] = 0;
        expected.r[4] = sum as u32;
        expected.r[15] = PC + 36;
        expected.z = true;
        expected.c = true;
        let run = program.run(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), 1000);
        assert_eq!(run, Ok((Stop::Svc(0x1234), count as u64 * 8 + 1)));
        assert_eq!(bytes, output);
        assert_eq!(s, expected);
        s.r[0] = s.r[4].count_ones();
        expected.r[0] = (sum as u32).count_ones() + 1;
        expected.r[15] += 8;
        let run = program.run(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), 2);
        assert_eq!(run, Ok((Stop::Svc(7), 2)));
        assert_eq!(s, expected);
        assert_eq!(bytes, output);
    }
}

#[test]
fn predicates_match_signed_and_unsigned_comparisons() {
    let mut code = vec![0xe350_0001]; // cmp r0,#1
    for cond in 0..15 {
        code.push(cond << 28 | 0x0281_1001); // add{cond} r1,r1,#1
    }
    let program = Program::decode(PC, &code).unwrap();
    for a in [0u32, 1, 2, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff] {
        let b = a as i32;
        let diff = b as i64 - 1;
        let overflow = diff < i32::MIN as i64;
        let negative = (diff as i32) < 0;
        let cases = [
            a == 1,
            a != 1,
            a >= 1,
            a < 1,
            negative,
            !negative,
            overflow,
            !overflow,
            a > 1,
            a <= 1,
            b >= 1,
            b < 1,
            b > 1,
            b <= 1,
            true,
        ];
        let mut s = entry();
        s.r[0] = a;
        let mut mem = Window::new(0, &mut []).unwrap();
        assert_eq!(program.run(&mut s, &mut mem, 0), Ok((Stop::Budget, 0)));
        assert_eq!(s.r[15], PC);
        program.run(&mut s, &mut mem, 1).unwrap();
        for (i, yes) in cases.into_iter().enumerate() {
            s.r[1] = 0;
            assert_eq!(program.run(&mut s, &mut mem, 1), Ok((Stop::Budget, 1)));
            assert_eq!(s.r[1], yes as u32, "{a:#x} cond {i}");
        }
    }
}

#[test]
fn link_return_backedge_and_budget() {
    let p = Program::decode(
        PC,
        &[
            0xeb00_0000, // bl PC+8
            0xeaff_fffe, // b .
            0xe3a0_0102, // mov r0,#0x80000000
            0xe240_0001, // sub r0,r0,#1
            0xe12f_ff1e, // bx lr
        ],
    )
    .unwrap();
    let mut s = entry();
    let mut mem = Window::new(0, &mut []).unwrap();
    assert_eq!(p.run(&mut s, &mut mem, 91), Ok((Stop::Budget, 91)));
    assert_eq!((s.r[0], s.r[14], s.r[15]), (0x7fff_ffff, PC + 4, PC + 4));
}

#[test]
fn invalid_code_and_targets() {
    for (base, words) in [(PC + 1, &[0u32][..]), (PC, &[]), (u32::MAX - 3, &[0, 0])] {
        assert!(matches!(
            Program::decode(base, words),
            Err(Error::CodeRange)
        ));
    }
    for word in [
        0xf222_0845,
        0xf42f_0a8f,
        0xe590_f000,
        0xe080_0011,
        0xfa00_0000,
        0xffff_ffff,
        0xec51_0f2e,
        0xee01_0f10,
        0xec50_0f0e,
    ] {
        assert_eq!(
            Program::decode(PC, &[word]).err(),
            Some(Error::Unsupported { pc: PC, word })
        );
    }
    assert_eq!(
        Program::decode(PC, &[0x0a00_0000]).err(),
        Some(Error::Target(PC + 8))
    );
    let p = Program::decode(PC, &[0xe12f_ff3e]).unwrap(); // blx lr
    let mut mem = Window::new(0, &mut []).unwrap();
    for address in [PC - 4, PC + 1, PC + 2, PC + 4, u32::MAX] {
        let mut s = entry();
        s.r[14] = address;
        let before = s.clone();
        assert_eq!(p.run(&mut s, &mut mem, 1), Err(Error::Target(address)));
        assert_eq!(s, before);
        s.r[15] = address;
        assert_eq!(p.run(&mut s, &mut mem, 1), Err(Error::Target(address)));
    }
}

#[test]
fn memory_errors_are_precise() {
    assert!(matches!(
        Window::new(u32::MAX, &mut [0; 2]),
        Err(Error::DataRange)
    ));
    for (word, write) in [
        (0xe590_1000, false),
        (0xe580_1000, true),
        (0xf420_0a8d, false),
        (0xf400_0a8d, true),
    ] {
        let p = Program::decode(PC, &[word]).unwrap();
        for address in [DATA - 1, DATA + 13, u32::MAX - 1] {
            let mut bytes = [123; 16];
            let mut s = entry();
            s.r[0] = address;
            let before = s.clone();
            let run = p.run(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), 1);
            assert_eq!(run, Err(Error::Memory { address, write }));
            assert_eq!(s, before);
            assert_eq!(bytes, [123; 16]);
        }
    }
}
