//! The macOS platform layer (arm64 and x86_64): what `mem.rs`, `fault.rs`, `fiber.rs`, `profile.rs` and
//! `process.rs` do with Mach on Darwin.
//!
//! - **Memory.** A reservation is `mach_vm_map` at a fixed address with no access and read-write maximum
//!   protection; commit is `mach_vm_protect` read-write (after `MADV_FREE_REUSE`), decommit is
//!   `MADV_FREE_REUSABLE` + no access. Darwin has no `MAP_FIXED_NOREPLACE`, so a fixed `mach_vm_map` is the
//!   collision-safe form: it fails instead of replacing an existing mapping.
//! - **Write watch.** There is no `userfaultfd`. Until the push model lands (`mprotect` + `SIGBUS`, docs/43 P2-M6)
//!   `written_pages` answers `None` and callers use their snapshot path, as for memory without a watch on Windows.
//! - **Faults.** One `sigaction` handler for SIGSEGV/SIGBUS/SIGILL/SIGFPE/SIGTRAP passes each fault to the hooks;
//!   the interrupted pc/sp come from `thread_get_state(ARM_THREAD_STATE64)`, not from `ucontext` (libc exposes no
//!   Darwin `ucontext_t`).
//! - **Thread samples.** `pthread_kill(SIGPROF)` and the same thread-state read give the profiler a pc and CPU time.
//! - **Memory cap.** A watchdog on `task_info(MACH_TASK_BASIC_INFO)` resident size; Darwin has no per-process
//!   commit charge to cap in the kernel.

#![allow(clippy::missing_safety_doc)]

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const PAGE: u64 = 0x1000;

/// The 32-bit guest map's backing offset (`a32::BACKING`, docs/43 R19): macOS cannot reserve the low 4 GiB, so the
/// A32 space is backed by a host window and a guest address below 4 GiB maps to `a + BACKING` while it is set. The
/// runtime's own 64-bit lanes' addresses pass through.
fn backed(a: u64) -> u64 {
    let off = crate::a32::BACKING.load(Ordering::Relaxed);
    if off != 0 && a < 1 << 32 {
        a + off
    } else {
        a
    }
}

// ---------------------------------------------------------------- Mach FFI

#[allow(non_camel_case_types)]
type mach_port_t = u32;
#[allow(non_camel_case_types)]
type kern_return_t = i32;

const KERN_SUCCESS: kern_return_t = 0;
const VM_PROT_NONE: u32 = 0;
const VM_PROT_READ: u32 = 1;
const VM_PROT_WRITE: u32 = 2;
const VM_FLAGS_ANYWHERE: i32 = 1;
const VM_FLAGS_FIXED: i32 = 0;
const VM_INHERIT_NONE: u32 = 0;

unsafe extern "C" {
    static mach_task_self_: mach_port_t;
    fn mach_vm_map(
        task: mach_port_t,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        object: mach_port_t,
        offset: u64,
        copy: i32,
        cur_protection: u32,
        max_protection: u32,
        inheritance: u32,
    ) -> kern_return_t;
    fn mach_vm_deallocate(task: mach_port_t, address: u64, size: u64) -> kern_return_t;
    fn mach_vm_protect(
        task: mach_port_t,
        address: u64,
        size: u64,
        set_maximum: i32,
        new_protection: u32,
    ) -> kern_return_t;
    fn mach_vm_read_overwrite(
        task: mach_port_t,
        address: u64,
        size: u64,
        data: u64,
        out_size: *mut u64,
    ) -> kern_return_t;
    fn mach_vm_region(
        task: mach_port_t,
        address: *mut u64,
        size: *mut u64,
        flavor: i32,
        info: *mut i32,
        count: *mut u32,
        object_name: *mut mach_port_t,
    ) -> kern_return_t;
    fn thread_get_state(
        thread: mach_port_t,
        flavor: i32,
        state: *mut u32,
        count: *mut u32,
    ) -> kern_return_t;
    #[allow(dead_code)]
    fn mach_port_deallocate(task: mach_port_t, name: mach_port_t) -> kern_return_t;
    fn thread_info(
        thread: mach_port_t,
        flavor: i32,
        info: *mut i32,
        count: *mut u32,
    ) -> kern_return_t;
    fn task_info(task: mach_port_t, flavor: i32, info: *mut i32, count: *mut u32) -> kern_return_t;
    fn pthread_mach_thread_np(thread: libc::pthread_t) -> mach_port_t;
    fn backtrace(buf: *mut *mut libc::c_void, n: libc::c_int) -> libc::c_int;
    fn sysctlbyname(
        name: *const libc::c_char,
        oldp: *mut libc::c_void,
        oldlenp: *mut libc::size_t,
        newp: *mut libc::c_void,
        newlen: libc::size_t,
    ) -> libc::c_int;
}

const ARM_THREAD_STATE64: i32 = 6;
const ARM_THREAD_STATE64_COUNT: u32 = 68;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ArmThreadState64 {
    x: [u64; 29],
    fp: u64,
    lr: u64,
    sp: u64,
    pc: u64,
    cpsr: u32,
    pad: u32,
}

fn state_of(thread: mach_port_t) -> Option<ArmThreadState64> {
    let mut s = ArmThreadState64::default();
    let mut n = ARM_THREAD_STATE64_COUNT;
    // SAFETY: `s` is the ARM_THREAD_STATE64 layout and `n` its word count
    let r = unsafe {
        thread_get_state(
            thread,
            ARM_THREAD_STATE64,
            &mut s as *mut _ as *mut u32,
            &mut n,
        )
    };
    (r == KERN_SUCCESS).then_some(s)
}

fn state_self() -> Option<ArmThreadState64> {
    // SAFETY: pthread_mach_thread_np and thread_get_state on our own thread
    unsafe { state_of(pthread_mach_thread_np(libc::pthread_self())) }
}

/// The protection of the region holding `addr`: `None` outside every mapping.
// ---------------------------------------------------------------- reservations

/// Reservations made through this layer (base -> size): the allocation base queries and `release`.
static RESERVATIONS: Mutex<std::collections::BTreeMap<u64, u64>> =
    Mutex::new(std::collections::BTreeMap::new());

const PS_LIMIT: u64 = 1 << 39;
const PS_FREE: u8 = 0;
const PS_RESERVED: u8 = 1;
const PS_NONE: u8 = 2;
const PS_RW: u8 = 4;

