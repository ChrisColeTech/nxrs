//! Textures, texture views and samplers.

use super::entry::nvn_fns;
use super::obj::*;
use super::types::*;
use crate::tex::layout::{self, TexDesc};
use crate::vk;
use std::collections::HashMap;
use std::sync::Mutex;

unsafe fn tb<'a>(b: *mut NVNtextureBuilder) -> &'a mut tex_builder_t {
    &mut *(b as *mut tex_builder_t)
}
unsafe fn ctb<'a>(b: *const NVNtextureBuilder) -> &'a tex_builder_t {
    &*(b as *const tex_builder_t)
}
unsafe fn ctx<'a>(t: *const NVNtexture) -> &'a tex_t {
    &*(t as *const tex_t)
}
unsafe fn vw<'a>(v: *mut NVNtextureView) -> &'a mut view_t {
    &mut *(v as *mut view_t)
}
unsafe fn sb<'a>(b: *mut NVNsamplerBuilder) -> &'a mut samp_par {
    &mut (*(b as *mut samp_builder_t)).p
}
unsafe fn csb<'a>(b: *const NVNsamplerBuilder) -> &'a samp_par {
    &(*(b as *const samp_builder_t)).p
}

// ---- the host's texture state on a 32-bit SDK (docs/43 R19) ----
// The game's arm32 nn::gfx wrapper writes its own fields over the texture object past the descriptor (the object
// guard's map: +0x2e..+0x79 of a 0x80 object — the host's layout, swizzle, storage, pool, offset, packaged layout
// and serial all sit there), so on the backed 32-bit map the host keeps its state here, keyed by the object's
// address, and the object's bytes stay the game's. The descriptor itself is shared: the game updates its own fields
// at the same offsets the host's TexDesc uses (the guard's writes land on them), so `d` is read in the object.

#[allow(non_camel_case_types)]
#[derive(Clone, Copy)]
pub(crate) struct tex32 {
    pub d: TexDesc,
    pub l: layout::TexLayout,
    pub mem: *mut u8,
    pub pool: *mut pool_t,
    pub off: i64,
    pub has_layout: u8,
    pub layout: [u8; 8],
    pub bits: u8,
    pub swz: u16,
    pub serial: u64,
}
// A snapshot of the game's object: its pointers name game memory that outlives the snapshot's uses (as `tex_t`'s).
unsafe impl Send for tex32 {}
unsafe impl Sync for tex32 {}

static TEX32: Mutex<Option<HashMap<usize, tex32>>> = Mutex::new(None);
/// The tag a texture object carries at +0x00 (the serial's low word): the first 4 bytes of the 0x80 object, which the
/// game's arm32 wrapper never touches (the guard's dumps show +0x00..+0x28 zero on live objects and on the game's
/// byte copies alike — its own driver fields start at +0x28: pool pointers, dimensions, format, swizzle, and a use
/// counter at +0x7c). The game copies initialized textures by value (stack copies passed to WriteTexels / Compare —
/// 20k misses before the tag), and the copy carries the tag, so the host resolves it back to the original's side
/// entry here.
static TEX32_TAG: Mutex<Option<HashMap<u32, usize>>> = Mutex::new(None);

const TEX32_TAG_OFF: usize = 0x0;

fn tex32_get(t: *const NVNtexture) -> Option<tex32> {
    let mut g = TEX32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).get(&(t as usize)).copied()
}

fn tex32_del(t: *const NVNtexture) -> Option<tex32> {
    let mut g = TEX32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut tg = TEX32_TAG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let x = g.get_or_insert_with(HashMap::new).remove(&(t as usize));
    if let Some(x) = x.as_ref() {
        tg.get_or_insert_with(HashMap::new).remove(&(x.serial as u32));
    }
    // the object's tag goes (the object is the game's again)
    unsafe { ((t as *mut u8).add(TEX32_TAG_OFF) as *mut u32).write_unaligned(0) };
    x
}

fn tex32_put(t: *const NVNtexture, x: tex32) {
    let mut g = TEX32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let old = g.get_or_insert_with(HashMap::new).insert(t as usize, x);
    let mut tg = TEX32_TAG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let tags = tg.get_or_insert_with(HashMap::new);
    // a re-Initialize replaces the entry: the old serial's tag goes with it (it named this object; left, it leaked
    // and resolved a stale copy's tag to the new texture)
    if let Some(old) = old {
        if old.serial != x.serial && tags.get(&(old.serial as u32)) == Some(&(t as usize)) {
            tags.remove(&(old.serial as u32));
        }
    }
    tags.insert(x.serial as u32, t as usize);
    // the tag goes into the object's free head: the game's byte copies carry it (see TEX32_TAG)
    unsafe { ((t as *mut u8).add(TEX32_TAG_OFF) as *mut u32).write_unaligned(x.serial as u32) };
}

fn tex32_by_tag(tag: u32) -> Option<tex32> {
    let addr = *TEX32_TAG.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashMap::new).get(&tag)?;
    let mut g = TEX32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).get(&addr).copied()
}

/// The builder's non-descriptor state, side-tabled like the texture's (the game's arm32 wrapper scribbles the
/// builder past the descriptor too); `Initialize` consumes the entry, `SetDefaults` clears it.
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Default)]
struct txb32 {
    pool: *mut pool_t,
    off: i64,
    has_layout: u8,
    layout: [u8; 8],
    pkg_data: *const u8,
    bits: u8,
    swz: u16,
}
unsafe impl Send for txb32 {}
unsafe impl Sync for txb32 {}

static TXB32: Mutex<Option<HashMap<usize, txb32>>> = Mutex::new(None);

fn txb32_with(b: *mut NVNtextureBuilder, f: impl FnOnce(&mut txb32)) {
    let mut g = TXB32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(HashMap::new).entry(b as usize).or_default());
}

fn txb32_take(b: *const NVNtextureBuilder) -> txb32 {
    let mut g = TXB32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).remove(&(b as usize)).unwrap_or_default()
}

fn txb32_peek(b: *const NVNtextureBuilder) -> txb32 {
    let mut g = TXB32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).get(&(b as usize)).copied().unwrap_or_default()
}

