use super::super::memory::{load, store};
use super::{reg, shift, Error, Memory, State};

fn exclusive<const N: usize>(
    s: &mut State,
    mem: &mut impl Memory,
    a: u32,
    d: usize,
    m: usize,
    read: bool,
) -> Result<(), Error> {
    if a as usize % N != 0 {
        return Err(Error::Memory {
            address: a,
            write: !read,
        });
    }
    if read {
        let mut bytes = [0; 8];
        bytes[..N].copy_from_slice(&load::<N>(mem, a)?);
        let v = u64::from_le_bytes(bytes);
        s.exclusive = Some((a, N, v));
        s.r[d] = v as u32;
        if N == 8 {
            s.r[d + 1] = (v >> 32) as u32;
        }
    } else {
        let mut success = false;
        if let Some((_, _, v)) = s
            .exclusive
            .take()
            .filter(|&(addr, n, _)| addr == a && n == N)
        {
            let new = s.r[m] as u64 | if N == 8 { (s.r[m + 1] as u64) << 32 } else { 0 };
            success = mem
                .exchange::<N>(
                    a,
                    std::array::from_fn(|i| v.to_le_bytes()[i]),
                    std::array::from_fn(|i| new.to_le_bytes()[i]),
                )
                .ok_or(Error::Memory {
                    address: a,
                    write: true,
                })?;
        }
        s.r[d] = (!success) as u32;
    }
    Ok(())
}

pub(in crate::a32::portable) fn execute(
    s: &mut State,
    mem: &mut impl Memory,
    word: u32,
) -> Result<(), Error> {
    let pc = s.r[15];
    let w = word & 0x0fffffff;
    let err = Error::Unsupported { pc, word };
    let n = (w >> 16 & 15) as usize;
    let d = (w >> 12 & 15) as usize;
    let m = (w & 15) as usize;
    let pre = w & 0x1000000 != 0;
    let up = w & 0x800000 != 0;
    let bit22 = w & 0x400000 != 0;
    let wb = w & 0x200000 != 0;
    let read = w & 0x100000 != 0;
    let base = reg(s, n);
    let offset = |x| {
        if up {
            base.wrapping_add(x)
        } else {
            base.wrapping_sub(x)
        }
    };
    let mut next = pc + 4;
    if w >> 25 == 4 && !bit22 && n != 15 && w & 65535 != 0 {
        let size = (w & 65535).count_ones() * 4;
        let mut a = if up { base } else { offset(size) };
        if up == pre {
            a = a.wrapping_add(4);
        }
        if a.checked_add(size - 1).is_none() {
            return Err(Error::Memory {
                address: a,
                write: !read,
            });
        }
        for i in 0..16 {
            if w & (1 << i) == 0 {
                continue;
            }
            if read {
                let x = u32::from_le_bytes(load(mem, a)?);
                if i == 15 {
                    next = x;
                } else {
                    s.r[i] = x;
                }
            } else {
                store(mem, a, reg(s, i).to_le_bytes())?;
            }
            a = a.wrapping_add(4);
        }
        if wb {
            s.r[n] = offset(size);
        }
    } else if w & 0x0f800cf0 == 0x01800c90 {
        let kind = w >> 8 & 3;
        if n == 15 || kind == 1 || (read && m != 15) || (!read && m == 15) {
            return Err(err);
        }
        if kind == 0 {
            use std::sync::atomic::{fence, Ordering};
            if !read {
                fence(Ordering::Release);
            }
            match (read, w >> 21 & 3) {
                (true, 0) => s.r[d] = u32::from_le_bytes(load(mem, base)?),
                (true, 2) => s.r[d] = load::<1>(mem, base)?[0] as u32,
                (true, 3) => s.r[d] = u16::from_le_bytes(load(mem, base)?) as u32,
                (false, 0) => store(mem, base, s.r[m].to_le_bytes())?,
                (false, 2) => store(mem, base, [s.r[m] as u8])?,
                (false, 3) => store(mem, base, (s.r[m] as u16).to_le_bytes())?,
                _ => return Err(err),
            }
            if read {
                fence(Ordering::Acquire);
            }
        } else {
            if d == 15 {
                return Err(err);
            }
            match w >> 21 & 3 {
                0 => exclusive::<4>(s, mem, base, d, m, read)?,
                1 if (if read { d } else { m }) & 1 == 0 && (if read { d } else { m }) < 14 => {
                    exclusive::<8>(s, mem, base, d, m, read)?
                }
                2 => exclusive::<1>(s, mem, base, d, m, read)?,
                3 => exclusive::<2>(s, mem, base, d, m, read)?,
                _ => return Err(err),
            }
            if read && kind == 2 {
                std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            }
        }
    } else {
        let normal = w >> 26 == 1 && (w & 0x2000010 != 0x2000010);
        let extra = w & 0x0e000090 == 0x90 && w & 0x60 != 0;
        if (!normal && !extra) || (wb || !pre) && n == 15 {
            return Err(err);
        }
        let off = if normal {
            if w & 0x2000000 == 0 {
                w & 4095
            } else {
                shift(reg(s, m), w >> 5 & 3, w >> 7 & 31, false, s.c).0
            }
        } else if bit22 {
            (w >> 4 & 240) | (w & 15)
        } else {
            reg(s, m)
        };
        let a = if pre { offset(off) } else { base };
        if normal {
            if read {
                let v = if bit22 {
                    load::<1>(mem, a)?[0] as u32
                } else {
                    u32::from_le_bytes(load(mem, a)?)
                };
                if d == 15 {
                    next = v;
                } else {
                    s.r[d] = v;
                }
            } else if bit22 {
                store(mem, a, [s.r[d] as u8])?;
            } else {
                store(mem, a, reg(s, d).to_le_bytes())?;
            }
        } else {
            match (read, w >> 5 & 3) {
                (true, 1) => s.r[d] = u16::from_le_bytes(load(mem, a)?) as u32,
                (true, 2) => s.r[d] = load::<1>(mem, a)?[0] as i8 as u32,
                (true, 3) => s.r[d] = i16::from_le_bytes(load(mem, a)?) as u32,
                (false, 1) => store(mem, a, (s.r[d] as u16).to_le_bytes())?,
                (false, 2) if d < 14 => {
                    let v = u64::from_le_bytes(load(mem, a)?);
                    s.r[d] = v as u32;
                    s.r[d + 1] = (v >> 32) as u32;
                }
                (false, 3) if d < 14 => store(
                    mem,
                    a,
                    (s.r[d] as u64 | (s.r[d + 1] as u64) << 32).to_le_bytes(),
                )?,
                _ => return Err(err),
            }
        }
        if !pre || wb {
            s.r[n] = offset(off);
        }
    }
    s.r[15] = next;
    Ok(())
}
