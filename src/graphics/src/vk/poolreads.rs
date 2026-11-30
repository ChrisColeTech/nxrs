//! Which texture-pool IDs the shaders really read (MEM5, `NXGFX_POOL_READS=1`; a diagnostic, off by default).
//!
//! A shader that indexes the texture pool itself may read any registered ID, so every waiting registration gets its
//! image at once (`image::materialize_all`: Ocarina of Time's house makes ~6,200, ~5 GB). nxnative's shaders mark the
//! IDs they read in a bitmap (`dmsh_reflect.py pool_arrays`; kid-with-sword-remake `docs/reference/memory.md`
//! "Shaders report which textures they read through a pool") and found Ocarina reading ~300 of ~33,000. This measures
//! the same here, without changing what is drawn: after every access chain into the texture or image pool (set 6,
//! bindings 0 and 2) the module stores 1 at `bitmap[id]` (one word per ID, the ID masked to the pool's size) through a
//! buffer device address baked into the module. The memory line's period reads the bitmap, clears it and logs the IDs
//! read in the period and since the start, and how many of them, and how many bytes, have an image, against the live
//! images.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const OP_EXTENSION: u32 = 10;
const OP_MEMORY_MODEL: u32 = 14;
const OP_CAPABILITY: u32 = 17;
const OP_TYPE_INT: u32 = 21;
const OP_TYPE_POINTER: u32 = 32;
const OP_CONSTANT: u32 = 43;
const OP_FUNCTION: u32 = 54;
const OP_STORE: u32 = 62;
const OP_LOAD: u32 = 61;
const OP_TYPE_BOOL: u32 = 20;
const OP_IEQUAL: u32 = 170;
const OP_PHI: u32 = 245;
const OP_LOOP_MERGE: u32 = 246;
const OP_SELECTION_MERGE: u32 = 247;
const OP_LABEL: u32 = 248;
const OP_BRANCH: u32 = 249;
const OP_BRANCH_CONDITIONAL: u32 = 250;
const OP_ATOMIC_IADD: u32 = 234;
const OP_ATOMIC_COMPARE_EXCHANGE: u32 = 230;
const OP_ACCESS_CHAIN: u32 = 65;
const OP_IN_BOUNDS_ACCESS_CHAIN: u32 = 66;
const OP_DECORATE: u32 = 71;
const OP_UCONVERT: u32 = 113;
const OP_CONVERT_U_TO_PTR: u32 = 120;
const OP_IADD: u32 = 128;
const OP_SHIFT_LEFT_LOGICAL: u32 = 196;
const OP_BITWISE_AND: u32 = 199;
const DEC_BINDING: u32 = 33;
const DEC_DESCRIPTOR_SET: u32 = 34;
const CAP_INT64: u32 = 11;
const CAP_PSB: u32 = 5347;
const ADDRESSING_PSB64: u32 = 5348;
const SC_PSB: u32 = 5349;
const MEM_ALIGNED: u32 = 2;
const EXT_PSB: &str = "SPV_KHR_physical_storage_buffer";
/// (MEM7) Entries of the ring of new marks after the count (a power of two); an entry the host took is `RING_FREE`.
const RING: u32 = 1 << 16;
const RING_FREE: u32 = u32::MAX;

/// `NXGFX_POOL_READS=1`, or the release on (it needs the marks).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_POOL_READS").as_deref() == Ok("1") || release_on())
}

/// (MEM6) The release: images no shader read through the pool for `NXGFX_POOL_RELEASE_S` seconds (60) go
/// (`release_period`); a read of one makes it again (`frame`). `NXGFX_POOL_RELEASE=1`; off by default (MEM7: its
/// memory now goes back to the driver, `arena`, but a standing stall in `m7-cas3-warm` is not explained yet).
pub fn release_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_POOL_RELEASE").as_deref() == Ok("1"))
}

fn idle_frames() -> u64 {
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("NXGFX_POOL_RELEASE_S").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(60) * 60
    })
}

fn ins(op: u32, ops: &[u32]) -> Vec<u32> {
    let mut v = Vec::with_capacity(ops.len() + 1);
    v.push(((ops.len() as u32 + 1) << 16) | op);
    v.extend_from_slice(ops);
    v
}

fn string_words(s: &str) -> Vec<u32> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    while b.len() % 4 != 0 {
        b.push(0);
    }
    b.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// `words` with a store of 1 at `bitmap[id & (ids - 1)]` (`addr`: the bitmap's device address; `ids` a power of two)
