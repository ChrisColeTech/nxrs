//! lowers A32 Advanced SIMD (NEON) and the ARMv8 crypto extension for `Target::Switch32` (A32-W4): the data
//! processing space (three regs of the same or different lengths, a reg and a scalar, shifts by an immediate, the
//! two-reg misc ops, VEXT/VTBL/VTBX/VDUP, the modified immediates, AES/SHA/VMULL.P64), the element and structure
//! loads and stores (VLD1-4/VST1-4: multiple, one lane, all lanes, w/ writeback), and coprocessor 11's lane moves and
//! VDUP from a core reg. A Q reg is a pair of D regs in the VFP word store W2 uses (d0-d15 in words 0-31, which a
//! func may keep in locals; d16-d31 in 32-63). Every instr reads its source D regs into 64-bit temps first and
//! writes after, so the dest may overlap any source. The lane math is switch32.h's `s32n_*`; saturation ORs
//! FPSCR.QC; floating point is the standard FPSCR value's (flush to zero, default NaN), whatever FPSCR holds.
//! An encoding ARMv8 leaves UNDEFINED (or UNPREDICTABLE) is Undefined.

use std::fmt::Write;

use super::a32v8::undefined;
use super::arm::reg;
use super::vfp::word;
use super::{Scope, words};

macro_rules! emit {
    ($out:expr, $($arg:tt)*) => {
        writeln!($out, $($arg)*).unwrap()
    };
}

/// a D reg's 64 bits as C, from its two VFP words
fn value(scope: &Scope, d: u32) -> String {
    format!("((uint64_t){} << 32 | {})", word(scope, 2 * d + 1), word(scope, 2 * d))
}

/// what an instr computes: the D regs it reads (into temps named here), each D reg it writes w/ the C of its new
/// 64 bits (over the temps), and whether it saturates (FPSCR.QC)
#[derive(Default)]
struct Op {
    reads: Vec<(String, u32)>,
    results: Vec<(u32, String)>,
    saturates: bool,
}

impl Op {
    fn read(&mut self, name: String, d: u32) {
        if !self.reads.iter().any(|(n, _)| *n == name) {
            self.reads.push((name, d));
        }
    }
}

fn emit_op(out: &mut String, scope: &Scope, op: &Op) -> bool {
    let mut line = String::from("    {");
    if !op.reads.is_empty() {
        let reads: Vec<String> = op.reads.iter().map(|(name, d)| format!("{name} = {}", value(scope, *d))).collect();
        write!(line, " uint64_t {};", reads.join(", ")).unwrap();
    }
    if op.results.iter().any(|(_, c)| c.contains("&qc")) {
        line.push_str(" uint32_t qc = 0;");
    }
    let results: Vec<String> = op.results.iter().enumerate().map(|(i, (_, c))| format!("r{i} = {c}")).collect();
    write!(line, " uint64_t {};", results.join(", ")).unwrap();
    for (i, (d, _)) in op.results.iter().enumerate() {
        write!(line, " {} = (uint32_t)r{i}; {} = (uint32_t)(r{i} >> 32);", word(scope, 2 * d), word(scope, 2 * d + 1)).unwrap();
    }
    if op.saturates {
        line.push_str(" if (qc) *ctx->fpscr |= S32N_QC;");
    }
    line.push_str(" }");
    emit!(out, "{line}");
    true
}

/// the D (bit 22, 15:12), N (bit 7, 19:16) and M (bit 5, 3:0) reg numbers
fn fields(op: u32) -> (u32, u32, u32) {
    (((op >> 18) & 0x10) | ((op >> 12) & 0xF), ((op >> 3) & 0x10) | ((op >> 16) & 0xF), ((op >> 1) & 0x10) | (op & 0xF))
}

/// a lane by lane op over regs D regs (2 for a Q): reads n+i, m+i (and d+i when acc) as n{i}, m{i}, d{i}, and
/// writes d+i w/ what f gives for i
fn lanewise(regs: u32, (d, n, m): (u32, Option<u32>, Option<u32>), acc: bool, saturates: bool, f: impl Fn(u32) -> String) -> Op {
    let mut op = Op { saturates, ..Op::default() };
    for i in 0..regs {
        if let Some(n) = n {
            op.read(format!("n{i}"), n + i);
        }
        if let Some(m) = m {
            op.read(format!("m{i}"), m + i);
        }
        if acc {
            op.read(format!("d{i}"), d + i);
        }
        op.results.push((d + i, f(i)));
    }
    op
}

/// the number of D regs of a Q bit, None when a Q form names an odd reg
fn count(q: bool, registers: &[u32]) -> Option<u32> {
    if q && registers.iter().any(|r| r & 1 != 0) { None } else { Some(if q { 2 } else { 1 }) }
}

fn int(name: &str, e: u32, u: u32, a: &str, b: &str) -> String {
    format!("s32n_int(S32N_{name}, {e}, {u}, {a}, {b}, &qc)")
}

/// the cond 0xF data processing space (0xF2/0xF3)
pub(super) fn data_processing(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    match decode(op) {
        Some(lowered) => emit_op(out, scope, &lowered),
        None => undefined(out, scope, a, op),
    }
}

fn decode(op: u32) -> Option<Op> {
    let u = (op >> 24) & 1;
    let a = (op >> 19) & 0x1F;
    let b = (op >> 8) & 0xF;
    let c = (op >> 4) & 0xF;
    if a & 0x10 == 0 {
        return three_same(op);
    }
    if a & 0x17 == 0x10 && c & 0x9 == 0x1 {
        return modified_immediate(op);
    }
    if c & 1 == 1 {
        return shift(op);
    }
    if a & 0x16 != 0x16 {
        return match c & 0x5 {
            0 => three_different(op),
            4 => scalar(op),
            _ => None,
        };
    }
    if u == 0 {
        return extract(op);
    }
    if b & 0x8 == 0 {
        two_misc(op)
    } else if b & 0xC == 0x8 {
        table(op)
    } else if b == 0xC && c & 0x9 == 0 {
        duplicate_scalar(op)
    } else {
        None
    }
}

/// does the lowering take the NEON word (data processing, load/store or a cp11 transfer) as a defined instr, not
/// Undefined (the oracle draws only these: dynarmic asserts on many of the Undefined ones)
pub fn defined(op: u32) -> bool {
    if op & 0xFE00_0000 == 0xF200_0000 {
        return decode(op).is_some();
    }
    if op & 0xFF10_0000 == 0xF400_0000 {
        let mut out = String::new();
        return !lowers_undefined(&mut out, op, |out, scope| load_store(out, scope, 0, op));
    }
    if op >> 28 != 0xF && op & 0x0F00_0F10 == 0x0E00_0B10 {
        let mut out = String::new();
        return !lowers_undefined(&mut out, op, |out, scope| transfer(out, scope, 0, op));
    }
    false
}

