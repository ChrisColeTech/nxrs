//! A32-W4's golden tests for Advanced SIMD (NEON) and the crypto extension under `Target::Switch32`: each encoding
//! as the census classes it and as the C it lowers to (after the per-function locals, as the generated files have
//! it), the Undefined forms, and, when `NXRS_3DS_CC_TESTS` opts the compiler in, a semantic run of the forms the
//! Dynarmic oracle can't check (the pinned dynarmic lacks VQRSHL, VADDHN/VRADDHN/VSUBHN/VRSUBHN,
//! VQDMLAL/VQDMLSL/VQDMULL, VQADD/VQSUB .64, VMULL.P64 and SHA-1) plus loads/stores and the standard FPSCR value,
//! and SHA-1 of "abc" through switch32.h's SHA-1 helpers. Seconds-fast either way.
//! Every word here was assembled by clang 21 (`--target=armv8a-linux-gnueabihf -march=armv8-a+crc+crypto
//! -mfpu=crypto-neon-fp-armv8`) and read back with llvm-objdump; the mnemonic is beside it.

use std::collections::BTreeMap;
use translator3ds::codegen::{self, census, Unit};
use translator3ds::discover::{self, Program, Source};
use translator3ds::image::Segment;
use translator3ds::Target;

const BASE: u32 = 0x0010_0000;
const BX_LR: u32 = 0xE12F_FF1E;

fn program(words: &[u32], seeds: &[u32]) -> Program {
    Program {
        text: Segment { base: BASE, bytes: words.iter().flat_map(|w| w.to_le_bytes()).collect() },
        seeds: seeds.iter().map(|&s| (BASE + s, if s == 0 { Source::Entry } else { Source::Export })).collect(),
        slots: None,
    }
}

fn generate(program: &Program) -> BTreeMap<String, String> {
    let analysis = discover::analyze_for(program, Target::Switch32);
    let units = [Unit { module: None, program, analysis: &analysis }];
    codegen::generate_for(&units, &[], Target::Switch32).into_iter().collect()
}

/// the C one instr lowers to, from its comment to bx lr's
fn lowered(op: u32) -> String {
    let files = generate(&program(&[op, BX_LR], &[0]));
    let code = &files["code_00100000.c"];
    let start = code.find(&format!("/* 00100000 {op:08X} */")).expect("the instr's comment");
    let end = code[start..].find("/* 00100004 ").map_or(code.len(), |at| start + at);
    code[start..end].lines().skip(1).map(str::trim).collect::<Vec<_>>().join(" ")
}