/// after each access chain into the variables decorated set `set` and one of `bindings`; the number of stores added.
/// None when the module has no such access.
pub fn instrument(words: &[u32], addr: u64, ids: u64, set: u32, bindings: &[u32]) -> Option<(Vec<u32>, usize)> {
    if words.len() < 5 || !ids.is_power_of_two() {
        return None;
    }
    let mut bound = words[3];
    // one pass: what the module declares
    let (mut sets, mut binds) = (std::collections::HashMap::new(), std::collections::HashMap::new());
    let (mut caps, mut has_ext) = (Vec::new(), false);
    let (mut uint, mut ulong, mut ptr, mut boolt) = (None, None, None, None);
    let mut first_fn = None;
    let mut chains = Vec::new();
    // (MEM6) the block each access is in, and the blocks that are loop headers (their OpLoopMerge must stay in the
    // block a back edge targets, so the mark is not split out there: it stays a plain store)
    let (mut label, mut loop_heads) = (0u32, std::collections::HashSet::new());
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        let op = words[i] & 0xffff;
        if n == 0 || i + n > words.len() {
            return None;
        }
        let o = &words[i + 1..i + n];
        match op {
            OP_CAPABILITY => caps.push(o[0]),
            OP_EXTENSION => has_ext |= o == &string_words(EXT_PSB)[..],
            OP_DECORATE if o.len() >= 3 && o[1] == DEC_DESCRIPTOR_SET => {
                sets.insert(o[0], o[2]);
            }
            OP_DECORATE if o.len() >= 3 && o[1] == DEC_BINDING => {
                binds.insert(o[0], o[2]);
            }
            OP_TYPE_INT if o[1] == 32 && o[2] == 0 => uint = uint.or(Some(o[0])),
            OP_TYPE_INT if o[1] == 64 && o[2] == 0 => ulong = ulong.or(Some(o[0])),
            OP_TYPE_BOOL => boolt = boolt.or(Some(o[0])),
            OP_FUNCTION => first_fn = first_fn.or(Some(i)),
            OP_LABEL => label = o[0],
            OP_LOOP_MERGE => {
                loop_heads.insert(label);
            }
            OP_ACCESS_CHAIN | OP_IN_BOUNDS_ACCESS_CHAIN if o.len() >= 4 => chains.push((i, label, o[2], o[3])),
            _ => {}
        }
        i += n;
    }
    let target = |v: u32| sets.get(&v) == Some(&set) && binds.get(&v).is_some_and(|b| bindings.contains(b));
    let chains: Vec<_> = chains.into_iter().filter(|c| target(c.2)).collect();
    if chains.is_empty() {
        return None;
    }
    let first_fn = first_fn?;
    let mut new_id = || {
        bound += 1;
        bound - 1
    };
    // the declarations this needs, before the first function
    let mut decls = Vec::new();
    let uint = uint.unwrap_or_else(|| {
        let id = new_id();
        decls.extend(ins(OP_TYPE_INT, &[id, 32, 0]));
        id
    });
    let ulong = ulong.unwrap_or_else(|| {
        let id = new_id();
        decls.extend(ins(OP_TYPE_INT, &[id, 64, 0]));
        id
    });
    // an existing PhysicalStorageBuffer pointer to uint is reused (a type may be declared once)
    let mut j = 5;
    while j < first_fn {
        let n = (words[j] >> 16) as usize;
        if words[j] & 0xffff == OP_TYPE_POINTER && words[j + 2] == SC_PSB && words[j + 3] == uint {
            ptr = Some(words[j + 1]);
        }
        j += n;
    }
    let ptr = ptr.unwrap_or_else(|| {
        let id = new_id();
        decls.extend(ins(OP_TYPE_POINTER, &[id, SC_PSB, uint]));
        id
    });
    let boolt = boolt.unwrap_or_else(|| {
        let id = new_id();
        decls.extend(ins(OP_TYPE_BOOL, &[id]));
        id
    });
    let (cbase, cmask, ctwo, cone, czero) = (new_id(), new_id(), new_id(), new_id(), new_id());
    decls.extend(ins(OP_CONSTANT, &[ulong, cbase, addr as u32, (addr >> 32) as u32]));
    decls.extend(ins(OP_CONSTANT, &[ulong, cmask, (ids - 1) as u32, ((ids - 1) >> 32) as u32]));
    decls.extend(ins(OP_CONSTANT, &[ulong, ctwo, 2, 0]));
    decls.extend(ins(OP_CONSTANT, &[uint, cone, 1]));
    decls.extend(ins(OP_CONSTANT, &[uint, czero, 0]));
    // the word after the IDs counts the marks made (a store into a word that was 0): the host reads that one word a
    // frame to know whether anything new was read
    let count_at = addr + ids * 4;
    let ccount = new_id();
    decls.extend(ins(OP_CONSTANT, &[ulong, ccount, count_at as u32, (count_at >> 32) as u32]));
    // (MEM7) and each such mark writes its ID into the ring after the count, at the count's old value: the host reads
    // only the new entries, not the released IDs' words (each an uncached read over the bus)
    let ring_at = count_at + 4;
    let (cring, cringmask) = (new_id(), new_id());
    decls.extend(ins(OP_CONSTANT, &[ulong, cring, ring_at as u32, (ring_at >> 32) as u32]));
    decls.extend(ins(OP_CONSTANT, &[uint, cringmask, RING - 1]));
    // a block split by a mark: its original label -> the label of its last part (its successors' OpPhi name it)
    let mut renamed: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();

    let mut out = Vec::with_capacity(words.len() + decls.len() + chains.len() * 30 + 16);
    out.extend_from_slice(&words[..5]);
    let mut next = chains.iter().peekable();
    let mut added = 0;
    let mut i = 5;
    let mut caps_done = false;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        let op = words[i] & 0xffff;
        // after the capabilities: the two this needs, and the extension
        if !caps_done && op != OP_CAPABILITY {
            caps_done = true;
            for c in [CAP_INT64, CAP_PSB] {
                if !caps.contains(&c) {
                    out.extend(ins(OP_CAPABILITY, &[c]));
                }
            }
            if !has_ext {
                out.extend(ins(OP_EXTENSION, &string_words(EXT_PSB)));
            }
        }
        if i == first_fn {
            out.extend_from_slice(&decls);
        }
        if op == OP_MEMORY_MODEL {
            out.extend(ins(OP_MEMORY_MODEL, &[ADDRESSING_PSB64, words[i + 2]]));
            i += n;
            continue;
        }
        out.extend_from_slice(&words[i..i + n]);
        if next.peek().is_some_and(|c| c.0 == i) {
            let c = next.next().unwrap();
            let (wide, masked, off, at, p) = (new_id(), new_id(), new_id(), new_id(), new_id());
            out.extend(ins(OP_UCONVERT, &[ulong, wide, c.3]));
            out.extend(ins(OP_BITWISE_AND, &[ulong, masked, wide, cmask]));
            out.extend(ins(OP_SHIFT_LEFT_LOGICAL, &[ulong, off, masked, ctwo]));
            out.extend(ins(OP_IADD, &[ulong, at, cbase, off]));
            out.extend(ins(OP_CONVERT_U_TO_PTR, &[ptr, p, at]));
            if loop_heads.contains(&c.1) {
                out.extend(ins(OP_STORE, &[p, cone, MEM_ALIGNED, 4]));
            } else {
                // (MEM6) read the word first and store only when it is 0: nearly every read then costs a load, not a
                // store from every pixel (the plain store cost Ocarina's house 1 ms of GPU a frame; MEM5)
                let (old, zero, then, merge) = (new_id(), new_id(), new_id(), new_id());
                out.extend(ins(OP_LOAD, &[uint, old, p, MEM_ALIGNED, 4]));
                out.extend(ins(OP_IEQUAL, &[boolt, zero, old, czero]));
                out.extend(ins(OP_SELECTION_MERGE, &[merge, 0]));
                out.extend(ins(OP_BRANCH_CONDITIONAL, &[zero, then, merge]));
                out.extend(ins(OP_LABEL, &[then]));
                // (MEM7) the word claimed with a compare-exchange 0 -> 1: of the invocations that all saw 0 (a whole
                // wave reading a new ID), only the one that set it counts and appends; with a plain store each did,
                // and one new ID filled the ring with thousands of entries (4.2 million in a run, `m7-ring1`)
                let (cas, won, then2, merge2) = (new_id(), new_id(), new_id(), new_id());
                out.extend(ins(OP_ATOMIC_COMPARE_EXCHANGE, &[uint, cas, p, cone, czero, czero, cone, czero]));
                out.extend(ins(OP_IEQUAL, &[boolt, won, cas, czero]));
                out.extend(ins(OP_SELECTION_MERGE, &[merge2, 0]));
                out.extend(ins(OP_BRANCH_CONDITIONAL, &[won, then2, merge2]));
                out.extend(ins(OP_LABEL, &[then2]));
                // the count (device scope, no ordering: the host reads it after the submission completed)
                let (pc, r) = (new_id(), new_id());
                out.extend(ins(OP_CONVERT_U_TO_PTR, &[ptr, pc, ccount]));
                out.extend(ins(OP_ATOMIC_IADD, &[uint, r, pc, cone, czero, cone]));
                // (MEM7) ring[old count % RING] = the ID
                let (ri, rw, roff, rat, rp, idw) = (new_id(), new_id(), new_id(), new_id(), new_id(), new_id());
                out.extend(ins(OP_BITWISE_AND, &[uint, ri, r, cringmask]));
                out.extend(ins(OP_UCONVERT, &[ulong, rw, ri]));
                out.extend(ins(OP_SHIFT_LEFT_LOGICAL, &[ulong, roff, rw, ctwo]));
                out.extend(ins(OP_IADD, &[ulong, rat, cring, roff]));
                out.extend(ins(OP_CONVERT_U_TO_PTR, &[ptr, rp, rat]));
                out.extend(ins(OP_UCONVERT, &[uint, idw, masked]));
                out.extend(ins(OP_STORE, &[rp, idw, MEM_ALIGNED, 4]));
                out.extend(ins(OP_BRANCH, &[merge2]));
                out.extend(ins(OP_LABEL, &[merge2]));
                out.extend(ins(OP_BRANCH, &[merge]));
                out.extend(ins(OP_LABEL, &[merge]));
                renamed.insert(c.1, merge);
            }
            added += 1;
        }
        i += n;
    }
    out[3] = bound;
    // the successors of a split block name its last part in their OpPhi
    if !renamed.is_empty() {
        let mut k = 5;
        while k < out.len() {
            let n = (out[k] >> 16) as usize;
            if out[k] & 0xffff == OP_PHI {
                let mut j = k + 4;
                while j < k + n {
                    if let Some(&m) = renamed.get(&out[j]) {
                        out[j] = m;
                    }
                    j += 2;
                }
            }
            k += n;
        }
    }
    Some((out, added))
}

