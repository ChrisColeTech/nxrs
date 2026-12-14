//! Cached Advanced SIMD forms. The ones NSMBU's audio renderer spends its time
//! in work on whole host lanes; everything else goes straight to the reference.
use super::decode::{Kind, Op};
use super::scalar::vector;
use super::{Error, Flow, Memory, State};

const AL: u8 = 14;

/// Words with condition 15.
pub(super) fn lower(word: u32) -> Option<Op> {
    use Kind::*;
    // VSEL, VMAXNM and friends are VFP; `scalar` tests them before NEON.
    if word & 0xff00_0e10 == 0xfe00_0a00 {
        return Some(Op {
            kind: Kind::Vfp,
            cond: AL,
            d: 0,
            n: 0,
            arg: word,
        });
    }
    if word & 0xfe00_0000 != 0xf200_0000 && word >> 24 != 0xf4 {
        return None;
    }
    let d = (word >> 12 & 15) | (word >> 18 & 16);
    let n = (word >> 16 & 15) | (word >> 3 & 16);
    let m = (word & 15) | (word >> 1 & 16);
    let op = word >> 8 & 15;
    let q = word & 64 != 0;
    let form = |kind| {
        Some(Op {
            kind,
            cond: AL,
            d: d as u8,
            n: n as u8,
            arg: word,
        })
    };
    if word >> 24 == 0xf4 {
        // VLD1/VST1 of one to four whole D registers.
        let regs = match op {
            7 => 1,
            10 => 2,
            6 => 3,
            2 => 4,
            _ => return form(Neon),
        };
        let base = word >> 16 & 15;
        if word & 0x90_0000 != 0 || base == 15 || d + regs > 32 {
            return form(Neon);
        }
        // Here `n` is the core base register, without a NEON extension bit.
        return Some(Op {
            kind: VecMem,
            cond: AL,
            d: d as u8,
            n: base as u8,
            arg: word,
        });
    }
    if word & 0x80_0000 == 0 {
        let add = matches!((op, word >> 4 & 1), (0 | 2, 1) | (8, 0));
        let even = !q || (d | n | m) & 1 == 0;
        return form(if add && even { VecAdd } else { Neon });
    }
    let size = word >> 20 & 3;
    if word & 16 == 0 && size != 3 && !q && matches!(op, 8 | 10 | 12) && d & 1 == 0 {
        return form(VecLong);
    }
    let immediate = word >> 16 & 63;
    if word & 16 != 0 && word & 128 == 0 && immediate >= 8 && matches!(op, 8 | 9) && m & 1 == 0 {
        return form(VecNarrow);
    }
    form(Neon)
}

/// Any other NEON word.
pub(super) fn other(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
    pc: u32,
) -> Result<Flow, Error> {
    s.r[15] = pc;
    vector::neon(s, mem, word)?;
    Ok(Flow::Next)
}

#[inline(always)]
fn dreg(s: &State, i: usize) -> u64 {
    let r = s.q.as_flattened();
    r[i * 2] as u64 | (r[i * 2 + 1] as u64) << 32
}

#[inline(always)]
fn put(s: &mut State, i: usize, v: u64) {
    let r = s.q.as_flattened_mut();
    r[i * 2] = v as u32;
    r[i * 2 + 1] = (v >> 32) as u32;
}

/// FPSCR.QC.
const SATURATED: u32 = 1 << 27;

/// VLD1/VST1 {Dd..}, [Rn]{!}{, Rm}.
pub(super) fn transfer(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
    d: usize,
    n: usize,
    pc: u32,
) -> Result<Flow, Error> {
    let regs = match word >> 8 & 15 {
        7 => 1,
        10 => 2,
        6 => 3,
        _ => 4,
    };
    let a = s.r[n];
    let lanes = &mut s.q.as_flattened_mut()[2 * d..2 * (d + regs)];
    let moved = if word & 0x20_0000 != 0 {
        // Load into a copy: a declined span must leave the registers alone.
        let mut words = [0u32; 8];
        let out = &mut words[..lanes.len()];
        let ok = mem.read_words(a, out).is_some();
        if ok {
            lanes.copy_from_slice(out);
        }
        ok
    } else {
        mem.write_words(a, lanes).is_some()
    };
    if !moved {
        return other(s, mem, word, pc);
    }
    s.r[n] = a.wrapping_add(match word & 15 {
        15 => 0,
        13 => 8 * regs as u32,
        m => s.r[m as usize],
    });
    Ok(Flow::Next)
}

