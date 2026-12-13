//! The 32-bit (AArch32) Switch host (A32-W5, AARCH32-PLAN §W5-W6): translator3ds' Switch32 C (recomp.h + switch32.h)
//! run inside nxrt. The guest map is the fixed 32-bit layout (`layout::a32`): reserved at the guest addresses where
//! the host can (Windows, Linux — identity, AARCH32-PLAN §3), backed by an ordinary host window elsewhere (macOS:
//! `BACKING`, a guest address is `guest + BACKING`, docs/43 R19 — nxnative's aarch32 convention), so the page tables
//! translate and every host boundary names a guest address deliberately (`host_of`). Each module's code is a library
//! looked up by address (`code`); every guest thread is a runtime kernel thread whose entry the A32 run loop runs
//! (`run`, through `kernel::set_guest_runner`); SVCs go through the 32-bit register maps (`svc`) to the 64-bit
//! handlers. Modules are loaded and relocated here with W1's Elf32 reader.

pub mod abi;
pub mod code;
pub mod portable;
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

/// The backing of the 32-bit guest map where the host cannot reserve it at the guest addresses: macOS cannot map
/// anything fixed below 4 GiB (docs/43 R15), so `space()` reserves one host window of the whole 32-bit space and a
/// guest address maps to `guest + BACKING` (docs/43 R19, nxnative's aarch32 convention: "a fixed 32-bit guest
/// layout backed by ordinary host mappings. Every host boundary must translate a guest address deliberately",
/// `aarch32-plan.md`). The generated code needs nothing: its loads and stores already go through its page tables,
/// and the tables' entries carry the offset (`run::page_tables`). 0 keeps the identity map — Windows and Linux
/// reserve the low 4 GiB at the guest addresses (AARCH32-PLAN §3), and the runtime's 64-bit lanes' guest addresses
/// are host addresses everywhere.
pub static BACKING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The host address of `a`: a 32-bit guest address is its byte in the backing window; anything else is host memory
/// already (the 64-bit lanes' guest addresses are host addresses). The null region (below the code region's base,
/// never committed) passes through: a near-null guest pointer translated would fault inside the backing instead of
/// saying what the game actually passed (docs/43 R19).
pub fn host_of(a: u64) -> u64 {
    let off = BACKING.load(std::sync::atomic::Ordering::Relaxed);
    if off != 0 && (0x20_0000..1 << 32).contains(&a) {
        a + off
    } else {
        a
    }
}

/// The 32-bit guest address of a host address inside the backing window; anything else comes back unchanged.
pub fn guest_of(a: u64) -> u64 {
    let off = BACKING.load(std::sync::atomic::Ordering::Relaxed);
    if off != 0 && (off..off + (1 << 32)).contains(&a) {
        a - off
    } else {
        a
    }
}

/// Whether a faulting host address can be the backed map's address at all: macOS maps nothing below 4 GiB, so a
/// fault below the backing is a raw guest pointer (or null) a host boundary dereferenced untranslated. The
/// lazy-commit handlers refuse it — committing would land in the backing for some *other* page, the faulting access
/// would fault again, and the thread would sit in the fault handler for ever (Mario's SetRenderTargets on a depth
/// texture passed raw, docs/43 R19).
pub fn backable(a: u64) -> bool {
    let off = BACKING.load(std::sync::atomic::Ordering::Relaxed);
    off == 0 || a >= off
}

/// Whether the 32-bit space is backed (macOS): guest addresses are not host addresses, and a host boundary
/// translates (`host_of`). The NVN buffer record still keeps its state in a table on this map (`pool::buf_view`,
/// docs/43 R19); the texture record does not any more (A32-TARGETS: it is in the object on every map, docs/DECISIONS
/// §11 D1 and D2).
pub fn backed() -> bool {
    BACKING.load(std::sync::atomic::Ordering::Relaxed) != 0
}

/// The backing offset, when the 32-bit space is backed (macOS). Host code that turns a guest pointer into a host
/// pointer for its own reads (`os::guest`, the graphics layer's guest bytes, the NVN record layer) goes through
/// `host_of`.
pub fn offset() -> Option<u64> {
    let off = BACKING.load(std::sync::atomic::Ordering::Relaxed);
    (off != 0).then_some(off)
}

/// The platform layer's address for a guest address below 4 GiB while the 32-bit space is backed (`a + BACKING`),
/// None otherwise (the identity map, or a 64-bit host address). Linux's and Windows' `reserve/commit/decommit/
/// protect/readable` go through it, as macOS's own `backed` does, so `NXRS_A32_BACKED=1` (docs/46 F1) works there.
#[cfg(not(target_vendor = "apple"))]
pub(crate) fn platform_addr(a: u64) -> Option<u64> {
    let off = BACKING.load(std::sync::atomic::Ordering::Relaxed);
    (off != 0 && a < 1 << 32).then(|| a + off)
}