static PSTATE: AtomicU64 = AtomicU64::new(0);
/// Guest 4 KiB page states above the map (host tables, tests): one byte a page, per reservation.
static HIGH: Mutex<std::collections::BTreeMap<u64, Vec<u8>>> =
    Mutex::new(std::collections::BTreeMap::new());

fn pstate() -> *mut u8 {
    let p = PSTATE.load(Ordering::Acquire) as *mut u8;
    if !p.is_null() {
        return p;
    }
    // SAFETY: an anonymous mapping of our own; only the pages written cost memory
    let m = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            (PS_LIMIT / PAGE) as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    if m == libc::MAP_FAILED {
        crate::rt::fatal("memory: the page state map could not be reserved");
    }
    match PSTATE.compare_exchange(0, m as u64, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => m as *mut u8,
        Err(other) => {
            // SAFETY: our own mapping, never published
            unsafe { libc::munmap(m, (PS_LIMIT / PAGE) as usize) };
            other as *mut u8
        }
    }
}

fn ps_set(addr: u64, n: u64, v: u8) {
    if n == 0 {
        return;
    }
    if addr >= PS_LIMIT {
        let mut h = HIGH.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((&base, st)) = h.range_mut(..=addr).next_back() {
            let (i, e) = (
                ((addr - base) / PAGE) as usize,
                ((addr + n - base).div_ceil(PAGE) as usize).min(st.len()),
            );
            if i < e {
                st[i..e].fill(v);
            }
        }
        return;
    }
    let end = (addr + n).min(PS_LIMIT);
    let (a, b) = (addr / PAGE, end.div_ceil(PAGE));
    // SAFETY: inside the map
    unsafe { core::ptr::write_bytes(pstate().add(a as usize), v, (b - a) as usize) };
}

fn ps_get(addr: u64) -> u8 {
    if addr >= PS_LIMIT {
        let h = HIGH.lock().unwrap_or_else(|p| p.into_inner());
        return match h.range(..=addr).next_back() {
            Some((&base, st)) => st
                .get(((addr - base) / PAGE) as usize)
                .copied()
                .unwrap_or(PS_FREE),
            None => PS_FREE,
        };
    }
    // SAFETY: inside the map
    unsafe { *pstate().add((addr / PAGE) as usize) }
}

/// Guest-only check for stack and TLS accesses in the reserved backing. Unlike
/// `readable`, no foreign mappings are possible here, so the runtime's 4K
/// page state suffices without a Mach read for every interpreted stack word.
pub(crate) fn guest_pages(a: u64, n: u64, write: bool) -> bool {
    let first = backed(a);
    let need = if write { PS_RW } else { PS_NONE + 1 };
    let mut page = first;
    while page < first + n {
        if ps_get(page) < need {
            return false;
        }
        page = (page | (PAGE - 1)) + 1;
    }
    true
}

/// Clean and invalidate an A32 data span using Apple's data-cache operation.
/// Do not touch a lazy reservation: faulting it in may require the caller's
/// heap lock. A missing page or unsupported host operation is not success.
///
/// # Safety
/// The caller must validate guest access and keep the backing mapped until
/// this returns. `addr` is a guest address, never a raw host pointer.
pub unsafe fn flush_a32_data(addr: u64, len: u64) -> bool {
    extern "C" {
        fn sys_cache_control(op: i32, start: *mut core::ffi::c_void, len: usize) -> i32;
    }
    const FLUSH_DCACHE: i32 = 2; // libkern/OSCacheControl.h: kCacheFunctionFlushDcache
    if len == 0 || addr >= 1 << 32 || len > (1 << 32) - addr || !guest_pages(addr, len, false) {
        return false;
    }
    // SAFETY: caller pins this range, and every translated page is committed.
    if unsafe { sys_cache_control(FLUSH_DCACHE, backed(addr) as *mut _, len as usize) } != 0 {
        return false;
    }
    // Even on a coherent host where the OS can elide cache maintenance,
    // complete the issuing CPU's accesses before returning to the guest.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
    true
}

fn track(addr: u64, n: u64) {
    RESERVATIONS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(addr, n);
    if addr >= PS_LIMIT {
        HIGH.lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(addr, vec![PS_RESERVED; n.div_ceil(PAGE) as usize]);
    } else {
        ps_set(addr, n, PS_RESERVED);
    }
}

/// Reserves [addr, addr+n) exactly there (no access). Fails when the range is occupied.
pub fn reserve(addr: u64, n: u64, _watch: bool) -> bool {
    // The backed 32-bit space is already reserved: its regions' reserves inside `Space::a32` are no-ops over the
    // backing window (docs/43 R19).
    let off = crate::a32::BACKING.load(Ordering::Relaxed);
    if off != 0 && addr < 1 << 32 {
        return true;
    }
    let mut at = addr;
    // SAFETY: a fixed mapping of our own; VM_FLAGS_FIXED without OVERWRITE fails on a collision
    let r = unsafe {
        mach_vm_map(
            mach_task_self_,
            &mut at,
            n,
            0,
            VM_FLAGS_FIXED,
            0,
            0,
            0,
            VM_PROT_NONE,
            VM_PROT_READ | VM_PROT_WRITE,
            VM_INHERIT_NONE,
        )
    };
    if r != KERN_SUCCESS || at != addr {
        return false;
    }
    track(addr, n);
    true
}

/// Reserves n bytes wherever the kernel likes.
pub fn reserve_anywhere(n: u64, _watch: bool) -> Option<u64> {
    let mut at = 0u64;
    // SAFETY: a fresh anonymous mapping
    let r = unsafe {
        mach_vm_map(
            mach_task_self_,
            &mut at,
            n,
            0,
            VM_FLAGS_ANYWHERE,
            0,
            0,
            0,
            VM_PROT_NONE,
            VM_PROT_READ | VM_PROT_WRITE,
            VM_INHERIT_NONE,
        )
    };
    if r != KERN_SUCCESS {
        return None;
    }
    track(at, n);
    Some(at)
}

