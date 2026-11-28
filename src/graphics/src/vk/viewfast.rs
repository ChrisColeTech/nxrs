//! The texture-view cache that outlives a submission (docs/38 H-02, `NXGFX_VIEW_FAST=0`: off).
//!
//! `exec::tex_view` memoizes a view per submission (`Sub::memo_views`), so every submission and every parallel
//! segment's child starts empty and its first use of each texture takes `tex_view_uncached` and the images' lock.
//! Here each translating thread keeps a small direct-mapped table of (ID, view type, storage) -> view that lives as
//! long as the thread. An entry is used only while both of its stamps still hold:
//!
//! - the ID's `Tables::view_version` (what the ID names, and every image backing or ownership change);
//! - the image's own generation here (`bump`): moved whenever that image is made, taken over, released or destroyed,
//!   or found due for an upload, under the images' lock. A due image must reach `prepare_image` again, which only the
//!   uncached path does.
//!
//! Only the plain success of `tex_view_uncached` is kept (`note_cacheable`): never a stand-in, a twin view (copied
//! once per submission), or a probe. The image's generation is read under the images' lock before its preparation, so
//! a move during the lookup leaves an older stamp, which misses next time: the safe direction.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Slots of the per-image generations (serials sharing a slot share it: an extra miss, never a stale hit).
const GEN_SLOTS: usize = 1 << 20;
/// Entries of each thread's table.
const ENTRIES: usize = 4096;

static GENS: std::sync::LazyLock<Box<[AtomicU32]>> =
    std::sync::LazyLock::new(|| (0..GEN_SLOTS).map(|_| AtomicU32::new(0)).collect());

pub static HITS: AtomicU64 = AtomicU64::new(0);
pub static MISSES: AtomicU64 = AtomicU64::new(0);

/// `NXGFX_VIEW_FAST` (default on; `0`: off).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_VIEW_FAST").map(|v| v.trim() != "0").unwrap_or(true))
}

/// Image `serial` changed in a way a cached view must not survive (call under the images' lock).
pub fn bump(serial: u64) {
    GENS[(serial as usize) % GEN_SLOTS].fetch_add(1, Ordering::AcqRel);
}

/// Image `serial`'s generation now.
pub fn serial_gen(serial: u64) -> u32 {
    GENS[(serial as usize) % GEN_SLOTS].load(Ordering::Acquire)
}

#[derive(Clone, Copy, Default)]
struct Entry {
    used: bool,
    id: i32,
    ty: u32,
    storage: bool,
    ver: u64,
    serial: u64,
    sgen: u32,
    view: u64,
}

/// A thread's table (pure: the generation lookup is passed in, so tests need no GPU).
pub struct Table {
    e: Vec<Entry>,
}

impl Default for Table {
    fn default() -> Self {
        Table { e: vec![Entry::default(); ENTRIES] }
    }
}

impl Table {
    fn slot(id: i32, ty: u32, storage: bool) -> usize {
        let k = (id as u32 as u64) << 33 | (ty as u64) << 1 | storage as u64;
        (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize % ENTRIES
    }

    /// The view kept for (id, ty, storage) when it was made at ID version `ver` and its image's generation still holds.
    pub fn get(&self, id: i32, ty: u32, storage: bool, ver: u64, gen_of: impl Fn(u64) -> u32) -> Option<u64> {
        let e = &self.e[Self::slot(id, ty, storage)];
        (e.used && e.id == id && e.ty == ty && e.storage == storage && e.ver == ver && gen_of(e.serial) == e.sgen)
            .then_some(e.view)
    }

    pub fn put(&mut self, id: i32, ty: u32, storage: bool, ver: u64, serial: u64, sgen: u32, view: u64) {
        self.e[Self::slot(id, ty, storage)] = Entry { used: true, id, ty, storage, ver, serial, sgen, view };
    }
}

thread_local! {
    static TABLE: RefCell<Table> = RefCell::new(Table::default());
    /// Set by `tex_view_uncached` on its plain success: (the image's serial, its generation read before preparing it).
    static CACHEABLE: Cell<Option<(u64, u32)>> = const { Cell::new(None) };
}

/// This thread's kept view, if its stamps still hold.
pub fn lookup(id: i32, ty: u32, storage: bool, ver: u64) -> Option<u64> {
    let r = TABLE.with(|t| t.borrow().get(id, ty, storage, ver, serial_gen));
    if r.is_some() {
        HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        MISSES.fetch_add(1, Ordering::Relaxed);
    }
    r
}

pub fn clear_cacheable() {
    CACHEABLE.with(|c| c.set(None));
}

pub fn note_cacheable(serial: u64, sgen: u32) {
    CACHEABLE.with(|c| c.set(Some((serial, sgen))));
}

/// Keeps the view just looked up, when `tex_view_uncached` marked it cacheable.
pub fn store_if_cacheable(id: i32, ty: u32, storage: bool, ver: u64, view: u64) {
    if let Some((serial, sgen)) = CACHEABLE.with(|c| c.take()) {
        TABLE.with(|t| t.borrow_mut().put(id, ty, storage, ver, serial, sgen, view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_view_is_found_while_its_stamps_hold() {
        let mut t = Table::default();
        let gen = |_s: u64| 7u32;
        assert_eq!(t.get(5, 1, false, 100, gen), None, "nothing kept yet");
        t.put(5, 1, false, 100, 42, 7, 0xabc);
        assert_eq!(t.get(5, 1, false, 100, gen), Some(0xabc));
        assert_eq!(t.get(5, 1, true, 100, gen), None, "the storage view is another entry");
        assert_eq!(t.get(5, 2, false, 100, gen), None, "another view type");
        assert_eq!(t.get(6, 1, false, 100, gen), None, "another ID");
    }

    #[test]
    fn a_moved_id_version_or_image_generation_misses() {
        let mut t = Table::default();
        t.put(5, 1, false, 100, 42, 7, 0xabc);
        assert_eq!(t.get(5, 1, false, 101, |_| 7), None, "the ID was registered again or an image's backing moved");
        assert_eq!(t.get(5, 1, false, 100, |_| 8), None, "the image was made again, released or became due");
        assert_eq!(t.get(5, 1, false, 100, |s| if s == 42 { 7 } else { 0 }), Some(0xabc));
    }

    #[test]
    fn only_a_marked_success_is_kept() {
        clear_cacheable();
        store_if_cacheable(9, 1, false, 1, 0x111);
        assert_eq!(TABLE.with(|t| t.borrow().get(9, 1, false, 1, serial_gen)), None, "a stand-in is not kept");
        let s = 0x5eed_0001;
        note_cacheable(s, serial_gen(s));
        store_if_cacheable(9, 1, false, 1, 0x222);
        assert_eq!(TABLE.with(|t| t.borrow().get(9, 1, false, 1, serial_gen)), Some(0x222));
        bump(s);
        assert_eq!(TABLE.with(|t| t.borrow().get(9, 1, false, 1, serial_gen)), None, "the image moved since");
    }
}
