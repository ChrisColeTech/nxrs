use super::{dreg, put, Error, State};

pub(super) fn immediate(x: u64, double: bool) -> u64 {
    let (width, frac) = if double { (11, 52) } else { (8, 23) };
    let exponent = if x & 64 == 0 {
        1 << (width - 1)
    } else {
        (1 << (width - 1)) - 4
    };
    ((x >> 7) << (width + frac)) | (exponent << frac) | ((x & 63) << (frac - 4))
}

fn get(s: &State, d: usize, wide: bool) -> f64 {
    if wide {
        f64::from_bits(dreg(s, d))
    } else {
        f32::from_bits(s.q.as_flattened()[d]) as f64
    }
}

fn set(s: &mut State, d: usize, wide: bool, x: f64) {
    if wide {
        put(s, d, x.to_bits());
    } else {
        s.q.as_flattened_mut()[d] = (x as f32).to_bits();
    }
}

// Common arithmetic for the raw decoder and predecoded single-precision ops.
// Preserve separate multiply/add rounding except on explicit fused operations.
macro_rules! arithmetic {
    ($t:ty, $a:expr, $b:expr, $c:expr, $op:expr, $neg:expr) => {{
        let (a, b, c) = ($a as $t, $b as $t, $c as $t);
        let x = if $neg { -a } else { a };
        match $op {
            0 => c + x * b,
            1 => -c + x * b,
            2 => x * b,
            3 if $neg => a - b,
            3 => a + b,
            8 => a / b,
            9 => x.mul_add(b, -c),
            10 => x.mul_add(b, c),
            _ => unreachable!("non-arithmetic VFP operation"),
        }
    }};
}

// Use one host implementation even for NaN inputs: inlining into different
// callers can reverse the operand order and select a different NaN payload.
#[inline(never)]
pub(in crate::a32::portable) fn single(
    s: &mut State,
    d: usize,
    n: usize,
    m: usize,
    op: usize,
    neg: bool,
) {
    let a = get(s, n, false);
    let b = get(s, m, false);
    let c = get(s, d, false);
    let result = arithmetic!(f32, a, b, c, op, neg);
    set(s, d, false, result as f64);
}

pub(super) fn execute(s: &mut State, word: u32) -> Result<(), Error> {
    let err = Error::Unsupported { pc: s.r[15], word };
    let w = word as usize;
    let wide = w & 256 != 0;
    let reg = |i: usize, b: usize, wide: bool| if wide { i + b * 16 } else { 2 * i + b };
    let (vd, vn, vm) = (w >> 12 & 15, w >> 16 & 15, w & 15);
    let (db, nb, mb) = (w >> 22 & 1, w >> 7 & 1, w >> 5 & 1);
    let (d, n, m) = (reg(vd, db, wide), reg(vn, nb, wide), reg(vm, mb, wide));
    let op = w >> 20 & 11;
    let neg = w & 64 != 0;
    let (a, b, c) = (get(s, n, wide), get(s, m, wide), get(s, d, wide));
    if word >> 28 == 15 {
        if word & 0xff800e50 == 0xfe000a00 {
            let src = if s.holds([0, 6, 10, 12][op & 3]) {
                n
            } else {
                m
            };
            if wide {
                put(s, d, dreg(s, src));
            } else {
                s.q.as_flattened_mut()[d] = s.q.as_flattened()[src];
            }
        } else if word & 0xffb00e10 == 0xfe800a00 {
            set(s, d, wide, if neg { a.min(b) } else { a.max(b) });
        } else if word & 0xffbc0ed0 == 0xfeb80a40 || word & 0xffbc0e50 == 0xfebc0a40 {
            let x = match vn & 3 {
                0 => b.round(),
                1 => b.round_ties_even(),
                2 => b.ceil(),
                _ => b.floor(),
            };
            if vn < 12 {
                set(s, d, wide, x);
            } else {
                s.q.as_flattened_mut()[reg(vd, db, false)] =
                    if nb == 1 { x as i32 as u32 } else { x as u32 };
            }
        } else {
            return Err(err);
        }
    } else if op != 11 {
        if op == 8 && neg {
            return Err(err);
        }
        if wide {
            set(s, d, true, arithmetic!(f64, a, b, c, op, neg));
        } else {
            single(s, d, n, m, op, neg);
        }
    } else if !neg && nb == 0 && mb == 0 {
        let x = immediate((vn * 16 + vm) as u64, wide);
        if wide {
            put(s, d, x);
        } else {
            s.q.as_flattened_mut()[d] = x as u32;
        }
    } else if neg {
        match (vn, nb) {
            (0, _) | (1, 0) => {
                let mut bits = if wide {
                    dreg(s, m)
                } else {
                    s.q.as_flattened()[m] as u64
                };
                let sign = 1u64 << if wide { 63 } else { 31 };
                if vn == 1 {
                    bits ^= sign;
                } else if nb == 1 {
                    bits &= !sign;
                }
                if wide {
                    put(s, d, bits);
                } else {
                    s.q.as_flattened_mut()[d] = bits as u32;
                }
            }
            (1, 1) => set(s, d, wide, b.sqrt()),
            (4 | 5, _) => {
                let rhs = if vn == 5 { 0.0 } else { b };
                let flags = if c < rhs {
                    8
                } else if c == rhs {
                    6
                } else if c > rhs {
                    2
                } else {
                    3
                };
                s.fpscr = (s.fpscr & 0x0fffffff) | (flags << 28);
            }
            (7, 1) => set(s, reg(vd, db, !wide), !wide, b),
            (8, _) => {
                let x = s.q.as_flattened()[reg(vm, mb, false)];
                set(s, d, wide, if nb == 1 { x as i32 as f64 } else { x as f64 });
            }
            (12 | 13, _) | (6, _) | (7, 0) => {
                let rounded = match if nb == 1 { 3 } else { s.fpscr >> 22 & 3 } {
                    0 => b.round_ties_even(),
                    1 => b.ceil(),
                    2 => b.floor(),
                    _ => b.trunc(),
                };
                if vn < 8 {
                    set(s, d, wide, rounded);
                } else {
                    s.q.as_flattened_mut()[reg(vd, db, false)] = if vn == 13 {
                        rounded as i32 as u32
                    } else {
                        rounded as u32
                    };
                }
            }
            _ => return Err(err),
        }
    } else {
        return Err(err);
    }
    Ok(())
}