/// The bitmap: (mapped words, device address, IDs). Made at the first instrumented module.
struct Bitmap {
    buf: super::Buf,
    ids: u64,
}
unsafe impl Send for Bitmap {}
static BITMAP: Mutex<Option<Bitmap>> = Mutex::new(None);
static FAILED: AtomicBool = AtomicBool::new(false);
/// IDs read since the start (the memory line's periods folded in).
static SEEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// The bitmap's device address and size in IDs, made now if it is not yet; None without one.
fn bitmap() -> Option<(u64, u64)> {
    if FAILED.load(Ordering::Relaxed) {
        return None;
    }
    let g = super::Gpu::try_get()?;
    let mut b = BITMAP.lock().unwrap();
    if b.is_none() {
        let ids = (g.layout.tex_cap as u64).next_power_of_two();
        // device-local and host-visible (ReBAR): every pixel's store stays in video memory. In system memory
        // (GpuToCpu) each went over PCIe and the house ran at 3.4 FPS (GPU 270 ms a frame; `m5-reads-saved`)
        // the IDs' words, the count after them and the ring of new marks after it (`instrument`)
        let bytes = (ids + 1 + RING as u64) * 4;
        match g.buffer(bytes, ash::vk::BufferUsageFlags::STORAGE_BUFFER, gpu_allocator::MemoryLocation::CpuToGpu, "pool reads") {
            Ok(buf) if buf.addr != 0 && !buf.ptr.is_null() => {
                unsafe { core::ptr::write_bytes(buf.ptr, 0, ((ids + 1) * 4) as usize) };
                // the ring's entries free
                unsafe { core::ptr::write_bytes(buf.ptr.add(((ids + 1) * 4) as usize), 0xff, RING as usize * 4) };
                crate::vklog!("pool reads: shaders that index the texture pool mark the IDs they read ({ids} IDs; NXGFX_POOL_READS)");
                *b = Some(Bitmap { buf, ids });
            }
            _ => {
                FAILED.store(true, Ordering::Relaxed);
                crate::log::red_once("pool reads: no host-visible buffer with a device address for the bitmap");
                return None;
            }
        }
    }
    b.as_ref().map(|b| (b.buf.addr, b.ids))
}

/// `words` instrumented (see the module) when the switch is on and it reads the pool; else None.
pub fn module(words: &[u32]) -> Option<Vec<u32>> {
    if !on() {
        return None;
    }
    let (addr, ids) = bitmap()?;
    let (w, n) = instrument(words, addr, ids, super::layout::POOL_SET, &[super::layout::B_TEX, super::layout::B_IMG])?;
    static MODS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let m = MODS.fetch_add(1, Ordering::Relaxed) + 1;
    if m.is_power_of_two() {
        crate::vklog!("pool reads: {m} modules marked so far (this one {n} pool access(es))");
    }
    Some(w)
}