/// Whether the 32-bit space is backed off-identity: always on macOS (it cannot reserve the low 4 GiB, docs/43
/// R15/R19, docs/DECISIONS.md §11); on Linux and Windows only with `NXRS_A32_BACKED=1` (docs/46 F1, a debug switch:
/// the macOS map on a host that renders NSMBU with the identity map, to tell a backed-map cause from the rest).
/// Default off: Windows and Linux keep the identity map.
fn back_the_space() -> bool {
    cfg!(target_vendor = "apple") || std::env::var("NXRS_A32_BACKED").as_deref() == Ok("1")
}

/// The a32 regions as the runtime's space (`Space::a32`).
pub fn space() -> Result<Space, String> {
    reserve_space(true)
}

/// Portable games use anonymous working memory even on a memory-limited host.
pub fn portable_space() -> Result<Space, String> {
    reserve_space(false)
}

fn reserve_space(_allow_files: bool) -> Result<Space, String> {
    use regions::*;
    let r = |a: u64, b: u64| Range { base: a, size: b - a };
    // macOS cannot reserve the regions at the guest addresses (R15: every fixed mapping below 4 GiB refuses), so
    // one host window backs the whole 32-bit space and the platform layer's calls (`mem::reserve/commit/...`)
    // translate to it while BACKING is set. `Space::a32`'s reserves become no-ops over the window: it is already
    // reserved, its pages commit inside it. Linux and Windows do the same under `NXRS_A32_BACKED=1`.
    if back_the_space() {
        let off = crate::mem::reserve_anywhere(regions::SPACE_END, false).ok_or(
            "memory: no host window free for the 32-bit space's backing (4 GiB)",
        )?;
        // a window inside the low 4 GiB would make its own host addresses look like guest addresses (`host_of`)
        if off < 1 << 32 {
            return Err(format!("memory: the 32-bit space's backing window landed at {off:#x}, below 4 GiB"));
        }
        // Apple: the window in files where its pages would not fit the app's memory limit (docs/47 A3, P11); the
        // most the guest may touch is its heap region and what is in use beside it, the rest of the window is
        // address space
        #[cfg(target_vendor = "apple")]
        if _allow_files {
            crate::guestfile::init(off, regions::SPACE_END, HEAP_END - HEAP_BASE + (CODE_END - CODE_BASE).min(64 << 20));
        }
        BACKING.store(off, std::sync::atomic::Ordering::Relaxed);
        eprintln!(
            "[a32] the guest map is backed at {off:#x} (a 32-bit guest address is guest + {off:#x}){}",
            if cfg!(target_os = "ios") {
                "; the low 4 GiB is not reservable on iOS (as on macOS, docs/43 R15/R19)"
            } else if cfg!(target_vendor = "apple") {
                "; the low 4 GiB is not reservable on macOS (docs/43 R15/R19)"
            } else {
                "; NXRS_A32_BACKED=1 (docs/46 F1: the macOS map, off-identity)"
            }
        );
    }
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
        // SAFETY: the committed module window at base, size bytes (in the backing where the map is backed),
        // nothing runs there yet.
        unsafe { core::ptr::copy_nonoverlapping(image.bytes.as_ptr(), host_of(base as u64) as *mut u8, image.bytes.len()) };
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
    // SAFETY: the committed module window at base, size bytes (in the backing where the map is backed), nothing
    // runs there yet.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), host_of(base as u64) as *mut u8, bytes.len()) };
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

#[cfg(test)]
mod space_tests {
    /// The backed map: `space()` on macOS reserves a host window and the regions' reserves are no-ops over it.
    #[test]
    #[cfg(target_vendor = "apple")]
    fn space_backs_the_map_on_macos() {
        let s = super::space().expect("space");
        let off = super::BACKING.load(std::sync::atomic::Ordering::Relaxed);
        assert!(off != 0, "BACKING is set");
        assert_eq!(s.address_limit(), super::regions::HEAP_END);
        // a region's pages commit inside the backing: readable at the guest address through the platform
        assert!(crate::mem::readable(0x20_0000, 0x1000) == false, "uncommitted pages are not readable");
        assert!(crate::mem::commit(0x20_0000, 0x1000));
        assert!(crate::mem::readable(0x20_0000, 0x1000), "committed pages are readable (translated)");
    }
}
