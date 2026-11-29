//! Call stacks of the process's large virtual-memory commits (MEM3, `NXGFX_MEM_STACKS=1` beside
//! `NXGFX_MEM_CENSUS`; a diagnostic, off by default).
//!
//! The census names an owner for each committed region it can place (guest, heaps, this layer's mapped blocks); the
//! rest is "other private" with no owner. This hooks `ntdll!NtAllocateVirtualMemory` (every `VirtualAlloc` and the
//! heaps' own segments go through it) and keeps the stack of each commit of 1 MB and up in a fixed ring, without
//! allocating (the hook runs under the heap's own allocations). The census then names each "other" allocation by
//! the stack of the newest commit inside it: the first frames outside the system DLLs.
//!
//! Regions the kernel maps into the process without that call (a driver's device-memory backing) have no stack.

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    const RING: usize = 1 << 16;
    const DEPTH: usize = 24;
    /// Commits recorded: at least this large.
    const MIN: usize = 1 << 20;

    struct Entry {
        base: AtomicU64,
        size: AtomicU64,
        frames: [AtomicU64; DEPTH],
    }
    #[allow(clippy::declare_interior_mutable_const)]
    const E: Entry = Entry {
        base: AtomicU64::new(0),
        size: AtomicU64::new(0),
        frames: [const { AtomicU64::new(0) }; DEPTH],
    };
    static ENTRIES: [Entry; RING] = [E; RING];
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static ORIG: AtomicU64 = AtomicU64::new(0);
    static ON: AtomicBool = AtomicBool::new(false);

    type NtAlloc = unsafe extern "system" fn(isize, *mut *mut u8, usize, *mut usize, u32, u32) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn RtlCaptureStackBackTrace(skip: u32, n: u32, out: *mut *mut u8, hash: *mut u32) -> u16;
        fn GetModuleHandleA(name: *const u8) -> isize;
        fn GetProcAddress(m: isize, name: *const u8) -> *const u8;
        fn VirtualProtect(a: *const u8, n: usize, new: u32, old: *mut u32) -> i32;
        fn VirtualAlloc(a: *const u8, n: usize, t: u32, p: u32) -> *mut u8;
        fn FlushInstructionCache(p: isize, a: *const u8, n: usize) -> i32;
    }

    unsafe extern "system" fn hook(
        process: isize,
        base: *mut *mut u8,
        zero: usize,
        size: *mut usize,
        ty: u32,
        prot: u32,
    ) -> i32 {
        let orig: NtAlloc = core::mem::transmute(ORIG.load(Ordering::Relaxed) as usize);
        let r = orig(process, base, zero, size, ty, prot);
        // this process (-1), committed, large
        if r >= 0 && process == -1 && ty & 0x1000 != 0 && !size.is_null() && *size >= MIN {
            let i = NEXT.fetch_add(1, Ordering::Relaxed) % RING;
            let e = &ENTRIES[i];
            let mut f = [core::ptr::null_mut::<u8>(); DEPTH];
            let n = RtlCaptureStackBackTrace(1, DEPTH as u32, f.as_mut_ptr(), core::ptr::null_mut()) as usize;
            e.base.store(0, Ordering::Relaxed);
            for (k, slot) in e.frames.iter().enumerate() {
                slot.store(if k < n { f[k] as u64 } else { 0 }, Ordering::Relaxed);
            }
            e.size.store(*size as u64, Ordering::Relaxed);
            e.base.store(*base as u64, Ordering::Release);
        }
        r
    }

    /// Hooks NtAllocateVirtualMemory when `NXGFX_MEM_STACKS=1` (once; before the device is made).
    pub fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if std::env::var("NXGFX_MEM_STACKS").as_deref() != Ok("1") {
                return;
            }
            // SAFETY: ntdll's syscall stub is read, a copy of its two first instructions and the syscall is made
            // executable as the original, and the stub's first 12 bytes become a jump to `hook`
            unsafe {
                let nt = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
                let f = GetProcAddress(nt, c"NtAllocateVirtualMemory".as_ptr().cast());
                if f.is_null() {
                    return;
                }
                let b = core::slice::from_raw_parts(f, 8);
                // mov r10, rcx; mov eax, <service>
                if b[..4] != [0x4c, 0x8b, 0xd1, 0xb8] {
                    crate::vklog!("memory stacks: NtAllocateVirtualMemory is not the expected stub: not hooked");
                    return;
                }
                let tramp = VirtualAlloc(core::ptr::null(), 4096, 0x3000, 0x40);
                if tramp.is_null() {
                    return;
                }
                // mov r10, rcx; mov eax, ssn; syscall; ret
                let code = [0x4c, 0x8b, 0xd1, 0xb8, b[4], b[5], b[6], b[7], 0x0f, 0x05, 0xc3];
                core::ptr::copy_nonoverlapping(code.as_ptr(), tramp, code.len());
                ORIG.store(tramp as u64, Ordering::Relaxed);
                let mut jmp = [0u8; 12];
                jmp[0] = 0x48;
                jmp[1] = 0xb8;
                jmp[2..10].copy_from_slice(&(hook as *const () as usize as u64).to_le_bytes());
                jmp[10] = 0xff;
                jmp[11] = 0xe0;
                let mut old = 0u32;
                if VirtualProtect(f, 12, 0x40, &mut old) == 0 {
                    return;
                }
                core::ptr::copy_nonoverlapping(jmp.as_ptr(), f as *mut u8, 12);
                VirtualProtect(f, 12, old, &mut old);
                FlushInstructionCache(-1, f, 12);
                ON.store(true, Ordering::Release);
                crate::vklog!("memory stacks: NtAllocateVirtualMemory hooked (commits of 1 MB and up keep their stack)");
            }
        });
    }

    pub fn on() -> bool {
        ON.load(Ordering::Acquire)
    }

    /// The recorded commits: (base, size, frames), oldest first.
    pub fn entries() -> Vec<(u64, u64, Vec<u64>)> {
        let n = NEXT.load(Ordering::Acquire);
        let lo = n.saturating_sub(RING);
        (lo..n)
            .filter_map(|i| {
                let e = &ENTRIES[i % RING];
                let base = e.base.load(Ordering::Acquire);
                (base != 0).then(|| {
                    let fr = e
                        .frames
                        .iter()
                        .map(|f| f.load(Ordering::Relaxed))
                        .take_while(|&f| f != 0)
                        .collect();
                    (base, e.size.load(Ordering::Relaxed), fr)
                })
            })
            .collect()
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
mod imp {
    pub fn install() {}
    pub fn on() -> bool {
        false
    }
    pub fn entries() -> Vec<(u64, u64, Vec<u64>)> {
        Vec::new()
    }
}

pub use imp::{entries, install, on};

/// A frame's name: `module+rva`, the module's file name only.
#[cfg(windows)]
pub fn frame_name(addr: u64) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleExW(flags: u32, addr: *const u16, m: *mut isize) -> i32;
        fn GetModuleFileNameW(m: isize, buf: *mut u16, n: u32) -> u32;
    }
    let mut m = 0isize;
    // FROM_ADDRESS | UNCHANGED_REFCOUNT
    // SAFETY: a lookup by address into our own buffers
    if unsafe { GetModuleHandleExW(0x4 | 0x2, addr as *const u16, &mut m) } == 0 {
        return format!("{addr:#x}");
    }
    let mut buf = [0u16; 520];
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&buf[..n]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
    format!("{file}+{:x}", addr - m as u64)
}
#[cfg(not(windows))]
pub fn frame_name(addr: u64) -> String {
    format!("{addr:#x}")
}

