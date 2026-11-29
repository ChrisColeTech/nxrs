//! nx-oracle32 (A32-W2): translator3ds' Switch32 C against dynarmic's A32 JIT, per instruction class.
//!
//!     nx-oracle32 [--cases 2000] [--states 4] [--seed N] [--class a,b] [--out DIR] [--cc CLANG]
//!
//! Per class: random words (or short sequences, an exclusive pair say) of the encodings A32-W2 lowers. Each case is
//! a function at CODE + 16 * i (its words, then bx lr), all lowered by translator3ds under `Target::Switch32` into one
//! DLL with a small Switch32 host, compiled with the pipeline's flags. Every case then runs from `--states` random
//! states on both sides, the generated C and dynarmic stepping the same words (ARMv8, accurate settings, the CP15
//! Horizon gives EL0: src/a32.cpp), and r0-r14, NZCVQ and GE, d0-d31, FPSCR's NZCV, TPIDRURW, the svc taken, whether
//! it was Undefined and the data window are compared; a NaN against a NaN of another payload counts as the same.
//! A case dynarmic refuses (an exception other than Undefined, an access off the data window) is counted, not
//! compared. Output: one line per class and `<out>/mismatches32.tsv`; exit 1 when a class mismatches.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use translator3ds::codegen::{self, Unit};
use translator3ds::discover::{self, Program, Source};
use translator3ds::image::Segment;
use translator3ds::Target;

/// src/a32.cpp's and the harness's `State`
#[repr(C)]
#[derive(Clone, Copy)]
struct State {
    r: [u32; 16],
    ext: [u32; 64],
    cpsr: u32,
    fpscr: u32,
    tpidrurw: u32,
    tpidruro: u32,
    svc: u32,
    svcs: u32,
    undefined: u32,
    other: u32,
}

extern "C" {
    fn a32_new(data: *mut u8, code: *const u8) -> *mut c_void;
    fn a32_run(handle: *mut c_void, st: *mut State, pc: u32, steps: u32) -> i32;
}

const DATA: u32 = 0x1_0000;
const DATA_SIZE: usize = 0x1_0000;
const CODE: u32 = 0x0010_0000;
const CODE_SIZE: usize = 0x4_0000;
const STRIDE: u32 = 16;
const BX_LR: u32 = 0xE12F_FF1E;
const LINK: u32 = 0x0020_0000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % n as u64) as u32
    }
    fn bit(&mut self) -> u32 {
        (self.next() & 1) as u32
    }
    /// a core reg the words name, r0-r12
    fn reg(&mut self) -> u32 {
        self.below(13)
    }
    /// a VFP reg field and its extra bit
    fn vreg(&mut self) -> (u32, u32) {
        (self.below(16), self.bit())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Mem,
    Fp,
    /// FP with a random FPSCR rounding mode
    FpMode,
    /// NEON (A32-W4): d0-d31 a mix of floats (denormals too), ints and random bits; FPSCR's RMode, FZ, DN and QC
    /// random (NEON must ignore all but QC)
    Neon,
    /// NEON loads and stores: r0-r12 inside the data window
    NeonMem,
}

struct Class {
    name: &'static str,
    kind: Kind,
    draw: fn(&mut Rng) -> Vec<u32>,
}

/// the three regs a word names, distinct
fn three(rng: &mut Rng) -> (u32, u32, u32) {
    loop {
        let (a, b, c) = (rng.reg(), rng.reg(), rng.reg());
        if a != b && b != c && a != c {
            return (a, b, c);
        }
    }
}

