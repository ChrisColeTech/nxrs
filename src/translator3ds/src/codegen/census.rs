//! what the lowering does with each instr of a unit, by encoding class (A32-W2): how many sites each class has,
//! how many go to the interpreter (INTERPRET) and how many are Undefined (UNDEFINED32). Every instr discovery
//! found is lowered once, alone, w/ the target's lowering (codegen's own, so the counts are the generated C's).
//! The classes are the ARMv8 A32 view of an encoding, whatever the target: under `Target::Ctr` a class that is
//! lowered w/o INTERPRET may still be lowered wrong (MOVW as MRS, LDA as LDREX), which is what the class shows.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::{Scope, arm, recompiles, thumb};
use crate::Target;
use crate::discover::{Analysis, Mode, Program};

/// one class's sites, those left to the interpreter and the Undefined ones
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Count {
    pub sites: usize,
    pub interpreted: usize,
    pub undefined: usize,
}

/// a unit's counts by class, plus a few interpreted opcodes per class to look at
#[derive(Debug, Default)]
pub struct Census {
    pub classes: BTreeMap<&'static str, Count>,
    pub examples: BTreeMap<&'static str, Vec<(u32, u32)>>,
    /// every NEON word left to the interpreter, w/ its number of sites (A32-W4's histogram)
    pub neon_words: BTreeMap<u32, usize>,
}

/// the classes that are NEON or its crypto (W4's), apart from the rest in the totals
pub const NEON: &[&str] = &["neon", "crypto"];

impl Census {
    /// sites left to the interpreter outside NEON
    pub fn interpreted_outside_neon(&self) -> usize {
        self.classes.iter().filter(|(class, _)| !NEON.contains(class)).map(|(_, count)| count.interpreted).sum()
    }

    /// NEON sites left to the interpreter
    pub fn interpreted_neon(&self) -> usize {
        self.classes.iter().filter(|(class, _)| NEON.contains(class)).map(|(_, count)| count.interpreted).sum()
    }

    pub fn undefined(&self) -> usize {
        self.classes.values().map(|count| count.undefined).sum()
    }

    pub fn sites(&self) -> usize {
        self.classes.values().map(|count| count.sites).sum()
    }
}

/// lowers every instr of the unit's funcs once under target and counts what happened, by class
pub fn census(program: &Program, analysis: &Analysis, target: Target) -> Census {
    let mut census = Census::default();
    let mut seen = BTreeSet::new();
    let functions = BTreeMap::new();
    for (&entry, function) in &analysis.functions {
        if !recompiles(entry, function) {
            continue;
        }
        let interpreted = RefCell::new(Vec::new());
        let accesses = RefCell::new(Vec::new());
        let scope = Scope {
            labels: &function.labels,
            functions: &functions,
            prefix: "",
            relative: false,
            interpreted: &interpreted,
            accesses: &accesses,
            plan: None,
            target,
        };
        for &address in &function.instructions {
            if !seen.insert((address, function.mode)) {
                continue;
            }
            let mut out = String::new();
            let (class, op) = if function.mode == Mode::Thumb {
                let op = program.text.read16(address).unwrap_or(0) as u32;
                let second = program.text.read16(address + 2).unwrap_or(0) as u32;
                thumb::lower(&mut out, &scope, address, op, second);
                ("thumb", op)
            } else {
                let op = program.text.read32(address).unwrap_or(0);
                arm::lower(&mut out, &scope, address, op);
                (class(op), op)
            };
            let count = census.classes.entry(class).or_default();
            count.sites += 1;
            if !interpreted.borrow().is_empty() {
                count.interpreted += 1;
                let examples = census.examples.entry(class).or_default();
                if examples.len() < 8 {
                    examples.push((address, op));
                }
                if NEON.contains(&class) {
                    *census.neon_words.entry(op).or_default() += 1;
                }
            }
            if out.contains("UNDEFINED32(") {
                count.undefined += 1;
            }
            interpreted.borrow_mut().clear();
            accesses.borrow_mut().clear();
        }
    }
    census
}

/// an A32 word's class as ARMv8 AArch32 reads it: "base" for what ARMv4-v6K already had, otherwise what it adds
pub fn class(op: u32) -> &'static str {
    if op >> 28 == 0xF {
        return unconditional_class(op);
    }
    match (op >> 25) & 7 {
        0b000 if op & 0x0F80_00F0 == 0x0180_0090 => {
            if (op >> 8) & 3 == 0b11 { "exclusive" } else { "acquire/release" }
        }
        0b000 if op & 0x0FF0_00F0 == 0x0060_0090 => "mls",
        0b000 if op & 0x0F90_0DF0 == 0x0100_0040 => "crc32",
        0b001 if op & 0x0FB0_0000 == 0x0300_0000 => "movw/movt",
        0b011 if op & 0x0FF0_00F0 == 0x07F0_00F0 => "udf",
        0b011 if op & 0x0FE0_0070 == 0x07C0_0010 || op & 0x0FA0_0070 == 0x07A0_0050 => "bitfield",
        0b011 if op & 0x0FD0_F0F0 == 0x0710_F010 => "divide",
        0b111 if op & (1 << 24) != 0 => {
            if matches!(op & 0x00FF_FFFF, 0x14 | 0x25 | 0x28) { "svc 0x14/0x25/0x28" } else { "svc" }
        }
        0b110 | 0b111 => coprocessor_class(op),
        _ => "base",
    }
}

