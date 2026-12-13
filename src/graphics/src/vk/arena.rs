//! (MEM7) Device memory of the images the pool release may let go, kept apart so that what it releases goes back.
//!
//! The release (`poolreads`, `NXGFX_POOL_RELEASE=1`) frees images no shader read for a minute, but in the shared
//! allocator their space stayed inside 256 MB blocks that other images still held: the driver charges a whole block
//! while one allocation in it lives, and Ocarina of Time kept ~2.3 GB of the 2.7 GB it released that way
//! (`20261129-172650-m6-release4-oot`). Smaller blocks for everything were slower (64 MB: four times the device
//! allocations at the house's texture burst, `oot-saved` 47.2 / 13.9), and one allocation per small image costs the
//! driver's overhead per allocation (MEM3).
//!
//! So the images the release can let go (made for a shader that indexes the pool, filled by the CPU) are placed in
//! arenas: each its own `gpu_allocator::Allocator` that takes allocations until it holds one 256 MB block's worth,
//! then is sealed and the next one opened. A sealed arena whose last allocation is freed is dropped with its block:
//! the memory goes back to the driver. A sealed arena with little left in it is emptied by moving its live images
//! into the open arena (`image::compact_arenas`, a GPU copy), so a few survivors do not hold a whole block.

use ash::vk;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme, Allocator, AllocatorCreateDesc};
use gpu_allocator::MemoryLocation;
use std::collections::HashMap;
use std::sync::Mutex;

/// The bytes an arena takes before it is sealed (one device block of the shared allocator's size).
pub const ARENA_BYTES: u64 = 256 << 20;

/// An arena is emptied (its images moved) once what lives in it is under this share of `ARENA_BYTES`, in percent.
pub const SPARSE_PCT: u64 = 40;

/// The bookkeeping of one arena, apart from its allocator (unit-testable).
#[derive(Default, Debug, Clone)]
pub struct Book {
    /// bytes and allocations live in it
    pub live: u64,
    pub n: u64,
    /// no more allocations go in
    pub sealed: bool,
    /// its device memory blocks (raw handles)
    pub mems: Vec<u64>,
    /// its images are not looked at for a move before this frame (`sparse_blocks`, `defer`)
    pub not_before: u64,
}

impl Book {
    /// Whether an allocation of `size` bytes still goes in (an empty arena takes anything).
    pub fn fits(&self, size: u64) -> bool {
        !self.sealed && (self.n == 0 || self.live + size <= ARENA_BYTES)
    }
    /// Whether it is sealed and so sparse that its images are moved out.
    pub fn sparse(&self) -> bool {
        self.sealed && self.n > 0 && self.live * 100 < ARENA_BYTES * SPARSE_PCT
    }
}

struct Arena {
    alloc: Allocator,
    book: Book,
}

#[derive(Default)]
struct Arenas {
    list: Vec<Option<Arena>>,
    /// memory block (raw) -> arena index
    by_mem: HashMap<u64, usize>,
    /// the open arena per memory-type mask of the requirements
    open: HashMap<u32, usize>,
    /// arenas dropped and their bytes given back, images moved and their bytes
    dropped: u64,
    moved: u64,
    moved_bytes: u64,
}

static ARENAS: Mutex<Option<Arenas>> = Mutex::new(None);