/// lowers op w/ an empty Switch32 scope and tells whether it came out Undefined
fn lowers_undefined(out: &mut String, _op: u32, lower: impl Fn(&mut String, &Scope) -> bool) -> bool {
    let (labels, functions) = (Default::default(), Default::default());
    let (interpreted, accesses) = (Default::default(), Default::default());
    let scope = Scope {
        labels: &labels,
        functions: &functions,
        prefix: "",
        relative: false,
        interpreted: &interpreted,
        accesses: &accesses,
        plan: None,
        target: crate::Target::Switch32,
    };
    lower(out, &scope);
    out.contains("UNDEFINED32(")
}

/// is the word one of the crypto extension's (AES, SHA-1, SHA-256, VMULL.P64), for the census
pub fn crypto(op: u32) -> bool {
    if op & 0xFE00_0000 != 0xF200_0000 {
        return false;
    }
    let (u, a, b, c) = ((op >> 24) & 1, (op >> 19) & 0x1F, (op >> 8) & 0xF, (op >> 4) & 0xF);
    if a & 0x10 == 0 {
        return b == 12 && c & 1 == 0;
    }
    if (a & 0x17 == 0x10 && c & 0x9 == 0x1) || c & 1 == 1 {
        return false;
    }
    if a & 0x16 != 0x16 {
        return c & 0x5 == 0 && b == 14 && (op >> 20) & 3 == 2;
    }
    let (size, opc1, misc) = ((op >> 18) & 3, (op >> 16) & 3, (op >> 7) & 0xF);
    u == 1 && b & 0x8 == 0 && matches!((size, opc1, misc), (0, 0, 6 | 7) | (2, 1, 5) | (2, 2, 7))
}

/// three regs of the same length
fn three_same(op: u32) -> Option<Op> {
    let u = (op >> 24) & 1;
    let size = (op >> 20) & 3;
    let opc = (op >> 8) & 0xF;
    let bit = (op >> 4) & 1;
    let q = op & (1 << 6) != 0;
    let (d, n, m) = fields(op);
    let regs = count(q, &[d, n, m])?;
    let e = 8 << size;
    let narrow = size < 3;
    let all = (d, Some(n), Some(m));
    // integer op over n and m, lanes u
    let integer = |name: &'static str, ok: bool, saturates: bool, signed: u32| -> Option<Op> {
        ok.then(|| lanewise(regs, all, false, saturates, |i| int(name, e, signed, &format!("n{i}"), &format!("m{i}"))))
    };
    // single-precision op (size bit 0 is F16, not on the Switch), over n, m and d for the accumulating ones
    let float = |name: &'static str| -> Option<Op> {
        let acc = matches!(name, "FMLA" | "FMLS" | "FFMA" | "FFMS");
        (size & 1 == 0).then(|| {
            lanewise(regs, all, acc, false, |i| {
                format!("s32n_float(S32N_{name}, n{i}, m{i}, {})", if acc { format!("d{i}") } else { "0".to_owned() })
            })
        })
    };
    let float_pairwise = |name: &'static str| -> Option<Op> {
        (size & 1 == 0 && !q).then(|| lanewise(1, all, false, false, |_| format!("s32n_float_pairwise(S32N_{name}, n0, m0)")))
    };
    let high = size & 2 != 0;
    match (opc, bit) {
        (0, 0) => integer("HADD", narrow, false, u),
        (0, 1) => integer("QADD", true, true, u),
        (1, 0) => integer("RHADD", narrow, false, u),
        (1, 1) => {
            let expression = |i: u32| -> String {
                let (n, m, d) = (format!("n{i}"), format!("m{i}"), format!("d{i}"));
                match (u, size) {
                    (0, 0) => format!("{n} & {m}"),
                    (0, 1) => format!("{n} & ~{m}"),
                    (0, 2) => format!("{n} | {m}"),
                    (0, _) => format!("{n} | ~{m}"),
                    (_, 0) => format!("{n} ^ {m}"),
                    (_, 1) => format!("({d} & {n}) | (~{d} & {m})"),
                    (_, 2) => format!("({d} & ~{m}) | ({n} & {m})"),
                    _ => format!("({d} & {m}) | ({n} & ~{m})"),
                }
            };
            // vorr d, n, n is vmov: one read
            if u == 0 && size == 2 && n == m {
                return Some(lanewise(regs, (d, Some(n), None), false, false, |i| format!("n{i}")));
            }
            Some(lanewise(regs, all, u == 1 && size != 0, false, expression))
        }
        (2, 0) => integer("HSUB", narrow, false, u),
        (2, 1) => integer("QSUB", true, true, u),
        (3, 0) => integer("CGT", narrow, false, u),
        (3, 1) => integer("CGE", narrow, false, u),
        // the shifts by reg shift m's lanes by n's
        (4 | 5, _) => {
            let name = ["SHL", "QSHL", "RSHL", "QRSHL"][(((opc & 1) << 1) | bit) as usize];
            Some(lanewise(regs, all, false, bit == 1, |i| int(name, e, u, &format!("m{i}"), &format!("n{i}"))))
        }
        (6, _) => integer(if bit == 0 { "MAX" } else { "MIN" }, narrow, false, u),
        (7, 0) => integer("ABD", narrow, false, u),
        (7, 1) => narrow.then(|| {
            lanewise(regs, all, true, false, |i| int("ADD", e, 0, &format!("d{i}"), &int("ABD", e, u, &format!("n{i}"), &format!("m{i}"))))
        }),
        (8, 0) => integer(if u == 0 { "ADD" } else { "SUB" }, true, false, 0),
        (8, 1) => integer(if u == 0 { "TST" } else { "CEQ" }, narrow, false, 0),
        (9, 0) => narrow.then(|| {
            let name = if u == 0 { "ADD" } else { "SUB" };
            lanewise(regs, all, true, false, |i| int(name, e, 0, &format!("d{i}"), &int("MUL", e, 0, &format!("n{i}"), &format!("m{i}"))))
        }),
        (9, 1) if u == 0 => integer("MUL", narrow, false, 0),
        (9, 1) => integer("PMUL", size == 0, false, 1),
        (10, _) => (narrow && !q).then(|| {
            let name = if bit == 0 { "MAX" } else { "MIN" };
            lanewise(1, all, false, false, |_| format!("s32n_pairwise(S32N_{name}, {e}, {u}, n0, m0)"))
        }),
        (11, 0) => integer(if u == 0 { "QDMULH" } else { "QRDMULH" }, matches!(size, 1 | 2), true, 0),
        (11, 1) if u == 0 => {
            (narrow && !q).then(|| lanewise(1, all, false, false, |_| format!("s32n_pairwise(S32N_ADD, {e}, 0, n0, m0)")))
        }
        (12, 0) => sha3(op, u, size, q, (d, n, m)),
        (12, 1) if u == 0 => float(if high { "FFMS" } else { "FFMA" }),
        (13, 0) if u == 0 => float(if high { "FSUB" } else { "FADD" }),
        (13, 0) if !high => float_pairwise("FADD"),
        (13, 0) => float("FABD"),
        (13, 1) if u == 0 => float(if high { "FMLS" } else { "FMLA" }),
        (13, 1) if !high => float("FMUL"),
        (14, 0) if u == 0 && !high => float("FCEQ"),
        (14, 0) if u == 1 => float(if high { "FCGT" } else { "FCGE" }),
        (14, 1) if u == 1 => float(if high { "FACGT" } else { "FACGE" }),
        (15, 0) if u == 0 => float(if high { "FMIN" } else { "FMAX" }),
        (15, 0) => float_pairwise(if high { "FMIN" } else { "FMAX" }),
        (15, 1) if u == 0 => float(if high { "FRSQRTS" } else { "FRECPS" }),
        (15, 1) => float(if high { "FMINNM" } else { "FMAXNM" }),
        _ => None,
    }
}

