//! Sparse textures (`NVN_TEXTURE_FLAGS_SPARSE` in a GPU-only sparse virtual pool) as Vulkan sparse images, ported
//! from mkw-recomp's `vk_sparse.c` (MIT).
//!
//! The game maps 64 KiB pages of a texture's storage with nvnMemoryPoolMapVirtual; each mapped page binds the Vulkan
//! sparse blocks that hold the same texels to memory of that physical page. Storage layout: a layer is its levels
//! with whole NVN tiles (`tex::layout::sparse_tiles`), level after level, each in row-major tiles of one page, then
//! its tail: the levels smaller than a tile, in the page(s) up to the layer stride, which is NVN's layer size (all
//! levels rounded up to 64 KiB: an 8192x8192 ASTC 8x8 layer is 341 tile pages + 1 tail page). The tail's Vulkan
//! blocks and Vulkan mip tail bind memory of the physical page mapped at the layer's first tail page, so two images
//! over one physical tail page share those levels as they share tiles (Mario Kart World maps each layer's tail page
//! and its roadside shrubs sample level 11 there). A mip tail larger than a slot, or one for all layers, gets memory
//! of its own, bound once.
//!
//! Memory: one slot (the image's block size, 64 KiB) per (physical page, Vulkan block inside it, format), so virtual
//! pages mapped to one physical page share their texels, as on the console. Slots come zeroed from blocks of 256
//! and are freed once no binding names them and the GPU is past the unbind. Without it every 8192x8192x68 terrain
//! array was a whole image (1.4 to 5.8 GB each): Mario Kart World made 19 GB of them in its first second.
//!
//! Changed blocks are listed per image and bound before the next submission (`flush`, under the queue lock):
//! vkQueueBindSparse waits for every earlier submission and signals the sparse timeline every later submission
//! waits on. `NXGFX_SPARSE=0`: sparse textures are whole images (as before). `NXGFX_SPARSE_MIB`: slot memory cap
//! (default half the largest device-local heap).

use super::Gpu;
use ash::vk;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};
use gpu_allocator::MemoryLocation;
use std::collections::HashMap;
use std::sync::Mutex;

const PAGE: u64 = 0x10000;
const BLOCK_SLOTS: usize = 256;

struct Block {
    buf: vk::Buffer,
    /// kept for the life of the block
    _alloc: Option<Allocation>,
    mem: vk::DeviceMemory,
    base: u64,
    slot_size: u64,
    type_bits: u32,
    used: usize,
    busy: Vec<u8>, // 0 never used (zero), 1 in use, 2 freed (texels stay)
    fresh: bool,   // not zero-filled yet
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct SlotKey {
    pa: u64,
    sub: u32,
    fmt: i32,
}

struct Slot {
    blk: usize,
    idx: usize,
    refs: i32,
}

struct Img {
    image: vk::Image,
    addr: u64,
    size: u64,
    fmt: vk::Format,
    aspect: vk::ImageAspectFlags,
    w: u32,
    h: u32,
    layers: u32,
    nlev: u32,
    ntw: u32,
    nth: u32,
    gw: u32,
    gh: u32,
    nnvn: u32,
    tiles_x: [u32; 16],
    tiles_y: [u32; 16],
    tile0: [u32; 16],
    /// tile pages a layer (the tail pages follow)
    tpages: u32,
    /// pages a layer: NVN's layer size
    stride: u32,
    bx: [u32; 16],
    blk0: [u32; 16],
    nblk: u32,
    slot_size: u64,
    type_bits: u32,
    bound: Vec<Option<SlotKey>>,
    dirty: Vec<bool>,
    dl: Vec<u32>,
    /// a layer's tail entries: Vulkan blocks (level, x, y) of the levels outside the tiles, then (`tail_mt`) its
    /// Vulkan mip tail; bound to slots of the physical page at the layer's first tail page
    tail_ents: Vec<(u32, u32, u32)>,
    tail_mt: bool,
    tbound: Vec<Option<SlotKey>>,
    tdirty: Vec<bool>,
    tdl: Vec<u32>,
    // a mip tail that cannot take a slot (larger than one, or one for all layers): memory of its own
    tail: Option<(Allocation, vk::DeviceMemory, u64)>,
    tail_pending: bool,
    tail_end: u32,
    nmips: u32,
    tail_req: Option<vk::SparseImageMemoryRequirements>,
}

/// Slot `sub` of a tail entry (tile blocks use the block's index inside its 64 KiB tile, below this).
const TAIL_SUB: u32 = 0x1000;

/// Row-major tiles of each level with whole NVN tiles (`nnvn` levels of a `w`x`h` layer, `ntw`x`nth` texel tiles):
/// tiles across, tiles down, first page; and the tile pages of a layer.
fn tile_pages(
    w: u32,
    h: u32,
    ntw: u32,
    nth: u32,
    nnvn: u32,
) -> ([u32; 16], [u32; 16], [u32; 16], u32) {
    let (mut tx, mut ty, mut t0) = ([0u32; 16], [0u32; 16], [0u32; 16]);
    let mut page = 0u32;
    for l in 0..(nnvn as usize).min(16) {
        let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
        tx[l] = lw.div_ceil(ntw);
        ty[l] = lh.div_ceil(nth);
        t0[l] = page;
        page += tx[l] * ty[l];
    }
    (tx, ty, t0, page)
}

/// What page `p` of a sparse texture's storage holds.
#[derive(Debug, PartialEq, Eq)]
enum PageRole {
    /// tile `tile` (row-major) of `level` of `layer`
    Tile { layer: u32, level: u32, tile: u32 },
    /// the first tail page of `layer` (its levels outside the tiles)
    Tail { layer: u32 },
    /// another tail page, or past the layers
    None,
}

fn page_role(p: u64, stride: u32, tpages: u32, layers: u32, tile0: &[u32], nnvn: u32) -> PageRole {
    if stride == 0 {
        return PageRole::None;
    }
    let layer = (p / stride as u64) as u32;
    let rel = (p % stride as u64) as u32;
    if layer >= layers {
        return PageRole::None;
    }
    if rel >= tpages {
        return if rel == tpages {
            PageRole::Tail { layer }
        } else {
            PageRole::None
        };
    }
    let mut l = 0usize;
    while l + 1 < nnvn as usize && rel >= tile0[l + 1] {
        l += 1;
    }
    PageRole::Tile {
        layer,
        level: l as u32,
        tile: rel - tile0[l],
    }
}

#[derive(Default)]
struct State {
    imgs: Vec<Img>,
    slots: HashMap<SlotKey, Slot>,
    blocks: Vec<Block>,
    dying: Vec<SlotKey>,
    dying_tails: Vec<Allocation>,
    n_slots: u64,
    n_over: u64,
    n_failed: u64,
    n_binds: u64,
    n_calls: u64,
    /// tail entries bound to a slot, and of those, to a slot another binding already named (the game's aliasing)
    n_tail_bound: u64,
    n_tail_shared: u64,
    timeline: vk::Semaphore,
    value: u64,
}
unsafe impl Send for State {}

static ST: Mutex<Option<State>> = Mutex::new(None);

/// Granules of sparse memory-pool buffers (`mem.rs`) bound before the next submission, with the sparse textures'.
static BUF_BINDS: Mutex<Vec<(vk::Buffer, vk::SparseMemoryBind)>> = Mutex::new(Vec::new());

/// A granule of a sparse pool buffer, bound by the next `flush` (before the submission being recorded runs).
pub fn bind_buffer(buf: vk::Buffer, b: vk::SparseMemoryBind) {
    BUF_BINDS.lock().unwrap().push((buf, b));
}

fn on() -> bool {
    std::env::var("NXGFX_SPARSE").as_deref() != Ok("0")
}

fn budget(g: &Gpu) -> u64 {
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let mib = std::env::var("NXGFX_SPARSE_MIB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or_else(|| {
                let mp = &g.d.mem_props;
                let vram = (0..mp.memory_heap_count as usize)
                    .filter(|&h| {
                        mp.memory_heaps[h]
                            .flags
                            .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
                    })
                    .map(|h| mp.memory_heaps[h].size)
                    .max()
                    .unwrap_or(0);
                (vram >> 20) / 2
            });
        crate::vklog!("sparse textures: tile memory up to {mib} MB (NXGFX_SPARSE_MIB; 0 lifts it)");
        if mib == 0 {
            u64::MAX
        } else {
            mib << 20
        }
    })
}

