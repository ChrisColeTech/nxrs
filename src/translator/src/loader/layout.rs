//! Guest address layout of the loaded modules, computed from their sizes.
//! Modules are placed in Horizon's load order (rtld dropped):
//! main, subsdk0..9, sdk; each base aligned to 2 MiB from 0x7000000000, below 2^39. NRO modules the game loads
//! at run time (`nro_<index>`, `package::nro`) follow, in name order: their place is fixed at build time and the
//! runtime maps each there when the game loads it.

pub const FIRST_BASE: u64 = 0x70_0000_0000;
/// The web build's first base (docs/35): 7.25 GiB, so the compact guest window around the modules (stack and heap
/// block, alias region, the SDK's maps below; the kernel region above) lies inside wasm64's 16 GiB linear memory and a
/// guest address is a linear-memory address. The window's bottom (the modules less 7 GiB: slack, 6 GiB alias, stack
/// and heap) is then 256 MiB, right above the runtime heap's start (`-sINITIAL_MEMORY=256MB`): at 8 GiB the 768 MiB
/// between the heap's break and the window were claimed and never used, and Chrome on Windows commits every byte the
/// linear memory grows over (WEB-WMEM).
pub const WEB_FIRST_BASE: u64 = 0x1_D000_0000;
/// The web engine library's interface with the page (`src/front/web`: the host files, the JS libraries, the shared-memory
/// blocks) and with this layout. The library carries it as bytes (`os::web::HOST_PROTOCOL`); `nxrs-build --target
/// web` refuses a library without the one it was built with (WEB-W10-MK8D: a library from before the I/O worker was
/// linked with a newer page, and every game died at its first read). Bump the number when that interface changes.
/// 3 (WEB-W10d): the library calls `nxweb_media_start` (the media worker).
pub const WEB_HOST_PROTOCOL: &str = "nxrs-web-host-protocol=3;";
pub const ALIGN: u64 = 0x20_0000;
pub const ADDRESS_LIMIT: u64 = 1 << 39;

/// The 32-bit layout (A32-W1): an AArch32 program (NPDM META +0xC bit 0 clear; NSMBU Deluxe is `0x04`, address
/// space type 2, 32-bit with no alias region) sees only the low 4 GiB, and the host keeps guest = host addresses
/// there (AARCH32-PLAN §3, os `guest.rs`), so every region below is reserved at those addresses on Windows
/// (`runtime/src/bin/low4g_probe.rs` checks it). Fixed, not randomised, and clear of the pages Windows maps at
/// fixed low addresses: KUSER_SHARED_DATA (0x7FFE0000) and, on this machine, one more page at 0x7FFEE000 (the
/// probe, 2026-11-28: nothing else below 4 GiB at start). The window [`A32_HOLE`, 2 GiB) is left to Windows.
pub mod a32 {
    /// Below the code region: unmapped (Horizon's first 2 MiB; Windows' first 64 KiB are never allocatable).
    pub const NULL_END: u64 = 0x20_0000;
    /// Horizon's 32-bit code region: the modules, from its base in load order, 2 MiB aligned.
    pub const CODE_BASE: u64 = 0x20_0000;
    pub const CODE_END: u64 = 0x4000_0000;
    /// Thread stacks (SVC MapMemory targets, the main thread's stack): the stack region GetInfo reports.
    pub const STACK_BASE: u64 = 0x4000_0000;
    pub const STACK_END: u64 = 0x7C00_0000;
    /// The kernel area: TLS pages (TPIDRURO), the process's own pages the host writes.
    pub const KERNEL_BASE: u64 = 0x7C00_0000;
    pub const KERNEL_END: u64 = 0x7E00_0000;
    /// Host functions the guest calls (stubs the translated code dispatches to the host by address).
    pub const HOSTFN_BASE: u64 = 0x7E00_0000;
    pub const HOSTFN_END: u64 = 0x7FE0_0000;
    /// Left to Windows: KUSER_SHARED_DATA sits at 0x7FFE0000.
    pub const A32_HOLE: u64 = 0x7FE0_0000;
    pub const WINDOWS_SHARED_PAGE: u64 = 0x7FFE_0000;
    /// The heap region (SetHeapSize grows from its base): 2 GiB less the top 2 MiB.
    pub const HEAP_BASE: u64 = 0x8000_0000;
    pub const HEAP_END: u64 = 0xFFE0_0000;
    /// The end of the 32-bit address space.
    pub const SPACE_END: u64 = 0x1_0000_0000;

    /// Every region the host reserves, as (name, start, end).
    pub const REGIONS: [(&str, u64, u64); 5] = [
        ("code", CODE_BASE, CODE_END),
        ("stack", STACK_BASE, STACK_END),
        ("kernel", KERNEL_BASE, KERNEL_END),
        ("hostfn", HOSTFN_BASE, HOSTFN_END),
        ("heap", HEAP_BASE, HEAP_END),
    ];
}

