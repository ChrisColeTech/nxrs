//! Cached forms of the A32 words `scalar` handles by walking its decode
//! chain. Each keeps the word and goes straight to its operation; `scalar` is
//! the reference they are compared with, and any case they do not take (an
//! unmapped span, an unpredictable encoding) still runs there.
use super::decode::{Kind, Op};
use super::memory::{load, store};
use super::scalar::{self, shift};
use super::{Error, Flow, Memory, State};

/// Classify what the compact decoders left. `None` keeps the word in `scalar`.
pub(super) fn lower(word: u32) -> Option<Op> {
    use Kind::*;
    let cond = (word >> 28) as u8;
    if cond == 15 {
        return super::neon::lower(word);
    }
    let w = word & 0x0fff_ffff;
    let d = w >> 12 & 15;
    let n = w >> 16 & 15;
    let op = |kind| {
        Some(Op {
            kind,
            cond,
            d: d as u8,
            n: n as u8,
            arg: w,
        })
    };
    // The forms that read a register straight from the file cannot take PC:
    // the file holds it only on a word's first run. Those (UNPREDICTABLE)
    // encodings stay in `scalar`, which is given the PC.
    let (rm_pc, rs_pc) = (w & 15 == 15, w >> 8 & 15 == 15);
    if matches!(w >> 24, 12..=14) && w & 0xe00 == 0xa00 {
        if w == 0x0ef1_fa10 {
            return op(FlagsFromFpscr);
        }
        // Keep the whole word: an unsupported VFP word is reported with it.
        return Some(Op {
            kind: Vfp,
            cond,
            d: d as u8,
            n: n as u8,
            arg: word,
        });
    }
    if w >> 25 == 4 {
        return (w & 0x40_0000 == 0 && n != 15 && w & 0xffff != 0)
            .then(|| op(Block))
            .flatten();
    }
    // Media: each pattern is one `scalar` tests before its transfer fallback.
    if w >> 25 == 3 && w & 16 != 0 {
        if d == 15 || rm_pc {
            return None;
        }
        if w & 0x0fa0_0030 == 0x06a0_0010 {
            return op(Saturate);
        }
        if w & 0x0fa0_0070 == 0x07a0_0050 {
            return (31 - (w >> 16 & 31) >= (w >> 7 & 31))
                .then(|| op(BitField))
                .flatten();
        }
        if w & 0x0f80_03f0 == 0x0680_0070 && matches!(w >> 20 & 7, 2 | 3 | 6 | 7) {
            return op(Extend);
        }
        return None;
    }
    let pre = w & 0x100_0000 != 0;
    let writeback = w & 0x20_0000 != 0;
    if w >> 26 == 1 {
        let byte = w & 0x40_0000 != 0;
        if (writeback || !pre) && n == 15 || byte && d == 15 {
            return None;
        }
        return op(Single);
    }
    if w >> 26 != 0 || w == 0x0320_f000 || matches!(w >> 20, 0x30 | 0x34) {
        return None;
    }
    // Exclusive and acquire/release transfers: their own routine, directly.
    if w & 0x0f80_0cf0 == 0x0180_0c90 {
        return Some(Op {
            kind: Synchronise,
            cond,
            d: d as u8,
            n: n as u8,
            arg: word,
        });
    }
    if w & 0x0e00_0090 == 0x90 {
        let kind = w >> 5 & 3;
        let dual = w & 0x10_0000 == 0 && kind >= 2;
        if kind == 0 {
            // MUL/MLA/MLS and the long multiplies; `scalar`'s own guards.
            let short = w & 0x0fc0_00f0 == 0x90 || w & 0x0ff0_00f0 == 0x0060_0090;
            let long = w & 0x0f80_00f0 == 0x0080_0090 && d != 15;
            // `d` is the accumulator (MLA, MLS) or the low half.
            return ((short || long) && n != 15 && d != 15 && !rm_pc && !rs_pc)
                .then(|| op(Multiply))
                .flatten();
        }
        if d == 15 || dual && d >= 14 || (writeback || !pre) && n == 15 {
            return None;
        }
        return op(Half);
    }
    if w & 0x0fff_0ff0 == 0x016f_0f10 {
        return None;
    }
    if w & 0x0f90_0090 == 0x0100_0080 {
        // SMLAxy only; the other halfword multiplies keep their path.
        return (w >> 21 & 3 == 0 && n != 15 && d != 15 && !rm_pc && !rs_pc)
            .then(|| op(MlaHalf))
            .flatten();
    }
    let alu = w >> 21 & 15;
    let test = (8..12).contains(&alu);
    let shift_by_pc = w & 0x0200_0010 == 0x10 && rs_pc;
    if test && (w & 0x10_0000 == 0 || d != 0) || d == 15 || shift_by_pc {
        return None;
    }
    op(if w & 0x0200_0000 != 0 {
        AluImm
    } else if w & 16 == 0 {
        AluReg
    } else {
        AluShifted
    })
}