macro_rules! lanes {
    ($a:expr, $b:expr, $t:ty, $f:expr) => {{
        const N: usize = std::mem::size_of::<$t>();
        let (a, b) = ($a.to_le_bytes(), $b.to_le_bytes());
        let mut out = [0u8; 8];
        for i in (0..8).step_by(N) {
            let mut x = [0u8; N];
            let mut y = [0u8; N];
            x.copy_from_slice(&a[i..i + N]);
            y.copy_from_slice(&b[i..i + N]);
            let f: fn($t, $t) -> $t = $f;
            out[i..i + N].copy_from_slice(&f(<$t>::from_le_bytes(x), <$t>::from_le_bytes(y)).to_le_bytes());
        }
        u64::from_le_bytes(out)
    }};
}

/// Saturating lanes: the result and whether any lane was clipped.
macro_rules! saturating {
    ($a:expr, $b:expr, $t:ty, $checked:ident, $saturating:ident) => {{
        const N: usize = std::mem::size_of::<$t>();
        let (a, b) = ($a.to_le_bytes(), $b.to_le_bytes());
        let mut out = [0u8; 8];
        let mut clipped = false;
        for i in (0..8).step_by(N) {
            let mut x = [0u8; N];
            let mut y = [0u8; N];
            x.copy_from_slice(&a[i..i + N]);
            y.copy_from_slice(&b[i..i + N]);
            let (x, y) = (<$t>::from_le_bytes(x), <$t>::from_le_bytes(y));
            clipped |= x.$checked(y).is_none();
            out[i..i + N].copy_from_slice(&x.$saturating(y).to_le_bytes());
        }
        (u64::from_le_bytes(out), clipped)
    }};
}

/// VADD, VSUB, VQADD and VQSUB on integer lanes.
pub(super) fn add(s: &mut State, word: u32, d: usize, n: usize) {
    let m = ((word & 15) | (word >> 1 & 16)) as usize;
    let count = 1 + (word >> 6 & 1) as usize;
    let unsigned = word & 0x100_0000 != 0;
    let size = word >> 20 & 3;
    let op = word >> 8 & 15;
    let mut clipped = false;
    for i in 0..count {
        let (a, b) = (dreg(s, n + i), dreg(s, m + i));
        let v = match op {
            // U selects subtraction here.
            8 => match (size, unsigned) {
                (0, false) => lanes!(a, b, u8, |x, y| x.wrapping_add(y)),
                (1, false) => lanes!(a, b, u16, |x, y| x.wrapping_add(y)),
                (2, false) => lanes!(a, b, u32, |x, y| x.wrapping_add(y)),
                (_, false) => a.wrapping_add(b),
                (0, true) => lanes!(a, b, u8, |x, y| x.wrapping_sub(y)),
                (1, true) => lanes!(a, b, u16, |x, y| x.wrapping_sub(y)),
                (2, true) => lanes!(a, b, u32, |x, y| x.wrapping_sub(y)),
                (_, true) => a.wrapping_sub(b),
            },
            _ => {
                let (v, c) = match (op, size, unsigned) {
                    (0, 0, false) => saturating!(a, b, i8, checked_add, saturating_add),
                    (0, 1, false) => saturating!(a, b, i16, checked_add, saturating_add),
                    (0, 2, false) => saturating!(a, b, i32, checked_add, saturating_add),
                    (0, _, false) => saturating!(a, b, i64, checked_add, saturating_add),
                    (0, 0, true) => saturating!(a, b, u8, checked_add, saturating_add),
                    (0, 1, true) => saturating!(a, b, u16, checked_add, saturating_add),
                    (0, 2, true) => saturating!(a, b, u32, checked_add, saturating_add),
                    (0, _, true) => saturating!(a, b, u64, checked_add, saturating_add),
                    (_, 0, false) => saturating!(a, b, i8, checked_sub, saturating_sub),
                    (_, 1, false) => saturating!(a, b, i16, checked_sub, saturating_sub),
                    (_, 2, false) => saturating!(a, b, i32, checked_sub, saturating_sub),
                    (_, _, false) => saturating!(a, b, i64, checked_sub, saturating_sub),
                    (_, 0, true) => saturating!(a, b, u8, checked_sub, saturating_sub),
                    (_, 1, true) => saturating!(a, b, u16, checked_sub, saturating_sub),
                    (_, 2, true) => saturating!(a, b, u32, checked_sub, saturating_sub),
                    (_, _, true) => saturating!(a, b, u64, checked_sub, saturating_sub),
                };
                clipped |= c;
                v
            }
        };
        put(s, d + i, v);
    }
    if clipped {
        s.fpscr |= SATURATED;
    }
}

