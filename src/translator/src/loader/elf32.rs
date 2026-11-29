//! The Elf32 dynamic information of a 32-bit (AArch32) Switch module: MOD0's dynamic section as 8-byte pairs,
//! 16-byte symbols, `DT_REL`/`DT_JMPREL` relocations (8-byte entries, the addend in place) and the init/fini
//! arrays, plus applying the four relocation types a 32-bit Switch module uses (AARCH32-SIZE §4.1) to an image
//! at a base. It reads an image (the module as it lies in memory, offsets from its base) and needs only `std`, so
//! the runtime can include this file with `#[path]` as it does `xlate/util.rs` (A32-W1).

pub const DT_NULL: u32 = 0;
pub const DT_NEEDED: u32 = 1;
pub const DT_PLTRELSZ: u32 = 2;
pub const DT_HASH: u32 = 4;
pub const DT_STRTAB: u32 = 5;
pub const DT_SYMTAB: u32 = 6;
pub const DT_RELA: u32 = 7;
pub const DT_SYMENT: u32 = 11;
pub const DT_INIT: u32 = 12;
pub const DT_FINI: u32 = 13;
pub const DT_REL: u32 = 17;
pub const DT_RELSZ: u32 = 18;
pub const DT_RELENT: u32 = 19;
pub const DT_PLTREL: u32 = 20;
pub const DT_JMPREL: u32 = 23;
pub const DT_INIT_ARRAY: u32 = 25;
pub const DT_FINI_ARRAY: u32 = 26;
pub const DT_INIT_ARRAYSZ: u32 = 27;
pub const DT_FINI_ARRAYSZ: u32 = 28;
pub const DT_PREINIT_ARRAY: u32 = 32;
pub const DT_PREINIT_ARRAYSZ: u32 = 33;
pub const DT_GNU_HASH: u32 = 0x6FFF_FEF5;

pub const R_ARM_NONE: u32 = 0;
pub const R_ARM_ABS32: u32 = 2;
pub const R_ARM_GLOB_DAT: u32 = 21;
pub const R_ARM_JUMP_SLOT: u32 = 22;
pub const R_ARM_RELATIVE: u32 = 23;

pub const STT_NOTYPE: u8 = 0;
pub const STT_FUNC: u8 = 2;

/// A dynamic table longer than this is not one.
const MAX_TAGS: usize = 4096;

/// One 16-byte Elf32 symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sym32 {
    pub name: String,
    pub value: u32,
    pub size: u32,
    pub info: u8,
    pub other: u8,
    pub shndx: u16,
}

impl Sym32 {
    pub fn kind(&self) -> u8 {
        self.info & 0xF
    }

    pub fn bind(&self) -> u8 {
        self.info >> 4
    }

    /// Defined in this module (not an import).
    pub fn defined(&self) -> bool {
        self.shndx != 0
    }
}

/// One REL relocation: where (offset from the module base), type, symbol index, and the word in place there (the
/// addend for RELATIVE and ABS32; the lazy resolver's address for JUMP_SLOT, which binding replaces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rel32 {
    pub off: u32,
    pub typ: u32,
    pub sym: u32,
    pub addend: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Dynamic32 {
    /// Every (tag, value) pair before `DT_NULL`, in order.
    pub tags: Vec<(u32, u32)>,
    pub needed: Vec<String>,
    pub syms: Vec<Sym32>,
    pub rels: Vec<Rel32>,
}

fn rd32(image: &[u8], off: usize) -> Result<u32, String> {
    image
        .get(off..off.wrapping_add(4))
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| format!("Elf32: read at {off:#x} outside the image"))
}

fn cstr(image: &[u8], off: usize) -> String {
    let Some(s) = image.get(off..) else {
        return String::new();
    };
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).into_owned()
}

/// The (tag, value) pairs at `dynamic` up to `DT_NULL`.
pub fn tags(image: &[u8], dynamic: usize) -> Result<Vec<(u32, u32)>, String> {
    let mut out = vec![];
    for i in 0..MAX_TAGS {
        let at = dynamic + i * 8;
        let (tag, val) = (rd32(image, at)?, rd32(image, at + 4)?);
        if tag == DT_NULL {
            return Ok(out);
        }
        out.push((tag, val));
    }
    Err(format!("Elf32: no DT_NULL in the dynamic table at {dynamic:#x}"))
}