/// (word, mnemonic, a piece of the C it lowers to)
const GOLDEN: &[(u32, &str, &str)] = &[
    (0xF221_0802, "vadd.i32 d0, d1, d2", "s32n_int(S32N_ADD, 32, 0, n0, m0, &qc)"),
    (0xF202_0D44, "vadd.f32 q0, q1, q2", "s32n_float(S32N_FADD, n0, m0, 0)"),
    (0xF301_0D12, "vmul.f32 d0, d1, d2", "s32n_float(S32N_FMUL, n0, m0, 0)"),
    (0xF242_0DF4, "vmla.f32 q8, q9, q10", "s32n_float(S32N_FMLA, n0, m0, d0)"),
    (0xF221_0D12, "vmls.f32 d0, d1, d2", "s32n_float(S32N_FMLS, n0, m0, d0)"),
    (0xF221_0111, "vorr d0, d1, d1", "uint64_t r0 = n0;"),
    (0xF222_0154, "vorr q0, q1, q2", "n0 | m0"),
    (0xF201_0112, "vand d0, d1, d2", "n0 & m0"),
    (0xF302_0154, "veor q0, q1, q2", "n0 ^ m0"),
    (0xF312_0154, "vbsl q0, q1, q2", "(d0 & n0) | (~d0 & m0)"),
    (0xF211_0112, "vbic d0, d1, d2", "n0 & ~m0"),
    (0xF280_0050, "vmov.i32 q0, #0x0", "0x0000000000000000ull"),
    (0xF387_021F, "vmov.i32 d0, #0xff00", "0x0000FF000000FF00ull"),
    (0xF382_003B, "vmvn.i32 d0, #0xab", "0xFFFFFF54FFFFFF54ull"),
    (0xF280_0311, "vorr.i32 d0, #0x100", "d0 | 0x0000010000000100ull"),
    (0xF285_0E15, "vmov.i8 d0, #0x55", "0x5555555555555555ull"),
    (0xF287_0F50, "vmov.f32 q0, #1.0", "0x3F8000003F800000ull"),
    (0xF380_0E32, "vmov.i64 d0, #0xff0000000000ff00", "0xFF0000000000FF00ull"),
    (0xF2B2_0444, "vext.32 q0, q1, q2, #1", "s32n_ext_q(4, n0, n1, m0, m1, 0)"),
    (0xF2B1_0302, "vext.8 d0, d1, d2, #3", "(n0 >> 24) | (m0 << 40)"),
    (0xF3B1_0903, "vtbl.8 d0, {d1, d2}, d3", "s32n_tbl(2, 0, t0, t1, 0, 0, m0, 0)"),
    (0xF3B1_0843, "vtbx.8 d0, {d1}, d3", "s32n_tbl(1, 1, t0, 0, 0, 0, m0, d0)"),
    (0xF3BC_0C41, "vdup.32 q0, d1[1]", "s32n_dup(32, s32n_lane(m0, 32, 1))"),
    (0xF3BA_0C01, "vdup.16 d0, d1[2]", "s32n_dup(16, s32n_lane(m0, 16, 2))"),
    (0xF3BA_01C2, "vzip.32 q0, q1", "s32n_permute(S32N_ZIP, 32, 1, d0, d1, m0, m1, 3)"),
    (0xF3B2_0181, "vzip.8 d0, d1", "s32n_permute(S32N_ZIP, 8, 0, d0, 0, m0, 0, 0)"),
    (0xF3B2_0101, "vuzp.8 d0, d1", "s32n_permute(S32N_UZP, 8, 0, d0, 0, m0, 0, 1)"),
    (0xF3BA_0081, "vtrn.32 d0, d1", "s32n_permute(S32N_TRN, 32, 0, d0, 0, m0, 0, 0)"),
    (0xF3B2_0001, "vswp d0, d1", "uint64_t r0 = m0, r1 = d0;"),
    (0xF3B0_0081, "vrev32.8 d0, d1", "s32n_rev(32, 8, m0)"),
    (0xF3B8_0042, "vrev64.32 q0, q1", "s32n_rev(64, 32, m1)"),
    (0xF202_0F44, "vmax.f32 q0, q1, q2", "s32n_float(S32N_FMAX, n0, m0, 0)"),
    (0xF221_0F02, "vmin.f32 d0, d1, d2", "s32n_float(S32N_FMIN, n0, m0, 0)"),
    (0xF301_0F12, "vmaxnm.f32 d0, d1, d2", "s32n_float(S32N_FMAXNM, n0, m0, 0)"),
    (0xF321_0D02, "vabd.f32 d0, d1, d2", "s32n_float(S32N_FABD, n0, m0, 0)"),
    (0xF301_0D02, "vpadd.f32 d0, d1, d2", "s32n_float_pairwise(S32N_FADD, n0, m0)"),
    (0xF201_0B12, "vpadd.i8 d0, d1, d2", "s32n_pairwise(S32N_ADD, 8, 0, n0, m0)"),
    (0xF211_0A02, "vpmax.s16 d0, d1, d2", "s32n_pairwise(S32N_MAX, 16, 0, n0, m0)"),
    (0xF202_0E44, "vceq.f32 q0, q1, q2", "s32n_float(S32N_FCEQ, n0, m0, 0)"),
    (0xF301_0E02, "vcge.f32 d0, d1, d2", "s32n_float(S32N_FCGE, n0, m0, 0)"),
    (0xF321_0E02, "vcgt.f32 d0, d1, d2", "s32n_float(S32N_FCGT, n0, m0, 0)"),
    (0xF301_0E12, "vacge.f32 d0, d1, d2", "s32n_float(S32N_FACGE, n0, m0, 0)"),
    (0xF301_0812, "vceq.i8 d0, d1, d2", "s32n_int(S32N_CEQ, 8, 0, n0, m0, &qc)"),
    (0xF221_0812, "vtst.32 d0, d1, d2", "s32n_int(S32N_TST, 32, 0, n0, m0, &qc)"),
    (0xF311_0302, "vcgt.u16 d0, d1, d2", "s32n_int(S32N_CGT, 16, 1, n0, m0, &qc)"),
    (0xF3BB_0542, "vrecpe.f32 q0, q1", "s32n_float_unary(S32N_FRECPE, m0, 0)"),
    (0xF202_0F54, "vrecps.f32 q0, q1, q2", "s32n_float(S32N_FRECPS, n0, m0, 0)"),
    (0xF3BB_0581, "vrsqrte.f32 d0, d1", "s32n_float_unary(S32N_FRSQRTE, m0, 0)"),
    (0xF221_0F12, "vrsqrts.f32 d0, d1, d2", "s32n_float(S32N_FRSQRTS, n0, m0, 0)"),
    (0xF3BB_0401, "vrecpe.u32 d0, d1", "s32n_float_unary(S32N_URECPE, m0, 0)"),
    (0xF3BB_0642, "vcvt.f32.s32 q0, q1", "s32n_float_unary(S32N_STOF, m0, 0)"),
    (0xF3BB_0701, "vcvt.s32.f32 d0, d1", "s32n_float_unary(S32N_FTOS, m0, 0)"),
    (0xF3B0_0E11, "vcvt.f32.u32 d0, d1, #16", "s32n_float_unary(S32N_UTOF, m0, 16)"),
    (0xF3B8_0F11, "vcvt.u32.f32 d0, d1, #8", "s32n_float_unary(S32N_FTOU, m0, 8)"),
    (0xF3B9_0781, "vneg.f32 d0, d1", "m0 ^ 0x8000000080000000ull"),
    (0xF3B9_0742, "vabs.f32 q0, q1", "m0 & 0x7FFFFFFF7FFFFFFFull"),
    (0xF3B9_0381, "vneg.s32 d0, d1", "s32n_unary(S32N_NEG, 32, m0, &qc)"),
    (0xF3B1_0301, "vabs.s8 d0, d1", "s32n_unary(S32N_ABS, 8, m0, &qc)"),
    (0xF3B4_0701, "vqabs.s16 d0, d1", "s32n_unary(S32N_QABS, 16, m0, &qc)"),
    (0xF3B8_0781, "vqneg.s32 d0, d1", "s32n_unary(S32N_QNEG, 32, m0, &qc)"),
    (0xF3B0_0581, "vmvn d0, d1", "uint64_t r0 = ~m0;"),
    (0xF3B0_0501, "vcnt.8 d0, d1", "s32n_unary(S32N_CNT, 8, m0, &qc)"),
    (0xF3B8_0481, "vclz.i32 d0, d1", "s32n_unary(S32N_CLZ, 32, m0, &qc)"),
    (0xF3B4_0401, "vcls.s16 d0, d1", "s32n_unary(S32N_CLS, 16, m0, &qc)"),
    (0xF3B9_0101, "vceq.i32 d0, d1, #0", "s32n_unary(S32N_CEQ0, 32, m0, &qc)"),
    (0xF3B9_0401, "vcgt.f32 d0, d1, #0", "s32n_float(S32N_FCGT, m0, 0, 0)"),
    (0xF3B1_0201, "vclt.s8 d0, d1, #0", "s32n_unary(S32N_CLT0, 8, m0, &qc)"),
    (0xF2A3_0511, "vshl.i32 d0, d1, #3", "s32n_shift(S32N_SHLI, 32, 0, 3, m0, 0, &qc)"),
    (0xF2BF_05D2, "vshl.i64 q0, q1, #63", "s32n_shift(S32N_SHLI, 64, 0, 63, m1, 0, &qc)"),
    (0xF3A0_0011, "vshr.u32 d0, d1, #32", "s32n_shift(S32N_SHR, 32, 1, 32, m0, 0, &qc)"),
    (0xF28F_0011, "vshr.s8 d0, d1, #1", "s32n_shift(S32N_SHR, 8, 0, 1, m0, 0, &qc)"),
    (0xF3BC_0111, "vsra.u32 d0, d1, #4", "s32n_int(S32N_ADD, 32, 0, d0, s32n_shift(S32N_SHR, 32, 1, 4, m0, 0, &qc), &qc)"),
    (0xF29E_0211, "vrshr.s16 d0, d1, #2", "s32n_shift(S32N_RSHR, 16, 0, 2, m0, 0, &qc)"),
    (0xF3BF_0391, "vrsra.u64 d0, d1, #1", "s32n_int(S32N_ADD, 64, 0, d0, s32n_shift(S32N_RSHR, 64, 1, 1, m0, 0, &qc), &qc)"),
    (0xF3B8_0411, "vsri.32 d0, d1, #8", "s32n_shift(S32N_SRI, 32, 0, 8, m0, d0, &qc)"),
    (0xF394_0511, "vsli.16 d0, d1, #4", "s32n_shift(S32N_SLI, 16, 0, 4, m0, d0, &qc)"),
    (0xF2A2_0711, "vqshl.s32 d0, d1, #2", "s32n_shift(S32N_QSHLI, 32, 0, 2, m0, 0, &qc)"),
    (0xF389_0611, "vqshlu.s8 d0, d1, #1", "s32n_shift(S32N_QSHLU, 8, 0, 1, m0, 0, &qc)"),
    (0xF2A0_0812, "vshrn.i64 d0, q1, #32", "s32n_shift_narrow(32, 1, 0, 0, 0, 32, m0, m1, &qc)"),
    (0xF298_0852, "vrshrn.i32 d0, q1, #8", "s32n_shift_narrow(16, 1, 0, 0, 1, 8, m0, m1, &qc)"),
    (0xF29C_0912, "vqshrn.s32 d0, q1, #4", "s32n_shift_narrow(16, 0, 1, 0, 0, 4, m0, m1, &qc)"),
    (0xF2B0_0952, "vqrshrn.s64 d0, q1, #16", "s32n_shift_narrow(32, 0, 1, 0, 1, 16, m0, m1, &qc)"),
    (0xF38E_0812, "vqshrun.s16 d0, q1, #2", "s32n_shift_narrow(8, 0, 1, 1, 0, 2, m0, m1, &qc)"),
    (0xF390_0A11, "vmovl.u16 q0, d1", "s32n_widen(16, 1, m0, 1)"),
    (0xF288_0A11, "vmovl.s8 q0, d1", "s32n_widen(8, 0, m0, 0)"),
    (0xF38B_0A11, "vshll.u8 q0, d1, #3", "s32n_shift(S32N_SHLI, 16, 0, 3, s32n_widen(8, 1, m0, 0), 0, &qc)"),
    (0xF3B6_0301, "vshll.i16 q0, d1, #16", "s32n_shift(S32N_SHLI, 32, 0, 16, s32n_widen(16, 0, m0, 1), 0, &qc)"),
    (0xF3B6_0202, "vmovn.i32 d0, q1", "s32n_narrow(S32N_NARROW, 16, m0, m1, &qc)"),
    (0xF3B6_0282, "vqmovn.s32 d0, q1", "s32n_narrow(S32N_NARROW_SS, 16, m0, m1, &qc)"),
    (0xF3BA_02C2, "vqmovn.u64 d0, q1", "s32n_narrow(S32N_NARROW_UU, 32, m0, m1, &qc)"),
    (0xF3B2_0242, "vqmovun.s16 d0, q1", "s32n_narrow(S32N_NARROW_SU, 8, m0, m1, &qc)"),
    // the shifts by reg shift m's lanes (Dm, the second source) by n's (Dn, the third)
    (0xF202_0401, "vshl.s8 d0, d1, d2", "s32n_int(S32N_SHL, 8, 0, m0, n0, &qc)"),
    (0xF322_0401, "vshl.u32 d0, d1, d2", "s32n_int(S32N_SHL, 32, 1, m0, n0, &qc)"),
    (0xF212_0411, "vqshl.s16 d0, d1, d2", "s32n_int(S32N_QSHL, 16, 0, m0, n0, &qc)"),
    (0xF222_0501, "vrshl.s32 d0, d1, d2", "s32n_int(S32N_RSHL, 32, 0, m0, n0, &qc)"),
    (0xF222_0511, "vqrshl.s32 d0, d1, d2", "s32n_int(S32N_QRSHL, 32, 0, m0, n0, &qc)"),
    (0xF221_0012, "vqadd.s32 d0, d1, d2", "s32n_int(S32N_QADD, 32, 0, n0, m0, &qc)"),
    (0xF301_0012, "vqadd.u8 d0, d1, d2", "s32n_int(S32N_QADD, 8, 1, n0, m0, &qc)"),
    (0xF231_0012, "vqadd.s64 d0, d1, d2", "s32n_int(S32N_QADD, 64, 0, n0, m0, &qc)"),
    (0xF331_0212, "vqsub.u64 d0, d1, d2", "s32n_int(S32N_QSUB, 64, 1, n0, m0, &qc)"),
    (0xF201_0002, "vhadd.s8 d0, d1, d2", "s32n_int(S32N_HADD, 8, 0, n0, m0, &qc)"),
    (0xF311_0102, "vrhadd.u16 d0, d1, d2", "s32n_int(S32N_RHADD, 16, 1, n0, m0, &qc)"),
    (0xF321_0202, "vhsub.u32 d0, d1, d2", "s32n_int(S32N_HSUB, 32, 1, n0, m0, &qc)"),
    (0xF221_0602, "vmax.s32 d0, d1, d2", "s32n_int(S32N_MAX, 32, 0, n0, m0, &qc)"),
    (0xF301_0612, "vmin.u8 d0, d1, d2", "s32n_int(S32N_MIN, 8, 1, n0, m0, &qc)"),
    (0xF211_0702, "vabd.s16 d0, d1, d2", "s32n_int(S32N_ABD, 16, 0, n0, m0, &qc)"),
    (0xF301_0712, "vaba.u8 d0, d1, d2", "s32n_int(S32N_ADD, 8, 0, d0, s32n_int(S32N_ABD, 8, 1, n0, m0, &qc), &qc)"),
    (0xF221_0912, "vmul.i32 d0, d1, d2", "s32n_int(S32N_MUL, 32, 0, n0, m0, &qc)"),
    (0xF222_0944, "vmla.i32 q0, q1, q2", "s32n_int(S32N_ADD, 32, 0, d1, s32n_int(S32N_MUL, 32, 0, n1, m1, &qc), &qc)"),
    (0xF311_0902, "vmls.i16 d0, d1, d2", "s32n_int(S32N_SUB, 16, 0, d0, s32n_int(S32N_MUL, 16, 0, n0, m0, &qc), &qc)"),
    (0xF301_0912, "vmul.p8 d0, d1, d2", "s32n_int(S32N_PMUL, 8, 1, n0, m0, &qc)"),
    (0xF211_0B02, "vqdmulh.s16 d0, d1, d2", "s32n_int(S32N_QDMULH, 16, 0, n0, m0, &qc)"),
    (0xF321_0B02, "vqrdmulh.s32 d0, d1, d2", "s32n_int(S32N_QRDMULH, 32, 0, n0, m0, &qc)"),
    (0xF381_0002, "vaddl.u8 q0, d1, d2", "s32n_int(S32N_ADD, 16, 0, s32n_widen(8, 1, n0, 0), s32n_widen(8, 1, m0, 0), &qc)"),
    (0xF292_0104, "vaddw.s16 q0, q1, d4", "s32n_int(S32N_ADD, 32, 0, n1, s32n_widen(16, 0, m0, 1), &qc)"),
    (0xF2A2_0203, "vsubl.s32 q0, d2, d3", "s32n_int(S32N_SUB, 64, 0, s32n_widen(32, 0, n0, 0), s32n_widen(32, 0, m0, 0), &qc)"),
    (0xF382_0304, "vsubw.u8 q0, q1, d4", "s32n_int(S32N_SUB, 16, 0, n0, s32n_widen(8, 1, m0, 0), &qc)"),
    (0xF292_0404, "vaddhn.i32 d0, q1, q2", "s32n_narrow(S32N_NARROW_HIGH, 16, s32n_int(S32N_ADD, 32, 0, n0, m0, &qc)"),
    (0xF392_0404, "vraddhn.i32 d0, q1, q2", "s32n_narrow(S32N_NARROW_HIGH_ROUND, 16, s32n_int(S32N_ADD, 32, 0, n0, m0, &qc)"),
    (0xF282_0604, "vsubhn.i16 d0, q1, q2", "s32n_narrow(S32N_NARROW_HIGH, 8, s32n_int(S32N_SUB, 16, 0, n0, m0, &qc)"),
    (0xF3A2_0604, "vrsubhn.i64 d0, q1, q2", "s32n_narrow(S32N_NARROW_HIGH_ROUND, 32, s32n_int(S32N_SUB, 64, 0, n0, m0, &qc)"),
    (0xF382_0503, "vabal.u8 q0, d2, d3", "s32n_int(S32N_ADD, 16, 0, d0, s32n_int(S32N_ABD, 16, 1, s32n_widen(8, 1, n0, 0)"),
    (0xF292_0703, "vabdl.s16 q0, d2, d3", "s32n_int(S32N_ABD, 32, 0, s32n_widen(16, 0, n0, 0), s32n_widen(16, 0, m0, 0), &qc)"),
    (0xF2A2_0803, "vmlal.s32 q0, d2, d3", "s32n_int(S32N_ADD, 64, 0, d0, s32n_int(S32N_MUL, 64, 0, s32n_widen(32, 0, n0, 0)"),
    (0xF392_0A03, "vmlsl.u16 q0, d2, d3", "s32n_int(S32N_SUB, 32, 0, d0, s32n_int(S32N_MUL, 32, 0, s32n_widen(16, 1, n0, 0)"),
    (0xF2A2_0C03, "vmull.s32 q0, d2, d3", "s32n_int(S32N_MUL, 64, 0, s32n_widen(32, 0, n0, 0), s32n_widen(32, 0, m0, 0), &qc)"),
    (0xF382_0C03, "vmull.u8 q0, d2, d3", "s32n_int(S32N_MUL, 16, 0, s32n_widen(8, 1, n0, 0), s32n_widen(8, 1, m0, 0), &qc)"),
    (0xF282_0E03, "vmull.p8 q0, d2, d3", "s32n_int(S32N_PMUL, 16, 1, s32n_widen(8, 1, n0, 0), s32n_widen(8, 1, m0, 0), &qc)"),
    (0xF2A2_0E03, "vmull.p64 q0, d2, d3", "r0 = s32n_pmull64(n0, m0).lo, r1 = s32n_pmull64(n0, m0).hi;"),
    (0xF292_0D03, "vqdmull.s16 q0, d2, d3", "s32n_int(S32N_QDMUL, 32, 0, s32n_widen(16, 0, n0, 0), s32n_widen(16, 0, m0, 0), &qc)"),
    (0xF2A2_0903, "vqdmlal.s32 q0, d2, d3", "s32n_int(S32N_QADD, 64, 0, d0, s32n_int(S32N_QDMUL, 64, 0, s32n_widen(32, 0, n0, 0)"),
    (0xF292_0B03, "vqdmlsl.s16 q0, d2, d3", "s32n_int(S32N_QSUB, 32, 0, d0, s32n_int(S32N_QDMUL, 32, 0, s32n_widen(16, 0, n0, 0)"),
    (0xF3A2_0164, "vmla.f32 q0, q1, d4[1]", "s32n_float(S32N_FMLA, n0, s32n_dup(32, s32n_lane(m0, 32, 1)), d0)"),
    (0xF2A1_0942, "vmul.f32 d0, d1, d2[0]", "s32n_float(S32N_FMUL, n0, s32n_dup(32, s32n_lane(m0, 32, 0)), 0)"),
    (0xF291_086A, "vmul.i16 d0, d1, d2[3]", "s32n_int(S32N_MUL, 16, 0, n0, s32n_dup(16, s32n_lane(m0, 16, 3)), &qc)"),
    (0xF3A2_0464, "vmls.i32 q0, q1, d4[1]", "s32n_int(S32N_SUB, 32, 0, d0, s32n_int(S32N_MUL, 32, 0, n0, s32n_dup(32, s32n_lane(m0, 32, 1))"),
    (0xF292_0263, "vmlal.s16 q0, d2, d3[2]", "s32n_widen(16, 0, s32n_dup(16, s32n_lane(m0, 16, 2)), 0)"),
    (0xF3A2_0A63, "vmull.u32 q0, d2, d3[1]", "s32n_int(S32N_MUL, 64, 0, s32n_widen(32, 1, n0, 0), s32n_widen(32, 1, s32n_dup(32, s32n_lane(m0"),
    (0xF292_0B4B, "vqdmull.s16 q0, d2, d3[1]", "s32n_int(S32N_QDMUL, 32, 0, s32n_widen(16, 0, n0, 0), s32n_widen(16, 0, s32n_dup(16, s32n_lane(m"),
    (0xF2A2_0363, "vqdmlal.s32 q0, d2, d3[1]", "s32n_int(S32N_QADD, 64, 0, d0, s32n_int(S32N_QDMUL, 64, 0, s32n_widen(32, 0, n0, 0)"),
    (0xF392_0C44, "vqdmulh.s16 q0, q1, d4[0]", "s32n_int(S32N_QDMULH, 16, 0, n0, s32n_dup(16, s32n_lane(m0, 16, 0)), &qc)"),
    (0xF2A1_0D62, "vqrdmulh.s32 d0, d1, d2[1]", "s32n_int(S32N_QRDMULH, 32, 0, n0, s32n_dup(32, s32n_lane(m0, 32, 1)), &qc)"),
    (0xF420_0A8F, "vld1.32 {d0, d1}, [r0]", "vfp3_ = load32(span + 12);"),
    (0xF461_0ACD, "vld1.64 {d16, d17}, [r1]!", "S32_VFP(ctx)[35] = load32(span + 12); } else {"),
    (0xF420_0202, "vld1.8 {d0, d1, d2, d3}, [r0], r2", "reg0_ = p + reg2_;"),
    (0xF400_0A8D, "vst1.32 {d0, d1}, [r0]!", "store32(span + 12, vfp3_); } else {"),
    (0xF401_07CF, "vst1.64 {d0}, [r1]", "{ uint8_t *span = mem_write_span(ctx, p, 8u);"),
    (0xF420_088F, "vld2.32 {d0, d1}, [r0]", "vfp0_ = mem_read32(ctx, p + 0u); vfp2_ = mem_read32(ctx, p + 4u);"),
    (0xF400_080D, "vst2.8 {d0, d1}, [r0]!", "mem_write8(ctx, p + 1u, (uint8_t)(vfp2_ >> 0)); mem_write8(ctx, p + 2u, (uint8_t)(vfp0_ >> 8));"),
    (0xF420_044F, "vld3.16 {d0, d1, d2}, [r0]", "vfp4_ = (vfp4_ & 0xFFFF0000u) | ((uint32_t)mem_read16(ctx, p + 4u) << 0);"),
    (0xF420_008F, "vld4.32 {d0, d1, d2, d3}, [r0]", "vfp6_ = mem_read32(ctx, p + 12u); vfp1_ = mem_read32(ctx, p + 16u);"),
    (0xF420_014F, "vld4.16 {d0, d2, d4, d6}, [r0]", "vfp12_ = (vfp12_ & 0xFFFF0000u) | ((uint32_t)mem_read16(ctx, p + 6u) << 0);"),
    (0xF4A0_088F, "vld1.32 {d0[1]}, [r0]", "vfp1_ = mem_read32(ctx, p + 0u);"),
    (0xF4A0_048D, "vld1.16 {d0[2]}, [r0]!", "vfp1_ = (vfp1_ & 0xFFFF0000u) | ((uint32_t)mem_read16(ctx, p + 0u) << 0); reg0_ = p + 2u;"),
    (0xF480_00EF, "vst1.8 {d0[7]}, [r0]", "mem_write8(ctx, p + 0u, (uint8_t)(vfp1_ >> 24));"),
    (0xF4A0_054F, "vld2.16 {d0[1], d1[1]}, [r0]", "vfp2_ = (vfp2_ & 0x0000FFFFu) | ((uint32_t)mem_read16(ctx, p + 2u) << 16);"),
    (0xF4A0_0C8F, "vld1.32 {d0[]}, [r0]", "{ uint32_t v = mem_read32(ctx, p), x = v; vfp0_ = x; vfp1_ = x;"),
    (0xF4A0_0C2D, "vld1.8 {d0[], d1[]}, [r0]!", "x = v * 0x01010101u; vfp0_ = x; vfp1_ = x; vfp2_ = x; vfp3_ = x; (void)v; } reg0_ = p + 1u;"),
    (0xF4A0_0D8F, "vld2.32 {d0[], d1[]}, [r0]", "v = mem_read32(ctx, p + 4u); x = v; vfp2_ = x; vfp3_ = x;"),
    (0xF4A0_0F8F, "vld4.32 {d0[], d1[], d2[], d3[]}, [r0]", "v = mem_read32(ctx, p + 12u); x = v; vfp6_ = x; vfp7_ = x;"),
    (0xEED1_0B70, "vmov.u8 r0, d1[3]", "reg0_ = (vfp2_ >> 24) & 0xFFu;"),
    (0xEE11_0B70, "vmov.s16 r0, d1[1]", "reg0_ = (uint32_t)(int32_t)(int16_t)(vfp2_ >> 16);"),
    (0xEE60_1B30, "vmov.8 d0[5], r1", "vfp1_ = (vfp1_ & 0xFFFF00FFu) | ((reg1_ & 0xFFu) << 8);"),
    (0xEEC0_1B10, "vdup.8 d0, r1", "{ uint32_t v = (reg1_ & 0xFFu) * 0x01010101u; vfp0_ = v; vfp1_ = v; }"),
    (0xEEA0_1B30, "vdup.16 q0, r1", "{ uint32_t v = (reg1_ & 0xFFFFu) * 0x00010001u; vfp0_ = v; vfp1_ = v; vfp2_ = v; vfp3_ = v; }"),
    (0xF3B0_0302, "aese.8 q0, q1", "s32n_aes(S32N_AESE, d0, d1, m0, m1).lo"),
    (0xF3B0_0342, "aesd.8 q0, q1", "s32n_aes(S32N_AESD, d0, d1, m0, m1).hi"),
    (0xF3B0_0382, "aesmc.8 q0, q1", "s32n_aes(S32N_AESMC, d0, d1, m0, m1).lo"),
    (0xF3B0_03C2, "aesimc.8 q0, q1", "s32n_aes(S32N_AESIMC, d0, d1, m0, m1).lo"),
    (0xF202_0C44, "sha1c.32 q0, q1, q2", "s32n_sha(S32N_SHA1C, d0, d1, n0, n1, m0, m1).lo"),
    (0xF212_0C44, "sha1p.32 q0, q1, q2", "s32n_sha(S32N_SHA1P, d0, d1, n0, n1, m0, m1).lo"),
    (0xF222_0C44, "sha1m.32 q0, q1, q2", "s32n_sha(S32N_SHA1M, d0, d1, n0, n1, m0, m1).lo"),
    (0xF232_0C44, "sha1su0.32 q0, q1, q2", "s32n_sha(S32N_SHA1SU0, d0, d1, n0, n1, m0, m1).lo"),
    (0xF3B9_02C2, "sha1h.32 q0, q1", "r0 = s32n_sha(S32N_SHA1H, 0, 0, 0, 0, m0, 0).lo, r1 = 0;"),
    (0xF3BA_0382, "sha1su1.32 q0, q1", "s32n_sha(S32N_SHA1SU1, d0, d1, 0, 0, m0, m1).lo"),
    (0xF302_0C44, "sha256h.32 q0, q1, q2", "s32n_sha(S32N_SHA256H, d0, d1, n0, n1, m0, m1).lo"),
    (0xF312_0C44, "sha256h2.32 q0, q1, q2", "s32n_sha(S32N_SHA256H2, d0, d1, n0, n1, m0, m1).lo"),
    (0xF3BA_03C2, "sha256su0.32 q0, q1", "s32n_sha(S32N_SHA256SU0, d0, d1, 0, 0, m0, m1).lo"),
    (0xF322_0C44, "sha256su1.32 q0, q1, q2", "s32n_sha(S32N_SHA256SU1, d0, d1, n0, n1, m0, m1).lo"),
    (0xF3BA_0401, "vrintn.f32 d0, d1", "s32n_float_round(m0, 0, 0, 0)"),
    (0xF3BA_05C2, "vrintz.f32 q0, q1", "s32n_float_round(m0, 3, 0, 0)"),
    (0xF3BB_0001, "vcvta.s32.f32 d0, d1", "s32n_float_round(m0, 4, 1, 1)"),
    (0xF3BB_03C2, "vcvtm.u32.f32 q0, q1", "s32n_float_round(m0, 2, 1, 0)"),
];