fn movw(rng: &mut Rng) -> Vec<u32> {
    vec![0xE300_0000 | rng.bit() << 22 | rng.below(16) << 16 | rng.reg() << 12 | rng.below(0x1000)]
}
fn bitfield(rng: &mut Rng) -> Vec<u32> {
    let (rd, rn) = (rng.reg(), if rng.below(4) == 0 { 15 } else { rng.reg() });
    let lsb = rng.below(32);
    if rng.bit() == 0 {
        let msb = lsb + rng.below(32 - lsb);
        vec![0xE7C0_0010 | msb << 16 | rd << 12 | lsb << 7 | rn]
    } else {
        let width = 1 + rng.below(32 - lsb);
        vec![0xE7A0_0050 | rng.bit() << 22 | (width - 1) << 16 | rd << 12 | lsb << 7 | rng.reg()]
    }
}
fn mls(rng: &mut Rng) -> Vec<u32> {
    vec![0xE060_0090 | rng.reg() << 16 | rng.reg() << 12 | rng.reg() << 8 | rng.reg()]
}
fn divide(rng: &mut Rng) -> Vec<u32> {
    vec![0xE710_F010 | rng.bit() << 21 | rng.reg() << 16 | rng.reg() << 8 | rng.reg()]
}
fn crc32(rng: &mut Rng) -> Vec<u32> {
    vec![0xE100_0040 | rng.below(3) << 21 | rng.reg() << 16 | rng.reg() << 12 | rng.bit() << 9 | rng.reg()]
}
fn ordered(rng: &mut Rng) -> Vec<u32> {
    let size = [0, 2, 3][rng.below(3) as usize];
    let (rt, rn) = (rng.reg(), rng.reg());
    if rng.bit() == 0 {
        vec![0xE190_0C9F | size << 21 | rn << 16 | rt << 12]
    } else {
        vec![0xE180_FC90 | size << 21 | rn << 16 | rt]
    }
}
/// clrex, a load exclusive and a store exclusive of one size (plain or acquire/release), mostly at the same addr
fn exclusive(rng: &mut Rng) -> Vec<u32> {
    let size = rng.below(4);
    let kind = if rng.bit() == 0 { 0xF00 } else { 0xE00 };
    let (rt, rn, status) = if size == 1 {
        loop {
            let (rt, rn, status) = (2 * rng.below(6), rng.reg(), rng.reg());
            if ![rt, rt + 1].contains(&rn) && ![rt, rt + 1, rn].contains(&status) {
                break (rt, rn, status);
            }
        }
    } else {
        three(rng)
    };
    let load = 0xE190_009F | kind | size << 21 | rn << 16 | rt << 12;
    let store = |rn: u32| 0xE180_0090 | kind | size << 21 | rn << 16 | status << 12 | rt;
    match rng.below(4) {
        // a store w/o a load before it fails
        0 => vec![0xF57F_F01F, store(rn)],
        // a load, then a store elsewhere (the monitor holds another addr)
        1 if status != rt => {
            let other = (0..13).find(|&r| ![rt, rt + (size == 1) as u32, rn, status].contains(&r)).unwrap();
            vec![0xF57F_F01F, load, store(other)]
        }
        _ => vec![0xF57F_F01F, load, store(rn)],
    }
}
fn system(rng: &mut Rng) -> Vec<u32> {
    let (rt, rt2) = loop {
        let (a, b) = (rng.reg(), rng.reg());
        if a != b {
            break (a, b);
        }
    };
    let word = match rng.below(10) {
        0 => 0xF57F_F050 | [0xF, 0xE, 0xB, 0xA, 0x7, 0x3][rng.below(6) as usize],
        1 => 0xF57F_F04F,
        2 => 0xF57F_F06F,
        3 => [0xEE07_0FBA, 0xEE07_0F9A, 0xEE07_0F95][rng.below(3) as usize] | rt << 12,
        4 => 0xEE1D_0F70 | rt << 12,
        5 => 0xEE1D_0F50 | rt << 12,
        6 => 0xEE0D_0F50 | rt << 12,
        7 => 0xEE1E_0F10 | rt << 12,
        8 => 0xEC50_0F0E | rng.bit() << 4 | rt2 << 16 | rt << 12,
        _ => 0xEF00_0000 | rng.below(0x80),
    };
    vec![word]
}
fn undefined(rng: &mut Rng) -> Vec<u32> {
    let coprocessor = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 14][rng.below(13) as usize];
    // no MRC from an absent coprocessor: dynarmic asserts on it (it raises the exception but still emits the
    // register write from a value it never defined), so only the MCR side is compared
    let word = match rng.below(3) {
        0 => 0xE7F0_00F0 | rng.below(0x1000) << 8 | rng.below(16),
        1 => 0xEE00_0010 | coprocessor << 8 | rng.reg() << 12,
        // SCTLR, not at EL0
        _ => 0xEE01_0F10 | rng.reg() << 12,
    };
    vec![word]
}
fn vmov_immediate(rng: &mut Rng) -> Vec<u32> {
    let (vd, d) = rng.vreg();
    vec![0xEEB0_0A00 | d << 22 | rng.below(16) << 16 | vd << 12 | rng.bit() << 8 | rng.below(16)]
}
fn vcvt_fixed(rng: &mut Rng) -> Vec<u32> {
    let (vd, d) = rng.vreg();
    let sx = rng.bit();
    // imm4:i is 5 bits: 32-bit fixed point takes 1-32 fraction bits (32 - imm), 16-bit 0-16
    let immediate = rng.below(if sx != 0 { 32 } else { 17 });
    let word = 0xEEBA_0A40 | d << 22 | rng.bit() << 18 | rng.bit() << 16 | vd << 12 | rng.bit() << 8 | sx << 7;
    vec![word | (immediate & 1) << 5 | immediate >> 1]
}
fn vcvtr(rng: &mut Rng) -> Vec<u32> {
    let ((vd, d), (vm, m)) = (rng.vreg(), rng.vreg());
    vec![0xEEBC_0A40 | d << 22 | rng.bit() << 16 | vd << 12 | rng.bit() << 8 | m << 5 | vm]
}
fn vrint_zrx(rng: &mut Rng) -> Vec<u32> {
    let ((vd, d), (vm, m)) = (rng.vreg(), rng.vreg());
    let (opc2, top) = [(0b0110, 1), (0b0110, 0), (0b0111, 0)][rng.below(3) as usize];
    vec![0xEEB0_0A40 | d << 22 | opc2 << 16 | vd << 12 | rng.bit() << 8 | top << 7 | m << 5 | vm]
}
fn three_fp(rng: &mut Rng, base: u32) -> u32 {
    let ((vd, d), (vn, n), (vm, m)) = (rng.vreg(), rng.vreg(), rng.vreg());
    base | d << 22 | vn << 16 | vd << 12 | n << 7 | m << 5 | vm
}
fn vsel(rng: &mut Rng) -> Vec<u32> {
    let base = 0xFE00_0A00 | rng.below(4) << 20 | rng.bit() << 8;
    vec![three_fp(rng, base)]
}
fn vmaxnm(rng: &mut Rng) -> Vec<u32> {
    let base = 0xFE80_0A00 | rng.bit() << 8 | rng.bit() << 6;
    vec![three_fp(rng, base)]
}
fn vrint_anpm(rng: &mut Rng) -> Vec<u32> {
    let ((vd, d), (vm, m)) = (rng.vreg(), rng.vreg());
    vec![0xFEB8_0A40 | d << 22 | rng.below(4) << 16 | vd << 12 | rng.bit() << 8 | m << 5 | vm]
}
fn vcvt_anpm(rng: &mut Rng) -> Vec<u32> {
    let ((vd, d), (vm, m)) = (rng.vreg(), rng.vreg());
    vec![0xFEBC_0A40 | d << 22 | rng.below(4) << 16 | vd << 12 | rng.bit() << 8 | rng.bit() << 7 | m << 5 | vm]
}
fn vfma(rng: &mut Rng) -> Vec<u32> {
    let base = if rng.bit() == 0 { 0xEEA0_0A00 } else { 0xEE90_0A00 };
    let base = base | rng.bit() << 8 | rng.bit() << 6;
    vec![three_fp(rng, base)]
}
/// VFPv2's double ops on d0-d31, and the core/scalar moves of the high bank
fn d16(rng: &mut Rng) -> Vec<u32> {
    let ((vd, d), (vm, m)) = (rng.vreg(), rng.vreg());
    let one = |base: u32| base | d << 22 | vd << 12 | m << 5 | vm;
    let (index, load, (rt, rt2, _)) = (rng.bit(), rng.bit(), three(rng));
    let word = match rng.below(12) {
        0 => three_fp(rng, 0xEE30_0B00),
        1 => three_fp(rng, 0xEE30_0B40),
        2 => three_fp(rng, 0xEE20_0B00),
        3 => three_fp(rng, 0xEE80_0B00),
        4 => three_fp(rng, 0xEE00_0B00 | index << 6),
        5 => one([0xEEB0_0B40, 0xEEB0_0BC0, 0xEEB1_0B40, 0xEEB1_0BC0][rng.below(4) as usize]),
        6 => one(0xEEB4_0B40),
        7 => one([0xEEB7_0BC0, 0xEEB7_0AC0, 0xEEBD_0BC0, 0xEEB8_0BC0][rng.below(4) as usize]),
        // vmov r, r, d and back (two distinct core regs)
        8 => 0xEC40_0B10 | load << 20 | rt2 << 16 | rt << 12 | m << 5 | vm,
        // vmov.32 d[x], r and back
        9 => 0xEE00_0B10 | index << 21 | load << 20 | vd << 16 | rt << 12 | d << 7,
        _ => three_fp(rng, 0xEE20_0B40),
    };
    let mut words = vec![word];
    // a vcmp's flags only show once moved to the core flags
    if word & 0xFFBF_0F50 == 0xEEB4_0B40 {
        words.push(0xEEF1_FA10);
    }
    words
}
/// vldr/vstr and vldmia/vstmia of doubles, d0-d31
fn d16_memory(rng: &mut Rng) -> Vec<u32> {
    let (vd, d) = rng.vreg();
    let first = vd | d << 4;
    let (rn, load) = (rng.reg(), rng.bit());
    if rng.bit() == 0 {
        vec![0xED00_0B00 | rng.bit() << 23 | d << 22 | load << 20 | rn << 16 | vd << 12 | rng.below(64)]
    } else {
        let count = 1 + rng.below(8.min(32 - first));
        vec![0xEC80_0B00 | d << 22 | load << 20 | rn << 16 | vd << 12 | 2 * count]
    }
}

