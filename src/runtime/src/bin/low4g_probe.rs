//! low4g_probe (A32-W1): can a 32-bit guest keep guest = host addresses on Windows? At process start it walks the
//! low 4 GiB with VirtualQuery and prints every region that is not free (base, size, state, type, protection, the
//! mapped file), then reserves each region of the a32 layout (`translator/src/loader/layout.rs`, `a32::REGIONS`) at
//! its exact address and says which held. Arguments, if any, are PE files (a game's exe and code DLL) whose
//! preferred base and ASLR flags it prints (read only; nothing is loaded or run).
//!
//!   cargo run --release -p runtime --bin low4g_probe -- [<pe file>...]

#[allow(dead_code)]
#[path = "../../../translator/src/loader/layout.rs"]
mod layout;

#[cfg(not(windows))]
fn main() {
    eprintln!("low4g_probe: Windows only");
}

#[cfg(windows)]
fn main() {
    use layout::a32;
    use std::ffi::c_void;
    use windows_sys::Win32::System::Memory::*;
    use windows_sys::Win32::System::ProcessStatus::GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    const LIMIT: u64 = a32::SPACE_END;
    let name_of = |addr: u64| -> String {
        let mut buf = [0u16; 512];
        // SAFETY: a valid buffer of its stated length; the address is only looked up.
        let n = unsafe { GetMappedFileNameW(GetCurrentProcess(), addr as *const c_void, buf.as_mut_ptr(), buf.len() as u32) };
        String::from_utf16_lossy(&buf[..n as usize])
    };
    let query = |addr: u64| -> Option<MEMORY_BASIC_INFORMATION> {
        // SAFETY: VirtualQuery writes one MEMORY_BASIC_INFORMATION into the zeroed struct.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let n = unsafe { VirtualQuery(addr as *const c_void, &mut info, std::mem::size_of_val(&info)) };
        (n != 0).then_some(info)
    };
    let used_in = |start: u64, end: u64| -> Vec<(u64, u64, String)> {
        let mut out = vec![];
        let mut at = start;
        while at < end {
            let Some(info) = query(at) else { break };
            let (base, size) = (info.BaseAddress as u64, info.RegionSize as u64);
            if info.State != MEM_FREE {
                let kind = match info.Type {
                    MEM_IMAGE => "image",
                    MEM_MAPPED => "mapped",
                    MEM_PRIVATE => "private",
                    _ => "?",
                };
                let state = if info.State == MEM_COMMIT { "commit" } else { "reserve" };
                let file = if info.Type == MEM_PRIVATE { String::new() } else { name_of(base) };
                out.push((base, size, format!("{state:<7} {kind:<7} protect {:#05x} {file}", info.Protect)));
            }
            at = base + size.max(0x1000);
        }
        out
    };

    let say = |line: String| println!("{line}");
    say(format!("low4g_probe: pid {}, exe {}", std::process::id(), std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
    say("mapped below 4 GiB at start:".into());
    let before = used_in(0, LIMIT);
    for (base, size, what) in &before {
        say(format!("  {base:#011x}..{:#011x} {:>10} {what}", base + size, size));
    }
    say(format!("  {} regions, {} KiB", before.len(), before.iter().map(|r| r.1).sum::<u64>() / 1024));

    say("reserving the a32 layout at its addresses:".into());
    let mut held = 0;
    for (name, start, end) in a32::REGIONS {
        let size = (end - start) as usize;
        // SAFETY: a reservation (no commit) at a fixed address; the result is checked, nothing is touched.
        let got = unsafe { VirtualAlloc(start as *const c_void, size, MEM_RESERVE, PAGE_NOACCESS) } as u64;
        if got == start {
            held += 1;
            say(format!("  {name:<7} {start:#011x}..{end:#011x} reserved"));
        } else {
            let error = std::io::Error::last_os_error();
            say(format!("  {name:<7} {start:#011x}..{end:#011x} FAILED ({error}); in the way:"));
            for (base, size, what) in used_in(start, end) {
                say(format!("      {base:#011x}..{:#011x} {what}", base + size));
            }
        }
    }
    say(format!("{held} of {} regions reserved", a32::REGIONS.len()));
    let after = used_in(0, LIMIT);
    let foreign: Vec<_> = after
        .iter()
        .filter(|(base, _, _)| !a32::REGIONS.iter().any(|&(_, s, e)| (s..e).contains(base)))
        .collect();
    say(format!("below 4 GiB outside the layout after reserving: {} regions", foreign.len()));
    for (base, size, what) in foreign {
        say(format!("  {base:#011x}..{:#011x} {what}", base + size));
    }

    for path in std::env::args().skip(1) {
        match std::fs::read(&path) {
            Ok(pe) => say(format!("{path}: {}", pe_flags(&pe))),
            Err(e) => say(format!("{path}: {e}")),
        }
    }
}

/// A PE file's machine, preferred image base and DllCharacteristics (DYNAMIC_BASE 0x40, HIGH_ENTROPY_VA 0x20).
#[cfg(windows)]
fn pe_flags(pe: &[u8]) -> String {
    let u16_at = |o: usize| pe.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| pe.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let Some(nt) = u32_at(0x3C).map(|o| o as usize).filter(|&o| pe.get(o..o + 4) == Some(b"PE\0\0")) else {
        return "not a PE file".into();
    };
    let opt = nt + 24;
    let (Some(magic), Some(dll)) = (u16_at(opt), u16_at(opt + 70)) else {
        return "truncated".into();
    };
    let base = if magic == 0x20B {
        pe.get(opt + 24..opt + 32).map(|b| u64::from_le_bytes(b.try_into().unwrap())).unwrap_or(0)
    } else {
        u32_at(opt + 28).unwrap_or(0) as u64
    };
    format!(
        "PE32{} image base {base:#x}, DllCharacteristics {dll:#06x} (DYNAMIC_BASE {}, HIGH_ENTROPY_VA {})",
        if magic == 0x20B { "+" } else { "" },
        dll & 0x40 != 0,
        dll & 0x20 != 0
    )
}
