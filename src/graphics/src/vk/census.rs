//! A census of the process's committed memory by owner (HOOKSHOT-EXEC OOT-MEM2, docs/38 H-08;
//! `NXGFX_MEM_CENSUS=<seconds>`: a line every that many seconds, off by default).
//!
//! The memory line names private bytes and the allocator's blocks, and OOT-MEM's image census names images, scratch
//! and staging; the rest of OoT's ~27 GB had no owner. Here every committed region of the address space
//! (`VirtualQuery`) gets one:
//!
//! - the guest window, by region (modules, aslr, stack, heap, alias, kernel; guest addresses are host addresses);
//! - this layer's host-visible Vulkan blocks (`note_block` / `drop_block` from `Gpu::buffer` / `free_buffer`);
//! - the Win32 heaps (the process heap, which Rust's allocator uses, apart from the others), from `HeapWalk`: their
//!   segments and their large blocks;
//! - thread stacks (an allocation holding a guard page);
//! - DLL / EXE images and mapped views (not charged to private bytes unless written);
//! - anything else private: the driver's and other code's own allocations, the largest named by address.
//!
//! The line ends with the reconciliation: private regions found against the process's private bytes. What is
//! charged with no region (a driver's charge for memory it never maps here) is that difference.
//!
//! Its own thread, so a long walk never stalls a frame; the heap walk holds each heap's lock while it runs, and the
//! line gives the walk's time.

use std::collections::HashMap;
use std::sync::Mutex;

/// Live allocations in each mapped Vulkan block, by the block's mapped base.
static BLOCKS: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);

/// A host-visible allocation at `ptr`, `offset` bytes into its block.
pub fn note_block(ptr: *mut u8, offset: u64) {
    let base = (ptr as usize).wrapping_sub(offset as usize);
    let mut b = BLOCKS.lock().unwrap();
    *b.get_or_insert_with(HashMap::new).entry(base).or_insert(0) += 1;
}

/// The allocation `note_block` named is freed.
pub fn drop_block(ptr: *mut u8, offset: u64) {
    let base = (ptr as usize).wrapping_sub(offset as usize);
    let mut b = BLOCKS.lock().unwrap();
    if let Some(m) = b.as_mut() {
        if let Some(n) = m.get_mut(&base) {
            *n -= 1;
            if *n == 0 {
                m.remove(&base);
            }
        }
    }
}

fn block_bases() -> Vec<usize> {
    BLOCKS
        .lock()
        .unwrap()
        .as_ref()
        .map(|m| m.keys().copied().collect())
        .unwrap_or_default()
}

/// Starts the census thread when `NXGFX_MEM_CENSUS` names an interval.
pub fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let secs: u64 = std::env::var("NXGFX_MEM_CENSUS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if secs == 0 {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("vk mem census".into())
            .spawn(move || {
                #[cfg(windows)]
                if let Some(l) = probe_device_local() {
                    crate::vklog!("{l}");
                }
                // (MEM3) between lines, private bytes every 250 ms: a new high 512 MB over the last one logged gets the
                // memory line there (the allocator's blocks by name at a peak a line every `secs` misses)
                #[cfg(windows)]
                let mut high = win::charged();
                loop {
                    let t = std::time::Instant::now();
                    while t.elapsed().as_secs() < secs {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        #[cfg(windows)]
                        {
                            let p = win::charged();
                            if p > high + (512 << 20) {
                                high = p;
                                crate::vklog!("memory census, a new high: {}", super::perf::memory_line());
                            }
                        }
                    }
                    crate::vklog!("{}", line());
                }
            });
    });
}

/// Whether device-local memory is charged to this process's private bytes on this driver, measured once: 256 MB of a
/// device-local, not host-visible type allocated and freed, the private bytes and the census's private regions read
/// around it.
#[cfg(windows)]
fn probe_device_local() -> Option<String> {
    use ash::vk;
    let g = super::Gpu::try_get()?;
    let mp = &g.d.mem_props;
    let ty = (0..mp.memory_type_count).find(|&i| {
        let f = mp.memory_types[i as usize].property_flags;
        f.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL) && !f.contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
    })?;
    const N: u64 = 256 << 20;
    let before = win::take(&[], &[]);
    let ai = vk::MemoryAllocateInfo::default().allocation_size(N).memory_type_index(ty);
    let m = unsafe { g.dev().allocate_memory(&ai, None) }.ok()?;
    let after = win::take(&[], &[]);
    unsafe { g.dev().free_memory(m, None) };
    let freed = win::take(&[], &[]);
    let d = |a: u64, b: u64| (a as i64 - b as i64) >> 20;
    Some(format!(
        "memory census probe: a {} MB device-local allocation (type {ty}) moved private bytes by {} MB and private regions by {} MB; freed, by {} / {} MB",
        N >> 20,
        d(after.charged, before.charged),
        d(after.private_found(), before.private_found()),
        d(freed.charged, after.charged),
        d(freed.private_found(), after.private_found()),
    ))
}

