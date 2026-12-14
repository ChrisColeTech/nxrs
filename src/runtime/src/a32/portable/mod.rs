//! Checked ARM-state execution. Code is immutable and separate from the caller's RW window.
//! No native module or host pointers in the program or register file. Counter instructions
//! use the runtime clock; configure the Switch tick rate before starting guest threads.

#[allow(dead_code)]
#[path = "../../../../translator3ds/src/arm.rs"]
mod arm;
mod cache;
mod decode;
mod forms;
mod mapped;
mod memory;
mod neon;
mod scalar;
mod sample;
pub(crate) use sample::Sampler;
pub(crate) use mapped::Mapped;
#[cfg(test)]
mod tests;

use cache::Cache;
use decode::{Kind, Op};
pub use memory::{Memory, Window};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// r15 is the next instruction (the faulting one on error).
    pub r: [u32; 16],
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
    pub saturated: bool,
    /// q0..q15, least significant u32 first.
    pub q: [[u32; 4]; 16],
    /// TPIDRURO: guest TLS address installed by the host.
    pub tls: u32,
    pub tpidrurw: u32,
    pub fpscr: u32,
    pub exclusive: Option<(u32, usize, u64)>,
}

impl State {
    fn holds(&self, cond: u8) -> bool {
        let yes = match cond >> 1 {
            0 => self.z,
            1 => self.c,
            2 => self.n,
            3 => self.v,
            4 => self.c && !self.z,
            5 => self.n == self.v,
            6 => !self.z && self.n == self.v,
            _ => true,
        };
        yes ^ (cond & 1 != 0)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    CodeRange,
    DataRange,
    Unsupported { pc: u32, word: u32 },
    Target(u32),
    Memory { address: u32, write: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Budget,
    /// The caller handles this immediate with the post-SVC register file before resuming.
    Svc(u32),
}

pub struct Program {
    base: u32,
    ops: Vec<Op>,
    // Exclusive block end for every entry, including arbitrary resumes and BX targets.
    ends: Vec<u32>,
}

impl Program {
    fn index(&self, pc: u32) -> Result<usize, Error> {
        let i = (pc.wrapping_sub(self.base) / 4) as usize;
        if pc < self.base || pc & 3 != 0 || i >= self.ops.len() {
            return Err(Error::Target(pc));
        }
        Ok(i)
    }

    /// Returns the stop reason and instructions consumed, including predicated skips and SVC.
    /// Memory is little-endian normal data; word accesses may be unaligned.
    pub fn run(
        &self,
        s: &mut State,
        mem: &mut impl Memory,
        budget: u64,
    ) -> Result<(Stop, u64), Error> {
        let mut left = budget;
        while left != 0 {
            let start = self.index(s.r[15])?;
            let count = left.min(self.ends[start] as u64 - start as u64);
            left -= count;
            for op in &self.ops[start..start + count as usize] {
                if let Some(id) = step(s, mem, op, |a| self.index(a).map(|_| ()))? {
                    return Ok((Stop::Svc(id), budget - left));
                }
            }
        }
        Ok((Stop::Budget, budget))
    }
}

fn lower(pc: u32, word: u32) -> Op {
    // ADR (ADD immediate, no flags): each hosted slot has a fixed guest PC.
    let d = (word >> 12 & 15) as u8;
    if word & 0x0fff_0000 == 0x028f_0000 && d != 15 && word >> 28 != 15 {
        let imm = (word & 255).rotate_right((word >> 8 & 15) * 2);
        return Op {
            kind: Kind::Mov, cond: (word >> 28) as u8, d, n: 0,
            arg: pc.wrapping_add(8).wrapping_add(imm),
        };
    }
    decode::lower(pc, word)
        .or_else(|| decode::cached_scalar(word))
        .or_else(|| forms::lower(word))
        .unwrap_or(Op {
            kind: Kind::Extended,
            cond: 14,
            d: 0,
            n: 0,
            arg: word,
        })
}

#[cfg(test)]
fn execute(s: &mut State, mem: &mut impl Memory, word: u32) -> Result<Option<u32>, Error> {
    step(s, mem, &lower(s.r[15], word), |_| Ok(()))
}

#[inline(always)]
fn step(
    s: &mut State,
    mem: &mut impl Memory,
    op: &Op,
    check: impl Fn(u32) -> Result<(), Error>,
) -> Result<Option<u32>, Error> {
    let pc = s.r[15];
    match execute_at(s, mem, op, pc, check)? {
        Flow::Next => s.r[15] = pc.wrapping_add(4),
        Flow::Branch => {}
        Flow::Svc(id) => return Ok(Some(id)),
    }
    Ok(None)
}

enum Flow {
    Next,
    Branch,
    Svc(u32),
}

/// Compact operations never read r15 as an operand. Keep the sequential PC
/// in the dispatch loop; publish it for raw operations and all exits.
#[inline(always)]
fn execute_at(
    s: &mut State,
    mem: &mut impl Memory,
    op: &Op,
    pc: u32,
    check: impl Fn(u32) -> Result<(), Error>,
) -> Result<Flow, Error> {
    let next = pc.wrapping_add(4);
    if op.cond != 14 && !s.holds(op.cond) {
        return Ok(Flow::Next);
    }
    let d = op.d as usize;
    let n = op.n as usize;
    let x = op.arg;
    match op.kind {
        Kind::Extended => {
            s.r[15] = pc;
            scalar::execute(s, mem, x)?;
            return Ok(if s.r[15] == next {
                Flow::Next
            } else {
                Flow::Branch
            });
        }
        Kind::ReadTls => s.r[d] = s.tls,
        Kind::ReadThread => s.r[d] = s.tpidrurw,
        Kind::WriteThread => s.tpidrurw = s.r[d],
        Kind::Frequency => s.r[d] = crate::rt::tick_hz(),
        Kind::Counter => {
            let ticks = crate::rt::rt_ticks();
            s.r[d] = ticks as u32;
            s.r[n] = (ticks >> 32) as u32;
        }
        Kind::Mov => s.r[d] = x,
        Kind::Mvn => s.r[d] = !s.r[x as usize],
        Kind::MovTop => s.r[d] = (s.r[d] & 0xffff) | x,
        Kind::Lsl => s.r[d] = s.r[(x & 15) as usize] << (x >> 7),
        Kind::Asr => {
            let shift = x >> 7;
            let value = s.r[(x & 15) as usize] as i32;
            s.r[d] = (value >> if shift == 0 { 31 } else { shift }) as u32;
        }
        Kind::ClearBits => s.r[d] &= x,
        Kind::Mul | Kind::Mla => {
            let product = s.r[(x & 15) as usize].wrapping_mul(s.r[(x >> 8) as usize]);
            s.r[d] = if op.kind == Kind::Mla { product.wrapping_add(s.r[n]) } else { product };
        }
        Kind::SmulHalf => {
            let a = s.r[(x & 15) as usize] >> ((x >> 5 & 1) * 16);
            let b = s.r[(x >> 8) as usize] >> ((x >> 6 & 1) * 16);
            s.r[d] = (a as i16 as i32 * b as i16 as i32) as u32;
        }
        Kind::LoadPcPre => {
            let address = s.r[n].wrapping_add(x);
            // The jump slot is mutable guest data. Fault before writeback;
            // dispatch checks the loaded target, including host takeovers.
            let target = u32::from_le_bytes(memory::load(mem, address)?);
            s.r[n] = address;
            s.r[15] = target;
            return Ok(Flow::Branch);
        }
        Kind::LoadLsl | Kind::StoreLsl => {
            let address = s.r[n].wrapping_add(s.r[(x & 15) as usize] << (x >> 7));
            if op.kind == Kind::LoadLsl {
                s.r[d] = u32::from_le_bytes(memory::load(mem, address)?);
            } else {
                memory::store(mem, address, s.r[d].to_le_bytes())?;
            }
        }
        Kind::AddLsl => s.r[d] = s.r[n].wrapping_add(s.r[(x & 15) as usize] << (x >> 7)),
        Kind::AddLsr => {
            let shift = x >> 7;
            let value = if shift == 0 { 0 } else { s.r[(x & 15) as usize] >> shift };
            s.r[d] = s.r[n].wrapping_add(value);
        }
        Kind::Add => s.r[d] = s.r[n].wrapping_add(x),
        Kind::AddReg => s.r[d] = s.r[n].wrapping_add(s.r[x as usize]),
        Kind::EorReg => s.r[d] = s.r[n] ^ s.r[x as usize],
        Kind::Sub => s.r[d] = s.r[n].wrapping_sub(x),
        Kind::SubReg => s.r[d] = s.r[n].wrapping_sub(s.r[x as usize]),
        Kind::Subs | Kind::Cmp | Kind::CmpReg => {
            let a = s.r[n];
            let x = if op.kind == Kind::CmpReg {
                s.r[x as usize]
            } else {
                x
            };
            let result = a.wrapping_sub(x);
            s.n = (result as i32) < 0;
            s.z = result == 0;
            s.c = a >= x;
            s.v = ((a ^ x) & (a ^ result)) >> 31 != 0;
            if op.kind == Kind::Subs {
                s.r[d] = result;
            }
        }
        Kind::LoadByte => s.r[d] = memory::load::<1>(mem, s.r[n].wrapping_add(x))?[0] as u32,
        Kind::StoreByte => memory::store(mem, s.r[n].wrapping_add(x), [s.r[d] as u8])?,
        Kind::Load | Kind::Store => {
            let address = s.r[n].wrapping_add(x);
            if op.kind == Kind::Store {
                memory::store(mem, address, s.r[d].to_le_bytes())?;
            } else {
                s.r[d] = u32::from_le_bytes(memory::load(mem, address)?);
            }
        }
        Kind::FloatMath => {
            scalar::single(s, d, n, (x & 31) as usize, (x >> 8) as usize, x & 64 != 0)
        }
        Kind::FloatLoad | Kind::FloatStore => {
            let address = s.r[n].wrapping_add(x);
            let lane = &mut s.q.as_flattened_mut()[d];
            if op.kind == Kind::FloatStore {
                memory::store(mem, address, lane.to_le_bytes())?;
            } else {
                *lane = u32::from_le_bytes(memory::load(mem, address)?);
            }
        }
        Kind::Vload | Kind::Vstore => {
            let address = s.r[n];
            if op.kind == Kind::Vstore {
                let bytes: [u8; 16] = std::array::from_fn(|i| s.q[d][i / 4].to_le_bytes()[i % 4]);
                memory::store(mem, address, bytes)?;
            } else {
                let bytes = memory::load::<16>(mem, address)?;
                s.q[d] = std::array::from_fn(|i| {
                    u32::from_le_bytes(std::array::from_fn(|j| bytes[i * 4 + j]))
                });
            }
            s.r[n] = address.wrapping_add(x);
        }
        Kind::Vadd => {
            let (a, b) = (s.q[n], s.q[x as usize]);
            s.q[d] = std::array::from_fn(|i| a[i].wrapping_add(b[i]));
        }
        Kind::Branch | Kind::Bx => {
            let target = if op.kind == Kind::Bx {
                check(s.r[n])?;
                s.r[n]
            } else {
                x
            };
            if d != 0 {
                s.r[14] = next;
            }
            s.r[15] = target;
            return Ok(Flow::Branch);
        }
        Kind::Svc => {
            s.r[15] = next;
            return Ok(Flow::Svc(x));
        }
        Kind::AluImm => forms::alu_imm(s, x, pc),
        Kind::AluReg => forms::alu_reg(s, x, pc),
        Kind::AluShifted => forms::alu_shifted(s, x, pc),
        Kind::Single => return forms::single(s, mem, x, pc),
        Kind::Half => forms::half(s, mem, x, pc)?,
        Kind::Block => return forms::block(s, mem, x, pc),
        Kind::Vfp => {
            s.r[15] = pc;
            scalar::vector::vfp(s, mem, x)?;
        }
        Kind::FlagsFromFpscr => forms::flags_from_fpscr(s),
        Kind::Saturate => forms::saturate(s, x),
        Kind::BitField => forms::bit_field(s, x),
        Kind::Extend => forms::extend(s, x),
        Kind::MlaHalf => forms::mla_half(s, x),
        Kind::Multiply => forms::multiply(s, x),
        Kind::Synchronise => {
            s.r[15] = pc;
            scalar::transfer::execute(s, mem, x)?;
        }
        Kind::Neon => return neon::other(s, mem, x, pc),
        Kind::VecMem => return neon::transfer(s, mem, x, d, n, pc),
        Kind::VecAdd => neon::add(s, x, d, n),
        Kind::VecLong => neon::long(s, x, d, n),
        Kind::VecNarrow => neon::narrow(s, x, d),
    }
    Ok(Flow::Next)
}