/// SHA1C, SHA1P, SHA1M, SHA1SU0 (u 0) and SHA256H, SHA256H2, SHA256SU1 (u 1), Q regs
fn sha3(_op: u32, u: u32, size: u32, q: bool, (d, n, m): (u32, u32, u32)) -> Option<Op> {
    if !q || (d | n | m) & 1 != 0 {
        return None;
    }
    let name = match (u, size) {
        (0, 0) => "SHA1C",
        (0, 1) => "SHA1P",
        (0, 2) => "SHA1M",
        (0, _) => "SHA1SU0",
        (_, 0) => "SHA256H",
        (_, 1) => "SHA256H2",
        (_, 2) => "SHA256SU1",
        _ => return None,
    };
    let mut lowered = Op::default();
    for (name, reg) in [("d0", d), ("d1", d + 1), ("n0", n), ("n1", n + 1), ("m0", m), ("m1", m + 1)] {
        lowered.read(name.to_owned(), reg);
    }
    let call = format!("s32n_sha(S32N_{name}, d0, d1, n0, n1, m0, m1)");
    lowered.results.push((d, format!("{call}.lo")));
    lowered.results.push((d + 1, format!("{call}.hi")));
    Some(lowered)
}

/// AdvSIMDExpandImm: the 64 bits of a modified immediate, None for the one undefined form
pub(super) fn expand_immediate(op_bit: u32, cmode: u32, imm8: u32) -> Option<u64> {
    let imm = imm8 as u64;
    let twice = |x: u64| x | (x << 32);
    Some(match cmode >> 1 {
        0b000 => twice(imm),
        0b001 => twice(imm << 8),
        0b010 => twice(imm << 16),
        0b011 => twice(imm << 24),
        0b100 => imm * 0x0001_0001_0001_0001,
        0b101 => (imm << 8) * 0x0001_0001_0001_0001,
        0b110 if cmode & 1 == 0 => twice(imm << 8 | 0xFF),
        0b110 => twice(imm << 16 | 0xFFFF),
        _ => match (cmode & 1, op_bit) {
            (0, 0) => imm * 0x0101_0101_0101_0101,
            (0, _) => (0..8).filter(|bit| imm & (1 << bit) != 0).map(|bit| 0xFFu64 << (8 * bit)).sum(),
            (_, 0) => {
                let b6 = (imm >> 6) & 1;
                let single = (imm >> 7) << 31 | (b6 ^ 1) << 30 | (if b6 != 0 { 0x1F } else { 0 }) << 25 | (imm & 0x3F) << 19;
                twice(single)
            }
            _ => return None,
        },
    })
}

/// one reg and a modified immediate: VMOV, VMVN, VORR, VBIC
fn modified_immediate(op: u32) -> Option<Op> {
    let cmode = (op >> 8) & 0xF;
    let op_bit = (op >> 5) & 1;
    let q = op & (1 << 6) != 0;
    let (d, _, _) = fields(op);
    let regs = count(q, &[d])?;
    let imm8 = ((op >> 17) & 0x80) | ((op >> 12) & 0x70) | (op & 0xF);
    let imm = expand_immediate(op_bit, cmode, imm8)?;
    let none = (d, None, None);
    if cmode < 12 && cmode & 1 == 1 {
        // vorr and vbic
        let (operator, constant) = if op_bit == 0 { ("|", imm) } else { ("&", !imm) };
        return Some(lanewise(regs, none, true, false, |i| format!("d{i} {operator} 0x{constant:016X}ull")));
    }
    // vmov, vmvn (op 1 inverts, but not the i64 form)
    let constant = if op_bit == 1 && cmode != 14 { !imm } else { imm };
    Some(lanewise(regs, none, false, false, |_| format!("0x{constant:016X}ull")))
}

