//! A32-W2's golden tests: each encoding Switch32 adds or reads differently, as the census classes it and as the C
//! it lowers to (after the per-function locals, as the generated files have it); the 3DS misreads the flag fixes;
//! and, when `NXRS_3DS_CC_TESTS` opts the compiler in (CC names it), a semantic run of small programs through the
//! generated C with a tiny host. Seconds-fast either way.
//! Every word here was assembled by clang 23 (`--target=armv8a-linux-gnueabihf -march=armv8-a+crc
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

fn generate(program: &Program, target: Target) -> BTreeMap<String, String> {
    let analysis = discover::analyze_for(program, target);
    let units = [Unit { module: None, program, analysis: &analysis }];
    codegen::generate_for(&units, &[], target).into_iter().collect()
}

/// the C one instr lowers to under target, from its comment to bx lr's
fn lowered_for(op: u32, target: Target) -> String {
    let files = generate(&program(&[op, BX_LR], &[0]), target);
    let code = &files["code_00100000.c"];
    let start = code.find(&format!("/* 00100000 {op:08X} */")).expect("the instr's comment");
    let end = code[start..].find("/* 00100004 ").map_or(code.len(), |at| start + at);
    code[start..end].lines().skip(1).map(str::trim).collect::<Vec<_>>().join(" ")
}

fn lowered(op: u32) -> String {
    lowered_for(op, Target::Switch32)
}