/// (MEM6) What the release keeps: when each ID was last read (frame), when it was first seen naming its serial, and
/// the released IDs with their registrations.
#[derive(Default)]
struct Rel {
    last_read: std::collections::HashMap<i32, u64>,
    first_seen: std::collections::HashMap<i32, (u64, u64)>,
    released: std::collections::HashMap<i32, (crate::nvn::obj::tex_t, Option<crate::nvn::obj::view_t>, u64)>,
    count_seen: u32,
    load: bool,
    n_released: u64,
    bytes_released: u64,
    n_reread: u64,
    n_restored: u64,
    /// made again for a bound use (no stand-in)
    n_bound: u64,
    /// (MEM7) the frame a draw last bound each released ID before its release (absent: never bound)
    was_bound: std::collections::HashMap<i32, u64>,
    /// (MEM7) bound comebacks of IDs a draw had bound before their release, the time their remakes took in all
    /// (ns) and the worst
    n_bound_before: u64,
    bound_ns: u64,
    bound_worst_ns: u64,
    /// (MEM7) the ring of new marks: time reading it (ns) and entries taken; the period's scan of the bitmap: time
    /// (ns) and the worst; released IDs found read only there (a loop header's mark)
    ring_ns: u64,
    ring_n: u64,
    scan_ns: u64,
    scan_worst_ns: u64,
    n_reread_period: u64,
}

static REL: Mutex<Option<Rel>> = Mutex::new(None);

/// A shader indexing the pool made `n` waiting images at once (`image::materialize_all`): a scene's load. Every
/// released image comes back at the next frame, so a texture's first use after a load never finds it gone.
pub fn note_load(n: usize) {
    if release_on() && n >= 256 {
        REL.lock().unwrap().get_or_insert_with(Rel::default).load = true;
    }
}

/// Whether ID `id`, first seen at `first` and last read at `last` (if ever), has gone unread `idle` frames at `now`.
fn idle(now: u64, first: u64, last: Option<u64>, idle: u64) -> bool {
    now.saturating_sub(last.unwrap_or(0).max(first)) >= idle
}

/// (MEM7) The ring's entries from `from` up to the count `to` (wrapping counters): the IDs written, each entry taken
/// set free again; stops at an entry not written yet (the GPU counted it but its store has not landed). With `read`
/// false the entries are only set free (nothing released to look for). Returns the IDs and where it stopped. Past a
/// whole ring behind, the oldest are lost (they were overwritten).
fn drain_ring(ring: &mut [u32], from: u32, to: u32, read: bool) -> (Vec<u32>, u32) {
    let n = ring.len() as u32;
    let mut cur = if to.wrapping_sub(from) > n { to.wrapping_sub(n) } else { from };
    let mut ids = Vec::new();
    while cur != to {
        let e = &mut ring[(cur & (n - 1)) as usize];
        if read {
            // SAFETY: a word of the mapping (or the test's slice)
            let v = unsafe { core::ptr::read_volatile(e) };
            if v == RING_FREE {
                break;
            }
            ids.push(v);
        }
        unsafe { core::ptr::write_volatile(e, RING_FREE) };
        cur = cur.wrapping_add(1);
    }
    (ids, cur)
}

/// Once a frame (a present): released IDs a shader read since are made again for the next submission (their slots
/// named the zero stand-in for the submissions that read them), found in the ring of new marks (one uncached read for
/// the count and one per new mark; MEM6 read every released ID's word whenever the count moved, ~5,000 reads over
/// the bus a frame while Link walked, and the frames went to 0.4-0.8 s where many new IDs were read); after a load,
/// every released one. A read through a loop header's mark (no count, no ring entry) is found at the period
/// (`release_period`).
pub fn frame(g: &super::Gpu) {
    if !release_on() {
        return;
    }
    let todo: Vec<(i32, crate::nvn::obj::tex_t, Option<crate::nvn::obj::view_t>, u64)> = {
        let mut r = REL.lock().unwrap();
        let Some(r) = r.as_mut() else { return };
        let fresh = {
            let b = BITMAP.lock().unwrap();
            let Some(b) = b.as_ref() else { return };
            // SAFETY: the bitmap's mapping: ids words, the count, then the ring
            let all = unsafe { core::slice::from_raw_parts_mut(b.buf.ptr as *mut u32, b.ids as usize + 1 + RING as usize) };
            let (head, ring) = all.split_at_mut(b.ids as usize + 1);
            let c = unsafe { core::ptr::read_volatile(&head[b.ids as usize]) };
            if c == r.count_seen {
                Vec::new()
            } else {
                let t0 = std::time::Instant::now();
                let (ids, at) = drain_ring(ring, r.count_seen, c, !r.released.is_empty() && !r.load);
                r.count_seen = at;
                r.ring_ns += t0.elapsed().as_nanos() as u64;
                r.ring_n += ids.len() as u64;
                ids
            }
        };
        if r.released.is_empty() {
            r.load = false;
            return;
        }
        if std::mem::take(&mut r.load) {
            let all: Vec<_> = r.released.drain().map(|(id, (t, v, s))| (id, t, v, s)).collect();
            r.n_restored += all.len() as u64;
            all
        } else {
            let mut read: Vec<i32> =
                fresh.into_iter().map(|v| v as i32).filter(|id| r.released.contains_key(id)).collect();
            read.sort_unstable();
            read.dedup();
            r.n_reread += read.len() as u64;
            read.into_iter()
                .filter_map(|id| r.released.remove(&id).map(|(t, v, s)| (id, t, v, s)))
                .collect()
        }
    };
    let f = super::present::frames();
    for (id, t, v, serial) in todo {
        // the slot still names that texture and its stand-in (not registered again since)
        if g.tables.tex_at(id).map(|e| e.0) == Some(serial) && g.tables.placeholder_at(id) {
            static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if SAID.fetch_add(1, Ordering::Relaxed) < 64 {
                crate::vklog!("pool release: ID {id} (ser{serial}, {}x{}) read again at frame {f}: made again (its slot named the zero stand-in for that frame)", t.d.width, t.d.height);
            }
            g.remake_unread(id, &t, v);
        }
    }
}

/// The frame each ID was last bound by a draw (a stage binding: `exec::tex_view`), by ID modulo its size.
static BOUND: std::sync::OnceLock<Box<[std::sync::atomic::AtomicU32]>> = std::sync::OnceLock::new();
const BOUND_N: usize = 1 << 18;

/// A draw binds texture ID `id` (`exec::tex_view`, every lookup, kept views included): a use the marks do not see.
/// Bound IDs are not released: a first release run without this let go textures a draw bound every frame through its
/// stage set, and each came back at its next bind, 7,151 times (`20261129-170753-m6-release3-oot`: the walk at
/// 43.8 FPS).
#[inline]
pub fn touch(id: i32) {
    if !release_on() {
        return;
    }
    let b = BOUND.get_or_init(|| (0..BOUND_N).map(|_| std::sync::atomic::AtomicU32::new(0)).collect());
    b[id as u32 as usize & (BOUND_N - 1)].store(super::present::frames() as u32, Ordering::Relaxed);
}