/// The modules of a 32-bit program in the code region (`a32`), in `order()`, 2 MiB aligned.
pub fn layout_a32(size_of: &dyn Fn(&str) -> Option<usize>) -> Result<Vec<ModLayout>, String> {
    let mut out = vec![];
    let mut base = a32::CODE_BASE;
    for name in order() {
        let Some(size) = size_of(&name) else { continue };
        out.push(ModLayout {
            name,
            base,
            size: size as u64,
        });
        base = align_up(base + size as u64, ALIGN);
    }
    if base > a32::CODE_END {
        return Err(format!("32-bit modules end at {base:#x}, past the code region's end {:#x}", a32::CODE_END));
    }
    Ok(out)
}

pub fn order() -> Vec<String> {
    let mut v = vec!["main".to_string()];
    v.extend((0..10).map(|i| format!("subsdk{i}")));
    v.push("sdk".into());
    v
}

/// A module the game loads itself at run time (not mapped at start).
pub fn is_nro(name: &str) -> bool {
    name.starts_with("nro_")
}

/// `order()` then the NRO modules among `names`, sorted.
pub fn order_with<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut v = order();
    let mut nros: Vec<String> = names.into_iter().filter(|n| is_nro(n)).cloned().collect();
    nros.sort();
    v.extend(nros);
    v
}

pub fn align_up(v: u64, a: u64) -> u64 {
    (v + a - 1) & !(a - 1)
}

#[derive(Debug, Clone)]
pub struct ModLayout {
    pub name: String,
    pub base: u64,
    pub size: u64,
}

/// Layout for the modules present; `size_of(name)` gives the NSO image size of a present module.
pub fn layout(size_of: &dyn Fn(&str) -> Option<usize>) -> Result<Vec<ModLayout>, String> {
    layout_names(&order(), size_of)
}

/// The same over `names` in their order (`order_with`).
pub fn layout_names(
    names: &[String],
    size_of: &dyn Fn(&str) -> Option<usize>,
) -> Result<Vec<ModLayout>, String> {
    layout_names_at(names, size_of, FIRST_BASE)
}

/// `layout_names` from another first base (`WEB_FIRST_BASE` for a web build).
pub fn layout_names_at(
    names: &[String],
    size_of: &dyn Fn(&str) -> Option<usize>,
    first: u64,
) -> Result<Vec<ModLayout>, String> {
    let mut out = vec![];
    let mut base = first;
    for name in names.iter().cloned() {
        let Some(size) = size_of(&name) else { continue };
        out.push(ModLayout {
            name: name.clone(),
            base,
            size: size as u64,
        });
        base = align_up(base + size as u64, ALIGN);
    }
    if base > ADDRESS_LIMIT {
        return Err(format!("modules end at {base:#x}, above 2^39"));
    }
    Ok(out)
}

/// layout.json text, as Python's `json.dumps(..., indent=1) + '\n'`.
pub fn layout_json(mods: &[ModLayout]) -> String {
    let mut s = String::from("[");
    for (i, m) in mods.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!(
            "\n {{\n  \"name\": \"{}\",\n  \"base\": \"{:#x}\",\n  \"size\": \"{:#x}\"\n }}",
            m.name, m.base, m.size
        ));
    }
    s.push_str("\n]\n");
    s
}

/// layout.h text for the runtime.
pub fn layout_h(mods: &[ModLayout]) -> String {
    let mut lines = vec![
        "// Module layout chosen by recomp/layout.py. Generated; do not edit.".to_string(),
        "#pragma once".into(),
        String::new(),
    ];
    for m in mods {
        let u = m.name.to_uppercase();
        lines.push(format!("#define MOD_{u}_BASE {:#x}ull", m.base));
        lines.push(format!("#define MOD_{u}_SIZE {:#x}ull", m.size));
    }
    lines.push(String::new());
    lines.push(format!("#define MOD_COUNT {}", mods.len()));
    let list: Vec<String> = mods
        .iter()
        .map(|m| format!("X({}, {})", m.name, m.name.to_uppercase()))
        .collect();
    lines.push(format!("#define MOD_LIST(X) {}", list.join(" ")));
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_a32_regions_are_ordered_below_4_gib_and_clear_of_the_windows_page() {
        let mut end = a32::NULL_END;
        for (name, start, stop) in a32::REGIONS {
            assert!(start >= end && stop > start, "{name}");
            assert!(!(start..stop).contains(&a32::WINDOWS_SHARED_PAGE), "{name}");
            assert_eq!((start % ALIGN, stop % ALIGN), (0, 0), "{name}");
            end = stop;
        }
        assert!(end <= a32::SPACE_END);
        assert!((a32::A32_HOLE..a32::HEAP_BASE).contains(&a32::WINDOWS_SHARED_PAGE));
    }

    #[test]
    fn a32_modules_start_at_the_code_base_in_horizon_order() {
        let sizes = |n: &str| match n {
            "main" => Some(0xD4_1000),
            "sdk" => Some(0x46_0000),
            _ => None,
        };
        let l = layout_a32(&sizes).unwrap();
        let got: Vec<(&str, u64)> = l.iter().map(|m| (m.name.as_str(), m.base)).collect();
        assert_eq!(got, [("main", 0x20_0000), ("sdk", 0x100_0000)]);
        assert!(layout_a32(&|n: &str| (n == "main").then_some(0x4000_0000)).is_err());
    }
}