/// NEON's D, N and M reg fields (bit 22/15:12, 7/19:16, 5/3:0), even regs for a Q form 7 times in 8 (an odd one is
/// Undefined, which both sides must agree on)
fn neon_regs(rng: &mut Rng, q: u32) -> u32 {
    let mut field = || {
        let r = rng.below(32);
        if q == 1 && rng.below(8) != 0 { r & !1 } else { r }
    };
    let (d, n, m) = (field(), field(), field());
    (d >> 4) << 22 | (d & 15) << 12 | (n >> 4) << 7 | (n & 15) << 16 | (m >> 4) << 5 | (m & 15)
}
/// the NEON encodings the pinned dynarmic doesn't implement (commented out in its asimd.inc, or SHA-1 taken as
/// UNALLOCATED): an unimplemented one falls through to its ARM decoder, which asserts "Terminal has already been set"
/// when single-stepping. These are checked by tests/neon.rs's hand-worked cases instead: VQRSHL, VADDHN/VRADDHN/
/// VSUBHN/VRSUBHN, VQDMLAL/VQDMLSL/VQDMULL (and by scalar), SHA1C/P/M/SU0, SHA1H, SHA1SU1
fn dynarmic_lacks(w: u32) -> bool {
    if w & 0xFE00_0000 != 0xF200_0000 {
        return false;
    }
    let (u, a, opc, c) = ((w >> 24) & 1, (w >> 19) & 0x1F, (w >> 8) & 0xF, (w >> 4) & 0xF);
    let size = (w >> 20) & 3;
    // also VQADD/VQSUB .S64/.U64 (Undefined there, defined in ARMv8) and VMULL.P64 (Undefined there: no PMULL)
    if a & 0x10 == 0 {
        return (opc == 5 && c & 1 == 1) || (opc == 12 && c & 1 == 0 && u == 0) || (matches!(opc, 0 | 2) && c & 1 == 1 && size == 3);
    }
    if c & 1 == 1 {
        return false;
    }
    if a & 0x16 != 0x16 {
        return match c & 0x5 {
            0 => matches!(opc, 4 | 6 | 9 | 11 | 13) || (opc == 14 && size == 2),
            4 => matches!(opc, 3 | 7),
            _ => false,
        };
    }
    let (size, opc1, misc, bit6) = ((w >> 18) & 3, (w >> 16) & 3, (w >> 7) & 0xF, (w >> 6) & 1);
    u == 1 && opc < 8 && ((opc1 == 1 && misc == 5) || (opc1 == 2 && misc == 7 && bit6 == 0 && size == 2))
}

