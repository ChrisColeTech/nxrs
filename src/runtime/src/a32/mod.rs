//! The 32-bit (AArch32) Switch host (A32-W5, AARCH32-PLAN §W5-W6): translator3ds' Switch32 C (recomp.h + switch32.h)
//! run inside nxrt. Guest addresses are host addresses in the low 4 GiB (`layout::a32`, `Space::a32`); each module's
//! code is a library looked up by address (`code`); every guest thread is a runtime kernel thread whose entry the
//! A32 run loop runs (`run`, through `kernel::set_guest_runner`); SVCs go through the 32-bit register maps (`svc`) to
//! the 64-bit handlers. Modules are loaded and relocated here with W1's Elf32 reader.

pub mod abi;
pub mod code;
pub mod run;
pub mod svc;

#[path = "../../../translator/src/loader/elf32.rs"]
pub mod elf32;
#[path = "../../../translator/src/loader/layout.rs"]
#[allow(dead_code)]
pub mod layout;

use crate::mem::{Range, Space, PERM_R, PERM_RW, PERM_RX, ST_CODE, ST_CODEDATA};
use std::collections::HashMap;

pub use layout::a32 as regions;

/// The a32 regions as the runtime's space (`Space::a32`).
pub fn space() -> Result<Space, String> {
    use regions::*;
    let r = |a: u64, b: u64| Range { base: a, size: b - a };
    Space::a32(
        r(CODE_BASE, CODE_END),
        r(STACK_BASE, STACK_END),
        r(KERNEL_BASE, KERNEL_END),
        r(HOSTFN_BASE, HOSTFN_END),
        r(HEAP_BASE, HEAP_END),
        HEAP_END,
    )
}

/// A module in guest memory: where it is, its segments and its dynamic information.
pub struct Module32 {
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub image: crate::loader::Image,
    pub dynamic: elf32::Dynamic32,
}

impl Module32 {
    /// DT_INIT as an address.
    pub fn init(&self) -> Option<u32> {
        self.dynamic.get(elf32::DT_INIT).map(|o| self.base.wrapping_add(o))
    }
}

/// Every module's defined global names and imports (name, weak), read without loading (for binding host calls
/// before `load_with`).
pub fn names(files: &[(String, u32, Vec<u8>)]) -> Result<(Vec<String>, Vec<(String, bool)>), String> {
    let (mut defined, mut imports) = (vec![], vec![]);
    for (name, _, raw) in files {
        let image = crate::loader::parse(raw).map_err(|e| format!("{name}: {e}"))?;
        let d = elf32::read(&image.bytes, dynamic_offset(&image.bytes).map_err(|e| format!("{name}: {e}"))?)
            .map_err(|e| format!("{name}: {e}"))?;
        for s in d.syms.iter().filter(|s| !s.name.is_empty()) {
            if s.defined() {
                if s.bind() != 0 {
                    defined.push(s.name.clone());
                }
            } else {
                imports.push((s.name.clone(), s.bind() == 2));
            }
        }
    }
    Ok((defined, imports))
}

/// What loading the modules gave: the modules, every global symbol by name, the imports nothing defines.
pub struct Loaded32 {
    pub modules: Vec<Module32>,
    pub symbols: HashMap<String, u32>,
    pub unresolved: Vec<String>,
    pub relocations: usize,
}

/// The dynamic table's offset in an image: MOD0's offset at +4, the dynamic table relative to MOD0 at MOD0+4.
fn dynamic_offset(img: &[u8]) -> Result<usize, String> {
    let rd = |o: usize| {
        img.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| format!("image too short at {o:#x}"))
    };
    let mod0 = rd(4)? as usize;
    if img.get(mod0..mod0 + 4) != Some(b"MOD0") {
        return Err("no MOD0".into());
    }
    Ok(mod0.wrapping_add(rd(mod0 + 4)? as i32 as isize as usize))
}

/// The global symbols of the modules, in load order: a strong definition beats a weak one, the first of each kind
/// wins.
pub fn global_symbols(mods: &[(String, u32, &elf32::Dynamic32)]) -> HashMap<String, u32> {
    let mut out: HashMap<String, (u32, bool)> = HashMap::new();
    for (_, base, d) in mods {
        for s in d.syms.iter().filter(|s| s.defined() && !s.name.is_empty() && s.bind() != 0) {
            let weak = s.bind() == 2;
            let v = base.wrapping_add(s.value);
            match out.get(&s.name) {
                Some(&(_, false)) => {}
                Some(&(_, true)) if weak => {}
                _ => {
                    out.insert(s.name.clone(), (v, weak));
                }
            }
        }
    }
    out.into_iter().map(|(k, (v, _))| (k, v)).collect()
}

/// Loads `files` (name, base, raw NSO) into the code region: each image committed, relocated against every
/// module's global symbols (then its own local ones), and protected by segment (text and rodata read-only, data and
/// bss read-write), recorded for QueryMemory.
pub fn load(space: &Space, files: &[(String, u32, Vec<u8>)]) -> Result<Loaded32, String> {
    load_with(space, files, &|_| None)
}