/// Whether a frame is in a system DLL (left out of an owner's name).
pub fn system_frame(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    ["ntdll.dll", "kernelbase.dll", "kernel32.dll", "ucrtbase.dll", "msvcrt.dll"]
        .iter()
        .any(|s| l.starts_with(s))
}

/// An owner's name from a stack: its first `n` frames outside the system DLLs, and when those are all another
/// module's (a driver's), the first two frames of this one's after them (the call into the driver).
pub fn owner_of(frames: &[u64], n: usize) -> String {
    let all: Vec<String> = frames
        .iter()
        .map(|&f| frame_name(f))
        .filter(|s| !system_frame(s))
        .collect();
    let own = frame_name(owner_of as *const () as usize as u64);
    let own_mod = own.split('+').next().unwrap_or("").to_string();
    let mut names: Vec<String> = all.iter().take(n).cloned().collect();
    if !names.iter().any(|s| s.starts_with(&own_mod)) {
        names.extend(all.iter().skip(n).filter(|s| s.starts_with(&own_mod)).take(2).cloned());
    }
    if names.is_empty() {
        "(system only)".into()
    } else {
        names.join(" < ")
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod tests {
    /// A commit made after the hook is installed is recorded with a stack that holds this test's own image.
    #[test]
    fn a_large_commit_is_recorded_with_its_stack() {
        std::env::set_var("NXGFX_MEM_STACKS", "1");
        super::install();
        assert!(super::on());
        #[link(name = "kernel32")]
        extern "system" {
            fn VirtualAlloc(a: *const u8, n: usize, t: u32, p: u32) -> *mut u8;
            fn VirtualFree(a: *mut u8, n: usize, t: u32) -> i32;
        }
        let p = unsafe { VirtualAlloc(core::ptr::null(), 3 << 20, 0x3000, 0x04) };
        assert!(!p.is_null());
        let e = super::entries();
        let hit = e.iter().rev().find(|x| x.0 == p as u64).expect("recorded");
        assert_eq!(hit.1, 3 << 20);
        let owner = super::owner_of(&hit.2, 2);
        assert!(!owner.contains("ntdll") && !owner.contains("(system only)"), "{owner}");
        // a small commit is not recorded
        let q = unsafe { VirtualAlloc(core::ptr::null(), 64 << 10, 0x3000, 0x04) };
        assert!(!super::entries().iter().any(|x| x.0 == q as u64));
        unsafe {
            VirtualFree(p, 0, 0x8000);
            VirtualFree(q, 0, 0x8000);
        }
    }

    #[test]
    fn system_frames_are_left_out_of_an_owner() {
        assert!(super::system_frame("KERNELBASE.dll+1234"));
        assert!(super::system_frame("ntdll.dll+10"));
        assert!(!super::system_frame("nvoglv64.dll+10"));
    }
}
