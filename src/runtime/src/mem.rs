//! Guest memory on Windows: guest addresses are host addresses, all below 2^39.
//! VirtualAlloc reservations at fixed addresses, `MEM_WRITE_WATCH` with GetWriteWatch; a stack+heap block searched
//! from 4 GiB up, an alias region above it, the module window, a kernel region and the host-function window; 4 KiB
//! commit; decommitted pages come back zeroed.
//!
//! Fixed part of the map:
//!   modules           from 0x70_0000_0000 (the translator's layout.json / layout.h)
//!   kernel region     `KERNEL_BASE`, 256 MiB: TLS regions (TPIDRRO) and host objects the guest reads
//!   host functions    `hostfn::HOSTFN_BASE`, 1 MiB, never accessible
//! Placed at start-up: the stack+heap block (write-watched) and the alias region (write-watched).
//! macOS keeps the module window but has the rest above the 39-bit line (`ADDRESS_LIMIT`, `KERNEL_BASE`): the
//! kernel region and the host functions right under 16 TiB, the stack+heap block and the alias region from there.
//!
//! Physical memory in the alias region (MapPhysicalMemory) is counted against the application pool with the heap;
//! with the map limit on, a map past the pool fails with ResultLimitReached as on Horizon. The heap can be committed
//! lazily, a page group at its first touch (`set_lazy_heap`). What is left out: frozen regions, read traps for
//! GPU-written pages, stack moves (MapMemory).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
#[cfg(windows)]
use windows_sys::Win32::System::Memory::*;
// Not in windows-sys' Memory module: SystemServices values.
#[cfg(windows)]
const MEM_WRITE_WATCH: u32 = 0x20_0000;
#[cfg(windows)]
const WRITE_WATCH_FLAG_RESET: u32 = 1;

pub const PAGE: u64 = 0x1000;
pub const GIB: u64 = 1 << 30;
pub const ADDRESS_LIMIT: u64 = if cfg!(target_vendor = "apple") {
    // macOS reserves 63 GiB..448 GiB below the 39-bit line for the system; the guest's stack, heap and alias
    // block go above the module window instead (docs/43 P2-M2). Guest pointers are 64-bit, so this is safe.
    1 << 47
} else {
    1 << 39
};
/// The kernel region's base. Windows and Linux: 508 GiB, the top of the 39-bit space.
///
/// macOS: 16 TiB - 4 GiB, right under the stack, heap and alias block (`MACOS_LOW_FROM`). 448 GiB..512 GiB is where
/// the system allocator keeps its own address space on macOS: at every process start, before `main`, libmalloc
/// reserves 24 GiB there at a random place (its pointer range with a 4 GiB guard on each side, no access, in 32 MiB
/// steps; measured on macOS 27.2 over 400 starts: from 0x71_8200_0000 at the lowest to 0x7F_F000_0000 at the
/// highest end) and starts its data segments at another random place in the same window. A kernel region at 508 GiB
/// was under that reservation in about one start in eight, and `claim_fixed` cannot be early enough to win: the
/// start died with "the kernel region is taken" (SONIC-P1). Up here nothing of the system's is mapped (XNU keeps
/// its own ranges at 0x61 TiB and above), and the order modules < kernel region < host functions < stack and heap
/// stays as it was.
#[cfg(all(target_vendor = "apple", not(target_os = "ios")))]
pub const KERNEL_BASE: u64 = 0x0FFF_0000_0000;
#[cfg(target_os = "ios")]
pub const KERNEL_BASE: u64 = crate::ios_layout::kernel(cfg!(target_abi = "sim"));
#[cfg(not(target_vendor = "apple"))]
pub const KERNEL_BASE: u64 = 0x7F_0000_0000;
pub const KERNEL_SIZE: u64 = 0x1000_0000;
/// macOS: where the search for the stack, heap and alias block starts (16 TiB).
#[cfg(target_vendor = "apple")]
const MACOS_LOW_FROM: u64 = 0x1000_0000_0000;
#[cfg(not(target_vendor = "apple"))]
const LOW_SEARCH_FROM: u64 = 0x1_0000_0000;
const LOW_SIZE: u64 = 12 * GIB;
const STACK_OFF: u64 = 0x1000_0000;
const STACK_SIZE: u64 = 0x1000_0000;
const HEAP_OFF: u64 = STACK_OFF + STACK_SIZE + 0x1000_0000;
/// The heap region: room for a Switch 2 pool (9 GiB, `process::app_pool`) less what the SDK keeps beside the heap.
pub const HEAP_CAP: u64 = 10 * GIB;
/// The alias region: Horizon's 64 GiB for a 39-bit space. Only address space: Pokémon Legends:
/// Z-A's nninitStartup puts a StandardAllocator over 12 GiB of it (nn::diag abort in the SDK with 4 GiB).
const ALIAS_SIZE: u64 = 64 * GIB;
const ALIAS_ALIGN: u64 = 4 * GIB;
/// Application memory pool a Switch 1 title sees (GetInfo TotalMemorySize): 3285 MiB.
pub const DEFAULT_POOL: u64 = 3285 << 20;

// `NXRT_LAYOUT=compact`: every region the guest reads or writes in one window of under 4 GiB around the modules, the
// map a web build's single linear memory needs (docs/35 W0(d)). Below the modules: stack + heap block, alias region,
// then free address space for the SDK's own maps; above them: the kernel region. The default map is unchanged.
const COMPACT_STACK: u64 = 256 << 20;
const COMPACT_HEAP: u64 = 512 << 20;
const COMPACT_SLACK: u64 = 256 << 20;

fn compact() -> bool {
    // iOS has a fixed compact layout of its own, independent of desktop overrides.
    if cfg!(target_os = "ios") {
        return false;
    }
    static C: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // the web build always uses it: its guest window must fit the linear memory (docs/35 W2)
    *C.get_or_init(|| {
        cfg!(target_os = "emscripten") || std::env::var("NXRT_LAYOUT").is_ok_and(|v| v == "compact")
    })
}