thread_local! {
    /// Set while this thread makes images the release may let go (`image::materialize_all`, `remake_unread`, a move).
    static POOL_MAKE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// While it lives, images this thread makes for the pool go into the arenas (with the release on).
pub struct PoolMake;
impl PoolMake {
    pub fn new() -> PoolMake {
        POOL_MAKE.with(|c| c.set(c.get() + 1));
        PoolMake
    }
}
impl Drop for PoolMake {
    fn drop(&mut self) {
        POOL_MAKE.with(|c| c.set(c.get().saturating_sub(1)));
    }
}

/// The raw handle of the memory block an allocation is in.
pub fn mem_of(a: &Allocation) -> u64 {
    // SAFETY: the handle is only compared and kept as a key, never used to reach the memory
    vk::Handle::as_raw(unsafe { a.memory() })
}

/// Whether an image made now on this thread goes into an arena. Never where images have device memory of their
/// own (`vk::own_memory`: where memory is small), which goes back to the driver with the image as an arena's
/// does, without a 256 MiB block to hold it.
pub fn wanted() -> bool {
    !super::own_memory().0 && super::poolreads::release_on() && POOL_MAKE.with(|c| c.get() > 0)
}

fn new_allocator(g: &super::Gpu) -> Option<Allocator> {
    Allocator::new(&AllocatorCreateDesc {
        instance: g.d.instance.clone(),
        device: g.d.dev.clone(),
        physical_device: g.d.pdev,
        debug_settings: Default::default(),
        buffer_device_address: false,
        allocation_sizes: gpu_allocator::AllocationSizes::new(ARENA_BYTES, 64 << 20),
    })
    .ok()
}

/// Device-local memory for an image with requirements `req`, from the open arena (a new one when it is full). None
/// for an image larger than an arena (the shared allocator takes it) or when no arena could be made.
pub fn alloc(g: &super::Gpu, req: &vk::MemoryRequirements, name: &str) -> Option<Allocation> {
    if req.size > ARENA_BYTES {
        return None;
    }
    let mut guard = ARENAS.lock().unwrap();
    let a = guard.get_or_insert_with(Arenas::default);
    let desc = AllocationCreateDesc {
        name,
        requirements: *req,
        location: MemoryLocation::GpuOnly,
        linear: false,
        allocation_scheme: AllocationScheme::GpuAllocatorManaged,
    };
    // at most two tries: the open arena, then a new one
    for _ in 0..2 {
        let i = match a.open.get(&req.memory_type_bits).copied() {
            Some(i) if a.list[i].as_ref().is_some_and(|ar| ar.book.fits(req.size)) => i,
            other => {
                if let Some(i) = other {
                    if let Some(ar) = a.list[i].as_mut() {
                        ar.book.sealed = true;
                    }
                }
                let alloc = new_allocator(g)?;
                let ar = Arena { alloc, book: Book::default() };
                let i = match a.list.iter().position(|s| s.is_none()) {
                    Some(i) => {
                        a.list[i] = Some(ar);
                        i
                    }
                    None => {
                        a.list.push(Some(ar));
                        a.list.len() - 1
                    }
                };
                a.open.insert(req.memory_type_bits, i);
                i
            }
        };
        let ar = a.list[i].as_mut().unwrap();
        let Ok(m) = ar.alloc.allocate(&desc) else {
            ar.book.sealed = true;
            continue;
        };
        let mem = mem_of(&m);
        if !ar.book.mems.contains(&mem) {
            if !ar.book.mems.is_empty() {
                // the first block is too fragmented for it: a second block was made. It goes again (its only
                // allocation freed destroys it) and the arena is sealed: one block per arena.
                let _ = ar.alloc.free(m);
                ar.book.sealed = true;
                continue;
            }
            ar.book.mems.push(mem);
            a.by_mem.insert(mem, i);
        }
        ar.book.live += m.size();
        ar.book.n += 1;
        return Some(m);
    }
    None
}

/// Frees `m` if an arena holds it (a sealed arena left empty is dropped with its memory); otherwise gives it back.
pub fn free(m: Allocation) -> Result<(), Allocation> {
    let mem = mem_of(&m);
    let mut guard = ARENAS.lock().unwrap();
    let Some(a) = guard.as_mut() else { return Err(m) };
    let Some(&i) = a.by_mem.get(&mem) else { return Err(m) };
    let Some(ar) = a.list[i].as_mut() else { return Err(m) };
    let size = m.size();
    let _ = ar.alloc.free(m);
    ar.book.live = ar.book.live.saturating_sub(size);
    ar.book.n = ar.book.n.saturating_sub(1);
    if ar.book.n == 0 && ar.book.sealed {
        let ar = a.list[i].take().unwrap();
        for m in &ar.book.mems {
            a.by_mem.remove(m);
        }
        a.dropped += 1;
        // the allocator's drop frees its blocks
        drop(ar);
    }
    Ok(())
}

/// Whether memory block `mem` (raw) belongs to an arena.
pub fn holds(mem: u64) -> bool {
    ARENAS.lock().unwrap().as_ref().is_some_and(|a| a.by_mem.contains_key(&mem))
}

/// The sparsest sealed arena due a look (`frame`: now): its index and memory blocks; it is not looked at again for
/// `every` frames. None when no arena is sparse.
pub fn sparse_blocks(frame: u64, every: u64) -> Option<(usize, Vec<u64>)> {
    let mut guard = ARENAS.lock().unwrap();
    let a = guard.as_mut()?;
    let (i, ar) = a
        .list
        .iter_mut()
        .enumerate()
        .filter_map(|(i, s)| s.as_mut().map(|ar| (i, ar)))
        .filter(|(_, ar)| ar.book.sparse() && ar.book.not_before <= frame)
        .min_by_key(|(_, ar)| ar.book.live)?;
    ar.book.not_before = frame + every;
    Some((i, ar.book.mems.clone()))
}

/// Arena `i` (from `sparse_blocks`) is not looked at before frame `at` (nothing in it could be moved now).
pub fn defer(i: usize, at: u64) {
    if let Some(ar) = ARENAS.lock().unwrap().as_mut().and_then(|a| a.list.get_mut(i)?.as_mut()) {
        ar.book.not_before = at;
    }
}

/// A move of `bytes` out of a sparse arena (counted for the line).
pub fn note_moved(bytes: u64) {
    if let Some(a) = ARENAS.lock().unwrap().as_mut() {
        a.moved += 1;
        a.moved_bytes += bytes;
    }
}

/// The memory line's part: arenas, their bytes in blocks and live, dropped, moved.
pub fn line() -> String {
    let guard = ARENAS.lock().unwrap();
    let Some(a) = guard.as_ref() else { return String::new() };
    let (mut n, mut live, mut sparse) = (0u64, 0u64, 0u64);
    for ar in a.list.iter().flatten() {
        n += 1;
        live += ar.book.live;
        sparse += ar.book.sparse() as u64;
    }
    format!(
        "; pool arenas: {n} ({} MB in blocks, {} MB live, {sparse} sparse), {} dropped with their memory, {} images moved out of sparse ones ({} MB)",
        (n * ARENA_BYTES) >> 20,
        live >> 20,
        a.dropped,
        a.moved,
        a.moved_bytes >> 20
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open arena takes allocations until one would pass its size; an empty one takes anything; a sealed one none.
    #[test]
    fn an_arena_takes_allocations_up_to_one_block() {
        let mut b = Book::default();
        assert!(b.fits(ARENA_BYTES), "empty: anything");
        b.live = ARENA_BYTES - (1 << 20);
        b.n = 10;
        assert!(b.fits(1 << 20));
        assert!(!b.fits((1 << 20) + 1));
        b.sealed = true;
        assert!(!b.fits(1));
    }

    /// Only a sealed arena with something left but under the share is emptied by moves; the open one never is.
    #[test]
    fn a_sealed_arena_under_the_share_is_sparse() {
        let mut b = Book { live: ARENA_BYTES * SPARSE_PCT / 100 - 1, n: 3, ..Default::default() };
        assert!(!b.sparse(), "open");
        b.sealed = true;
        assert!(b.sparse());
        b.live = ARENA_BYTES * SPARSE_PCT / 100 + 1;
        assert!(!b.sparse(), "over the share");
        b.live = 0;
        b.n = 0;
        assert!(!b.sparse(), "empty: dropped at its last free, nothing to move");
    }

    /// Memory of their own for every texture and buffer, no arenas and few spares are iOS's (a 256 MiB block was
    /// refused on a 4 GB iPad with less than that left); the switch gives the same anywhere, or the usual on iOS.
    #[test]
    fn small_memory_is_ios_or_the_switch() {
        use super::super::small_memory_of as small;
        assert!(!small(None, false));
        assert!(small(None, true));
        assert!(small(Some("1"), false));
        assert!(!small(Some("0"), true));
        assert!(small(Some("maybe"), true), "any other value: the target's default");
        assert!(!small(Some("maybe"), false));
        // where memory is small, images have memory of their own and buffers keep their blocks (a buffer of its
        // own is gone at its free, and an A14 refused the command buffer that still named one); the switch
        // chooses otherwise, on any host
        use super::super::own_memory_of as own;
        assert_eq!(own(None, true), (true, false));
        assert_eq!(own(None, false), (false, false));
        assert_eq!(own(Some("all"), false), (true, true));
        assert_eq!(own(Some("images"), false), (true, false));
        assert_eq!(own(Some("none"), true), (false, false));
        assert_eq!(own(Some("other"), true), (true, false));
    }

    /// The scope marks images made on this thread only while it lives (nested scopes count).
    #[test]
    fn the_pool_make_scope_is_per_thread_and_nests() {
        let depth = || POOL_MAKE.with(|c| c.get());
        assert_eq!(depth(), 0);
        {
            let _a = PoolMake::new();
            let _b = PoolMake::new();
            assert_eq!(depth(), 2);
            std::thread::spawn(move || assert_eq!(POOL_MAKE.with(|c| c.get()), 0)).join().unwrap();
        }
        assert_eq!(depth(), 0);
    }
}