/// Whether the dynamic table at `dynamic` reads as Elf32: it ends in `DT_NULL`, names a string and a symbol
/// table inside the image, and says 16-byte symbols when it says a size.
pub fn looks_elf32(image: &[u8], dynamic: usize) -> bool {
    let Ok(t) = tags(image, dynamic) else {
        return false;
    };
    let get = |tag: u32| t.iter().find(|p| p.0 == tag).map(|p| p.1);
    let inside = |tag: u32| get(tag).is_some_and(|v| (v as usize) < image.len());
    inside(DT_STRTAB) && inside(DT_SYMTAB) && get(DT_SYMENT).is_none_or(|n| n == 16)
}

impl Dynamic32 {
    /// The first value of `tag`.
    pub fn get(&self, tag: u32) -> Option<u32> {
        self.tags.iter().find(|p| p.0 == tag).map(|p| p.1)
    }

    /// The words of the array at `tag` sized by `size_tag`, as they lie in the unrelocated image (offsets from
    /// the module base: each entry has a RELATIVE relocation).
    pub fn array(&self, image: &[u8], tag: u32, size_tag: u32) -> Vec<u32> {
        let (Some(at), Some(size)) = (self.get(tag), self.get(size_tag)) else {
            return vec![];
        };
        (0..size as usize / 4)
            .map_while(|i| rd32(image, at as usize + 4 * i).ok())
            .collect()
    }

    /// Code the loader runs before and after the program: `DT_INIT`, `DT_FINI` and the preinit, init and fini
    /// arrays' entries, as module offsets (0 entries and -1 terminators left out).
    pub fn init_fini(&self, image: &[u8]) -> Vec<u32> {
        let mut out: Vec<u32> = [DT_INIT, DT_FINI]
            .iter()
            .filter_map(|&t| self.get(t))
            .collect();
        for (t, s) in [
            (DT_PREINIT_ARRAY, DT_PREINIT_ARRAYSZ),
            (DT_INIT_ARRAY, DT_INIT_ARRAYSZ),
            (DT_FINI_ARRAY, DT_FINI_ARRAYSZ),
        ] {
            out.extend(self.array(image, t, s));
        }
        out.retain(|&a| a != 0 && a != u32::MAX);
        out
    }

    /// The number of symbols: `DT_HASH`'s nchain, else one past the last symbol a `DT_GNU_HASH` chain reaches
    /// (Elf32: 4-byte bloom words).
    fn symbol_count(image: &[u8], hash: Option<u32>, gnu: Option<u32>) -> Result<usize, String> {
        if let Some(h) = hash {
            return Ok(rd32(image, h as usize + 4)? as usize);
        }
        let Some(h) = gnu.map(|h| h as usize) else {
            return Ok(0);
        };
        let (nbuckets, symoffset, bloom) = (
            rd32(image, h)? as usize,
            rd32(image, h + 4)?,
            rd32(image, h + 8)? as usize,
        );
        let buckets = h + 16 + bloom * 4;
        let mut last = 0;
        for i in 0..nbuckets {
            last = last.max(rd32(image, buckets + 4 * i)?);
        }
        if last < symoffset {
            return Ok(symoffset as usize);
        }
        let chains = buckets + 4 * nbuckets;
        while rd32(image, chains + 4 * (last - symoffset) as usize)? & 1 == 0 {
            last += 1;
        }
        Ok(last as usize + 1)
    }
}