/// The host's `tex_t` view of a texture object: the object's own bytes on the 64-bit lanes; on the backed 32-bit map
/// the side table's (None: the object never saw `Initialize` — a byte copy the game made, with no proc flowing for
/// it). The record payloads keep this 64-bit shape, built here at snap time.
pub(crate) fn tex_view(t: *const NVNtexture) -> Option<tex_t> {
    if !nxrt::a32::backed() {
        return Some(unsafe { *(t as *const tex_t) });
    }
    let x = match tex32_get(t) {
        Some(x) => x,
        None => {
            // A byte copy the game made (a memcpy'd wrapper carries the tag at +0x00 — stale when the original has
            // since been re-initialized — and a copy-constructed one carries nothing), or an object the game's own
            // nn::gfx code filled directly (its packaged textures and transient targets skip the proc: the arm32
            // SDK's game-side code maintains the driver fields itself, the object guard's map). Decode the object:
            // the descriptor at +0x04 (the shared offsets), the storage's pool at +0x28 and its offset at +0x2c (the
            // guard's dumps: the virtual pool's pointer 0x8c608048 and offset 0x04b5fa00 seen there).
            let tag = unsafe { ((t as *const u8).add(TEX32_TAG_OFF) as *const u32).read_unaligned() };
            tex32_by_tag(tag).or_else(|| tex32_copy(t)).or_else(|| unsafe { tex32_fill(t) })?
        }
    };
    Some(tex32_view_of(x))
}

/// The `tex_t` a side entry builds (the payload's 64-bit shape).
fn tex32_view_of(x: tex32) -> tex_t {
    tex_t {
        magic: MAGIC_TEX,
        d: x.d,
        has_layout: x.has_layout,
        bits: x.bits,
        swz: x.swz,
        l: x.l,
        mem: x.mem,
        pool: x.pool,
        off: x.off,
        layout: x.layout,
        serial: x.serial,
    }
}

/// The host's view of an object the game filled itself (no `Initialize` flowed): the descriptor from the object's
/// shared region, the storage from the object's pool pointer (+0x28) and offset (+0x2c). The pool validates by its
/// magic (the host wrote it at MemoryPoolInitialize); a zero descriptor or a foreign pool refuses.
unsafe fn tex32_fill(t: *const NVNtexture) -> Option<tex32> {
    tex32_fill_with(t, |g| nxrt::a32::host_of(g as u64) as *const pool_t)
}

/// The description a game-filled object's arm32 driver fields carry when the descriptor region is zero (the guard's
/// dumps — a 1920×1080 render target and 48×48 textures): dimensions as u16s at +0x40, format as a u16 at +0x46, the
/// target as a u16 at +0x4a (docs/46 F5: the dumps show `01 00 00 02` there — the u16 is 1, T2D; read as a u32 it was
/// 0x02000001 and reached T2D only through the fallback). The formats validate against the host's own NVN format
/// table (0x34 = D32_SFLOAT, 0x3f = B10G11R11 — both known). None: no dimensions or format there.
fn fill32_desc(o: &[u8; 0x80]) -> Option<TexDesc> {
    let u16_at = |i: usize| u16::from_le_bytes([o[i], o[i + 1]]);
    let (w, h, fmt) = (u16_at(0x40) as u32, u16_at(0x42) as u32, u16_at(0x46) as i32);
    if w == 0 || h == 0 || fmt == 0 {
        return None;
    }
    let target = u16_at(0x4A) as i32;
    Some(TexDesc {
        target: if (1..=6).contains(&target) { target } else { target::T2D },
        format: fmt,
        flags: 0,
        samples: 0,
        width: w,
        height: h,
        depth: 1,
        levels: 1,
        stride: 0,
        pkg_layout: 0,
    })
}

/// The game-filled objects' entries (docs/46 F4), keyed by their storage (the pool's host address, the offset) and
/// matched on what the object describes (descriptor, storage): one object address — a reused stack slot — that
/// names another texture gets that texture's entry, and the same texture named again from any address gets its
/// first serial back. Entries go with their pool (`fill32_forget_pool`, at nvnMemoryPoolFinalize). Before, each
/// fill was stored by object address and never finalized: a stack copy at a reused address got the stale texture,
/// and every fill's host image leaked. On the identity map nothing fills, and the table stays empty.
static FILL32: Mutex<Option<HashMap<(usize, i64), Vec<tex32>>>> = Mutex::new(None);

/// `tex32_fill` with the guest-pool lookup given (the tests' pools are host memory).
unsafe fn tex32_fill_with(t: *const NVNtexture, pool_of: impl Fn(u32) -> *const pool_t) -> Option<tex32> {
    let bytes = &*(t as *const [u8; 0x80]);
    let mut d = (*(t as *const tex_t)).d;
    if d.width == 0 || d.height == 0 || d.format == 0 {
        d = fill32_desc(bytes)?;
    }
    let pool_guest = u32::from_le_bytes([bytes[0x28], bytes[0x29], bytes[0x2a], bytes[0x2b]]);
    if pool_guest == 0 {
        return None;
    }
    let pool = pool_of(pool_guest);
    if (*pool).magic != MAGIC_POOL {
        static SAID: Mutex<Option<HashMap<usize, ()>>> = Mutex::new(None);
        let mut s = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.get_or_insert_with(HashMap::new).insert(t as usize, ()).is_none() {
            crate::log::red(&format!(
                "texture {:#x}: the game-filled object's +0x28 pointer {pool_guest:#x} is no memory pool (magic {:#x}) — skipped",
                t as usize,
                (*pool).magic
            ));
        }
        return None;
    }
    let off = u32::from_le_bytes([bytes[0x2c], bytes[0x2d], bytes[0x2e], bytes[0x2f]]) as i64;
    let mem = if (*pool).mem.is_null() { core::ptr::null_mut() } else { (*pool).mem.add(off as usize) };
    let mut g = FILL32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = g.get_or_insert_with(HashMap::new).entry((pool as usize, off)).or_default();
    if let Some(x) = at.iter().find(|x| x.d == d && x.mem == mem) {
        return Some(*x);
    }
    let l = layout::tex_layout(&d);
    let x = tex32 { d, l, mem, pool: pool as *mut pool_t, off, has_layout: 0, layout: [0; 8], bits: 0, swz: 0, serial: super::new_serial() };
    at.push(x);
    Some(x)
}

/// nvnMemoryPoolFinalize: the game-filled entries over the pool go, and their host images with them (in queue order,
/// as a texture's Finalize). Inert when the table holds nothing for the pool (the identity map: always).
pub(crate) fn fill32_forget_pool(p: *const pool_t) -> usize {
    let gone: Vec<tex32> = {
        let mut g = FILL32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(m) = g.as_mut() else { return 0 };
        let keys: Vec<(usize, i64)> = m.keys().filter(|k| k.0 == p as usize).copied().collect();
        keys.iter().filter_map(|k| m.remove(k)).flatten().collect()
    };
    for x in &gone {
        vk::image::HOW[7].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if let Some(g) = vk::Gpu::try_get() {
            g.tex_release(x.serial);
        }
    }
    gone.len()
}

#[cfg(test)]
mod fill32_tests {
    use super::*;

