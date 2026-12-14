//! Every cached form against `scalar`, over generated encodings and operands:
//! the result, the whole register file and every memory byte.
use super::*;

/// Memory that declines the bulk word copies, so the reference takes its
/// word-by-word path.
struct Plain<'a>(Window<'a>);

impl Memory for Plain<'_> {
    fn read<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        self.0.read(address)
    }
    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> Option<()> {
        self.0.write(address, bytes)
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    /// Mostly addresses in and around the window, small offsets and the
    /// values where carries, shifts and saturation change.
    fn operand(&mut self) -> u32 {
        const EDGES: [u32; 10] = [
            0, 1, 31, 32, 255, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0xffff_8000, 0x0000_7fff,
        ];
        match self.next() % 8 {
            0 => self.next(),
            1 => EDGES[self.next() as usize % EDGES.len()],
            2 => self.next() % 64,
            3 => DATA.wrapping_add(self.next() % (SIZE as u32 + 32)).wrapping_sub(16),
            _ => DATA + 64 + (self.next() % 128 & !3),
        }
    }

    fn state(&mut self) -> State {
        let mut s = entry();
        for r in &mut s.r[..15] {
            *r = self.operand();
        }
        for lane in s.q.as_flattened_mut() {
            *lane = match self.next() % 4 {
                0 => self.operand(),
                1 => (self.next() % 5).wrapping_sub(2),
                _ => self.next(),
            };
        }
        let flags = self.next();
        [s.n, s.z, s.c, s.v] = [0, 1, 2, 3].map(|bit| flags >> bit & 1 != 0);
        s.saturated = flags & 16 != 0;
        s.fpscr = self.next() & 0xf7c0_009f;
        s
    }
}

const SIZE: usize = 320;

/// Fixed bits and the bits to randomise, one row per instruction class.
const CLASSES: [(u32, u32); 12] = [
    (0x0200_0000, 0x01ff_ffff), // data processing, immediate
    (0x0000_0000, 0x01ff_ffff), // data processing, register and halfword
    (0x0400_0000, 0x03ff_ffff), // single transfer and media
    (0x0800_0000, 0x01ff_ffff), // block transfer
    (0x0c00_0a00, 0x03ff_f1ff), // VFP
    (0x0600_0010, 0x01ff_ffef), // media
    (0xf200_0000, 0x01ff_ffff), // NEON data processing
    (0xf400_0000, 0x00ff_ffff), // NEON load/store
    (0x0100_0080, 0x0006_ff6f), // SMLAxy
    (0x0000_0090, 0x00ff_ff0f), // multiplies
    (0x0180_0c90, 0x007f_f30f), // exclusive, acquire and release
    (0xfe00_0a00, 0x00ff_f1ef), // VSEL, VMINNM and the other unconditional VFP
];

#[test]
fn cached_forms_match_the_reference_on_generated_words() {
    let kinds = [
        Kind::AluImm,
        Kind::AluReg,
        Kind::AluShifted,
        Kind::Single,
        Kind::Half,
        Kind::Block,
        Kind::Vfp,
        Kind::Saturate,
        Kind::BitField,
        Kind::Extend,
        Kind::MlaHalf,
        Kind::Neon,
        Kind::VecMem,
        Kind::VecAdd,
        Kind::VecLong,
        Kind::VecNarrow,
        Kind::Multiply,
        Kind::Synchronise,
    ];
    // Per kind: runs that completed, runs that faulted or were refused.
    let mut seen = [[0u32; 2]; 18];
    let mut random = Random(0x5392_841a_c0de_f00d);
    for i in 0..1_500_000u32 {
        let (fixed, varying) = CLASSES[i as usize % CLASSES.len()];
        let mut word = fixed | random.next() & varying;
        // NEON's specialised forms are narrow corners of its space.
        if fixed == 0xf200_0000 && i % 2 == 0 {
            let opcode = [0, 2, 8, 9, 10, 12][random.next() as usize % 6];
            word = word & !0x0f00 | opcode << 8;
        }
        if fixed == 0xf400_0000 && i % 2 == 0 {
            let opcode = [2, 6, 7, 10][random.next() as usize % 4];
            word = word & !0x90_0f00 | opcode << 8;
        }
        if fixed >> 28 != 15 {
            let cond = random.next() % 24;
            word |= cond.min(14) << 28;
        }
        let op = lower(PC, word);
        let Some(kind) = kinds.iter().position(|&k| k == op.kind) else {
            continue;
        };
        let mut s = random.state();
        let mut reference = s.clone();
        let mut bytes = [0u8; SIZE];
        for b in &mut bytes {
            *b = random.next() as u8;
        }
        let mut expected = bytes;
        let run = execute(&mut s, &mut Window::new(DATA, &mut bytes).unwrap(), word);
        let mut plain = Plain(Window::new(DATA, &mut expected).unwrap());
        let slow = scalar::execute(&mut reference, &mut plain, word);
        // A word `scalar` leaves to the compact branch decoder never gets here.
        assert_eq!(run, slow.map(|()| None), "{word:08x}: {reference:x?}");
        assert_eq!(s, reference, "{word:08x}");
        assert_eq!(bytes, expected, "{word:08x}");
        seen[kind][usize::from(run.is_err())] += 1;
    }
    for (kind, counts) in seen.iter().enumerate() {
        assert!(counts[0] >= 500, "kind {kind} completed only {counts:?}");
    }
    // Single, Half, Block, Vfp, VecMem must also have met faults.
    for kind in [3, 4, 5, 6, 12, 17] {
        assert!(seen[kind][1] >= 200, "kind {kind} faulted only {:?}", seen[kind]);
    }
}