/// The guest window's regions (empty before the process starts, and in tests).
fn guest_ranges() -> Vec<(&'static str, u64, u64)> {
    let Some(k) = nxrt::kernel::try_get() else {
        return Vec::new();
    };
    let s = k.space;
    // the regions inside aslr first: a byte goes to the first region holding it
    [
        ("modules", s.modules),
        ("stack", s.stack),
        ("heap", s.heap),
        ("alias", s.alias),
        ("kernel", s.kernel),
        ("aslr (other)", s.aslr),
    ]
    .iter()
    .map(|(n, r)| (*n, r.base, r.end()))
    .collect()
}

/// One census line.
pub fn line() -> String {
    #[cfg(windows)]
    {
        let t0 = std::time::Instant::now();
        let mut c = win::take(&guest_ranges(), &block_bases());
        if let Some(g) = super::Gpu::try_get() {
            c.vk_reserved = g.alloc.lock().unwrap().generate_report().total_reserved_bytes;
        }
        let mut l = c.line(t0.elapsed().as_secs_f64() * 1e3);
        if super::vmstacks::on() {
            let by = win::by_stack(&c.other_all, 4);
            let parts: Vec<String> = by
                .iter()
                .take(16)
                .map(|(o, n, b)| format!("{} MB x{n}: {o}", b >> 20))
                .collect();
            l.push_str(&format!("; other private by commit stack: {}", parts.join(" | ")));
            let heap: Vec<String> = win::by_stack(&c.heap_all, 8)
                .iter()
                .take(12)
                .map(|(o, n, b)| format!("{} MB x{n}: {o}", b >> 20))
                .collect();
            l.push_str(&format!("; process heap by commit stack: {}", heap.join(" | ")));
        }
        l
    }
    #[cfg(not(windows))]
    {
        String::from("memory census: Windows only")
    }
}

/// The census's sums, in bytes.
#[derive(Default, Debug)]
pub struct Census {
    /// committed private bytes by owner
    pub owners: Vec<(String, u64)>,
    /// the largest private allocations with no owner: (allocation base, committed bytes)
    pub other_top: Vec<(u64, u64)>,
    /// every private allocation with no owner, largest first
    pub other_all: Vec<(u64, u64)>,
    /// the process heap's allocations (segments and large blocks)
    pub heap_all: Vec<(u64, u64)>,
    /// the allocations with no owner by committed size: (size class in MB, a power of two; count; bytes)
    pub other_sizes: Vec<(u64, u64, u64)>,
    /// the Vulkan allocator's blocks, all heaps (set by `line`; device-local blocks have no address here)
    pub vk_reserved: u64,
    pub image: u64,
    pub mapped: u64,
    /// the process's private bytes (its commit charge)
    pub charged: u64,
    pub heap_walk_ms: f64,
}

impl Census {
    pub fn private_found(&self) -> u64 {
        self.owners.iter().map(|o| o.1).sum()
    }

    pub fn owner(&self, name: &str) -> u64 {
        self.owners.iter().find(|o| o.0 == name).map(|o| o.1).unwrap_or(0)
    }