/// The dynamic information of the module image whose dynamic table is at `dynamic`.
pub fn read(image: &[u8], dynamic: usize) -> Result<Dynamic32, String> {
    let mut d = Dynamic32 {
        tags: tags(image, dynamic)?,
        ..Dynamic32::default()
    };
    if d.get(DT_SYMENT).is_some_and(|n| n != 16) {
        return Err("Elf32: DT_SYMENT is not 16".into());
    }
    if d.get(DT_RELENT).is_some_and(|n| n != 8) {
        return Err("Elf32: DT_RELENT is not 8".into());
    }
    if d.get(DT_PLTREL).is_some_and(|t| t != DT_REL) || d.get(DT_RELA).is_some() {
        return Err("Elf32: RELA relocations (only REL is read)".into());
    }
    let strtab = d.get(DT_STRTAB).unwrap_or(0) as usize;
    d.needed = d
        .tags
        .iter()
        .filter(|p| p.0 == DT_NEEDED)
        .map(|p| cstr(image, strtab + p.1 as usize))
        .collect();
    if let Some(st) = d.get(DT_SYMTAB) {
        let n = Dynamic32::symbol_count(image, d.get(DT_HASH), d.get(DT_GNU_HASH))?;
        for i in 0..n {
            let o = st as usize + i * 16;
            let e = image
                .get(o..o + 16)
                .ok_or_else(|| format!("Elf32: symbol {i} outside the image"))?;
            let w = |k: usize| u32::from_le_bytes([e[k], e[k + 1], e[k + 2], e[k + 3]]);
            d.syms.push(Sym32 {
                name: cstr(image, strtab + w(0) as usize),
                value: w(4),
                size: w(8),
                info: e[12],
                other: e[13],
                shndx: u16::from_le_bytes([e[14], e[15]]),
            });
        }
    }
    let rel = d.get(DT_REL).map(|b| (b, d.get(DT_RELSZ).unwrap_or(0)));
    let plt = d.get(DT_JMPREL).map(|b| (b, d.get(DT_PLTRELSZ).unwrap_or(0)));
    // a linker may count the PLT relocations inside DT_RELSZ too: read them once
    let plt = plt.filter(|&(pb, ps)| {
        rel.is_none_or(|(rb, rs)| !(pb >= rb && pb as u64 + ps as u64 <= rb as u64 + rs as u64))
    });
    for (base, size) in rel.into_iter().chain(plt) {
        for i in 0..size as usize / 8 {
            let o = base as usize + i * 8;
            let (off, info) = (rd32(image, o)?, rd32(image, o + 4)?);
            d.rels.push(Rel32 {
                off,
                typ: info & 0xFF,
                sym: info >> 8,
                addend: rd32(image, off as usize).unwrap_or(0),
            });
        }
    }
    Ok(d)
}