#[inline(always)]
fn reg(s: &State, i: usize, pc: u32) -> u32 {
    if i == 15 {
        pc.wrapping_add(8)
    } else {
        s.r[i]
    }
}

/// The sixteen data-processing operations with operand two already formed.
#[inline(always)]
fn alu(s: &mut State, w: u32, a: u32, b: u32, carry: bool) {
    let op = w >> 21 & 15;
    let add = |a: u32, b: u32, c: bool| {
        let wide = a as u64 + b as u64 + c as u64;
        let v = wide as u32;
        (v, wide >> 32 != 0, ((a ^ v) & (b ^ v)) >> 31 != 0)
    };
    let logical = |v: u32| (v, carry, s.v);
    let (v, c, overflow) = match op {
        0 | 8 => logical(a & b),
        1 | 9 => logical(a ^ b),
        2 | 10 => add(a, !b, true),
        3 => add(!a, b, true),
        4 | 11 => add(a, b, false),
        5 => add(a, b, s.c),
        6 => add(a, !b, s.c),
        7 => add(!a, b, s.c),
        12 => logical(a | b),
        13 => logical(b),
        14 => logical(a & !b),
        _ => logical(!b),
    };
    if w & 0x10_0000 != 0 {
        s.n = v >> 31 != 0;
        s.z = v == 0;
        s.c = c;
        s.v = overflow;
    }
    if !(8..12).contains(&op) {
        s.r[(w >> 12 & 15) as usize] = v;
    }
}

#[inline(always)]
pub(super) fn alu_imm(s: &mut State, w: u32, pc: u32) {
    let rot = w >> 8 & 15;
    let b = (w & 255).rotate_right(2 * rot);
    let carry = if rot == 0 { s.c } else { b >> 31 != 0 };
    let a = reg(s, (w >> 16 & 15) as usize, pc);
    alu(s, w, a, b, carry);
}

#[inline(always)]
pub(super) fn alu_reg(s: &mut State, w: u32, pc: u32) {
    let m = reg(s, (w & 15) as usize, pc);
    let (b, carry) = shift(m, w >> 5 & 3, w >> 7 & 31, false, s.c);
    let a = reg(s, (w >> 16 & 15) as usize, pc);
    alu(s, w, a, b, carry);
}

#[inline(always)]
pub(super) fn alu_shifted(s: &mut State, w: u32, pc: u32) {
    let m = reg(s, (w & 15) as usize, pc);
    let amount = s.r[(w >> 8 & 15) as usize] & 255;
    let (b, carry) = shift(m, w >> 5 & 3, amount, true, s.c);
    let a = reg(s, (w >> 16 & 15) as usize, pc);
    alu(s, w, a, b, carry);
}

/// LDR/STR{B} in every addressing mode.
pub(super) fn single(
    s: &mut State,
    mem: &mut impl Memory,
    w: u32,
    pc: u32,
) -> Result<Flow, Error> {
    let n = (w >> 16 & 15) as usize;
    let d = (w >> 12 & 15) as usize;
    let pre = w & 0x100_0000 != 0;
    let byte = w & 0x40_0000 != 0;
    let base = reg(s, n, pc);
    let off = if w & 0x200_0000 == 0 {
        w & 4095
    } else {
        shift(reg(s, (w & 15) as usize, pc), w >> 5 & 3, w >> 7 & 31, false, s.c).0
    };
    let moved = if w & 0x80_0000 != 0 {
        base.wrapping_add(off)
    } else {
        base.wrapping_sub(off)
    };
    let a = if pre { moved } else { base };
    let mut flow = Flow::Next;
    if w & 0x10_0000 != 0 {
        let v = if byte {
            load::<1>(mem, a)?[0] as u32
        } else {
            u32::from_le_bytes(load(mem, a)?)
        };
        if d == 15 {
            s.r[15] = v;
            flow = Flow::Branch;
        } else {
            s.r[d] = v;
        }
    } else if byte {
        store(mem, a, [s.r[d] as u8])?;
    } else {
        store(mem, a, reg(s, d, pc).to_le_bytes())?;
    }
    if !pre || w & 0x20_0000 != 0 {
        s.r[n] = moved;
    }
    Ok(flow)
}