fn bound_at(id: i32) -> Option<u64> {
    let f = BOUND.get()?[id as u32 as usize & (BOUND_N - 1)].load(Ordering::Relaxed);
    (f != 0).then_some(f as u64)
}

/// Whether ID `id`'s image is one the release let go.
pub fn released(id: i32) -> bool {
    release_on() && REL.lock().unwrap().as_ref().is_some_and(|r| r.released.contains_key(&id))
}

/// A bound use of ID `id` (a stage binding: the CPU sees it before the draw), whose image the release let go: made
/// again now, so the draw binds it, not the zero stand-in (`exec::tex_view_uncached`). The first release run bound
/// the stand-in at every such use, 6,988 times (`20261129-165607-m6-release-oot`): the marks see pool-indexed reads
/// only. Whether it was made.
pub fn bound_use(g: &super::Gpu, id: i32) -> bool {
    let (e, before) = {
        let mut r = REL.lock().unwrap();
        let Some(r) = r.as_mut() else { return false };
        let e = r.released.remove(&id);
        let before = r.was_bound.remove(&id);
        if e.is_some() {
            r.n_bound += 1;
            r.n_bound_before += before.is_some() as u64;
            r.last_read.insert(id, super::present::frames());
        }
        (e, before)
    };
    let Some((t, v, serial)) = e else { return false };
    if g.tables.tex_at(id).map(|e| e.0) != Some(serial) {
        return false;
    }
    let t0 = std::time::Instant::now();
    g.remake_unread(id, &t, v);
    let ns = t0.elapsed().as_nanos() as u64;
    {
        let mut r = REL.lock().unwrap();
        if let Some(r) = r.as_mut() {
            r.bound_ns += ns;
            r.bound_worst_ns = r.bound_worst_ns.max(ns);
        }
    }
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 200 {
        let f = super::present::frames();
        crate::vklog!(
            "pool release: ID {id} (ser{serial}, {}x{} fmt {:#x}) bound again at frame {f}: made again in {:.2} ms ({})",
            t.d.width,
            t.d.height,
            t.d.format,
            ns as f64 / 1e6,
            match before {
                Some(b) => format!("a draw last bound it at frame {b} before its release"),
                None => "no draw had bound it before its release".to_string(),
            }
        );
    }
    !g.tables.placeholder_at(id)
}

/// (MEM6) A bound slot that names the zero stand-in while its texture object's image is live (made again for another
/// of its IDs, `bound_use` / `frame`, after the release scrubbed every slot naming it): pointed at that image again.
/// `20261129-170753-m6-release3-oot` bound the stand-in at ID 707 twice that way ("whose image went (a placeholder:
/// live)"). Whether it was.
pub fn rebind_live(g: &super::Gpu, id: i32) -> bool {
    if !release_on() {
        return false;
    }
    let Some((serial, v)) = g.tables.tex_at(id) else { return false };
    let t = g.images.lock().unwrap().by_serial.get(&serial).map(|im| im.tex);
    let Some(t) = t else { return false };
    g.remake_unread(id, &t, v);
    !g.tables.placeholder_at(id)
}

/// The period (the memory line): the IDs read in it noted; images whose every slot went unread for `idle_frames`
/// since it was first seen or last read are released (at most 1,024 a period).
fn release_period(g: &super::Gpu, read: &[u64]) -> String {
    let f = super::present::frames();
    let mut r = REL.lock().unwrap();
    let r = r.get_or_insert_with(Rel::default);
    for &id in read {
        r.last_read.insert(id as i32, f);
    }
    // (MEM7) released IDs read through a loop header's mark (no ring entry: `frame` did not see them): made again now
    let late: Vec<(i32, crate::nvn::obj::tex_t, Option<crate::nvn::obj::view_t>, u64)> = read
        .iter()
        .filter_map(|&id| r.released.remove(&(id as i32)).map(|(t, v, s)| (id as i32, t, v, s)))
        .collect();
    r.n_reread_period += late.len() as u64;
    for (id, t, v, serial) in late {
        if g.tables.tex_at(id).map(|e| e.0) == Some(serial) && g.tables.placeholder_at(id) {
            crate::vklog!("pool release: ID {id} (ser{serial}, {}x{}) read again (seen at the period: a loop's read): made again", t.d.width, t.d.height);
            g.remake_unread(id, &t, v);
        }
    }
    let slots = g.tables.texture_slots();
    let mut by_serial: std::collections::HashMap<u64, Vec<(i32, Option<crate::nvn::obj::view_t>)>> = Default::default();
    // a released ID registered again since (another texture there now) is no longer ours to make again
    let slot_of: std::collections::HashMap<i32, u64> = slots.iter().map(|e| (e.0, e.1)).collect();
    r.released.retain(|id, e| slot_of.get(id) == Some(&e.2));
    for (id, serial, v) in slots {
        let e = r.first_seen.entry(id).or_insert((serial, f));
        if e.0 != serial {
            *e = (serial, f);
        }
        by_serial.entry(serial).or_default().push((id, v));
    }
    let lim = idle_frames();
    let mut cands: Vec<(u64, Vec<(i32, Option<crate::nvn::obj::view_t>)>)> = by_serial
        .into_iter()
        .filter(|(_, ids)| {
            ids.iter().all(|(id, _)| {
                let used = r.last_read.get(id).copied().max(bound_at(*id));
                !r.released.contains_key(id) && idle(f, r.first_seen[id].1, used, lim)
            })
        })
        .collect();
    cands.truncate(1024);
    let texs: Vec<Option<crate::nvn::obj::tex_t>> = {
        let imgs = g.images.lock().unwrap();
        cands.iter().map(|(s, _)| imgs.by_serial.get(s).map(|im| im.tex)).collect()
    };
    let (mut n, mut bytes) = (0u64, 0u64);
    for ((serial, ids), t) in cands.into_iter().zip(texs) {
        let Some(t) = t else { continue };
        if let Some(b) = g.release_unread(serial) {
            n += 1;
            bytes += b;
            for (id, v) in ids {
                r.released.insert(id, (t, v, serial));
                if let Some(b) = bound_at(id) {
                    r.was_bound.insert(id, b);
                }
            }
        }
    }
    r.was_bound.retain(|id, _| r.released.contains_key(id));
    r.n_released += n;
    r.bytes_released += bytes;
    format!(
        "; release: {n} images ({} MB) released in this period, {} ({} MB) in all; {} IDs released now ({} of them bound by a draw before); read again through the pool {} (a frame's stand-in each), made again for a bound use {} ({} bound by a draw before their release; remade in {:.1} ms in all, worst {:.2} ms), read again seen only at the period {}, restored at a load {}; new-mark ring {} entries read in {:.1} ms in all; bitmap scans {:.1} ms in all, worst {:.2} ms{}",
        bytes >> 20,
        r.n_released,
        r.bytes_released >> 20,
        r.released.len(),
        r.was_bound.len(),
        r.n_reread,
        r.n_bound,
        r.n_bound_before,
        r.bound_ns as f64 / 1e6,
        r.bound_worst_ns as f64 / 1e6,
        r.n_reread_period,
        r.n_restored,
        r.ring_n,
        r.ring_ns as f64 / 1e6,
        r.scan_ns as f64 / 1e6,
        r.scan_worst_ns as f64 / 1e6,
        super::arena::line()
    )
}