/// (word, mnemonic, census class, a piece of the C it lowers to under Switch32)
const GOLDEN: &[(u32, &str, &str, &str)] = &[
    (0xE301_0234, "movw r0, #0x1234", "movw/movt", "reg0_ = 0x1234u;"),
    (0xE345_0678, "movt r0, #0x5678", "movw/movt", "reg0_ = (reg0_ & 0xFFFFu) | 0x56780000u;"),
    (0xE30F_3FFF, "movw r3, #0xffff", "movw/movt", "reg3_ = 0xFFFFu;"),
    (0xE7CB_121F, "bfc r1, #4, #8", "bitfield", "reg1_ = reg1_ & 0xFFFFF00Fu;"),
    (0xE7CB_1412, "bfi r1, r2, #8, #4", "bitfield", "reg1_ = (reg1_ & 0xFFFFF0FFu) | ((reg2_ << 8) & 0x00000F00u);"),
    (0xE7E4_01D1, "ubfx r0, r1, #3, #5", "bitfield", "reg0_ = (reg1_ >> 3) & 0x0000001Fu;"),
    (0xE7A4_01D1, "sbfx r0, r1, #3, #5", "bitfield", "reg0_ = (uint32_t)((int32_t)(reg1_ << 24) >> 27);"),
    (0xE7FF_0051, "ubfx r0, r1, #0, #32", "bitfield", "reg0_ = (reg1_ >> 0) & 0xFFFFFFFFu;"),
    (0xE060_3291, "mls r0, r1, r2, r3", "mls", "reg0_ = reg3_ - reg1_ * reg2_;"),
    (0xE710_F211, "sdiv r0, r1, r2", "divide", "reg0_ = s32_sdiv(reg1_, reg2_);"),
    (0xE730_F211, "udiv r0, r1, r2", "divide", "reg0_ = s32_udiv(reg1_, reg2_);"),
    (0xE192_1C9F, "lda r1, [r2]", "acquire/release", "reg1_ = s32_load_acquire32(ctx, reg2_);"),
    (0xE1D2_1C9F, "ldab r1, [r2]", "acquire/release", "reg1_ = s32_load_acquire8(ctx, reg2_);"),
    (0xE1F2_1C9F, "ldah r1, [r2]", "acquire/release", "reg1_ = s32_load_acquire16(ctx, reg2_);"),
    (0xE182_FC91, "stl r1, [r2]", "acquire/release", "s32_store_release32(ctx, reg2_, (uint32_t)reg1_);"),
    (0xE1C2_FC91, "stlb r1, [r2]", "acquire/release", "s32_store_release8(ctx, reg2_, (uint8_t)reg1_);"),
    (0xE1E2_FC91, "stlh r1, [r2]", "acquire/release", "s32_store_release16(ctx, reg2_, (uint16_t)reg1_);"),
    (0xE192_1E9F, "ldaex r1, [r2]", "acquire/release", "reg1_ = (uint32_t)s32_load_exclusive(ctx, reg2_, 4, 1);"),
    (0xE182_3E91, "stlex r3, r1, [r2]", "acquire/release", "reg3_ = s32_store_exclusive(ctx, reg2_, 4, reg1_);"),
    (
        0xE1B2_0E9F,
        "ldaexd r0, r1, [r2]",
        "acquire/release",
        "{ uint64_t v = s32_load_exclusive(ctx, reg2_, 8, 1); reg0_ = (uint32_t)v; reg1_ = (uint32_t)(v >> 32); }",
    ),
    (0xE1A2_3E90, "stlexd r3, r0, r1, [r2]", "acquire/release", "reg3_ = s32_store_exclusive(ctx, reg2_, 8, (uint64_t)reg1_ << 32 | reg0_);"),
    (0xE192_1F9F, "ldrex r1, [r2]", "exclusive", "reg1_ = (uint32_t)s32_load_exclusive(ctx, reg2_, 4, 0);"),
    (0xE182_3F91, "strex r3, r1, [r2]", "exclusive", "reg3_ = s32_store_exclusive(ctx, reg2_, 4, reg1_);"),
    (0xE1D2_1F9F, "ldrexb r1, [r2]", "exclusive", "reg1_ = (uint32_t)s32_load_exclusive(ctx, reg2_, 1, 0);"),
    (0xE1E2_3F91, "strexh r3, r1, [r2]", "exclusive", "reg3_ = s32_store_exclusive(ctx, reg2_, 2, reg1_);"),
    (0xE1B2_0F9F, "ldrexd r0, r1, [r2]", "exclusive", "s32_load_exclusive(ctx, reg2_, 8, 0);"),
    (0xE1A2_3F90, "strexd r3, r0, r1, [r2]", "exclusive", "reg3_ = s32_store_exclusive(ctx, reg2_, 8, (uint64_t)reg1_ << 32 | reg0_);"),
    (0xF57F_F01F, "clrex", "exclusive", "ctx->exclusive = 0;"),
    (0xF57F_F05B, "dmb ish", "barrier", "S32_FENCE();"),
    (0xF57F_F04F, "dsb sy", "barrier", "S32_FENCE();"),
    (0xF57F_F06F, "isb sy", "barrier", "S32_FENCE();"),
    (0xEE07_0FBA, "mcr p15, 0, r0, c7, c10, 5 (CP15DMB)", "cp15 barrier", "S32_FENCE();"),
    (0xEE07_0F9A, "mcr p15, 0, r0, c7, c10, 4 (CP15DSB)", "cp15 barrier", "S32_FENCE();"),
    (0xEE07_0F95, "mcr p15, 0, r0, c7, c5, 4 (CP15ISB)", "cp15 barrier", "S32_FENCE();"),
    (0xE101_0042, "crc32b r0, r1, r2", "crc32", "reg0_ = s32_crc32(reg1_, reg2_, 1, 0xEDB88320u);"),
    (0xE121_0042, "crc32h r0, r1, r2", "crc32", "reg0_ = s32_crc32(reg1_, reg2_, 2, 0xEDB88320u);"),
    (0xE141_0042, "crc32w r0, r1, r2", "crc32", "reg0_ = s32_crc32(reg1_, reg2_, 4, 0xEDB88320u);"),
    (0xE101_0242, "crc32cb r0, r1, r2", "crc32", "reg0_ = s32_crc32(reg1_, reg2_, 1, 0x82F63B78u);"),
    (0xE141_0242, "crc32cw r0, r1, r2", "crc32", "reg0_ = s32_crc32(reg1_, reg2_, 4, 0x82F63B78u);"),
    (0xEE1D_0F70, "mrc p15, 0, r0, c13, c0, 3 (TPIDRURO)", "cp15", "reg0_ = ctx->tls;"),
    (0xEE1D_0F50, "mrc p15, 0, r0, c13, c0, 2 (TPIDRURW)", "cp15", "reg0_ = S32(ctx)->tpidrurw;"),
    (0xEE0D_0F50, "mcr p15, 0, r0, c13, c0, 2 (TPIDRURW)", "cp15", "S32(ctx)->tpidrurw = reg0_;"),
    (0xEE1E_0F10, "mrc p15, 0, r0, c14, c0, 0 (CNTFRQ)", "cp15", "reg0_ = S32_CNTFRQ;"),
    (
        0xEC51_0F0E,
        "mrrc p15, 0, r0, r1, c14 (CNTPCT)",
        "cp15 counter",
        "{ uint64_t t = s32_counter(ctx); reg0_ = (uint32_t)t; reg1_ = (uint32_t)(t >> 32); }",
    ),
    (
        0xEC51_0F1E,
        "mrrc p15, 1, r0, r1, c14 (CNTVCT)",
        "cp15 counter",
        "{ uint64_t t = s32_counter(ctx); reg0_ = (uint32_t)t; reg1_ = (uint32_t)(t >> 32); }",
    ),
    (0xEC51_0F2E, "mrrc p15, 2, r0, r1, c14 (no such counter)", "cp15 counter", "UNDEFINED32(0x00100000u, 0xEC510F2Eu);"),
    (0xEE10_0E10, "mrc p14, 0, r0, c0, c0, 0 (a coprocessor the Switch lacks)", "other coprocessor", "UNDEFINED32(0x00100000u, 0xEE100E10u);"),
    (0xEE01_0F10, "mcr p15, 0, r0, c1, c0, 0 (SCTLR, not at EL0)", "cp15", "UNDEFINED32(0x00100000u, 0xEE010F10u);"),
    (0xE7F0_00F0, "udf #0", "udf", "UNDEFINED32(0x00100000u, 0xE7F000F0u);"),
    (0xE7FF_DEFE, "trap (udf #0xfdee)", "udf", "UNDEFINED32(0x00100000u, 0xE7FFDEFEu);"),
    (0xE100_0090, "swp r0, r0, [r0] (gone in ARMv8)", "base", "UNDEFINED32(0x00100000u, 0xE1000090u);"),
    (0xEF00_0014, "svc #0x14", "svc 0x14/0x25/0x28", "SVC32(0x00100004u, 0x14u);"),
    (0xEF00_0025, "svc #0x25", "svc 0x14/0x25/0x28", "SVC32(0x00100004u, 0x25u);"),
    (0xEF00_0028, "svc #0x28", "svc 0x14/0x25/0x28", "SVC32(0x00100004u, 0x28u);"),
    (0xEF00_0001, "svc #0x1", "svc", "SVC32(0x00100004u, 0x1u);"),
    (0xEEB7_0A00, "vmov.f32 s0, #1.0", "vfpv3", "vfp0_ = 0x3F800000u;"),
    (0xEEF8_1B04, "vmov.f64 d17, #-2.5", "vfpv3", "S32_VFP(ctx)[34] = 0x00000000u; S32_VFP(ctx)[35] = 0xC0040000u;"),
    (0xEEF4_1A00, "vmov.f32 s3, #0.125", "vfpv3", "vfp3_ = 0x3E000000u;"),
    (
        0xEE71_0BA2,
        "vadd.f64 d16, d17, d18",
        "vfp d16-d31",
        "double a = s32_vfp_d(ctx, 17), b = s32_vfp_d(ctx, 18), acc = s32_vfp_d(ctx, 16); s32_vfp_set_d(ctx, 16, fpscr_, a + b);",
    ),
    (0xEC51_0B31, "vmov r0, r1, d17", "vfp d16-d31", "reg0_ = S32_VFP(ctx)[34]; reg1_ = S32_VFP(ctx)[35];"),
    (0xEC41_0B31, "vmov d17, r0, r1", "vfp d16-d31", "S32_VFP(ctx)[34] = reg0_; S32_VFP(ctx)[35] = reg1_;"),
    (0xEE21_0B90, "vmov.32 d17[1], r0", "vfp d16-d31", "S32_VFP(ctx)[35] = reg0_;"),
    (0xEE31_0B90, "vmov.32 r0, d17[1]", "vfp d16-d31", "reg0_ = S32_VFP(ctx)[35];"),
    (0xEE01_2B10, "vmov.32 d1[0], r2", "base vfp", "vfp2_ = reg2_;"),
    (0xEDD0_1B02, "vldr d17, [r0, #8]", "vfp d16-d31", "S32_VFP(ctx)[34] = SPAN_READ32(hs0_, 0, p + 0u); S32_VFP(ctx)[35] = SPAN_READ32(hs0_, 4, p + 4u);"),
    (0xEDC0_FB00, "vstr d31, [r0]", "vfp d16-d31", "SPAN_WRITE32(hs0_, 0, p + 0u, S32_VFP(ctx)[62]); SPAN_WRITE32(hs0_, 4, p + 4u, S32_VFP(ctx)[63]);"),
    (0xED6D_0B04, "vpush {d16, d17}", "vfp d16-d31", "store32(span + 12, S32_VFP(ctx)[35]);"),
    (0xECFD_0B04, "vpop {d16, d17}", "vfp d16-d31", "S32_VFP(ctx)[35] = load32(span + 12);"),
    (0xEEBE_0AC8, "vcvt.s32.f32 s0, s0, #16", "vfpv3", "vfp0_ = s32_to_fixed((double)vfp_from_s(vfp0_), 16, 32, 0);"),
    (0xEEBB_0A44, "vcvt.f32.u16 s0, s0, #8", "vfpv3", "vfp0_ = vfp_to_s(ctx, (float)(s32_from_fixed(vfp0_, 8, 16, 1)));"),
    (0xEEFA_1BCE, "vcvt.f64.s32 d17, d17, #4", "vfpv3", "s32_vfp_set_d(ctx, 17, fpscr_, s32_from_fixed(S32_VFP(ctx)[34], 4, 32, 0));"),
    (
        0xEEFF_1BEF,
        "vcvt.u32.f64 d17, d17, #1",
        "vfpv3",
        "{ uint32_t v = s32_to_fixed(s32_vfp_d(ctx, 17), 1, 32, 1); S32_VFP(ctx)[34] = v; S32_VFP(ctx)[35] = 0u; }",
    ),
    (0xEEBD_0A60, "vcvtr.s32.f32 s0, s1", "vfpv3", "vfp0_ = s32_to_int((double)vfp_from_s(vfp1_), s32_fpscr_mode(fpscr_), 1);"),
    (0xEEBC_0B61, "vcvtr.u32.f64 s0, d17", "vfpv3", "vfp0_ = s32_to_int(s32_vfp_d(ctx, 17), s32_fpscr_mode(fpscr_), 0);"),
    (0xEEB6_0AE0, "vrintz.f32 s0, s1", "vfpv3", "vfp0_ = vfp_to_s(ctx, (float)(s32_round((double)vfp_from_s(vfp1_), 3)));"),
    (0xEEF6_0B61, "vrintr.f64 d16, d17", "vfpv3", "s32_vfp_set_d(ctx, 16, fpscr_, s32_round(s32_vfp_d(ctx, 17), s32_fpscr_mode(fpscr_)));"),
    (0xEEB7_0A60, "vrintx.f32 s0, s1", "vfpv3", "vfp0_ = vfp_to_s(ctx, (float)(s32_round((double)vfp_from_s(vfp1_), s32_fpscr_mode(fpscr_))));"),
    (0xFE30_0A81, "vselgt.f32 s0, s1, s2", "fp-armv8", "vfp0_ = (!flag_z_ && flag_n_ == flag_v_) ? vfp1_ : vfp2_;"),
    (
        0xFE41_0BA2,
        "vseleq.f64 d16, d17, d18",
        "fp-armv8",
        "S32_VFP(ctx)[32] = (flag_z_) ? S32_VFP(ctx)[34] : S32_VFP(ctx)[36]; S32_VFP(ctx)[33] = (flag_z_) ? S32_VFP(ctx)[35] : S32_VFP(ctx)[37];",
    ),
    (0xFE20_0A81, "vselge.f32 s0, s1, s2", "fp-armv8", "vfp0_ = (flag_n_ == flag_v_) ? vfp1_ : vfp2_;"),
    (0xFE10_0A81, "vselvs.f32 s0, s1, s2", "fp-armv8", "vfp0_ = (flag_v_) ? vfp1_ : vfp2_;"),
    (0xFE80_0A81, "vmaxnm.f32 s0, s1, s2", "fp-armv8", "vfp0_ = s32_maxnm_s(vfp1_, vfp2_, 0);"),
    (0xFEC1_0BE2, "vminnm.f64 d16, d17, d18", "fp-armv8", "s32_vfp_set_d(ctx, 16, fpscr_, s32_maxnm(s32_vfp_d(ctx, 17), s32_vfp_d(ctx, 18), 1));"),
    (0xFEB8_0A60, "vrinta.f32 s0, s1", "fp-armv8", "(float)(s32_round((double)vfp_from_s(vfp1_), 4))"),
    (0xFEF9_0B61, "vrintn.f64 d16, d17", "fp-armv8", "s32_vfp_set_d(ctx, 16, fpscr_, s32_round(s32_vfp_d(ctx, 17), 0));"),
    (0xFEBA_0A60, "vrintp.f32 s0, s1", "fp-armv8", "(float)(s32_round((double)vfp_from_s(vfp1_), 1))"),
    (0xFEBB_0A60, "vrintm.f32 s0, s1", "fp-armv8", "(float)(s32_round((double)vfp_from_s(vfp1_), 2))"),
    (0xFEBC_0AE0, "vcvta.s32.f32 s0, s1", "fp-armv8", "vfp0_ = s32_to_int((double)vfp_from_s(vfp1_), 4, 1);"),
    (0xFEBD_0B61, "vcvtn.u32.f64 s0, d17", "fp-armv8", "vfp0_ = s32_to_int(s32_vfp_d(ctx, 17), 0, 0);"),
    (0xFEBE_0AE0, "vcvtp.s32.f32 s0, s1", "fp-armv8", "vfp0_ = s32_to_int((double)vfp_from_s(vfp1_), 1, 1);"),
    (0xFEBF_0AE0, "vcvtm.s32.f32 s0, s1", "fp-armv8", "vfp0_ = s32_to_int((double)vfp_from_s(vfp1_), 2, 1);"),
    (
        0xEEE5_4A25,
        "vfma.f32 s9, s10, s11",
        "vfpv4 fused",
        "float n = vfp_from_s(vfp10_), m = vfp_from_s(vfp11_), acc = vfp_from_s(vfp9_); vfp9_ = vfp_to_s(ctx, fmaf(n, m, acc));",
    ),
    (0xEED1_4BA2, "vfnms.f64 d20, d17, d18", "vfpv4 fused", "s32_vfp_set_d(ctx, 20, fpscr_, fma(n, m, -acc));"),
    (0xEEF0_0BE1, "vabs.f64 d16, d17", "vfp d16-d31", "high = S32_VFP(ctx)[35] & 0x7FFFFFFFu; S32_VFP(ctx)[32] = low; S32_VFP(ctx)[33] = high;"),
    (0xEEF1_0B61, "vneg.f64 d16, d17", "vfp d16-d31", "high = S32_VFP(ctx)[35] ^ 0x80000000u;"),
    (0xEEF1_0BE1, "vsqrt.f64 d16, d17", "vfp d16-d31", "double v = s32_vfp_d(ctx, 17); s32_vfp_set_d(ctx, 16, fpscr_, sqrt(v));"),
    (0xEEF4_0B61, "vcmp.f64 d16, d17", "vfp d16-d31", "vfp_compare(ctx, s32_vfp_d(ctx, 16), s32_vfp_d(ctx, 17));"),
    (0xEEB7_0BE1, "vcvt.f32.f64 s0, d17", "vfp d16-d31", "vfp0_ = vfp_to_s(ctx, (float)s32_vfp_d(ctx, 17));"),
    (0xEEF7_1AC0, "vcvt.f64.f32 d17, s0", "vfp d16-d31", "s32_vfp_set_d(ctx, 17, fpscr_, (double)vfp_from_s(vfp0_));"),
    (0xF5D0_F000, "pld [r0]", "hint", ""),
    (0xF590_F004, "pldw [r0, #4]", "hint", ""),
    (0xF4D0_F000, "pli [r0]", "hint", ""),
    // NEON is lowered since A32-W4 (tests/neon.rs has its goldens), never dropped (the 3DS lowering drops vld1/vst1
    // as a "pld")
    (0xF420_0A0F, "vld1.8 {d0, d1}, [r0]", "neon", "const uint8_t *span = mem_read_span(ctx, p, 16u);"),
    (0xF441_078D, "vst1.32 {d16}, [r1]!", "neon", "reg1_ = p + 8u;"),
    (0xF222_0844, "vadd.i32 q0, q1, q2", "neon", "s32n_int(S32N_ADD, 32, 0, n0, m0, &qc)"),
    (0xEEA0_0B10, "vdup.32 q0, r0", "neon", "uint32_t v = reg0_; vfp0_ = v; vfp1_ = v; vfp2_ = v; vfp3_ = v;"),
    (0xEE00_0B70, "vmov.16 d0[1], r0", "neon", "vfp0_ = (vfp0_ & 0x0000FFFFu) | ((reg0_ & 0xFFFFu) << 16);"),
    (0xF3B0_0302, "aese.8 q0, q1", "crypto", "s32n_aes(S32N_AESE, d0, d1, m0, m1).lo"),
];

