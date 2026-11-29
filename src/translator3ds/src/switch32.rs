//! a 32-bit Switch module (an Elf32 NSO: main, subsdk*, sdk) as a Program for discovery (A32-W1)
//! the text is relocated at the module's base the way the loader leaves it (imports unresolved, 0), the words relocs
//! fill in are its slots, and the seeds are what the module itself says is code: the entry, DT_INIT/DT_FINI and the
//! preinit/init/fini arrays, defined FUNC (and global untyped) symbols, and every RELATIVE target in text
//! (AARCH32-SIZE §2's census seeds). Analyze it w/ `discover::analyze_for(.., Target::Switch32)`.

use std::collections::BTreeSet;

use translator::loader::elf32::{self, R_ARM_RELATIVE, STT_FUNC, STT_NOTYPE};
use translator::loader::Nso;

use crate::discover::{Program, Source};
use crate::image::Segment;

/// the module's Program at base (its layout base, `translator::loader::layout::layout_a32`)
pub fn program(nso: &Nso, base: u32) -> Result<Program, String> {
    let d = nso.dyn32.as_ref().ok_or("not a 32-bit (Elf32) module")?;
    let mut image = nso.image.clone();
    elf32::relocate(&mut image, base, d, &elf32::own_symbols(base))?;
    let (start, size) = nso.text;
    let text = Segment {
        base: base.wrapping_add(start as u32),
        bytes: image.get(start..start + size).ok_or("the text is outside the image")?.to_vec(),
    };
    let at = |offset: u32| base.wrapping_add(offset);
    let mut seeds = vec![(text.base, Source::Entry)];
    seeds.extend(d.init_fini(&nso.image).into_iter().map(|offset| (at(offset), Source::Entry)));
    let code_symbol = |s: &&elf32::Sym32| {
        s.defined() && (s.kind() == STT_FUNC || (s.kind() == STT_NOTYPE && s.bind() != 0 && !s.name.is_empty()))
    };
    seeds.extend(d.syms.iter().filter(code_symbol).map(|s| (at(s.value), Source::Export)));
    let relative = d.rels.iter().filter(|r| r.typ == R_ARM_RELATIVE);
    seeds.extend(relative.map(|r| (at(r.addend), Source::Relocation)));
    seeds.retain(|&(address, _)| text.contains(address & !1));
    let slots: BTreeSet<u32> = d.rels.iter().map(|r| at(r.off)).filter(|&a| text.contains(a)).collect();
    Ok(Program { text, seeds, slots: Some(slots) })
}