pub fn release(addr: u64) {
    let n = RESERVATIONS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&addr);
    if let Some(n) = n {
        // SAFETY: a whole reservation of ours
        unsafe { mach_vm_deallocate(mach_task_self_, addr, n) };
        if addr >= PS_LIMIT {
            HIGH.lock().unwrap_or_else(|p| p.into_inner()).remove(&addr);
        } else {
            ps_set(addr, n, PS_FREE);
        }
    }
}

pub fn commit(addr: u64, n: u64) -> bool {
    if n == 0 {
        return true;
    }
    // The backed 32-bit space commits in place (the window is one reservation): the REUSE dance below is Darwin's
    // per-page bookkeeping for released ranges and costs minutes over the A32 heap's 2 GiB, and buys nothing here
    // (docs/43 R19) — the protection change is the whole commit.
    let off = crate::a32::BACKING.load(Ordering::Relaxed);
    let guest = off != 0 && addr < 1 << 32;
    let addr = if guest { addr + off } else { addr };
    let in_place = guest || crate::guestfile::contains(addr, n);
    if !in_place {
        // SAFETY: inside a reservation of ours; FREE_REUSE undoes the FREE_REUSABLE state, then the protection rises
        unsafe {
            libc::madvise(addr as *mut _, n as usize, libc::MADV_FREE_REUSE);
        }
    }
    let ok = set_prot(addr, n, VM_PROT_READ | VM_PROT_WRITE);
    if ok {
        ps_set(addr, n, PS_RW);
        if in_place {
            crate::guestfile::committed(addr, n);
        }
    }
    ok
}

pub fn decommit(addr: u64, n: u64) -> bool {
    if n == 0 {
        return true;
    }
    let off = crate::a32::BACKING.load(Ordering::Relaxed);
    let guest = off != 0 && addr < 1 << 32;
    let addr = if guest { addr + off } else { addr };
    if !guest && crate::guestfile::contains(addr, n) {
        return decommit_file(addr, n);
    }
    if !guest {
        // SAFETY: inside a reservation of ours; FREE_REUSABLE is Darwin's release for anonymous pages
        unsafe {
            libc::madvise(addr as *mut _, n as usize, libc::MADV_FREE_REUSABLE);
        }
    }
    let ok = set_prot(addr, n, VM_PROT_NONE);
    if ok {
        ps_set(addr, n, PS_RESERVED);
        if guest {
            // in files: what the game gives back leaves the files too (anonymous: it stays, as it always has)
            crate::guestfile::decommitted(addr, n);
        }
    }
    ok
}

/// An A64 physical unmap may release only one 4 KiB guest page of a 16 KiB
/// file page. Punch only whole pages; clear a shared edge without revoking
/// the neighbouring mappings or leaving stale bytes for the next commit.
fn decommit_file(addr: u64, n: u64) -> bool {
    const HOST: u64 = 0x4000;
    let end = addr + n;
    let edge = |start: u64, stop: u64| {
        if start == stop {
            return true;
        }
        let page = start & !(HOST - 1);
        let mut keep = VM_PROT_NONE;
        for a in (page..page + HOST).step_by(PAGE as usize) {
            if !(start..stop).contains(&a) {
                keep = keep.max(match ps_get(a) {
                    PS_RW => VM_PROT_READ | VM_PROT_WRITE,
                    3 => VM_PROT_READ,
                    _ => VM_PROT_NONE,
                });
            }
        }
        if !set_prot(page, HOST, VM_PROT_READ | VM_PROT_WRITE) {
            return false;
        }
        // SAFETY: the reservation is ours and only the released guest bytes are written.
        unsafe { core::ptr::write_bytes(start as *mut u8, 0, (stop - start) as usize) };
        set_prot(page, HOST, keep)
    };
    let first = crate::mem::align_up(addr, HOST).min(end);
    let last = (end & !(HOST - 1)).max(first);
    if !edge(addr, first)
        || !edge(last, end)
        || (last > first && !set_prot(first, last - first, VM_PROT_NONE))
    {
        return false;
    }
    ps_set(addr, n, PS_RESERVED);
    crate::guestfile::decommitted(addr, n);
    true
}

/// 0 no access, 1 read, 2 read-write (`mem::Prot` in that order).
pub fn protect(addr: u64, n: u64, prot: u8) -> bool {
    if n == 0 {
        return true;
    }
    let addr = backed(addr);
    let p = match prot {
        0 => VM_PROT_NONE,
        1 => VM_PROT_READ,
        _ => VM_PROT_READ | VM_PROT_WRITE,
    };
    let ok = set_prot(addr, n, p);
    if ok {
        ps_set(addr, n, PS_NONE + prot.min(2));
    }
    ok
}

/// Sets the current protection of [addr, addr+n). Darwin's `mach_vm_protect` cannot set a permission above the
/// mapping's maximum; the reservation's maximum is read-write, and the guest's pages are only ever no-access, read or
/// read-write (the translated code runs from the code dylib, never from here), so only the current protection changes
/// — lowering to read for a module's text/rodata and raising back to read-write for its data always fits under the
/// maximum. The maximum is never touched: raising it above the reservation's was refused (W^X), and lowering it below
/// a later commit would make that commit fail.
fn set_prot(addr: u64, n: u64, prot: u32) -> bool {
    // The host page is 16 KiB on Apple Silicon; a 4 KiB guest range is widened to it, and the guest's finer
    // 4 KiB state stays in PSTATE (over-permission is harmless; the guest never touches the neighbour).
    const HOST: u64 = 0x4000;
    let (a, e) = (addr & !(HOST - 1), (addr + n + HOST - 1) & !(HOST - 1));
    // SAFETY: inside a mapping of ours
    unsafe { mach_vm_protect(mach_task_self_, a, e - a, 0, prot) == KERN_SUCCESS }
}

/// Zeroed host memory (populated at first touch), for the runtime's own tables.
pub fn host_alloc(n: u64) -> Option<*mut u8> {
    // SAFETY: a fresh anonymous mapping
    let p = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            n as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    (p != libc::MAP_FAILED).then_some(p as *mut u8)
}

/// Copies [addr, addr+n) into `out` without faulting: false where part of it cannot be read.
pub fn read_nofault(addr: u64, out: &mut [u8]) -> bool {
    if out.is_empty() {
        return true;
    }
    let mut got = 0u64;
    // SAFETY: mach_vm_read_overwrite reads through the page tables and fails instead of faulting
    unsafe {
        mach_vm_read_overwrite(
            mach_task_self_,
            addr,
            out.len() as u64,
            out.as_mut_ptr() as u64,
            &mut got,
        ) == KERN_SUCCESS
            && got == out.len() as u64
    }
}

