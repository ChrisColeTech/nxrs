//! Two-register NEON operations. Read both inputs before writing either result.
use super::{dreg, put, Error, State};

fn estimate(x: u32, sqrt: bool) -> u32 {
    let tab = crate::interp::tables::get();
    let sign = x & 0x80000000;
    let exp = x >> 23 & 255;
    if exp == 0 {
        return sign | 0x7f800000;
    }
    if f32::from_bits(x).is_nan() || sqrt && sign != 0 {
        return 0x7fc00000;
    }
    if exp == 255 {
        return sign;
    }
    let mantissa = (x >> 15 & 255) as usize;
    if sqrt {
        let i = if exp & 1 != 0 {
            mantissa >> 1
        } else {
            128 + mantissa
        };
        ((380 - exp) / 2) << 23 | (tab.rsqrt[i] as u32) << 15
    } else if exp >= 253 {
        sign
    } else {
        sign | (253 - exp) << 23 | (tab.recip[mantissa] as u32) << 15
    }
}

pub(super) fn execute(
    s: &mut State,
    word: u32,
    d: usize,
    m: usize,
    count: usize,
) -> Result<(), Error> {
    let err = Error::Unsupported { pc: s.r[15], word };
    let w = word as usize;
    let (group, op, size) = (w >> 16 & 3, w >> 7 & 15, w >> 18 & 3);
    if count == 2 && m & 1 != 0 || size == 3 {
        return Err(err);
    }
    let bits = 8 << size;
    let mask = u128::MAX >> (128 - bits);
    let lanes = 64 * count / bits;
    let read = |i| {
        dreg(s, i) as u128
            | if count == 2 {
                (dreg(s, i + 1) as u128) << 64
            } else {
                0
            }
    };
    let (a, b) = (read(d), read(m));
    let mut out = [0u128; 2];
    let pair = group == 2 && op < 4;
    for k in 0..lanes {
        let x = ((b >> (k * bits)) & mask) as u32;
        let f = f32::from_bits(x);
        let v = match (group, op) {
            (0, 0..=2) if op + size < 3 => (b >> ((k ^ ((8 >> (op + size)) - 1)) * bits)) as u32,
            (0, 9) => x.leading_zeros() - (32 - bits as u32),
            (0, 10) if size == 0 => x.count_ones(),
            (0, 11) if size == 0 => !x,
            (1, 8..=12) if size == 2 => 0u32.wrapping_sub(match op {
                8 => f > 0.0,
                9 => f >= 0.0,
                10 => f == 0.0,
                11 => f <= 0.0,
                _ => f < 0.0,
            } as u32),
            (1, 14) if size == 2 => x & 0x7fffffff,
            (1, 15) if size == 2 => x ^ 0x80000000,
            (2, 0..=3) => {
                for (i, y) in out.iter_mut().enumerate() {
                    let (src, lane) = match op {
                        0 if size == 0 => (1 - i, k),
                        1 => (k & 1, (k & !1) + i),
                        2 => (k * 2 / lanes, (2 * k + i) % lanes),
                        3 => (k & 1, (k + i * lanes) / 2),
                        _ => return Err(err),
                    };
                    *y |= (([a, b][src] >> (lane * bits)) & mask) << (k * bits);
                }
                continue;
            }
            (3, 10 | 11) if size == 2 => estimate(x, op == 11),
            (3, 12) if size == 2 => (x as i32 as f32).to_bits(),
            (3, 13) if size == 2 => (x as f32).to_bits(),
            (3, 14) if size == 2 => f as i32 as u32,
            (3, 15) if size == 2 => f as u32,
            _ => return Err(err),
        };
        out[0] |= (v as u128 & mask) << (k * bits);
    }
    for i in 0..count {
        put(s, d + i, (out[0] >> (i * 64)) as u64);
        if pair {
            put(s, m + i, (out[1] >> (i * 64)) as u64);
        }
    }
    Ok(())
}