    /// A 0x80 texture object as the game's arm32 code fills it: the descriptor region zero, its pool pointer at
    /// +0x28, offset +0x2c, dimensions +0x40, format +0x46, target +0x4a.
    fn object(pool: u32, off: u32, w: u16, h: u16, fmt: u16, target: [u8; 4]) -> [u8; 0x80] {
        let mut o = [0u8; 0x80];
        o[0x28..0x2c].copy_from_slice(&pool.to_le_bytes());
        o[0x2c..0x30].copy_from_slice(&off.to_le_bytes());
        o[0x40..0x42].copy_from_slice(&w.to_le_bytes());
        o[0x42..0x44].copy_from_slice(&h.to_le_bytes());
        o[0x46..0x48].copy_from_slice(&fmt.to_le_bytes());
        o[0x4a..0x4e].copy_from_slice(&target);
        o
    }

    /// docs/46 F5: the dump's bytes `01 00 00 02` at +0x4a are a u16 target 1 (T2D), read as such — a 2D array's
    /// `04 00 00 02` decodes to 4, which a u32 read (0x02000004, out of range) would have turned into T2D.
    #[test]
    fn the_target_is_a_u16() {
        let d = fill32_desc(&object(1, 0, 48, 48, 0x3f, [1, 0, 0, 2])).unwrap();
        assert_eq!((d.target, d.width, d.height, d.format), (target::T2D, 48, 48, 0x3f));
        assert_eq!(u32::from_le_bytes([1, 0, 0, 2]), 0x0200_0001, "the u32 read is out of range");
        let d = fill32_desc(&object(1, 0, 16, 16, 0x25, [4, 0, 0, 2])).unwrap();
        assert_eq!(d.target, 4, "a 2D array stays a 2D array");
        assert_eq!(fill32_desc(&object(1, 0, 0, 16, 0x25, [1, 0, 0, 0])), None, "no width: nothing to decode");
    }

    /// docs/46 F4: one object address (a reused stack slot) filled as texture A, then as texture B, then as A again:
    /// B gets a serial of its own (not A's stale entry), and A gets its first serial back; the pool's finalize takes
    /// both entries.
    #[test]
    fn a_reused_address_resolves_by_content() {
        let mut storage = vec![0u8; 0x10000];
        let pool = Box::new(pool_t { magic: MAGIC_POOL, flags: 0, mem: storage.as_mut_ptr(), size: 0x10000, vp: core::ptr::null_mut(), vmode: 0, serial: 0 });
        let pp = &*pool as *const pool_t;
        let pool_of = |g: u32| if g == 0x8c60_8048 { pp } else { core::ptr::null() };
        // the one object address (8-aligned, as the game's are)
        let slot: *mut [u64; 0x10] = Box::into_raw(Box::new([0u64; 0x10]));
        let t = slot as *const NVNtexture;
        let fill = |o: [u8; 0x80]| unsafe {
            *(slot as *mut [u8; 0x80]) = o;
            tex32_fill_with(t, pool_of).unwrap()
        };
        let a = fill(object(0x8c60_8048, 0, 64, 32, 0x25, [1, 0, 0, 2]));
        assert_eq!((a.d.width, a.d.height, a.off), (64, 32, 0));
        let b = fill(object(0x8c60_8048, 0x1000, 16, 16, 0x25, [1, 0, 0, 2]));
        assert_eq!((b.d.width, b.d.height, b.off), (16, 16, 0x1000));
        assert_ne!(b.serial, a.serial, "B is a texture of its own");
        assert_eq!(b.mem, unsafe { storage.as_mut_ptr().add(0x1000) });
        let a2 = fill(object(0x8c60_8048, 0, 64, 32, 0x25, [1, 0, 0, 2]));
        assert_eq!(a2.serial, a.serial, "A again is A's entry");
        assert_eq!(fill32_forget_pool(pp), 2, "the pool's finalize takes both entries");
        assert_eq!(fill32_forget_pool(pp), 0);
        drop(unsafe { Box::from_raw(slot) });
    }

    /// The TEX32_TAG leak: a re-Initialize (a second `tex32_put` on one object) takes the old serial's tag with the
    /// old entry; the new serial's tag names the object.
    #[test]
    fn a_reinitialize_drops_the_old_tag() {
        let obj: *mut [u64; 0x10] = Box::into_raw(Box::new([0u64; 0x10]));
        let t = obj as *const NVNtexture;
        let entry = |serial| tex32 { d: TexDesc { width: 8, height: 8, format: 0x25, ..Default::default() }, l: Default::default(), mem: core::ptr::null_mut(), pool: core::ptr::null_mut(), off: 0, has_layout: 0, layout: [0; 8], bits: 0, swz: 0, serial };
        let (s1, s2) = (0xA5A5_0001u64, 0xA5A5_0002u64);
        tex32_put(t, entry(s1));
        assert_eq!(tex32_by_tag(s1 as u32).map(|x| x.serial), Some(s1));
        tex32_put(t, entry(s2));
        assert!(tex32_by_tag(s1 as u32).is_none(), "the replaced serial's tag is gone");
        assert_eq!(tex32_by_tag(s2 as u32).map(|x| x.serial), Some(s2));
        assert_eq!(tex32_del(t).map(|x| x.serial), Some(s2));
        assert!(tex32_by_tag(s2 as u32).is_none());
        drop(unsafe { Box::from_raw(obj) });
    }
}

/// A byte copy the game made of an initialized texture (its wrapper's copy constructor: member-wise, so the host's
/// tag in the object's head does not survive — but the descriptor, a member, does). The copy's descriptor names the
/// original among the side table's entries; ambiguous when the game has several textures with one descriptor (its
/// transient render targets share them), and the copy then resolves to the earliest still-live entry — wrong storage
/// for a specific one of them, said once per copy address.
fn tex32_copy(t: *const NVNtexture) -> Option<tex32> {
    let d = unsafe { (*(t as *const tex_t)).d };
    let mut g = TEX32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let g = g.get_or_insert_with(HashMap::new);
    let mut best: Option<(usize, tex32)> = None;
    let mut same = 0;
    for (&addr, x) in g.iter() {
        if x.d == d {
            same += 1;
            if best.map_or(true, |(a, _)| addr < a) {
                best = Some((addr, *x));
            }
        }
    }
    if same > 1 {
        // (docs/46 F3) every ambiguous match counts (the per-frame line); the text is said three times per copy
        crate::vk::perf::inc(crate::vk::perf::C::DescAmbiguous);
        static SAID: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
        let mut s = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let said = s.get_or_insert_with(HashMap::new);
        let n = said.entry(t as usize).or_insert(0);
        *n += 1;
        if *n <= 3 {
            crate::log::red(&format!(
                "texture {:#x} (a byte copy, descriptor-matched): {same} live textures share its descriptor; took the earliest — the upload may land on another one's storage",
                t as usize
            ));
        }
    }
    best.map(|(_, x)| x)
}

