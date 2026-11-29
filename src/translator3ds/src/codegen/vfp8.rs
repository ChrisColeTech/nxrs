//! lowers what VFPv3 and FP-ARMv8 add to VFPv2 for `Target::Switch32` (A32-W2): VMOV immediate, fixed-point VCVT,
//! VCVTR (fpscr's rounding), VRINT{Z,R,X} in the conditional space; VSEL, VMAXNM/VMINNM, VRINT{A,N,P,M} and
//! VCVT{A,N,P,M} in the cond 0xF space. Anything else goes back (None) to vfp.rs, which has d16-d31 too

use std::fmt::Write;

use super::Scope;
use super::vfp::{dreg, get, set, sreg, word};

macro_rules! emit {
    ($out:expr, $($arg:tt)*) => {
        writeln!($out, $($arg)*).unwrap()
    };
}

/// the reg a field and its extra bit name, a double's or a single's
fn register(double: bool, field: u32, extra: bool) -> u32 {
    if double { dreg(field, extra) } else { sreg(field, extra) }
}

/// a value of either size as a double, a single widened (exactly)
fn wide_value(scope: &Scope, double: bool, register: u32) -> String {
    if double { get(scope, true, register) } else { format!("(double){}", get(scope, false, register)) }
}

/// sets the reg from a double expression, a single narrowed once
fn set_from_double(scope: &Scope, double: bool, register: u32, value: &str) -> String {
    if double { set(scope, true, register, value) } else { set(scope, false, register, &format!("(float)({value})")) }
}

/// the immediate VMOV's 8 bits expanded to a single's or a double's bits (VFPExpandImm)
pub(super) fn expand_immediate(imm8: u32, double: bool) -> u64 {
    let (sign, b6, top, fraction) = ((imm8 >> 7) as u64, ((imm8 >> 6) & 1) as u64, ((imm8 >> 4) & 3) as u64, (imm8 & 0xF) as u64);
    // the exponent: not b6, then b6 repeated (8 times for a double, 5 for a single), then bits 5:4
    let (repeat, width) = if double { (8, 11) } else { (5, 8) };
    let repeated = if b6 != 0 { (1u64 << repeat) - 1 } else { 0 };
    let exponent = ((b6 ^ 1) << (width - 1)) | (repeated << 2) | top;
    if double {
        sign << 63 | exponent << 52 | fraction << 48
    } else {
        sign << 31 | exponent << 23 | fraction << 19
    }
}

/// the cdp space of coprocessors 10 and 11, what VFPv3 and FP-ARMv8 add there
pub(super) fn data_processing(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    let double = (op >> 8) & 1 != 0;
    let (vd, d_bit) = ((op >> 12) & 0xF, op & (1 << 22) != 0);
    let (vm, m_bit) = (op & 0xF, op & (1 << 5) != 0);
    let rd = register(double, vd, d_bit);
    let rm = register(double, vm, m_bit);
    if op & 0x0FB0_0EF0 == 0x0EB0_0A00 {
        // vmov.f32/.f64 #imm
        let bits = expand_immediate(((op >> 12) & 0xF0) | (op & 0xF), double);
        if double {
            emit!(out, "    {} = 0x{:08X}u; {} = 0x{:08X}u;", word(scope, 2 * rd), bits as u32, word(scope, 2 * rd + 1), bits >> 32);
        } else {
            emit!(out, "    {} = 0x{bits:08X}u;", word(scope, rd));
        }
        return Some(true);
    }
    if matches!((op >> 20) & 0b1011, 0b1001 | 0b1010) {
        // vfnms, vfnma (opc1 1x01) and vfma, vfms (1x10): fused, one rounding; bit 6 negates n*m for vfms and
        // vfnma, and the vfn forms negate d too
        let rn = register(double, (op >> 16) & 0xF, op & (1 << 7) != 0);
        let negate_product = if op & (1 << 6) != 0 { "-" } else { "" };
        let negate_sum = if (op >> 20) & 0b1011 == 0b1001 { "-" } else { "" };
        let (fused, kind) = if double { ("fma", "double") } else { ("fmaf", "float") };
        let body = format!(
            "{kind} n = {}, m = {}, acc = {}; {}",
            get(scope, double, rn),
            get(scope, double, rm),
            get(scope, double, rd),
            set(scope, double, rd, &format!("{fused}({negate_product}n, m, {negate_sum}acc)"))
        );
        emit!(out, "    {{ {body} }}");
        return Some(true);
    }
    // the rest are the two-operand forms (opc1 1x11, bit 6 set)
    if op & 0x0FB0_0E50 != 0x0EB0_0A40 {
        return None;
    }
    let top = op & (1 << 7) != 0;
    let fpscr_mode = "s32_fpscr_mode(*ctx->fpscr)";
    match ((op >> 16) & 0xF, top) {
        // vrintz (toward zero), vrintr (fpscr's mode), vrintx (fpscr's mode, inexact not kept)
        (0b0110, _) | (0b0111, false) => {
            let mode = if (op >> 16) & 1 == 0 && top { "3" } else { fpscr_mode };
            let value = format!("s32_round({}, {mode})", wide_value(scope, double, rm));
            emit!(out, "    {}", set_from_double(scope, double, rd, &value));
            Some(true)
        }
        // vcvtr to an int in fpscr's mode (vcvt toward zero is vfp.rs's)
        (0b1100 | 0b1101, false) => {
            let destination = sreg(vd, d_bit);
            let signed = (op >> 16) & 1;
            emit!(
                out,
                "    {} = s32_to_int({}, {fpscr_mode}, {signed});",
                word(scope, destination),
                wide_value(scope, double, rm)
            );
            Some(true)
        }
        // vcvt between floating and fixed point, in place in d: bit 18 to fixed, bit 16 unsigned, bit 7 32 bits
        (0b1010 | 0b1011 | 0b1110 | 0b1111, _) => {
            let size = if top { 32 } else { 16 };
            let immediate = ((op & 0xF) << 1) | ((op >> 5) & 1);
            if immediate > size {
                return Some(super::a32v8::undefined(out, scope, a, op));
            }
            let fraction = size - immediate;
            let unsigned = (op >> 16) & 1;
            let to_fixed = (op >> 18) & 1 != 0;
            let low = if double { word(scope, 2 * rd) } else { word(scope, rd) };
            if to_fixed {
                let value = format!("s32_to_fixed({}, {fraction}, {size}, {unsigned})", wide_value(scope, double, rd));
                if double {
                    let high = if unsigned != 0 { "0u".to_owned() } else { "(uint32_t)((int32_t)v >> 31)".to_owned() };
                    emit!(out, "    {{ uint32_t v = {value}; {low} = v; {} = {high}; }}", word(scope, 2 * rd + 1));
                } else {
                    emit!(out, "    {low} = {value};");
                }
            } else {
                let value = format!("s32_from_fixed({low}, {fraction}, {size}, {unsigned})");
                emit!(out, "    {}", set_from_double(scope, double, rd, &value));
            }
            Some(true)
        }
        _ => None,
    }
}