fn is_crypto(mnemonic: &str) -> bool {
    mnemonic.starts_with("aes") || mnemonic.starts_with("sha") || mnemonic.starts_with("vmull.p64")
}

#[test]
fn each_neon_encoding_has_its_class_and_its_c() {
    for &(op, mnemonic, c) in GOLDEN {
        let class = if is_crypto(mnemonic) { "crypto" } else { "neon" };
        assert_eq!(census::class(op), class, "{op:08X} {mnemonic}");
        let lowered = lowered(op);
        assert!(lowered.contains(c), "{op:08X} {mnemonic}: {lowered}");
        assert!(!lowered.contains("INTERPRET(") && !lowered.contains("UNDEFINED32("), "{op:08X} {mnemonic}: {lowered}");
        assert!(codegen::neon::defined(op), "{op:08X} {mnemonic}");
    }
}

/// what ARMv8 leaves UNDEFINED (or UNPREDICTABLE) is Undefined, never interpreted
#[test]
fn undefined_neon_forms_are_undefined() {
    let cases: &[(u32, &str)] = &[
        (0xF222_0845, "vadd.i32 q0, q1, q2 w/ Vm odd (q2.5)"),
        (0xF3BA_0181, "vzip.32 d0, d1 (a D form w/ 32-bit lanes)"),
        (0xF202_0C04, "sha1c w/ Q clear"),
        (0xF460_D08F, "vld4.32 {d29-d32}, [r0] (past d31)"),
        (0xEEC0_1B50, "vdup.8 d0, r1 w/ bit 6 set"),
        (0xF380_0F32, "vmov.i64 w/ cmode 1111 and op 1"),
        (0xF211_0D12, "vmla.f16 d0, d1, d2 (FP16, not on the Switch)"),
        (0xF42F_0A8F, "vld1.32 {d0, d1}, [pc]"),
    ];
    for &(op, what) in cases {
        let lowered = lowered(op);
        assert!(lowered.contains(&format!("UNDEFINED32(0x00100000u, 0x{op:08X}u);")), "{op:08X} {what}: {lowered}");
        assert!(!codegen::neon::defined(op), "{op:08X} {what}");
    }
}