/// two regs and a shift amount
fn shift(op: u32) -> Option<Op> {
    let u = (op >> 24) & 1;
    let long = (op >> 7) & 1;
    let imm6 = (op >> 16) & 0x3F;
    let opc = (op >> 8) & 0xF;
    let q = op & (1 << 6) != 0;
    let (d, _, m) = fields(op);
    let e = match (long, imm6) {
        (1, _) => 64,
        (_, 32..) => 32,
        (_, 16..) => 16,
        (_, 8..) => 8,
        _ => return None,
    };
    let right = if e == 64 { 64 - imm6 } else { 2 * e - imm6 };
    let left = if e == 64 { imm6 } else { imm6 - e };
    let pair = (d, None, Some(m));
    let shifted = |name: &str, signed: u32, amount: u32, i: u32, old: bool| {
        let old = if old { format!("d{i}") } else { "0".to_owned() };
        format!("s32n_shift(S32N_{name}, {e}, {signed}, {amount}, m{i}, {old}, &qc)")
    };
    match opc {
        0..=7 => {
            let regs = count(q, &[d, m])?;
            let (name, signed, amount, acc, saturates) = match (opc, u) {
                (0, _) => ("SHR", u, right, false, false),
                (1, _) => ("SHR", u, right, true, false),
                (2, _) => ("RSHR", u, right, false, false),
                (3, _) => ("RSHR", u, right, true, false),
                (4, 1) => ("SRI", 0, right, true, false),
                (5, 0) => ("SHLI", 0, left, false, false),
                (5, _) => ("SLI", 0, left, true, false),
                (6, 1) => ("QSHLU", 0, left, false, true),
                (7, _) => ("QSHLI", u, left, false, true),
                _ => return None,
            };
            // vsra and vrsra add to d, vsri and vsli insert into it
            let adds = matches!(opc, 1 | 3);
            Some(lanewise(regs, pair, acc, saturates, |i| {
                let value = shifted(name, signed, amount, i, matches!(opc, 4 | 5) && acc);
                if adds { int("ADD", e, 0, &format!("d{i}"), &value) } else { value }
            }))
        }
        8 | 9 => {
            if long == 1 || m & 1 != 0 {
                return None;
            }
            let round = (op >> 6) & 1;
            // vshrn/vrshrn (u 0, opc 8), vqshrun/vqrshrun (u 1, opc 8), vqshrn/vqrshrn (opc 9)
            let (source_unsigned, saturates, destination_unsigned) = match (opc, u) {
                (8, 0) => (1, 0, 0),
                (8, _) => (0, 1, 1),
                _ => (u, 1, u),
            };
            let mut lowered = lanewise(1, (d, None, Some(m)), false, saturates == 1, |_| {
                format!("s32n_shift_narrow({e}, {source_unsigned}, {saturates}, {destination_unsigned}, {round}, {right}, m0, m1, &qc)")
            });
            lowered.read("m1".to_owned(), m + 1);
            Some(lowered)
        }
        // vshll and vmovl (shift 0)
        10 if long == 0 && !q => {
            if d & 1 != 0 {
                return None;
            }
            let mut lowered = Op::default();
            lowered.read("m0".to_owned(), m);
            for half in 0..2 {
                let widened = format!("s32n_widen({e}, {u}, m0, {half})");
                let value = if left == 0 { widened } else { format!("s32n_shift(S32N_SHLI, {}, 0, {left}, {widened}, 0, &qc)", 2 * e) };
                lowered.results.push((d + half, value));
            }
            Some(lowered)
        }
        // vcvt between f32 and fixed point
        14 | 15 if long == 0 && e == 32 => {
            let regs = count(q, &[d, m])?;
            let fraction = 64 - imm6;
            let name = match (opc, u) {
                (14, 0) => "STOF",
                (14, _) => "UTOF",
                (_, 0) => "FTOS",
                _ => "FTOU",
            };
            Some(lanewise(regs, pair, false, false, |i| format!("s32n_float_unary(S32N_{name}, m{i}, {fraction})")))
        }
        _ => None,
    }
}

/// three regs of different lengths: the long (Q from two D), wide (Q from Q and D) and narrow (D from two Q) ops
fn three_different(op: u32) -> Option<Op> {
    let u = (op >> 24) & 1;
    let size = (op >> 20) & 3;
    let opc = (op >> 8) & 0xF;
    let (d, n, m) = fields(op);
    let e = 8 << size;
    let wide = 2 * e;
    let widen = |x: &str, half: u32, signed: u32| format!("s32n_widen({e}, {signed}, {x}, {half})");
    let mut lowered = Op::default();
    // the Q result's two halves from f(half)
    let long = |lowered: &mut Op, reads: &[(&str, u32)], f: &dyn Fn(u32) -> String| -> Option<()> {
        if d & 1 != 0 {
            return None;
        }
        for (name, reg) in reads {
            lowered.read((*name).to_owned(), *reg);
        }
        for half in 0..2 {
            lowered.results.push((d + half, f(half)));
        }
        Some(())
    };
    let acc = |half: u32| format!("d{half}");
    match opc {
        0 | 2 => {
            let name = if opc == 0 { "ADD" } else { "SUB" };
            long(&mut lowered, &[("n0", n), ("m0", m)], &|h| int(name, wide, 0, &widen("n0", h, u), &widen("m0", h, u)))?;
        }
        1 | 3 => {
            if n & 1 != 0 {
                return None;
            }
            let name = if opc == 1 { "ADD" } else { "SUB" };
            long(&mut lowered, &[("n0", n), ("n1", n + 1), ("m0", m)], &|h| int(name, wide, 0, &format!("n{h}"), &widen("m0", h, u)))?;
        }
        4 | 6 => {
            if n & 1 != 0 || m & 1 != 0 {
                return None;
            }
            let name = if opc == 4 { "ADD" } else { "SUB" };
            let kind = if u == 1 { "NARROW_HIGH_ROUND" } else { "NARROW_HIGH" };
            for (name, reg) in [("n0", n), ("n1", n + 1), ("m0", m), ("m1", m + 1)] {
                lowered.read(name.to_owned(), reg);
            }
            let (low, high) = (int(name, wide, 0, "n0", "m0"), int(name, wide, 0, "n1", "m1"));
            lowered.results.push((d, format!("s32n_narrow(S32N_{kind}, {e}, {low}, {high}, &qc)")));
        }
        5 | 7 => {
            let reads = [("n0", n), ("m0", m), ("d0", d), ("d1", d + 1)];
            let reads = if opc == 5 { &reads[..] } else { &reads[..2] };
            long(&mut lowered, reads, &|h| {
                let difference = int("ABD", wide, u, &widen("n0", h, u), &widen("m0", h, u));
                if opc == 5 { int("ADD", wide, 0, &acc(h), &difference) } else { difference }
            })?;
        }
        8 | 10 | 12 => {
            let reads = [("n0", n), ("m0", m), ("d0", d), ("d1", d + 1)];
            let reads = if opc == 12 { &reads[..2] } else { &reads[..] };
            long(&mut lowered, reads, &|h| {
                let product = int("MUL", wide, 0, &widen("n0", h, u), &widen("m0", h, u));
                match opc {
                    8 => int("ADD", wide, 0, &acc(h), &product),
                    10 => int("SUB", wide, 0, &acc(h), &product),
                    _ => product,
                }
            })?;
        }
        9 | 11 | 13 => {
            if u == 1 || !matches!(size, 1 | 2) {
                return None;
            }
            let reads = [("n0", n), ("m0", m), ("d0", d), ("d1", d + 1)];
            let reads = if opc == 13 { &reads[..2] } else { &reads[..] };
            long(&mut lowered, reads, &|h| {
                let product = int("QDMUL", wide, 0, &widen("n0", h, 0), &widen("m0", h, 0));
                match opc {
                    9 => int("QADD", wide, 0, &acc(h), &product),
                    11 => int("QSUB", wide, 0, &acc(h), &product),
                    _ => product,
                }
            })?;
            lowered.saturates = true;
        }
        14 if u == 0 && size == 0 => {
            long(&mut lowered, &[("n0", n), ("m0", m)], &|h| int("PMUL", 16, 1, &widen("n0", h, 1), &widen("m0", h, 1)))?;
        }
        14 if u == 0 && size == 2 => {
            long(&mut lowered, &[("n0", n), ("m0", m)], &|h| format!("s32n_pmull64(n0, m0).{}", if h == 0 { "lo" } else { "hi" }))?;
        }
        _ => return None,
    }
    Some(lowered)
}

