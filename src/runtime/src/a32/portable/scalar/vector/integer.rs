use super::{dreg, put, Error, State};

fn lane(r: u128, bits: usize, i: usize, unsigned: bool) -> i128 {
    let x = r >> (bits * i);
    if unsigned {
        (x & ((1 << bits) - 1)) as i128
    } else {
        ((x << (128 - bits)) as i128) >> (128 - bits)
    }
}

fn clip(s: &mut State, x: i128, bits: usize, unsigned: bool) -> i128 {
    let limit = 1i128 << (bits - (!unsigned) as usize);
    let clipped = x.clamp(if unsigned { 0 } else { -limit }, limit - 1);
    if x != clipped {
        s.fpscr |= 1 << 27;
    }
    clipped
}

pub(super) fn narrow(s: &mut State, word: u32, d: usize, m: usize) -> Result<(), Error> {
    let size = word >> 18 & 3;
    if size == 3 || m & 1 != 0 {
        return Err(Error::Unsupported { pc: s.r[15], word });
    }
    let bits = 8 << size;
    let kind = word >> 6 & 3;
    let src = dreg(s, m) as u128 | (dreg(s, m + 1) as u128) << 64;
    let mut out = 0;
    for i in 0..64 / bits {
        let v = lane(src, bits * 2, i, kind == 3);
        let v = if kind == 0 {
            v
        } else {
            clip(s, v, bits, kind != 2)
        };
        out |= (v as u64 & ((1 << bits) - 1)) << (bits * i);
    }
    put(s, d, out);
    Ok(())
}

pub(super) fn same(s: &mut State, word: u32, a: u64, b: u64, c: u64) -> Result<u64, Error> {
    let w = word as usize;
    let err = Error::Unsupported { pc: s.r[15], word };
    let unsigned = w & 0x1000000 != 0;
    let op = w >> 8 & 15;
    let flag = w & 16 != 0;
    let bits = 8 << (w >> 20 & 3);
    let mut out = 0;
    let mask = (1u128 << bits) - 1;
    for i in 0..64 / bits {
        let x = lane(a as u128, bits, i, unsigned);
        let y = lane(b as u128, bits, i, unsigned);
        let z = lane(c as u128, bits, i, unsigned);
        let result = match (op, flag) {
            (0, false) if bits < 64 => (x + y) >> 1,
            (0, true) => clip(s, x + y, bits, unsigned),
            (1, false) if bits < 64 => (x + y + 1) >> 1,
            (2, false) if bits < 64 => (x - y) >> 1,
            (2, true) => clip(s, x - y, bits, unsigned),
            (3, _) if bits < 64 => -((if flag { x >= y } else { x > y }) as i128),
            (4 | 5, _) => {
                let amount = x as i8 as i32;
                if amount >= 0 {
                    if flag {
                        clip(s, y << amount.min(63), bits, unsigned)
                    } else if amount >= bits as i32 {
                        0
                    } else {
                        y << amount
                    }
                } else if -amount > bits as i32 {
                    if op == 5 {
                        0
                    } else {
                        y >> bits
                    }
                } else {
                    (y + if op == 5 { 1 << (-amount - 1) } else { 0 }) >> -amount
                }
            }
            (6, _) if bits < 64 => {
                if flag {
                    x.min(y)
                } else {
                    x.max(y)
                }
            }
            (7, _) if bits < 64 => (x - y).abs() + if flag { z } else { 0 },
            (8, true) if bits < 64 => -((if unsigned { x == y } else { x & y != 0 }) as i128),
            (9, false) if bits < 64 => {
                if unsigned {
                    z - x * y
                } else {
                    z + x * y
                }
            }
            (9, true) if !unsigned && bits < 64 => x * y,
            (10, _) | (11, true) if bits < 64 && w & 64 == 0 && (op == 10 || !unsigned) => {
                let r = if i < 32 / bits { a } else { b } as u128;
                let j = 2 * i % (64 / bits);
                let (l, h) = (lane(r, bits, j, unsigned), lane(r, bits, j + 1, unsigned));
                if op == 11 {
                    l + h
                } else if flag {
                    l.min(h)
                } else {
                    l.max(h)
                }
            }
            (11, false) if matches!(bits, 16 | 32) => {
                let v = lane(a as u128, bits, i, false) * lane(b as u128, bits, i, false) * 2;
                clip(
                    s,
                    (v + if unsigned { 1 << (bits - 1) } else { 0 }) >> bits,
                    bits,
                    false,
                )
            }
            _ => return Err(err),
        };
        out |= (result as u128 & mask) << (i * bits);
    }
    Ok(out as u64)
}

