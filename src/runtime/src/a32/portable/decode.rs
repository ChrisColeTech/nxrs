use super::{arm, Error, Program};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Extended,
    Mov,
    Add,
    AddReg,
    Sub,
    Subs,
    Cmp,
    Load,
    Store,
    Vload,
    Vstore,
    Vadd,
    Branch,
    Bx,
    Svc,
    ReadTls,
    ReadThread,
    WriteThread,
    Frequency,
    Counter,
    MovTop,
    Lsl,
    Asr,
    ClearBits,
    Mul,
    Mla,
    SmulHalf,
    LoadLsl,
    AddLsl,
    AddLsr,
    SubReg,
    EorReg,
    CmpReg,
    LoadByte,
    StoreByte,
    FloatLoad,
    FloatStore,
    FloatMath,
    Mvn,
    LoadPcPre,
    StoreLsl,
    // `forms`: `arg` is the word without its condition (`Vfp`: the whole word).
    AluImm,
    AluReg,
    AluShifted,
    Single,
    Half,
    Block,
    Vfp,
    FlagsFromFpscr,
    Saturate,
    BitField,
    Extend,
    MlaHalf,
    Multiply,
    Synchronise,
    // `neon`: `arg` is the whole word.
    Neon,
    VecMem,
    VecAdd,
    VecLong,
    VecNarrow,
}

/// Eight bytes with no padding: the shared cache holds it in one atomic word.
#[derive(Clone, Copy)]
#[repr(C, align(8))]
pub(super) struct Op {
    pub kind: Kind,
    pub cond: u8,
    pub d: u8,
    pub n: u8,
    pub arg: u32,
}

const _: () = assert!(std::mem::size_of::<Op>() == 8);

impl Op {
    /// The cache word. Never zero: `Kind::Extended`, the only kind that is
    /// zero, is built with the AL condition.
    #[inline(always)]
    pub(super) fn pack(self) -> u64 {
        // SAFETY: eight initialised bytes, no padding (asserted above).
        unsafe { std::mem::transmute::<Self, u64>(self) }
    }

    /// The op in a cache word, `None` for an empty slot.
    ///
    /// # Safety
    /// `word` must be zero or a value `pack` returned.
    #[inline(always)]
    pub(super) unsafe fn unpack(word: u64) -> Option<Self> {
        // SAFETY: the caller's contract; a nonzero word came from `pack`.
        (word != 0).then(|| unsafe { std::mem::transmute::<u64, Self>(word) })
    }
}