/// three regs of the same length, every opc/size/U/B (the crypto ones too, Q forms: dynarmic's SHA asserts
/// "Terminal has already been set" on a D form, which is Undefined)
fn neon_three_same(rng: &mut Rng) -> Vec<u32> {
    loop {
        let q = rng.bit();
        let word = 0xF200_0000 | rng.bit() << 24 | rng.below(4) << 20 | rng.below(16) << 8 | q << 6 | rng.bit() << 4 | neon_regs(rng, q);
        if !(word & 0xF10 == 0xC00 && q == 0) {
            return vec![word];
        }
    }
}
/// one reg and a modified immediate
fn neon_immediate(rng: &mut Rng) -> Vec<u32> {
    let q = rng.bit();
    let regs = neon_regs(rng, q) & 0x0040_F000;
    vec![0xF280_0010 | rng.bit() << 24 | rng.below(8) << 16 | rng.below(16) << 8 | q << 6 | rng.bit() << 5 | rng.below(16) | regs]
}
/// two regs and a shift amount, every opc and size
fn neon_shift(rng: &mut Rng) -> Vec<u32> {
    let q = rng.bit();
    let long = rng.bit();
    let imm6 = if long == 1 { rng.below(64) } else { 8 + rng.below(56) };
    let regs = neon_regs(rng, q) & 0x0040_F02F;
    vec![0xF280_0010 | rng.bit() << 24 | imm6 << 16 | rng.below(16) << 8 | long << 7 | q << 6 | regs]
}
/// three regs of different lengths
fn neon_three_different(rng: &mut Rng) -> Vec<u32> {
    vec![0xF280_0000 | rng.bit() << 24 | rng.below(3) << 20 | rng.below(16) << 8 | neon_regs(rng, 1)]
}
/// two regs and a scalar
fn neon_scalar(rng: &mut Rng) -> Vec<u32> {
    vec![0xF280_0040 | rng.bit() << 24 | (1 + rng.below(2)) << 20 | rng.below(16) << 8 | neon_regs(rng, 1)]
}
/// the two-reg misc ops (AES, SHA1H, SHA1SU1, SHA256SU0 among them)
fn neon_two_misc(rng: &mut Rng) -> Vec<u32> {
    let q = rng.bit();
    let regs = neon_regs(rng, q) & 0x0040_F02F;
    vec![0xF3B0_0000 | rng.below(4) << 18 | rng.below(4) << 16 | rng.below(16) << 7 | q << 6 | regs]
}
/// VEXT, VTBL/VTBX, VDUP of a scalar
fn neon_permute(rng: &mut Rng) -> Vec<u32> {
    let q = rng.bit();
    let regs = neon_regs(rng, q);
    vec![match rng.below(3) {
        0 => 0xF2B0_0000 | rng.below(16) << 8 | q << 6 | regs,
        1 => 0xF3B0_0800 | rng.below(4) << 8 | rng.bit() << 6 | (regs & !(1 << 6)),
        _ => 0xF3B0_0C00 | rng.below(16) << 16 | q << 6 | (regs & 0x0040_F02F),
    }]
}
/// the crypto extension: AESE/AESD/AESMC/AESIMC, SHA1C/P/M/SU0, SHA256H/H2/SU1, SHA1H, SHA1SU1, SHA256SU0,
/// VMULL.P64, w/ even (Q) regs
fn neon_crypto(rng: &mut Rng) -> Vec<u32> {
    // Vd, Vn and Vm even (bits 12, 16 and 0)
    let regs = neon_regs(rng, 1) & !(1 << 12 | 1 << 16 | 1);
    vec![match rng.below(6) {
        0 => 0xF3B0_0300 | rng.below(4) << 6 | (regs & 0x0040_F02F),
        1 => 0xF200_0C40 | rng.below(4) << 20 | regs,
        2 => 0xF300_0C40 | rng.below(3) << 20 | regs,
        3 => 0xF3B9_02C0 | (regs & 0x0040_F02F),
        4 => 0xF3BA_0380 | rng.bit() << 6 | (regs & 0x0040_F02F),
        _ => 0xF2A0_0E00 | (regs & !(1 << 6)),
    }]
}
/// VLD1-4/VST1-4: multiple, one lane, all lanes; Rm 15 (none), 13 (by the size) or a reg
fn neon_memory(rng: &mut Rng) -> Vec<u32> {
    let (d, rn) = (rng.below(32), rng.reg());
    let rm = match rng.below(3) {
        0 => 15,
        1 => 13,
        _ => rng.reg(),
    };
    let base = (d >> 4) << 22 | rn << 16 | (d & 15) << 12 | rm;
    vec![match rng.below(3) {
        0 => 0xF400_0000 | rng.bit() << 21 | rng.below(16) << 8 | rng.below(4) << 6 | rng.below(4) << 4 | base,
        1 => 0xF480_0000 | rng.bit() << 21 | rng.below(3) << 10 | rng.below(4) << 8 | rng.below(16) << 4 | base,
        _ => 0xF4A0_0C00 | rng.below(4) << 8 | rng.below(4) << 6 | rng.bit() << 5 | rng.bit() << 4 | base,
    }]
}
/// coprocessor 11's lane moves (8/16/32-bit, both ways) and VDUP from a core reg
fn neon_lanes(rng: &mut Rng) -> Vec<u32> {
    let (v, rt) = (rng.below(32), rng.reg());
    let reg = (v & 15) << 16 | (v >> 4) << 7 | rt << 12;
    vec![if rng.below(3) == 0 {
        0xEE80_0B10 | rng.bit() << 22 | rng.bit() << 21 | rng.bit() << 5 | reg
    } else {
        0xEE00_0B10 | rng.bit() << 23 | rng.below(4) << 21 | rng.bit() << 20 | rng.below(4) << 5 | reg
    }]
}