/// Whether a texture becomes a sparse image: a sparse texture in a GPU-only sparse virtual pool, 2D (array),
/// single-sampled, sampled.
pub fn wanted(g: &Gpu, t: &crate::nvn::obj::tex_t, ci: &vk::ImageCreateInfo) -> bool {
    on() && g.d.caps.sparse
        && t.d.flags as u32 & crate::nvn::types::tex_flags::SPARSE != 0
        && crate::nvn::vpool::is_sparse(t.mem as u64)
        && crate::nvn::vpool::gpu_only(t.mem as u64)
        && ci.image_type == vk::ImageType::TYPE_2D
        && ci.samples == vk::SampleCountFlags::TYPE_1
        && ci.usage.contains(vk::ImageUsageFlags::SAMPLED)
}

/// Converts a driver's sparse block size given in compressed blocks into texels (mkw-recomp's rule: the standard
/// block is 64 KiB).
fn granularity_texels(f: vk::Format, gw: &mut u32, gh: &mut u32) {
    let raw = f.as_raw();
    let (bw, bh, bpb): (u32, u32, u64) = if (vk::Format::BC1_RGB_UNORM_BLOCK.as_raw()
        ..=vk::Format::BC7_SRGB_BLOCK.as_raw())
        .contains(&raw)
    {
        let half = raw <= vk::Format::BC1_RGBA_SRGB_BLOCK.as_raw()
            || f == vk::Format::BC4_UNORM_BLOCK
            || f == vk::Format::BC4_SNORM_BLOCK;
        (4, 4, if half { 8 } else { 16 })
    } else {
        return;
    };
    if (*gw / bw) as u64 * (*gh / bh) as u64 * bpb == 65536
        || *gw as u64 * *gh as u64 * bpb != 65536
    {
        return;
    }
    *gw *= bw;
    *gh *= bh;
}