/// Widening arithmetic and shifts. Work in i128 so a rounded 64-bit
/// right shift retains the carry and a signed product can saturate.
pub(super) fn execute(s: &mut State, word: u32, d: usize, n: usize, m: usize) -> Result<(), Error> {
    let w = word as usize;
    let err = Error::Unsupported { pc: s.r[15], word };
    let unsigned = w & 0x1000000 != 0;
    let op = w >> 8 & 15;
    let shift = w & 16 != 0;
    let q = shift && w & 64 != 0;
    let imm = w >> 16 & 63;
    let bits = if shift {
        if w & 128 != 0 {
            64
        } else if imm >= 32 {
            32
        } else if imm >= 16 {
            16
        } else if imm >= 8 {
            8
        } else {
            return Err(err);
        }
    } else {
        8 << (w >> 20 & 3)
    };
    // Scalar long multiplies use bit 6 to select an indexed D lane.
    // Snapshot the broadcast before writing the (possibly overlapping) Qd.
    let scalar = !shift && w & 64 != 0;
    let (op, broadcast) = if scalar {
        let (reg, index) = match bits {
            16 => (w & 7, (w >> 4 & 2) | (w >> 3 & 1)),
            32 => (w & 15, w >> 5 & 1),
            _ => return Err(err),
        };
        let mask = (1u64 << bits) - 1;
        let x = (dreg(s, reg) >> (index * bits) & mask) * (u64::MAX / mask);
        let long_op = match op {
            2 | 3 => 8 + (op & 1),
            6 | 7 => 10 + (op & 1),
            10 | 11 => 12 + (op & 1),
            _ => return Err(err),
        };
        (long_op, Some(x as u128))
    } else {
        (op, None)
    };
    let narrow = if shift {
        matches!(op, 8 | 9)
    } else {
        matches!(op, 4 | 6)
    };
    let long = if shift { op == 10 } else { !narrow };
    let pair = long || (!narrow && q);
    let wide_n = !shift && (narrow || matches!(op, 1 | 3));
    let wide_m = narrow || (!long && q);
    if (pair && d & 1 != 0)
        || (wide_n && n & 1 != 0)
        || (wide_m && m & 1 != 0)
        || ((long || narrow) && bits > 32)
        || (long && q)
    {
        return Err(err);
    }
    let read = |r, wide| {
        dreg(s, r) as u128
            | if wide {
                (dreg(s, r + 1) as u128) << 64
            } else {
                0
            }
    };
    let (a, b, c) = (
        read(n, wide_n),
        broadcast.unwrap_or_else(|| read(m, wide_m)),
        read(d, pair),
    );
    let dest = if long { 2 * bits } else { bits };
    let mask = (1u128 << dest) - 1;
    let mut out = 0;
    for i in 0..(if pair { 128 } else { 64 }) / dest {
        let acc = lane(c, dest, i, unsigned);
        let y = lane(b, if narrow { 2 * bits } else { bits }, i, unsigned);
        let result = if shift {
            let left = imm & (bits - 1);
            let right = bits - left;
            let round = 1 << (right - 1);
            match op {
                0..=3 => {
                    ((y + if op & 2 != 0 { round } else { 0 }) >> right)
                        + if op & 1 != 0 { acc } else { 0 }
                }
                4 if unsigned => (acc & !((1 << left) - 1)) | (y >> right),
                5 => (y << left) | if unsigned { acc & ((1 << left) - 1) } else { 0 },
                6 if unsigned => clip(s, lane(b, bits, i, false) << left, bits, true),
                7 => clip(s, y << left, bits, unsigned),
                8 | 9 => {
                    let x = lane(b, 2 * bits, i, op == 9 && unsigned);
                    let v = (x + if q { round } else { 0 }) >> right;
                    if op == 8 && !unsigned {
                        v
                    } else {
                        clip(s, v, bits, unsigned)
                    }
                }
                10 => y << left,
                14 if bits == 32 => ((y as f32 / (1u64 << right) as f32).to_bits()) as i128,
                15 if bits == 32 => {
                    let x = f32::from_bits(y as u32) * (1u64 << right) as f32;
                    if unsigned {
                        x as u32 as i128
                    } else {
                        x as i32 as i128
                    }
                }
                _ => return Err(err),
            }
        } else {
            let x = lane(a, if wide_n { 2 * bits } else { bits }, i, unsigned);
            match op {
                0 | 1 => x + y,
                2 | 3 => x - y,
                4 | 6 => {
                    ((if op == 4 { x + y } else { x - y })
                        + if unsigned { 1 << (bits - 1) } else { 0 })
                        >> bits
                }
                5 => acc + (x - y).abs(),
                7 => (x - y).abs(),
                8 => acc + x * y,
                10 => acc - x * y,
                12 => x * y,
                9 | 11 | 13 if !unsigned && bits >= 16 => {
                    let v = clip(s, x * y * 2, dest, false);
                    clip(
                        s,
                        match op {
                            9 => acc + v,
                            11 => acc - v,
                            _ => v,
                        },
                        dest,
                        false,
                    )
                }
                _ => return Err(err),
            }
        };
        out |= (result as u128 & mask) << (i * dest);
    }
    put(s, d, out as u64);
    if pair {
        put(s, d + 1, (out >> 64) as u64);
    }
    Ok(())
}