/// Every byte of [addr, addr+n) is mapped and readable.
pub fn readable(addr: u64, n: u64) -> bool {
    let addr = backed(addr);
    let end = addr.saturating_add(n.max(1));
    let mut a = addr;
    let mut b = [0u8; 1];
    while a < end {
        if a < PS_LIMIT && matches!(ps_get(a), PS_RESERVED | PS_NONE) {
            return false;
        }
        // A page the state map calls committed (or one outside it) must also be readable to the kernel.
        if !read_nofault(a, &mut b) {
            return false;
        }
        a = (a | (PAGE - 1)) + 1;
    }
    true
}

/// Committed bytes of [a, a+n) (any protection).
pub fn committed_in(a: u64, n: u64) -> u64 {
    if a >= PS_LIMIT {
        return committed_runs(a, n).iter().map(|r| r.1).sum();
    }
    let end = (a + n).min(PS_LIMIT);
    let p = pstate();
    let mut total = 0u64;
    let mut i = a / PAGE;
    let e = end.div_ceil(PAGE);
    while i < e {
        // SAFETY: inside the map
        if unsafe { *p.add(i as usize) } >= PS_NONE {
            total += PAGE;
        }
        i += 1;
    }
    total
}

/// The committed runs of [a, a+n): (start, length) pairs, at the guest's 4 KiB page size.
pub fn committed_runs(a: u64, n: u64) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    let end = if a >= PS_LIMIT {
        a + n
    } else {
        (a + n).min(PS_LIMIT)
    };
    let mut p = a & !(PAGE - 1);
    while p < end {
        let next = (p + PAGE).min(end);
        if ps_get(p) >= PS_NONE {
            let s = p.max(a);
            match out.last_mut() {
                Some(l) if l.0 + l.1 == s => l.1 += next - s,
                _ => out.push((s, next - s)),
            }
        }
        p = next;
    }
    out
}

/// What `query` says of one page: (committed, protection 0 none / 1 read / 2 read-write, the reservation's base
/// and size). None outside every reservation of this layer.
pub fn query(addr: u64) -> Option<(bool, u8, u64, u64)> {
    let r = RESERVATIONS.lock().unwrap_or_else(|p| p.into_inner());
    let (&base, &size) = r.range(..=addr).next_back()?;
    if addr >= base + size {
        return None;
    }
    let st = ps_get(addr);
    Some((st >= PS_NONE, st.saturating_sub(PS_NONE), base, size))
}

/// The first mapping the kernel has in [addr, addr+n), whoever made it: (base, size, protection, maximum
/// protection), the protections as VM_PROT bits. `query` knows only this layer's reservations; this is for saying
/// what a foreign mapping is (`mem::describe_taken`). A reservation with no access in its maximum protection is
/// one `vmmap` does not list (libmalloc's pointer range is such a one).
pub fn kernel_region(addr: u64, n: u64) -> Option<(u64, u64, u32, u32)> {
    const VM_REGION_BASIC_INFO_64: i32 = 9;
    // vm_region_basic_info_64 (36 bytes, packed to 4): protection and max_protection are its first two words
    let mut info = [0i32; 9];
    let mut count = info.len() as u32;
    let (mut at, mut size, mut object) = (addr, 0u64, 0 as mach_port_t);
    // SAFETY: a query of our own task; the kernel writes at most `count` words
    let r = unsafe {
        mach_vm_region(
            mach_task_self_,
            &mut at,
            &mut size,
            VM_REGION_BASIC_INFO_64,
            info.as_mut_ptr(),
            &mut count,
            &mut object,
        )
    };
    // the kernel answers with the region holding `addr` or the next one above it
    if r != KERN_SUCCESS || at >= addr.saturating_add(n) {
        return None;
    }
    Some((at, size, info[0] as u32, info[1] as u32))
}

/// Every page of [a, a+n) is committed read-write in a reservation of this layer.
pub fn writable(a: u64, n: u64) -> bool {
    let end = a.saturating_add(n.max(1));
    let mut p = a & !(PAGE - 1);
    while p < end {
        match query(p) {
            Some((true, 2, _, _)) => {}
            _ => return false,
        }
        p += PAGE;
    }
    true
}

/// Darwin has no hard CPU pinning: nothing is pinned, and the answer says so (false), so the boot log does not claim
/// a limit that never happened (docs/43 C4, docs/46 F18). The run continues unpinned.
pub fn limit_cpus(_n: u32) -> bool {
    false
}

/// No push write watch yet (docs/43 P2-M6): always false.
pub fn watched(_addr: u64) -> bool {
    false
}

/// The base of the reservation holding all of [lo, hi), 0 when none does.
pub fn allocation_of(lo: u64, hi: u64) -> u64 {
    let r = RESERVATIONS.lock().unwrap_or_else(|p| p.into_inner());
    match r.range(..=lo).next_back() {
        Some((&b, &s)) if hi <= b + s => b,
        _ => 0,
    }
}

/// The pages of [addr, addr+n) written since the last reset; None without a write watch, so callers compare
/// snapshots (as on Windows without MEM_WRITE_WATCH).
pub fn written_pages(_addr: u64, _n: u64, _reset: bool) -> Option<Vec<u64>> {
    None
}

// ---------------------------------------------------------------- faults

/// One synchronous fault, as a hook sees it.
pub struct Fault {
    pub sig: i32,
    /// The faulting data address (SIGSEGV / SIGBUS).
    pub addr: u64,
    /// The access was a write. Darwin's signal frame carries no fault error word; false until the push watch
    /// needs it (the lazy-heap hook uses `addr`, not this).
    pub write: bool,
    /// The access was an instruction fetch (not decoded on Darwin yet).
    pub exec: bool,
    pc: u64,
    sp: u64,
    fp: u64,
}

/// No user-mode single step outside ptrace on arm64 Darwin.
pub const CAN_SINGLE_STEP: bool = false;

