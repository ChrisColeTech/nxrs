//! The macOS platform layer (arm64 and x86_64): what `mem.rs`, `fault.rs`, `fiber.rs`, `profile.rs` and
//! `process.rs` do with Mach on Darwin.
//!
//! - **Memory.** A reservation is `mach_vm_map` at a fixed address with no access and read-write maximum
//!   protection; commit is `mach_vm_protect` read-write (after `MADV_FREE_REUSE`), decommit is
//!   `MADV_FREE_REUSABLE` + no access. Darwin has no `MAP_FIXED_NOREPLACE`, so a fixed `mach_vm_map` is the
//!   collision-safe form: it fails instead of replacing an existing mapping.
//! - **Write watch.** There is no `userfaultfd` and no dirty bit that can be reset, so the watch is page protection
//!   and the fault handler (docs/43 P2-M6; the rules are at `written_pages`). Off (`NXRS_WRITE_WATCH`), it answers
//!   `None` and callers use their snapshot path, as for memory without a watch on Windows.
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
/// The state's bits of a page's byte; the two above them are the write watch's (`W_ARMED`, `W_WRITTEN`). `ps_set`
/// writes whole bytes, so every change of a page's state also takes its watch away.
const PS_MASK: u8 = 0x0f;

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
    // every change of a page's state is, for the write watch, a change of the page: it loses its armed mark and
    // reads as written until its next reset (the callers hold the watch's lock: `watch_changing`)
    // SAFETY: inside the map
    unsafe { core::ptr::write_bytes(pstate().add(a as usize), v | W_WRITTEN, (b - a) as usize) };
}

#[inline]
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
    // SAFETY: inside the map; the write watch's two bits of the byte are not part of the state
    unsafe { *pstate().add((addr / PAGE) as usize) & PS_MASK }
}