/// FP-ARMv8's cond 0xF encodings (coprocessor 10 or 11 field, bit 4 clear)
pub(super) fn armv8(out: &mut String, scope: &Scope, _a: u32, op: u32) -> Option<bool> {
    let double = (op >> 8) & 1 != 0;
    let rd = register(double, (op >> 12) & 0xF, op & (1 << 22) != 0);
    let rn = register(double, (op >> 16) & 0xF, op & (1 << 7) != 0);
    let rm = register(double, op & 0xF, op & (1 << 5) != 0);
    // the rounding mode bits 17:16 name, as switch32.h's s32_round numbers them: a, n, p, m
    let mode = [4, 0, 1, 2][((op >> 16) & 3) as usize];
    if op & 0xFF80_0E50 == 0xFE00_0A00 {
        // vsel{eq,vs,ge,gt}: a copy of n's or m's bits
        let condition = ["C_EQ", "C_VS", "C_GE", "C_GT"][((op >> 20) & 3) as usize];
        let words = if double { vec![(2 * rd, 2 * rn, 2 * rm), (2 * rd + 1, 2 * rn + 1, 2 * rm + 1)] } else { vec![(rd, rn, rm)] };
        let copies: Vec<String> = words
            .into_iter()
            .map(|(d, n, m)| format!("{} = {condition} ? {} : {};", word(scope, d), word(scope, n), word(scope, m)))
            .collect();
        emit!(out, "    {}", copies.join(" "));
        return Some(true);
    }
    if op & 0xFFB0_0E10 == 0xFE80_0A00 {
        // vmaxnm and vminnm (bit 6)
        let min = (op >> 6) & 1;
        if double {
            let value = format!("s32_maxnm({}, {}, {min})", get(scope, true, rn), get(scope, true, rm));
            emit!(out, "    {}", set(scope, true, rd, &value));
        } else {
            // on the bits: widening a signalling NaN to a double would quiet it (the result is one of the inputs)
            emit!(out, "    {} = s32_maxnm_s({}, {}, {min});", word(scope, rd), word(scope, rn), word(scope, rm));
        }
        return Some(true);
    }
    if op & 0xFFBC_0ED0 == 0xFEB8_0A40 {
        // vrinta, vrintn, vrintp, vrintm
        let value = format!("s32_round({}, {mode})", wide_value(scope, double, rm));
        emit!(out, "    {}", set_from_double(scope, double, rd, &value));
        return Some(true);
    }
    if op & 0xFFBC_0E50 == 0xFEBC_0A40 {
        // vcvta, vcvtn, vcvtp, vcvtm to a 32-bit int in a single, bit 7 signed
        let destination = sreg((op >> 12) & 0xF, op & (1 << 22) != 0);
        let signed = (op >> 7) & 1;
        let value = format!("s32_to_int({}, {mode}, {signed})", wide_value(scope, double, rm));
        emit!(out, "    {} = {value};", word(scope, destination));
        return Some(true);
    }
    None
}
