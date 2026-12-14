//! VFP and Advanced SIMD share the same 64 words (D16..31 have no S aliases).
use super::super::memory::{load, store};
use super::{reg, Error, Memory, State};
mod fp;
pub(in crate::a32::portable) use fp::single;
mod integer;
mod shuffle;

fn words(
    s: &mut State,
    mem: &mut impl Memory,
    start: u32,
    first: usize,
    count: usize,
    read: bool,
    word: u32,
) -> Result<(), Error> {
    if count == 0 || first + count > 64 {
        return Err(Error::Unsupported { pc: s.r[15], word });
    }
    start
        .checked_add(count as u32 * 4 - 1)
        .ok_or(Error::Memory {
            address: start,
            write: !read,
        })?;
    let lanes = &mut s.q.as_flattened_mut()[first..first + count];
    if read {
        // Into a copy: a declined span must leave the registers alone.
        let mut copy = [0u32; 64];
        if mem.read_words(start, &mut copy[..count]).is_some() {
            lanes.copy_from_slice(&copy[..count]);
            return Ok(());
        }
    } else if mem.write_words(start, lanes).is_some() {
        return Ok(());
    }
    // An unmapped or unaligned span: word by word, up to the faulting one.
    for (i, x) in lanes.iter_mut().enumerate() {
        let a = start + i as u32 * 4;
        if read {
            *x = u32::from_le_bytes(load(mem, a)?);
        } else {
            store(mem, a, x.to_le_bytes())?;
        }
    }
    Ok(())
}

fn dreg(s: &State, i: usize) -> u64 {
    let r = s.q.as_flattened();
    r[i * 2] as u64 | (r[i * 2 + 1] as u64) << 32
}

fn put(s: &mut State, i: usize, v: u64) {
    let r = s.q.as_flattened_mut();
    r[i * 2] = v as u32;
    r[i * 2 + 1] = (v >> 32) as u32;
}