/// Guest-only check for stack and TLS accesses in the reserved backing. Unlike
/// `readable`, no foreign mappings are possible here, so the runtime's 4K
/// page state suffices without a Mach read for every interpreted stack word.
#[inline]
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
        let _w = watch_changing(addr, n);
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
    let ok = {
        // the watch's lock ends before the guest file's own work below, which may touch the pages
        let _w = watch_changing(addr, n);
        let ok = set_prot(addr, n, VM_PROT_READ | VM_PROT_WRITE);
        if ok {
            ps_set(addr, n, PS_RW);
        }
        ok
    };
    if ok && in_place {
        crate::guestfile::committed(addr, n);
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
    let ok = {
        // the watch leaves the pages before their bytes are given up
        let _w = watch_changing(addr, n);
        if !guest {
            // SAFETY: inside a reservation of ours; FREE_REUSABLE is Darwin's release for anonymous pages
            unsafe {
                libc::madvise(addr as *mut _, n as usize, libc::MADV_FREE_REUSABLE);
            }
        }
        let ok = set_prot(addr, n, VM_PROT_NONE);
        if ok {
            ps_set(addr, n, PS_RESERVED);
        }
        ok
    };
    if ok && guest {
        // in files: what the game gives back leaves the files too (anonymous: it stays, as it always has)
        crate::guestfile::decommitted(addr, n);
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
    // the watch leaves these pages before their protection changes; its lock ends before the file is punched
    let watch = watch_changing(addr, n);
    if !edge(addr, first)
        || !edge(last, end)
        || (last > first && !set_prot(first, last - first, VM_PROT_NONE))
    {
        return false;
    }
    ps_set(addr, n, PS_RESERVED);
    drop(watch);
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
    let _w = watch_changing(addr, n);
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
        if unsafe { *p.add(i as usize) } & PS_MASK >= PS_NONE {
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

// ---------------------------------------------------------------- write watch
//
// Mach keeps no dirty bit that can be reset, so the watch is page protection (docs/43 P2-M6, docs/waves/IOS-IPA.md
// §8l). A host page (16 KiB) whose four guest pages are all committed read-write is *armed* by the first
// `written_pages(.., reset)` that covers part of it: its protection drops to read. The first store into it faults;
// `watch_fault` marks its four guest pages written and opens it again. A reset clears the marks of the guest pages it
// was asked about and protects their host pages again. The rules that keep a store from being missed:
//
// - a read-write guest page that is not armed reads as written (never asked about), and so does every page of a
//   host page whose four guest pages are not in one state (its real protection is whatever the last change of a
//   neighbour left, `set_prot` widens to the host page: it may take stores without a fault);
// - a host page whose four guest pages are alike and not read-write (not committed, no access, read-only) cannot
//   be stored into as it stands: its pages are answered only when marked, and
// - every change of a page's state marks it (`ps_set`), and every change of protection or commitment (`commit`,
//   `decommit`, `protect`, `release`) first takes the watch off the host pages it touches and marks all their
//   guest pages (`watch_changing`), so they read as written until a reset;
// - the marks are per guest page: a reset by one pool leaves the marks of a neighbour's guest pages in the same host
//   page standing;
// - the kernel does not fault for a system call's own store into a protected page, it fails the call (EFAULT): host
//   code opens the range first (`watch_open`, through `mem::open_for_write`; `os::mem::prepare` calls it).
//
// The marks are the two top bits of the page state bytes (`PSTATE`); one spin lock orders the fault handler, the
// resets and the protection changes (the handler cannot take a mutex). Its holders touch no guest memory.

const W_ARMED: u8 = 0x40;
const W_WRITTEN: u8 = 0x80;
const HOST_PAGE: u64 = 0x4000;

/// 0 not decided, 1 off, 2 on, 3 on with the byte compare beside it (one reset in eight), 4 the same at every reset.
static W_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Whether any page was ever armed: until then the protection changes skip the lock.
static W_ANY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static W_LOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Counters since the start: faults taken, resets, guest pages answered as written, of them not armed, host pages
/// taken off the watch by a protection or commitment change, pages opened for a host write, protection calls.
pub static W_FAULTS: AtomicU64 = AtomicU64::new(0);
pub static W_TAKES: AtomicU64 = AtomicU64::new(0);
pub static W_PAGES: AtomicU64 = AtomicU64::new(0);
pub static W_UNARMED: AtomicU64 = AtomicU64::new(0);
pub static W_DISARMED: AtomicU64 = AtomicU64::new(0);
pub static W_OPENED: AtomicU64 = AtomicU64::new(0);
pub static W_PROTECTS: AtomicU64 = AtomicU64::new(0);
/// The comparison mode's: guest pages compared, and pages whose bytes changed with no mark (a missed write).
pub static W_CHECKED: AtomicU64 = AtomicU64::new(0);
pub static W_MISSED: AtomicU64 = AtomicU64::new(0);

/// Host pages that turned hot (written at `W_HOT_AFTER` resets in a row: left open for `HOT_FOR` resets).
pub static W_HOT: AtomicU64 = AtomicU64::new(0);
/// Resets in a row at which a host page was found written before it is hot (1..=3; 0: never, every written page
/// is protected again at once). `NXRS_WRITE_WATCH_HOT`.
static W_HOT_AFTER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(3);
/// `check` compares the pages a reset did not answer at one reset in this many, chosen at random (8;
/// `NXRS_WRITE_WATCH_CHECK_EVERY`).
static W_CHECK_EVERY: AtomicU64 = AtomicU64::new(8);
/// Resets a hot page stays open for (at most 63: six bits of its byte).
const HOT_FOR: u8 = 60;
/// One byte a host page below `PS_LIMIT`: its streak of written resets (bits 0-1) and the resets it stays hot
/// for (bits 2-7). Only pages a reset met cost memory.
static WHOT: AtomicU64 = AtomicU64::new(0);

fn whot(h: u64) -> &'static std::sync::atomic::AtomicU8 {
    let mut m = WHOT.load(Ordering::Acquire) as *mut u8;
    if m.is_null() {
        let n = (PS_LIMIT / HOST_PAGE) as usize;
        // SAFETY: an anonymous mapping of our own; only the pages written cost memory
        let new = unsafe {
            libc::mmap(
                core::ptr::null_mut(),
                n,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if new == libc::MAP_FAILED {
            crate::rt::fatal("memory: the write watch's hot-page map could not be reserved");
        }
        m = match WHOT.compare_exchange(0, new as u64, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => new as *mut u8,
            Err(other) => {
                // SAFETY: our own mapping, never published
                unsafe { libc::munmap(new, n) };
                other as *mut u8
            }
        };
    }
    // SAFETY: inside the map; AtomicU8 has the layout of u8
    unsafe { &*(m.add((h / HOST_PAGE) as usize) as *const std::sync::atomic::AtomicU8) }
}

/// Sets the streak of written resets after which a page is hot (0: never): tests.
pub fn watch_set_hot(after: u8) {
    W_HOT_AFTER.store(after.min(3), Ordering::Relaxed);
}

/// Whether the watch is the default. `NXRS_WRITE_WATCH=0` / `1` / `check` decides for one run; `check` runs the
/// byte compare beside the watch and reports every page that changed without a mark.
///
/// On iOS: the comparison mode ran NSMBU's course route on an iPad (A14) with no missed write, and the pool sync
/// of the course fell from 2.4 to 1.3 ms a frame docked (1.9 to 1.2 handheld). Off on macOS: its comparison runs
/// had no missed write either, but none of them kept the `nsmbu` scenario's timed route through the course (the
/// compare slows the game), and the macOS titles link their own engine (docs/waves/IOS-IPA.md §8l).
const WATCH_DEFAULT: bool = cfg!(target_os = "ios");

fn watch_mode() -> u8 {
    let m = W_MODE.load(Ordering::Relaxed);
    if m != 0 {
        return m;
    }
    let m = match std::env::var("NXRS_WRITE_WATCH").as_deref() {
        Ok("0") => 1,
        Ok("1") => 2,
        Ok("check") => 3,
        Ok("checkall") => 4,
        _ if WATCH_DEFAULT => 2,
        _ => 1,
    };
    if let Some(n) = std::env::var("NXRS_WRITE_WATCH_HOT").ok().and_then(|v| v.parse::<u8>().ok()) {
        watch_set_hot(n);
    }
    if let Some(n) = std::env::var("NXRS_WRITE_WATCH_CHECK_EVERY").ok().and_then(|v| v.parse::<u64>().ok()) {
        W_CHECK_EVERY.store(n.max(1), Ordering::Relaxed);
    }
    let _ = W_MODE.compare_exchange(0, m, Ordering::Relaxed, Ordering::Relaxed);
    W_MODE.load(Ordering::Relaxed)
}

/// Sets the watch's mode for this process (1 off, 2 on, 3 on with the byte compare): tests, and a front end that
/// reads its own switch.
pub fn watch_set(mode: u8) {
    W_MODE.store(mode.clamp(1, 4), Ordering::Relaxed);
}

/// Whether the write watch is on and, with it, whether the byte compare runs beside it.
pub fn watch_state() -> (bool, bool) {
    let m = watch_mode();
    (m >= 2, m >= 3)
}

struct WLock;

fn wlock() -> WLock {
    let mut spins = 0u32;
    while W_LOCK.swap(true, Ordering::Acquire) {
        spins += 1;
        if spins < 200 {
            core::hint::spin_loop();
        } else {
            // SAFETY: sched_yield is async-signal-safe
            unsafe { libc::sched_yield() };
        }
    }
    WLock
}

impl Drop for WLock {
    fn drop(&mut self) {
        W_LOCK.store(false, Ordering::Release);
    }
}

/// The state byte of the guest page at `addr` (below `PS_LIMIT`), as an atomic.
fn wbyte(p: *mut u8, addr: u64) -> &'static std::sync::atomic::AtomicU8 {
    // SAFETY: inside the map; AtomicU8 has the layout of u8
    unsafe { &*(p.add((addr / PAGE) as usize) as *const std::sync::atomic::AtomicU8) }
}

/// Before the protection or commitment of [addr, addr+n) (a host address) changes: the host pages it touches leave
/// the watch (they read as written until a reset arms them again). The lock is held until the caller has made its
/// change, so the fault handler cannot open a page between the two.
fn watch_changing(addr: u64, n: u64) -> Option<WLock> {
    if watch_mode() < 2 || addr >= PS_LIMIT || n == 0 {
        return None;
    }
    let g = wlock();
    let p = pstate();
    let (a, e) = (
        addr & !(HOST_PAGE - 1),
        ((addr + n + HOST_PAGE - 1) & !(HOST_PAGE - 1)).min(PS_LIMIT),
    );
    let mut h = a;
    while h < e {
        if wbyte(p, h).load(Ordering::Relaxed) & W_ARMED != 0 {
            W_DISARMED.fetch_add(1, Ordering::Relaxed);
        }
        for k in 0..HOST_PAGE / PAGE {
            // not armed, and written: the change reaches the whole host page (`set_prot` widens to it)
            let b = wbyte(p, h + k * PAGE);
            b.store(b.load(Ordering::Relaxed) & PS_MASK | W_WRITTEN, Ordering::Relaxed);
        }
        h += HOST_PAGE;
    }
    Some(g)
}

/// Raw protection of whole host pages, for the watch (the page states are not touched).
fn watch_protect(a: u64, n: u64, write: bool) {
    W_PROTECTS.fetch_add(1, Ordering::Relaxed);
    let prot = if write {
        VM_PROT_READ | VM_PROT_WRITE
    } else {
        VM_PROT_READ
    };
    // SAFETY: host pages of a reservation of ours, committed read-write by their page states
    unsafe { mach_vm_protect(mach_task_self_, a, n, 0, prot) };
}

/// The host page at `h` is armed: each of its four guest pages carries the mark.
fn armed(p: *mut u8, h: u64) -> bool {
    (0..HOST_PAGE / PAGE).all(|k| wbyte(p, h + k * PAGE).load(Ordering::Relaxed) & W_ARMED != 0)
}

/// A fault on an armed page is a store into it: its guest pages are marked written and it is opened. Faults on
/// every other page are passed on. One case is neither: a store that faulted on a page whose watch another thread
/// took away before this handler ran; where the kernel says the page can be written now, the store is tried again.
unsafe fn watch_fault(f: &mut Fault) -> bool {
    if !(f.sig == libc::SIGBUS || f.sig == libc::SIGSEGV)
        || f.addr >= PS_LIMIT
        || !W_ANY.load(Ordering::Acquire)
    {
        return false;
    }
    let p = PSTATE.load(Ordering::Acquire) as *mut u8;
    if p.is_null() {
        return false;
    }
    let h = f.addr & !(HOST_PAGE - 1);
    {
        let _g = wlock();
        if armed(p, h) {
            watch_protect(h, HOST_PAGE, true);
            for k in 0..HOST_PAGE / PAGE {
                wbyte(p, h + k * PAGE).fetch_or(W_WRITTEN, Ordering::Relaxed);
            }
            W_FAULTS.fetch_add(1, Ordering::Relaxed);
            return true;
        }
    }
    if wbyte(p, f.addr).load(Ordering::Relaxed) & PS_MASK == PS_RW && (f.write || !f.kind_known) {
        if let Some((_, _, prot, _)) = kernel_region(f.addr, 1) {
            return prot & VM_PROT_WRITE != 0;
        }
    }
    false
}

/// Whether `addr` (a host address) lies in memory the write watch answers for.
pub fn watched(addr: u64) -> bool {
    watch_mode() >= 2 && addr < PS_LIMIT && allocation_of(addr, addr + 1) != 0
}

/// Before host code hands [addr, addr+n) (a host address) to a system call that stores into it: the armed pages of
/// the range are marked written and opened. A system call's store into a protected page does not fault, it fails
/// (EFAULT). A reset that runs between this call and the system call protects the pages again: a caller that cannot
/// rule that out retries the call after another `watch_open` when it fails with EFAULT.
pub fn watch_open(addr: u64, n: u64) {
    if !W_ANY.load(Ordering::Acquire) || addr >= PS_LIMIT || n == 0 {
        return;
    }
    let p = pstate();
    let (a, e) = (
        addr & !(HOST_PAGE - 1),
        ((addr + n + HOST_PAGE - 1) & !(HOST_PAGE - 1)).min(PS_LIMIT),
    );
    // without the lock first: most ranges hold no armed page
    let mut any = false;
    let mut h = a;
    while h < e {
        if wbyte(p, h).load(Ordering::Relaxed) & W_ARMED != 0 {
            any = true;
            break;
        }
        h += HOST_PAGE;
    }
    if !any {
        return;
    }
    let _g = wlock();
    let mut h = a;
    while h < e {
        if armed(p, h) {
            watch_protect(h, HOST_PAGE, true);
            for k in 0..HOST_PAGE / PAGE {
                wbyte(p, h + k * PAGE).fetch_or(W_WRITTEN, Ordering::Relaxed);
            }
            W_OPENED.fetch_add(1, Ordering::Relaxed);
        }
        h += HOST_PAGE;
    }
}

/// The comparison mode's copies of the guest pages asked about, by address.
static W_SHADOW: Mutex<Option<std::collections::HashMap<u64, Box<[u8]>>>> = Mutex::new(None);

/// The bytes of the guest page at `g` into `cur`, without a fault (the caller holds the watch's lock, which the
/// fault handler takes): read directly where the host page's four guest pages are alike and readable, through the
/// kernel elsewhere. False where the page cannot be read.
fn watch_read(p: *mut u8, g: u64, cur: &mut [u8]) -> bool {
    let st = wbyte(p, g).load(Ordering::Relaxed) & PS_MASK;
    if st < PS_NONE + 1 {
        return false;
    }
    let h = g & !(HOST_PAGE - 1);
    if (0..HOST_PAGE / PAGE).all(|k| wbyte(p, h + k * PAGE).load(Ordering::Relaxed) & PS_MASK == st) {
        // SAFETY: a committed, readable page (its host page's protection is its own state's)
        unsafe { core::ptr::copy_nonoverlapping(g as *const u8, cur.as_mut_ptr(), PAGE as usize) };
        return true;
    }
    read_nofault(g, cur)
}

/// The byte compare beside the watch (`NXRS_WRITE_WATCH=check` / `checkall`), after a reset of [lo, hi) answered
/// `written`, under the watch's lock (a store into a protected page waits in the fault handler meanwhile). The copy
/// of every answered page is made again. With `full`, every page that was not answered is compared with its copy:
/// bytes that differ there are a store the watch did not see, a missed write. `check` compares the unanswered pages
/// at one reset in eight, chosen at random (the pools are asked several times a frame, 900 MB of ranges in NSMBU): a
/// page that was missed and not answered since stays different from its copy, so it is found at a later reset;
/// `checkall` compares at every reset.
fn watch_check(p: *mut u8, lo: u64, hi: u64, written: &[u64], full: bool) {
    let mut sh = W_SHADOW.lock().unwrap_or_else(|e| e.into_inner());
    let sh = sh.get_or_insert_with(std::collections::HashMap::new);
    let mut cur = vec![0u8; PAGE as usize];
    let mut wi = 0usize;
    let mut g = lo;
    while g < hi {
        while wi < written.len() && written[wi] < g {
            wi += 1;
        }
        let answered = wi < written.len() && written[wi] == g;
        if !answered && !full {
            g += PAGE;
            continue;
        }
        if !watch_read(p, g, &mut cur) {
            sh.remove(&g);
            g += PAGE;
            continue;
        }
        if !answered {
            W_CHECKED.fetch_add(1, Ordering::Relaxed);
        }
        match sh.get_mut(&g) {
            Some(old) => {
                if old[..] != cur[..] {
                    let now = wbyte(p, g).load(Ordering::Relaxed);
                    if !answered && now & W_WRITTEN == 0 {
                        let n = W_MISSED.fetch_add(1, Ordering::Relaxed);
                        if n < 40 {
                            let at = old.iter().zip(cur.iter()).position(|(x, y)| x != y).unwrap_or(0);
                            eprintln!(
                                "[RED] [mem] write watch: page {:#x} (guest {:#x}) changed at +{at:#x} ({:#04x} -> \
                                 {:#04x}) with no fault taken: a missed write (NXRS_WRITE_WATCH=check)",
                                g,
                                crate::a32::guest_of(g),
                                old[at],
                                cur[at]
                            );
                        }
                    }
                    old.copy_from_slice(&cur);
                }
            }
            None => {
                sh.insert(g, cur.clone().into_boxed_slice());
            }
        }
        g += PAGE;
    }
}

/// The base of the reservation holding all of [lo, hi), 0 when none does.
pub fn allocation_of(lo: u64, hi: u64) -> u64 {
    let r = RESERVATIONS.lock().unwrap_or_else(|p| p.into_inner());
    match r.range(..=lo).next_back() {
        Some((&b, &s)) if hi <= b + s => b,
        _ => 0,
    }
}

/// The guest pages (4 KiB) of [addr, addr+n) (a host address) written since their last reset, ascending; None where
/// the watch is off or the range leaves the page state map, so callers compare snapshots (as on Windows without
/// MEM_WRITE_WATCH). A page that is not armed is answered as written. `reset` clears the marks of the pages asked
/// about, protects their host pages again and arms the host pages that can be armed (all four guest pages committed
/// read-write); the caller reads the pages it was given after this returns, so a store that lands while the reset
/// runs is in what it reads.
pub fn written_pages(addr: u64, n: u64, reset: bool) -> Option<Vec<u64>> {
    let mode = watch_mode();
    if mode < 2 || n == 0 || addr.saturating_add(n) > PS_LIMIT {
        return None;
    }
    let p = pstate();
    let (lo, hi) = (addr & !(PAGE - 1), (addr + n + PAGE - 1) & !(PAGE - 1));
    if reset && !W_ANY.load(Ordering::Acquire) {
        add_fault_hook(watch_fault);
        W_ANY.store(true, Ordering::Release);
    }
    let mut out = Vec::new();
    let hot_after = W_HOT_AFTER.load(Ordering::Relaxed);
    let g = wlock();
    // host pages to protect, as one run at a time
    let (mut run_a, mut run_e) = (0u64, 0u64);
    let mut unarmed = 0u64;
    let mut h = lo & !(HOST_PAGE - 1);
    while h < hi {
        let (g0, g1) = (h.max(lo), (h + HOST_PAGE).min(hi));
        let mut close = false;
        if armed(p, h) {
            let mut q = g0;
            while q < g1 {
                let b = wbyte(p, q);
                if b.load(Ordering::Relaxed) & W_WRITTEN != 0 {
                    out.push(q);
                    if reset {
                        b.fetch_and(!W_WRITTEN, Ordering::Relaxed);
                        close = true;
                    }
                }
                q += PAGE;
            }
            if reset && hot_after != 0 {
                let hb = whot(h);
                let v = hb.load(Ordering::Relaxed);
                if close {
                    // written again: after `hot_after` resets in a row the page is hot, and stays open and off
                    // the watch for `HOT_FOR` resets (answered as written at each: its fault and the two
                    // protection calls a reset cost more than reading it)
                    let streak = (v & 3) + 1;
                    if streak >= hot_after {
                        for k in 0..HOST_PAGE / PAGE {
                            wbyte(p, h + k * PAGE).store(PS_RW, Ordering::Relaxed);
                        }
                        watch_protect(h, HOST_PAGE, true);
                        hb.store(HOT_FOR << 2 | (hot_after - 1).min(3), Ordering::Relaxed);
                        W_HOT.fetch_add(1, Ordering::Relaxed);
                        close = false;
                    } else {
                        hb.store(streak, Ordering::Relaxed);
                    }
                } else if g0 == h && g1 == h + HOST_PAGE && v != 0 {
                    hb.store(0, Ordering::Relaxed);
                }
            }
        } else {
            let s0 = wbyte(p, h).load(Ordering::Relaxed) & PS_MASK;
            let uniform = (1..HOST_PAGE / PAGE)
                .all(|k| wbyte(p, h + k * PAGE).load(Ordering::Relaxed) & PS_MASK == s0);
            if uniform && s0 != PS_RW {
                // not committed, no access or read-only, all four alike: the host page's own protection is that
                // (the last change of any of them set it), so nothing can store into it as it stands, and every
                // change of state marks the page (`ps_set`): only marked pages are answered
                let mut q = g0;
                while q < g1 {
                    let b = wbyte(p, q);
                    if b.load(Ordering::Relaxed) & W_WRITTEN != 0 {
                        out.push(q);
                        if reset {
                            b.fetch_and(!W_WRITTEN, Ordering::Relaxed);
                        }
                    }
                    q += PAGE;
                }
            } else {
                // read-write and not armed, or a host page of mixed states (its protection is whatever the last
                // change of a neighbour left: it may take stores no fault reports): written, every time
                let mut q = g0;
                while q < g1 {
                    out.push(q);
                    q += PAGE;
                }
                unarmed += (g1 - g0) / PAGE;
                // a hot page stays as it is until its count of resets runs out
                let mut hot = false;
                if reset && uniform && hot_after != 0 {
                    let hb = whot(h);
                    let v = hb.load(Ordering::Relaxed);
                    if v >> 2 != 0 {
                        hb.store(((v >> 2) - 1) << 2 | v & 3, Ordering::Relaxed);
                        hot = true;
                    }
                }
                if reset && uniform && !hot {
                    // armed now: the pages asked about start clean (they were answered), the others of the host
                    // page keep reading as written until their own reset
                    for k in 0..HOST_PAGE / PAGE {
                        let q = h + k * PAGE;
                        let v = if q >= lo && q < hi {
                            PS_RW | W_ARMED
                        } else {
                            PS_RW | W_ARMED | W_WRITTEN
                        };
                        wbyte(p, q).store(v, Ordering::Relaxed);
                    }
                    close = true;
                }
            }
        }
        if close {
            if run_e == h {
                run_e = h + HOST_PAGE;
            } else {
                if run_e > run_a {
                    watch_protect(run_a, run_e - run_a, false);
                }
                (run_a, run_e) = (h, h + HOST_PAGE);
            }
        }
        h += HOST_PAGE;
    }
    if run_e > run_a {
        watch_protect(run_a, run_e - run_a, false);
    }
    if reset {
        W_TAKES.fetch_add(1, Ordering::Relaxed);
        W_PAGES.fetch_add(out.len() as u64, Ordering::Relaxed);
        W_UNARMED.fetch_add(unarmed, Ordering::Relaxed);
        if mode >= 3 {
            // under the lock: a store after the reset waits in the fault handler until the compare is done
            static PICK: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
            let mut x = PICK.load(Ordering::Relaxed);
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            PICK.store(x, Ordering::Relaxed);
            let every = W_CHECK_EVERY.load(Ordering::Relaxed).max(1);
            watch_check(p, lo, hi, &out, mode == 4 || x % every == 0);
        }
    }
    drop(g);
    Some(out)
}

// ---------------------------------------------------------------- faults

/// One synchronous fault, as a hook sees it.
pub struct Fault {
    pub sig: i32,
    /// The faulting data address (SIGSEGV / SIGBUS).
    pub addr: u64,
    /// The access was a write: on arm64 the exception syndrome's WnR bit of a data abort, read from the signal
    /// context (`fault_kind`). False where the kind is not known (`kind_known`: x86_64).
    pub write: bool,
    /// The access was an instruction fetch (arm64: an instruction abort).
    pub exec: bool,
    /// `write` and `exec` were read from the fault's syndrome; false where they are only defaults.
    pub kind_known: bool,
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

/// Whether a memory fault was a write or an instruction fetch, from the exception syndrome in the signal's
/// context (`__darwin_arm_exception_state64`: `__far`, then `__esr`): (write, execute). None where the syndrome is
/// not a data or instruction abort.
#[cfg(target_arch = "aarch64")]
unsafe fn fault_kind(uc: *mut libc::c_void) -> Option<(bool, bool)> {
    if uc.is_null() {
        return None;
    }
    let mc = *(uc as *const u8).add(48).cast::<*const u64>();
    if mc.is_null() {
        return None;
    }
    esr_kind(*(mc.add(1) as *const u32))
}

/// (write, execute) of an arm64 exception syndrome: class 0x24 / 0x25 is a data abort, whose bit 6 (WnR) says
/// write; class 0x20 / 0x21 an instruction abort.
#[cfg(any(target_arch = "aarch64", test))]
fn esr_kind(esr: u32) -> Option<(bool, bool)> {
    match esr >> 26 {
        0x24 | 0x25 => Some((esr & 0x40 != 0, false)),
        0x20 | 0x21 => Some((false, true)),
        _ => None,
    }
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn fault_kind(_uc: *mut libc::c_void) -> Option<(bool, bool)> {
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
    let kind = if sig == libc::SIGSEGV || sig == libc::SIGBUS {
        fault_kind(uc)
    } else {
        None
    };
    let mut f = Fault {
        sig,
        addr,
        write: kind.is_some_and(|k| k.0),
        exec: kind.is_some_and(|k| k.1),
        kind_known: kind.is_some(),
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

    // ---- the write watch. Its mode and counters are the process's: these tests run one at a time.
    static WATCH_TESTS: Mutex<()> = Mutex::new(());

    fn watch_test(mode: u8) -> std::sync::MutexGuard<'static, ()> {
        let g = WATCH_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        watch_set(mode);
        // the plain rules first: no page turns hot unless a test asks for it
        watch_set_hot(0);
        g
    }

    /// A page stored into at three resets in a row turns hot: it is left open (no fault, no protection call) and
    /// answered as written at each reset, for sixty resets; then it is watched again: a page that went quiet is no
    /// longer answered and starts over.
    #[test]
    fn a_page_written_reset_after_reset_turns_hot_and_cools_again() {
        let _t = watch_test(4);
        watch_set_hot(3);
        let n = 8 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        let (misses, hot) = (W_MISSED.load(Ordering::Relaxed), W_HOT.load(Ordering::Relaxed));
        let first = host_mates(a, &[0]);
        for _ in 0..3 {
            poke(a + 9, 1);
            assert_eq!(written_pages(a, n, true).unwrap(), first);
        }
        assert_eq!(W_HOT.load(Ordering::Relaxed), hot + 1, "the third written reset in a row");
        // hot: answered whether stored into or not, and a store takes no fault
        let faults = W_FAULTS.load(Ordering::Relaxed);
        for k in 0..HOT_FOR as u64 {
            if k % 2 == 0 {
                poke(a + 9, k as u8);
            }
            assert_eq!(written_pages(a, n, true).unwrap(), first, "reset {k} while hot");
        }
        assert_eq!(W_FAULTS.load(Ordering::Relaxed), faults);
        // its count has run out: the next reset answers it once more and watches it again
        assert_eq!(written_pages(a, n, true).unwrap(), first);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new(), "quiet: watched, not answered");
        // it went quiet, so it starts over: written at three resets in a row again, hot again
        poke(a + 9, 7);
        assert_eq!(written_pages(a, n, true).unwrap(), first);
        poke(a + 9, 8);
        assert_eq!(written_pages(a, n, true).unwrap(), first);
        poke(a + 9, 9);
        assert_eq!(written_pages(a, n, true).unwrap(), first);
        assert_eq!(W_HOT.load(Ordering::Relaxed), hot + 2);
        // the other host page was never hot, and the byte compare found nothing missed on either
        poke(a + 5 * PAGE, 1);
        let got = written_pages(a, n, true).unwrap();
        assert_eq!(got, (0..8).map(|p| a + p * PAGE).collect::<Vec<_>>());
        assert_eq!(W_MISSED.load(Ordering::Relaxed), misses);
        release(a);
        watch_set_hot(0);
        watch_set(2);
    }

    fn poke(a: u64, v: u8) {
        // SAFETY: a committed page of the test's own reservation
        unsafe { (a as *mut u8).write_volatile(v) }
    }

    /// The guest pages of the host pages holding `pages` (a store opens its whole 16 KiB host page).
    fn host_mates(a: u64, pages: &[u64]) -> Vec<u64> {
        let mut v: Vec<u64> = pages
            .iter()
            .flat_map(|p| {
                let h = (a + p * PAGE) & !(HOST_PAGE - 1);
                (0..HOST_PAGE / PAGE).map(move |k| h + k * PAGE)
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    #[test]
    fn the_watch_is_off_without_its_switch() {
        let _t = watch_test(1);
        let a = reserve_anywhere(16 * PAGE, false).unwrap();
        assert!(commit(a, 16 * PAGE));
        assert_eq!(written_pages(a, 16 * PAGE, true), None);
        assert!(!watched(a));
        release(a);
    }

    /// Hazard 4 and the plain case: a page never asked about reads as written; after a reset only the host pages
    /// stored into are answered, a read is no write, a look without reset changes nothing.
    #[test]
    fn the_watch_answers_the_written_host_pages_and_a_never_asked_page_as_written() {
        let _t = watch_test(2);
        let n = 64 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert_eq!(a % HOST_PAGE, 0);
        assert!(commit(a, n));
        assert!(watched(a));
        let all: Vec<u64> = (0..64).map(|p| a + p * PAGE).collect();
        assert_eq!(written_pages(a, n, false).unwrap(), all, "never asked: written");
        assert_eq!(written_pages(a, n, true).unwrap(), all, "the first reset answers them once more");
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        for p in [3u64, 7, 8, 40] {
            poke(a + p * PAGE + 123, 1);
        }
        // SAFETY: a committed page
        let _ = unsafe { ((a + 20 * PAGE) as *const u8).read_volatile() }; // a read is no write
        let want = host_mates(a, &[3, 7, 8, 40]);
        assert_eq!(written_pages(a, n, false).unwrap(), want, "a look");
        assert_eq!(written_pages(a, n, true).unwrap(), want);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new(), "reset");
        // the pages are protected again: the next store is seen too, and its bytes are there
        poke(a + 3 * PAGE + 123, 2);
        assert_eq!(written_pages(a, n, true).unwrap(), host_mates(a, &[3]));
        // SAFETY: a committed page
        assert_eq!(unsafe { ((a + 3 * PAGE + 123) as *const u8).read_volatile() }, 2);
        release(a);
    }

    /// Hazard 2, the page sizes: two ranges that share a 16 KiB host page each keep their own marks (a reset of
    /// one does not take the other's), and a host page with a neighbour that is not read-write is never armed.
    #[test]
    fn guest_pages_of_one_host_page_keep_their_own_marks() {
        let _t = watch_test(2);
        let a = reserve_anywhere(8 * PAGE, false).unwrap();
        assert!(commit(a, 8 * PAGE));
        // "pool" x is guest pages 0 and 1, "pool" y pages 2 and 3: one host page
        let (x, y) = (a, a + 2 * PAGE);
        let _ = written_pages(x, 2 * PAGE, true);
        let _ = written_pages(y, 2 * PAGE, true);
        assert_eq!(written_pages(x, 2 * PAGE, true).unwrap(), Vec::<u64>::new());
        assert_eq!(written_pages(y, 2 * PAGE, true).unwrap(), Vec::<u64>::new());
        poke(y + PAGE, 5); // a store into y's memory
        assert_eq!(written_pages(x, 2 * PAGE, true).unwrap(), vec![x, x + PAGE], "x is told too (one host page)");
        assert_eq!(written_pages(y, 2 * PAGE, true).unwrap(), vec![y, y + PAGE], "x's reset left y's marks");
        assert_eq!(written_pages(y, 2 * PAGE, true).unwrap(), Vec::<u64>::new());
        // x's reset protected the host page again: y's next store is seen
        poke(x, 6);
        let _ = written_pages(x, 2 * PAGE, true);
        poke(y, 7);
        assert_eq!(written_pages(y, 2 * PAGE, true).unwrap(), vec![y, y + PAGE]);
        // the second host page has a read-only guest page: it cannot be armed, and reads as written every time
        let z = a + 4 * PAGE;
        assert!(protect(z + PAGE, PAGE, 1));
        assert!(protect(z, PAGE, 2)); // (the host page is read-write again, as the last change says)
        for _ in 0..3 {
            assert_eq!(written_pages(z, PAGE, true).unwrap(), vec![z]);
        }
        poke(z, 1);
        release(a);
    }

    /// Hazard 3: a change of protection or commitment takes the watch off the host pages it touches; they read as
    /// written, and a store made after the change (which no longer faults) is not lost.
    #[test]
    fn a_protection_or_commitment_change_marks_its_pages_written() {
        let _t = watch_test(2);
        let n = 16 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // protect: read-only and back (what `vk/lazy.rs` and `os/wwatch.rs` do)
        assert!(protect(a + PAGE, PAGE, 1));
        assert!(protect(a + PAGE, PAGE, 2));
        poke(a + PAGE, 1);
        assert_eq!(written_pages(a, n, true).unwrap(), host_mates(a, &[1]));
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // commit again over armed pages (the heap's `prepare` before a host write)
        assert!(commit(a + 5 * PAGE, PAGE));
        poke(a + 5 * PAGE, 1);
        assert_eq!(written_pages(a, n, true).unwrap(), host_mates(a, &[5]));
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // decommit and commit: the bytes are gone, and the watch says the pages changed
        poke(a + 8 * PAGE, 9);
        let _ = written_pages(a, n, true);
        assert!(decommit(a + 8 * PAGE, 4 * PAGE));
        assert!(commit(a + 8 * PAGE, 4 * PAGE));
        assert_eq!(written_pages(a, n, true).unwrap(), host_mates(a, &[8]));
        release(a);
        // a released range answers for nothing armed: its states are free
        assert!(!armed(pstate(), a));
    }

    /// Pages nothing can store into as they stand (not committed, or read-only, a whole host page alike) are not
    /// answered frame after frame: only after a change of their state, which is how their bytes change (a module
    /// patched: read-write, the store, read-only again). A pool with untouched lazy-heap pages was otherwise
    /// uploaded whole at every sync (3,670 pages a frame in NSMBU).
    #[test]
    fn pages_that_cannot_be_written_are_answered_only_after_a_change_of_state() {
        let _t = watch_test(2);
        let n = 12 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        let all: Vec<u64> = (0..12).map(|p| a + p * PAGE).collect();
        // reserved, never committed: answered once (the reservation is a change), then not
        assert_eq!(written_pages(a, n, true).unwrap(), all);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // the first host page committed and made read-only: once, then not
        assert!(commit(a, HOST_PAGE));
        poke(a + 5, 1);
        assert!(protect(a, HOST_PAGE, 1));
        assert_eq!(written_pages(a, n, true).unwrap(), all[..4]);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // patched: read-write, a store, read-only again, between two resets
        assert!(protect(a + PAGE, PAGE, 2));
        poke(a + PAGE + 5, 2);
        assert!(protect(a + PAGE, PAGE, 1));
        assert_eq!(written_pages(a, n, true).unwrap(), all[..4], "the change is the mark");
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        // one page of the second host page committed: its host page is of mixed states and read-write for real,
        // so all of it is answered every time
        assert!(commit(a + 4 * PAGE, PAGE));
        for _ in 0..3 {
            assert_eq!(written_pages(a, n, true).unwrap(), all[4..8]);
        }
        release(a);
    }

    fn pipe_with(bytes: &[u8]) -> (i32, i32) {
        let mut fds = [0i32; 2];
        // SAFETY: a pipe of the test's own
        unsafe {
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
            assert_eq!(libc::write(fds[1], bytes.as_ptr() as *const _, bytes.len()), bytes.len() as isize);
        }
        (fds[0], fds[1])
    }

    /// Hazard 1: a system call's store into a protected page fails with EFAULT instead of faulting; after
    /// `watch_open` it lands, and the watch answers the page as written.
    #[test]
    fn a_system_call_into_a_watched_page_fails_until_the_range_is_opened() {
        let _t = watch_test(2);
        let n = 8 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        let (r, w) = pipe_with(b"watched");
        // SAFETY: a read into the test's own page
        let got = unsafe { libc::read(r, (a + 5 * PAGE) as *mut _, 7) };
        let e = unsafe { *libc::__error() };
        assert_eq!((got, e), (-1, libc::EFAULT), "the kernel does not fault for its own store");
        assert_eq!(written_pages(a, n, false).unwrap(), Vec::<u64>::new(), "and nothing was marked");
        watch_open(a + 5 * PAGE, 7);
        // SAFETY: as above
        let got = unsafe { libc::read(r, (a + 5 * PAGE) as *mut _, 7) };
        assert_eq!(got, 7, "the pipe still holds the bytes, and the opened page takes them");
        // SAFETY: a committed page
        assert_eq!(unsafe { core::slice::from_raw_parts((a + 5 * PAGE) as *const u8, 7) }, b"watched");
        assert_eq!(written_pages(a, n, true).unwrap(), host_mates(a, &[5]));
        // SAFETY: the test's pipe
        unsafe {
            libc::close(r);
            libc::close(w);
        }
        release(a);
    }

    /// The guest's memory in files (iOS, `guestfile.rs`): a shared file mapping is protected, faults and opens as
    /// anonymous memory does, a system call into it fails the same way, and its bytes are kept.
    #[test]
    fn the_watch_works_over_a_window_in_files() {
        let _t = watch_test(2);
        let size = 2u64 << 20;
        let a = reserve_anywhere(size, false).unwrap();
        let dir = std::env::temp_dir();
        let fds = crate::guestfile::map_files(a, size, dir.to_str().unwrap(), 1 << 20, 2, 0).unwrap();
        let n = 32 * PAGE;
        // across the two files' border
        let at = a + (1 << 20) - 16 * PAGE;
        assert!(commit(at, n));
        let _ = written_pages(at, n, true);
        assert_eq!(written_pages(at, n, true).unwrap(), Vec::<u64>::new());
        poke(at + 15 * PAGE + 9, 0xa5);
        poke(at + 16 * PAGE + 9, 0x5a);
        assert_eq!(written_pages(at, n, true).unwrap(), host_mates(at, &[15, 16]));
        assert_eq!(written_pages(at, n, true).unwrap(), Vec::<u64>::new());
        // SAFETY: committed pages
        unsafe {
            assert_eq!(((at + 15 * PAGE + 9) as *const u8).read_volatile(), 0xa5);
            assert_eq!(((at + 16 * PAGE + 9) as *const u8).read_volatile(), 0x5a);
        }
        let (r, w) = pipe_with(b"in files");
        // SAFETY: a read into the test's own page
        let got = unsafe { libc::read(r, (at + 2 * PAGE) as *mut _, 8) };
        assert_eq!((got, unsafe { *libc::__error() }), (-1, libc::EFAULT));
        watch_open(at + 2 * PAGE, 8);
        // SAFETY: as above
        assert_eq!(unsafe { libc::read(r, (at + 2 * PAGE) as *mut _, 8) }, 8);
        assert_eq!(written_pages(at, n, true).unwrap(), host_mates(at, &[2]));
        // SAFETY: the test's pipe and files
        unsafe {
            libc::close(r);
            libc::close(w);
            for fd in fds {
                libc::close(fd);
            }
        }
        release(a);
    }

    /// The comparison mode: a page changed behind the watch's back (here by lifting the protection with a raw call,
    /// as a forgotten path would) is counted as a missed write; ordinary stores are not.
    #[test]
    fn the_comparison_mode_counts_a_store_the_watch_did_not_see() {
        let _t = watch_test(4);
        let n = 8 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        let before = W_MISSED.load(Ordering::Relaxed);
        poke(a + PAGE, 1);
        let _ = written_pages(a, n, true);
        poke(a + 6 * PAGE, 2);
        let _ = written_pages(a, n, true);
        assert_eq!(W_MISSED.load(Ordering::Relaxed), before, "stores through the watch are not misses");
        // SAFETY: the test's own pages; the raw calls bypass the watch on purpose
        unsafe {
            assert_eq!(libc::mprotect(a as *mut _, HOST_PAGE as usize, libc::PROT_READ | libc::PROT_WRITE), 0);
            poke(a + 2 * PAGE + 77, 3);
            assert_eq!(libc::mprotect(a as *mut _, HOST_PAGE as usize, libc::PROT_READ), 0);
        }
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        assert_eq!(W_MISSED.load(Ordering::Relaxed), before + 1, "the hidden store is one missed page");
        release(a);
        watch_set(2);
    }

    /// Stores from one thread while another resets, with the comparison running: no store is missed, whatever the
    /// order of the fault handler and the reset.
    #[test]
    fn stores_racing_resets_are_never_missed() {
        let _t = watch_test(4);
        let n = 64 * PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        let before = W_MISSED.load(Ordering::Relaxed);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writers: Vec<_> = (0..3u64)
            .map(|t| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut x = 0x9e37_79b9_7f4a_7c15u64 ^ t;
                    let mut k = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        k += 1;
                        poke(a + (x % n), k as u8 | 1);
                    }
                    k
                })
            })
            .collect();
        let t0 = std::time::Instant::now();
        let mut takes = 0u64;
        while t0.elapsed() < std::time::Duration::from_millis(300) {
            // sometimes the whole range, sometimes a part that splits host pages
            let (lo, len) = if takes % 3 == 0 { (a, n) } else { (a + (takes % 13) * PAGE, 9 * PAGE) };
            let _ = written_pages(lo, len, true);
            takes += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let stores: u64 = writers.into_iter().map(|w| w.join().unwrap()).sum();
        assert!(stores > 1000 && takes > 10, "{stores} stores, {takes} resets");
        assert_eq!(W_MISSED.load(Ordering::Relaxed), before, "{stores} stores against {takes} resets");
        release(a);
        watch_set(2);
    }

    /// (a measurement: `--ignored --nocapture`) what the watch costs on this host: one store into a protected
    /// host page (the fault, the handler's protection call) and one reset of written pages (a protection call a
    /// run of pages).
    #[test]
    #[ignore]
    fn measure_a_watched_store_and_a_reset() {
        let _t = watch_test(2);
        let pages = 1024u64;
        let n = pages * HOST_PAGE;
        let a = reserve_anywhere(n, false).unwrap();
        assert!(commit(a, n));
        let _ = written_pages(a, n, true);
        let (mut store, mut reset_all, mut reset_alt) = (0u128, 0u128, 0u128);
        let rounds = 20;
        for r in 0..rounds {
            // every host page, then every other one (runs of one page: a protection call each)
            let step = if r % 2 == 0 { 1 } else { 2 };
            let t = std::time::Instant::now();
            let mut k = 0;
            while k < pages {
                poke(a + k * HOST_PAGE + 5, r as u8);
                k += step;
            }
            store += t.elapsed().as_nanos() * step as u128;
            let t = std::time::Instant::now();
            let got = written_pages(a, n, true).unwrap();
            if step == 1 {
                reset_all += t.elapsed().as_nanos();
            } else {
                reset_alt += t.elapsed().as_nanos();
            }
            assert_eq!(got.len() as u64, pages * 4 / step);
        }
        let per = |ns: u128, k: u64| ns as f64 / (rounds as f64 / 2.0) / k as f64;
        println!(
            "a store into a watched host page: {:.0} ns; a reset: {:.0} ns a written page in one run of {pages}, \
             {:.0} ns a written page when every other page was written ({} runs)",
            store as f64 / rounds as f64 / pages as f64,
            per(reset_all, pages),
            per(reset_alt, pages / 2),
            pages / 2
        );
        release(a);
    }

    #[test]
    fn the_syndrome_says_write_or_execute() {
        // a data abort from a lower level, translation fault level 3: read, then the same with WnR
        assert_eq!(esr_kind(0x9200_0007), Some((false, false)));
        assert_eq!(esr_kind(0x9200_0047), Some((true, false)));
        // a permission fault on a write (what a watched page raises)
        assert_eq!(esr_kind(0x9200_004f), Some((true, false)));
        // an instruction abort
        assert_eq!(esr_kind(0x8200_0007), Some((false, true)));
        // a breakpoint is neither
        assert_eq!(esr_kind(0xf200_0000), None);
    }

    static KIND_AT: AtomicU64 = AtomicU64::new(0);
    static KIND_SEEN: AtomicU64 = AtomicU64::new(0);

    unsafe fn kind_hook(f: &mut Fault) -> bool {
        let at = KIND_AT.load(Ordering::Relaxed);
        if at == 0 || f.addr & !(HOST_PAGE - 1) != at {
            return false;
        }
        KIND_SEEN.store(
            1 | (f.write as u64) << 1 | (f.exec as u64) << 2 | (f.kind_known as u64) << 3 | (f.sig as u64) << 8,
            Ordering::Relaxed,
        );
        libc::mprotect(at as *mut _, HOST_PAGE as usize, libc::PROT_READ | libc::PROT_WRITE);
        true
    }

    /// The fault a hook sees says whether the access was a write (the ledger's item: it never did on Darwin), and
    /// arm64 Darwin raises SIGBUS for a protection fault, not SIGSEGV.
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn a_fault_reports_its_write_flag_and_comes_as_sigbus() {
        let _t = watch_test(2);
        let a = reserve_anywhere(HOST_PAGE, false).unwrap();
        assert!(commit(a, HOST_PAGE));
        add_fault_hook(kind_hook);
        KIND_AT.store(a, Ordering::Relaxed);
        // SAFETY: the test's own page, made inaccessible by a raw call so only the hook above answers for it
        unsafe {
            libc::mprotect(a as *mut _, HOST_PAGE as usize, libc::PROT_NONE);
            let _ = (a as *const u8).read_volatile();
        }
        let read = KIND_SEEN.swap(0, Ordering::Relaxed);
        assert_eq!(read & 0xf, 1 | 8, "a read: known, not a write, not an execute");
        assert_eq!((read >> 8) as i32, libc::SIGBUS);
        // SAFETY: as above
        unsafe {
            libc::mprotect(a as *mut _, HOST_PAGE as usize, libc::PROT_READ);
            poke(a + 5, 1);
        }
        let write = KIND_SEEN.swap(0, Ordering::Relaxed);
        assert_eq!(write & 0xf, 1 | 2 | 8, "a write: known and flagged");
        assert_eq!((write >> 8) as i32, libc::SIGBUS);
        KIND_AT.store(0, Ordering::Relaxed);
        release(a);
    }
}