const CLASSES: &[Class] = &[
    Class { name: "movw/movt", kind: Kind::Int, draw: movw },
    Class { name: "bitfield", kind: Kind::Int, draw: bitfield },
    Class { name: "mls", kind: Kind::Int, draw: mls },
    Class { name: "divide", kind: Kind::Int, draw: divide },
    Class { name: "crc32", kind: Kind::Int, draw: crc32 },
    Class { name: "lda/stl", kind: Kind::Mem, draw: ordered },
    Class { name: "exclusive", kind: Kind::Mem, draw: exclusive },
    Class { name: "system", kind: Kind::Int, draw: system },
    Class { name: "undefined", kind: Kind::Int, draw: undefined },
    Class { name: "vmov imm", kind: Kind::Fp, draw: vmov_immediate },
    Class { name: "vcvt fixed", kind: Kind::Fp, draw: vcvt_fixed },
    Class { name: "vcvtr", kind: Kind::FpMode, draw: vcvtr },
    Class { name: "vrint zrx", kind: Kind::FpMode, draw: vrint_zrx },
    Class { name: "vsel", kind: Kind::Fp, draw: vsel },
    Class { name: "vmaxnm", kind: Kind::Fp, draw: vmaxnm },
    Class { name: "vrint anpm", kind: Kind::Fp, draw: vrint_anpm },
    Class { name: "vcvt anpm", kind: Kind::Fp, draw: vcvt_anpm },
    Class { name: "vfma", kind: Kind::Fp, draw: vfma },
    Class { name: "d16-d31", kind: Kind::Fp, draw: d16 },
    Class { name: "d16-d31 memory", kind: Kind::Mem, draw: d16_memory },
    Class { name: "neon 3same", kind: Kind::Neon, draw: neon_three_same },
    Class { name: "neon imm", kind: Kind::Neon, draw: neon_immediate },
    Class { name: "neon shift", kind: Kind::Neon, draw: neon_shift },
    Class { name: "neon 3diff", kind: Kind::Neon, draw: neon_three_different },
    Class { name: "neon scalar", kind: Kind::Neon, draw: neon_scalar },
    Class { name: "neon 2misc", kind: Kind::Neon, draw: neon_two_misc },
    Class { name: "neon permute", kind: Kind::Neon, draw: neon_permute },
    Class { name: "neon crypto", kind: Kind::Neon, draw: neon_crypto },
    Class { name: "neon memory", kind: Kind::NeonMem, draw: neon_memory },
    Class { name: "neon lanes", kind: Kind::Neon, draw: neon_lanes },
];

fn single(rng: &mut Rng) -> u32 {
    let v: f32 = match rng.below(12) {
        0 => 0.0,
        1 => -0.0,
        2 => f32::INFINITY,
        3 => f32::NEG_INFINITY,
        4 => f32::NAN,
        5 => 2.5,
        6 => -2.5,
        7 => 0.5,
        8 => (rng.below(4000) as f32 - 2000.0) / 4.0,
        9 => rng.below(70000) as f32,
        _ => return (rng.next() as u32 & 0x807F_FFFF) | (100 + rng.below(56)) << 23,
    };
    v.to_bits()
}

fn double(rng: &mut Rng) -> u64 {
    let v: f64 = match rng.below(12) {
        0 => 0.0,
        1 => -0.0,
        2 => f64::INFINITY,
        3 => f64::NEG_INFINITY,
        4 => f64::NAN,
        5 => 2.5,
        6 => -3.5,
        7 => 0.5,
        8 => (rng.below(4000) as f64 - 2000.0) / 4.0,
        9 => rng.below(70000) as f64 * 65536.0,
        _ => return (rng.next() & 0x800F_FFFF_FFFF_FFFF) | ((1023 - 40 + rng.below(80)) as u64) << 52,
    };
    v.to_bits()
}

/// a NEON reg word: a float (normal, special, denormal, near the edges), a small or edge int, or random bits
fn neon_word(rng: &mut Rng) -> u32 {
    match rng.below(10) {
        0..=2 => single(rng),
        3 => (rng.next() as u32 & 0x807F_FFFF) | rng.below(2) << 23,
        4 => (rng.next() as u32 & 0x807F_FFFF) | (250 + rng.below(5)) << 23,
        5 => [0, 1, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF][rng.below(11) as usize],
        6 => rng.below(64).wrapping_sub(32),
        7 => [0x8080_8080, 0x7F7F_7F7F, 0x8000_7FFF, 0x0101_0101, 0x0F1F_1F0F][rng.below(5) as usize],
        _ => rng.next() as u32,
    }
}

fn state(kind: Kind, rng: &mut Rng) -> State {
    let mut s = State {
        r: [0; 16],
        ext: [0; 64],
        cpsr: (rng.next() as u32 & 0xF800_0000) | (rng.below(16) << 16) | 0x10,
        fpscr: match kind {
            Kind::FpMode => rng.below(4) << 22,
            Kind::Neon | Kind::NeonMem => rng.below(4) << 22 | rng.bit() << 24 | rng.bit() << 25 | rng.bit() << 27,
            _ => 0,
        },
        tpidrurw: rng.next() as u32,
        tpidruro: rng.next() as u32,
        svc: 0,
        svcs: 0,
        undefined: 0,
        other: 0,
    };
    const EDGES: [u32; 10] = [0, 1, 2, 0xFFFF_FFFF, 0x8000_0000, 0x7FFF_FFFF, 31, 32, 0xFFFF, 0x1_0000];
    for r in &mut s.r[..13] {
        *r = match kind {
            Kind::Mem | Kind::NeonMem => DATA + 0x100 + 8 * rng.below(0x1D00),
            _ if rng.below(3) == 0 => EDGES[rng.below(10) as usize],
            _ => rng.next() as u32,
        };
    }
    s.r[13] = DATA + 0x8000;
    s.r[14] = LINK;
    if matches!(kind, Kind::Neon | Kind::NeonMem) {
        for w in &mut s.ext {
            *w = neon_word(rng);
        }
        return s;
    }
    for pair in s.ext.chunks_mut(2) {
        if rng.bit() == 0 {
            let d = double(rng);
            pair.copy_from_slice(&[d as u32, (d >> 32) as u32]);
        } else {
            pair.copy_from_slice(&[single(rng), single(rng)]);
        }
    }
    s
}