/// the semantic programs (clang-assembled), each a func ending in bx lr, at these offsets from BASE
const PROGRAMS: &[u32] = &[
    // 0x00 vqrshl.s32 d0, d1, d2; vqadd.s64 d3, d4, d5; vqsub.u64 d6, d7, d8; vaddhn.i32 d9, q5, q6;
    //      vraddhn.i32 d14, q5, q6; bx lr
    0xF2220511, 0xF2343015, 0xF3376218, 0xF29A940C, 0xF39AE40C, BX_LR,
    // 0x18 vsubhn.i16 d0, q1, q2; vrsubhn.i64 d1, q1, q2; vqdmull.s16 q3, d8, d9; vqdmlal.s32 q5, d8, d9;
    //      vqdmlsl.s16 q6, d8, d9; vqdmull.s16 q7, d8, d7[1]; vqdmlal.s32 q8, d8, d7[1]; vmull.p64 q9, d20, d21; bx lr
    0xF2820604, 0xF3A21604, 0xF2986D09, 0xF2A8A909, 0xF298CB09, 0xF298EB4F, 0xF2E80367, 0xF2E42EA5, BX_LR,
    // 0x3C vld1.32 {d0, d1}, [r0]!; vld2.16 {d2, d3}, [r1]; vld1.32 {d4[1]}, [r2]; vld1.8 {d5[]}, [r2];
    //      vst1.64 {d0, d1}, [r3]; vst2.16 {d2, d3}, [r4]!; bx lr
    0xF4200A8D, 0xF421284F, 0xF4A2488F, 0xF4A25C0F, 0xF4030ACF, 0xF404284D, BX_LR,
    // 0x58 vadd.f32 d0, d1, d2; vmul.f32 d3, d4, d5; vrsqrte.f32 d6, d7; vrecpe.f32 d8, d9;
    //      vrsqrts.f32 d10, d11, d12; bx lr
    0xF2010D02, 0xF3043D15, 0xF3BB6587, 0xF3BB8509, 0xF22BAF1C, BX_LR,
];