/// Creates the sparse image of a texture (None: it cannot be one, the caller makes an ordinary image).
pub fn create(g: &Gpu, t: &crate::nvn::obj::tex_t, ci0: &vk::ImageCreateInfo) -> Option<vk::Image> {
    let mut ci = *ci0;
    if !matches!(
        t.d.target,
        crate::nvn::types::target::CUBE | crate::nvn::types::target::CUBE_ARRAY
    ) {
        ci.flags &= !vk::ImageCreateFlags::CUBE_COMPATIBLE;
    }
    ci.flags |= vk::ImageCreateFlags::SPARSE_BINDING
        | vk::ImageCreateFlags::SPARSE_RESIDENCY
        | vk::ImageCreateFlags::SPARSE_ALIASED;
    let inst = &g.d.instance;
    let fp = unsafe {
        inst.get_physical_device_sparse_image_format_properties(
            g.d.pdev,
            ci.format,
            ci.image_type,
            ci.samples,
            ci.usage,
            ci.tiling,
        )
    };
    let Some(fp0) = fp.first().copied() else {
        crate::log::red_once(&format!(
            "sparse textures: {:?} usage {:?} has no sparse blocks: a whole image",
            ci.format, ci.usage
        ));
        return None;
    };
    if fp0
        .flags
        .contains(vk::SparseImageFormatFlags::NONSTANDARD_BLOCK_SIZE)
    {
        crate::log::red_once(&format!(
            "sparse textures: {:?} has no standard sparse blocks: a whole image",
            ci.format
        ));
        return None;
    }
    let (ntl, ntw, nth, _) = crate::tex::layout::sparse_tiles(&t.d);
    let (mut gw, mut gh) = (fp0.image_granularity.width, fp0.image_granularity.height);
    granularity_texels(ci.format, &mut gw, &mut gh);
    if gw == 0 || gh == 0 || ntw % gw != 0 || nth % gh != 0 || !(0..=16).contains(&ntl) {
        crate::log::red_once(&format!("sparse textures: NVN tile {ntw}x{nth} is not whole Vulkan blocks of {gw}x{gh} ({:?}): a whole image", ci.format));
        return None;
    }
    let dev = g.dev();
    let image = match unsafe { dev.create_image(&ci, None) } {
        Ok(i) => i,
        Err(e) => {
            crate::log::red_once(&format!(
                "sparse textures: vkCreateImage {}x{} layers {}: {e}: a whole image",
                ci.extent.width, ci.extent.height, ci.array_layers
            ));
            return None;
        }
    };
    let mr = unsafe { dev.get_image_memory_requirements(image) };
    let sr = unsafe { dev.get_image_sparse_memory_requirements(image) };
    let sr0 = sr.first().copied();
    let mut s = Img {
        image,
        addr: t.mem as u64,
        size: t.l.size,
        fmt: ci.format,
        aspect: fp0.aspect_mask,
        w: ci.extent.width,
        h: ci.extent.height,
        layers: ci.array_layers,
        nlev: (ntl as u32).min(ci.mip_levels),
        ntw,
        nth,
        gw,
        gh,
        nnvn: ntl as u32,
        tiles_x: [0; 16],
        tiles_y: [0; 16],
        tile0: [0; 16],
        tpages: 0,
        stride: 0,
        bx: [0; 16],
        blk0: [0; 16],
        nblk: 0,
        slot_size: mr.alignment,
        type_bits: mr.memory_type_bits,
        bound: Vec::new(),
        dirty: Vec::new(),
        dl: Vec::new(),
        tail_ents: Vec::new(),
        tail_mt: false,
        tbound: Vec::new(),
        tdirty: Vec::new(),
        tdl: Vec::new(),
        tail: None,
        tail_pending: false,
        tail_end: ci.mip_levels,
        nmips: ci.mip_levels,
        tail_req: sr0,
    };
    if let Some(r) = sr0 {
        s.nlev = s.nlev.min(r.image_mip_tail_first_lod);
    }
    (s.tiles_x, s.tiles_y, s.tile0, s.tpages) = tile_pages(s.w, s.h, s.ntw, s.nth, s.nnvn);
    // NVN's layer size (tiles and tail pages); a texture without one: the tile pages
    let layer_pages = if s.layers > 1 {
        t.l.layer_size / PAGE
    } else {
        t.l.size / PAGE
    };
    s.stride = (layer_pages as u32).max(s.tpages);
    let mut blk = 0u32;
    for l in 0..s.nlev as usize {
        let (lw, lh) = ((s.w >> l).max(1), (s.h >> l).max(1));
        s.bx[l] = lw.div_ceil(s.gw);
        s.blk0[l] = blk;
        blk += s.bx[l] * lh.div_ceil(s.gh);
        s.nblk = blk;
    }
    let n = (s.layers * s.nblk) as usize;
    s.bound = vec![None; n];
    s.dirty = vec![false; n];
    tail_alloc(g, &mut s);
    let mut lk = ST.lock().unwrap();
    let st = lk.get_or_insert_with(Default::default);
    if s.stride > s.tpages {
        for y in 0..s.layers {
            let lo = s.addr + (y as u64 * s.stride as u64 + s.tpages as u64) * PAGE;
            bind_range(g, st, &mut s, lo, lo + PAGE);
        }
    }
    // coarse levels first: a full budget leaves fine detail out rather than whole layers
    for l in (0..s.nlev as usize).rev() {
        for y in 0..s.layers {
            let lo = s.addr + (y as u64 * s.stride as u64 + s.tile0[l] as u64) * PAGE;
            let hi = lo + (s.tiles_x[l] * s.tiles_y[l]) as u64 * PAGE;
            bind_range(g, st, &mut s, lo, hi);
        }
    }
    crate::vklog!(
        "sparse image {}: {:#x} {}x{} layers {} {:?}, NVN tile {}x{} ({} levels, {} pages a layer), Vulkan block {}x{} of {} bytes, {} MB of address space; {} slots live",
        st.imgs.len() + 1,
        s.addr,
        s.w,
        s.h,
        s.layers,
        s.fmt,
        s.ntw,
        s.nth,
        ntl,
        s.stride,
        s.gw,
        s.gh,
        s.slot_size,
        mr.size >> 20,
        st.n_slots
    );
    crate::vklog!(
        "sparse image {}: ser{} storage {:#x} ({} pages; layers x pages {}, {} tile pages a layer), levels {}, tail entries a layer {} (mip tail in a slot: {}), Vulkan mip tail from {:?}",
        st.imgs.len() + 1,
        t.serial,
        s.size,
        s.size / PAGE,
        s.layers as u64 * s.stride as u64,
        s.tpages,
        s.nmips,
        s.tail_ents.len(),
        s.tail_mt,
        s.tail_req.map(|r| (
            r.image_mip_tail_first_lod,
            r.image_mip_tail_size,
            r.image_mip_tail_stride
        ))
    );
    st.imgs.push(s);
    Some(image)
}