impl Fault {
    pub fn rip(&self) -> u64 {
        self.pc
    }
    pub fn rsp(&self) -> u64 {
        self.sp
    }
    pub fn rbp(&self) -> u64 {
        self.fp
    }
    pub fn set_trap(&mut self, _on: bool) {}
    pub fn what(&self) -> &'static str {
        match self.sig {
            libc::SIGSEGV => "access violation",
            libc::SIGBUS => "bus error",
            libc::SIGILL => "illegal instruction",
            libc::SIGFPE => "arithmetic exception (integer division by zero)",
            libc::SIGTRAP => "breakpoint / single step",
            _ => "signal",
        }
    }
}

/// A fault hook: true when it dealt with the fault.
pub type FaultHook = unsafe fn(&mut Fault) -> bool;

const MAX_HOOKS: usize = 16;
static HOOKS: [AtomicUsize; MAX_HOOKS] = [const { AtomicUsize::new(0) }; MAX_HOOKS];
static NHOOKS: AtomicUsize = AtomicUsize::new(0);
static OLD: Mutex<Vec<(i32, libc::sigaction)>> = Mutex::new(Vec::new());
static OLD_TABLE: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];
static OLD_FLAGS: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];

/// Adds a hook; hooks run newest first (Windows' AddVectoredExceptionHandler(1, ..) order).
pub fn add_fault_hook(h: FaultHook) {
    install_handler();
    let i = NHOOKS.fetch_add(1, Ordering::AcqRel);
    if i >= MAX_HOOKS {
        crate::rt::fatal("faults: too many fault hooks");
    }
    HOOKS[i].store(h as usize, Ordering::Release);
}

/// The pc, sp and fp a signal interrupted, from its `ucontext_t` (Darwin arm64; libc declares no Darwin
/// `ucontext_t`, so the two offsets are spelled out: `uc_mcontext` at 48 in `__darwin_ucontext`, and in
/// `__darwin_mcontext64` the exception state's 16 bytes, then `__x[29]`, `__fp`, `__lr`, `__sp`, `__pc`).
#[cfg(target_arch = "aarch64")]
unsafe fn interrupted(uc: *mut libc::c_void) -> Option<(u64, u64, u64)> {
    if uc.is_null() {
        return None;
    }
    let mc = *(uc as *const u8).add(48).cast::<*const u64>();
    if mc.is_null() {
        return None;
    }
    let ss = mc.add(2); // past __es (far, esr, exception)
    let (fp, sp, pc) = (*ss.add(29), *ss.add(31), *ss.add(32));
    Some((pc, sp, fp))
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn interrupted(_uc: *mut libc::c_void) -> Option<(u64, u64, u64)> {
    None
}

unsafe extern "C" fn handler(sig: i32, si: *mut libc::siginfo_t, uc: *mut libc::c_void) {
    let errno = *libc::__error();
    let addr = if sig == libc::SIGSEGV || sig == libc::SIGBUS {
        (*si).si_addr() as u64
    } else {
        0
    };
    // The interrupted pc, sp and fp: from the signal's own context where its layout is known (arm64). The thread's
    // state read back from the kernel inside the handler is the handler's (its pc is in the `thread_get_state` trap,
    // in libsystem_kernel), which made every fault look like one "in another module": the crash reporter then left
    // it to the default action and wrote nothing (found with the iOS probe's deliberate fault, docs/waves/IOS-IPA.md)
    let (pc, sp, fp) = interrupted(uc)
        .or_else(|| state_self().map(|s| (s.pc, s.sp, s.fp)))
        .unwrap_or((0, 0, 0));
    let mut f = Fault {
        sig,
        addr,
        write: false,
        exec: false,
        pc,
        sp,
        fp,
    };
    let n = NHOOKS.load(Ordering::Acquire).min(MAX_HOOKS);
    for i in (0..n).rev() {
        let h = HOOKS[i].load(Ordering::Acquire);
        if h != 0 && core::mem::transmute::<usize, FaultHook>(h)(&mut f) {
            *libc::__error() = errno;
            return;
        }
    }
    let old = OLD_TABLE[sig as usize & 31].load(Ordering::Acquire) as usize;
    let flags = OLD_FLAGS[sig as usize & 31].load(Ordering::Acquire) as i32;
    if old > 1 {
        if flags & libc::SA_SIGINFO != 0 {
            core::mem::transmute::<
                usize,
                unsafe extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void),
            >(old)(sig, si, uc);
        } else {
            core::mem::transmute::<usize, unsafe extern "C" fn(i32)>(old)(sig);
        }
        return;
    }
    libc::signal(sig, libc::SIG_DFL);
    if sig == libc::SIGTRAP {
        libc::raise(sig);
    }
}

fn install_handler() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        alt_stack();
        for sig in [
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGILL,
            libc::SIGFPE,
            libc::SIGTRAP,
        ] {
            // SAFETY: a process-wide handler of ours; the old one is kept and chained to
            unsafe {
                let mut sa: libc::sigaction = core::mem::zeroed();
                sa.sa_sigaction = handler as *const () as usize;
                sa.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
                libc::sigemptyset(&mut sa.sa_mask);
                let mut old: libc::sigaction = core::mem::zeroed();
                libc::sigaction(sig, &sa, &mut old);
                OLD_TABLE[sig as usize & 31].store(old.sa_sigaction as u64, Ordering::Release);
                OLD_FLAGS[sig as usize & 31].store(old.sa_flags as u64, Ordering::Release);
                OLD.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((sig, old));
            }
        }
    });
}