/// two regs and a scalar: VMLA, VMLS, VMUL (int and f32, Q when U), the long and doubling forms, VQ(R)DMULH
fn scalar(op: u32) -> Option<Op> {
    let u = (op >> 24) & 1;
    let size = (op >> 20) & 3;
    let opc = (op >> 8) & 0xF;
    let (d, n, _) = fields(op);
    if size == 0 {
        return None;
    }
    let e = 8 << size;
    let (reg_m, index) = if size == 1 { (op & 7, ((op >> 4) & 2) | ((op >> 3) & 1)) } else { (op & 0xF, (op >> 5) & 1) };
    let s = format!("s32n_dup({e}, s32n_lane(m0, {e}, {index}))");
    let q = u == 1;
    let float = opc & 1 == 1 && matches!(opc, 1 | 5 | 9);
    if float && size != 2 {
        return None;
    }
    let mut lowered = match opc {
        0 | 1 | 4 | 5 | 8 | 9 | 12 | 13 => {
            let regs = count(q, &[d, n])?;
            let acc = matches!(opc, 0 | 1 | 4 | 5);
            let saturates = matches!(opc, 12 | 13);
            lanewise(regs, (d, Some(n), None), acc, saturates, |i| {
                let (vn, vd) = (format!("n{i}"), format!("d{i}"));
                match opc {
                    0 => int("ADD", e, 0, &vd, &int("MUL", e, 0, &vn, &s)),
                    4 => int("SUB", e, 0, &vd, &int("MUL", e, 0, &vn, &s)),
                    1 => format!("s32n_float(S32N_FMLA, {vn}, {s}, {vd})"),
                    5 => format!("s32n_float(S32N_FMLS, {vn}, {s}, {vd})"),
                    8 => int("MUL", e, 0, &vn, &s),
                    9 => format!("s32n_float(S32N_FMUL, {vn}, {s}, 0)"),
                    12 => int("QDMULH", e, 0, &vn, &s),
                    _ => int("QRDMULH", e, 0, &vn, &s),
                }
            })
        }
        2 | 3 | 6 | 7 | 10 | 11 => {
            if d & 1 != 0 || (matches!(opc, 3 | 7 | 11) && u == 1) {
                return None;
            }
            let signed = if matches!(opc, 3 | 7 | 11) { 0 } else { u };
            let wide = 2 * e;
            let mut lowered = Op { saturates: matches!(opc, 3 | 7 | 11), ..Op::default() };
            lowered.read("n0".to_owned(), n);
            if !matches!(opc, 10 | 11) {
                lowered.read("d0".to_owned(), d);
                lowered.read("d1".to_owned(), d + 1);
            }
            for h in 0..2 {
                let (wn, ws) = (format!("s32n_widen({e}, {signed}, n0, {h})"), format!("s32n_widen({e}, {signed}, {s}, {h})"));
                let product = int(if matches!(opc, 3 | 7 | 11) { "QDMUL" } else { "MUL" }, wide, 0, &wn, &ws);
                let vd = format!("d{h}");
                let value = match opc {
                    2 => int("ADD", wide, 0, &vd, &product),
                    6 => int("SUB", wide, 0, &vd, &product),
                    3 => int("QADD", wide, 0, &vd, &product),
                    7 => int("QSUB", wide, 0, &vd, &product),
                    _ => product,
                };
                lowered.results.push((d + h, value));
            }
            lowered
        }
        _ => return None,
    };
    lowered.read("m0".to_owned(), reg_m);
    Some(lowered)
}

/// VEXT (U 0 in the 1x11x space)
fn extract(op: u32) -> Option<Op> {
    if op & 0x10 != 0 {
        return None;
    }
    let imm = (op >> 8) & 0xF;
    let q = op & (1 << 6) != 0;
    let (d, n, m) = fields(op);
    let regs = count(q, &[d, n, m])?;
    if !q && imm > 7 {
        return None;
    }
    let mut lowered = Op::default();
    for i in 0..regs {
        lowered.read(format!("n{i}"), n + i);
        lowered.read(format!("m{i}"), m + i);
    }
    if q {
        for which in 0..2 {
            lowered.results.push((d + which, format!("s32n_ext_q({imm}, n0, n1, m0, m1, {which})")));
        }
    } else if imm == 0 {
        lowered.results.push((d, "n0".to_owned()));
    } else {
        lowered.results.push((d, format!("(n0 >> {}) | (m0 << {})", 8 * imm, 64 - 8 * imm)));
    }
    Some(lowered)
}

/// VTBL and VTBX
fn table(op: u32) -> Option<Op> {
    let length = ((op >> 8) & 3) + 1;
    let tbx = (op >> 6) & 1;
    let (d, n, m) = fields(op);
    if n + length > 32 {
        return None;
    }
    let mut lowered = Op::default();
    let mut tables = Vec::new();
    for i in 0..4 {
        if i < length {
            lowered.read(format!("t{i}"), n + i);
            tables.push(format!("t{i}"));
        } else {
            tables.push("0".to_owned());
        }
    }
    lowered.read("m0".to_owned(), m);
    let old = if tbx == 1 {
        lowered.read("d0".to_owned(), d);
        "d0"
    } else {
        "0"
    };
    lowered.results.push((d, format!("s32n_tbl({length}, {tbx}, {}, m0, {old})", tables.join(", "))));
    Some(lowered)
}

/// VDUP of a scalar
fn duplicate_scalar(op: u32) -> Option<Op> {
    let imm4 = (op >> 16) & 0xF;
    let (e, index) = if imm4 & 1 != 0 {
        (8, imm4 >> 1)
    } else if imm4 & 2 != 0 {
        (16, imm4 >> 2)
    } else if imm4 & 4 != 0 {
        (32, imm4 >> 3)
    } else {
        return None;
    };
    let q = op & (1 << 6) != 0;
    let (d, _, m) = fields(op);
    let regs = count(q, &[d])?;
    let mut lowered = Op::default();
    lowered.read("m0".to_owned(), m);
    for i in 0..regs {
        lowered.results.push((d + i, format!("s32n_dup({e}, s32n_lane(m0, {e}, {index}))")));
    }
    Some(lowered)
}