fn alloc_mem(g: &Gpu, size: u64, align: u64, type_bits: u32, name: &str) -> Option<Allocation> {
    let req = vk::MemoryRequirements {
        size,
        alignment: align,
        memory_type_bits: type_bits,
    };
    g.alloc
        .lock()
        .unwrap()
        .allocate(&AllocationCreateDesc {
            name,
            requirements: req,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })
        .ok()
}

fn tail_count(s: &Img) -> u32 {
    match s.tail_req {
        Some(r) if s.tail_end < s.nmips && r.image_mip_tail_size != 0 => {
            if r.format_properties
                .flags
                .contains(vk::SparseImageFormatFlags::SINGLE_MIPTAIL)
            {
                1
            } else {
                s.layers
            }
        }
        _ => 0,
    }
}

fn round_up(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}

/// Whether a layer's tail entries bind slots of its tail page (NVN's layout has one); otherwise they are memory of
/// the image's own.
fn tail_slots(s: &Img) -> bool {
    s.stride > s.tpages
}

/// Tail entries a layer when they bind slots (0 otherwise).
fn tail_n(s: &Img) -> u32 {
    if tail_slots(s) {
        s.tail_ents.len() as u32 + s.tail_mt as u32
    } else {
        0
    }
}

/// The levels outside NVN's tiles and the Vulkan mip tail: their entries, slots of the tail page when NVN's layout
/// has one, and memory of the image's own for what cannot take a slot.
fn tail_alloc(g: &Gpu, s: &mut Img) {
    s.tail_end = s
        .tail_req
        .map(|r| r.image_mip_tail_first_lod.min(s.nmips))
        .unwrap_or(s.nmips);
    for l in s.nlev..s.tail_end {
        let (lw, lh) = ((s.w >> l).max(1), (s.h >> l).max(1));
        let mut y = 0;
        while y < lh {
            let mut x = 0;
            while x < lw {
                s.tail_ents.push((l, x, y));
                x += s.gw;
            }
            y += s.gh;
        }
    }
    let mt_size = s.tail_req.map(|r| r.image_mip_tail_size).unwrap_or(0);
    s.tail_mt = tail_slots(s) && tail_count(s) == s.layers && mt_size <= s.slot_size;
    let n = (s.layers * tail_n(s)) as usize;
    s.tbound = vec![None; n];
    s.tdirty = vec![false; n];
    let own_blocks = if tail_slots(s) {
        0
    } else {
        s.tail_ents.len() as u64
    };
    let own_tails = if s.tail_mt { 0 } else { tail_count(s) as u64 };
    let bytes = s.layers as u64 * own_blocks * s.slot_size
        + own_tails * round_up(mt_size, s.slot_size);
    if bytes == 0 {
        return;
    }
    match alloc_mem(g, bytes, s.slot_size, s.type_bits, "sparse tail") {
        Some(a) => {
            let (m, o) = unsafe { (a.memory(), a.offset()) };
            s.tail = Some((a, m, o));
            s.tail_pending = true;
        }
        None => crate::log::red(&format!("sparse textures: no memory for the {} KB of levels outside the tiles ({}x{} layers {})", bytes >> 10, s.w, s.h, s.layers)),
    }
}

fn new_block(g: &Gpu, st: &mut State, type_bits: u32, slot_size: u64) -> Option<usize> {
    let dev = g.dev();
    let size = slot_size * BLOCK_SLOTS as u64;
    let bi = vk::BufferCreateInfo::default()
        .size(size)
        .usage(vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC);
    let buf = unsafe { dev.create_buffer(&bi, None) }.ok()?;
    let rb = unsafe { dev.get_buffer_memory_requirements(buf) };
    let both = rb.memory_type_bits & type_bits;
    let (types, buf) = if both != 0 {
        (both, buf)
    } else {
        unsafe { dev.destroy_buffer(buf, None) };
        (type_bits, vk::Buffer::null())
    };
    let Some(a) = alloc_mem(g, size, slot_size.max(rb.alignment), types, "sparse tiles") else {
        if buf != vk::Buffer::null() {
            unsafe { dev.destroy_buffer(buf, None) };
        }
        return None;
    };
    let (mem, base) = unsafe { (a.memory(), a.offset()) };
    if buf != vk::Buffer::null() {
        unsafe { dev.bind_buffer_memory(buf, mem, base) }.ok()?;
    }
    st.blocks.push(Block {
        buf,
        _alloc: Some(a),
        mem,
        base,
        slot_size,
        type_bits,
        used: 0,
        busy: vec![0; BLOCK_SLOTS],
        fresh: true,
    });
    Some(st.blocks.len() - 1)
}