/// VMULL, VMLAL and VMLSL between two D registers.
pub(super) fn long(s: &mut State, word: u32, d: usize, n: usize) {
    let m = ((word & 15) | (word >> 1 & 16)) as usize;
    let unsigned = word & 0x100_0000 != 0;
    let size = word >> 20 & 3;
    let op = word >> 8 & 15;
    let (a, b) = (dreg(s, n), dreg(s, m));
    let c = dreg(s, d) as u128 | (dreg(s, d + 1) as u128) << 64;
    macro_rules! multiply {
        ($narrow:ty, $wide:ty, $bits:expr) => {{
            let mut out = 0u128;
            for i in 0..64 / $bits {
                let x = (a >> (i * $bits)) as $narrow as $wide;
                let y = (b >> (i * $bits)) as $narrow as $wide;
                let product = x.wrapping_mul(y);
                let acc = (c >> (i * 2 * $bits)) as $wide;
                let v = match op {
                    8 => acc.wrapping_add(product),
                    10 => acc.wrapping_sub(product),
                    _ => product,
                };
                let mask = u128::MAX >> (128 - 2 * $bits);
                out |= (v as u128 & mask) << (i * 2 * $bits);
            }
            out
        }};
    }
    let out = match (size, unsigned) {
        (0, false) => multiply!(i8, i16, 8),
        (1, false) => multiply!(i16, i32, 16),
        (2, false) => multiply!(i32, i64, 32),
        (0, true) => multiply!(u8, u16, 8),
        (1, true) => multiply!(u16, u32, 16),
        _ => multiply!(u32, u64, 32),
    };
    put(s, d, out as u64);
    put(s, d + 1, (out >> 64) as u64);
}

/// V{R}SHRN, V{Q}{R}SHR{U}N #imm from a Q register.
pub(super) fn narrow(s: &mut State, word: u32, d: usize) {
    let m = ((word & 15) | (word >> 1 & 16)) as usize;
    let unsigned = word & 0x100_0000 != 0;
    let op = word >> 8 & 15;
    let imm = word >> 16 & 63;
    let bits: u32 = if imm >= 32 {
        32
    } else if imm >= 16 {
        16
    } else {
        8
    };
    let right = bits - (imm & (bits - 1));
    let round = if word & 64 != 0 {
        1i128 << (right - 1)
    } else {
        0
    };
    // VSHRN (op 8, U clear) truncates; every other form clips to the
    // destination's range, signed only for VQSHRN.S.
    let clips = !(op == 8 && !unsigned);
    let signed = op == 9 && !unsigned;
    let (low, high) = if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    };
    let source = [dreg(s, m), dreg(s, m + 1)];
    let wide = bits * 2;
    let mut out = 0u64;
    let mut clipped = false;
    for i in 0..(64 / bits) {
        let raw = source[(i * wide / 64) as usize] >> (i * wide % 64);
        let up = 64 - wide;
        // Only VQSHRN.U reads its source as unsigned.
        let x = if op == 9 && unsigned {
            ((raw << up) >> up) as i128
        } else {
            (((raw << up) as i64) >> up) as i128
        };
        let mut v = (x + round) >> right;
        if clips {
            let clip = v.clamp(low, high);
            clipped |= clip != v;
            v = clip;
        }
        out |= (v as u64 & (u64::MAX >> (64 - bits))) << (i * bits);
    }
    put(s, d, out);
    if clipped {
        s.fpscr |= SATURATED;
    }
}