/// `tex_view` for a proc that cannot proceed without it: says the miss once per object.
pub(crate) fn tex_view_or_say(t: *const NVNtexture, what: &str) -> Option<tex_t> {
    match tex_view(t) {
        Some(v) => Some(v),
        None => {
            // (docs/46 F3) every miss counts (the per-frame line); the text is said once per object
            crate::vk::perf::inc(match what {
                "record" => crate::vk::perf::C::RecordMisses,
                "TextureCompare" => crate::vk::perf::C::CompareMisses,
                _ => crate::vk::perf::C::ProcMisses,
            });
            let tag = unsafe { ((t as *const u8).add(TEX32_TAG_OFF) as *const u32).read_unaligned() };
            crate::log::red_once(&format!(
                "{what}: texture {:#x} never initialized on the 32-bit map (a byte copy the game made without a proc flowing; its tag {tag:#010x}) — skipped",
                t as usize
            ));
            None
        }
    }
}

/// (MEM4, nxnative's `tex_bytes_elsewhere`) A texture whose texels live only in its image: block-linear, not a buffer
/// texture, in a pool the CPU cannot reach. Its storage's bytes are never its texels here, so its address does not
/// make the pool reachable through raw global memory.
fn texels_elsewhere(pool_flags: u32, tgt: i32, tex_flags_: u32) -> bool {
    pool_flags & mem_flags::CPU_NO_ACCESS != 0
        && tgt != target::BUFFER
        && tex_flags_ & (tex_flags::LINEAR | tex_flags::LINEAR_RENDER_TARGET) == 0
}

#[cfg(test)]
mod texels_elsewhere_tests {
    /// MEM4: only a block-linear, non-buffer texture in CPU_NO_ACCESS storage keeps its address from the pool table.
    #[test]
    fn only_block_linear_gpu_only_textures_are_elsewhere() {
        use super::{mem_flags, target, tex_flags};
        assert!(super::texels_elsewhere(mem_flags::CPU_NO_ACCESS, target::T2D, 0));
        assert!(!super::texels_elsewhere(mem_flags::CPU_UNCACHED, target::T2D, 0), "CPU-visible pool");
        assert!(!super::texels_elsewhere(mem_flags::CPU_NO_ACCESS, target::BUFFER, 0), "buffer texture");
        assert!(!super::texels_elsewhere(mem_flags::CPU_NO_ACCESS, target::T2D, tex_flags::LINEAR), "linear");
        assert!(!super::texels_elsewhere(mem_flags::CPU_NO_ACCESS, target::T2D, tex_flags::LINEAR_RENDER_TARGET));
    }
}

fn view_offset(d: &TexDesc, layer_size: u64, w: Option<&view_t>) -> isize {
    let Some(w) = w else { return 0 };
    let mut off = if w.bits & VW_LEVELS != 0 {
        layout::level_offset(d, w.base_level as u32)
    } else {
        0
    };
    if w.bits & VW_LAYERS != 0 {
        off += w.min_layer as u64 * layer_size;
    }
    off as isize
}

/// Bytes per row and per image of a region in the texture's format, as ReadTexels / WriteTexels lay them out.
fn region_pitch(format: i32, r: &NVNcopyRegion) -> (usize, usize) {
    let (bpb, bw, bh) = layout::fmt_bpb(format);
    let row = (r.width.max(0) as u32).div_ceil(bw) as usize * bpb as usize;
    let rows = (r.height.max(0) as u32).div_ceil(bh) as usize;
    (row, row * rows)
}