fn slot_get(g: &Gpu, st: &mut State, s: &Img, pa: u64, sub: u32) -> Option<SlotKey> {
    let k = SlotKey {
        pa,
        sub,
        fmt: s.fmt.as_raw(),
    };
    if st.slots.contains_key(&k) {
        return Some(k);
    }
    if s.size > 4 << 20 && (st.n_slots + 1) * s.slot_size > budget(g) {
        st.n_over += 1;
        if st.n_over <= 4 || st.n_over.is_power_of_two() {
            crate::vklog!(
                "sparse textures: tile memory over NXGFX_SPARSE_MIB ({} tiles left non-resident)",
                st.n_over
            );
        }
        return None;
    }
    let mut b = st.blocks.iter().position(|b| {
        b.used < BLOCK_SLOTS && b.type_bits == s.type_bits && b.slot_size == s.slot_size
    });
    if b.is_none() {
        b = new_block(g, st, s.type_bits, s.slot_size);
    }
    let Some(b) = b else {
        st.n_failed += 1;
        if st.n_failed <= 8 || st.n_failed.is_power_of_two() {
            crate::log::red(&format!(
                "sparse textures: no memory for a tile ({} failed, {} live)",
                st.n_failed, st.n_slots
            ));
        }
        return None;
    };
    let blk = &mut st.blocks[b];
    let idx = blk.busy.iter().position(|&x| x != 1).unwrap();
    let reused = blk.busy[idx] == 2;
    blk.busy[idx] = 1;
    blk.used += 1;
    if reused && blk.buf != vk::Buffer::null() {
        // a freed slot keeps its texels: zeroed again with the next fills
        FILLS
            .lock()
            .unwrap()
            .push((blk.buf, idx as u64 * blk.slot_size, blk.slot_size));
    }
    st.slots.insert(
        k,
        Slot {
            blk: b,
            idx,
            refs: 0,
        },
    );
    st.n_slots += 1;
    Some(k)
}

static FILLS: Mutex<Vec<(vk::Buffer, u64, u64)>> = Mutex::new(Vec::new());

fn slot_unref(st: &mut State, k: SlotKey) {
    if let Some(sl) = st.slots.get_mut(&k) {
        sl.refs -= 1;
        if sl.refs <= 0 {
            st.dying.push(k);
        }
    }
}

/// The tail entries of `layer` bind slots of physical page `pa` (None: unbound, as an unmapped tile).
fn bind_tail(g: &Gpu, st: &mut State, s: &mut Img, layer: u32, pa: Option<u64>) {
    let n = tail_n(s);
    for e in 0..n {
        let i = (layer * n + e) as usize;
        let want = pa.and_then(|pa| slot_get(g, st, s, pa, TAIL_SUB + e));
        if want == s.tbound[i] {
            continue;
        }
        if let Some(k) = want {
            if let Some(sl) = st.slots.get_mut(&k) {
                sl.refs += 1;
                st.n_tail_bound += 1;
                if sl.refs > 1 {
                    st.n_tail_shared += 1;
                }
            }
        }
        if let Some(old) = s.tbound[i] {
            slot_unref(st, old);
        }
        s.tbound[i] = want;
        if !s.tdirty[i] {
            s.tdirty[i] = true;
            s.tdl.push(i as u32);
        }
    }
}

fn bind_page(g: &Gpu, st: &mut State, s: &mut Img, p: u64) {
    let (layer, l, t) = match page_role(p, s.stride, s.tpages, s.layers, &s.tile0, s.nnvn) {
        PageRole::Tile { layer, level, tile } => (layer, level as usize, tile),
        PageRole::Tail { layer } => {
            let pa = crate::nvn::vpool::translate(s.addr + p * PAGE, 1).map(|a| a & !(PAGE - 1));
            bind_tail(g, st, s, layer, pa);
            return;
        }
        PageRole::None => return,
    };
    if l as u32 >= s.nlev {
        return;
    }
    let (tx, ty) = (t % s.tiles_x[l], t / s.tiles_x[l]);
    let (lw, lh) = ((s.w >> l).max(1), (s.h >> l).max(1));
    let pa = crate::nvn::vpool::translate(s.addr + p * PAGE, 1).map(|a| a & !(PAGE - 1));
    for sy in 0..s.nth / s.gh {
        for sx in 0..s.ntw / s.gw {
            let (x, y) = (tx * s.ntw + sx * s.gw, ty * s.nth + sy * s.gh);
            if x >= lw || y >= lh {
                continue;
            }
            let i = (layer * s.nblk + s.blk0[l] + (y / s.gh) * s.bx[l] + x / s.gw) as usize;
            let want = pa.and_then(|pa| slot_get(g, st, s, pa, sy * (s.ntw / s.gw) + sx));
            if want == s.bound[i] {
                continue;
            }
            if let Some(k) = want {
                if let Some(sl) = st.slots.get_mut(&k) {
                    sl.refs += 1;
                }
            }
            if let Some(old) = s.bound[i] {
                slot_unref(st, old);
            }
            s.bound[i] = want;
            if !s.dirty[i] {
                s.dirty[i] = true;
                s.dl.push(i as u32);
            }
        }
    }
}

fn bind_range(g: &Gpu, st: &mut State, s: &mut Img, lo: u64, hi: u64) {
    let (lo, hi) = (lo.max(s.addr), hi.min(s.addr + s.size));
    let mut a = lo & !(PAGE - 1);
    while a < hi {
        bind_page(g, st, s, (a - s.addr) / PAGE);
        a += PAGE;
    }
}

/// nvnMemoryPoolMapVirtual changed [lo, lo + size) of a sparse pool's range.
pub fn remap(lo: u64, size: u64) {
    let Some(g) = Gpu::try_get() else { return };
    let mut lk = ST.lock().unwrap();
    let Some(st) = lk.as_mut() else { return };
    let mut imgs = std::mem::take(&mut st.imgs);
    for s in imgs.iter_mut() {
        if lo < s.addr + s.size && s.addr < lo + size {
            bind_range(g, st, s, lo, lo + size);
        }
    }
    st.imgs = imgs;
}

/// (diagnostics, `NXGFX_COPY_TRACE`) The physical pages behind a sparse image's layer: its last whole-tile level's first
/// page and its first tail page, when mapped.
pub fn layer_pages(img: vk::Image, layer: u32) -> Option<(Option<u64>, Option<u64>)> {
    let lk = ST.lock().unwrap();
    let s = lk.as_ref()?.imgs.iter().find(|s| s.image == img)?;
    let last = s.nnvn.saturating_sub(1) as usize;
    let tile = s.addr + (layer as u64 * s.stride as u64 + s.tile0[last] as u64) * PAGE;
    let tail = s.addr + (layer as u64 * s.stride as u64 + s.tpages as u64) * PAGE;
    let ph = |a: u64| (a + PAGE <= s.addr + s.size).then(|| crate::nvn::vpool::translate(a, PAGE)).flatten();
    Some((ph(tile), ph(tail)))
}