/// The IDs set in `words`, cleared. (MEM7) The words are copied out in one block first (a mapping of video memory:
/// one word at a time each read is its own trip over the bus) and only the set ones are written back.
fn take(words: &mut [u32]) -> Vec<u64> {
    let mut copy = vec![0u32; words.len()];
    // SAFETY: `words` and `copy` are as long and do not overlap
    unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), copy.as_mut_ptr(), words.len()) };
    let mut v = Vec::new();
    for (i, &w) in copy.iter().enumerate() {
        if w != 0 {
            v.push(i as u64);
            // SAFETY: a word of `words`
            unsafe { core::ptr::write_volatile(&mut words[i], 0) };
        }
    }
    v
}

/// The period's line (the memory line): IDs read in it and since the start, and of those how many have an image and
/// its bytes, against the live images. None when the switch is off.
pub fn line(g: &super::Gpu) -> Option<String> {
    if !on() {
        return None;
    }
    // the released IDs read since the last frame first (the take below clears their words)
    frame(g);
    let now = {
        let b = BITMAP.lock().unwrap();
        let b = b.as_ref()?;
        // SAFETY: the bitmap's mapping, ids words long; the GPU only stores 1 into it
        let words = unsafe { core::slice::from_raw_parts_mut(b.buf.ptr as *mut u32, b.ids as usize) };
        let t0 = std::time::Instant::now();
        (take(words), t0.elapsed().as_nanos() as u64)
    };
    let (now, ns) = now;
    // (the release's lock after the bitmap's is let go: `frame` takes them the other way round)
    if let Some(r) = REL.lock().unwrap().as_mut() {
        r.scan_ns += ns;
        r.scan_worst_ns = r.scan_worst_ns.max(ns);
    }
    let mut seen = SEEN.lock().unwrap();
    seen.extend(now.iter().copied());
    seen.sort_unstable();
    seen.dedup();
    let sized = |ids: &[u64]| -> (usize, u64) {
        let imgs = g.images.lock().unwrap();
        let mut n = 0;
        let mut bytes = 0;
        for &id in ids {
            let Some((serial, _)) = g.tables.tex_at(id as i32) else { continue };
            if let Some(im) = imgs.by_serial.get(&serial) {
                n += 1;
                bytes += im.alloc.as_ref().map_or(0, |a| a.size());
            }
        }
        (n, bytes)
    };
    let (pn, pb) = sized(&now);
    let (sn, sb) = sized(&seen);
    let (live, live_bytes) = {
        let imgs = g.images.lock().unwrap();
        (
            imgs.by_serial.len(),
            imgs.by_serial.values().map(|im| im.alloc.as_ref().map_or(0, |a| a.size())).sum::<u64>(),
        )
    };
    drop(seen);
    let rel = if release_on() { release_period(g, &now) } else { String::new() };
    let seen = SEEN.lock().unwrap().len();
    Some(format!(
        "pool reads: {} IDs read in this period ({pn} with an image, {} MB), {seen} since the start ({sn} with an image, {} MB); live images {live}, {} MB{rel}",
        now.len(),
        pb >> 20,
        sb >> 20,
        live_bytes >> 20
    ))
}

#[cfg(test)]
mod tests {
    fn module_with_pool_access() -> Vec<u32> {
        let mut w = vec![0x0723_0203, 0x0001_0500, 0, 20, 0];
        w.extend(super::ins(super::OP_CAPABILITY, &[1]));
        w.extend(super::ins(super::OP_MEMORY_MODEL, &[0, 1]));
        w.extend(super::ins(super::OP_DECORATE, &[10, super::DEC_DESCRIPTOR_SET, 6]));
        w.extend(super::ins(super::OP_DECORATE, &[10, super::DEC_BINDING, 0]));
        w.extend(super::ins(super::OP_DECORATE, &[11, super::DEC_DESCRIPTOR_SET, 1]));
        w.extend(super::ins(super::OP_DECORATE, &[11, super::DEC_BINDING, 0]));
        w.extend(super::ins(super::OP_TYPE_INT, &[2, 32, 1]));
        w.extend(super::ins(super::OP_FUNCTION, &[3, 4, 0, 5]));
        // %12 = chain into the pool (%10) at %7; %13 = chain into another variable (%11)
        w.extend(super::ins(super::OP_ACCESS_CHAIN, &[6, 12, 10, 7]));
        w.extend(super::ins(super::OP_ACCESS_CHAIN, &[6, 13, 11, 7]));
        w
    }