pub(in crate::a32::portable) fn neon(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
) -> Result<(), Error> {
    let err = Error::Unsupported { pc: s.r[15], word };
    let w = word as usize;
    let d = (w >> 12 & 15) | (w >> 18 & 16);
    let n = w >> 16 & 15;
    let m = w & 15;
    let op = w >> 8 & 15;
    let count = 1 + (w >> 6 & 1);
    if w >> 24 == 0xf4 {
        if n == 15 || w & 0x100000 != 0 {
            return Err(err);
        }
        let single = w & 0x800000 != 0;
        if single || !matches!(op, 7 | 10 | 6 | 2) {
            let base = s.r[n];
            let replicate = single && op >= 12;
            let size = if replicate || !single {
                w >> 6 & 3
            } else {
                op >> 2
            };
            let size = if replicate && op == 15 && size == 3 && w & 16 != 0 {
                2
            } else {
                size
            };
            if size == 3 {
                return Err(err);
            }
            let read = w & 0x200000 != 0;
            let bits = 8 << size;
            let mask = u64::MAX >> (64 - bits);
            let (fields, regs, stride) = if single {
                let spaced = if replicate {
                    w >> 5 & 1
                } else if size != 0 {
                    w >> (4 + size) & 1
                } else {
                    0
                };
                ((op & 3) + 1, 1, 1 + spaced)
            } else {
                match op {
                    8 | 9 => (2, 1, op - 7),
                    3 => (2, 2, 2),
                    4 | 5 => (3, 1, op - 3),
                    0 | 1 => (4, 1, op + 1),
                    _ => return Err(err),
                }
            };
            if d + regs + (fields - 1) * stride > 32 {
                return Err(err);
            }
            let lanes = if single { 1 } else { 8 >> size };
            let len = (fields * regs * lanes) << size;
            base.checked_add(len as u32 - 1).ok_or(Error::Memory {
                address: base,
                write: !read,
            })?;
            for i in 0..fields * regs * lanes {
                let a = base + ((i << size) as u32);
                let d = d + i / (fields * lanes) + (i % fields) * stride;
                let off = if !single {
                    i / fields % lanes * bits
                } else if replicate {
                    0
                } else {
                    (w >> (5 + size) & (7 >> size)) * bits
                };
                let v = dreg(s, d);
                if read {
                    let x = match size {
                        0 => load::<1>(mem, a)?[0] as u64,
                        1 => u16::from_le_bytes(load(mem, a)?) as u64,
                        2 => u32::from_le_bytes(load(mem, a)?) as u64,
                        _ => return Err(err),
                    };
                    if replicate {
                        let count = if fields == 1 { stride } else { 1 };
                        if d + count > 32 {
                            return Err(err);
                        }
                        for i in d..d + count {
                            put(s, i, x * (u64::MAX / mask));
                        }
                    } else {
                        put(s, d, (v & !(mask << off)) | x << off);
                    }
                } else if !replicate {
                    match size {
                        0 => store(mem, a, [(v >> off) as u8])?,
                        1 => store(mem, a, ((v >> off) as u16).to_le_bytes())?,
                        2 => store(mem, a, ((v >> off) as u32).to_le_bytes())?,
                        _ => return Err(err),
                    }
                } else {
                    return Err(err);
                }
            }
            s.r[n] = base.wrapping_add(match m {
                15 => 0,
                13 => len as u32,
                _ => s.r[m],
            });
            return Ok(());
        }
        let regs = match op {
            7 => 1,
            10 => 2,
            6 => 3,
            2 => 4,
            _ => return Err(err),
        };
        let a = s.r[n];
        words(s, mem, a, 2 * d, 2 * regs, w & 0x200000 != 0, word)?;
        s.r[n] = a.wrapping_add(match m {
            15 => 0,
            13 => 8 * regs as u32,
            _ => s.r[m],
        });
        return Ok(());
    }
    if w & 0xb00050 == 0xa00040 && matches!(op, 1 | 5 | 9) {
        let count = if w & 0x1000000 != 0 { 4 } else { 2 };
        let n = n | (w >> 3 & 16);
        if count == 4 && (n | d) & 1 != 0 {
            return Err(err);
        }
        let r = s.q.as_flattened_mut();
        let scalar = f32::from_bits(r[2 * m + (w >> 5 & 1)]);
        for i in 0..count {
            let x = f32::from_bits(r[2 * n + i]) * scalar;
            let acc = f32::from_bits(r[2 * d + i]);
            r[2 * d + i] = match op {
                1 => acc + x,
                5 => acc - x,
                _ => x,
            }
            .to_bits();
        }
        return Ok(());
    }
    if w & 0x800000 != 0
        && (w & 0x300000 != 0x300000 && w & 16 == 0 || w & 16 != 0 && w & 0xb80090 != 0x800010)
    {
        return integer::execute(s, word, d, n | (w >> 3 & 16), m | (w >> 1 & 16));
    }
    if w & 0xffb30f10 == 0xf3b20200 {
        return integer::narrow(s, word, d, m | (w >> 1 & 16));
    }
    if w & 0xffb00c10 == 0xf3b00800 {
        let n = n | (w >> 3 & 16);
        let len = 1 + (op & 3);
        if n + len > 32 {
            return Err(err);
        }
        let indices = dreg(s, m | (w >> 1 & 16)).to_le_bytes();
        let mut result = if w & 64 == 0 {
            [0; 8]
        } else {
            dreg(s, d).to_le_bytes()
        };
        for (out, index) in result.iter_mut().zip(indices) {
            let index = index as usize;
            if index < len * 8 {
                *out = dreg(s, n + index / 8).to_le_bytes()[index % 8];
            }
        }
        put(s, d, u64::from_le_bytes(result));
        return Ok(());
    }
    if count == 2 && d & 1 != 0 {
        return Err(err);
    }
    if w & 0xb80090 == 0x800010 {
        let imm = ((w >> 17 & 128) | (w >> 12 & 112) | m) as u64;
        let inv = w & 32 != 0;
        let twice = |v: u64| v | v << 32;
        let val = match op {
            0..=7 => twice(imm << ((op / 2) * 8)),
            8..=11 => (imm << ((op / 2 - 4) * 8)) * 0x0001000100010001,
            12 => twice(imm << 8 | 255),
            13 => twice(imm << 16 | 65535),
            14 if !inv => imm * 0x0101010101010101,
            14 => (0..8)
                .filter(|i| imm & (1 << i) != 0)
                .map(|i| 255u64 << (i * 8))
                .sum(),
            15 if !inv => twice(fp::immediate(imm, false)),
            _ => return Err(err),
        };
        for i in d..d + count {
            let v = if op < 12 && op & 1 != 0 {
                if inv {
                    dreg(s, i) & !val
                } else {
                    dreg(s, i) | val
                }
            } else if inv && op != 14 {
                !val
            } else {
                val
            };
            put(s, i, v);
        }
        return Ok(());
    }
    let (n, m) = (n | (w >> 3 & 16), m | (w >> 1 & 16));
    if w & 0x1b00010 == 0xb00000 {
        if count == 2 && (n | m) & 1 != 0 || op >= count * 8 {
            return Err(err);
        }
        let mut bytes = [0; 32];
        for (i, k) in (n..n + count).chain(m..m + count).enumerate() {
            bytes[i * 8..i * 8 + 8].copy_from_slice(&dreg(s, k).to_le_bytes());
        }
        for i in 0..count {
            put(
                s,
                d + i,
                u64::from_le_bytes(std::array::from_fn(|j| bytes[op + i * 8 + j])),
            );
        }
        return Ok(());
    }
    if w & 0x1b00810 == 0x1b00000 {
        return shuffle::execute(s, word, d, m, count);
    }
    if w & 0xffb00f90 == 0xf3b00c00 {
        let imm = w >> 16 & 15;
        let size = imm.trailing_zeros();
        if size > 2 {
            return Err(err);
        }
        let bits = 8 << size;
        let mask = u64::MAX >> (64 - bits);
        let val = (dreg(s, m) >> ((imm >> (size + 1)) * bits)) & mask;
        for i in d..d + count {
            put(s, i, val * (u64::MAX / mask));
        }
        return Ok(());
    }
    if w & 0x800000 != 0 || count == 2 && (n | m) & 1 != 0 {
        return Err(err);
    }
    let kind = w >> 20 & 3;
    let u = w >> 24 & 1;
    for i in 0..count {
        let (a, b, c) = (dreg(s, n + i), dreg(s, m + i), dreg(s, d + i));
        let v = match (op, w >> 4 & 1) {
            (1, 1) => match u * 4 + kind {
                0 => a & b,
                1 => a & !b,
                2 => a | b,
                3 => a | !b,
                4 => a ^ b,
                5 => (a & c) | (b & !c),
                6 => (a & b) | (c & !b),
                _ => (a & !b) | (c & b),
            },
            (8, 0) => {
                let bits = 8 << kind;
                let mask = u64::MAX >> (64 - bits);
                let mut v = 0;
                for j in (0..64).step_by(bits) {
                    let (x, y) = (a >> j, b >> j);
                    let sum = if u == 0 {
                        x.wrapping_add(y)
                    } else {
                        x.wrapping_sub(y)
                    };
                    v |= (sum & mask) << j;
                }
                v
            }
            (12..=15, bit) if kind & 1 == 0 => {
                let pair = u == 1 && bit == 0 && (op == 15 || op == 13 && kind == 0);
                if pair && count != 1 {
                    return Err(err);
                }
                let mut v = 0;
                for j in 0..2 {
                    let lane = |x: u64, k: usize| f32::from_bits((x >> (32 * k)) as u32);
                    let (x, y) = if pair {
                        let r = [a, b][j];
                        (lane(r, 0), lane(r, 1))
                    } else {
                        (lane(a, j), lane(b, j))
                    };
                    let z = lane(c, j);
                    let high = kind == 2;
                    let signed = if high { -x } else { x };
                    let boolmask = |b: bool| f32::from_bits(0u32.wrapping_sub(b as u32));
                    let r = match (op, bit, u) {
                        (12, 1, 0) => signed.mul_add(y, z),
                        (13, 0, _) if !high => x + y,
                        (13, 0, 0) => x - y,
                        (13, 0, 1) => (x - y).abs(),
                        (13, 1, 0) => z + signed * y,
                        (13, 1, 1) if !high => x * y,
                        (14, 0, 0) if !high => boolmask(x == y),
                        (14, 0, 1) => boolmask(if high { x > y } else { x >= y }),
                        (14, 1, 1) => boolmask(if high {
                            x.abs() > y.abs()
                        } else {
                            x.abs() >= y.abs()
                        }),
                        (15, 0, _) if x.is_nan() || y.is_nan() => f32::NAN,
                        (15, 0, _) | (15, 1, 1) => {
                            if high {
                                x.min(y)
                            } else {
                                x.max(y)
                            }
                        }
                        (15, 1, 0) => {
                            if high {
                                (3.0 - x * y) * 0.5
                            } else {
                                2.0 - x * y
                            }
                        }
                        _ => return Err(err),
                    };
                    v |= (r.to_bits() as u64) << (32 * j);
                }
                v
            }
            (0..=11, _) => integer::same(s, word, a, b, c)?,
            _ => return Err(err),
        };
        put(s, d + i, v);
    }
    Ok(())
}

