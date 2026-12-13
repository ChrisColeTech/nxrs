//! Checked ARM-state execution. Code is immutable and separate from the caller's RW window.
//! No native module or host pointers in the program or register file. Counter instructions
//! use the runtime clock; configure the Switch tick rate before starting guest threads.

#[allow(dead_code)]
#[path = "../../../../translator3ds/src/arm.rs"]
mod arm;
mod decode;
mod mapped;
mod memory;
mod scalar;
pub(crate) use mapped::Mapped;
#[cfg(test)]
mod tests;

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
    decode::lower(pc, word)
        .or_else(|| decode::cached_scalar(word))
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

/// A bounded thread-local decode cache. Only executed words are decoded (text
/// contains literal pools). No invalidation: NSO text and takeovers are immutable.
#[derive(Default)]
pub(crate) struct Cache(Vec<Option<(u32, Op)>>);

impl Cache {
    pub(crate) fn run(
        &mut self,
        s: &mut State,
        mut mem: &Mapped,
        special: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, Error> {
        let text = mem;
        self.dispatch(s, &mut mem, |pc| text.fetch(pc), special)
    }

    fn dispatch(
        &mut self,
        s: &mut State,
        mem: &mut impl Memory,
        mut fetch: impl FnMut(u32) -> Option<u32>,
        special: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, Error> {
        const WORDS: usize = 8192;
        if self.0.is_empty() {
            self.0.resize(WORDS, None);
        }
        for i in 0..16384 {
            let pc = s.r[15];
            let slot = &mut self.0[(pc as usize >> 2) & (WORDS - 1)];
            let op = match *slot {
                Some((at, op)) if at == pc => op,
                _ => {
                    let host = special(pc);
                    if i != 0 && host {
                        break;
                    }
                    let op = lower(pc, fetch(pc).ok_or(Error::Target(pc))?);
                    // The first instruction may be an explicit call of an original
                    // taken-over function. Never cache a bypass of that boundary.
                    if !host {
                        *slot = Some((pc, op));
                    }
                    op
                }
            };
            if let Some(id) = step(s, mem, &op, |_| Ok(()))? {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }
}

#[inline(always)]
fn step(
    s: &mut State,
    mem: &mut impl Memory,
    op: &Op,
    check: impl Fn(u32) -> Result<(), Error>,
) -> Result<Option<u32>, Error> {
    let next = s.r[15].wrapping_add(4);
    if op.cond != 14 && !s.holds(op.cond) {
        s.r[15] = next;
        return Ok(None);
    }
    let d = op.d as usize;
    let n = op.n as usize;
    let x = op.arg;
    match op.kind {
        Kind::Extended => {
            scalar::execute(s, mem, x)?;
            return Ok(None);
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
        Kind::MovTop => s.r[d] = (s.r[d] & 0xffff) | x,
        Kind::Lsl => s.r[d] = s.r[(x & 15) as usize] << (x >> 7),
        Kind::AddLsl => s.r[d] = s.r[n].wrapping_add(s.r[(x & 15) as usize] << (x >> 7)),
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
            return Ok(None);
        }
        Kind::Svc => {
            s.r[15] = next;
            return Ok(Some(x));
        }
    }
    s.r[15] = next;
    Ok(None)
}