/// Additional forms for the hosted cache only. Keep the public Program decoder's
/// accepted instruction set fixed.
pub(super) fn cached_scalar(word: u32) -> Option<Op> {
    use Kind::*;
    let cond = (word >> 28) as u8;
    let d = (word >> 12 & 15) as u8;
    let n = (word >> 16 & 15) as u8;
    if cond == 15 {
        return None;
    }
    // VFP single registers use the extension bit as the low bit. Exclude
    // multiple transfers, PC-relative bases and the unconditional space.
    let sd = d * 2 + (word >> 22 & 1) as u8;
    if word & 0x0f20_0f00 == 0x0d00_0a00 && n != 15 {
        let offset = (word & 255) * 4;
        return Some(Op {
            kind: if word & (1 << 20) != 0 {
                FloatLoad
            } else {
                FloatStore
            },
            cond,
            d: sd,
            n,
            arg: if word & (1 << 23) != 0 {
                offset
            } else {
                offset.wrapping_neg()
            },
        });
    }
    let op = word >> 20 & 11;
    if word & 0x0f00_0f10 == 0x0e00_0a00 && op != 11 && !(op == 8 && word & 64 != 0) {
        return Some(Op {
            kind: FloatMath,
            cond,
            d: sd,
            n: n * 2 + (word >> 7 & 1) as u8,
            arg: ((word & 15) * 2 + (word >> 5 & 1)) | (word & 64) | (op << 8),
        });
    }
    // Pre-indexed positive immediate word load into PC, with writeback.
    if word & 0x0ff0_f000 == 0x05b0_f000 && n != 15 {
        return Some(Op { kind: LoadPcPre, cond, d, n, arg: word & 4095 });
    }
    if d == 15 {
        return None;
    }
    let class = word >> 20 & 255;
    let offset = word & 4095;
    if matches!(class, 0x30 | 0x34) {
        let imm = offset | (n as u32) << 12;
        let (kind, arg) = if class == 0x30 {
            (Mov, imm)
        } else {
            (MovTop, imm << 16)
        };
        return Some(Op {
            kind,
            cond,
            d,
            n,
            arg,
        });
    }
    // BFC encodes the upper bit in bits 20:16 (not a base register).
    if word & 0x0fe0_007f == 0x07c0_001f {
        let hi = word >> 16 & 31;
        let lo = word >> 7 & 31;
        if hi < lo {
            return None;
        }
        let mask = (u32::MAX >> (31 - hi)) & (u32::MAX << lo);
        return Some(Op { kind: ClearBits, cond, d, n: 0, arg: !mask });
    }
    if n == 15 {
        return None;
    }
    let m = word & 15;
    let rs = word >> 8 & 15;
    // Multiply encodings swap the destination and accumulator fields.
    if m != 15 && rs != 15 {
        let kind = match word & 0x0ff0_00f0 {
            0x0000_0090 if d == 0 => Some(Mul),
            0x0020_0090 => Some(Mla),
            _ if word & 0x0ff0_f090 == 0x0160_0080 => Some(SmulHalf),
            _ => None,
        };
        if let Some(kind) = kind {
            return Some(Op { kind, cond, d: n, n: d, arg: offset });
        }
    }
    let plain = word & 0xff0 == 0 && m != 15;
    let lsl = word & 0x70 == 0 && m != 15;
    let (kind, arg) = match class {
        0x1a if n == 0 && lsl => (Lsl, offset),
        0x1e if n == 0 && plain => (Mvn, m),
        0x1a if n == 0 && word & 0x70 == 0x40 && m != 15 => (Asr, offset),
        0x08 if lsl => (AddLsl, offset),
        0x08 if word & 0x70 == 0x20 && m != 15 => (AddLsr, offset),
        0x79 if lsl => (LoadLsl, offset),
        0x78 if lsl => (StoreLsl, offset),
        0x04 if plain => (SubReg, m),
        0x02 if plain => (EorReg, m),
        0x15 if d == 0 && plain => (CmpReg, m),
        0x5d => (LoadByte, offset),
        0x5c => (StoreByte, offset),
        0x55 => (LoadByte, offset.wrapping_neg()),
        0x54 => (StoreByte, offset.wrapping_neg()),
        _ => return None,
    };
    Some(Op {
        kind,
        cond,
        d,
        n,
        arg,
    })
}

impl Program {
    /// Decode a contiguous region of ARM words (convert little-endian bytes first).
    /// All direct targets must be in this region, even for conditional branches.
    pub fn decode(base: u32, words: &[u32]) -> Result<Self, Error> {
        if base & 3 != 0 || words.is_empty() || words.len() as u64 > ((1u64 << 32) - base as u64) / 4 {
            return Err(Error::CodeRange);
        }
        let mut ops = Vec::new();
        let mut ends = Vec::new();
        ops.try_reserve_exact(words.len()).map_err(|_| Error::CodeRange)?;
        ends.try_reserve_exact(words.len()).map_err(|_| Error::CodeRange)?;
        ends.resize(words.len(), 0);
        for (i, &word) in words.iter().enumerate() {
            let pc = base + i as u32 * 4;
            let op = lower(pc, word).ok_or(Error::Unsupported { pc, word })?;
            if matches!(op.kind, Kind::Branch | Kind::Bx | Kind::Svc) {
                ends[i] = i as u32 + 1;
            }
            ops.push(op);
        }
        let mut program = Self { base, ops, ends };
        for op in &program.ops {
            if op.kind == Kind::Branch {
                let target = program.index(op.arg)?;
                if target != 0 {
                    program.ends[target - 1] = target as u32;
                }
            }
        }
        let mut end = words.len() as u32;
        for slot in program.ends.iter_mut().rev() {
            if *slot != 0 {
                end = *slot;
            }
            *slot = end;
        }
        Ok(program)
    }
}

