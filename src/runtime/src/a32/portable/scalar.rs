//! A32 data processing and transfers beyond the compact straight-line decoder.
use super::{Error, Memory, State};
pub(super) mod transfer;
pub(super) mod vector;
pub(super) use vector::single;

#[inline(always)]
pub(super) fn shift(x: u32, kind: u32, amount: u32, reg: bool, carry: bool) -> (u32, bool) {
    match (kind, amount) {
        (_, 0) if reg || kind == 0 => (x, carry),
        (0, n @ 1..=32) => (x.checked_shl(n).unwrap_or(0), x >> (32 - n) & 1 != 0),
        (1, 0) => (0, x >> 31 != 0),
        (1, n @ 1..=32) => (x.checked_shr(n).unwrap_or(0), x >> (n - 1) & 1 != 0),
        (2, n @ 1..=31) => (((x as i32) >> n) as u32, x >> (n - 1) & 1 != 0),
        (2, _) => (((x as i32) >> 31) as u32, x >> 31 != 0),
        (3, 0) => (x >> 1 | (carry as u32) << 31, x & 1 != 0),
        (3, n) => (x.rotate_right(n), x.rotate_right(n) >> 31 != 0),
        _ => (0, false),
    }
}

fn reg(s: &State, i: usize) -> u32 {
    if i == 15 {
        s.r[15].wrapping_add(8)
    } else {
        s.r[i]
    }
}