/// LDRH/LDRSB/LDRSH/STRH/LDRD/STRD.
pub(super) fn half(s: &mut State, mem: &mut impl Memory, w: u32, pc: u32) -> Result<(), Error> {
    let n = (w >> 16 & 15) as usize;
    let d = (w >> 12 & 15) as usize;
    let pre = w & 0x100_0000 != 0;
    let base = reg(s, n, pc);
    let off = if w & 0x40_0000 != 0 {
        (w >> 4 & 240) | (w & 15)
    } else {
        reg(s, (w & 15) as usize, pc)
    };
    let moved = if w & 0x80_0000 != 0 {
        base.wrapping_add(off)
    } else {
        base.wrapping_sub(off)
    };
    let a = if pre { moved } else { base };
    match (w & 0x10_0000 != 0, w >> 5 & 3) {
        (true, 1) => s.r[d] = u16::from_le_bytes(load(mem, a)?) as u32,
        (true, 2) => s.r[d] = load::<1>(mem, a)?[0] as i8 as u32,
        (true, _) => s.r[d] = i16::from_le_bytes(load(mem, a)?) as u32,
        (false, 1) => store(mem, a, (s.r[d] as u16).to_le_bytes())?,
        (false, 2) => {
            let v = u64::from_le_bytes(load(mem, a)?);
            s.r[d] = v as u32;
            s.r[d + 1] = (v >> 32) as u32;
        }
        (false, _) => store(
            mem,
            a,
            (s.r[d] as u64 | (s.r[d + 1] as u64) << 32).to_le_bytes(),
        )?,
    }
    if !pre || w & 0x20_0000 != 0 {
        s.r[n] = moved;
    }
    Ok(())
}

/// LDM/STM with one permission check for the whole span.
pub(super) fn block(
    s: &mut State,
    mem: &mut impl Memory,
    w: u32,
    pc: u32,
) -> Result<Flow, Error> {
    let n = (w >> 16 & 15) as usize;
    let list = w & 0xffff;
    let count = list.count_ones() as usize;
    let size = count as u32 * 4;
    let pre = w & 0x100_0000 != 0;
    let up = w & 0x80_0000 != 0;
    let read = w & 0x10_0000 != 0;
    let base = reg(s, n, pc);
    let end = if up {
        base.wrapping_add(size)
    } else {
        base.wrapping_sub(size)
    };
    let mut a = if up { base } else { end };
    if up == pre {
        a = a.wrapping_add(4);
    }
    let mut words = [0u32; 16];
    let mut bits = list;
    let moved = a.checked_add(size - 1).is_some()
        && if read {
            mem.read_words(a, &mut words[..count]).is_some()
        } else {
            for word in &mut words[..count] {
                *word = reg(s, bits.trailing_zeros() as usize, pc);
                bits &= bits - 1;
            }
            mem.write_words(a, &words[..count]).is_some()
        };
    if !moved {
        return original(s, mem, w | 0xe000_0000, pc);
    }
    let mut flow = Flow::Next;
    if read {
        for &word in &words[..count] {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if i == 15 {
                s.r[15] = word;
                flow = Flow::Branch;
            } else {
                s.r[i] = word;
            }
        }
    }
    if w & 0x20_0000 != 0 {
        s.r[n] = end;
    }
    Ok(flow)
}

/// Run one word in the reference interpreter from a cached form. The caller's
/// predicate has already passed, so callers give it the AL condition.
pub(super) fn original(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
    pc: u32,
) -> Result<Flow, Error> {
    s.r[15] = pc;
    scalar::execute(s, mem, word)?;
    Ok(if s.r[15] == pc.wrapping_add(4) {
        Flow::Next
    } else {
        Flow::Branch
    })
}