pub fn is_sparse(img: vk::Image) -> bool {
    ST.lock()
        .unwrap()
        .as_ref()
        .is_some_and(|st| st.imgs.iter().any(|s| s.image == img))
}

/// The image goes (its slots are freed once the GPU is past it).
pub fn destroy(img: vk::Image) {
    let mut lk = ST.lock().unwrap();
    let Some(st) = lk.as_mut() else { return };
    let Some(i) = st.imgs.iter().position(|s| s.image == img) else {
        return;
    };
    let s = st.imgs.swap_remove(i);
    for k in s.bound.iter().chain(s.tbound.iter()).flatten() {
        slot_unref(st, *k);
    }
    if let Some((a, _, _)) = s.tail {
        st.dying_tails.push(a);
    }
}

/// The bind of tail entry `(level, x, y)` of `layer` (null memory: unbound).
fn tail_block_bind(
    s: &Img,
    layer: u32,
    (l, x, y): (u32, u32, u32),
    memory: vk::DeviceMemory,
    memory_offset: u64,
) -> vk::SparseImageMemoryBind {
    let (lw, lh) = ((s.w >> l).max(1), (s.h >> l).max(1));
    vk::SparseImageMemoryBind {
        subresource: vk::ImageSubresource {
            aspect_mask: s.aspect,
            mip_level: l,
            array_layer: layer,
        },
        offset: vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z: 0,
        },
        extent: vk::Extent3D {
            width: (lw - x).min(s.gw),
            height: (lh - y).min(s.gh),
            depth: 1,
        },
        memory,
        memory_offset,
        flags: vk::SparseMemoryBindFlags::empty(),
    }
}

/// The bind of Vulkan mip tail `t` (a layer's, or the one for all layers; null memory: unbound).
fn mip_tail_bind(
    s: &Img,
    t: u32,
    memory: vk::DeviceMemory,
    memory_offset: u64,
) -> vk::SparseMemoryBind {
    let r = s.tail_req.unwrap_or_default();
    vk::SparseMemoryBind {
        resource_offset: r.image_mip_tail_offset + t as u64 * r.image_mip_tail_stride,
        size: r.image_mip_tail_size,
        memory,
        memory_offset,
        flags: vk::SparseMemoryBindFlags::empty(),
    }
}

fn make_bind(s: &Img, i: u32, run: u32, st: &State) -> vk::SparseImageMemoryBind {
    let r = i % s.nblk;
    let layer = i / s.nblk;
    let mut l = 0usize;
    while l + 1 < s.nlev as usize && r >= s.blk0[l + 1] {
        l += 1;
    }
    let rr = r - s.blk0[l];
    let (bx, by) = (rr % s.bx[l], rr / s.bx[l]);
    let (x, y, w) = (bx * s.gw, by * s.gh, run * s.gw);
    let (lw, lh) = ((s.w >> l).max(1), (s.h >> l).max(1));
    let (mem, off) = match s.bound[i as usize].and_then(|k| st.slots.get(&k)) {
        Some(sl) => {
            let b = &st.blocks[sl.blk];
            (b.mem, b.base + sl.idx as u64 * b.slot_size)
        }
        None => (vk::DeviceMemory::null(), 0),
    };
    vk::SparseImageMemoryBind {
        subresource: vk::ImageSubresource {
            aspect_mask: s.aspect,
            mip_level: l as u32,
            array_layer: layer,
        },
        offset: vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z: 0,
        },
        extent: vk::Extent3D {
            width: (lw - x).min(w),
            height: (lh - y).min(s.gh),
            depth: 1,
        },
        memory: mem,
        memory_offset: off,
        flags: vk::SparseMemoryBindFlags::empty(),
    }
}

/// Blocks i.. of one row bound to consecutive slots of one block (or all unbound): one bind.
fn run_len(s: &Img, st: &State, k: usize) -> u32 {
    let i = s.dl[k];
    let r = i % s.nblk;
    let mut l = 0usize;
    while l + 1 < s.nlev as usize && r >= s.blk0[l + 1] {
        l += 1;
    }
    let bx = (r - s.blk0[l]) % s.bx[l];
    let first = s.bound[i as usize]
        .and_then(|k| st.slots.get(&k))
        .map(|sl| (sl.blk, sl.idx));
    let mut run = 1u32;
    while k + (run as usize) < s.dl.len() && s.dl[k + run as usize] == i + run && bx + run < s.bx[l]
    {
        let nx = s.bound[(i + run) as usize]
            .and_then(|k| st.slots.get(&k))
            .map(|sl| (sl.blk, sl.idx));
        let ok = match (first, nx) {
            (Some((b, x)), Some((b2, x2))) => b == b2 && x2 == x + run as usize,
            (None, None) => true,
            _ => false,
        };
        if !ok {
            break;
        }
        run += 1;
    }
    run
}