/// the two-reg misc ops (U 1 in the 1x11x space, bit 11 clear)
fn two_misc(op: u32) -> Option<Op> {
    let size = (op >> 18) & 3;
    let opc1 = (op >> 16) & 3;
    let misc = (op >> 7) & 0xF;
    let bit6 = (op >> 6) & 1;
    let q = bit6 == 1;
    let (d, _, m) = fields(op);
    let e = 8 << size;
    let pair = (d, None, Some(m));
    let lanes = |ok: bool, acc: bool, saturates: bool, f: &dyn Fn(u32) -> String| -> Option<Op> {
        if !ok {
            return None;
        }
        let regs = count(q, &[d, m])?;
        Some(lanewise(regs, pair, acc, saturates, f))
    };
    match (opc1, misc) {
        (0, 0..=2) => {
            let group = [64, 32, 16][misc as usize];
            lanes(misc + size < 3, false, false, &|i| format!("s32n_rev({group}, {e}, m{i})"))
        }
        (0, 4 | 5) => lanes(size < 3, false, false, &|i| format!("s32n_paddl({e}, {}, m{i})", misc & 1)),
        (0, 6 | 7) => {
            if size != 0 || (d | m) & 1 != 0 {
                return None;
            }
            let name = ["AESE", "AESD", "AESMC", "AESIMC"][(((misc & 1) << 1) | bit6) as usize];
            let mut lowered = Op::default();
            for (name, reg) in [("d0", d), ("d1", d + 1), ("m0", m), ("m1", m + 1)] {
                lowered.read(name.to_owned(), reg);
            }
            let call = format!("s32n_aes(S32N_{name}, d0, d1, m0, m1)");
            lowered.results.push((d, format!("{call}.lo")));
            lowered.results.push((d + 1, format!("{call}.hi")));
            Some(lowered)
        }
        (0, 8 | 9) => lanes(size < 3, false, false, &|i| format!("s32n_unary(S32N_{}, {e}, m{i}, &qc)", if misc == 8 { "CLS" } else { "CLZ" })),
        (0, 10) => lanes(size == 0, false, false, &|i| format!("s32n_unary(S32N_CNT, 8, m{i}, &qc)")),
        (0, 11) => lanes(size == 0, false, false, &|i| format!("~m{i}")),
        (0, 12 | 13) => lanes(size < 3, true, false, &|i| {
            int("ADD", 2 * e, 0, &format!("d{i}"), &format!("s32n_paddl({e}, {}, m{i})", misc & 1))
        }),
        (0, 14 | 15) => lanes(size < 3, false, true, &|i| format!("s32n_unary(S32N_{}, {e}, m{i}, &qc)", if misc == 14 { "QABS" } else { "QNEG" })),
        (1, 5) if misc == 5 && size == 2 && q => {
            if (d | m) & 1 != 0 {
                return None;
            }
            let mut lowered = Op::default();
            lowered.read("m0".to_owned(), m);
            lowered.results.push((d, "s32n_sha(S32N_SHA1H, 0, 0, 0, 0, m0, 0).lo".to_owned()));
            lowered.results.push((d + 1, "0".to_owned()));
            Some(lowered)
        }
        (1, _) => {
            let float = misc & 8 != 0;
            let kind = misc & 7;
            if kind == 5 {
                return None;
            }
            if float {
                lanes(size == 2, false, false, &|i| match kind {
                    6 => format!("m{i} & 0x7FFFFFFF7FFFFFFFull"),
                    7 => format!("m{i} ^ 0x8000000080000000ull"),
                    _ => {
                        let name = ["FCGT", "FCGE", "FCEQ", "FCLE", "FCLT"][kind as usize];
                        format!("s32n_float(S32N_{name}, m{i}, 0, 0)")
                    }
                })
            } else {
                let name = ["CGT0", "CGE0", "CEQ0", "CLE0", "CLT0", "", "ABS", "NEG"][kind as usize];
                lanes(size < 3, false, false, &|i| format!("s32n_unary(S32N_{name}, {e}, m{i}, &qc)"))
            }
        }
        (2, 0) => {
            let regs = count(q, &[d, m])?;
            if size != 0 {
                return None;
            }
            let mut lowered = Op::default();
            for i in 0..regs {
                lowered.read(format!("d{i}"), d + i);
                lowered.read(format!("m{i}"), m + i);
            }
            for i in 0..regs {
                lowered.results.push((d + i, format!("m{i}")));
                lowered.results.push((m + i, format!("d{i}")));
            }
            Some(lowered)
        }
        (2, 1..=3) => {
            let regs = count(q, &[d, m])?;
            // vuzp and vzip of D regs w/ 32-bit lanes are UNDEFINED (vtrn is the same thing)
            if size == 3 || (!q && size == 2 && misc != 1) {
                return None;
            }
            let kind = ["", "TRN", "UZP", "ZIP"][misc as usize];
            let mut lowered = Op::default();
            for i in 0..regs {
                lowered.read(format!("d{i}"), d + i);
                lowered.read(format!("m{i}"), m + i);
            }
            let (d1, m1) = if q { ("d1", "m1") } else { ("0", "0") };
            let call = |which: u32| format!("s32n_permute(S32N_{kind}, {e}, {}, d0, {d1}, m0, {m1}, {which})", q as u8);
            for i in 0..regs {
                lowered.results.push((d + i, call(i)));
            }
            for i in 0..regs {
                lowered.results.push((m + i, call(regs + i)));
            }
            Some(lowered)
        }
        (2, 4 | 5) => {
            if size == 3 || m & 1 != 0 {
                return None;
            }
            let kind = match (misc, bit6) {
                (4, 0) => "NARROW",
                (4, _) => "NARROW_SU",
                (_, 0) => "NARROW_SS",
                _ => "NARROW_UU",
            };
            let mut lowered = Op { saturates: kind != "NARROW", ..Op::default() };
            lowered.read("m0".to_owned(), m);
            lowered.read("m1".to_owned(), m + 1);
            lowered.results.push((d, format!("s32n_narrow(S32N_{kind}, {e}, m0, m1, &qc)")));
            Some(lowered)
        }
        (2, 6) if bit6 == 0 => {
            if size == 3 || d & 1 != 0 {
                return None;
            }
            let mut lowered = Op::default();
            lowered.read("m0".to_owned(), m);
            for h in 0..2 {
                lowered.results.push((d + h, format!("s32n_shift(S32N_SHLI, {}, 0, {e}, s32n_widen({e}, 0, m0, {h}), 0, &qc)", 2 * e)));
            }
            Some(lowered)
        }
        (2, 7) => {
            if size != 2 || (d | m) & 1 != 0 {
                return None;
            }
            let name = if bit6 == 0 { "SHA1SU1" } else { "SHA256SU0" };
            let mut lowered = Op::default();
            for (name, reg) in [("d0", d), ("d1", d + 1), ("m0", m), ("m1", m + 1)] {
                lowered.read(name.to_owned(), reg);
            }
            let call = format!("s32n_sha(S32N_{name}, d0, d1, 0, 0, m0, m1)");
            lowered.results.push((d, format!("{call}.lo")));
            lowered.results.push((d + 1, format!("{call}.hi")));
            Some(lowered)
        }
        (2, 8..=15) if size == 2 => {
            // vrint{n,x,a,z,m,p}: s32_round's modes (x rounds to nearest as the standard FPSCR value has it)
            let mode = match misc & 7 {
                0 | 1 => 0,
                2 => 4,
                3 => 3,
                5 => 2,
                7 => 1,
                _ => return None,
            };
            lanes(true, false, false, &|i| format!("s32n_float_round(m{i}, {mode}, 0, 0)"))
        }
        (3, 0..=7) => {
            // vcvt{a,n,p,m}: bits 9:8 the mode, bit 7 unsigned
            let mode = [4, 0, 1, 2][((misc >> 1) & 3) as usize];
            let signed = 1 - (misc & 1);
            lanes(size == 2, false, false, &|i| format!("s32n_float_round(m{i}, {mode}, 1, {signed})"))
        }
        (3, 8..=11) => {
            let name = match misc {
                8 => "URECPE",
                9 => "URSQRTE",
                10 => "FRECPE",
                _ => "FRSQRTE",
            };
            lanes(size == 2, false, false, &|i| format!("s32n_float_unary(S32N_{name}, m{i}, 0)"))
        }
        (3, 12..=15) => {
            let name = ["STOF", "UTOF", "FTOS", "FTOU"][(misc & 3) as usize];
            lanes(size == 2, false, false, &|i| format!("s32n_float_unary(S32N_{name}, m{i}, 0)"))
        }
        _ => None,
    }
}