/// A signal stack for the calling thread (a fault from a thread whose stack overflowed still gets reported).
pub fn alt_stack() {
    // SAFETY: sigaltstack on the calling thread with a leaked stack of its own
    unsafe {
        let mut cur: libc::stack_t = core::mem::zeroed();
        libc::sigaltstack(core::ptr::null(), &mut cur);
        if cur.ss_flags & libc::SS_DISABLE == 0 && !cur.ss_sp.is_null() {
            return;
        }
        let size = 256 << 10;
        let p = libc::mmap(
            core::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if p == libc::MAP_FAILED {
            return;
        }
        let ss = libc::stack_t {
            ss_sp: p,
            ss_flags: 0,
            ss_size: size,
        };
        libc::sigaltstack(&ss, core::ptr::null_mut());
    }
}

// ---------------------------------------------------------------- modules

/// The loaded image holding `a`: (its file name, its load base), None outside every image.
pub fn module_of(a: u64) -> Option<(String, u64)> {
    let mut di: libc::Dl_info = unsafe { core::mem::zeroed() };
    // SAFETY: dladdr only reads the loader's tables
    if unsafe { libc::dladdr(a as *const _, &mut di) } == 0 || di.dli_fname.is_null() {
        return None;
    }
    // SAFETY: a C string of the loader's
    let name = unsafe { std::ffi::CStr::from_ptr(di.dli_fname) }.to_string_lossy();
    let name = name.rsplit('/').next().unwrap_or(&name).to_string();
    Some((name, di.dli_fbase as u64))
}

/// The return addresses of the calling thread's stack.
pub fn host_backtrace(max: usize) -> Vec<u64> {
    let mut v = vec![core::ptr::null_mut(); max.max(1)];
    // SAFETY: libc writes at most `max` entries
    let n = unsafe { backtrace(v.as_mut_ptr(), v.len() as i32) }.max(0) as usize;
    v[..n].iter().map(|&p| p as u64).collect()
}

// ---------------------------------------------------------------- threads

/// A host thread other threads can sample: its pthread.
#[derive(Clone, Copy)]
pub struct HostThread(pub libc::pthread_t);
// SAFETY: a pthread_t is a plain id, usable from any thread
unsafe impl Send for HostThread {}

pub fn current_thread() -> HostThread {
    // SAFETY: pthread_self has no preconditions
    HostThread(unsafe { libc::pthread_self() })
}

static SAMPLE_PC: AtomicU64 = AtomicU64::new(0);
static SAMPLE_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "C" fn sample_handler(_s: i32, _si: *mut libc::siginfo_t, _uc: *mut libc::c_void) {
    if let Some(st) = state_self() {
        SAMPLE_PC.store(st.pc, Ordering::Release);
    }
}

/// The host pc a thread runs at now: the profiler's sample.
pub fn thread_pc(t: HostThread) -> Option<u64> {
    let _g = SAMPLE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: a process-wide SIGPROF handler of ours
        unsafe {
            let mut sa: libc::sigaction = core::mem::zeroed();
            sa.sa_sigaction = sample_handler as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGPROF, &sa, core::ptr::null_mut());
        }
    });
    SAMPLE_PC.store(0, Ordering::Release);
    // SAFETY: signalling a live thread of ours; the read below is bounded by the deadline
    unsafe {
        if libc::pthread_kill(t.0, libc::SIGPROF) != 0 {
            return None;
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
    while std::time::Instant::now() < deadline {
        let pc = SAMPLE_PC.load(Ordering::Acquire);
        if pc != 0 {
            return Some(pc);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    None
}

#[repr(C)]
#[derive(Default)]
struct TimeValue {
    seconds: i32,
    microseconds: i32,
}

#[repr(C)]
#[derive(Default)]
struct ThreadBasicInfo {
    user_time: TimeValue,
    system_time: TimeValue,
    cpu_usage: i32,
    policy: i32,
    run_state: i32,
    flags: i32,
    suspend_count: i32,
    sleep_time: i32,
}

const THREAD_BASIC_INFO: i32 = 3;

/// A thread's CPU time (user + system), seconds.
pub fn thread_cpu_seconds(t: HostThread) -> Option<f64> {
    // SAFETY: the Mach port of a live thread of ours; `info` is the THREAD_BASIC_INFO layout
    unsafe {
        let port = pthread_mach_thread_np(t.0);
        if port == 0 {
            return None;
        }
        let mut info = ThreadBasicInfo::default();
        let mut count = (core::mem::size_of::<ThreadBasicInfo>() / 4) as u32;
        let r = thread_info(
            port,
            THREAD_BASIC_INFO,
            &mut info as *mut _ as *mut i32,
            &mut count,
        );
        if r != KERN_SUCCESS {
            return None;
        }
        let s = info.user_time.seconds as f64
            + info.user_time.microseconds as f64 / 1e6
            + info.system_time.seconds as f64
            + info.system_time.microseconds as f64 / 1e6;
        Some(s)
    }
}

/// The monotonic clock in ns.
pub fn now_ns() -> u64 {
    let mut ts: libc::timespec = unsafe { core::mem::zeroed() };
    // SAFETY: a plain query
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// The machine's physical memory in bytes.
pub fn total_memory() -> u64 {
    let mut v = 0u64;
    let mut n = core::mem::size_of::<u64>();
    // SAFETY: sysctlbyname writes at most `n` bytes into `v`
    let r = unsafe {
        sysctlbyname(
            c"hw.memsize".as_ptr(),
            &mut v as *mut _ as *mut libc::c_void,
            &mut n,
            core::ptr::null_mut(),
            0,
        )
    };
    if r == 0 {
        v
    } else {
        0
    }
}

#[repr(C)]
#[derive(Default)]
struct MachTaskBasicInfo {
    virtual_size: u64,
    resident_size: u64,
    resident_size_max: u64,
    user_time: TimeValue,
    system_time: TimeValue,
    policy: i32,
    suspend_count: i32,
}

const MACH_TASK_BASIC_INFO: i32 = 20;

/// This process's resident bytes and (Darwin has no swap charge) 0.
pub fn process_memory() -> (u64, u64) {
    // SAFETY: `info` is the MACH_TASK_BASIC_INFO layout
    unsafe {
        let mut info = MachTaskBasicInfo::default();
        let mut count = (core::mem::size_of::<MachTaskBasicInfo>() / 4) as u32;
        let r = task_info(
            mach_task_self_,
            MACH_TASK_BASIC_INFO,
            &mut info as *mut _ as *mut i32,
            &mut count,
        );
        if r == KERN_SUCCESS {
            (info.resident_size, 0)
        } else {
            (0, 0)
        }
    }
}

/// One thread of this process for the thread account: its CPU time so far and where it ran.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadUse {
    /// The system's thread id.
    pub tid: u64,
    pub name: String,
    /// User and system time so far, nanoseconds.
    pub cpu_ns: u64,
    /// Of it, on performance cores and on efficiency cores (`None`: the kernel did not say).
    pub cores: Option<(u64, u64)>,
    /// The scheduler's priority now and its base (47 user-interactive, 37 user-initiated, 31 default, 20
    /// utility, 4 background).
    pub priority: (i32, i32),
}

#[repr(C)]
struct ThreadExtendedInfo {
    user_time: u64,
    system_time: u64,
    cpu_usage: i32,
    policy: i32,
    run_state: i32,
    flags: i32,
    sleep_time: i32,
    curpri: i32,
    priority: i32,
    maxpriority: i32,
    name: [u8; 64],
}

const THREAD_IDENTIFIER_INFO: u32 = 4;
const THREAD_EXTENDED_INFO: u32 = 5;
/// `proc_pidinfo`'s per-thread counters by core type (XNU `proc_info_private.h`; not in the SDK's headers): an
/// 8-byte head, then for each core type (performance first) instructions, cycles, user time, system time (Mach
/// time units) and energy.
const PROC_PIDTHREADCOUNTS: i32 = 34;

extern "C" {
    fn task_threads(task: mach_port_t, list: *mut *mut mach_port_t, count: *mut u32) -> kern_return_t;
    fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut libc::c_void, size: i32) -> i32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> kern_return_t;
}

/// Every thread of this process with its CPU time so far, by core type where the kernel says (`thread_account`
/// in the front end turns two of these into a line). Costs a few system calls a thread.
pub fn threads() -> Vec<ThreadUse> {
    let mut out = Vec::new();
    // SAFETY: Mach queries of our own task; every port and the list are given back
    unsafe {
        let mut tb = [0u32; 2];
        mach_timebase_info(&mut tb);
        let (num, den) = (tb[0].max(1) as u64, tb[1].max(1) as u64);
        let (mut list, mut n) = (core::ptr::null_mut::<mach_port_t>(), 0u32);
        if task_threads(mach_task_self_, &mut list, &mut n) != KERN_SUCCESS {
            return out;
        }
        let pid = libc::getpid();
        for &port in core::slice::from_raw_parts(list, n as usize) {
            let mut id = [0u64; 3];
            let mut count = 6u32;
            let mut ext: ThreadExtendedInfo = core::mem::zeroed();
            let mut ecount = (core::mem::size_of::<ThreadExtendedInfo>() / 4) as u32;
            if thread_info(port, THREAD_IDENTIFIER_INFO as _, id.as_mut_ptr() as *mut i32, &mut count) == KERN_SUCCESS
                && thread_info(port, THREAD_EXTENDED_INFO as _, &mut ext as *mut _ as *mut i32, &mut ecount)
                    == KERN_SUCCESS
            {
                let end = ext.name.iter().position(|b| *b == 0).unwrap_or(64);
                let mut buf = [0u64; 11];
                let got = proc_pidinfo(pid, PROC_PIDTHREADCOUNTS, id[0], buf.as_mut_ptr() as *mut _, 88);
                let cores = (got >= 88).then(|| ((buf[3] + buf[4]) * num / den, (buf[8] + buf[9]) * num / den));
                out.push(ThreadUse {
                    tid: id[0],
                    name: String::from_utf8_lossy(&ext.name[..end]).into_owned(),
                    cpu_ns: ext.user_time + ext.system_time,
                    cores,
                    priority: (ext.curpri, ext.priority),
                });
            }
            mach_port_deallocate(mach_task_self_, port);
        }
        mach_vm_deallocate(mach_task_self_, list as u64, n as u64 * 4);
    }
    out
}

/// One reading of where the threads whose names start with one of `prefixes` are (`hostsample`): for each its
/// name, whether it is on a core now, its pc and its return address. A thread is not stopped: the kernel gives
/// its registers as they are.
pub fn sample_threads(prefixes: &[String]) -> Vec<(String, bool, u64, u64)> {
    let mut out = Vec::new();
    // SAFETY: Mach queries of our own task; every port and the list are given back
    unsafe {
        let (mut list, mut n) = (core::ptr::null_mut::<mach_port_t>(), 0u32);
        if task_threads(mach_task_self_, &mut list, &mut n) != KERN_SUCCESS {
            return out;
        }
        for &port in core::slice::from_raw_parts(list, n as usize) {
            let mut ext: ThreadExtendedInfo = core::mem::zeroed();
            let mut ecount = (core::mem::size_of::<ThreadExtendedInfo>() / 4) as u32;
            if thread_info(port, THREAD_EXTENDED_INFO as _, &mut ext as *mut _ as *mut i32, &mut ecount)
                == KERN_SUCCESS
            {
                let end = ext.name.iter().position(|b| *b == 0).unwrap_or(64);
                let name = core::str::from_utf8(&ext.name[..end]).unwrap_or("");
                if prefixes.iter().any(|p| name.starts_with(p.as_str())) {
                    if let Some(s) = state_of(port) {
                        // TH_STATE_RUNNING = 1
                        out.push((name.to_string(), ext.run_state == 1, s.pc, s.lr));
                    }
                }
            }
            mach_port_deallocate(mach_task_self_, port);
        }
        mach_vm_deallocate(mach_task_self_, list as u64, n as u64 * 4);
    }
    out
}

/// The module an address is in and the nearest symbol at or below it (`dladdr`): ("main.dylib", "sub_1234").
/// The symbol is empty where the loader knows none.
pub fn symbol_of(a: u64) -> Option<(String, String)> {
    let mut di: libc::Dl_info = unsafe { core::mem::zeroed() };
    // SAFETY: dladdr only reads the loader's tables
    if unsafe { libc::dladdr(a as *const _, &mut di) } == 0 || di.dli_fname.is_null() {
        return None;
    }
    // SAFETY: C strings of the loader's
    unsafe {
        let name = std::ffi::CStr::from_ptr(di.dli_fname).to_string_lossy();
        let name = name.rsplit('/').next().unwrap_or(&name).to_string();
        let sym = if di.dli_sname.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(di.dli_sname).to_string_lossy().into_owned()
        };
        Some((name, sym))
    }
}

/// `task_vm_info` through its fourth revision (`<mach/task_info.h>`, packed to 4 bytes there; every field here is
/// 8 bytes wide but the two counts, which sit together, so the plain C layout is the same).
#[repr(C)]
#[derive(Default)]
struct TaskVmInfo {
    virtual_size: u64,
    region_count: i32,
    page_size: i32,
    resident_size: u64,
    resident_size_peak: u64,
    device: u64,
    device_peak: u64,
    internal: u64,
    internal_peak: u64,
    external: u64,
    external_peak: u64,
    reusable: u64,
    reusable_peak: u64,
    purgeable_volatile_pmap: u64,
    purgeable_volatile_resident: u64,
    purgeable_volatile_virtual: u64,
    compressed: u64,
    compressed_peak: u64,
    compressed_lifetime: u64,
    phys_footprint: u64,
    min_address: u64,
    max_address: u64,
    ledger_phys_footprint_peak: i64,
    ledger_purgeable_nonvolatile: i64,
    ledger_purgeable_nonvolatile_compressed: i64,
    ledger_purgeable_volatile: i64,
    ledger_purgeable_volatile_compressed: i64,
    ledger_tag_network: [i64; 4],
    ledger_tag_media: [i64; 4],
    ledger_tag_graphics_footprint: i64,
    ledger_tag_graphics_footprint_compressed: i64,
    ledger_tag_graphics_nofootprint: i64,
    ledger_tag_graphics_nofootprint_compressed: i64,
    ledger_tag_neural: [i64; 4],
    limit_bytes_remaining: u64,
}

const TASK_VM_INFO: i32 = 22;

/// What the system charges this process for, in bytes: the figure iOS ends an app at and the parts the kernel
/// gives of it.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Footprint {
    /// `phys_footprint`: every anonymous page touched (in memory or compressed), memory the GPU holds for the
    /// process, page tables. Pages of a file mapped shared are not in it.
    pub footprint: u64,
    /// Its highest value so far.
    pub peak: u64,
    /// Anonymous pages in memory.
    pub internal: u64,
    /// Anonymous pages in the compressor, at their uncompressed size.
    pub compressed: u64,
    /// Pages of mapped files in memory (not in the footprint).
    pub external: u64,
    /// Memory tagged as graphics that is in the footprint (textures and buffers the GPU's driver made for us).
    pub graphics: u64,
    /// Purgeable memory that is not volatile (in the footprint): where Metal's own allocations are counted.
    pub purgeable: u64,
    /// Pages freed with `MADV_FREE_REUSABLE` and not taken back by the kernel yet (not in the footprint).
    pub reusable: u64,
}