    fn line(&self, ms: f64) -> String {
        let mb = |b: u64| b >> 20;
        let owners: Vec<String> = self
            .owners
            .iter()
            .filter(|o| o.1 >= 1 << 20)
            .map(|(n, b)| format!("{n} {}", mb(*b)))
            .collect();
        let top: Vec<String> = self
            .other_top
            .iter()
            .map(|(a, b)| format!("{a:#x} {}", mb(*b)))
            .collect();
        let found = self.private_found();
        let sizes: Vec<String> = self
            .other_sizes
            .iter()
            .map(|(c, n, b)| format!("{c}+ MB x{n} = {}", mb(*b)))
            .collect();
        format!(
            "memory census (MB): private regions {} of {} charged ({} charged with no region here); by owner: {}; largest other: {}; other by size: {}; the Vulkan allocator's blocks {} ({} of them device-local, not mapped here); not private: images {}, mapped views {}; {:.1} ms ({:.1} heap walk)",
            mb(found),
            mb(self.charged),
            (self.charged as i64 - found as i64) >> 20,
            owners.join(", "),
            top.join(", "),
            sizes.join(", "),
            mb(self.vk_reserved),
            mb(self.vk_reserved.saturating_sub(self.owner("vulkan host-visible blocks"))),
            mb(self.image),
            mb(self.mapped),
            ms,
            self.heap_walk_ms
        )
    }
}

#[cfg(windows)]
mod win {
    use super::Census;
    use std::collections::{HashMap, HashSet};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Memory::{
        GetProcessHeap, HeapLock, HeapUnlock, HeapWalk, VirtualQuery,
        MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, PAGE_EXECUTE_READWRITE,
        PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY,
        PROCESS_HEAP_ENTRY,
    };

    // (Win32 SystemServices, not in this crate's windows-sys features)
    const PROCESS_HEAP_REGION: u16 = 1;
    const PROCESS_HEAP_ENTRY_BUSY: u16 = 4;
    /// Busy heap blocks this large are looked up as allocations of their own (the heap's large blocks).
    const LARGE_BLOCK: u32 = 256 << 10;

    fn query(a: u64) -> Option<MEMORY_BASIC_INFORMATION> {
        let mut m: MEMORY_BASIC_INFORMATION = unsafe { core::mem::zeroed() };
        // SAFETY: a query of our own address space
        let n = unsafe {
            VirtualQuery(a as *const _, &mut m, core::mem::size_of::<MEMORY_BASIC_INFORMATION>())
        };
        (n != 0).then_some(m)
    }

    /// The heaps' allocations (by allocation base), the process heap's apart: (process heap's, others').
    /// (MEM3) Only the process heap is walked: another heap can be destroyed between `GetProcessHeaps` and `HeapLock`
    /// (Mario Kart World's census thread died in `RtlLockHeap` on a freed heap, `20261129-064334-m3-final-mkwstill`,
    /// access violation at 28 s); the process heap lives as long as the process. Other heaps' memory counts as "other
    /// private".
    fn heap_bases() -> (HashSet<u64>, HashSet<u64>) {
        let main = unsafe { GetProcessHeap() };
        let hs: Vec<HANDLE> = vec![main];
        let (mut mine, mut others) = (HashSet::new(), HashSet::new());
        for h in hs {
            let set = if h == main { &mut mine } else { &mut others };
            let mut addrs: Vec<u64> = Vec::new();
            // SAFETY: walking a heap of this process under its lock
            unsafe {
                if HeapLock(h) == 0 {
                    continue;
                }
                let mut e: PROCESS_HEAP_ENTRY = core::mem::zeroed();
                while HeapWalk(h, &mut e) != 0 {
                    if e.wFlags & PROCESS_HEAP_REGION != 0
                        || (e.wFlags & PROCESS_HEAP_ENTRY_BUSY != 0 && e.cbData >= LARGE_BLOCK)
                    {
                        addrs.push(e.lpData as u64);
                    }
                }
                HeapUnlock(h);
            }
            for a in addrs {
                if let Some(m) = query(a) {
                    set.insert(m.AllocationBase as u64);
                }
            }
        }
        (mine, others)
    }