/// `load`, with `host` answering the imports no module defines (a host slot's address; None leaves it unresolved).
pub fn load_with(
    space: &Space,
    files: &[(String, u32, Vec<u8>)],
    host: &dyn Fn(&elf32::Sym32) -> Option<u32>,
) -> Result<Loaded32, String> {
    let mut parsed = vec![];
    for (name, base, raw) in files {
        let image = crate::loader::parse(raw).map_err(|e| format!("{name}: {e}"))?;
        let dynamic = elf32::read(&image.bytes, dynamic_offset(&image.bytes).map_err(|e| format!("{name}: {e}"))?)
            .map_err(|e| format!("{name}: {e}"))?;
        parsed.push((name.clone(), *base, image, dynamic));
    }
    let symbols = global_symbols(&parsed.iter().map(|(n, b, _, d)| (n.clone(), *b, d)).collect::<Vec<_>>());
    let (mut modules, mut unresolved, mut relocations) = (vec![], vec![], 0);
    for (name, base, mut image, dynamic) in parsed {
        let resolve = |s: &elf32::Sym32| {
            symbols
                .get(&s.name)
                .copied()
                .or_else(|| s.defined().then(|| base.wrapping_add(s.value)))
                .or_else(|| host(s))
        };
        unresolved.extend(elf32::relocate(&mut image.bytes, base, &dynamic, &resolve).map_err(|e| format!("{name}: {e}"))?);
        relocations += dynamic.rels.len();
        let size = image.bytes.len() as u64;
        space.map_module(base as u64, size)?;
        // SAFETY: the committed module window at base, size bytes, nothing runs there yet.
        unsafe { core::ptr::copy_nonoverlapping(image.bytes.as_ptr(), base as u64 as *mut u8, image.bytes.len()) };
        let b = base as u64;
        let page = |v: u64| crate::mem::align_up(v, crate::mem::PAGE);
        let ro_end = page(image.rodata.0 + image.rodata.1);
        space.protect_segment(b + image.text.0, page(image.text.1), ST_CODE, PERM_RX)?;
        space.protect_segment(b + image.rodata.0, ro_end - image.rodata.0, ST_CODE, PERM_R)?;
        space.protect_segment(b + image.data.0, size - image.data.0, ST_CODEDATA, PERM_RW)?;
        modules.push(Module32 { name, base, size: size as u32, image, dynamic });
    }
    unresolved.sort();
    unresolved.dedup();
    Ok(Loaded32 { modules, symbols, unresolved, relocations })
}

/// A raw image (a test program linked at its address, no NSO, no relocations: the host's fixture) committed at
/// `base`, read-write throughout.
pub fn load_raw(space: &Space, name: &str, base: u32, bytes: &[u8]) -> Result<Module32, String> {
    let size = crate::mem::align_up(bytes.len() as u64, crate::mem::PAGE);
    space.map_module(base as u64, size)?;
    // SAFETY: the committed module window at base, size bytes, nothing runs there yet.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), base as u64 as *mut u8, bytes.len()) };
    space.protect_segment(base as u64, size, ST_CODEDATA, PERM_RW)?;
    let mut image_bytes = bytes.to_vec();
    image_bytes.resize(size as usize, 0);
    Ok(Module32 {
        name: name.to_string(),
        base,
        size: size as u32,
        image: crate::loader::Image {
            text: (0, 0),
            rodata: (0, 0),
            data: (0, size),
            bss: 0,
            bytes: image_bytes,
            build_id: [0; 0x20],
        },
        dynamic: elf32::Dynamic32::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sym(name: &str, value: u32, bind: u8) -> elf32::Sym32 {
        elf32::Sym32 { name: name.into(), value, size: 0, info: bind << 4 | elf32::STT_FUNC, other: 0, shndx: 1 }
    }

    /// Strong beats weak whatever the order, the first strong wins, locals and imports are not globals.
    #[test]
    fn global_symbols_prefer_strong_then_load_order() {
        let a = elf32::Dynamic32 {
            syms: vec![sym("w", 0x10, 2), sym("s", 0x20, 1), sym("local", 0x30, 0)],
            ..Default::default()
        };
        let mut import = sym("s", 0, 1);
        import.shndx = 0;
        let b = elf32::Dynamic32 { syms: vec![sym("w", 0x40, 1), sym("s", 0x50, 1), import], ..Default::default() };
        let g = global_symbols(&[("main".into(), 0x20_0000, &a), ("sdk".into(), 0x100_0000, &b)]);
        assert_eq!(g.get("w"), Some(&0x100_0040), "the strong one in sdk");
        assert_eq!(g.get("s"), Some(&0x20_0020), "the first strong one");
        assert_eq!(g.get("local"), None);
    }

    #[test]
    fn the_dynamic_table_is_found_through_mod0() {
        let mut img = vec![0u8; 0x100];
        img[4..8].copy_from_slice(&0x10u32.to_le_bytes());
        img[0x10..0x14].copy_from_slice(b"MOD0");
        img[0x14..0x18].copy_from_slice(&0x30u32.to_le_bytes());
        assert_eq!(dynamic_offset(&img), Ok(0x40));
        img[0x10] = 0;
        assert!(dynamic_offset(&img).is_err());
    }
}