/// Straight runs of generated words through the shared cache, filled and then
/// reused, against the reference stepping the same words: the stop, registers,
/// flags and memory, with the faulting word left in r15.
#[test]
fn shared_cache_runs_match_the_reference_cold_and_warm() {
    const LENGTH: usize = 8;
    const SVC: u32 = 0xef00_002a;
    let mut random = Random(0x1d87_2b41_6c5f_93a7);
    let (mut completed, mut faulted) = (0, 0);
    for program in 0..6000 {
        let mut words = vec![];
        while words.len() < LENGTH {
            let (fixed, varying) = CLASSES[random.next() as usize % CLASSES.len()];
            let mut word = fixed | random.next() & varying;
            if fixed >> 28 != 15 {
                word |= (random.next() % 20).min(14) << 28;
            }
            // Only words `scalar` executes and that fall through, and mostly
            // ones that can run: the reference tries each on a scratch state.
            let op = lower(PC, word);
            let loads_pc = op.kind == Kind::Block && word & 0x10_8000 == 0x10_8000
                || op.kind == Kind::Single && word & 0x10_f000 == 0x10_f000;
            let cached = !matches!(op.kind, Kind::Branch | Kind::Bx | Kind::LoadPcPre | Kind::Svc);
            let mut scratch = entry();
            scratch.r[..15].fill(DATA + 64);
            let mut bytes = [0u8; SIZE];
            let mut mem = Plain(Window::new(DATA, &mut bytes).unwrap());
            let always = if word >> 28 == 15 { word } else { word & 0x0fff_ffff | 0xe000_0000 };
            let trial = scalar::execute(&mut scratch, &mut mem, always);
            let runs = !matches!(trial, Err(Error::Unsupported { .. }));
            if cached && !loads_pc && runs && (trial.is_err() || scratch.r[15] == PC + 4) {
                words.push(word);
            }
        }
        words.push(SVC);
        let entry_state = random.state();
        let mut bytes = [0u8; SIZE];
        for b in &mut bytes {
            *b = random.next() as u8;
        }
        let mut reference = entry_state.clone();
        let mut expected_bytes = bytes;
        let mut plain = Plain(Window::new(DATA, &mut expected_bytes).unwrap());
        let mut expected = Ok(Some(0x2a));
        for &word in &words[..LENGTH] {
            if let Err(e) = scalar::execute(&mut reference, &mut plain, word) {
                expected = Err(e);
                break;
            }
        }
        if expected.is_ok() {
            reference.r[15] = PC + 4 * (LENGTH as u32 + 1);
            completed += 1;
        } else {
            faulted += 1;
        }
        let cache = Cache::default();
        let fetch = |pc: u32| words.get((pc.wrapping_sub(PC) / 4) as usize).copied();
        for pass in ["cold", "warm"] {
            let mut s = entry_state.clone();
            let mut actual_bytes = bytes;
            let mut mem = Window::new(DATA, &mut actual_bytes).unwrap();
            let result = cache.dispatch(&mut s, &mut mem, fetch, |_| false);
            assert_eq!(result, expected, "{pass} {program}: {words:08x?}");
            assert_eq!(s, reference, "{pass} {program}: {words:08x?}");
            assert_eq!(actual_bytes, expected_bytes, "{pass} {program}: {words:08x?}");
        }
    }
    assert!(completed >= 500 && faulted >= 500, "{completed} completed, {faulted} faulted");
}

/// The words the NSMBU course sample named, which must not fall back to the
/// reference's decode chain.
#[test]
fn sampled_course_words_have_cached_forms() {
    for (word, kind) in [
        (0xf2e0_4ca1, Kind::VecLong),
        (0xf2e2_0974, Kind::VecNarrow),
        (0xf2f1_2974, Kind::VecNarrow),
        (0xf262_20b0, Kind::VecAdd),
        (0xf261_18a0, Kind::VecAdd),
        (0xf263_20b2, Kind::VecAdd),
        (0xf462_278f, Kind::VecMem),
        (0xf440_278d, Kind::VecMem),
        (0xe92d_4c70, Kind::Block),
        (0xe8bd_8ff0, Kind::Block),
        (0x08bd_8830, Kind::Block),
        (0xe881_000c, Kind::Block),
        (0xe79f_0000, Kind::Single),
        (0xe7d7_5002, Kind::Single),
        (0xe4c0_c001, Kind::Single),
        (0xe1c7_50b0, Kind::Half),
        (0xe1d3_70f0, Kind::Half),
        (0xeef1_fa10, Kind::FlagsFromFpscr),
        (0xe097_0000, Kind::AluReg),
        (0xe2a1_1000, Kind::AluImm),
        (0xe009_2730, Kind::AluShifted),
        (0xe110_0411, Kind::AluShifted),
        (0xe7e0_21d1, Kind::BitField),
        (0xe6af_5015, Kind::Saturate),
        (0xe6ef_4073, Kind::Extend),
        (0xe101_4c81, Kind::MlaHalf),
        (0xe0e1_0297, Kind::Multiply),
        (0xe0c3_1193, Kind::Multiply),
        (0xe180_2e93, Kind::Synchronise),
        (0xe190_2e9f, Kind::Synchronise),
        (0xfe80_1a49, Kind::Vfp),
    ] {
        assert!(lower(PC, word).kind == kind, "{word:08x}");
    }
}