/// symbol name -> address of the module's defined symbols at base
pub fn symbol_addresses(nso: &Nso, base: u32) -> Vec<(String, u32)> {
    let Some(d) = &nso.dyn32 else { return Vec::new() };
    d.syms.iter().filter(|s| s.defined() && !s.name.is_empty()).map(|s| (s.name.clone(), base.wrapping_add(s.value))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::{self, Byte};
    use crate::Target;
    use translator::loader::elf32::*;

    const BASE: u32 = 0x0020_0000;

    fn put(image: &mut [u8], at: usize, value: u32) {
        image[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// an uncompressed Elf32 NSO: text 0..0x100 (entry branch, MOD0, then code), rodata 0x100..0x200 (dynamic,
    /// strings, hash), data 0x200..0x400 (symbols, rels, the init array)
    fn nso() -> Vec<u8> {
        let mut img = vec![0u8; 0x400];
        put(&mut img, 0, 0xEA00_0006); // b 0x20
        put(&mut img, 4, 0x10);
        img[0x10..0x14].copy_from_slice(b"MOD0");
        put(&mut img, 0x14, 0x100 - 0x10);
        let code = [
            0xE92D_4010, // 0x20 push {r4, lr}
            0xE1A0_E00F, // 0x24 mov lr, pc
            0xEA00_0001, // 0x28 b 0x34
            0xE59F_0008, // 0x2c ldr r0, [pc, #8] (literal 0x3c)
            0xE8BD_8010, // 0x30 pop {r4, pc}
            0xE12F_FF1E, // 0x34 called
            0xE12F_FF1E, // 0x38 exported
            0x0000_0040, // 0x3c literal, RELATIVE -> 0x40
            0xE12F_FF1E, // 0x40 reached through the literal
            0xE12F_FF1E, // 0x44 an init array entry
        ];
        for (i, &w) in code.iter().enumerate() {
            put(&mut img, 0x20 + 4 * i, w);
        }
        let strs = b"\0exported\0";
        img[0x180..0x180 + strs.len()].copy_from_slice(strs);
        put(&mut img, 0x1C0, 1);
        put(&mut img, 0x1C4, 2); // nchain 2
        put(&mut img, 0x200 + 16, 1); // symbol 1: "exported" at 0x38, global FUNC, defined
        put(&mut img, 0x200 + 20, 0x38);
        img[0x200 + 28] = 0x12;
        img[0x200 + 30] = 1;
        put(&mut img, 0x300, 0x3C); // RELATIVE at the literal
        put(&mut img, 0x304, R_ARM_RELATIVE);
        put(&mut img, 0x308, 0x380); // RELATIVE at init[0]
        put(&mut img, 0x30C, R_ARM_RELATIVE);
        put(&mut img, 0x380, 0x44);
        let tags = [
            (DT_HASH, 0x1C0),
            (DT_STRTAB, 0x180),
            (DT_SYMTAB, 0x200),
            (DT_SYMENT, 16),
            (DT_REL, 0x300),
            (DT_RELSZ, 16),
            (DT_INIT_ARRAY, 0x380),
            (DT_INIT_ARRAYSZ, 4),
        ];
        for (i, (t, v)) in tags.iter().enumerate() {
            put(&mut img, 0x100 + 8 * i, *t);
            put(&mut img, 0x104 + 8 * i, *v);
        }
        let mut file = vec![0u8; 0x100];
        file[..4].copy_from_slice(b"NSO0");
        for (i, (mem, size)) in [(0usize, 0x100usize), (0x100, 0x100), (0x200, 0x200)].into_iter().enumerate() {
            put(&mut file, 0x10 + i * 0x10, (0x100 + mem) as u32);
            put(&mut file, 0x14 + i * 0x10, mem as u32);
            put(&mut file, 0x18 + i * 0x10, size as u32);
            put(&mut file, 0x60 + i * 4, size as u32);
        }
        file.extend(img);
        file
    }

    #[test]
    fn a_32_bit_module_becomes_a_program_at_its_base() {
        let nso = Nso::parse(&nso()).unwrap();
        assert!(nso.is_a32());
        let program = program(&nso, BASE).unwrap();
        assert_eq!(program.text.base, BASE);
        // relocated in place: the literal now holds the absolute address
        assert_eq!(program.text.read32(BASE + 0x3C), Some(BASE + 0x40));
        assert_eq!(program.slots, Some(BTreeSet::from([BASE + 0x3C])));
        let seeds: BTreeSet<(u32, Source)> = program.seeds.iter().copied().collect();
        assert_eq!(
            seeds,
            BTreeSet::from([
                (BASE, Source::Entry),
                (BASE + 0x44, Source::Entry),
                (BASE + 0x38, Source::Export),
                (BASE + 0x40, Source::Relocation),
                (BASE + 0x44, Source::Relocation),
            ])
        );
        assert_eq!(symbol_addresses(&nso, BASE), [("exported".to_owned(), BASE + 0x38)]);
        let analysis = discover::analyze_for(&program, Target::Switch32);
        let entries: Vec<u32> = analysis.functions.keys().map(|a| a - BASE).collect();
        // the entry (its branch to 0x20 stays inside it), the mov lr, pc call's target 0x34, the export, the
        // literal's target, the init array entry
        assert_eq!(entries, [0, 0x34, 0x38, 0x40, 0x44]);
        assert_eq!(analysis.functions[&BASE].instructions.len(), 6);
        // the relocated literal and the MOD0 words are not code
        assert_eq!(analysis.map[0x3C..0x40], [Byte::Literal; 4]);
    }

    #[test]
    fn a_64_bit_module_is_refused() {
        let mut file = nso();
        // overwrite the dynamic table with an Elf64 DT_NULL: no symbol table, not Elf32
        file[0x200..0x240].fill(0);
        let nso = Nso::parse(&file).unwrap();
        assert!(!nso.is_a32());
        assert!(program(&nso, BASE).is_err());
    }
}