/// The compact map's alias region: `NXRT_COMPACT_ALIAS_MB` (default 2304 MiB; 6144 MiB on the web, the least Anime
/// Girls ran with in W0(d): its SDK reserves well past 4 GiB of alias address space).
fn compact_alias() -> (u64, u64) {
    let env = std::env::var("NXRT_COMPACT_ALIAS_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(|m| m << 20);
    let default = if cfg!(target_os = "emscripten") {
        6144
    } else {
        2304
    } << 20;
    compact_regions(
        COMPACT_POOL.load(std::sync::atomic::Ordering::Relaxed),
        COMPACT_VAM.load(std::sync::atomic::Ordering::Relaxed),
        env,
        default,
    )
}

/// The process's application pool and whether it has virtual address memory (NPDM system resource not 0), told by
/// the os layer before `Space::new` (`set_compact_process`); the compact map splits its heap and alias block by them.
static COMPACT_POOL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static COMPACT_VAM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// What the compact map needs to know of the process before `Space::new`: its application pool and whether it has
/// virtual address memory.
pub fn set_compact_process(pool: u64, virtual_address_memory: bool) {
    COMPACT_POOL.store(pool, std::sync::atomic::Ordering::Relaxed);
    COMPACT_VAM.store(virtual_address_memory, std::sync::atomic::Ordering::Relaxed);
}

/// The compact map's heap and alias regions. The block below the modules is fixed (`COMPACT_HEAP` + the default
/// alias); how it is split depends on the title. One with virtual address memory maps its memory in the alias region
/// (Anime Girls: 2 GB committed there, its heap unused): a `COMPACT_HEAP` heap and the rest alias. One without sets
/// its heap to about the whole pool (Mario Kart 8 Deluxe: SetHeapSize 0xc1c00000 of a 0xcd500000 pool; in a 512 MiB
/// heap region the game got ResultOutOfMemory and crashed at nnMain, WEB-W10-MK8D): a heap region of the pool
/// (256 MiB-aligned) and the rest alias, at least `COMPACT_MIN_ALIAS`. `NXRT_COMPACT_ALIAS_MB` names the alias
/// region's size outright.
fn compact_regions(pool: u64, vam: bool, alias_env: Option<u64>, default_alias: u64) -> (u64, u64) {
    const COMPACT_MIN_ALIAS: u64 = 256 << 20;
    let block = COMPACT_HEAP + default_alias;
    let heap = if vam || pool == 0 {
        COMPACT_HEAP
    } else {
        align_up(pool, 256 << 20).clamp(COMPACT_HEAP, block - COMPACT_MIN_ALIAS)
    };
    (heap, alias_env.unwrap_or(block - heap))
}

/// The kernel region's base for the module window `w`: `KERNEL_BASE`, or right above the modules in the compact map.
fn kernel_base_for(w: Range) -> u64 {
    if compact() {
        align_up(w.end(), KERNEL_SIZE)
    } else {
        KERNEL_BASE
    }
}

#[cfg(any(target_os = "ios", test))]
fn ios_regions(pool: u64, vam: bool) -> Result<(u64, u64), String> {
    let block = crate::ios_layout::LOW_SIZE - COMPACT_STACK;
    if pool == 0 || pool > block - COMPACT_HEAP {
        return Err(format!("iOS A64: application pool {pool:#x} does not fit the guest window"));
    }
    Ok(compact_regions(pool, vam, None, block - COMPACT_HEAP))
}

// Horizon memory states and permissions (QueryMemory).
pub const ST_FREE: u32 = 0;
pub const ST_CODE: u32 = 3;
pub const ST_CODEDATA: u32 = 4;
pub const ST_NORMAL: u32 = 5;
pub const ST_STACK: u32 = 0xB;
pub const ST_THREADLOCAL: u32 = 0xC;
pub const PERM_NONE: u32 = 0;
pub const PERM_R: u32 = 1;
pub const PERM_RW: u32 = 3;
pub const PERM_RX: u32 = 5;

// ---- the platform layer (win32_mem.c)

/// Reserves [addr, addr+n) exactly there (no access), optionally write-watched.
#[cfg(windows)]
pub fn reserve(addr: u64, n: u64, watch: bool) -> bool {
    // The backed 32-bit space (`NXRS_A32_BACKED=1`, docs/46 F1) is reserved already: its regions' reserves are
    // no-ops over the backing window, as on macOS; commit/decommit/protect/readable translate (`a32::platform_addr`).
    if crate::a32::platform_addr(addr).is_some() {
        return true;
    }
    let flags = MEM_RESERVE | if watch { MEM_WRITE_WATCH } else { 0 };
    let p = unsafe { VirtualAlloc(addr as _, n as usize, flags, PAGE_NOACCESS) };
    if !p.is_null() && p as u64 != addr {
        unsafe { VirtualFree(p, 0, MEM_RELEASE) };
        return false;
    }
    !p.is_null()
}

/// Reserves n bytes wherever the OS likes (for tests and host tables), optionally write-watched.
#[cfg(windows)]
pub fn reserve_anywhere(n: u64, watch: bool) -> Option<u64> {
    let flags = MEM_RESERVE | if watch { MEM_WRITE_WATCH } else { 0 };
    let p = unsafe { VirtualAlloc(core::ptr::null(), n as usize, flags, PAGE_NOACCESS) };
    (!p.is_null()).then_some(p as u64)
}

#[cfg(windows)]
pub fn release(addr: u64) {
    unsafe { VirtualFree(addr as _, 0, MEM_RELEASE) };
}

#[cfg(windows)]
pub fn commit(addr: u64, n: u64) -> bool {
    if n != 0 {
        commit_hook(addr, n);
    }
    let addr = crate::a32::platform_addr(addr).unwrap_or(addr);
    n == 0 || !unsafe { VirtualAlloc(addr as _, n as usize, MEM_COMMIT, PAGE_READWRITE) }.is_null()
}

/// Told before every commit (`commit`): a commit makes committed read-only pages read-write without a fault, so the
/// graphics side's sealed pools over them are woken first (nxgfx `vk::seal`). Set once.
static COMMIT_HOOK: std::sync::OnceLock<fn(u64, u64)> = std::sync::OnceLock::new();

pub fn set_commit_hook(f: fn(u64, u64)) {
    let _ = COMMIT_HOOK.set(f);
}

/// Whether the os layer keeps guest [a, a+n) mapped beyond this table's regions (its MapPhysicalMemory runs in the
/// alias region, shared memory views, the heap within its size). Set once by the os layer; it takes only the os
/// layer's own memory lock.
static OS_MAPPED: std::sync::OnceLock<fn(u64, u64) -> bool> = std::sync::OnceLock::new();

pub fn set_os_mapped(f: fn(u64, u64) -> bool) {
    let _ = OS_MAPPED.set(f);
}

/// `OS_MAPPED`'s answer (false with no os layer).
pub fn os_mapped(a: u64, n: u64) -> bool {
    OS_MAPPED.get().is_some_and(|f| f(a, n))
}

#[cfg(windows)]
fn commit_hook(addr: u64, n: u64) {
    if let Some(f) = COMMIT_HOOK.get() {
        f(addr, n);
    }
}

#[cfg(windows)]
pub fn decommit(addr: u64, n: u64) -> bool {
    let addr = crate::a32::platform_addr(addr).unwrap_or(addr);
    n == 0 || unsafe { VirtualFree(addr as _, n as usize, MEM_DECOMMIT) } != 0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prot {
    None,
    Read,
    ReadWrite,
}

#[cfg(windows)]
pub fn protect(addr: u64, n: u64, p: Prot) -> bool {
    let addr = crate::a32::platform_addr(addr).unwrap_or(addr);
    let p = match p {
        Prot::None => PAGE_NOACCESS,
        Prot::Read => PAGE_READONLY,
        Prot::ReadWrite => PAGE_READWRITE,
    };
    let mut old = 0;
    n == 0 || unsafe { VirtualProtect(addr as _, n as usize, p, &mut old) } != 0
}

/// Zeroed host memory (committed on first touch by the OS), for the runtime's own tables.
#[cfg(windows)]
pub fn host_alloc(n: u64) -> Option<*mut u8> {
    let p = unsafe {
        VirtualAlloc(
            core::ptr::null(),
            n as usize,
            MEM_RESERVE | MEM_COMMIT,
            PAGE_READWRITE,
        )
    };
    (!p.is_null()).then_some(p as *mut u8)
}

#[cfg(windows)]
pub fn host_protect_readonly(addr: u64, n: u64) {
    if !protect(addr, n, Prot::Read) {
        crate::rt::fatal("memory: sealing a host table failed");
    }
}

/// Every byte of [addr, addr+n) is committed and readable.
#[cfg(windows)]
pub fn readable(addr: u64, n: u64) -> bool {
    let addr = crate::a32::platform_addr(addr).unwrap_or(addr);
    let mut a = addr;
    let end = addr.saturating_add(n.max(1));
    while a < end {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
        if unsafe { VirtualQuery(a as _, &mut mbi, core::mem::size_of_val(&mbi)) } == 0
            || mbi.State != MEM_COMMIT
        {
            return false;
        }
        if mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 {
            return false;
        }
        a = mbi.BaseAddress as u64 + mbi.RegionSize as u64;
    }
    true
}

/// The pages of [addr, addr+n) written since the last reset (GetWriteWatch; the range must lie in one write-watched
/// reservation). `reset` clears the record.
#[cfg(windows)]
pub fn written_pages(addr: u64, n: u64, reset: bool) -> Option<Vec<u64>> {
    let max = n.div_ceil(PAGE) as usize;
    let mut pages = vec![0u64; max.max(1)];
    let mut got = pages.len();
    let mut gran = 0u32;
    let r = unsafe {
        GetWriteWatch(
            if reset { WRITE_WATCH_FLAG_RESET } else { 0 },
            addr as _,
            n as usize,
            pages.as_mut_ptr() as *mut *mut core::ffi::c_void,
            &mut got,
            &mut gran,
        )
    };
    if r != 0 {
        return None;
    }
    pages.truncate(got);
    Some(pages)
}

// The same layer on Linux and macOS (`linux.rs` / `macos.rs`: mmap or Mach VM, mprotect or Mach protection).
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn reserve(addr: u64, n: u64, watch: bool) -> bool {
    crate::sys::reserve(addr, n, watch)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn reserve_anywhere(n: u64, watch: bool) -> Option<u64> {
    crate::sys::reserve_anywhere(n, watch)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn release(addr: u64) {
    crate::sys::release(addr)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn commit(addr: u64, n: u64) -> bool {
    crate::sys::commit(addr, n)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn decommit(addr: u64, n: u64) -> bool {
    crate::sys::decommit(addr, n)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn protect(addr: u64, n: u64, p: Prot) -> bool {
    crate::sys::protect(
        addr,
        n,
        match p {
            Prot::None => 0,
            Prot::Read => 1,
            Prot::ReadWrite => 2,
        },
    )
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn host_alloc(n: u64) -> Option<*mut u8> {
    crate::sys::host_alloc(n)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn host_protect_readonly(addr: u64, n: u64) {
    if !protect(addr, n, Prot::Read) {
        crate::rt::fatal("memory: sealing a host table failed");
    }
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn readable(addr: u64, n: u64) -> bool {
    crate::sys::readable(addr, n)
}
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub fn written_pages(addr: u64, n: u64, reset: bool) -> Option<Vec<u64>> {
    crate::sys::written_pages(addr, n, reset)
}

/// Before host code hands guest [addr, addr+n) to a system call that stores into it. Apple's write watch is page
/// protection, and the kernel fails a call whose own store meets a protected page (EFAULT) instead of faulting:
/// the watched pages of the range are marked written and opened first (`macos::watch_open`). Nothing to do on the
/// other hosts, whose watches see the kernel's stores.
#[cfg(target_vendor = "apple")]
pub fn open_for_write(addr: u64, n: u64) {
    if n != 0 {
        crate::sys::watch_open(crate::a32::host_of(addr), n);
    }
}
#[cfg(not(target_vendor = "apple"))]
pub fn open_for_write(_addr: u64, _n: u64) {}

// The same layer on the web (`web.rs`: the one linear memory, a page table for commit and protection, no write watch).
#[cfg(target_os = "emscripten")]
pub fn reserve(addr: u64, n: u64, watch: bool) -> bool {
    crate::web::reserve(addr, n, watch)
}
#[cfg(target_os = "emscripten")]
pub fn reserve_anywhere(n: u64, watch: bool) -> Option<u64> {
    crate::web::reserve_anywhere(n, watch)
}
#[cfg(target_os = "emscripten")]
pub fn release(addr: u64) {
    crate::web::release(addr)
}
#[cfg(target_os = "emscripten")]
pub fn commit(addr: u64, n: u64) -> bool {
    crate::web::commit(addr, n)
}
#[cfg(target_os = "emscripten")]
pub fn decommit(addr: u64, n: u64) -> bool {
    crate::web::decommit(addr, n)
}
#[cfg(target_os = "emscripten")]
pub fn protect(addr: u64, n: u64, p: Prot) -> bool {
    crate::web::protect(
        addr,
        n,
        match p {
            Prot::None => 0,
            Prot::Read => 1,
            Prot::ReadWrite => 2,
        },
    )
}
#[cfg(target_os = "emscripten")]
pub fn host_alloc(n: u64) -> Option<*mut u8> {
    crate::web::host_alloc(n)
}
/// wasm cannot seal memory: a host table stays writable (its readers never write it).
#[cfg(target_os = "emscripten")]
pub fn host_protect_readonly(_addr: u64, _n: u64) {}
#[cfg(target_os = "emscripten")]
pub fn readable(addr: u64, n: u64) -> bool {
    crate::web::readable(addr, n)
}
/// No write watch on the web: pool sync checks what the frame's draws bind instead (docs/35 W4).
#[cfg(target_os = "emscripten")]
pub fn written_pages(_addr: u64, _n: u64, _reset: bool) -> Option<Vec<u64>> {
    None
}

// ---- the guest address space (memory.c)

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub base: u64,
    pub size: u64,
}

impl Range {
    pub fn end(&self) -> u64 {
        self.base + self.size
    }
    pub fn contains(&self, a: u64) -> bool {
        a.wrapping_sub(self.base) < self.size
    }
}

/// Horizon's MemoryInfo (QueryMemory output), 0x28 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryInfo {
    pub addr: u64,
    pub size: u64,
    pub state: u32,
    pub attr: u32,
    pub perm: u32,
    pub ipc_refcount: u32,
    pub device_refcount: u32,
    pub padding: u32,
}

#[derive(Clone, Copy, Debug)]
struct Region {
    r: Range,
    state: u32,
    perm: u32,
}

struct State {
    heap_size: u64,
    kernel_top: u64,
    stack_top: u64,
    regions: Vec<Region>,
    free_tls: Vec<u64>,
}

pub struct Space {
    pub modules: Range,
    pub aslr: Range,
    pub stack: Range,
    pub heap: Range,
    pub alias: Range,
    /// Size of the write-watched stack + heap block at `aslr.base`.
    low_size: u64,
    pub kernel: Range,
    /// The application pool (GetInfo TotalMemorySize): what the heap and physical memory may take together.
    pub pool: u64,
    pool_override: AtomicU64,
    /// Bytes of the alias region mapped with MapPhysicalMemory.
    phys_bytes: AtomicU64,
    /// A map past the pool fails with ResultLimitReached (else it is granted beyond the pool).
    map_limit: AtomicBool,
    /// The heap is committed at first touch (`lazy_fault`) instead of at SetHeapSize.
    lazy: AtomicBool,
    /// The heap's current size, for the fault handler (no lock there).
    heap_end: AtomicU64,
    /// Where the guest's address space ends: 2^39, or the 32-bit space's end for an AArch32 process (`Space::a32`).
    limit: u64,
    st: Mutex<State>,
}

/// Lazy commit grain: a fault commits the 64 KiB around it.
const LAZY_GRAIN: u64 = 0x1_0000;

pub const R_OK: u32 = 0;
pub const R_LIMIT_REACHED: u32 = 0x10801;
pub const R_INVALID_SIZE: u32 = 0xca01;
pub const R_INVALID_STATE: u32 = 0xd401;
pub const R_INVALID_ADDRESS: u32 = 0xcc01;

// ---- the fixed regions, claimed before anything else in the process

/// Fixed regions reserved by `claim_fixed` and not yet taken over by `Space::new`.
static EARLY: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

/// The module window `Space::new` reserves for modules spanning `mods`.
fn module_window(mods: Range) -> Range {
    Range {
        base: mods.base & !0xFFFF,
        size: align_up(mods.end(), 0x10000) - (mods.base & !0xFFFF),
    }
}

// Claim the complete window in one call: even the first reservation's own page-state
// map can otherwise land where the next one must go. The unused module slot is for
// shared views; only actual modules count towards the application's memory use.
#[cfg(any(target_os = "ios", test))]
fn ios_window(sim: bool) -> Range {
    Range {
        base: crate::ios_layout::low(sim),
        size: crate::ios_layout::LOW_SIZE + crate::ios_layout::MODULE_SIZE
            + KERNEL_SIZE + crate::hostfn::HOSTFN_SIZE,
    }
}

/// Reserves the regions of the guest map that cannot move (the module window for `mods`, the kernel region, the
/// host-function window) at once, at the very start of the process: the front end creates the window and the Vulkan
/// device before the space is built, and a GPU driver's own reservations can land there (a start died with "the kernel
/// region is taken" at 0.3 s, right after another game had exited). `Space::new` takes these reservations over.
pub fn claim_fixed(mods: Range) {
    let w = module_window(mods);
    let mut e = EARLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(target_os = "ios")]
    let fixed = {
        let sim = cfg!(target_abi = "sim");
        if crate::ios_layout::check(sim, w.base, w.end()).is_err() {
            return;
        }
        let all = ios_window(sim);
        [(all.base, all.size)]
    };
    #[cfg(not(target_os = "ios"))]
    let fixed = [
        (w.base, w.size),
        (kernel_base_for(w), KERNEL_SIZE),
        (crate::hostfn::HOSTFN_BASE, crate::hostfn::HOSTFN_SIZE),
    ];
    for (a, n) in fixed {
        if !e.contains(&(a, n)) && reserve(a, n, false) {
            e.push((a, n));
        }
    }
}

/// Reserves [addr, addr+n) unwatched, or takes over `claim_fixed`'s reservation of exactly that range.
fn reserve_fixed(addr: u64, n: u64) -> bool {
    let mut e = EARLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(i) = e.iter().position(|&r| r == (addr, n)) {
        e.remove(i);
        return true;
    }
    drop(e);
    reserve(addr, n, false)
}

/// What holds the address (for the "taken" errors): the reservation's base, size, state and owner.
#[cfg(windows)]
pub fn describe_taken(addr: u64) -> String {
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
    if unsafe {
        VirtualQuery(
            addr as _,
            &mut mbi,
            core::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    } == 0
    {
        return String::new();
    }
    let state = match mbi.State {
        MEM_COMMIT => "committed",
        MEM_RESERVE => "reserved",
        _ => "free",
    };
    let kind = match mbi.Type {
        MEM_IMAGE => "image",
        MEM_MAPPED => "mapped",
        MEM_PRIVATE => "private",
        _ => "",
    };
    let mut name = [0u16; 260];
    let n = unsafe {
        windows_sys::Win32::System::ProcessStatus::GetMappedFileNameW(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            addr as _,
            name.as_mut_ptr(),
            260,
        )
    } as usize;
    format!(
        " (held by a {state} {kind} allocation at {:#x}, region {:#x}+{:#x}{})",
        mbi.AllocationBase as u64,
        mbi.BaseAddress as u64,
        mbi.RegionSize,
        if n > 0 {
            format!(", {}", String::from_utf16_lossy(&name[..n]))
        } else {
            String::new()
        }
    )
}

/// What holds the address: the reservation, or the runtime heap under it.
#[cfg(target_os = "emscripten")]
pub fn describe_taken(addr: u64) -> String {
    crate::web::describe(addr)
}

/// What holds the address: its /proc/self/maps line.
#[cfg(target_os = "linux")]
pub fn describe_taken(addr: u64) -> String {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    for l in maps.lines() {
        let Some((r, _)) = l.split_once(' ') else {
            continue;
        };
        let Some((a, b)) = r.split_once('-') else {
            continue;
        };
        let (Ok(a), Ok(b)) = (u64::from_str_radix(a, 16), u64::from_str_radix(b, 16)) else {
            continue;
        };
        if addr < b && addr + KERNEL_SIZE > a {
            return format!(" (held by: {l})");
        }
    }
    String::new()
}

/// What holds the address: this layer's own reservation, or else the first mapping the kernel has in the
/// `KERNEL_SIZE` from it, which is someone else's (the system allocator's, a thread stack, a library).
#[cfg(target_vendor = "apple")]
pub fn describe_taken(addr: u64) -> String {
    let access = |prot: u32| match prot & 3 {
        0 => "no access",
        1 => "read",
        _ => "read-write",
    };
    if let Some((committed, prot, base, size)) = crate::sys::query(addr) {
        return format!(
            " (held by: {base:#x}..{:#x}, {size:#x} bytes, {}, {})",
            base + size,
            if committed { "committed" } else { "reserved" },
            access(prot as u32)
        );
    }
    match crate::sys::kernel_region(addr, KERNEL_SIZE) {
        Some((base, size, prot, max)) => format!(
            " (held by a mapping this runtime did not make: {base:#x}..{:#x}, {size:#x} bytes, {}, at most {})",
            base + size,
            access(prot),
            access(max)
        ),
        None => String::new(),
    }
}

impl Space {
    #[cfg(any(target_os = "ios", test))]
    fn ios_space(mods: Range, pool: u64, vam: bool) -> Result<Self, String> {
        use crate::ios_layout::{LOW_SIZE, MODULE_SIZE};
        let base = mods.base - LOW_SIZE;
        let kernel = mods.base + MODULE_SIZE;
        let (heap, alias) = ios_regions(pool, vam)?;
        let mut space = Space::with(
            mods,
            Range { base, size: kernel - base },
            Range { base, size: COMPACT_STACK },
            Range { base: base + COMPACT_STACK, size: heap },
            Range { base: mods.base - alias, size: alias },
            kernel,
            COMPACT_STACK + heap,
        );
        // GetInfo(13) and QueryMemory use `limit`, not just `aslr.size`.
        // Never offer the SDK the kernel, host calls or the host's remaining VA.
        space.limit = kernel;
        Ok(space)
    }

    /// Claims the address map: the module window [mods.base, mods.end), the kernel region, the host-function window,
    /// then a stack+heap block searched from 4 GiB up below the modules, and the alias region above it.
    /// `kernel_base` is `KERNEL_BASE` in a game process (tests pass their own).
    pub fn new(mods: Range, kernel_base: u64, reserve_hostfn: bool) -> Result<Space, String> {
        let mods = module_window(mods);
        #[cfg(target_os = "ios")]
        crate::ios_layout::check(cfg!(target_abi = "sim"), mods.base, mods.end())?;
        let kernel_base = if kernel_base == KERNEL_BASE {
            kernel_base_for(mods)
        } else {
            kernel_base
        };
        if mods.end() > kernel_base || kernel_base + KERNEL_SIZE > ADDRESS_LIMIT {
            return Err(format!(
                "memory: modules end at {:#x}, inside the kernel region",
                mods.end()
            ));
        }
        #[cfg(target_os = "ios")]
        if kernel_base == KERNEL_BASE {
            let pool = COMPACT_POOL.load(Ordering::Relaxed);
            let space = Self::ios_space(mods, pool, COMPACT_VAM.load(Ordering::Relaxed))?;
            let all = ios_window(cfg!(target_abi = "sim"));
            let base = all.base;
            if !reserve_fixed(base, all.size) {
                return Err(format!(
                    "iOS A64: fixed window {base:#x}+{:#x} is taken{}",
                    all.size, describe_taken(base)
                ));
            }
            // Darwin uses snapshots without a reservation flag. Only remap our
            // untouched low block; the module, kernel and host-call spans stay anonymous.
            crate::guestfile::init(base, crate::ios_layout::LOW_SIZE, pool);
            eprintln!(
                "[mem] iOS A64: stack {base:#x}, heap {:#x}, alias {:#x}, modules {:#x}+{:#x}, kernel {kernel_base:#x}, host functions {:#x}",
                space.heap.size, space.alias.size, mods.base, mods.size, crate::hostfn::HOSTFN_BASE
            );
            return Ok(space);
        }
        if !reserve_fixed(mods.base, mods.size) {
            return Err(format!(
                "memory: the module window {:#x}+{:#x} is taken{}",
                mods.base,
                mods.size,
                describe_taken(mods.base)
            ));
        }
        if !reserve_fixed(kernel_base, KERNEL_SIZE) {
            return Err(format!(
                "memory: the kernel region {kernel_base:#x}+{KERNEL_SIZE:#x} is taken{}",
                describe_taken(kernel_base)
            ));
        }
        if reserve_hostfn && !reserve_fixed(crate::hostfn::HOSTFN_BASE, crate::hostfn::HOSTFN_SIZE)
        {
            return Err(format!(
                "memory: the host-function window is taken{}",
                describe_taken(crate::hostfn::HOSTFN_BASE)
            ));
        }
        if compact() {
            let (heap_size, alias_size) = compact_alias();
            let low_size = COMPACT_STACK + heap_size;
            let alias = (mods.base - COMPACT_SLACK - alias_size) & !(0x20_0000 - 1);
            let low = alias - low_size;
            if !reserve(low, low_size, true) || !reserve(alias, alias_size, true) {
                return Err(format!(
                    "memory: the compact map's stack, heap and alias block {low:#x}..{:#x} is taken{}",
                    alias + alias_size,
                    describe_taken(low)
                ));
            }
            return Ok(Space::with(
                mods,
                Range {
                    base: low,
                    size: kernel_base + KERNEL_SIZE - low,
                },
                Range {
                    base: low,
                    size: COMPACT_STACK,
                },
                Range {
                    base: low + COMPACT_STACK,
                    size: heap_size,
                },
                Range {
                    base: alias,
                    size: alias_size,
                },
                kernel_base,
                low_size,
            ));
        }
        // macOS reserves 63 GiB..448 GiB (below the module window) for the system, so the stack, heap and alias
        // block live above the kernel region instead (16 TiB, the kernel region and the host-function window right
        // under it: `KERNEL_BASE`); the guest's pointers are 64-bit. docs/43 P2-M2.
        #[cfg(target_vendor = "apple")]
        {
            let mut low = MACOS_LOW_FROM;
            let mut alias = 0;
            while low + LOW_SIZE + ALIAS_SIZE < ADDRESS_LIMIT {
                if reserve(low, LOW_SIZE, true) {
                    let a = align_up(low + LOW_SIZE, ALIAS_ALIGN);
                    if reserve(a, ALIAS_SIZE, true) {
                        alias = a;
                        break;
                    }
                    release(low);
                }
                low += 0x10_0000_0000;
            }
            if alias == 0 {
                return Err("memory: no free macOS stack, heap and alias block".into());
            }
            return Ok(Space::with(
                mods,
                Range {
                    base: low,
                    size: ADDRESS_LIMIT - low,
                },
                Range {
                    base: low + STACK_OFF,
                    size: STACK_SIZE,
                },
                Range {
                    base: low + HEAP_OFF,
                    size: HEAP_CAP,
                },
                Range {
                    base: alias,
                    size: ALIAS_SIZE,
                },
                kernel_base,
                LOW_SIZE,
            ));
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            let mut low = 0;
            let mut at = LOW_SEARCH_FROM;
            while at + LOW_SIZE <= mods.base && low == 0 {
                if reserve(at, LOW_SIZE, true) {
                    low = at;
                }
                at += GIB;
            }
            if low == 0 {
                return Err("memory: no free 8 GiB stack and heap block below the modules".into());
            }
            let mut alias = 0;
            let mut at = align_up(low + LOW_SIZE, ALIAS_ALIGN);
            while at + ALIAS_SIZE <= mods.base && alias == 0 {
                if reserve(at, ALIAS_SIZE, true) {
                    alias = at;
                }
                at += ALIAS_ALIGN;
            }
            if alias == 0 {
                return Err("memory: no free alias region below the modules".into());
            }
            Ok(Space::with(
                mods,
                Range {
                    base: low,
                    size: ADDRESS_LIMIT - low,
                },
                Range {
                    base: low + STACK_OFF,
                    size: STACK_SIZE,
                },
                Range {
                    base: low + HEAP_OFF,
                    size: HEAP_CAP,
                },
                Range {
                    base: alias,
                    size: ALIAS_SIZE,
                },
                kernel_base,
                LOW_SIZE,
            ))
        }
    }

    /// The space over regions already reserved.
    fn with(
        mods: Range,
        aslr: Range,
        stack: Range,
        heap: Range,
        alias: Range,
        kernel_base: u64,
        low_size: u64,
    ) -> Space {
        Space {
            modules: mods,
            aslr,
            stack,
            heap,
            alias,
            low_size,
            kernel: Range {
                base: kernel_base,
                size: KERNEL_SIZE,
            },
            pool: DEFAULT_POOL,
            pool_override: AtomicU64::new(0),
            phys_bytes: AtomicU64::new(0),
            map_limit: AtomicBool::new(false),
            lazy: AtomicBool::new(false),
            heap_end: AtomicU64::new(0),
            limit: ADDRESS_LIMIT,
            st: Mutex::new(State {
                heap_size: 0,
                kernel_top: kernel_base,
                stack_top: stack.base,
                regions: vec![],
                free_tls: vec![],
            }),
        }
    }

    /// A 32-bit (AArch32) process's space (A32-W5): guest addresses are host addresses in the low 4 GiB, every
    /// region at its fixed place (`translator::loader::layout::a32`, which W1's probe found free at process start):
    /// the code region holds the modules, the stack region the thread stacks, the kernel region the TLS pages and the
    /// host's own objects, the host-function window stays reserved only, the heap grows from its base. No alias
    /// region (address space type 2); the space ends at `limit`. The stack and heap regions are write-watched, as a
    /// 64-bit process's stack and heap block is (A32-W9: graphics finds the CPU's writes to the memory pools it
    /// mirrors from the write watch; without it every mirrored pool in the heap was compared whole with a snapshot at
    /// every sync, 36 ms a frame on NSMBU's world map).
    pub fn a32(
        code: Range,
        stack: Range,
        kernel: Range,
        hostfn: Range,
        heap: Range,
        limit: u64,
    ) -> Result<Space, String> {
        for (name, r, watch) in [
            ("code", code, false),
            ("stack", stack, true),
            ("kernel", kernel, false),
            ("host-function", hostfn, false),
            ("heap", heap, true),
        ] {
            if r.end() > 1 << 32 || !reserve(r.base, r.size, watch) {
                return Err(format!(
                    "memory: the 32-bit {name} region {:#x}+{:#x} is taken{}",
                    r.base,
                    r.size,
                    describe_taken(r.base)
                ));
            }
        }
        let mut s = Space::with(
            code,
            Range {
                base: code.base,
                size: limit - code.base,
            },
            stack,
            heap,
            Range::default(),
            kernel.base,
            0,
        );
        s.kernel = kernel;
        s.limit = limit;
        Ok(s)
    }

    /// Where the guest's address space ends (QueryMemory past it is Inaccessible; GetInfo's address space size).
    pub fn address_limit(&self) -> u64 {
        self.limit
    }

    /// Commits a module's image read-write (the loader copies and relocates it, then `protect_module`).
    pub fn map_module(&self, base: u64, size: u64) -> Result<(), String> {
        if base < self.modules.base || base + size > self.modules.end() {
            return Err(format!(
                "memory: module {base:#x}+{size:#x} outside the module window"
            ));
        }
        if !commit(base, size) {
            return Err(format!(
                "memory: commit of module {base:#x}+{size:#x} failed"
            ));
        }
        Ok(())
    }

    /// Final permissions of a module segment, recorded for QueryMemory.
    pub fn protect_segment(
        &self,
        base: u64,
        size: u64,
        state: u32,
        perm: u32,
    ) -> Result<(), String> {
        if size == 0 {
            return Ok(());
        }
        let p = if perm & 2 != 0 {
            Prot::ReadWrite
        } else {
            Prot::Read
        };
        if !protect(base, size, p) {
            return Err(format!("memory: protect {base:#x}+{size:#x} failed"));
        }
        let mut st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        st.regions.push(Region {
            r: Range { base, size },
            state,
            perm,
        });
        st.regions.sort_by_key(|r| r.r.base);
        Ok(())
    }

    /// The application pool now (the title's, once `set_pool` gave it).
    pub fn pool(&self) -> u64 {
        match self.pool_override.load(Ordering::Relaxed) {
            0 => self.pool,
            p => p,
        }
    }

    /// The title's application pool (its profile's `app_pool`).
    pub fn set_pool(&self, bytes: u64) {
        self.pool_override.store(bytes, Ordering::Relaxed);
    }

    /// Whether a map past the pool fails with ResultLimitReached.
    pub fn set_map_limit(&self, on: bool) {
        self.map_limit.store(on, Ordering::Relaxed);
    }

    /// Commit the heap at first touch instead of at SetHeapSize. Host code that hands guest heap memory to the OS
    /// (ReadFile into a guest buffer) must call `ensure_committed` first: the OS reports an uncommitted page as an
    /// error instead of faulting.
    pub fn set_lazy_heap(&self, on: bool) {
        self.lazy.store(on, Ordering::Relaxed);
    }

    /// Commits the heap pages of [a, a+n) that are not yet (lazy heap); other ranges are left alone.
    pub fn ensure_committed(&self, a: u64, n: u64) {
        if !self.lazy.load(Ordering::Relaxed) || n == 0 {
            return;
        }
        let (lo, hi) = (
            a.max(self.heap.base),
            (a + n).min(self.heap.base + self.heap_end.load(Ordering::Acquire)),
        );
        if lo < hi {
            let c0 = lo & !(LAZY_GRAIN - 1);
            commit(
                c0,
                align_up(hi, LAZY_GRAIN)
                    .min(self.heap.base + self.heap_end.load(Ordering::Acquire))
                    - c0,
            );
        }
    }

    /// The fault handler's question: `a` is an untouched page of a lazily committed heap; commits the 64 KiB
    /// around it. True: the access can be retried. The address is a host address (a fault report's); the backed
    /// 32-bit space's heap lives in the backing, so it is turned back into the guest address first (docs/43 R19).
    pub fn lazy_fault(&self, a: u64) -> bool {
        // a fault below the backing is a raw guest pointer: nothing the commit could do fixes it (a32::backable)
        if !crate::a32::backable(a) {
            return false;
        }
        let a = crate::a32::guest_of(a);
        if std::env::var_os("NXRT_LAZY_DEBUG").is_some() {
            eprintln!("[lazy] fault at guest {a:#x}, heap base {:#x} + {}, lazy {}", self.heap.base, self.heap_end.load(Ordering::Acquire), self.lazy.load(Ordering::Relaxed));
        }
        if !self.lazy.load(Ordering::Relaxed) {
            return false;
        }
        let end = self.heap.base + self.heap_end.load(Ordering::Acquire);
        if a < self.heap.base || a >= end {
            return false;
        }
        let c0 = a & !(LAZY_GRAIN - 1);
        commit(c0, (c0 + LAZY_GRAIN).min(end) - c0)
    }

    /// svcSetHeapSize: the heap grows and shrinks at its base in 2 MiB steps; returns the heap's address. The heap
    /// and the mapped physical memory share the pool.
    pub fn set_heap_size(&self, size: u64) -> Result<u64, u32> {
        let mut st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if size > self.heap.size || !size.is_multiple_of(0x20_0000) {
            return Err(R_INVALID_SIZE);
        }
        if size > st.heap_size && size + self.phys_bytes.load(Ordering::Relaxed) > self.pool() {
            return Err(R_LIMIT_REACHED);
        }
        let b = self.heap.base;
        let lazy = self.lazy.load(Ordering::Relaxed);
        if size > st.heap_size && !lazy && !commit(b + st.heap_size, size - st.heap_size) {
            crate::rt::fatal(&format!("memory: commit of the heap to {size:#x} failed"));
        }
        if size < st.heap_size && !decommit(b + size, st.heap_size - size) {
            crate::rt::fatal("memory: decommit of the heap failed");
        }
        st.heap_size = size;
        self.heap_end.store(size, Ordering::Release);
        Ok(b)
    }

    /// Committed bytes of the heap and of the alias region (physical memory maps), for the memory report.
    pub fn committed(&self) -> (u64, u64) {
        (
            Self::committed_in(self.heap.base, self.heap.size),
            Self::committed_in(self.alias.base, self.alias.size),
        )
    }

    /// The regions with their bounds and committed bytes, for the memory report: what a web build's single linear
    /// memory window would have to hold (docs/35 W0(d)).
    pub fn layout(&self) -> String {
        [
            ("modules", self.modules),
            ("aslr", self.aslr),
            ("stack", self.stack),
            ("heap", self.heap),
            ("alias", self.alias),
        ]
        .iter()
        .map(|(n, r)| {
            format!(
                "{n} {:#x}..{:#x} ({} MB, {} MB committed)",
                r.base,
                r.end(),
                r.size >> 20,
                Self::committed_in(r.base, r.size) >> 20
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
    }

    /// Committed bytes of [a, a+n).
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    fn committed_in(a: u64, n: u64) -> u64 {
        crate::sys::committed_in(a, n)
    }

    /// Committed bytes of [a, a+n).
    #[cfg(target_os = "emscripten")]
    fn committed_in(a: u64, n: u64) -> u64 {
        crate::web::committed_in(a, n)
    }

    /// Committed bytes of [a, a+n).
    #[cfg(windows)]
    fn committed_in(a: u64, n: u64) -> u64 {
        let mut total = 0;
        let mut p = a;
        while p < a + n {
            let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
            // SAFETY: a query of our own address space
            if unsafe {
                VirtualQuery(
                    p as *const _,
                    &mut mbi,
                    core::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            } == 0
            {
                break;
            }
            let end = (mbi.BaseAddress as u64 + mbi.RegionSize as u64).min(a + n);
            if mbi.State == MEM_COMMIT {
                total += end - p;
            }
            p = end;
        }
        total
    }

    /// svcMapPhysicalMemory / svcUnmapPhysicalMemory: pages of the alias region committed and released, counted
    /// against the pool with the heap. With the map limit on, a map that would take the pool past its size fails
    /// with ResultLimitReached: the SDK's allocator keeps freed pages mapped and maps more until a map fails; only
    /// then does it give its cached block back and try again (Pokemon Legends: Z-A, Ocarina of Time).
    pub fn map_physical(&self, a: u64, size: u64, map: bool) -> u32 {
        let al = self.alias;
        if size == 0 || (a | size) & (PAGE - 1) != 0 || a < al.base || a + size > al.end() {
            return R_INVALID_ADDRESS;
        }
        let _st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mapped = Self::committed_in(a, size);
        if map {
            let need = size - mapped;
            let used =
                self.heap_end.load(Ordering::Relaxed) + self.phys_bytes.load(Ordering::Relaxed);
            if need > 0 && used + need > self.pool() && self.map_limit.load(Ordering::Relaxed) {
                static SAID: AtomicU64 = AtomicU64::new(0);
                if SAID.fetch_add(1, Ordering::Relaxed) < 8 {
                    crate::rt::log(&format!(
                        "memory: MapPhysicalMemory +{} MB refused: {} MB mapped, the application pool ({} MB) is full (ResultLimitReached: the SDK gives its cached pages back and tries again)",
                        need >> 20,
                        self.phys_bytes.load(Ordering::Relaxed) >> 20,
                        self.pool() >> 20
                    ));
                }
                return R_LIMIT_REACHED;
            }
            if !commit(a, size) {
                crate::rt::fatal(&format!(
                    "memory: MapPhysicalMemory commit of {a:#x}+{size:#x} failed"
                ));
            }
            self.phys_bytes.fetch_add(need, Ordering::Relaxed);
        } else {
            decommit(a, size);
            self.phys_bytes.fetch_sub(
                mapped.min(self.phys_bytes.load(Ordering::Relaxed)),
                Ordering::Relaxed,
            );
        }
        R_OK
    }

    /// Bytes mapped with MapPhysicalMemory.
    pub fn physical_bytes(&self) -> u64 {
        self.phys_bytes.load(Ordering::Relaxed)
    }

    pub fn heap_size(&self) -> u64 {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .heap_size
    }

    /// A guest stack of `size` bytes in the stack region (the main thread's), committed. Returns its base.
    pub fn alloc_stack(&self, size: u64) -> Result<u64, String> {
        let size = align_up(size, PAGE);
        let mut st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let a = st.stack_top;
        if a + size > self.stack.end() {
            return Err("memory: the stack region is full".into());
        }
        if !commit(a, size) {
            return Err("memory: commit of a stack failed".into());
        }
        st.stack_top = a + size + PAGE; // an uncommitted guard page between stacks
        st.regions.push(Region {
            r: Range { base: a, size },
            state: ST_STACK,
            perm: PERM_RW,
        });
        st.regions.sort_by_key(|r| r.r.base);
        Ok(a)
    }

    /// Zeroed, committed memory in the kernel region (host objects the guest reads).
    pub fn kernel_alloc(&self, size: u64, align: u64) -> u64 {
        let mut st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let a = align_up(st.kernel_top, align.max(16));
        let end = a + size;
        if end > self.kernel.end() {
            crate::rt::fatal("memory: the kernel region is full");
        }
        let (c0, c1) = (st.kernel_top & !(PAGE - 1), align_up(end, PAGE));
        if !commit(c0, c1 - c0) {
            crate::rt::fatal("memory: kernel region commit failed");
        }
        st.kernel_top = end;
        a
    }

    /// A thread's 0x200-byte TLS region (TPIDRRO_EL0), zeroed; reused after `free_tls`.
    pub fn alloc_tls(&self) -> u64 {
        if let Some(a) = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .free_tls
            .pop()
        {
            // SAFETY: a region this space handed out, committed. `a` is the guest's address: on the backed 32-bit map
            // its bytes are in the backing (`a32::host_of`; written raw, the first thread created after another
            // had exited faulted at the 32-bit address — NSMBU at ~181 s, entering its first course, A32-TARGETS).
            unsafe { core::ptr::write_bytes(crate::a32::host_of(a) as *mut u8, 0, 0x200) };
            return a;
        }
        self.kernel_alloc(0x200, 0x200)
    }

    pub fn free_tls(&self, a: u64) {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .free_tls
            .push(a);
    }

    /// svcQueryMemory: the region holding `a`, from the runtime's own table (heap, stacks, module segments), free
    /// space between them clipped to the neighbours.
    pub fn query(&self, a: u64) -> MemoryInfo {
        let st = self
            .st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut regions = st.regions.clone();
        if st.heap_size > 0 {
            regions.push(Region {
                r: Range {
                    base: self.heap.base,
                    size: st.heap_size,
                },
                state: ST_NORMAL,
                perm: PERM_RW,
            });
        }
        regions.sort_by_key(|r| r.r.base);
        if let Some(r) = regions.iter().find(|r| r.r.contains(a)) {
            return MemoryInfo {
                addr: r.r.base,
                size: r.r.size,
                state: r.state,
                perm: r.perm,
                ..Default::default()
            };
        }
        let lo = regions
            .iter()
            .filter(|r| r.r.end() <= a)
            .map(|r| r.r.end())
            .max()
            .unwrap_or(0);
        let hi = regions
            .iter()
            .filter(|r| r.r.base > a)
            .map(|r| r.r.base)
            .min()
            .unwrap_or(u64::MAX);
        MemoryInfo {
            addr: lo,
            size: hi - lo,
            state: ST_FREE,
            perm: PERM_NONE,
            ..Default::default()
        }
    }

    /// svcGetInfo for the process memory ids.
    pub fn info(&self, id: u32) -> Option<u64> {
        let used = self.heap_size() + self.modules.size;
        Some(match id {
            2 => self.alias.base,
            3 => self.alias.size,
            4 => self.heap.base,
            5 => self.heap.size,
            6 | 21 => self.pool(),
            7 | 22 => used + self.physical_bytes(),
            12 => self.aslr.base,
            13 => self.aslr.size,
            14 => self.stack.base,
            15 => self.stack.size,
            16 | 17 => 0,
            _ => return None,
        })
    }

    /// Pages the CPU wrote in [addr, addr+n) since the last call (the range must lie in the stack+heap block or the
    /// alias region).
    pub fn written_pages(&self, addr: u64, n: u64) -> Option<Vec<u64>> {
        let low = Range {
            base: self.aslr.base,
            size: self.low_size,
        };
        let inside = |r: Range| addr >= r.base && addr + n <= r.end();
        if !inside(low) && !inside(self.alias) {
            return None;
        }
        written_pages(addr, n, true)
    }
}

pub fn align_up(v: u64, a: u64) -> u64 {
    (v + a - 1) & !(a - 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ios_pool_fits_heap_or_alias_and_leaves_host_calls_inside_probe() {
        use crate::ios_layout as ios;
        let pool = 0xcd50_0000;
        for vam in [false, true] {
            let mods = Range { base: ios::first(false), size: 0x382_0000 };
            let s = Space::ios_space(mods, pool, vam).unwrap();
            assert!((if vam { s.alias.size } else { s.heap.size }) >= pool);
            assert_eq!(s.stack.base, ios::low(false));
            assert_eq!(s.stack.end(), s.heap.base);
            assert_eq!(s.heap.end(), s.alias.base);
            assert_eq!(s.alias.end(), s.modules.base);
            assert_eq!(s.address_limit(), ios::kernel(false));
            assert_eq!(s.aslr.end(), s.address_limit());
            assert_eq!(s.kernel.base, s.address_limit());
        }
        assert!(ios_regions(9 * GIB, false).is_err());
        assert_eq!(ios::low(false), 12 * GIB);
        for sim in [false, true] {
            let whole = ios_window(sim);
            assert_eq!(whole.end(), ios::kernel(sim) + KERNEL_SIZE + crate::hostfn::HOSTFN_SIZE);
            assert!(whole.size <= 5 * GIB);
        }
    }
    use super::*;

    /// WEB-W10-MK8D: the compact block below the modules keeps its size; a title without virtual address memory gets
    /// a heap region of its pool (Mario Kart 8 Deluxe's 0xc1c00000 heap fits), one with it keeps the big alias region
    /// (Anime Girls); `NXRT_COMPACT_ALIAS_MB` still names the alias outright.
    #[test]
    fn compact_block_split_by_virtual_address_memory() {
        let web = 6144 << 20;
        let (heap, alias) = compact_regions(0xcd50_0000, false, None, web);
        assert_eq!(heap, 0xd000_0000);
        assert!(heap >= 0xc1c0_0000);
        assert_eq!(heap + alias, COMPACT_HEAP + web);
        assert_eq!(
            compact_regions(0xcd50_0000, true, None, web),
            (COMPACT_HEAP, web)
        );
        assert_eq!(compact_regions(0, false, None, web), (COMPACT_HEAP, web));
        assert_eq!(
            compact_regions(0xcd50_0000, true, Some(1 << 30), web),
            (COMPACT_HEAP, 1 << 30)
        );
        // a pool larger than the block: the heap takes all but the least alias
        let (heap, alias) = compact_regions(9 << 30, false, None, 2304 << 20);
        assert_eq!(
            (heap, alias),
            ((2304 << 20) + COMPACT_HEAP - (256 << 20), 256 << 20)
        );
    }

    /// macOS: the kernel region and the host-function window are where the system keeps nothing. 448 GiB..512 GiB is
    /// libmalloc's (a 24 GiB reservation at a random place there at every start, SONIC-P1: the kernel region at
    /// 508 GiB was under it in about one start in eight), 64 GiB..448 GiB the GPU carve-out; they sit together right
    /// under the stack, heap and alias block, above any module window.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn macos_fixed_regions_are_outside_the_system_allocators_window() {
        use crate::hostfn::{HOSTFN_BASE, HOSTFN_SIZE};
        assert_eq!(HOSTFN_BASE, KERNEL_BASE + KERNEL_SIZE);
        let (lo, hi) = (KERNEL_BASE, HOSTFN_BASE + HOSTFN_SIZE);
        assert!(lo >= 512 * GIB, "{lo:#x}: below 512 GiB is the system's");
        assert!(
            hi <= MACOS_LOW_FROM,
            "{hi:#x}: inside the stack and heap block"
        );
        assert!(hi <= ADDRESS_LIMIT);
    }

    /// macOS: both fixed regions can be reserved in this process whatever the system allocator chose at its start
    /// (at 508 GiB this failed in about one process in eight).
    #[cfg(target_vendor = "apple")]
    #[test]
    fn macos_fixed_regions_are_free() {
        use crate::hostfn::{HOSTFN_BASE, HOSTFN_SIZE};
        assert!(
            reserve(KERNEL_BASE, KERNEL_SIZE, false),
            "the kernel region{}",
            describe_taken(KERNEL_BASE)
        );
        assert!(
            reserve(HOSTFN_BASE, HOSTFN_SIZE, false),
            "the host-function window{}",
            describe_taken(HOSTFN_BASE)
        );
        release(HOSTFN_BASE);
        release(KERNEL_BASE);
    }

    /// macOS: a "taken" error names a mapping this layer did not make (the allocator's reservation, which the
    /// reservation table does not know and `vmmap` does not list), with its range and its access.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_foreign_mapping_is_named() {
        let n = 1usize << 20;
        // SAFETY: an anonymous mapping of the test's own, made past this layer
        let p = unsafe {
            libc::mmap(
                core::ptr::null_mut(),
                n,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_ne!(p, libc::MAP_FAILED);
        let a = p as u64;
        assert!(!reserve(a, n as u64, false), "taken");
        let d = describe_taken(a);
        assert!(d.contains("a mapping this runtime did not make"), "{d}");
        assert!(d.contains("no access"), "{d}");
        // (the kernel may have joined it to a neighbour: the mapping it names holds the address)
        let (base, size, prot, _) = crate::sys::kernel_region(a, n as u64).unwrap();
        assert!(base <= a && a < base + size && prot == 0);
        // SAFETY: the mapping made above
        unsafe { libc::munmap(p, n) };
        // this layer's own reservation is still described from its table
        let own = reserve_anywhere(n as u64, false).unwrap();
        assert!(describe_taken(own).contains("reserved, no access"));
        release(own);
    }

    /// A fixed region claimed early (`claim_fixed`) is the space's to take, once; anyone else finds it taken, and the
    /// error says what holds it.
    #[test]
    fn early_claims_are_taken_over() {
        let n = 1 << 20;
        let a = reserve_anywhere(n, false).unwrap();
        EARLY.lock().unwrap().push((a, n));
        assert!(!reserve(a, n, false), "taken for everyone else");
        assert!(reserve_fixed(a, n), "the space takes its own claim over");
        assert!(!reserve_fixed(a, n), "once");
        #[cfg(windows)]
        assert!(
            describe_taken(a).contains("reserved private allocation"),
            "{}",
            describe_taken(a)
        );
    }

    /// A 32-bit space's stack and heap regions are write-watched (graphics finds the CPU's writes to mirrored pools
    /// from it), its code region is not (A32-W9).
    #[cfg(windows)]
    #[test]
    fn a32_stack_and_heap_are_write_watched() {
        const M: u64 = 1 << 20;
        // five 1 MiB regions somewhere free below 2 GiB
        let at = (1..0x7f_u64)
            .rev()
            .map(|k| k << 24)
            .find(|&at| {
                let free = reserve(at, 5 * M, false);
                if free {
                    release(at);
                }
                free
            })
            .expect("5 MiB free below 2 GiB");
        let r = |k: u64| Range {
            base: at + k * M,
            size: M,
        };
        let s = Space::a32(r(0), r(1), r(2), r(3), r(4), at + 5 * M).unwrap();
        for (region, watched) in [(r(0), false), (r(1), true), (r(4), true)] {
            assert!(commit(region.base, PAGE));
            let _ = written_pages(region.base, PAGE, true);
            unsafe { (region.base as *mut u8).write_volatile(1) };
            let seen = written_pages(region.base, PAGE, true);
            assert_eq!(seen.is_some(), watched, "region {:#x}", region.base);
            if watched {
                assert_eq!(seen.unwrap(), [region.base]);
            }
        }
        drop(s);
        for k in 0..5 {
            release(at + k * M);
        }
    }

    #[test]
    fn memory_info_is_horizons() {
        assert_eq!(core::mem::size_of::<MemoryInfo>(), 0x28);
        assert_eq!(core::mem::offset_of!(MemoryInfo, state), 0x10);
        assert_eq!(core::mem::offset_of!(MemoryInfo, perm), 0x18);
    }

    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn write_watch_reports_exactly_the_written_pages() {
        let n = 64 * PAGE;
        let a = reserve_anywhere(n, true).unwrap();
        assert!(commit(a, n));
        assert_eq!(written_pages(a, n, true).unwrap(), Vec::<u64>::new());
        for p in [3u64, 7, 8, 40] {
            unsafe { *((a + p * PAGE + 123) as *mut u8) = 1 };
        }
        let _ = unsafe { *((a + 9 * PAGE) as *const u8) }; // a read is no write
        let got = written_pages(a, n, true).unwrap();
        assert_eq!(got, [3u64, 7, 8, 40].map(|p| a + p * PAGE));
        assert_eq!(
            written_pages(a, n, true).unwrap(),
            Vec::<u64>::new(),
            "reset"
        );
        assert!(decommit(a, n));
        assert!(commit(a, PAGE));
        assert_eq!(
            unsafe { *((a + 123) as *const u8) },
            0,
            "decommitted pages come back zeroed"
        );
        release(a);
    }

    // (Apple's write watch is page protection: its tests are in `macos.rs`.)

    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn space_layout_heap_query_info() {
        let _space = crate::SPACE_TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // A module window and kernel region of the test's own, high in the 39-bit space.
        let mods = Range {
            base: if cfg!(target_vendor = "apple") {
                0x70_3000_0000
            } else {
                0x7C_0000_0000
            },
            size: 0x30_0000,
        };
        let kernel = if cfg!(target_vendor = "apple") {
            0x70_A000_0000
        } else {
            0x7D_0000_0000
        };
        let s = Space::new(mods, kernel, false).expect("reservation below 2^39");
        assert!(s.stack.end() <= s.heap.base && s.heap.end() <= s.aslr.base + LOW_SIZE);
        assert!(s.alias.base >= s.aslr.base + LOW_SIZE && s.alias.end() <= mods.base);
        assert!(s.alias.end() <= ADDRESS_LIMIT);

        s.map_module(mods.base, 0x3000).unwrap();
        unsafe { *((mods.base + 0x2000) as *mut u64) = 5 };
        s.protect_segment(mods.base, 0x1000, ST_CODE, PERM_RX)
            .unwrap();
        s.protect_segment(mods.base + 0x1000, 0x2000, ST_CODEDATA, PERM_RW)
            .unwrap();
        assert!(readable(mods.base, 0x3000));
        let q = s.query(mods.base + 0x10);
        assert_eq!(
            (q.addr, q.size, q.state, q.perm),
            (mods.base, 0x1000, ST_CODE, PERM_RX)
        );
        let q = s.query(mods.base + 0x5000);
        assert_eq!((q.addr, q.state), (mods.base + 0x3000, ST_FREE));

        assert_eq!(s.set_heap_size(0x1234), Err(R_INVALID_SIZE));
        let h = s.set_heap_size(0x40_0000).unwrap();
        assert_eq!(h, s.heap.base);
        unsafe { *((h + 0x3F_FFF8) as *mut u64) = 7 };
        let q = s.query(h + 0x100);
        assert_eq!((q.addr, q.size, q.state), (h, 0x40_0000, ST_NORMAL));
        let w = s.written_pages(h, 0x40_0000).unwrap();
        assert_eq!(w, vec![h + 0x3F_F000]);
        s.set_heap_size(0x20_0000).unwrap();
        assert!(!readable(h + 0x20_0000, 8), "shrunk heap is decommitted");
        assert_eq!(s.info(4), Some(s.heap.base));
        assert_eq!(s.info(14), Some(s.stack.base));

        let st = s.alloc_stack(0x10000).unwrap();
        assert!(s.stack.contains(st));
        assert_eq!(s.query(st + 0x8000).state, ST_STACK);
        let t1 = s.alloc_tls();
        let t2 = s.alloc_tls();
        assert_eq!(t2 - t1, 0x200);
        unsafe { *(t1 as *mut u64) = 9 };
        s.free_tls(t1);
        assert_eq!(s.alloc_tls(), t1);
        assert_eq!(
            unsafe { *(t1 as *const u64) },
            0,
            "a reused TLS region is zeroed"
        );
    }
}