#[test]
fn each_encoding_has_its_class_and_its_c() {
    for &(op, mnemonic, class, c) in GOLDEN {
        assert_eq!(census::class(op), class, "{op:08X} {mnemonic}");
        let lowered = lowered(op);
        assert!(lowered.contains(c), "{op:08X} {mnemonic}: {lowered}");
        assert!(!lowered.contains("INTERPRET("), "{op:08X} {mnemonic}: {lowered}");
    }
}

/// what the 3DS lowering reads wrong (silently) and Switch32 reads right; the Ctr side stays as it was
#[test]
fn the_silent_3ds_misreads_are_read_right_under_switch32() {
    // movw r0, #0x1234: the 3DS lowering takes it for mrs (the flags into r0)
    assert!(lowered_for(0xE301_0234, Target::Ctr).contains("((uint32_t)flag_n_ << 31)"));
    assert!(lowered(0xE301_0234).contains("reg0_ = 0x1234u;"));
    // vadd.f64 d16, d17, d18: masked to d0-d15 on the 3DS
    assert!(lowered_for(0xEE71_0BA2, Target::Ctr).contains("vfp_from_d(vfp2_, vfp3_)"));
    assert!(lowered(0xEE71_0BA2).contains("s32_vfp_d(ctx, 17)"));
    // lda r1, [r2]: an ldrex there (it sets the monitor)
    assert!(lowered_for(0xE192_1C9F, Target::Ctr).contains("ctx->exclusive = 1"));
    assert!(!lowered(0xE192_1C9F).contains("exclusive"));
    // svc 0x28: GetSystemTick's fast path on the 3DS, ReturnFromException on Horizon
    assert!(lowered_for(0xEF00_0028, Target::Ctr).contains("SVC_TICK("));
    assert!(lowered(0xEF00_0028).contains("SVC32(0x00100004u, 0x28u);"));
    // vld1: dropped on the 3DS as if a pld
    assert!(!lowered_for(0xF420_0A0F, Target::Ctr).contains("INTERPRET("));
    // vmov.32 d17[0], r0 (bit 7 the bank, 0xEE210B90's [1] w/ bit 21 clear): the 3DS reads it as vmov s3, r0
    assert!(lowered_for(0xEE01_0B90, Target::Ctr).contains("vfp3_ = reg0_;"));
    assert!(lowered(0xEE01_0B90).contains("S32_VFP(ctx)[34] = reg0_;"));
    assert!(lowered_for(0xEE21_0B90, Target::Ctr).contains("INTERPRET("));
    // dmb ish: nothing on the 3DS, a fence here
    assert!(!lowered_for(0xF57F_F05B, Target::Ctr).contains("FENCE"));
}