/// MUL, MLA, MLS, UMULL, UMLAL, SMULL and SMLAL.
#[inline(always)]
pub(super) fn multiply(s: &mut State, w: u32) {
    let hi = (w >> 16 & 15) as usize;
    let lo = (w >> 12 & 15) as usize;
    let (a, b) = (s.r[(w & 15) as usize], s.r[(w >> 8 & 15) as usize]);
    let flag = w & 0x10_0000 != 0;
    if w & 0x80_0000 == 0 {
        if w & 0x0ff0_00f0 == 0x0060_0090 {
            s.r[hi] = s.r[lo].wrapping_sub(a.wrapping_mul(b));
            return;
        }
        let acc = if w & 0x20_0000 != 0 { s.r[lo] } else { 0 };
        let v = a.wrapping_mul(b).wrapping_add(acc);
        s.r[hi] = v;
        if flag {
            s.n = v >> 31 != 0;
            s.z = v == 0;
        }
        return;
    }
    let widen = |x: u32| {
        if w & 0x40_0000 != 0 {
            x as i32 as u64
        } else {
            x as u64
        }
    };
    let mut v = widen(a).wrapping_mul(widen(b));
    if w & 0x20_0000 != 0 {
        v = v.wrapping_add((s.r[hi] as u64) << 32 | s.r[lo] as u64);
    }
    s.r[lo] = v as u32;
    s.r[hi] = (v >> 32) as u32;
    if flag {
        s.n = v >> 63 != 0;
        s.z = v == 0;
    }
}

/// VMRS APSR_nzcv, FPSCR.
#[inline(always)]
pub(super) fn flags_from_fpscr(s: &mut State) {
    s.n = s.fpscr >> 31 != 0;
    s.z = s.fpscr >> 30 & 1 != 0;
    s.c = s.fpscr >> 29 & 1 != 0;
    s.v = s.fpscr >> 28 & 1 != 0;
}

/// SSAT/USAT.
#[inline(always)]
pub(super) fn saturate(s: &mut State, w: u32) {
    let x = s.r[(w & 15) as usize];
    let value = shift(x, w >> 5 & 2, w >> 7 & 31, false, s.c).0 as i32 as i64;
    let bound = 1i64 << (w >> 16 & 31);
    let v = value.clamp(if w & 0x40_0000 != 0 { 0 } else { -bound }, bound - 1);
    s.saturated |= v != value;
    s.r[(w >> 12 & 15) as usize] = v as u32;
}

/// SBFX/UBFX.
#[inline(always)]
pub(super) fn bit_field(s: &mut State, w: u32) {
    let (up, lo) = (31 - (w >> 16 & 31), w >> 7 & 31);
    let v = s.r[(w & 15) as usize] << (up - lo);
    s.r[(w >> 12 & 15) as usize] = if w & 0x40_0000 != 0 {
        v >> up
    } else {
        ((v as i32) >> up) as u32
    };
}

/// SXTB/SXTH/UXTB/UXTH and their accumulating forms.
#[inline(always)]
pub(super) fn extend(s: &mut State, w: u32) {
    let x = s.r[(w & 15) as usize].rotate_right((w >> 10 & 3) * 8);
    let v = match w >> 20 & 7 {
        2 => x as i8 as u32,
        3 => x as i16 as u32,
        6 => x & 255,
        _ => x & 65535,
    };
    let n = (w >> 16 & 15) as usize;
    s.r[(w >> 12 & 15) as usize] = if n == 15 {
        v
    } else {
        s.r[n].wrapping_add(v)
    };
}

/// SMLAxy.
#[inline(always)]
pub(super) fn mla_half(s: &mut State, w: u32) {
    let half = |i: u32, bit: u32| (s.r[i as usize] >> ((w >> bit & 1) * 16)) as i16 as i32;
    let product = half(w & 15, 5) * half(w >> 8 & 15, 6);
    let (sum, overflow) = product.overflowing_add(s.r[(w >> 12 & 15) as usize] as i32);
    s.r[(w >> 16 & 15) as usize] = sum as u32;
    // Q: the accumulate overflowed (the result wraps).
    s.saturated |= overflow;
}