fn unconditional_class(op: u32) -> &'static str {
    if super::neon::crypto(op) {
        "crypto"
    } else if op & 0xFE00_0000 == 0xF200_0000 || op & 0xFF10_0000 == 0xF400_0000 {
        "neon"
    } else if op & 0xFE00_0000 == 0xFA00_0000 {
        "base"
    } else if op & 0xFFF0_00F0 == 0xF570_0010 {
        "exclusive"
    } else if op & 0xFFFF_FF00 == 0xF57F_F000 {
        "barrier"
    } else if op & 0xFD30_F000 == 0xF510_F000 || op & 0xFD70_F000 == 0xF450_F000 {
        "hint"
    } else if op & 0xFF00_0E10 == 0xFE00_0A00 {
        "fp-armv8"
    } else {
        "other cond 0xF"
    }
}

fn coprocessor_class(op: u32) -> &'static str {
    let coprocessor = (op >> 8) & 0xF;
    let transfer = (op >> 25) & 7 == 0b111 && op & 0x10 != 0;
    match coprocessor {
        15 if op & 0x0FF0_0000 == 0x0C50_0000 => "cp15 counter",
        15 if transfer && (op >> 16) & 0xF == 7 => "cp15 barrier",
        15 => "cp15",
        10 | 11 => vfp_class(op, coprocessor == 11, transfer),
        _ => "other coprocessor",
    }
}

fn vfp_class(op: u32, double: bool, transfer: bool) -> &'static str {
    let load_store = (op >> 25) & 7 == 0b110;
    if transfer {
        // cp11 transfers other than vmov.32 of a scalar are NEON's (vdup, 8/16-bit lanes; vmrs/vmsr are cp10's)
        let scalar32 = op & 0x00C0_006F == 0;
        return match (double, scalar32) {
            (true, true) if op & (1 << 7) != 0 => "vfp d16-d31",
            (true, false) => "neon",
            _ => "base vfp",
        };
    }
    if load_store {
        let pair = (op >> 21) & 0x7F == 0b110_0010;
        let high = if pair { op & (1 << 5) != 0 } else { op & (1 << 22) != 0 };
        // vldr/vstr name one reg (their 8 bits are an offset), vldm/vstm a run of them
        let single = op & (1 << 24) != 0 && op & (1 << 21) == 0;
        let last = if pair || single { 0 } else { ((op >> 12) & 0xF | (high as u32) << 4) + (op & 0xFF) / 2 };
        return if double && (high || last > 16) { "vfp d16-d31" } else { "base vfp" };
    }
    if op & 0x0FB0_0EF0 == 0x0EB0_0A00 {
        return "vfpv3";
    }
    if matches!((op >> 20) & 0b1011, 0b1001 | 0b1010) {
        return "vfpv4 fused";
    }
    // the bits that name a double: d (22), n (7) and m (5); the one-operand forms have no n, and a conversion's
    // single side has none
    let mut doubles = 1 << 22 | 1 << 7 | 1 << 5;
    if op & 0x0FB0_0E50 == 0x0EB0_0A40 {
        let top = op & (1 << 7) != 0;
        let opc2 = (op >> 16) & 0xF;
        if matches!((opc2, top), (0b0110, _) | (0b0111, false) | (0b1100 | 0b1101, false) | (0b1010 | 0b1011 | 0b1110 | 0b1111, _)) {
            return "vfpv3";
        }
        doubles = match (opc2, top) {
            (0b0111, true) | (0b1100 | 0b1101, _) => 1 << 5,
            (0b1000, _) => 1 << 22,
            _ => 1 << 22 | 1 << 5,
        };
        // vcvt.f64.f32 (coprocessor 10) writes a double
        if !double && (opc2, top) == (0b0111, true) && op & (1 << 22) != 0 {
            return "vfp d16-d31";
        }
    }
    if double && op & doubles != 0 {
        return "vfp d16-d31";
    }
    "base vfp"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_name_what_armv8_adds() {
        // assembled by clang 23 --target=armv8a-linux-gnueabihf -march=armv8-a+crc -mfpu=crypto-neon-fp-armv8
        let cases: &[(u32, &str)] = &[
            (0xE301_0234, "movw/movt"),  // movw r0, #0x1234
            (0xE345_0678, "movw/movt"),  // movt r0, #0x5678
            (0xE192_1C9F, "acquire/release"), // lda r1, [r2]
            (0xE192_1F9F, "exclusive"),  // ldrex r1, [r2]
            (0xE141_0042, "crc32"),      // crc32w r0, r1, r2
            (0xEC51_0F1E, "cp15 counter"), // mrrc p15, #1, r0, r1, c14
            (0xEEB7_0A00, "vfpv3"),      // vmov.f32 s0, #1.0
            (0xFE30_0A81, "fp-armv8"),   // vselgt.f32 s0, s1, s2
            (0xEDD0_1B00, "vfp d16-d31"), // vldr d17, [r0]
            (0xF420_0A0F, "neon"),       // vld1.8 {d0, d1}, [r0]
            (0xE081_0002, "base"),       // add r0, r1, r2
            (0xEF00_0025, "svc 0x14/0x25/0x28"),
        ];
        for &(op, expected) in cases {
            assert_eq!(class(op), expected, "{op:08X}");
        }
    }
}