/// sdiv's bits 15:12 are 1111: the 3DS decoder takes the media space for loads, so it is an `ldr pc` ending the
/// block there; under Switch32 the code after a division is in the same func
#[test]
fn a_division_does_not_end_a_block() {
    // sdiv r0, r1, r2; add r0, r0, #1; bx lr
    let words = [0xE710_F211, 0xE280_0001, BX_LR];
    let instructions = |target| {
        let analysis = discover::analyze_for(&program(&words, &[0]), target);
        analysis.functions[&BASE].instructions.len()
    };
    assert_eq!(instructions(Target::Switch32), 3);
    assert_eq!(instructions(Target::Ctr), 1);
}

#[test]
fn switch32_code_includes_switch32_h() {
    let files = generate(&program(&[0xE301_0234, BX_LR], &[0]), Target::Switch32);
    assert_eq!(files["switch32.h"], translator3ds::abi::SWITCH32_HEADER);
    assert!(files["code_00100000.c"].starts_with("#include \"switch32.h\"\n"));
    let ctr = generate(&program(&[0xE301_0234, BX_LR], &[0]), Target::Ctr);
    assert!(!ctr.contains_key("switch32.h"));
    assert!(ctr["code_00100000.c"].starts_with("#include \"recomp.h\"\n"));
}