/// Before a submission (queue lock held): the binds changed since the last
/// one (after every earlier submission: waits for `last`), and the frees of slots unbound before. Returns the sparse
/// timeline and the value the submission waits for (None: no sparse image yet).
/// The zero fills of new tile blocks and reused slots, into the submission's first command buffer (before it ends).
pub fn fills(g: &Gpu, cb: vk::CommandBuffer) {
    let mut lk = ST.lock().unwrap();
    let Some(st) = lk.as_mut() else { return };
    let mut fills = std::mem::take(&mut *FILLS.lock().unwrap());
    for b in st.blocks.iter_mut().filter(|b| b.fresh) {
        b.fresh = false;
        if b.buf != vk::Buffer::null() {
            fills.push((b.buf, 0, vk::WHOLE_SIZE));
        }
    }
    if !fills.is_empty() {
        for (buf, off, n) in fills {
            unsafe { g.dev().cmd_fill_buffer(cb, buf, off, n, 0) };
        }
        super::queue::full_barrier(g, cb);
    }
}

pub fn flush(
    g: &Gpu,
    last: u64,
    timeline_main: vk::Semaphore,
    fence_next: u64,
) -> Option<(vk::Semaphore, u64)> {
    let mut lk = ST.lock().unwrap();
    let bufs = std::mem::take(&mut *BUF_BINDS.lock().unwrap());
    if lk.is_none() && !bufs.is_empty() {
        *lk = Some(Default::default());
    }
    let st = lk.as_mut()?;
    let dev = g.dev();
    if st.timeline == vk::Semaphore::null() {
        let mut ti =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let ci = vk::SemaphoreCreateInfo::default().push_next(&mut ti);
        st.timeline = unsafe { dev.create_semaphore(&ci, None) }.ok()?;
    }
    // slots unbound before: freed once this submission is done
    let dying = std::mem::take(&mut st.dying);
    if !dying.is_empty() {
        g.q.defer(
            fence_next,
            Box::new(move |_g: &Gpu| {
                let mut lk = ST.lock().unwrap();
                if let Some(st) = lk.as_mut() {
                    for k in dying {
                        if st.slots.get(&k).is_some_and(|s| s.refs <= 0) {
                            let sl = st.slots.remove(&k).unwrap();
                            let b = &mut st.blocks[sl.blk];
                            b.busy[sl.idx] = 2;
                            b.used -= 1;
                            st.n_slots -= 1;
                        }
                    }
                }
            }),
        );
    }
    let tails = std::mem::take(&mut st.dying_tails);
    if !tails.is_empty() {
        g.q.defer(
            fence_next,
            Box::new(move |g: &Gpu| {
                let mut a = g.alloc.lock().unwrap();
                for t in tails {
                    let _ = a.free(t);
                }
            }),
        );
    }
    let any = st
        .imgs
        .iter()
        .any(|s| !s.dl.is_empty() || !s.tdl.is_empty() || s.tail_pending)
        || !bufs.is_empty();
    if any {
        // pool buffers' granules, by buffer
        let mut by_buf: Vec<(vk::Buffer, Vec<vk::SparseMemoryBind>)> = Vec::new();
        for (b, m) in &bufs {
            match by_buf.iter_mut().find(|x| x.0 == *b) {
                Some(x) => x.1.push(*m),
                None => by_buf.push((*b, vec![*m])),
            }
        }
        let bb: Vec<vk::SparseBufferMemoryBindInfo> = by_buf
            .iter()
            .map(|(b, v)| {
                vk::SparseBufferMemoryBindInfo::default()
                    .buffer(*b)
                    .binds(v)
            })
            .collect();
        let mut binds: Vec<Vec<vk::SparseImageMemoryBind>> = Vec::new();
        let mut opaque: Vec<Vec<vk::SparseMemoryBind>> = Vec::new();
        let mut imgs_b: Vec<vk::Image> = Vec::new();
        let mut imgs_o: Vec<vk::Image> = Vec::new();
        let mut blocks = 0usize;
        let mut imgs = std::mem::take(&mut st.imgs);
        for s in imgs.iter_mut() {
            let mut v = Vec::new();
            let mut ob = Vec::new();
            if s.tail_pending {
                s.tail_pending = false;
                if let Some((_, mem, base)) = s.tail.as_ref().map(|(a, m, b)| (a, *m, *b)) {
                    let mut off = base;
                    if !tail_slots(s) {
                        for layer in 0..s.layers {
                            for &e in &s.tail_ents {
                                v.push(tail_block_bind(s, layer, e, mem, off));
                                off += s.slot_size;
                            }
                        }
                    }
                    if !s.tail_mt {
                        for t in 0..tail_count(s) {
                            ob.push(mip_tail_bind(s, t, mem, off));
                            off += round_up(s.tail_req.unwrap().image_mip_tail_size, s.slot_size);
                        }
                    }
                }
            }
            if !s.tdl.is_empty() {
                let n = tail_n(s);
                for &i in &s.tdl {
                    let (layer, e) = (i / n, (i % n) as usize);
                    let (mem, off) = match s.tbound[i as usize].and_then(|k| st.slots.get(&k)) {
                        Some(sl) => {
                            let b = &st.blocks[sl.blk];
                            (b.mem, b.base + sl.idx as u64 * b.slot_size)
                        }
                        None => (vk::DeviceMemory::null(), 0),
                    };
                    if e < s.tail_ents.len() {
                        v.push(tail_block_bind(s, layer, s.tail_ents[e], mem, off));
                    } else {
                        ob.push(mip_tail_bind(s, layer, mem, off));
                    }
                    s.tdirty[i as usize] = false;
                }
                blocks += s.tdl.len();
                s.tdl.clear();
            }
            if !ob.is_empty() {
                opaque.push(ob);
                imgs_o.push(s.image);
            }
            if !s.dl.is_empty() {
                s.dl.sort_unstable();
                let mut k = 0;
                while k < s.dl.len() {
                    let run = run_len(s, st, k);
                    v.push(make_bind(s, s.dl[k], run, st));
                    for j in 0..run as usize {
                        let i = s.dl[k + j] as usize;
                        s.dirty[i] = false;
                    }
                    k += run as usize;
                }
                blocks += s.dl.len();
                s.dl.clear();
            }
            if !v.is_empty() {
                binds.push(v);
                imgs_b.push(s.image);
            }
        }
        st.imgs = imgs;
        let ib: Vec<vk::SparseImageMemoryBindInfo> = binds
            .iter()
            .zip(&imgs_b)
            .map(|(v, &im)| vk::SparseImageMemoryBindInfo::default().image(im).binds(v))
            .collect();
        let ob: Vec<vk::SparseImageOpaqueMemoryBindInfo> = opaque
            .iter()
            .zip(&imgs_o)
            .map(|(v, &im)| {
                vk::SparseImageOpaqueMemoryBindInfo::default()
                    .image(im)
                    .binds(v)
            })
            .collect();
        let sig = st.value + 1;
        let waits = [timeline_main];
        let wvals = [last];
        let sigs = [st.timeline];
        let svals = [sig];
        let mut tl = vk::TimelineSemaphoreSubmitInfo::default()
            .wait_semaphore_values(&wvals)
            .signal_semaphore_values(&svals);
        let bi = vk::BindSparseInfo::default()
            .wait_semaphores(&waits)
            .signal_semaphores(&sigs)
            .buffer_binds(&bb)
            .image_binds(&ib)
            .image_opaque_binds(&ob)
            .push_next(&mut tl);
        let t0 = std::time::Instant::now();
        if let Err(e) = unsafe { dev.queue_bind_sparse(g.d.queue, &[bi], vk::Fence::null()) } {
            super::lost::check(g, e, "vkQueueBindSparse");
            crate::log::red(&format!("vkQueueBindSparse: {e}"));
        } else {
            st.value = sig;
        }
        st.n_calls += 1;
        st.n_binds += blocks as u64;
        if st.n_calls <= 4 || st.n_calls.is_power_of_two() {
            crate::vklog!(
                "sparse bind {}: {blocks} blocks in {} images as {} binds, {} pool granules ({} blocks so far, tail entries bound {} of which shared {}, {} tiles live = {} MB), {:.1} ms in the call",
                st.n_calls,
                ib.len(),
                binds.iter().map(|v| v.len()).sum::<usize>(),
                bufs.len(),
                st.n_binds,
                st.n_tail_bound,
                st.n_tail_shared,
                st.n_slots,
                (st.n_slots * st.blocks.first().map(|b| b.slot_size).unwrap_or(65536)) >> 20,
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
    (st.value > 0).then_some((st.timeline, st.value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tex::layout::{sparse_tiles, tex_layout, TexDesc};

    /// Mario Kart World's terrain arrays: 8192x8192, 68 layers, 12 levels, sparse.
    fn terrain(format: i32) -> TexDesc {
        TexDesc {
            target: crate::nvn::types::target::T2D_ARRAY,
            format,
            flags: 0x20,
            width: 8192,
            height: 8192,
            depth: 68,
            levels: 12,
            ..Default::default()
        }
    }

    /// A layer is its tile pages and then its tail page (NVN's layer size), and pages are found by that stride: the
    /// game maps layer 1's level 3 at page stride + level 3's first tile, and each layer's tail page after its tiles.
    #[test]
    fn layer_stride_is_nvn_layer_size_with_its_tail_page() {
        // ASTC 8x8 (MKW's BC7-shown arrays): 512x512 tiles, levels 0-4 tiled; a 16-byte 4x4 format (as BC6H):
        // 256x256 tiles, levels 0-5 tiled. MKW's first mappings: pages 336-341 and 1344-1365 of layer 0.
        for (fmt, tiled, tpages, level3, what) in
            [(0x80, 5, 341, 336, "ASTC 8x8"), (0x48, 6, 1365, 1344, "16-byte 4x4")]
        {
            let d = terrain(fmt);
            let (ntl, ntw, nth, _) = sparse_tiles(&d);
            let (_, _, t0, tp) = tile_pages(8192, 8192, ntw, nth, ntl as u32);
            let l = tex_layout(&d);
            let stride = (l.layer_size / PAGE) as u32;
            assert_eq!((ntl, tp, t0[3]), (tiled, tpages, level3), "{what}: tiles");
            assert_eq!(stride, tpages + 1, "{what}: one tail page a layer");
            assert_eq!(l.size / PAGE, 68 * stride as u64, "{what}: storage");
            let role = |p: u64| page_role(p, stride, tp, 68, &t0, ntl as u32);
            assert_eq!(role(0), PageRole::Tile { layer: 0, level: 0, tile: 0 });
            assert_eq!(role(stride as u64 + level3 as u64), PageRole::Tile { layer: 1, level: 3, tile: 0 }, "{what}");
            assert_eq!(role(tp as u64), PageRole::Tail { layer: 0 }, "{what}");
            assert_eq!(role(2 * stride as u64 - 1), PageRole::Tail { layer: 1 }, "{what}");
            assert_eq!(role(67 * stride as u64), PageRole::Tile { layer: 67, level: 0, tile: 0 }, "{what}");
            assert_eq!(role(68 * stride as u64), PageRole::None, "{what}: past the layers");
        }
    }

    /// A texture whose levels all fill whole tiles has no tail page: every page is a tile.
    #[test]
    fn no_tail_page_without_one_in_the_layout() {
        let (_, _, t0, tp) = tile_pages(1024, 1024, 512, 512, 2);
        assert_eq!(tp, 5);
        assert_eq!(page_role(4, tp, tp, 2, &t0, 2), PageRole::Tile { layer: 0, level: 1, tile: 0 });
        assert_eq!(page_role(5, tp, tp, 2, &t0, 2), PageRole::Tile { layer: 1, level: 0, tile: 0 });
    }
}