pub(super) fn lower(pc: u32, word: u32) -> Option<Op> {
    use Kind::*;
    let bits = word & 0x0fff_ffff;
    let cond = (word >> 28) as u8;
    let d = (word >> 12 & 15) as u8;
    let n = (word >> 16 & 15) as u8;
    let m = word & 15;
    if cond == 15 {
        // VLD1/VST1.32 {Dd,Dd+1}, [Rn]{!}, no explicit alignment.
        if word & 0xff90_1ffd == 0xf400_0a8d && n != 15 {
            return Some(Op {
                kind: if word & (1 << 21) != 0 { Vload } else { Vstore },
                cond: arm::ALWAYS as u8,
                d: d / 2 | (word >> 19 & 8) as u8,
                n,
                arg: if m == 13 { 16 } else { 0 },
            });
        }
        // VADD.I32 Qd,Qn,Qm: D:N:M extension bits and even D-register pairs
        // (translator3ds/codegen/neon.rs fields, count and three_same).
        return (word & 0xffb1_1f51 == 0xf220_0840).then_some(Op {
            kind: Vadd,
            cond: arm::ALWAYS as u8,
            d: d / 2 | (word >> 19 & 8) as u8,
            n: n / 2 | (word >> 4 & 8) as u8,
            arg: m / 2 | (word >> 2 & 8),
        });
    }
    // Only feed branch classes to the discovery decoder: its literal-pool
    // arithmetic assumes trusted image addresses. BX LR is classified as Return.
    if bits & 0x0e00_0000 == 0x0a00_0000 || bits & 0x0fff_ffd0 == 0x012f_ff10 {
        let (kind, link, arg) = match arm::decode(word, pc).flow {
            arm::Flow::Branch { target, link } => (Branch, link, target),
            arm::Flow::BranchRegister { link, .. } if m != 15 => (Bx, link, 0),
            arm::Flow::Return => (Bx, false, 0),
            _ => return None,
        };
        return Some(Op { kind, cond, d: link as u8, n: m as u8, arg });
    }
    if bits >> 24 == 15 {
        return Some(Op { kind: Svc, cond, d, n, arg: bits & 0xff_ffff });
    }
    if d == 15 || n == 15 {
        return None;
    }
    // Switch32 EL0 cp15 subset (translator3ds/tests/switch32.rs).
    if bits >> 24 == 14 {
        let kind = match bits & !0xf000 {
            0x0e1d_0f70 => ReadTls,
            0x0e1d_0f50 => ReadThread,
            0x0e0d_0f50 => WriteThread,
            0x0e1e_0f10 => Frequency,
            _ => return None,
        };
        return Some(Op { kind, cond, d, n, arg: 0 });
    }
    if bits & 0x0ff0_0fef == 0x0c50_0f0e && d != n {
        return Some(Op { kind: Counter, cond, d, n, arg: 0 });
    }
    let imm = (word & 255).rotate_right((word >> 8 & 15) * 2);
    let offset = word & 4095;
    let (kind, arg) = match bits >> 20 {
        0x3a if n == 0 => (Mov, imm),
        0x28 => (Add, imm),
        0x08 if word & 0xff0 == 0 && m != 15 => (AddReg, m),
        0x24 => (Sub, imm),
        0x25 => (Subs, imm),
        0x35 if d == 0 => (Cmp, imm),
        0x59 => (Load, offset),
        0x58 => (Store, offset),
        0x51 => (Load, offset.wrapping_neg()),
        0x50 => (Store, offset.wrapping_neg()),
        _ => return None,
    };
    Some(Op { kind, cond, d, n, arg })
}