/// one element an element/structure load or store moves: bytes at p + offset, lane of D reg
struct Element {
    offset: u32,
    bytes: u32,
    reg: u32,
    lane: u32,
}

/// the C that moves one element between memory and its lane
fn move_element(scope: &Scope, load: bool, element: &Element) -> String {
    let bits = element.bytes * 8;
    let at = 2 * element.reg + element.lane * element.bytes / 4;
    let target = word(scope, at);
    let shift = (element.lane * bits) % 32;
    let address = format!("p + {}u", element.offset);
    match (load, element.bytes) {
        (true, 4) => format!("{target} = mem_read32(ctx, {address});"),
        (true, _) => {
            let mask = ((1u64 << bits) - 1) as u32;
            format!("{target} = ({target} & 0x{:08X}u) | ((uint32_t)mem_read{bits}(ctx, {address}) << {shift});", !(mask << shift))
        }
        (false, 4) => format!("mem_write32(ctx, {address}, {target});"),
        (false, _) => format!("mem_write{bits}(ctx, {address}, (uint{bits}_t)({target} >> {shift}));"),
    }
}

/// VLD1-4 and VST1-4 (0xF4 w/ bit 20 clear): multiple structures, one lane, all lanes (loads), w/ writeback
pub(super) fn load_store(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let rn = (op >> 16) & 0xF;
    let rm = op & 0xF;
    let load = op & (1 << 21) != 0;
    let (d, _, _) = fields(op);
    let plan = if rn == 15 {
        None
    } else if op & (1 << 23) == 0 {
        multiple(op, d)
    } else if (op >> 10) & 3 != 3 {
        single(op, d)
    } else if load {
        all_lanes(op, d)
    } else {
        None
    };
    let Some((transfer, total)) = plan else { return undefined(out, scope, a, op) };
    emit!(out, "    {{ uint32_t p = {};", reg(scope, rn, a + 8));
    match transfer {
        Transfer::Words(first, count) => {
            let list: Vec<String> = (2 * first..2 * (first + count)).map(|w| word(scope, w)).collect();
            words(out, load, &list);
        }
        Transfer::Elements(elements) => {
            for element in &elements {
                emit!(out, "    {}", move_element(scope, load, element));
            }
        }
        Transfer::Replicate { bytes, regs } => {
            let bits = bytes * 8;
            let spread = match bytes {
                1 => "v * 0x01010101u",
                2 => "v * 0x00010001u",
                _ => "v",
            };
            let mut line = format!("    {{ uint32_t v = mem_read{bits}(ctx, p), x = {spread};");
            for (reg, offset) in &regs {
                if *offset != 0 {
                    write!(line, " v = mem_read{bits}(ctx, p + {offset}u); x = {spread};").unwrap();
                }
                write!(line, " {} = x; {} = x;", word(scope, 2 * reg), word(scope, 2 * reg + 1)).unwrap();
            }
            line.push_str(" (void)v; }");
            emit!(out, "{line}");
        }
    }
    match rm {
        15 => {}
        13 => emit!(out, "    ctx->r[{rn}] = p + {total}u;"),
        _ => emit!(out, "    ctx->r[{rn}] = p + ctx->r[{rm}];"),
    }
    emit!(out, "    (void)p; }}");
    true
}

/// what a load or store moves
enum Transfer {
    /// count whole D regs from first, contiguous (VLD1/VST1 multiple)
    Words(u32, u32),
    Elements(Vec<Element>),
    /// all-lanes loads: each D reg w/ the element at its offset, replicated
    Replicate { bytes: u32, regs: Vec<(u32, u32)> },
}

/// multiple structures, and the bytes moved
fn multiple(op: u32, d: u32) -> Option<(Transfer, u32)> {
    let kind = (op >> 8) & 0xF;
    let size = (op >> 6) & 3;
    let align = (op >> 4) & 3;
    let (structure, regs, inc) = match kind {
        0b0111 if align & 2 == 0 => (1, 1, 1),
        0b1010 if align != 3 => (1, 2, 1),
        0b0110 if align & 2 == 0 => (1, 3, 1),
        0b0010 => (1, 4, 1),
        0b1000 | 0b1001 if align != 3 => (2, 1, kind - 0b0111),
        0b0011 => (2, 2, 2),
        0b0100 | 0b0101 if align & 2 == 0 => (3, 1, kind - 0b0011),
        0b0000 | 0b0001 => (4, 1, kind + 1),
        _ => return None,
    };
    if structure == 1 {
        if d + regs > 32 {
            return None;
        }
        return Some((Transfer::Words(d, regs), 8 * regs));
    }
    if size == 3 || d + regs - 1 + (structure - 1) * inc > 31 {
        return None;
    }
    let bytes = 1 << size;
    let mut elements = Vec::new();
    let mut offset = 0;
    for r in 0..regs {
        for lane in 0..8 / bytes {
            for k in 0..structure {
                elements.push(Element { offset, bytes, reg: d + r + k * inc, lane });
                offset += bytes;
            }
        }
    }
    Some((Transfer::Elements(elements), offset))
}