    /// Committed bytes of the process charged to it (`PrivateUsage`).
    pub(super) fn charged() -> u64 {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { core::mem::zeroed() };
        c.cb = core::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) };
        if ok != 0 {
            c.PrivateUsage as u64
        } else {
            0
        }
    }

    /// Bytes of [lo, hi) in the guest's regions, each byte added to the first region of `guest` holding it.
    pub(super) fn claim_guest(guest: &[(&'static str, u64, u64)], lo: u64, hi: u64, sums: &mut [u64]) -> u64 {
        let mut claimed: Vec<(u64, u64)> = Vec::new();
        let mut total = 0;
        for (i, (_, glo, ghi)) in guest.iter().enumerate() {
            let (s, e) = (lo.max(*glo), hi.min(*ghi));
            if e <= s {
                continue;
            }
            // [s, e) less what earlier regions took
            let mut pieces = vec![(s, e)];
            for &(cs, ce) in &claimed {
                pieces = pieces
                    .into_iter()
                    .flat_map(|(ps, pe)| {
                        let mut out = Vec::new();
                        if cs >= pe || ce <= ps {
                            out.push((ps, pe));
                        } else {
                            if ps < cs {
                                out.push((ps, cs));
                            }
                            if ce < pe {
                                out.push((ce, pe));
                            }
                        }
                        out
                    })
                    .collect();
            }
            let n: u64 = pieces.iter().map(|p| p.1 - p.0).sum();
            sums[i] += n;
            total += n;
            claimed.push((s, e));
        }
        total
    }

    /// The allocations `other` (base, bytes) grouped by the stack of the newest commit recorded inside each
    /// (`vmstacks`): (owner, allocations, bytes), largest first; "(no stack)" for those with none.
    pub fn by_stack(other: &[(u64, u64)], frames: usize) -> Vec<(String, u64, u64)> {
        let mut newest: HashMap<u64, Vec<u64>> = HashMap::new();
        for (base, _, frames) in super::super::vmstacks::entries() {
            if let Some(m) = query(base) {
                if m.State == MEM_COMMIT {
                    newest.insert(m.AllocationBase as u64, frames);
                }
            }
        }
        let mut by: HashMap<String, (u64, u64)> = HashMap::new();
        for &(al, b) in other {
            let o = match newest.get(&al) {
                Some(f) => super::super::vmstacks::owner_of(f, frames),
                None => "(no stack)".to_string(),
            };
            let e = by.entry(o).or_default();
            e.0 += 1;
            e.1 += b;
        }
        let mut v: Vec<(String, u64, u64)> = by.into_iter().map(|(o, (n, b))| (o, n, b)).collect();
        v.sort_by(|x, y| y.2.cmp(&x.2));
        v
    }

    pub fn take(guest: &[(&'static str, u64, u64)], blocks: &[usize]) -> Census {
        let t0 = std::time::Instant::now();
        let (heap_main, heap_other) = heap_bases();
        let heap_walk_ms = t0.elapsed().as_secs_f64() * 1e3;
        let block_alloc: HashSet<u64> = blocks
            .iter()
            .filter_map(|&b| query(b as u64).map(|m| m.AllocationBase as u64))
            .collect();

        // one pass over the address space: committed private bytes by allocation, and which allocations hold a guard
        let mut by_alloc: HashMap<u64, u64> = HashMap::new();
        let mut guarded: HashSet<u64> = HashSet::new();
        let mut guest_sums: Vec<u64> = vec![0; guest.len()];
        let (mut image, mut mapped, mut writable_views) = (0u64, 0u64, 0u64);
        let mut a: u64 = 0x10000;
        while let Some(m) = query(a) {
            let base = m.BaseAddress as u64;
            let size = m.RegionSize as u64;
            if size == 0 {
                break;
            }
            if m.State == MEM_COMMIT {
                // writable or copy-on-write pages of images and views are charged to the process
                let charged_view = m.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0;
                if m.Type == MEM_IMAGE || m.Type == MEM_MAPPED {
                    if m.Type == MEM_IMAGE {
                        image += size;
                    } else {
                        mapped += size;
                    }
                    if charged_view && !(m.Type == MEM_MAPPED && m.Protect & (PAGE_WRITECOPY | PAGE_EXECUTE_WRITECOPY) == 0) {
                        writable_views += size;
                    }
                } else if m.Type == MEM_PRIVATE {
                    if m.Protect & PAGE_GUARD != 0 {
                        guarded.insert(m.AllocationBase as u64);
                    }
                    // the guest's regions are split exactly at their bounds (a region may hold several allocations);
                    // they may nest (Horizon's aslr region holds the heap, alias and stack), so each byte goes to
                    // the first region of `guest` holding it
                    let left = size - claim_guest(guest, base, base + size, &mut guest_sums);
                    if left > 0 {
                        *by_alloc.entry(m.AllocationBase as u64).or_insert(0) += left;
                    }
                }
            }
            a = base + size;
        }

        let mut owners: Vec<(String, u64)> = guest
            .iter()
            .zip(&guest_sums)
            .map(|((n, _, _), s)| (format!("guest {n}"), *s))
            .collect();
        let (mut vkb, mut hm, mut ho, mut stacks, mut other) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut other_top: Vec<(u64, u64)> = Vec::new();
        let mut heap_all: Vec<(u64, u64)> = Vec::new();
        for (al, b) in by_alloc {
            if block_alloc.contains(&al) {
                vkb += b;
            } else if heap_main.contains(&al) {
                hm += b;
                heap_all.push((al, b));
            } else if heap_other.contains(&al) {
                ho += b;
            } else if guarded.contains(&al) {
                stacks += b;
            } else {
                other += b;
                other_top.push((al, b));
            }
        }
        let mut classes: std::collections::BTreeMap<u64, (u64, u64)> = Default::default();
        for &(_, b) in &other_top {
            let mb = (b >> 20).max(1);
            let e = classes.entry(1 << (63 - mb.leading_zeros())).or_default();
            e.0 += 1;
            e.1 += b;
        }
        let other_sizes: Vec<(u64, u64, u64)> = classes.into_iter().rev().map(|(c, (n, b))| (c, n, b)).collect();
        other_top.sort_by(|x, y| y.1.cmp(&x.1));
        let other_all = other_top.clone();
        other_top.truncate(6);
        owners.push(("vulkan host-visible blocks".into(), vkb));
        owners.push(("process heap".into(), hm));
        owners.push(("other heaps".into(), ho));
        owners.push(("thread stacks".into(), stacks));
        owners.push(("other private".into(), other));
        owners.push(("dll/exe and view data (writable)".into(), writable_views));
        Census {
            owners,
            other_top,
            other_all,
            heap_all,
            other_sizes,
            vk_reserved: 0,
            image,
            mapped,
            charged: charged(),
            heap_walk_ms,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::System::Memory::{
        VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    };

    const MB: u64 = 1 << 20;

    /// Nested guest regions count each byte once, for the first region that holds it.
    #[test]
    fn nested_guest_regions_count_each_byte_once() {
        let g = [("heap", 100, 200), ("alias", 300, 400), ("aslr (other)", 0, 1000)];
        let mut s = [0u64; 3];
        // a piece over the heap's end, the gap, and the alias
        assert_eq!(super::win::claim_guest(&g, 150, 350, &mut s), 200);
        assert_eq!(s, [50, 50, 100]);
        // a piece partly outside every region
        assert_eq!(super::win::claim_guest(&g, 900, 1100, &mut s), 100);
        assert_eq!(s, [50, 50, 200]);
    }

    /// Every owner is found where it is: a region given as the guest's, a block noted as Vulkan's, a large heap block,
    /// and a plain VirtualAlloc left as "other"; and the private regions found add up to the private bytes charged.
    #[test]
    fn each_owner_is_found_and_the_census_adds_up() {
        let alloc = |n: u64| unsafe {
            VirtualAlloc(core::ptr::null(), n as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) as u64
        };
        let guest = alloc(48 * MB);
        let block = alloc(40 * MB);
        let other = alloc(56 * MB);
        assert!(guest != 0 && block != 0 && other != 0);
        // touch nothing: committed is what counts
        let heap: Vec<u8> = std::hint::black_box(vec![1u8; 36 * MB as usize]);
        super::note_block((block + 4096) as *mut u8, 4096);

        let c = super::win::take(&[("heap", guest, guest + 48 * MB)], &super::block_bases());
        assert_eq!(c.owner("guest heap"), 48 * MB);
        assert!(c.owner("vulkan host-visible blocks") >= 40 * MB);
        assert!(c.owner("process heap") >= 36 * MB, "{c:?}");
        assert!(c.other_top.iter().any(|&(a, b)| a == other && b == 56 * MB), "{c:?}");
        // the regions found are the charge, within a few percent (other threads of the test run allocate meanwhile)
        let (f, ch) = (c.private_found() as f64, c.charged as f64);
        assert!((f - ch).abs() / ch < 0.05, "found {f} charged {ch}");

        super::drop_block((block + 4096) as *mut u8, 4096);
        assert!(super::block_bases().is_empty() || !super::block_bases().contains(&(block as usize)));
        drop(heap);
        for p in [guest, block, other] {
            unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
        }
    }
}