    /// MEM5: an access chain into the pool variable (set 6, binding 0) gets the mark after it; one into another
    /// variable does not; the module gains Int64, PhysicalStorageBufferAddresses, the extension, PSB64 addressing,
    /// its types and constants before the first function, and its bound covers every new id.
    #[test]
    fn a_pool_access_is_marked_and_the_module_declares_what_the_mark_needs() {
        let w = module_with_pool_access();
        let (out, n) = super::instrument(&w, 0x1234_5678_9abc, 1 << 18, 6, &[0, 2]).unwrap();
        assert_eq!(n, 1);
        let mut ops = Vec::new();
        let mut i = 5;
        let mut max_id = 0;
        while i < out.len() {
            let len = (out[i] >> 16) as usize;
            ops.push((out[i] & 0xffff, out[i + 1..i + len].to_vec()));
            i += len;
        }
        let op_at = |op: u32| ops.iter().position(|o| o.0 == op).unwrap();
        assert!(ops.iter().any(|o| o.0 == super::OP_CAPABILITY && o.1 == [super::CAP_INT64]));
        assert!(ops.iter().any(|o| o.0 == super::OP_CAPABILITY && o.1 == [super::CAP_PSB]));
        assert!(ops.iter().any(|o| o.0 == super::OP_EXTENSION));
        assert_eq!(ops[op_at(super::OP_MEMORY_MODEL)].1, vec![super::ADDRESSING_PSB64, 1]);
        // the types and constants come before the function, the store right after the pool's chain and before the other
        let f = op_at(super::OP_FUNCTION);
        assert!(op_at(super::OP_CONSTANT) < f);
        let chains: Vec<usize> = ops.iter().enumerate().filter(|o| o.1 .0 == super::OP_ACCESS_CHAIN).map(|o| o.0).collect();
        let store = op_at(super::OP_STORE);
        assert!(chains[0] < store && store < chains[1]);
        assert_eq!(ops[store].1[2..], [super::MEM_ALIGNED, 4]);
        // the base address is baked in, low word first
        assert!(ops.iter().any(|o| o.0 == super::OP_CONSTANT && o.1[2..] == [0x5678_9abc, 0x1234]));
        for (op, o) in &ops {
            if matches!(*op, super::OP_UCONVERT | super::OP_BITWISE_AND | super::OP_IADD | super::OP_CONSTANT) {
                max_id = max_id.max(o[1]);
            }
        }
        assert!(out[3] > max_id, "bound {} covers id {max_id}", out[3]);
    }

    /// MEM6: the mark loads the word and stores only under a branch, in a block split there (selection merge, branch,
    /// the store's block, the rest's block); a successor's OpPhi then names the rest's block; a loop header's access
    /// keeps the plain store (its OpLoopMerge must stay in the block the back edge targets).
    #[test]
    fn the_mark_stores_only_when_unset_and_a_split_block_keeps_its_phis_right() {
        let mut w = vec![0x0723_0203, 0x0001_0500, 0, 40, 0];
        w.extend(super::ins(super::OP_MEMORY_MODEL, &[0, 1]));
        w.extend(super::ins(super::OP_DECORATE, &[10, super::DEC_DESCRIPTOR_SET, 6]));
        w.extend(super::ins(super::OP_DECORATE, &[10, super::DEC_BINDING, 0]));
        w.extend(super::ins(super::OP_TYPE_INT, &[2, 32, 1]));
        w.extend(super::ins(super::OP_FUNCTION, &[3, 4, 0, 5]));
        // block %20: the access, then a branch to %21, whose phi names %20
        w.extend(super::ins(super::OP_LABEL, &[20]));
        w.extend(super::ins(super::OP_ACCESS_CHAIN, &[6, 12, 10, 7]));
        w.extend(super::ins(super::OP_BRANCH, &[21]));
        w.extend(super::ins(super::OP_LABEL, &[21]));
        w.extend(super::ins(super::OP_PHI, &[2, 30, 7, 20]));
        // block %22: a loop header with an access
        w.extend(super::ins(super::OP_LOOP_MERGE, &[23, 24, 0]));
        w.extend(super::ins(super::OP_BRANCH, &[22]));
        w.extend(super::ins(super::OP_LABEL, &[22]));
        w.extend(super::ins(super::OP_LOOP_MERGE, &[23, 24, 0]));
        w.extend(super::ins(super::OP_ACCESS_CHAIN, &[6, 13, 10, 7]));
        w.extend(super::ins(super::OP_BRANCH, &[23]));
        let (out, n) = super::instrument(&w, 0x1000, 1 << 18, 6, &[0]).unwrap();
        assert_eq!(n, 2);
        let mut ops = Vec::new();
        let mut i = 5;
        while i < out.len() {
            let len = (out[i] >> 16) as usize;
            ops.push((out[i] & 0xffff, out[i + 1..i + len].to_vec()));
            i += len;
        }
        let first_chain = ops.iter().position(|o| o.0 == super::OP_ACCESS_CHAIN).unwrap();
        let seq: Vec<u32> = ops[first_chain + 1..first_chain + 30].iter().map(|o| o.0).collect();
        let at = |op: u32| seq.iter().position(|&x| x == op).unwrap();
        assert!(at(super::OP_LOAD) < at(super::OP_SELECTION_MERGE));
        assert!(at(super::OP_SELECTION_MERGE) + 1 == at(super::OP_BRANCH_CONDITIONAL));
        assert!(at(super::OP_BRANCH_CONDITIONAL) < at(super::OP_STORE));
        // the rest of block %20 is in the selection's merge block, and the phi names it
        let merge = ops[first_chain + 1 + at(super::OP_SELECTION_MERGE)].1[0];
        let phi = ops.iter().find(|o| o.0 == super::OP_PHI).unwrap();
        assert_eq!(phi.1[3], merge, "the phi's parent is the split block's last part");
        // the loop header's access: a plain store right after its chain's address, no branch
        let second_chain = ops.iter().rposition(|o| o.0 == super::OP_ACCESS_CHAIN).unwrap();
        let after: Vec<u32> = ops[second_chain + 1..second_chain + 7].iter().map(|o| o.0).collect();
        assert_eq!(after[5], super::OP_STORE);
        assert!(!after.contains(&super::OP_BRANCH_CONDITIONAL));
    }