pub(super) fn execute(s: &mut State, mem: &mut impl Memory, word: u32) -> Result<(), Error> {
    let pc = s.r[15];
    let err = Error::Unsupported { pc, word };
    let w = word & 0x0fff_ffff;
    let cond = (word >> 28) as u8;
    let next = pc.wrapping_add(4);
    let n = (w >> 16 & 15) as usize;
    let d = (w >> 12 & 15) as usize;
    let m = (w & 15) as usize;
    let rs = (w >> 8 & 15) as usize;
    let flag = w & (1 << 20) != 0;
    if cond == 15 {
        match word {
            _ if word & 0xff000e10 == 0xfe000a00 => vector::vfp(s, mem, word)?,
            _ if word & 0xfe000000 == 0xf2000000 || word >> 24 == 0xf4 => {
                vector::neon(s, mem, word)?
            }
            0xf57ff01f => s.exclusive = None,
            _ if matches!(word & !15, 0xf57ff040 | 0xf57ff050 | 0xf57ff060) => {
                std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst)
            }
            _ if word & 0xfd70_f000 == 0xf550_f000 => {} // PLD hint
            _ => return Err(err),
        }
    } else if !s.holds(cond) {
        // A failed ARM predicate has no side effects.
    } else if matches!(w >> 24, 12..=14) && w & 0xe00 == 0xa00 {
        vector::vfp(s, mem, word)?;
    } else if w == 0x0320f000 {
        // NOP
    } else if matches!(w >> 20, 0x30 | 0x34) && d != 15 {
        let imm = w & 4095 | (n as u32) << 12;
        s.r[d] = if w & 0x400000 == 0 {
            imm
        } else {
            s.r[d] & 65535 | imm << 16
        };
    } else if w & 0x0fff0ff0 == 0x016f0f10 && d != 15 {
        s.r[d] = s.r[m].leading_zeros();
    } else if w & 0x0fa00030 == 0x06a00010 && d != 15 {
        let unsigned = w & 0x400000 != 0;
        let value = shift(s.r[m], w >> 5 & 2, w >> 7 & 31, false, s.c).0 as i32 as i64;
        let bound = 1i64 << (w >> 16 & 31);
        let v = value.clamp(if unsigned { 0 } else { -bound }, bound - 1);
        s.saturated |= v != value;
        s.r[d] = v as u32;
    } else if w & 0x0ff00030 == 0x06800010 && d != 15 {
        let top = w & 64 != 0;
        let x = shift(s.r[m], if top { 2 } else { 0 }, w >> 7 & 31, false, s.c).0;
        let mask = if top { 65535 } else { 0xffff0000 };
        s.r[d] = (s.r[n] & !mask) | (x & mask);
    } else if w & 0x0fe00070 == 0x07c00010 && d != 15 {
        let (hi, lo) = (w >> 16 & 31, w >> 7 & 31);
        if hi < lo {
            return Err(err);
        }
        let mask = (u32::MAX >> (31 - hi)) & (u32::MAX << lo);
        let src = if m == 15 { 0 } else { s.r[m] };
        s.r[d] = (s.r[d] & !mask) | ((src << lo) & mask);
    } else if w & 0x0fa00070 == 0x07a00050 && d != 15 {
        let (shift, lo) = (31 - (w >> 16 & 31), w >> 7 & 31);
        if shift < lo {
            return Err(err);
        }
        let v = s.r[m] << (shift - lo);
        s.r[d] = if w & 0x400000 != 0 {
            v >> shift
        } else {
            ((v as i32) >> shift) as u32
        };
    } else if matches!(w & 0x0ff000d0, 0x07500010 | 0x075000d0) && n != 15 {
        let mul = (s.r[m] as i32 as i64 * s.r[rs] as i32 as i64) as u64;
        let acc = if d == 15 { 0 } else { (s.r[d] as u64) << 32 };
        let v = if w & 128 != 0 {
            acc.wrapping_sub(mul)
        } else {
            acc.wrapping_add(mul)
        };
        s.r[n] = (v.wrapping_add(if w & 32 != 0 { 1 << 31 } else { 0 }) >> 32) as u32;
    } else if w & 0x0fd0f0f0 == 0x0710f010 && n != 15 {
        let (a, b) = (s.r[m], s.r[rs]);
        s.r[n] = if b == 0 {
            0
        } else if w & 0x200000 != 0 {
            a / b
        } else {
            (a as i32).wrapping_div(b as i32) as u32
        };
    } else if w & 0x0ff000f0 == 0x00600090 && n != 15 {
        s.r[n] = s.r[d].wrapping_sub(s.r[m].wrapping_mul(s.r[rs]));
    } else if w & 0x0f900090 == 0x01000080 && n != 15 {
        let half = |i: usize, bit: u32| (s.r[i] >> ((w >> bit & 1) * 16)) as i16 as i32;
        let y = half(rs, 6);
        let product = half(m, 5) * y;
        match w >> 21 & 3 {
            0 => {
                let (sum, overflow) = product.overflowing_add(s.r[d] as i32);
                s.r[n] = sum as u32;
                s.saturated |= overflow;
            }
            1 => {
                let x = (s.r[m] as i32 as i64 * y as i64 >> 16) as u32;
                s.r[n] = if w & 32 != 0 {
                    x
                } else {
                    s.r[d].wrapping_add(x)
                };
            }
            2 if d != 15 => {
                let x = ((s.r[n] as u64) << 32 | s.r[d] as u64).wrapping_add(product as u64);
                s.r[n] = (x >> 32) as u32;
                s.r[d] = x as u32;
            }
            3 => s.r[n] = product as u32,
            _ => return Err(err),
        }
    } else if w & 0x0f8003f0 == 0x06800070 && d != 15 {
        let x = s.r[m].rotate_right((w >> 10 & 3) * 8);
        let kind = w >> 20 & 7;
        if matches!(kind, 0 | 4) {
            let acc = if n == 15 { 0 } else { s.r[n] };
            let lane = |i: u32| {
                let a = (acc >> i) as u16;
                let b = if kind == 0 {
                    (x >> i) as i8 as u16
                } else {
                    (x >> i) as u8 as u16
                };
                a.wrapping_add(b) as u32
            };
            s.r[d] = lane(0) | lane(16) << 16;
        } else {
            let v = match kind {
                2 => x as i8 as u32,
                3 => x as i16 as u32,
                6 => x & 255,
                7 => x & 65535,
                _ => return Err(err),
            };
            s.r[d] = if n == 15 { v } else { s.r[n].wrapping_add(v) };
        }
    } else if w & 0x0fbf0f70 == 0x06bf0f30 && d != 15 {
        s.r[d] = match w & 0x400080 {
            0 => s.r[m].swap_bytes(),
            0x80 => s.r[m].swap_bytes().rotate_left(16),
            0x400000 => s.r[m].reverse_bits(),
            _ => (s.r[m] as u16).swap_bytes() as i16 as u32,
        };
    } else if w & 0x0fc000f0 == 0x90 && n != 15 {
        let v = s.r[m]
            .wrapping_mul(s.r[rs])
            .wrapping_add(if w & 0x200000 != 0 { s.r[d] } else { 0 });
        s.r[n] = v;
        if flag {
            s.n = v >> 31 != 0;
            s.z = v == 0;
        }
    } else if w & 0x0f8000f0 == 0x00800090 && n != 15 && d != 15 {
        let widen = |x: u32| {
            if w & 0x400000 != 0 {
                x as i32 as u64
            } else {
                x as u64
            }
        };
        let mut v = widen(s.r[m]).wrapping_mul(widen(s.r[rs]));
        if w & 0x200000 != 0 {
            v = v.wrapping_add((s.r[n] as u64) << 32 | s.r[d] as u64);
        }
        s.r[d] = v as u32;
        s.r[n] = (v >> 32) as u32;
        if flag {
            s.n = v >> 63 != 0;
            s.z = v == 0;
        }
    } else if w >> 26 == 0 && (w & 0x02000000 != 0 || w & 0x90 != 0x90) {
        let op = w >> 21 & 15;
        let test = (8..12).contains(&op);
        if test && (!flag || d != 0) || d == 15 && flag {
            return Err(err);
        }
        let a = reg(s, n);
        let (b, carry) = if w & 0x02000000 != 0 {
            let x = (w & 255).rotate_right(2 * rs as u32);
            (x, if rs == 0 { s.c } else { x >> 31 != 0 })
        } else {
            let by_reg = w & 16 != 0;
            let amount = if by_reg { s.r[rs] & 255 } else { w >> 7 & 31 };
            shift(reg(s, m), w >> 5 & 3, amount, by_reg, s.c)
        };
        let add = |a: u32, b: u32, c: bool| {
            let wide = a as u64 + b as u64 + c as u64;
            let v = wide as u32;
            (v, wide >> 32 != 0, ((a ^ v) & (b ^ v)) >> 31 != 0)
        };
        let (v, c, overflow) = match op {
            2 | 10 => add(a, !b, true),
            3 => add(!a, b, true),
            4 | 11 => add(a, b, false),
            5 => add(a, b, s.c),
            6 => add(a, !b, s.c),
            7 => add(!a, b, s.c),
            _ => (
                match op {
                    0 | 8 => a & b,
                    1 | 9 => a ^ b,
                    12 => a | b,
                    13 => b,
                    14 => a & !b,
                    _ => !b,
                },
                carry,
                s.v,
            ),
        };
        if flag {
            s.n = v >> 31 != 0;
            s.z = v == 0;
            s.c = c;
            s.v = overflow;
        }
        if !test {
            s.r[d] = v;
            if d == 15 {
                return Ok(());
            }
        }
    } else {
        return transfer::execute(s, mem, word);
    }
    s.r[15] = next;
    Ok(())
}