/// the host the generated C runs on: the data window on directly reachable pages, the Switch32 hooks recording
/// into the State, every case's function found in the generated entry table
const HARNESS: &str = r#"#include "switch32.h"

typedef struct State {
    uint32_t r[16], ext[64], cpsr, fpscr, tpidrurw, tpidruro, svc, svcs, undefined, other;
} State;

extern RECOMP_EXPORT const uint32_t recomp_entry_count;
extern RECOMP_EXPORT const Entry recomp_entries[];

static uint8_t *pages[1u << 20];
static State *cur;

static void off_page(void) { cur->other |= 0x300; }
static uint8_t r8(Context *c, uint32_t a) { (void)c; (void)a; off_page(); return 0; }
static uint16_t r16(Context *c, uint32_t a) { (void)c; (void)a; off_page(); return 0; }
static uint32_t r32(Context *c, uint32_t a) { (void)c; (void)a; off_page(); return 0; }
static void w8(Context *c, uint32_t a, uint8_t v) { (void)c; (void)a; (void)v; off_page(); }
static void w16(Context *c, uint32_t a, uint16_t v) { (void)c; (void)a; (void)v; off_page(); }
static void w32(Context *c, uint32_t a, uint32_t v) { (void)c; (void)a; (void)v; off_page(); }
static void interpret(Context *c, uint32_t at, uint32_t op) { (void)c; (void)at; (void)op; cur->other |= 0x200; }
static Code lookup(Context *c, uint32_t a) { (void)c; (void)a; return 0; }
static void svc3ds(Context *c, uint32_t n) { (void)c; (void)n; cur->other |= 0x400; }
static void svc32(Context *c, uint32_t n) { (void)c; cur->svc = n; cur->svcs++; }
static uint64_t counter(Context *c) { (void)c; return 0x1122334455667788ull; }
static void undefined(Context *c, uint32_t at, uint32_t op) { (void)c; (void)at; (void)op; cur->undefined++; }
static const Host host = {r8, r16, r32, w8, w16, w32, interpret, lookup, svc3ds};
static const Switch32Host host32 = {svc32, counter, undefined};

RECOMP_EXPORT int oracle_run(uint32_t entry, State *st, uint8_t *data) {
    Code code = 0;
    for (uint32_t i = 0; i < recomp_entry_count; i++)
        if (recomp_entries[i].address == entry) code = recomp_entries[i].code;
    if (!code) return -1;
    for (int i = 0; i < 16; i++) pages[0x10 + i] = data + i * 4096;
    static Switch32 s;
    static uint32_t vfp[64], fpscr;
    memset(&s, 0, sizeof s);
    memcpy(vfp, st->ext, sizeof vfp);
    fpscr = st->fpscr;
    memcpy(s.ctx.r, st->r, sizeof st->r);
    s.ctx.n = st->cpsr >> 31; s.ctx.z = (st->cpsr >> 30) & 1; s.ctx.c = (st->cpsr >> 29) & 1;
    s.ctx.v = (st->cpsr >> 28) & 1; s.ctx.q = (st->cpsr >> 27) & 1; s.ctx.ge = (st->cpsr >> 16) & 0xF;
    s.ctx.tls = st->tpidruro;
    s.tpidrurw = st->tpidrurw;
    s.ctx.read_pages = pages; s.ctx.write_pages = pages;
    s.ctx.vfp = vfp; s.ctx.fpscr = &fpscr;
    s.ctx.host = &host; s.host = &host32;
    s.ctx.budget = 1 << 30;
    s.ctx.r[15] = entry;
    cur = st;
    code(&s.ctx);
    memcpy(st->r, s.ctx.r, sizeof st->r);
    memcpy(st->ext, vfp, sizeof vfp);
    st->fpscr = fpscr;
    st->cpsr = (st->cpsr & ~0xF80F0000u) | (uint32_t)s.ctx.n << 31 | (uint32_t)s.ctx.z << 30 | (uint32_t)s.ctx.c << 29
        | (uint32_t)s.ctx.v << 28 | (uint32_t)s.ctx.q << 27 | (uint32_t)(s.ctx.ge & 0xF) << 16;
    st->tpidrurw = s.tpidrurw;
    return 0;
}
"#;

struct Opts {
    cases: usize,
    states: usize,
    seed: u64,
    only: Vec<String>,
    out: PathBuf,
    cc: Option<PathBuf>,
}

fn parse() -> Opts {
    let mut o = Opts { cases: 2000, states: 4, seed: 0x5EED_A32, only: vec![], out: "build/oracle32".into(), cc: None };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| panic!("{a} needs a value"));
        match a.as_str() {
            "--cases" => o.cases = value().parse().unwrap(),
            "--states" => o.states = value().parse().unwrap(),
            "--seed" => o.seed = value().parse().unwrap(),
            "--class" => o.only = value().split(',').map(str::to_owned).collect(),
            "--out" => o.out = value().into(),
            "--cc" => o.cc = Some(value().into()),
            other => panic!("unknown argument {other}"),
        }
    }
    o
}