/// the semantic programs (clang-assembled), each a func ending in bx lr, at these offsets from BASE
const PROGRAMS: &[u32] = &[
    // 0x00 movw r0, #0x1234; movt r0, #0x5678; movw r1, #0xbeef; bx lr
    0xE3010234, 0xE3450678, 0xE30B1EEF, BX_LR,
    // 0x10 bfc r1, #4, #8; bfi r2, r3, #8, #4; ubfx r4, r5, #3, #5; sbfx r6, r5, #3, #5; ubfx r7, r5, #0, #32;
    //      mls r0, r8, r9, r10; bx lr
    0xE7CB121F, 0xE7CB2413, 0xE7E441D5, 0xE7A461D5, 0xE7FF7055, 0xE060A998, BX_LR,
    // 0x2C sdiv r0, r1, r2; sdiv r3, r1, r4; sdiv r5, r6, r7; udiv r8, r1, r2; udiv r9, r1, r4; bx lr
    0xE710F211, 0xE713F411, 0xE715F716, 0xE738F211, 0xE739F411, BX_LR,
    // 0x44 crc32w r0, r0, r1; crc32w r0, r0, r2; crc32b r0, r0, r3; mvn r0, r0;
    //      crc32cw r4, r4, r1; crc32cw r4, r4, r2; crc32cb r4, r4, r3; mvn r4, r4; bx lr
    0xE1400041, 0xE1400042, 0xE1000043, 0xE1E00000, 0xE1444241, 0xE1444242, 0xE1044243, 0xE1E04004, BX_LR,
    // 0x68 stl r1, [r0]; lda r2, [r0]; stlb r3, [r0]; ldab r4, [r0]; ldrex r5, [r0]; strex r6, r7, [r0]; clrex;
    //      strex r8, r1, [r0]; ldaexd r10, r11, [r12]; stlexd r9, r2, r3, [r12]; dmb ish; CP15DMB; bx lr
    0xE180FC91, 0xE1902C9F, 0xE1C0FC93, 0xE1D04C9F, 0xE1905F9F, 0xE1806F97, 0xF57FF01F, 0xE1808F91, 0xE1BCAE9F,
    0xE1AC9E92, 0xF57FF05B, 0xEE070FBA, BX_LR,
    // 0x9C mrc TPIDRURO r0; mcr TPIDRURW r1; mrc TPIDRURW r2; mrc CNTFRQ r3; mrrc p15,0,r4,r5,c14;
    //      mrrc p15,1,r6,r7,c14; svc #0x25; bx lr
    0xEE1D0F70, 0xEE0D1F50, 0xEE1D2F50, 0xEE1E3F10, 0xEC554F0E, 0xEC576F1E, 0xEF000025, BX_LR,
    // 0xBC mov r0, #7; udf #0; mov r0, #8; bx lr
    0xE3A00007, 0xE7F000F0, 0xE3A00008, BX_LR,
    // 0xCC mcr p14, 0, r0, c0, c0, 0; bx lr
    0xEE000E10, BX_LR,
    // 0xD4 vmov.f32 s0, #1.0; vmov.f64 d17, #-2.5; vmov.f64 d18, #0.5; vadd.f64 d16, d17, d18; vmov r0, r1, d16;
    //      vmov.32 d19[1], r2; vmov.32 r3, d17[1]; vstr d16, [r4]; vldr d20, [r4]; vmov r5, r6, d20;
    //      vabs.f64 d21, d17; vmov r7, r8, d21; bx lr
    0xEEB70A00, 0xEEF81B04, 0xEEF62B00, 0xEE710BA2, 0xEC510B30, 0xEE232B90, 0xEE313B90, 0xEDC40B00, 0xEDD44B00,
    0xEC565B34, 0xEEF05BE1, 0xEC587B35, BX_LR,
    // 0x108 vcvt.s32.f32 s0, s0, #16; vcvt.f32.u16 s1, s1, #8; vcvtr.s32.f32 s2, s3; vcvtr.s32.f64 s4, d17;
    //       vrintz.f32 s5, s6; vrinta.f32 s7, s8; vrintn.f64 d18, d19; vrintp.f32 s9, s6; vrintm.f32 s10, s11;
    //       vcvta.s32.f32 s12, s8; vcvtn.u32.f64 s13, d19; vcvtm.s32.f32 s14, s11; vcvt.f64.s32 d20, d20, #4;
    //       vcvt.u32.f64 d21, d21, #1; bx lr
    0xEEBE0AC8, 0xEEFB0A44, 0xEEBD1A61, 0xEEBD2B61, 0xEEF62AC3, 0xFEF83A44, 0xFEF92B63, 0xFEFA4A43, 0xFEBB5A65,
    0xFEBC6AC4, 0xFEFD6B63, 0xFEBF7AE5, 0xEEFA4BCE, 0xEEFF5BEF, BX_LR,
    // 0x144 cmp r0, r1; vselgt.f32 s0, s1, s2; vseleq.f64 d16, d17, d18; vmaxnm.f32 s3, s4, s5;
    //       vminnm.f32 s6, s7, s8; vmaxnm.f64 d19, d17, d18; vfma.f32 s9, s10, s11; vfnms.f64 d20, d17, d18; bx lr
    0xE1500001, 0xFE300A81, 0xFE410BA2, 0xFEC21A22, 0xFE833AC4, 0xFEC13BA2, 0xEEE54A25, 0xEED14BA2, BX_LR,
    // 0x168 vadd.i32 d0, d1, d2; bx lr
    0xF2210802, BX_LR,
    // 0x170 vrintn.f32 s0, s1; vrinta.f32 s2, s3; vrintr.f64 d16, d17; vcvtr.s32.f32 s4, s1; bx lr
    // (rounding to zero keeps the sign: the oracle found -0.3 coming back +0)
    0xFEB90A60, 0xFEB81A61, 0xEEF60B61, 0xEEBD2A60, BX_LR,
    // 0x184 vmaxnm.f32 s0, s1, s2; vmaxnm.f64 d16, d17, d18; bx lr
    // (a signalling NaN wins, quieted: the oracle found the number coming back)
    0xFE800A81, 0xFEC10BA2, BX_LR,
];