/// This process's footprint and its parts (`task_info(TASK_VM_INFO)`); `None` when the kernel refuses.
pub fn footprint() -> Option<Footprint> {
    // SAFETY: `info` is task_vm_info's layout through revision 4 and `count` says how much of it there is; an
    // older kernel fills less and leaves the rest zero
    unsafe {
        let mut info = TaskVmInfo::default();
        let mut count = (core::mem::size_of::<TaskVmInfo>() / 4) as u32;
        let r = task_info(
            mach_task_self_,
            TASK_VM_INFO,
            &mut info as *mut _ as *mut i32,
            &mut count,
        );
        (r == KERN_SUCCESS).then(|| Footprint {
            footprint: info.phys_footprint,
            peak: info.ledger_phys_footprint_peak.max(0) as u64,
            internal: info.internal,
            compressed: info.compressed,
            external: info.external,
            graphics: (info.ledger_tag_graphics_footprint + info.ledger_tag_graphics_footprint_compressed).max(0)
                as u64,
            purgeable: (info.ledger_purgeable_nonvolatile + info.ledger_purgeable_nonvolatile_compressed).max(0)
                as u64,
            reusable: info.reusable,
        })
    }
}

/// The process memory cap: a watchdog thread on the resident size (Darwin has no cgroup/job-object equivalent).
pub fn memory_cap(cap: u64) -> Result<String, String> {
    std::thread::Builder::new()
        .name("memory cap".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let (rss, swap) = process_memory();
            if rss + swap > cap {
                crate::rt::log(&format!(
                    "[RED] process memory cap: {} MB in use passes the cap of {} MB: the game stops here instead of the machine (NXRS_MEMORY_CAP_GB sets the cap, 0 = off)",
                    (rss + swap) >> 20,
                    cap >> 20
                ));
                crate::process::exit(70);
            }
        })
        .map(|_| "watchdog on the resident size".to_string())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_commit_query_release() {
        let a = reserve_anywhere(16 * PAGE, false).unwrap();
        assert_eq!(a % PAGE, 0);
        assert!(commit(a + 2 * PAGE, 3 * PAGE));
        assert_eq!(committed_runs(a, 16 * PAGE), vec![(a + 2 * PAGE, 3 * PAGE)]);
        assert_eq!(committed_in(a, 16 * PAGE), 3 * PAGE);
        assert_eq!(query(a + 3 * PAGE), Some((true, 2, a, 16 * PAGE)));
        assert_eq!(query(a), Some((false, 0, a, 16 * PAGE)));
        assert!(readable(a + 2 * PAGE, 3 * PAGE));
        assert!(!readable(a, PAGE));
        assert!(protect(a + 2 * PAGE, PAGE, 0));
        assert!(!readable(a + 2 * PAGE, 8));
        assert_eq!(allocation_of(a + PAGE, a + 4 * PAGE), a);
        assert!(decommit(a + 2 * PAGE, 3 * PAGE));
        assert!(!readable(a + 2 * PAGE, 8));
        release(a);
        assert_eq!(query(a), None);
    }

    #[test]
    fn file_unmap_preserves_adjacent_guest_pages_and_clears_shared_edges() {
        let a = reserve_anywhere(12 * PAGE, false).unwrap();
        assert!(commit(a, 12 * PAGE));
        // SAFETY: all three host pages are committed read-write.
        unsafe { core::ptr::write_bytes(a as *mut u8, 42, (12 * PAGE) as usize) };
        assert!(decommit_file(a + PAGE, 10 * PAGE));
        assert!(!query(a + PAGE).unwrap().0);
        assert!(!readable(a + 4 * PAGE, PAGE));
        assert!(commit(a + PAGE, 10 * PAGE));
        // SAFETY: the untouched pages and the recommitted edges are readable.
        unsafe {
            for i in [0, 11] {
                assert_eq!(*((a + i * PAGE) as *const u8), 42);
            }
            for i in [1, 3, 8, 10] {
                assert_eq!(*((a + i * PAGE) as *const u8), 0);
            }
        }
        release(a);
    }

    #[test]
    fn fixed_reservation_refuses_a_collision() {
        let a = reserve_anywhere(4 * PAGE, false).unwrap();
        assert!(!reserve(a, PAGE, false));
        release(a);
    }
}