    /// MEM7: under the mark's branch, after the count's atomic add, the ID (narrowed to 32 bits) is stored at the ring
    /// entry the add's old value names (masked to the ring, word-sized, after the count's address).
    #[test]
    fn a_new_mark_writes_its_id_into_the_ring_at_the_old_count() {
        let w = module_with_pool_access();
        let addr = 0x1000u64;
        let ids = 1u64 << 18;
        let (out, _) = super::instrument(&w, addr, ids, 6, &[0, 2]).unwrap();
        let mut ops = Vec::new();
        let mut i = 5;
        while i < out.len() {
            let len = (out[i] >> 16) as usize;
            ops.push((out[i] & 0xffff, out[i + 1..i + len].to_vec()));
            i += len;
        }
        let ring_at = addr + ids * 4 + 4;
        let cring = ops
            .iter()
            .find(|o| o.0 == super::OP_CONSTANT && o.1[2..] == [ring_at as u32, (ring_at >> 32) as u32])
            .map(|o| o.1[1])
            .expect("the ring's address is baked in");
        let cmask = ops
            .iter()
            .find(|o| o.0 == super::OP_CONSTANT && o.1[2..] == [super::RING - 1])
            .map(|o| o.1[1])
            .expect("the ring's mask");
        let atomic = ops.iter().position(|o| o.0 == super::OP_ATOMIC_IADD).unwrap();
        let old = ops[atomic].1[1];
        // only the invocation whose compare-exchange found 0 counts: CAS, its == 0, a selection, its true block
        let cas = ops.iter().position(|o| o.0 == super::OP_ATOMIC_COMPARE_EXCHANGE).expect("the word is claimed");
        assert!(cas < atomic);
        assert_eq!(ops[cas + 1].0, super::OP_IEQUAL);
        assert_eq!(ops[cas + 1].1[2], ops[cas].1[1]);
        assert_eq!(ops[cas + 2].0, super::OP_SELECTION_MERGE);
        assert_eq!(ops[cas + 3].0, super::OP_BRANCH_CONDITIONAL);
        assert_eq!(ops[cas + 3].1[0], ops[cas + 1].1[1]);
        assert!(!ops[..atomic].iter().any(|o| o.0 == super::OP_STORE), "no plain store of the word any more");
        let after: Vec<&(u32, Vec<u32>)> = ops[atomic + 1..atomic + 9].iter().collect();
        assert_eq!(after[0].0, super::OP_BITWISE_AND);
        assert_eq!(after[0].1[2..], [old, cmask], "the old count masked to the ring");
        assert_eq!(after[3].0, super::OP_IADD);
        assert_eq!(after[3].1[2], cring);
        assert_eq!(after[5].0, super::OP_UCONVERT, "the 64-bit ID narrowed");
        assert_eq!(after[6].0, super::OP_STORE);
        assert_eq!(after[6].1[..2], [after[4].1[1], after[5].1[1]], "the ID stored through the entry's pointer");
        assert_eq!(after[7].0, super::OP_BRANCH, "then the branch to the merge");
    }

    /// MEM7: the host takes the ring's entries from its cursor to the count, frees each, and stops at one the GPU
    /// counted but has not written; without anything to look for it only frees them; past a whole ring behind it
    /// starts a ring before the count.
    #[test]
    fn the_ring_is_drained_up_to_the_count_or_an_unwritten_entry() {
        let free = super::RING_FREE;
        let mut ring = vec![free; 8];
        ring[6] = 40;
        ring[7] = 41;
        ring[0] = 42;
        // counted 6..10 (wrapping at 8); entry 9 (ring[1]) not written yet
        let (ids, at) = super::drain_ring(&mut ring, 6, 10, true);
        assert_eq!((ids, at), (vec![40, 41, 42], 9));
        assert!(ring.iter().all(|&e| e == free), "taken entries are free again");
        ring[1] = 43;
        assert_eq!(super::drain_ring(&mut ring, 9, 10, true), (vec![43], 10));
        // only freed
        ring[2] = 44;
        assert_eq!(super::drain_ring(&mut ring, 10, 11, false), (vec![], 11));
        assert_eq!(ring[2], free);
        // 20 behind an 8-entry ring: from 12
        for e in ring.iter_mut() {
            *e = 7;
        }
        let (ids, at) = super::drain_ring(&mut ring, 0, 20, true);
        assert_eq!((ids.len(), at), (8, 20));
        // counts wrap around u32
        let mut ring = vec![5u32, free, free, free, free, free, free, 9];
        assert_eq!(super::drain_ring(&mut ring, u32::MAX, 1, true), (vec![9, 5], 1));
    }

    #[test]
    fn a_module_without_pool_access_is_left_alone() {
        let mut w = module_with_pool_access();
        // the pool variable decorated another binding (1: samplers)
        w[5 + 2 + 3 + 4 + 3] = 1;
        assert!(super::instrument(&w, 0x1000, 1 << 18, 6, &[0, 2]).is_none());
    }

    /// A real module marked, for `spirv-val` (opt-in): `POOLREADS_SPV=<in.spv> POOLREADS_OUT=<out.spv>
    /// POOLREADS_SET=<set> POOLREADS_BINDING=<binding>`, with the module's own pool array's set and binding.
    #[test]
    #[ignore]
    fn mark_a_module_from_disk() {
        let get = |k: &str| std::env::var(k).unwrap();
        let bytes = std::fs::read(get("POOLREADS_SPV")).unwrap();
        let words: Vec<u32> = bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let (set, b) = (get("POOLREADS_SET").parse().unwrap(), get("POOLREADS_BINDING").parse().unwrap());
        let (out, n) = super::instrument(&words, 0x7_0000_0000, 1 << 18, set, &[b]).unwrap();
        assert!(n > 0);
        let bytes: Vec<u8> = out.iter().flat_map(|w| w.to_le_bytes()).collect();
        std::fs::write(get("POOLREADS_OUT"), bytes).unwrap();
    }

    /// MEM6: an ID is idle once `idle` frames passed since the later of its first sighting and its last read.
    #[test]
    fn an_id_is_idle_after_the_interval_since_its_last_read_or_first_sighting() {
        assert!(!super::idle(3_000, 100, None, 3_600), "seen at 100, never read: 2,900 frames");
        assert!(super::idle(3_700, 100, None, 3_600));
        assert!(!super::idle(3_700, 100, Some(500), 3_600), "read at 500");
        assert!(super::idle(4_100, 100, Some(500), 3_600));
        assert!(!super::idle(4_100, 1_000, Some(500), 3_600), "seen again (another texture) at 1,000");
    }

    #[test]
    fn take_returns_the_set_ids_and_clears_them() {
        let mut w = vec![0, 1, 0, 1, 1];
        assert_eq!(super::take(&mut w), vec![1, 3, 4]);
        assert_eq!(w, vec![0; 5]);
    }
}