/// Applies `d`'s relocations to `image` loaded at `base`: RELATIVE is base + A, ABS32 is S + A, GLOB_DAT and
/// JUMP_SLOT are S. `resolve` gives a symbol's address (`None`: not found; the word becomes 0 and the name is
/// returned among the unresolved). Any other type is an error.
pub fn relocate(
    image: &mut [u8],
    base: u32,
    d: &Dynamic32,
    resolve: &dyn Fn(&Sym32) -> Option<u32>,
) -> Result<Vec<String>, String> {
    let mut unresolved = vec![];
    for r in &d.rels {
        let at = r.off as usize;
        if image.get(at..at + 4).is_none() {
            return Err(format!("Elf32: relocation at {at:#x} outside the image"));
        }
        let symbol = |unresolved: &mut Vec<String>| -> Result<u32, String> {
            let s = d
                .syms
                .get(r.sym as usize)
                .ok_or_else(|| format!("Elf32: bad symbol index {}", r.sym))?;
            Ok(resolve(s).unwrap_or_else(|| {
                unresolved.push(s.name.clone());
                0
            }))
        };
        let v = match r.typ {
            R_ARM_NONE => continue,
            R_ARM_RELATIVE => base.wrapping_add(r.addend),
            R_ARM_ABS32 => symbol(&mut unresolved)?.wrapping_add(r.addend),
            R_ARM_GLOB_DAT | R_ARM_JUMP_SLOT => symbol(&mut unresolved)?,
            t => return Err(format!("Elf32: unsupported relocation type {t} at {at:#x}")),
        };
        image[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    Ok(unresolved)
}

/// The resolver for a module alone: a symbol it defines is at `base` + its value; imports are not found.
pub fn own_symbols(base: u32) -> impl Fn(&Sym32) -> Option<u32> {
    move |s: &Sym32| s.defined().then(|| base.wrapping_add(s.value))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A synthetic Elf32 module image: text at 0 (an ARM branch, MOD0 at +4), the dynamic table, a hash, three
    /// symbols (an import, a defined function, a defined object), five relocations (RELATIVE in text and data,
    /// ABS32, GLOB_DAT, JUMP_SLOT) and a two-entry init array. Returns (image, dynamic offset).
    pub fn module() -> (Vec<u8>, usize) {
        let mut img = vec![0u8; 0x1000];
        let put = |img: &mut Vec<u8>, at: usize, v: u32| img[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut img, 0, 0xEA00_0006); // b 0x20
        put(&mut img, 4, 0x10); // MOD0 offset
        img[0x10..0x14].copy_from_slice(b"MOD0");
        put(&mut img, 0x14, 0x400 - 0x10); // dynamic, relative to MOD0
        for (i, w) in [0xE3A0_0000u32, 0xE12F_FF1E, 0xE12F_FF1E, 0xE59F_0000, 0xE12F_FF1E, 0x0000_0024]
            .iter()
            .enumerate()
        {
            put(&mut img, 0x20 + 4 * i, *w); // f at 0x20, g at 0x28, h at 0x2c (its literal 0x34 = g + 0xc)
        }
        // strtab at 0x600: "\0sdk\0imp\0func\0obj\0"
        let strs = b"\0sdk\0imp\0func\0obj\0";
        img[0x600..0x600 + strs.len()].copy_from_slice(strs);
        // hash at 0x700: nbucket 1, nchain 4
        put(&mut img, 0x700, 1);
        put(&mut img, 0x704, 4);
        // symtab at 0x800: null, imp (undefined, global func), func (0x20, FUNC), obj (0x900, OBJECT)
        let sym = |img: &mut Vec<u8>, i: usize, name: u32, value: u32, info: u8, shndx: u16| {
            let o = 0x800 + 16 * i;
            put(img, o, name);
            put(img, o + 4, value);
            put(img, o + 8, 4);
            img[o + 12] = info;
            img[o + 14..o + 16].copy_from_slice(&shndx.to_le_bytes());
        };
        sym(&mut img, 1, 5, 0, 0x12, 0);
        sym(&mut img, 2, 9, 0x20, 0x12, 1);
        sym(&mut img, 3, 14, 0x900, 0x11, 2);
        // rel at 0xA00: RELATIVE at 0x34 (text literal -> 0x28), RELATIVE at 0x910 (init[0] -> 0x2c),
        // RELATIVE at 0x914 (init[1] -> 0x20), ABS32 at 0x918 (obj + 8), GLOB_DAT at 0x91c (imp)
        let rel = |img: &mut Vec<u8>, i: usize, off: u32, typ: u32, sym: u32| {
            put(img, 0xA00 + 8 * i, off);
            put(img, 0xA04 + 8 * i, sym << 8 | typ);
        };
        put(&mut img, 0x34, 0x28);
        rel(&mut img, 0, 0x34, R_ARM_RELATIVE, 0);
        put(&mut img, 0x910, 0x2C);
        rel(&mut img, 1, 0x910, R_ARM_RELATIVE, 0);
        put(&mut img, 0x914, 0x20);
        rel(&mut img, 2, 0x914, R_ARM_RELATIVE, 0);
        put(&mut img, 0x918, 8);
        rel(&mut img, 3, 0x918, R_ARM_ABS32, 3);
        rel(&mut img, 4, 0x91C, R_ARM_GLOB_DAT, 1);
        // jmprel at 0xA80: JUMP_SLOT at 0x920 (imp), the lazy resolver's address in place
        put(&mut img, 0x920, 0x40);
        put(&mut img, 0xA80, 0x920);
        put(&mut img, 0xA84, 1 << 8 | R_ARM_JUMP_SLOT);
        let tags: [(u32, u32); 15] = [
            (DT_NEEDED, 1),
            (DT_HASH, 0x700),
            (DT_STRTAB, 0x600),
            (DT_SYMTAB, 0x800),
            (DT_SYMENT, 16),
            (DT_REL, 0xA00),
            (DT_RELSZ, 40),
            (DT_RELENT, 8),
            (DT_PLTREL, DT_REL),
            (DT_JMPREL, 0xA80),
            (DT_PLTRELSZ, 8),
            (DT_INIT_ARRAY, 0x910),
            (DT_INIT_ARRAYSZ, 8),
            (DT_INIT, 0x20),
            (DT_NULL, 0),
        ];
        for (i, (t, v)) in tags.iter().enumerate() {
            put(&mut img, 0x400 + 8 * i, *t);
            put(&mut img, 0x404 + 8 * i, *v);
        }
        (img, 0x400)
    }

    #[test]
    fn a_synthetic_module_reads_its_tables() {
        let (img, dynamic) = module();
        assert!(looks_elf32(&img, dynamic));
        let d = read(&img, dynamic).unwrap();
        assert_eq!(d.needed, ["sdk"]);
        let names: Vec<&str> = d.syms.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["", "imp", "func", "obj"]);
        assert_eq!((d.syms[2].value, d.syms[2].kind(), d.syms[2].defined()), (0x20, STT_FUNC, true));
        assert!(!d.syms[1].defined());
        let types: Vec<u32> = d.rels.iter().map(|r| r.typ).collect();
        assert_eq!(
            types,
            [R_ARM_RELATIVE, R_ARM_RELATIVE, R_ARM_RELATIVE, R_ARM_ABS32, R_ARM_GLOB_DAT, R_ARM_JUMP_SLOT]
        );
        assert_eq!((d.rels[0].addend, d.rels[5].addend, d.rels[5].sym), (0x28, 0x40, 1));
        assert_eq!(d.array(&img, DT_INIT_ARRAY, DT_INIT_ARRAYSZ), [0x2C, 0x20]);
        assert_eq!(d.init_fini(&img), [0x20, 0x2C, 0x20]);
    }

    #[test]
    fn relocation_applies_the_four_types() {
        let (mut img, dynamic) = module();
        let d = read(&img, dynamic).unwrap();
        let base = 0x0020_0000;
        let own = own_symbols(base);
        let resolve = |s: &Sym32| if s.name == "imp" { Some(0x0180_0000) } else { own(s) };
        assert!(relocate(&mut img, base, &d, &resolve).unwrap().is_empty());
        let word = |at: usize| u32::from_le_bytes(img[at..at + 4].try_into().unwrap());
        assert_eq!(word(0x34), base + 0x28);
        assert_eq!(word(0x910), base + 0x2C);
        assert_eq!(word(0x918), base + 0x900 + 8);
        assert_eq!(word(0x91C), 0x0180_0000);
        assert_eq!(word(0x920), 0x0180_0000);
        let (mut img, _) = module();
        assert_eq!(relocate(&mut img, base, &d, &own).unwrap(), ["imp", "imp"]);
    }

    #[test]
    fn an_elf64_table_or_rela_is_not_read_as_elf32() {
        let (mut img, dynamic) = module();
        // the same tags as Elf64 pairs: (tag u64, value u64)
        let t = tags(&img, dynamic).unwrap();
        img[dynamic..dynamic + 0x200].fill(0);
        for (i, (tag, v)) in t.iter().enumerate() {
            let o = dynamic + 16 * i;
            img[o..o + 8].copy_from_slice(&(*tag as u64).to_le_bytes());
            img[o + 8..o + 16].copy_from_slice(&(*v as u64).to_le_bytes());
        }
        // read as Elf32 the first pair is (DT_NEEDED, 0), then (1, 0): no symbol table named
        assert!(!looks_elf32(&img, dynamic));
        let (mut img, dynamic) = module();
        img[dynamic + 8 * 8..dynamic + 8 * 8 + 8].copy_from_slice(&[7, 0, 0, 0, 7, 0, 0, 0]); // DT_PLTREL = RELA
        assert!(read(&img, dynamic).is_err());
    }
}