/// llvm-mingw's clang (`NXRS_LLVM_MINGW`, the engine's build\tools\llvm-mingw), else clang on PATH
fn find_cc(o: &Opts) -> PathBuf {
    if let Some(c) = &o.cc {
        return c.clone();
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dirs = std::env::var("NXRS_LLVM_MINGW").map(PathBuf::from).into_iter().chain([root.join("build/tools/llvm-mingw")]);
    for d in dirs {
        let p = d.join("bin/x86_64-w64-mingw32-clang.exe");
        if p.is_file() {
            return p;
        }
    }
    "clang".into()
}

/// the class's cases lowered and compiled into dir\t.dll; the code bytes dynarmic reads
fn build(o: &Opts, dir: &Path, cases: &[Vec<u32>]) -> Result<Vec<u8>, String> {
    let mut words = vec![BX_LR; cases.len() * (STRIDE / 4) as usize];
    for (i, case) in cases.iter().enumerate() {
        words[i * 4..i * 4 + case.len()].copy_from_slice(case);
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let program = Program {
        text: Segment { base: CODE, bytes: bytes.clone() },
        seeds: (0..cases.len() as u32).map(|i| (CODE + i * STRIDE, if i == 0 { Source::Entry } else { Source::Export })).collect(),
        slots: None,
    };
    let analysis = discover::analyze_for(&program, Target::Switch32);
    let units = [Unit { module: None, program: &program, analysis: &analysis }];
    let mut sources = vec!["harness.c".to_owned()];
    for (name, text) in codegen::generate_for(&units, &[], Target::Switch32) {
        if name.ends_with(".c") {
            sources.push(name.clone());
        }
        std::fs::write(dir.join(&name), text).map_err(|e| e.to_string())?;
    }
    std::fs::write(dir.join("harness.c"), HARNESS).map_err(|e| e.to_string())?;
    // the pipeline's flags (translator3ds compile.rs): no fused multiply adds, no errno
    let out = Command::new(find_cc(o))
        .current_dir(dir)
        .args(["-O2", "-ffp-contract=off", "-fno-math-errno", "-w", "-shared", "-o", "t.dll"])
        .args(&sources)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(bytes)
}

/// the fields that differ between the generated C's result and dynarmic's
/// exact: d0-d31 bit for bit (NEON's default NaN makes even NaN results exact; its int ops make any word one)
fn compare(ours: &State, theirs: &State, exact: bool) -> Vec<(String, String, String)> {
    let mut diffs = vec![];
    let mut differ = |field: String, a: String, b: String| diffs.push((field, a, b));
    for i in 0..15 {
        if ours.r[i] != theirs.r[i] {
            differ(format!("r{i}"), format!("{:08x}", ours.r[i]), format!("{:08x}", theirs.r[i]));
        }
    }
    let flags = |s: &State| s.cpsr & 0xF80F_0000;
    if flags(ours) != flags(theirs) {
        differ("nzcvq/ge".into(), format!("{:08x}", flags(ours)), format!("{:08x}", flags(theirs)));
    }
    let nan32 = |w: u32| !exact && w & 0x7F80_0000 == 0x7F80_0000 && w & 0x007F_FFFF != 0;
    let nan64 = |lo: u32, hi: u32| !exact && hi & 0x7FF0_0000 == 0x7FF0_0000 && (hi & 0x000F_FFFF != 0 || lo != 0);
    for d in 0..32 {
        let (a, b) = ((ours.ext[2 * d], ours.ext[2 * d + 1]), (theirs.ext[2 * d], theirs.ext[2 * d + 1]));
        let words_same = |i: usize| ours.ext[i] == theirs.ext[i] || (nan32(ours.ext[i]) && nan32(theirs.ext[i]));
        if a != b && !(nan64(a.0, a.1) && nan64(b.0, b.1)) && !(words_same(2 * d) && words_same(2 * d + 1)) {
            differ(format!("d{d}"), format!("{:08x}{:08x}", a.1, a.0), format!("{:08x}{:08x}", b.1, b.0));
        }
    }
    // NZCV and QC (bit 27, which NEON's saturating ops set; A32-W4)
    if ours.fpscr >> 27 != theirs.fpscr >> 27 {
        differ("fpscr nzcv qc".into(), format!("{:x}", ours.fpscr >> 27), format!("{:x}", theirs.fpscr >> 27));
    }
    if ours.tpidrurw != theirs.tpidrurw {
        differ("tpidrurw".into(), format!("{:08x}", ours.tpidrurw), format!("{:08x}", theirs.tpidrurw));
    }
    if (ours.svcs, ours.svc) != (theirs.svcs, theirs.svc) {
        differ("svc".into(), format!("{}x {:x}", ours.svcs, ours.svc), format!("{}x {:x}", theirs.svcs, theirs.svc));
    }
    if (ours.undefined != 0) != (theirs.undefined != 0) {
        differ("undefined".into(), ours.undefined.to_string(), theirs.undefined.to_string());
    }
    if ours.other != 0 {
        differ("host".into(), format!("{:x} (interpreted 0x200, off page 0x300)", ours.other), String::new());
    }
    diffs
}

fn run_class(o: &Opts, class: &Class, tsv: &mut String) -> (usize, usize, usize, usize, String) {
    let dir = o.out.join(class.name.replace(['/', ' '], "_"));
    let _ = std::fs::create_dir_all(&dir);
    let mut rng = Rng(o.seed ^ (class.name.len() as u64) << 40 ^ class.name.bytes().map(u64::from).sum::<u64>() << 8 | 1);
    let count = o.cases.div_ceil(o.states).clamp(1, CODE_SIZE / STRIDE as usize);
    // NEON: only the words the lowering takes as defined; dynarmic asserts (and aborts the process) on many of the
    // Undefined ones, so those stay with the goldens (A32-W4)
    let neon = matches!(class.kind, Kind::Neon | Kind::NeonMem);
    let draw = |rng: &mut Rng| loop {
        let case = (class.draw)(rng);
        if !neon || case.iter().all(|&w| codegen::neon::defined(w) && !dynarmic_lacks(w)) {
            break case;
        }
    };
    let cases: Vec<Vec<u32>> = (0..count).map(|_| draw(&mut rng)).collect();
    let code = match build(o, &dir, &cases) {
        Ok(code) => code,
        Err(e) => {
            std::fs::write(dir.join("compile.log"), &e).unwrap();
            return (cases.len(), 0, 0, 0, "compile failed (compile.log)".into());
        }
    };
    // SAFETY: our own DLL, oracle_run has the harness's signature
    let lib = unsafe { libloading::Library::new(dir.join("t.dll")) }.expect("load t.dll");
    let run: libloading::Symbol<unsafe extern "C" fn(u32, *mut State, *mut u8) -> i32> =
        unsafe { lib.get(b"oracle_run\0") }.expect("oracle_run");
    let mut data: Vec<u8> = (0..DATA_SIZE).map(|_| rng.next() as u8).collect();
    let initial = data.clone();
    let mut theirs_data = vec![0u8; DATA_SIZE];
    let mut code_buffer = vec![0u8; CODE_SIZE];
    code_buffer[..code.len()].copy_from_slice(&code);
    use dynarmic_sys as _;
    // SAFETY: the buffers outlive the handle (both live to the end of this function, the handle is leaked with them)
    let jit = unsafe { a32_new(theirs_data.as_mut_ptr(), code_buffer.as_ptr()) };
    let (mut compared, mut refused, mut bad, mut known) = (0, 0, 0, 0);
    let mut bad_words = std::collections::BTreeSet::new();
    let trace = std::env::var_os("NX_ORACLE32_TRACE").is_some();
    for (i, case) in cases.iter().enumerate() {
        let entry = CODE + i as u32 * STRIDE;
        if trace {
            eprintln!("at\t{}", case.iter().map(|w| format!("{w:08x}")).collect::<Vec<_>>().join(" "));
        }
        for s in 0..o.states {
            let before = state(class.kind, &mut rng);
            let (mut ours, mut theirs) = (before, before);
            theirs_data.copy_from_slice(&initial);
            data.copy_from_slice(&initial);
            // SAFETY: the handle and buffers are live, the state is plain data
            let off_window = unsafe { a32_run(jit, &mut theirs, entry, case.len() as u32) } != 0;
            if off_window || theirs.other != 0 {
                refused += 1;
                continue;
            }
            // SAFETY: the DLL's entry with its State layout; data is the window's 64 KiB
            let found = unsafe { run(entry, &mut ours, data.as_mut_ptr()) };
            assert_eq!(found, 0, "no function at {entry:#x}");
            compared += 1;
            let mut diffs = compare(&ours, &theirs, matches!(class.kind, Kind::Neon | Kind::NeonMem));
            if let Some(at) = data.iter().zip(&theirs_data).position(|(a, b)| a != b) {
                let show = |m: &[u8]| m[at..(at + 8).min(m.len())].iter().map(|b| format!("{b:02x}")).collect::<String>();
                diffs.push((format!("mem@{:#x}", DATA as usize + at), show(&data), show(&theirs_data)));
            }
            // dynarmic's EmitCoprocessorException is empty upstream: a coprocessor access with no coprocessor (or one
            // the coprocessor refuses) does nothing there, where ARMv8 (and our C) make it Undefined; issue 583's
            // bundle patched dynarmic for exactly this. Counted apart, not as a mismatch
            let coprocessor = |w: &u32| matches!((w >> 24) & 0xF, 0xC..=0xE) && !matches!((w >> 8) & 0xF, 10 | 11);
            if diffs.len() == 1 && diffs[0].0 == "undefined" && ours.undefined != 0 && case.iter().any(coprocessor) {
                known += 1;
                continue;
            }
            if !diffs.is_empty() {
                bad += 1;
                bad_words.insert(case.clone());
                let words: Vec<String> = case.iter().map(|w| format!("{w:08x}")).collect();
                for (field, a, b) in diffs {
                    writeln!(tsv, "{}\t{}\t{s}\t{field}\t{a}\t{b}", class.name, words.join(" ")).unwrap();
                }
            }
        }
    }
    let note = bad_words.iter().take(3).map(|c| c.iter().map(|w| format!("{w:08x}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(", ");
    std::mem::forget(lib);
    std::mem::forget(code_buffer);
    std::mem::forget(theirs_data);
    let note = if known > 0 { format!("{known} Undefined coprocessor accesses dynarmic ignores; {note}") } else { note };
    (cases.len(), compared, refused, bad, note)
}

fn main() {
    let o = parse();
    let _ = std::fs::create_dir_all(&o.out);
    let t0 = std::time::Instant::now();
    let mut tsv = String::from("class\twords\tstate\tfield\tgenerated C\tdynarmic\n");
    println!("{:<16} {:>6} {:>8} {:>8} {:>10}  first bad words", "class", "cases", "compared", "refused", "bad");
    let (mut total, mut failed) = (0, 0);
    for class in CLASSES.iter().filter(|c| o.only.is_empty() || o.only.iter().any(|n| n == c.name)) {
        let (cases, compared, refused, bad, note) = run_class(&o, class, &mut tsv);
        println!("{:<16} {cases:>6} {compared:>8} {refused:>8} {bad:>10}  {note}", class.name);
        total += compared;
        if bad > 0 || compared == 0 {
            failed += 1;
        }
    }
    std::fs::write(o.out.join("mismatches32.tsv"), tsv).unwrap();
    println!("{total} states compared in {:.1} s; {failed} class(es) with mismatches or nothing compared", t0.elapsed().as_secs_f64());
    std::process::exit(if failed > 0 { 1 } else { 0 });
}