nvn_fns! {
    // ---------- texture builder ----------
    fn nvnTextureBuilderSetDefaults(b: *mut NVNtextureBuilder) {
        if nxrt::a32::backed() {
            let mut g = TXB32.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            g.get_or_insert_with(HashMap::new).remove(&(b as usize));
            // the descriptor is the shared region: its defaults go in the object, the game's own bytes stay
            drop(g);
            tb(b).d = TexDesc { target: target::T2D, levels: 1, ..Default::default() };
            return;
        }
        let dev = tb(b).dev;
        core::ptr::write_bytes(b as *mut u8, 0, core::mem::size_of::<tex_builder_t>());
        tb(b).dev = dev;
        tb(b).d.target = target::T2D;
        tb(b).d.levels = 1;
    }
    fn nvnTextureBuilderSetDevice(b: *mut NVNtextureBuilder, d: *mut NVNdevice) { tb(b).dev = d; }
    fn nvnTextureBuilderGetDevice(b: *const NVNtextureBuilder) -> *mut NVNdevice { ctb(b).dev }
    fn nvnTextureBuilderSetFlags(b: *mut NVNtextureBuilder, f: i32) { tb(b).d.flags = f; }
    fn nvnTextureBuilderSetTarget(b: *mut NVNtextureBuilder, t: i32) { tb(b).d.target = t; }
    fn nvnTextureBuilderSetWidth(b: *mut NVNtextureBuilder, v: i32) { tb(b).d.width = v as u32; }
    fn nvnTextureBuilderSetHeight(b: *mut NVNtextureBuilder, v: i32) { tb(b).d.height = v as u32; }
    fn nvnTextureBuilderSetDepth(b: *mut NVNtextureBuilder, v: i32) { tb(b).d.depth = v as u32; }
    fn nvnTextureBuilderSetSize1D(b: *mut NVNtextureBuilder, w: i32) { let o = tb(b); o.d.width = w as u32; o.d.height = 1; o.d.depth = 1; }
    fn nvnTextureBuilderSetSize2D(b: *mut NVNtextureBuilder, w: i32, h: i32) { let o = tb(b); o.d.width = w as u32; o.d.height = h as u32; o.d.depth = 1; }
    fn nvnTextureBuilderSetSize3D(b: *mut NVNtextureBuilder, w: i32, h: i32, d: i32) { let o = tb(b); o.d.width = w as u32; o.d.height = h as u32; o.d.depth = d as u32; }
    fn nvnTextureBuilderSetLevels(b: *mut NVNtextureBuilder, v: i32) { tb(b).d.levels = v as u32; }
    fn nvnTextureBuilderSetFormat(b: *mut NVNtextureBuilder, f: i32) { tb(b).d.format = f; }
    fn nvnTextureBuilderSetSamples(b: *mut NVNtextureBuilder, s: i32) { tb(b).d.samples = s; }
    fn nvnTextureBuilderSetStride(b: *mut NVNtextureBuilder, s: isize) { tb(b).d.stride = s as u32; }
    fn nvnTextureBuilderSetStorage(b: *mut NVNtextureBuilder, p: *mut NVNmemoryPool, off: isize) {
        if nxrt::a32::backed() {
            txb32_with(b, |x| { x.pool = p as *mut pool_t; x.off = off as i64; });
        } else {
            tb(b).pool = p as *mut pool_t; tb(b).off = off as i64;
        }
    }
    fn nvnTextureBuilderSetPackagedTextureLayout(b: *mut NVNtextureBuilder, l: *const NVNpackagedTextureLayout) {
        if nxrt::a32::backed() {
            let pkg = if l.is_null() { 0 } else { ((*l).layout[0] as i32 | ((((*l).layout[1]) & 0xf) as i32) << 8) + 1 };
            txb32_with(b, |x| {
                x.has_layout = (!l.is_null()) as u8;
                if !l.is_null() { x.layout = (*l).layout; }
            });
            tb(b).d.pkg_layout = pkg;
            return;
        }
        let o = tb(b);
        o.has_layout = (!l.is_null()) as u8;
        if l.is_null() {
            o.d.pkg_layout = 0;
        } else {
            o.layout = (*l).layout;
            o.d.pkg_layout = ((*l).layout[0] as i32 | (((*l).layout[1] & 0xf) as i32) << 8) + 1;
        }
    }
    fn nvnTextureBuilderSetPackagedTextureData(b: *mut NVNtextureBuilder, data: *const u8) {
        if nxrt::a32::backed() {
            txb32_with(b, |x| x.pkg_data = data);
        } else {
            tb(b).pkg_data = data;
        }
    }
    fn nvnTextureBuilderSetSwizzle(b: *mut NVNtextureBuilder, r: i32, g: i32, bl: i32, a: i32) {
        let swz = (r as u16 & 7) | (g as u16 & 7) << 3 | (bl as u16 & 7) << 6 | (a as u16 & 7) << 9;
        if nxrt::a32::backed() {
            txb32_with(b, |x| { x.bits |= 1; x.swz = swz; });
        } else {
            let o = tb(b);
            o.bits |= 1;
            o.swz = swz;
        }
    }
    fn nvnTextureBuilderSetDepthStencilMode(b: *mut NVNtextureBuilder, m: i32) {
        if nxrt::a32::backed() {
            txb32_with(b, |x| if m == 1 { x.bits |= 2 } else { x.bits &= !2 });
        } else {
            let o = tb(b);
            if m == 1 { o.bits |= 2 } else { o.bits &= !2 }
        }
    }
    fn nvnTextureBuilderGetFlags(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.flags }
    fn nvnTextureBuilderGetTarget(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.target }
    fn nvnTextureBuilderGetWidth(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.width as i32 }
    fn nvnTextureBuilderGetHeight(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.height as i32 }
    fn nvnTextureBuilderGetDepth(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.depth as i32 }
    fn nvnTextureBuilderGetLevels(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.levels as i32 }
    fn nvnTextureBuilderGetFormat(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.format }
    fn nvnTextureBuilderGetSamples(b: *const NVNtextureBuilder) -> i32 { ctb(b).d.samples }
    fn nvnTextureBuilderGetStride(b: *const NVNtextureBuilder) -> isize { ctb(b).d.stride as isize }
    fn nvnTextureBuilderGetMemoryPool(b: *const NVNtextureBuilder) -> *mut NVNmemoryPool {
        if nxrt::a32::backed() {
            return txb32_peek(b).pool as *mut NVNmemoryPool;
        }
        ctb(b).pool as *mut NVNmemoryPool
    }
    fn nvnTextureBuilderGetMemoryOffset(b: *const NVNtextureBuilder) -> isize {
        if nxrt::a32::backed() {
            return txb32_peek(b).off as isize;
        }
        ctb(b).off as isize
    }
    fn nvnTextureBuilderGetStorageSize(b: *const NVNtextureBuilder) -> usize {
        let l = layout::tex_layout(&ctb(b).d);
        if l.bpb == 0 { crate::log::red_once(&format!("TextureBuilderGetStorageSize: unknown format {:#x}", ctb(b).d.format)); }
        l.size as usize
    }
    fn nvnTextureBuilderGetZCullStorageSize(b: *const NVNtextureBuilder) -> usize { layout::zcull_size(&ctb(b).d) as usize }
    fn nvnTextureBuilderGetStorageClass(b: *const NVNtextureBuilder) -> i32 { let _ = b; 0 }
    fn nvnTextureBuilderGetStorageAlignment(b: *const NVNtextureBuilder) -> usize { layout::tex_layout(&ctb(b).d).align as usize }
    fn nvnTextureBuilderGetViewOffset(b: *const NVNtextureBuilder, v: *const NVNtextureView) -> isize {
        let d = &ctb(b).d;
        let l = layout::tex_layout(d);
        view_offset(d, l.layer_size, (v as *const view_t).as_ref())
    }

    // ---------- textures ----------
    fn nvnTextureInitialize(t: *mut NVNtexture, b: *const NVNtextureBuilder) -> NVNboolean {
        if nxrt::a32::backed() {
            // The object stays the game's: everything the host keeps lives in the side table (the descriptor is read
            // from the builder's shared region).
            let d = (*(b as *const tex_builder_t)).d;
            let x = txb32_take(b);
            let l = layout::tex_layout(&d);
            // Initialize on a live texture object without a Finalize (games re-initialize transient render targets
            // every frame): the old host image goes first.
            if let Some(old) = tex32_get(t) {
                if old.serial != 0 {
                    vk::image::HOW[8].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                    vk::Gpu::with(|g| g.tex_release(old.serial));
                }
            }
            vk::image::HOW[6].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            let mem = if !x.pool.is_null() && !unsafe { (*x.pool).mem.is_null() } {
                unsafe { (*x.pool).mem.add(x.off as usize) }
            } else {
                core::ptr::null_mut()
            };
            // Packaged texture data is copied into the storage at Initialize.
            if !x.pkg_data.is_null() && !mem.is_null() {
                unsafe { core::ptr::copy_nonoverlapping(x.pkg_data, mem, l.size as usize) };
                vk::mem::cpu_flushed(mem as u64, l.size);
            }
            tex32_put(
                t,
                tex32 { d, l, mem, pool: x.pool, off: x.off, has_layout: x.has_layout, layout: x.layout, bits: x.bits, swz: x.swz, serial: super::new_serial() },
            );
            // The descriptor goes into the object's shared region (+0x04..+0x2b, which the game's arm32 wrapper
            // leaves zero on its own objects): a byte copy the game makes later carries it, and the copy resolves
            // through `tex32_fill` (its pool pointer and offset at +0x28/+0x2c are the game's own and survive too).
            *(t as *mut tex_t) = tex_t { d, ..core::mem::zeroed() };
            return 1;
        }
        let s = ctb(b);
        let o = t as *mut tex_t;
        // Initialize on a live texture object without a Finalize (games re-initialize transient render targets every
        // frame): the old host image goes first.
        if (*o).magic == MAGIC_TEX && (*o).serial != 0 {
            vk::image::HOW[8].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            vk::Gpu::with(|g| g.tex_release((*o).serial));
        }
        vk::image::HOW[6].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        core::ptr::write_bytes(o as *mut u8, 0, core::mem::size_of::<tex_t>());
        let o = &mut *o;
        o.magic = MAGIC_TEX;
        o.d = s.d;
        o.pool = s.pool;
        o.off = s.off;
        o.has_layout = s.has_layout;
        o.layout = s.layout;
        o.bits = s.bits;
        o.swz = s.swz;
        o.l = layout::tex_layout(&o.d);
        o.mem = if !s.pool.is_null() && !(*s.pool).mem.is_null() { (*s.pool).mem.add(s.off as usize) } else { core::ptr::null_mut() };
        o.serial = super::new_serial();
        // Packaged texture data is copied into the storage at Initialize.
        if !s.pkg_data.is_null() && !o.mem.is_null() {
            core::ptr::copy_nonoverlapping(s.pkg_data, o.mem, o.l.size as usize);
            vk::mem::cpu_flushed(o.mem as u64, o.l.size);
        }
        1
    }
    fn nvnTextureFinalize(t: *mut NVNtexture) {
        if nxrt::a32::backed() {
            if let Some(x) = tex32_del(t) {
                if x.serial != 0 {
                    vk::image::HOW[7].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                    vk::Gpu::with(|g| g.tex_release(x.serial));
                }
            }
            return;
        }
        let o = &mut *(t as *mut tex_t);
        if o.magic == MAGIC_TEX {
            vk::image::HOW[7].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            vk::Gpu::with(|g| g.tex_release(o.serial));
        }
        o.magic = 0;
    }
    fn nvnTextureSetDebugLabel(t: *mut NVNtexture, s: *const u8) { let _ = (t, s); }
    fn nvnTextureGetFlags(t: *const NVNtexture) -> i32 { ctx(t).d.flags }
    fn nvnTextureGetTarget(t: *const NVNtexture) -> i32 { ctx(t).d.target }
    fn nvnTextureGetWidth(t: *const NVNtexture) -> i32 { ctx(t).d.width as i32 }
    fn nvnTextureGetHeight(t: *const NVNtexture) -> i32 { ctx(t).d.height as i32 }
    fn nvnTextureGetDepth(t: *const NVNtexture) -> i32 { ctx(t).d.depth as i32 }
    fn nvnTextureGetLevels(t: *const NVNtexture) -> i32 { ctx(t).d.levels as i32 }
    fn nvnTextureGetFormat(t: *const NVNtexture) -> i32 { ctx(t).d.format }
    fn nvnTextureGetSamples(t: *const NVNtexture) -> i32 { ctx(t).d.samples }
    fn nvnTextureGetStride(t: *const NVNtexture) -> isize { ctx(t).d.stride as isize }
    fn nvnTextureGetStorageSize(t: *const NVNtexture) -> i32 {
        match tex_view_or_say(t, "TextureGetStorageSize") {
            Some(v) => v.l.size as i32,
            None => 0,
        }
    }
    fn nvnTextureGetMemoryPool(t: *const NVNtexture) -> *mut NVNmemoryPool {
        match tex_view_or_say(t, "TextureGetMemoryPool") {
            Some(v) => v.pool as *mut NVNmemoryPool,
            None => core::ptr::null_mut(),
        }
    }
    fn nvnTextureGetMemoryOffset(t: *const NVNtexture) -> isize {
        match tex_view_or_say(t, "TextureGetMemoryOffset") {
            Some(v) => v.off as isize,
            None => 0,
        }
    }
    fn nvnTextureGetTextureAddress(t: *const NVNtexture) -> u64 {
        let Some(o) = tex_view_or_say(t, "TextureGetTextureAddress") else { return 0 };
        if o.pool.is_null() {
            return 0;
        }
        let a = unsafe { (*o.pool).mem as u64 } + o.off as u64;
        // (MEM4) a GPU address given out, unless the texture's texels live only in its image (block-linear, not a
        // buffer texture, in storage the CPU cannot reach): a pointer to its bytes finds nothing the GPU wrote there
        if !texels_elsewhere(unsafe { (*o.pool).flags }, o.d.target as i32, o.d.flags as u32) {
            crate::vk::gmem::addressed(a, o.l.size.max(1));
        }
        a
    }
    fn nvnTextureGetZCullStorageSize(t: *const NVNtexture) -> usize { layout::zcull_size(&ctx(t).d) as usize }
    /// Storage class: NVN's compression class of the texture's memory; every texture here is class 0 (none), as the
    /// host decides its own placement.
    fn nvnTextureGetStorageClass(t: *const NVNtexture) -> i32 { let _ = t; 0 }
    fn nvnTextureGetViewOffset(t: *const NVNtexture, v: *const NVNtextureView) -> isize {
        let Some(o) = tex_view_or_say(t, "TextureGetViewOffset") else { return 0 };
        view_offset(&o.d, o.l.layer_size, (v as *const view_t).as_ref())
    }
    fn nvnTextureCompare(a: *const NVNtexture, bb: *const NVNtexture) -> NVNboolean {
        let (Some(x), Some(y)) = (tex_view_or_say(a, "TextureCompare"), tex_view_or_say(bb, "TextureCompare")) else {
            return 0;
        };
        (x.d == y.d && x.mem == y.mem && x.swizzle() == y.swizzle()) as u8
    }
    // ReadTexels / WriteTexels: tightly packed rows of the region (or the strides given), in the texture's format.
    fn nvnTextureWriteTexels(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion, data: *const u8) {
        let Some(o) = tex_view_or_say(t, "TextureWriteTexels") else { return };
        let (row, img) = region_pitch(o.d.format, &*r);
        vk::Gpu::with(|g| g.write_texels(&o, (v as *const view_t).as_ref().copied(), &*r, data, row, img));
    }
    fn nvnTextureWriteTexelsStrided(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion, data: *const u8, row: isize, img: isize) {
        let Some(o) = tex_view_or_say(t, "TextureWriteTexelsStrided") else { return };
        let (r0, i0) = region_pitch(o.d.format, &*r);
        let row = if row != 0 { row as usize } else { r0 };
        let img = if img != 0 { img as usize } else { i0.max(row) };
        vk::Gpu::with(|g| g.write_texels(&o, (v as *const view_t).as_ref().copied(), &*r, data, row, img));
    }
    /// # Safety
    /// `t` and `r`, and `v` when non-null, must be readable initialized objects describing a valid
    /// texture copy. `data` must satisfy `Gpu::read_texels`' destination contract for tightly packed
    /// block rows/images: the full `row * rows * max(depth, 1)` extent must fit one live writable
    /// allocation, without arithmetic overflow. No alignment beyond bytes is needed for `data`.
    /// The caller must keep the storage live and free of conflicting accesses through the blocking
    /// call; it must not overlap the runtime's staging source or live shared Rust references.
    fn nvnTextureReadTexels(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion, data: *mut u8) {
        let Some(o) = tex_view_or_say(t, "TextureReadTexels") else { return };
        let (row, img) = region_pitch(o.d.format, &*r);
        let (vw, rg, dp) = ((v as *const view_t).as_ref().copied(), *r, data as usize);
        // SAFETY: this unsafe NVN entry's caller provides the writable packed extent and lifetime.
        // region_pitch uses the same format block geometry as read_texels; o/vw/rg are local copies.
        // blocking and Gpu::with invoke the closure synchronously, so dp is not retained.
        // NVN's ABI is void. The backend reports a failed readback and leaves data unchanged.
        let _copied = super::blocking(|| vk::Gpu::with(|g| unsafe { g.read_texels(&o, vw, &rg, dp as *mut u8, row, img) }));
    }
    /// # Safety
    /// The object, destination validity, lifetime and nonoverlap requirements of ReadTexels apply.
    /// Explicit pitches must be nonnegative byte counts. Zero row uses the packed block-row size;
    /// zero img uses max(packed image size, effective row), as below. With those effective pitches,
    /// the caller must provide every row span required by `Gpu::read_texels`, including padding and
    /// all depth slices: `(depth - 1) * img + (rows - 1) * row + row_bytes` for nonempty rows.
    /// All offsets/lengths must fit usize/isize and the destination allocation; these are caller
    /// obligations, not checks made by the guest bridge. Overlapping destination rows copy in order.
    fn nvnTextureReadTexelsStrided(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion, data: *mut u8, row: isize, img: isize) {
        let Some(o) = tex_view_or_say(t, "TextureReadTexelsStrided") else { return };
        let (r0, i0) = region_pitch(o.d.format, &*r);
        let row = if row != 0 { row as usize } else { r0 };
        let img = if img != 0 { img as usize } else { i0.max(row) };
        let (vw, rg, dp) = ((v as *const view_t).as_ref().copied(), *r, data as usize);
        // SAFETY: this unsafe NVN entry's caller supplies a writable extent for these effective
        // pitches (not just the packed size), with no conflicting aliases/accesses through return.
        // o/vw/rg are local copies, and both wrappers run synchronously without retaining dp.
        // Preserve the void ABI; read_texels itself logs failure instead of fabricating output.
        let _copied = super::blocking(|| vk::Gpu::with(|g| unsafe { g.read_texels(&o, vw, &rg, dp as *mut u8, row, img) }));
    }
    fn nvnTextureFlushTexels(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion) { let _ = (t, v, r); }
    fn nvnTextureInvalidateTexels(t: *const NVNtexture, v: *const NVNtextureView, r: *const NVNcopyRegion) { let _ = (t, v, r); }

    // ---------- views ----------
    fn nvnTextureViewSetDefaults(v: *mut NVNtextureView) { *vw(v) = view_t::default(); }
    fn nvnTextureViewSetLevels(v: *mut NVNtextureView, base: i32, n: i32) { let o = vw(v); o.bits |= VW_LEVELS; o.base_level = base as u8; o.nlevels = n as u8; }
    fn nvnTextureViewSetLayers(v: *mut NVNtextureView, min: i32, n: i32) { let o = vw(v); o.bits |= VW_LAYERS; o.min_layer = min as u16; o.nlayers = n as u16; }
    fn nvnTextureViewSetFormat(v: *mut NVNtextureView, f: i32) { let o = vw(v); o.bits |= VW_FORMAT; o.format = f as u16; }
    fn nvnTextureViewSetTarget(v: *mut NVNtextureView, t: i32) { let o = vw(v); o.bits |= VW_TARGET; o.target = t as u8; }
    fn nvnTextureViewSetSwizzle(v: *mut NVNtextureView, r: i32, g: i32, b2: i32, a: i32) {
        let o = vw(v);
        o.bits |= VW_SWIZZLE;
        o.swz = [r as u8, g as u8, b2 as u8, a as u8];
    }
    fn nvnTextureViewSetDepthStencilMode(v: *mut NVNtextureView, m: i32) { let o = vw(v); o.bits = (o.bits & 0x3f) | VW_DSMODE | ((m as u8 & 3) << 6); }
    fn nvnTextureViewGetLevels(v: *const NVNtextureView, base: *mut i32, n: *mut i32) -> NVNboolean {
        let o = &*(v as *const view_t);
        *base = o.base_level as i32;
        *n = o.nlevels as i32;
        (o.bits & VW_LEVELS != 0) as u8
    }
    fn nvnTextureViewGetLayers(v: *const NVNtextureView, min: *mut i32, n: *mut i32) -> NVNboolean {
        let o = &*(v as *const view_t);
        *min = o.min_layer as i32;
        *n = o.nlayers as i32;
        (o.bits & VW_LAYERS != 0) as u8
    }
    fn nvnTextureViewGetFormat(v: *const NVNtextureView, f: *mut i32) -> NVNboolean {
        let o = &*(v as *const view_t);
        *f = o.format as i32;
        (o.bits & VW_FORMAT != 0) as u8
    }
    fn nvnTextureViewGetTarget(v: *const NVNtextureView, t: *mut i32) -> NVNboolean {
        let o = &*(v as *const view_t);
        *t = o.target as i32;
        (o.bits & VW_TARGET != 0) as u8
    }
    fn nvnTextureViewCompare(a: *const NVNtextureView, bb: *const NVNtextureView) -> NVNboolean {
        let (x, y) = (&*(a as *const view_t), &*(bb as *const view_t));
        let same = x.bits == y.bits
            && (x.bits & VW_LEVELS == 0 || (x.base_level == y.base_level && x.nlevels == y.nlevels))
            && (x.bits & VW_LAYERS == 0 || (x.min_layer == y.min_layer && x.nlayers == y.nlayers))
            && (x.bits & VW_FORMAT == 0 || x.format == y.format)
            && (x.bits & VW_TARGET == 0 || x.target == y.target)
            && (x.bits & VW_SWIZZLE == 0 || x.swz == y.swz);
        same as u8
    }

    // ---------- samplers ----------
    fn nvnSamplerBuilderSetDefaults(b: *mut NVNsamplerBuilder) {
        let dev = (*(b as *mut samp_builder_t)).dev;
        core::ptr::write_bytes(b as *mut u8, 0, core::mem::size_of::<samp_builder_t>());
        (*(b as *mut samp_builder_t)).dev = dev;
        let o = sb(b);
        // NVN's defaults: linear min and mag without mip filtering, LOD clamp [0, 1000]
        o.minf = min_filter::LINEAR;
        o.magf = 1;
        o.ws = wrap::REPEAT;
        o.wt = wrap::REPEAT;
        o.wr = wrap::REPEAT;
        o.cmp_func = cmp::LESS as u8;
        o.lod_min = 0.0;
        o.lod_max = 1000.0;
        o.aniso = 1.0;
    }
    fn nvnSamplerBuilderSetDevice(b: *mut NVNsamplerBuilder, d: *mut NVNdevice) { (*(b as *mut samp_builder_t)).dev = d; }
    fn nvnSamplerBuilderGetDevice(b: *const NVNsamplerBuilder) -> *mut NVNdevice { (*(b as *const samp_builder_t)).dev }
    fn nvnSamplerBuilderSetMinMagFilter(b: *mut NVNsamplerBuilder, mi: i32, ma: i32) { sb(b).minf = mi as u8; sb(b).magf = ma as u8; }
    fn nvnSamplerBuilderSetWrapMode(b: *mut NVNsamplerBuilder, s: i32, t: i32, r: i32) { let o = sb(b); o.ws = s as u8; o.wt = t as u8; o.wr = r as u8; }
    fn nvnSamplerBuilderSetLodClamp(b: *mut NVNsamplerBuilder, lo: f32, hi: f32) { sb(b).lod_min = lo; sb(b).lod_max = hi; }
    fn nvnSamplerBuilderSetLodBias(b: *mut NVNsamplerBuilder, v: f32) { sb(b).lod_bias = v; }
    fn nvnSamplerBuilderSetCompare(b: *mut NVNsamplerBuilder, m: i32, f: i32) { sb(b).cmp_mode = m as u8; sb(b).cmp_func = f as u8; }
    fn nvnSamplerBuilderSetBorderColor(b: *mut NVNsamplerBuilder, c: *const f32) { sb(b).border = core::ptr::read_unaligned(c as *const [f32; 4]); }
    fn nvnSamplerBuilderSetBorderColori(b: *mut NVNsamplerBuilder, c: *const i32) { for i in 0..4 { sb(b).border[i] = *c.add(i) as f32; } }
    fn nvnSamplerBuilderSetBorderColorui(b: *mut NVNsamplerBuilder, c: *const u32) { for i in 0..4 { sb(b).border[i] = *c.add(i) as f32; } }
    fn nvnSamplerBuilderSetMaxAnisotropy(b: *mut NVNsamplerBuilder, v: f32) { sb(b).aniso = v; }
    fn nvnSamplerBuilderSetReductionFilter(b: *mut NVNsamplerBuilder, v: i32) { sb(b).reduction = v as u8; }
    fn nvnSamplerBuilderSetLodSnap(b: *mut NVNsamplerBuilder, v: f32) { (*(b as *mut samp_builder_t)).lod_snap = v; }
    fn nvnSamplerBuilderGetMinMagFilter(b: *const NVNsamplerBuilder, mi: *mut i32, ma: *mut i32) { *mi = csb(b).minf as i32; *ma = csb(b).magf as i32; }
    fn nvnSamplerBuilderGetWrapMode(b: *const NVNsamplerBuilder, s: *mut i32, t: *mut i32, r: *mut i32) { let o = csb(b); *s = o.ws as i32; *t = o.wt as i32; *r = o.wr as i32; }
    fn nvnSamplerBuilderGetLodClamp(b: *const NVNsamplerBuilder, lo: *mut f32, hi: *mut f32) { *lo = csb(b).lod_min; *hi = csb(b).lod_max; }
    fn nvnSamplerBuilderGetLodBias(b: *const NVNsamplerBuilder) -> f32 { csb(b).lod_bias }
    fn nvnSamplerBuilderGetCompare(b: *const NVNsamplerBuilder, m: *mut i32, f: *mut i32) { *m = csb(b).cmp_mode as i32; *f = csb(b).cmp_func as i32; }
    fn nvnSamplerBuilderGetBorderColor(b: *const NVNsamplerBuilder, c: *mut f32) { core::ptr::write_unaligned(c as *mut [f32; 4], csb(b).border); }
    fn nvnSamplerBuilderGetMaxAnisotropy(b: *const NVNsamplerBuilder) -> f32 { csb(b).aniso }
    fn nvnSamplerBuilderGetReductionFilter(b: *const NVNsamplerBuilder) -> i32 { csb(b).reduction as i32 }
    fn nvnSamplerInitialize(s: *mut NVNsampler, b: *const NVNsamplerBuilder) -> NVNboolean {
        let o = s as *mut samp_t;
        core::ptr::write_bytes(o as *mut u8, 0, core::mem::size_of::<samp_t>());
        (*o).magic = MAGIC_SAMP;
        (*o).p = *csb(b);
        1
    }
    fn nvnSamplerFinalize(s: *mut NVNsampler) { (*(s as *mut samp_t)).magic = 0; }
    fn nvnSamplerSetDebugLabel(s: *mut NVNsampler, l: *const u8) { let _ = (s, l); }
    fn nvnSamplerGetMinMagFilter(s: *const NVNsampler, mi: *mut i32, ma: *mut i32) { let o = &(*(s as *const samp_t)).p; *mi = o.minf as i32; *ma = o.magf as i32; }
    fn nvnSamplerGetWrapMode(s: *const NVNsampler, ws: *mut i32, wt: *mut i32, wr: *mut i32) { let o = &(*(s as *const samp_t)).p; *ws = o.ws as i32; *wt = o.wt as i32; *wr = o.wr as i32; }
    fn nvnSamplerGetLodClamp(s: *const NVNsampler, lo: *mut f32, hi: *mut f32) { let o = &(*(s as *const samp_t)).p; *lo = o.lod_min; *hi = o.lod_max; }
    fn nvnSamplerGetLodBias(s: *const NVNsampler) -> f32 { (*(s as *const samp_t)).p.lod_bias }
    fn nvnSamplerGetMaxAnisotropy(s: *const NVNsampler) -> f32 { (*(s as *const samp_t)).p.aniso }
    fn nvnSamplerCompare(a: *const NVNsampler, bb: *const NVNsampler) -> NVNboolean { ((*(a as *const samp_t)).p == (*(bb as *const samp_t)).p) as u8 }
}