pub(in crate::a32::portable) fn vfp(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
) -> Result<(), Error> {
    let err = Error::Unsupported { pc: s.r[15], word };
    let w = word as usize & 0x0fffffff;
    let (d, n, m) = (w >> 12 & 15, w >> 16 & 15, w & 15);
    let double = w & 256 != 0;
    let read = w & 0x100000 != 0;
    if w & 0xfe000d0 == 0xc400010 {
        let i = if double {
            2 * (m | (w >> 1 & 16))
        } else {
            2 * m + (w >> 5 & 1)
        };
        if d == 15 || n == 15 || i >= 63 {
            return Err(err);
        }
        let r = s.q.as_flattened_mut();
        if read {
            s.r[d] = r[i];
            s.r[n] = r[i + 1];
        } else {
            r[i] = s.r[d];
            r[i + 1] = s.r[n];
        }
    } else if w >> 25 == 6 {
        let (pre, up, wb) = (w & 0x1000000 != 0, w & 0x800000 != 0, w & 0x200000 != 0);
        let single = pre && !wb;
        let first = if double {
            2 * (d | (w >> 18 & 16))
        } else {
            2 * d + (w >> 22 & 1)
        };
        let count = if single { 1 + double as usize } else { w & 255 };
        if wb && n == 15 || !single && (pre == up || double && count % 2 != 0) {
            return Err(err);
        }
        let base = reg(s, n);
        let offset = (word & 255) * 4;
        let end = if up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        words(
            s,
            mem,
            if up && !single { base } else { end },
            first,
            count,
            read,
            word,
        )?;
        if wb {
            s.r[n] = end;
        }
    } else if w & 16 == 0 {
        return fp::execute(s, word);
    } else if w & 0x0fef0fff == 0x0ee10a10 {
        if !read {
            s.fpscr = reg(s, d);
        } else if d == 15 {
            s.n = s.fpscr >> 31 != 0;
            s.z = s.fpscr >> 30 & 1 != 0;
            s.c = s.fpscr >> 29 & 1 != 0;
            s.v = s.fpscr >> 28 & 1 != 0;
        } else {
            s.r[d] = s.fpscr;
        }
    } else if w & 0x0fe00f7f == 0x0e000a10 && d != 15 {
        let v = &mut s.q.as_flattened_mut()[2 * n + (w >> 7 & 1)];
        if read {
            s.r[d] = *v;
        } else {
            *v = s.r[d];
        }
    } else if double && d != 15 && w & 15 == 0 {
        let v = n | (w >> 3 & 16);
        if !read && w & 0x800000 != 0 {
            let x = s.r[d];
            let val = match (w >> 22 & 1, w >> 5 & 3) {
                (0, 0) => x,
                (0, 1) => (x & 65535) * 65537,
                (1, 0) => (x & 255) * 0x01010101,
                _ => return Err(err),
            };
            let count = if w & 0x200000 == 0 { 2 } else { 4 };
            if count == 4 && v & 1 != 0 {
                return Err(err);
            }
            s.q.as_flattened_mut()[2 * v..2 * v + count].fill(val);
        } else {
            let (x, y) = (w >> 21 & 3, w >> 5 & 3);
            let (bits, index) = if x >= 2 {
                (8, (x & 1) * 4 + y)
            } else if y & 1 != 0 {
                (16, x * 2 + y / 2)
            } else if y == 0 {
                (32, x)
            } else {
                return Err(err);
            };
            let mask = u64::MAX >> (64 - bits);
            let off = bits * index;
            let old = dreg(s, v);
            if read {
                let x = ((old >> off) & mask) as u32;
                s.r[d] = if w & 0x800000 != 0 {
                    x
                } else {
                    ((x << (32 - bits)) as i32 >> (32 - bits)) as u32
                };
            } else {
                put(
                    s,
                    v,
                    (old & !(mask << off)) | ((s.r[d] as u64 & mask) << off),
                );
            }
        }
    } else {
        return Err(err);
    }
    Ok(())
}