const ENTRIES: &[u32] = &[0x00, 0x10, 0x2C, 0x44, 0x68, 0x9C, 0xBC, 0xCC, 0xD4, 0x108, 0x144, 0x168, 0x170, 0x184];

/// the host and the checks: guest memory 0x10000-0x1FFFF on directly reachable pages, the Switch32 hooks
/// recording what they're asked, every case set up, run and checked against what ARMv8 computes
const HARNESS: &str = r#"#include "switch32.h"
#include "functions.h"
#include <stdio.h>

static uint8_t memory[0x10000];
static uint8_t *pages[1u << 20];
static uint32_t vfp[64], fpscr;
static Switch32 s;
static int failures, svcs, undefineds, interprets;
static uint32_t last_svc, svc_r0, svc_r15, last_undefined, last_undefined_at, last_interpret;

static void off_page(uint32_t a) { printf("FAIL host access at %08x\n", a); failures++; }
static uint8_t r8(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static uint16_t r16(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static uint32_t r32(Context *c, uint32_t a) { (void)c; off_page(a); return 0; }
static void w8(Context *c, uint32_t a, uint8_t v) { (void)c; (void)v; off_page(a); }
static void w16(Context *c, uint32_t a, uint16_t v) { (void)c; (void)v; off_page(a); }
static void w32(Context *c, uint32_t a, uint32_t v) { (void)c; (void)v; off_page(a); }
static void interpret(Context *c, uint32_t at, uint32_t op) { (void)c; (void)at; interprets++; last_interpret = op; }
static Code lookup(Context *c, uint32_t a) { (void)c; (void)a; return 0; }
static void svc3ds(Context *c, uint32_t n) { (void)c; printf("FAIL the 3DS svc hook ran for %x\n", n); failures++; }
static void svc32(Context *c, uint32_t n) { svcs++; last_svc = n; svc_r0 = c->r[0]; svc_r15 = c->r[15]; c->r[0] = 0x1000u + n; }
static uint64_t counter(Context *c) { (void)c; return 0x1122334455667788ull; }
static void undefined(Context *c, uint32_t at, uint32_t op) { (void)c; undefineds++; last_undefined = op; last_undefined_at = at; }
static const Host host = {r8, r16, r32, w8, w16, w32, interpret, lookup, svc3ds};
static const Switch32Host host32 = {svc32, counter, undefined};

static void reset(void) {
    memset(&s, 0, sizeof s);
    memset(vfp, 0, sizeof vfp);
    memset(memory, 0, sizeof memory);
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
static uint32_t run(Code code, uint32_t entry) { s.ctx.r[15] = entry; return code(&s.ctx); }
static void check(const char *what, uint64_t got, uint64_t want) {
    if (got != want) { printf("FAIL %s: %llx, want %llx\n", what, (unsigned long long)got, (unsigned long long)want); failures++; }
}
static uint32_t *word(uint32_t a) { return (uint32_t *)(memory + (a - 0x10000u)); }
static uint32_t bits(float f) { uint32_t b; memcpy(&b, &f, 4); return b; }
static void set_d(int d, uint64_t b) { vfp[2 * d] = (uint32_t)b; vfp[2 * d + 1] = (uint32_t)(b >> 32); }
static uint64_t d_of(int d) { return vfp[2 * d] | (uint64_t)vfp[2 * d + 1] << 32; }

int main(void) {
    for (int i = 0; i < 16; i++) pages[0x10 + i] = memory + i * 4096;

    reset();
    check("movw/movt return", run(f_00100000, 0x00100000u), 0x00200000u);
    check("movw+movt", s.ctx.r[0], 0x56781234u);
    check("movw", s.ctx.r[1], 0xBEEFu);

    reset();
    s.ctx.r[1] = 0xFFFFFFFFu; s.ctx.r[3] = 0xABu; s.ctx.r[5] = 0xF8u; s.ctx.r[8] = 3; s.ctx.r[9] = 4; s.ctx.r[10] = 20;
    run(f_00100010, 0x00100010u);
    check("bfc", s.ctx.r[1], 0xFFFFF00Fu);
    check("bfi", s.ctx.r[2], 0x00000B00u);
    check("ubfx", s.ctx.r[4], 0x1Fu);
    check("sbfx", s.ctx.r[6], 0xFFFFFFFFu);
    check("ubfx 32", s.ctx.r[7], 0xF8u);
    check("mls", s.ctx.r[0], 8);

    reset();
    s.ctx.r[1] = 0xFFFFFFF9u; s.ctx.r[2] = 2; s.ctx.r[4] = 0; s.ctx.r[6] = 0x80000000u; s.ctx.r[7] = 0xFFFFFFFFu;
    run(f_0010002C, 0x0010002Cu);
    check("sdiv", s.ctx.r[0], 0xFFFFFFFDu);
    check("sdiv by 0", s.ctx.r[3], 0);
    check("sdiv INT_MIN by -1", s.ctx.r[5], 0x80000000u);
    check("udiv", s.ctx.r[8], 0x7FFFFFFCu);
    check("udiv by 0", s.ctx.r[9], 0);

    reset();
    s.ctx.r[0] = 0xFFFFFFFFu; s.ctx.r[4] = 0xFFFFFFFFu;
    s.ctx.r[1] = 0x34333231u; s.ctx.r[2] = 0x38373635u; s.ctx.r[3] = 0x39u;
    run(f_00100044, 0x00100044u);
    check("crc32 of 123456789", s.ctx.r[0], 0xCBF43926u);
    check("crc32c of 123456789", s.ctx.r[4], 0xE3069283u);

    reset();
    s.ctx.r[0] = 0x10000u; s.ctx.r[1] = 0xAABBCCDDu; s.ctx.r[3] = 0x11u; s.ctx.r[7] = 0x22222222u; s.ctx.r[12] = 0x10010u;
    *word(0x10010) = 0x01020304u; *word(0x10014) = 0x05060708u;
    run(f_00100068, 0x00100068u);
    check("lda after stl", s.ctx.r[2], 0xAABBCCDDu);
    check("ldab after stlb", s.ctx.r[4], 0x11u);
    check("ldrex", s.ctx.r[5], 0xAABBCC11u);
    check("strex at the monitor", s.ctx.r[6], 0);
    check("strex after clrex", s.ctx.r[8], 1);
    check("the store that went thru", *word(0x10000), 0x22222222u);
    check("ldaexd low", s.ctx.r[10], 0x01020304u);
    check("ldaexd high", s.ctx.r[11], 0x05060708u);
    check("stlexd", s.ctx.r[9], 0);
    check("stlexd low", *word(0x10010), 0xAABBCCDDu);
    check("stlexd high", *word(0x10014), 0x11u);
    check("monitor open after", s.ctx.exclusive, 0);

    reset();
    s.ctx.tls = 0x0ABC0000u; s.ctx.r[1] = 0x12345678u;
    check("svc return", run(f_0010009C, 0x0010009Cu), 0x00200000u);
    check("TPIDRURO (the svc hook saw r0 synced)", svc_r0, 0x0ABC0000u);
    check("TPIDRURW", s.ctx.r[2], 0x12345678u);
    check("TPIDRURW kept", s.tpidrurw, 0x12345678u);
    check("CNTFRQ", s.ctx.r[3], 19200000u);
    check("CNTPCT low", s.ctx.r[4], 0x55667788u);
    check("CNTPCT high", s.ctx.r[5], 0x11223344u);
    check("CNTVCT low", s.ctx.r[6], 0x55667788u);
    check("CNTVCT high", s.ctx.r[7], 0x11223344u);
    check("svc count", svcs, 1);
    check("svc number", last_svc, 0x25u);
    check("svc r15 is the addr after it", svc_r15, 0x001000B8u);
    check("svc result", s.ctx.r[0], 0x1025u);

    reset();
    check("udf stops", run(f_001000BC, 0x001000BCu), RECOMP_STOPPED);
    check("udf r15", s.ctx.r[15], 0x001000C0u);
    check("udf code before it ran", s.ctx.r[0], 7);
    check("udf told", last_undefined, 0xE7F000F0u);
    check("udf at", last_undefined_at, 0x001000C0u);
    check("udf exit", s.ctx.exit, EXIT_UNWIND);

    reset();
    check("absent coprocessor stops", run(f_001000CC, 0x001000CCu), RECOMP_STOPPED);
    check("absent coprocessor told", last_undefined, 0xEE000E10u);

    reset();
    s.ctx.r[2] = 0xDEADBEEFu; s.ctx.r[4] = 0x10020u;
    run(f_001000D4, 0x001000D4u);
    check("vmov.f32 #1.0", vfp[0], 0x3F800000u);
    check("vmov.f64 d17 #-2.5", d_of(17), 0xC004000000000000ull);
    check("vadd.f64 d16", d_of(16), 0xC000000000000000ull);
    check("vmov r0, r1, d16", (uint64_t)s.ctx.r[1] << 32 | s.ctx.r[0], 0xC000000000000000ull);
    check("vmov.32 d19[1]", vfp[39], 0xDEADBEEFu);
    check("vmov.32 r3, d17[1]", s.ctx.r[3], 0xC0040000u);
    check("vstr d16", (uint64_t)*word(0x10024) << 32 | *word(0x10020), 0xC000000000000000ull);
    check("vldr d20", (uint64_t)s.ctx.r[6] << 32 | s.ctx.r[5], 0xC000000000000000ull);
    check("vabs.f64 d21", (uint64_t)s.ctx.r[8] << 32 | s.ctx.r[7], 0x4004000000000000ull);
    check("s1-s31 untouched by d16-d31", vfp[1] | vfp[2] | vfp[31], 0);

    reset();
    fpscr = 2u << 22; /* RMode toward -inf, for vcvtr and vrintr */
    vfp[0] = bits(1.5f); vfp[1] = 0x180u; vfp[3] = bits(2.5f); set_d(17, 0xC004000000000000ull);
    vfp[6] = bits(2.7f); vfp[8] = bits(2.5f); set_d(19, 0x4004000000000000ull); vfp[11] = bits(-2.1f);
    set_d(20, 40); set_d(21, 0x400A000000000000ull);
    run(f_00100108, 0x00100108u);
    check("vcvt.s32.f32 #16", vfp[0], 0x18000u);
    check("vcvt.f32.u16 #8", vfp[1], bits(1.5f));
    check("vcvtr.s32.f32 toward -inf", vfp[2], 2);
    check("vcvtr.s32.f64 toward -inf", vfp[4], 0xFFFFFFFDu);
    check("vrintz", vfp[5], bits(2.0f));
    check("vrinta", vfp[7], bits(3.0f));
    check("vrintn.f64", d_of(18), 0x4000000000000000ull);
    check("vrintp", vfp[9], bits(3.0f));
    check("vrintm", vfp[10], bits(-3.0f));
    check("vcvta", vfp[12], 3);
    check("vcvtn.u32.f64", vfp[13], 2);
    check("vcvtm", vfp[14], 0xFFFFFFFDu);
    check("vcvt.f64.s32 #4", d_of(20), 0x4004000000000000ull);
    check("vcvt.u32.f64 #1", d_of(21), 6);

    reset();
    s.ctx.r[0] = 5; s.ctx.r[1] = 3;
    vfp[1] = bits(1.0f); vfp[2] = bits(2.0f); set_d(17, 0x3FF8000000000000ull); set_d(18, 0x3FD0000000000000ull);
    vfp[4] = bits(1.0f); vfp[5] = 0x7FC00000u; vfp[7] = 0x80000000u; vfp[8] = 0;
    vfp[9] = bits(1.0f); vfp[10] = bits(2.0f); vfp[11] = bits(3.0f); set_d(20, 0x3FF0000000000000ull);
    run(f_00100144, 0x00100144u);
    check("vselgt", vfp[0], bits(1.0f));
    check("vseleq (ne)", d_of(16), 0x3FD0000000000000ull);
    check("vmaxnm with a NaN", vfp[3], bits(1.0f));
    check("vminnm -0, +0", vfp[6], 0x80000000u);
    check("vmaxnm.f64", d_of(19), 0x3FF8000000000000ull);
    check("vfma", vfp[9], bits(7.0f));
    check("vfnms.f64", d_of(20), 0xBFE4000000000000ull);

    reset();
    set_d(1, 0x0000000500000007ull); set_d(2, 0xFFFFFFFF00000003ull);
    run(f_00100168, 0x00100168u);
    check("neon lowered, not interpreted", interprets, 0);
    check("vadd.i32 d0", d_of(0), 0x000000040000000Aull);

    reset();
    vfp[1] = bits(-0.3f); vfp[3] = bits(-0.3f); set_d(17, 0xBFD3333333333333ull); /* -0.3 */
    run(f_00100170, 0x00100170u);
    check("vrintn -0.3", vfp[0], 0x80000000u);
    check("vrinta -0.3", vfp[2], 0x80000000u);
    check("vrintr.f64 -0.3", d_of(16), 0x8000000000000000ull);
    check("vcvtr -0.3", vfp[4], 0);

    reset();
    vfp[1] = bits(1.0f); vfp[2] = 0x7FA00000u; set_d(17, 0x3FF0000000000000ull); set_d(18, 0x7FF4000000000000ull);
    run(f_00100184, 0x00100184u);
    check("vmaxnm.f32 with a signalling NaN", vfp[0], 0x7FE00000u);
    check("vmaxnm.f64 with a signalling NaN", d_of(16), 0x7FFC000000000000ull);

    printf(failures ? "FAILURES %d\n" : "ALL OK\n", failures);
    return failures != 0;
}
"#;

#[test]
fn the_lowered_c_computes_what_armv8_does() {
    let program = program(PROGRAMS, ENTRIES);
    let analysis = discover::analyze_for(&program, Target::Switch32);
    for entry in ENTRIES {
        assert!(analysis.functions.contains_key(&(BASE + entry)), "a func at +{entry:#x}");
    }
    let units = [Unit { module: None, program: &program, analysis: &analysis }];
    let files: BTreeMap<String, String> = codegen::generate_for(&units, &[], Target::Switch32).into_iter().collect();
    let code = &files["code_00100000.c"];
    assert_eq!(code.matches("INTERPRET(").count(), 0, "the NEON add is lowered too (A32-W4)");
    if std::env::var_os("NXRS_3DS_CC_TESTS").is_none() {
        return;
    }
    let Some(compiler) = translator3ds::compile::Compiler::find() else {
        eprintln!("skipping the semantic run: there is no C compiler");
        return;
    };
    let dir = std::env::temp_dir().join(format!("nxrs-switch32-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in &files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    std::fs::write(dir.join("harness.c"), HARNESS).unwrap();
    let exe = dir.join("harness.exe");
    let built = std::process::Command::new(&compiler.program)
        .args(&compiler.leading)
        .current_dir(&dir)
        .args(["-O1", "-o"])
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