const ENTRIES: &[u32] = &[0x00, 0x18, 0x3C, 0x58];

/// the host and the checks: guest memory 0x10000-0x1FFFF on directly reachable pages; each case set up, run and
/// checked against what ARMv8 computes (worked by hand, in the comments); then SHA-1 of "abc" through the helpers
const HARNESS: &str = r#"#include "switch32.h"
#include "functions.h"
#include <stdio.h>

static uint8_t memory[0x10000];
static uint8_t *pages[1u << 20];
static uint32_t vfp[64], fpscr;
static Switch32 s;
static int failures, interprets;

static void off_page(uint32_t a) { printf("FAIL host access at %08x\n", a); failures++; }
static uint8_t r8(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static uint16_t r16(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static uint32_t r32(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static void w8(Context *c, uint32_t a, uint8_t v) { (void)c; (void)v; off_page(a); }
static void w16(Context *c, uint32_t a, uint16_t v) { (void)c; (void)v; off_page(a); }
static void w32(Context *c, uint32_t a, uint32_t v) { (void)c; (void)v; off_page(a); }
static void interpret(Context *c, uint32_t at, uint32_t op) { (void)c; (void)at; (void)op; interprets++; }
static Code lookup(Context *c, uint32_t a) { (void)c; (void)a; return 0; }
static void svc3ds(Context *c, uint32_t n) { (void)c; (void)n; failures++; }
static void svc32(Context *c, uint32_t n) { (void)c; (void)n; failures++; }
static uint64_t counter(Context *c) { (void)c; return 0; }
static void undefined(Context *c, uint32_t at, uint32_t op) { (void)c; printf("FAIL undefined %08x at %08x\n", op, at); failures++; }
static const Host host = {r8, r16, r32, w8, w16, w32, interpret, lookup, svc3ds};
static const Switch32Host host32 = {svc32, counter, undefined};

static void reset(void) {
    memset(&s, 0, sizeof s);
    memset(vfp, 0, sizeof vfp);
    for (int i = 0; i < 0x10000; i++) memory[i] = (uint8_t)i;
    fpscr = 0;
    s.ctx.read_pages = pages;
    s.ctx.write_pages = pages;
    s.ctx.vfp = vfp;
    s.ctx.fpscr = &fpscr;
    s.ctx.host = &host;
    s.ctx.budget = 1 << 30;
    s.ctx.r[14] = 0x00200000u;
    s.host = &host32;
}
static void run(Code code, uint32_t entry) { s.ctx.r[15] = entry; code(&s.ctx); }
static void check(const char *what, uint64_t got, uint64_t want) {
    if (got != want) { printf("FAIL %s: %llx, want %llx\n", what, (unsigned long long)got, (unsigned long long)want); failures++; }
}
static void set_d(int d, uint64_t b) { vfp[2 * d] = (uint32_t)b; vfp[2 * d + 1] = (uint32_t)(b >> 32); }
static uint64_t d_of(int d) { return vfp[2 * d] | (uint64_t)vfp[2 * d + 1] << 32; }
static uint64_t at64(uint32_t a) { uint64_t v; memcpy(&v, memory + (a - 0x10000u), 8); return v; }

/* SHA-1 of one block w/ the SHA1C/P/M/SU0/SU1/H helpers, the way ARM's intrinsics drive them */
static void sha1_block(uint32_t state[5], const uint32_t w[16]) {
    static const uint32_t k[4] = {0x5A827999u, 0x6ED9EBA1u, 0x8F1BBCDCu, 0xCA62C1D6u};
    S32Q msg[20];
    for (int i = 0; i < 4; i++) msg[i] = (S32Q){w[4 * i] | (uint64_t)w[4 * i + 1] << 32, w[4 * i + 2] | (uint64_t)w[4 * i + 3] << 32};
    for (int i = 4; i < 20; i++) {
        S32Q t = s32n_sha(S32N_SHA1SU0, msg[i - 4].lo, msg[i - 4].hi, msg[i - 3].lo, msg[i - 3].hi, msg[i - 2].lo, msg[i - 2].hi);
        msg[i] = s32n_sha(S32N_SHA1SU1, t.lo, t.hi, 0, 0, msg[i - 1].lo, msg[i - 1].hi);
    }
    S32Q abcd = {state[0] | (uint64_t)state[1] << 32, state[2] | (uint64_t)state[3] << 32};
    uint32_t e = state[4];
    static const int ops[4] = {S32N_SHA1C, S32N_SHA1P, S32N_SHA1M, S32N_SHA1P};
    for (int i = 0; i < 20; i++) {
        uint64_t kk = k[i / 5] | (uint64_t)k[i / 5] << 32;
        uint64_t lo = s32n_int(S32N_ADD, 32, 0, msg[i].lo, kk, 0), hi = s32n_int(S32N_ADD, 32, 0, msg[i].hi, kk, 0);
        uint32_t next = (uint32_t)s32n_sha(S32N_SHA1H, 0, 0, 0, 0, (uint32_t)abcd.lo, 0).lo;
        abcd = s32n_sha(ops[i / 5], abcd.lo, abcd.hi, e, 0, lo, hi);
        e = next;
    }
    state[0] += (uint32_t)abcd.lo; state[1] += (uint32_t)(abcd.lo >> 32);
    state[2] += (uint32_t)abcd.hi; state[3] += (uint32_t)(abcd.hi >> 32);
    state[4] += e;
}

int main(void) {
    for (int i = 0; i < 16; i++) pages[0x10 + i] = memory + i * 4096;

    reset();
    set_d(1, 0xFFFFFFFB40000000ull); set_d(2, 0xFFFFFFFF00000001ull);
    set_d(4, 0x7FFFFFFFFFFFFFF0ull); set_d(5, 0x20);
    set_d(7, 5); set_d(8, 6);
    set_d(10, 0x1234567800018000ull); set_d(11, 0x00007FFFFFFF0000ull);
    set_d(12, 0x0001000000000000ull); set_d(13, 0x0000000100010000ull);
    run(f_00100000, 0x00100000u);
    /* 0x40000000 << 1 saturates; (-5 + 1) >> 1 = -2 */
    check("vqrshl.s32", d_of(0), 0xFFFFFFFE7FFFFFFFull);
    check("vqadd.s64 saturates", d_of(3), 0x7FFFFFFFFFFFFFFFull);
    check("vqsub.u64 saturates at 0", d_of(6), 0);
    /* sums 0x00018000 0x12355678 0x00000000 0x00008000, their top halves */
    check("vaddhn.i32", d_of(9), 0x0000000012350001ull);
    check("vraddhn.i32", d_of(14), 0x0001000012350002ull);
    check("QC set", fpscr, S32N_QC);

    reset();
    set_d(2, 0x0100020003000400ull); set_d(3, 0); set_d(4, 0x0001000100010001ull); set_d(5, 1);
    set_d(8, 0x4000FFFE00038000ull); set_d(9, 0x0002000700058000ull);
    set_d(10, 0x7FFFFFFFFFFFFFF0ull); set_d(11, 1);
    set_d(12, 0x0000006400000000ull); set_d(13, 0x0000000080000000ull);
    set_d(20, 0x8000000000000001ull); set_d(21, 3);
    run(f_00100018, 0x00100018u);
    check("vsubhn.i16", d_of(0), 0x000000FF00010203ull);
    check("vrsubhn.i64", d_of(1), 0x0000000000FF01FFull);
    /* 2 * -32768 * -32768 saturates; 30; -28; 0x10000 */
    check("vqdmull.s16 low", d_of(6), 0x0000001E7FFFFFFFull);
    check("vqdmull.s16 high", d_of(7), 0x00010000FFFFFFE4ull);
    /* lane 0 overflows the accumulator; lane 1: 1 + 2 * 0x4000FFFE * 0x00020007 */
    check("vqdmlal.s32 low", d_of(10), 0x7FFFFFFFFFFFFFFFull);
    check("vqdmlal.s32 high", d_of(11), 0x000100078005FFE5ull);
    check("vqdmlsl.s16 low", d_of(12), 0x0000004680000001ull);
    check("vqdmlsl.s16 high", d_of(13), 0xFFFF00008000001Cull);
    /* the scalar is d7[1] after vqdmull wrote q3: -1 as 16 bits, 0x00010000 as 32 */
    check("vqdmull.s16 scalar low", d_of(14), 0xFFFFFFFA00010000ull);
    check("vqdmull.s16 scalar high", d_of(15), 0xFFFF800000000004ull);
    check("vqdmlal.s32 scalar low", d_of(16), 0x0000000700000000ull);
    check("vqdmlal.s32 scalar high", d_of(17), 0x00008001FFFC0000ull);
    check("vmull.p64 low", d_of(18), 0x8000000000000003ull);
    check("vmull.p64 high", d_of(19), 1);
    check("QC set", fpscr, S32N_QC);

    reset();
    s.ctx.r[0] = 0x10000u; s.ctx.r[1] = 0x10010u; s.ctx.r[2] = 0x10020u; s.ctx.r[3] = 0x10100u; s.ctx.r[4] = 0x10200u;
    run(f_0010003C, 0x0010003Cu);
    check("vld1.32 d0", d_of(0), 0x0706050403020100ull);
    check("vld1.32 d1", d_of(1), 0x0F0E0D0C0B0A0908ull);
    check("vld1 writeback", s.ctx.r[0], 0x10010u);
    check("vld2.16 d2 (even halves)", d_of(2), 0x1D1C191815141110ull);
    check("vld2.16 d3 (odd halves)", d_of(3), 0x1F1E1B1A17161312ull);
    check("vld1.32 lane", d_of(4), 0x2322212000000000ull);
    check("vld1.8 all lanes", d_of(5), 0x2020202020202020ull);
    check("vst1.64", at64(0x10100) ^ at64(0x10108), 0x0706050403020100ull ^ 0x0F0E0D0C0B0A0908ull);
    check("vst2.16 back interleaved", at64(0x10200), 0x1716151413121110ull);
    check("vst2.16 back interleaved, high", at64(0x10208), 0x1F1E1D1C1B1A1918ull);
    check("vst2 writeback", s.ctx.r[4], 0x10210u);
    check("no QC", fpscr, 0);

    reset();
    fpscr = 1u << 22; /* toward +inf, FZ and DN clear: NEON uses the standard value anyway */
    set_d(1, 0x3F80000000000001ull); set_d(2, 0x3380000000000000ull);
    set_d(4, 0x400000007F800000ull); set_d(5, 0x4040000000000000ull);
    set_d(7, 0x408000003F800000ull); set_d(9, 0x0000000040000000ull);
    set_d(11, 0x3F800000DF800000ull); set_d(12, 0x3F8000005F800000ull);
    run(f_00100058, 0x00100058u);
    /* (3 + 2^128) / 2 = 2^127: 3 - x*y overflows a float, its half doesn't (the oracle found inf); (3 - 1) / 2 */
    check("vrsqrts.f32 near overflow", d_of(10), 0x3F8000007F000000ull);
    /* a denormal flushed (+0); 1 + 2^-24 rounds to nearest (even), not up */
    check("vadd.f32", d_of(0), 0x3F80000000000000ull);
    /* inf * 0 is the default NaN; 2 * 3 */
    check("vmul.f32", d_of(3), 0x40C000007FC00000ull);
    check("vrsqrte.f32 of 1 and 4", d_of(6), 0x3EFF80003F7F8000ull);
    check("vrecpe.f32 of 2 and 0", d_of(8), 0x7F8000003EFF8000ull);
    check("fpscr kept", fpscr, 1u << 22);

    {
        uint32_t state[5] = {0x67452301u, 0xEFCDAB89u, 0x98BADCFEu, 0x10325476u, 0xC3D2E1F0u};
        uint32_t w[16] = {0x61626380u, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x18u};
        sha1_block(state, w);
        check("sha1(abc) 0", state[0], 0xA9993E36u);
        check("sha1(abc) 1", state[1], 0x4706816Au);
        check("sha1(abc) 2", state[2], 0xBA3E2571u);
        check("sha1(abc) 3", state[3], 0x7850C26Cu);
        check("sha1(abc) 4", state[4], 0x9CD0D89Du);
    }

    check("nothing interpreted", interprets, 0);
    printf(failures ? "FAILURES %d\n" : "ALL OK\n", failures);
    return failures != 0;
}
"#;

#[test]
fn the_lowered_neon_computes_what_armv8_does() {
    let program = program(PROGRAMS, ENTRIES);
    let files = generate(&program);
    let code = &files["code_00100000.c"];
    assert_eq!(code.matches("INTERPRET(").count() + code.matches("UNDEFINED32(").count(), 0);
    if std::env::var_os("NXRS_3DS_CC_TESTS").is_none() {
        return;
    }
    let Some(compiler) = translator3ds::compile::Compiler::find() else {
        eprintln!("skipping the semantic run: there is no C compiler");
        return;
    };
    let dir = std::env::temp_dir().join(format!("nxrs-neon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in &files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    std::fs::write(dir.join("harness.c"), HARNESS).unwrap();
    let exe = dir.join("harness.exe");
    let built = std::process::Command::new(&compiler.program)
        .args(&compiler.leading)
        .current_dir(&dir)
        .args(["-O1", "-ffp-contract=off", "-fno-math-errno", "-o"])
        .arg(&exe)
        .args(["harness.c", "code_00100000.c", "entries.c", "-lm"])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = std::process::Command::new(&exe).output().unwrap();
    let output = String::from_utf8_lossy(&ran.stdout).into_owned();
    std::fs::remove_dir_all(&dir).ok();
    assert!(ran.status.success() && output.contains("ALL OK"), "{output}");
}