/// one lane of each of 1-4 regs
fn single(op: u32, d: u32) -> Option<(Transfer, u32)> {
    let size = (op >> 10) & 3;
    let structure = ((op >> 8) & 3) + 1;
    let ia = (op >> 4) & 0xF;
    let bytes = 1 << size;
    let (lane, spaced) = match size {
        0 => (ia >> 1, false),
        1 => (ia >> 2, ia & 2 != 0),
        _ => (ia >> 3, ia & 4 != 0),
    };
    let ok = match (structure, size) {
        (1, 0) => ia & 1 == 0,
        (1, 1) => ia & 2 == 0,
        (1, _) => ia & 4 == 0 && matches!(ia & 3, 0 | 3),
        (2, 2) => ia & 2 == 0,
        (3, 0 | 1) => ia & 1 == 0,
        (3, _) => ia & 3 == 0,
        (4, 2) => ia & 3 != 3,
        _ => true,
    };
    let inc = if structure > 1 && spaced { 2 } else { 1 };
    if !ok || d + (structure - 1) * inc > 31 {
        return None;
    }
    let elements = (0..structure).map(|k| Element { offset: k * bytes, bytes, reg: d + k * inc, lane }).collect();
    Some((Transfer::Elements(elements), structure * bytes))
}

/// one element to all lanes of 1-4 regs (loads only)
fn all_lanes(op: u32, d: u32) -> Option<(Transfer, u32)> {
    let structure = ((op >> 8) & 3) + 1;
    let size = (op >> 6) & 3;
    let t = (op >> 5) & 1;
    let aligned = (op >> 4) & 1;
    let ok = match structure {
        1 => size != 3 && !(size == 0 && aligned == 1),
        2 => size != 3,
        3 => size != 3 && aligned == 0,
        _ => !(size == 3 && aligned == 0),
    };
    if !ok {
        return None;
    }
    let bytes = if size == 3 { 4 } else { 1 << size };
    let regs: Vec<(u32, u32)> = if structure == 1 {
        (0..=t).map(|i| (d + i, 0)).collect()
    } else {
        (0..structure).map(|k| (d + k * (t + 1), k * bytes)).collect()
    };
    if regs.iter().any(|(reg, _)| *reg > 31) {
        return None;
    }
    Some((Transfer::Replicate { bytes, regs }, structure * bytes))
}

/// coprocessor 11's NEON transfers: VDUP from a core reg, and VMOV of an 8- or 16-bit lane (or 32-bit, the forms
/// a32v8 doesn't take) to and from a core reg
pub(super) fn transfer(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let rt = (op >> 12) & 0xF;
    let load = op & (1 << 20) != 0;
    let vreg = ((op >> 3) & 0x10) | ((op >> 16) & 0xF);
    if rt == 15 {
        return undefined(out, scope, a, op);
    }
    if !load && op & (1 << 23) != 0 {
        // vdup: bit 6 set is unallocated
        if op & (1 << 6) != 0 {
            return undefined(out, scope, a, op);
        }
        let q = op & (1 << 21) != 0;
        let value = match ((op >> 22) & 1, (op >> 5) & 1) {
            (0, 0) => format!("ctx->r[{rt}]"),
            (0, _) => format!("(ctx->r[{rt}] & 0xFFFFu) * 0x00010001u"),
            (1, 0) => format!("(ctx->r[{rt}] & 0xFFu) * 0x01010101u"),
            _ => return undefined(out, scope, a, op),
        };
        if q && vreg & 1 != 0 {
            return undefined(out, scope, a, op);
        }
        let words: Vec<String> = (2 * vreg..2 * vreg + if q { 4 } else { 2 }).map(|w| format!("{} = v;", word(scope, w))).collect();
        emit!(out, "    {{ uint32_t v = {value}; {} }}", words.join(" "));
        return true;
    }
    let (opc1, opc2) = ((op >> 21) & 3, (op >> 5) & 3);
    let (bits, index) = if opc1 & 2 != 0 {
        (8, ((opc1 & 1) << 2) | opc2)
    } else if opc2 & 1 != 0 {
        (16, ((opc1 & 1) << 1) | (opc2 >> 1))
    } else if opc2 == 0 {
        (32, opc1 & 1)
    } else {
        return undefined(out, scope, a, op);
    };
    let unsigned = op & (1 << 23) != 0;
    if (bits == 32 && unsigned && load) || (!load && unsigned) {
        return undefined(out, scope, a, op);
    }
    let lane = word(scope, 2 * vreg + index * bits / 32);
    let shift = (index * bits) % 32;
    let mask = if bits == 32 { u32::MAX } else { (1u32 << bits) - 1 };
    if load {
        let value = match (bits, unsigned) {
            (32, _) => lane,
            (_, true) => format!("({lane} >> {shift}) & 0x{mask:X}u"),
            (_, false) => format!("(uint32_t)(int32_t)(int{bits}_t)({lane} >> {shift})"),
        };
        emit!(out, "    ctx->r[{rt}] = {value};");
    } else if bits == 32 {
        emit!(out, "    {lane} = ctx->r[{rt}];");
    } else {
        emit!(out, "    {lane} = ({lane} & 0x{:08X}u) | ((ctx->r[{rt}] & 0x{mask:X}u) << {shift});", !(mask << shift));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_immediates_expand_as_arm_says() {
        assert_eq!(expand_immediate(0, 0b0000, 0xAB), Some(0x0000_00AB_0000_00AB));
        assert_eq!(expand_immediate(0, 0b1100, 0xAB), Some(0x0000_ABFF_0000_ABFF));
        assert_eq!(expand_immediate(0, 0b1101, 0xAB), Some(0x00AB_FFFF_00AB_FFFF));
        assert_eq!(expand_immediate(0, 0b1110, 0xAB), Some(0xABAB_ABAB_ABAB_ABAB));
        assert_eq!(expand_immediate(1, 0b1110, 0b1000_0001), Some(0xFF00_0000_0000_00FF));
        // vmov.f32 #1.0 is imm8 0x70
        assert_eq!(expand_immediate(0, 0b1111, 0x70), Some(0x3F80_0000_3F80_0000));
        assert_eq!(expand_immediate(1, 0b1111, 0x70), None);
    }
}
