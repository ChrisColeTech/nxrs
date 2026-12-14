//! Replay of one submission's canonical records into its command buffers.
//!
//! State belongs to each NVN queue (`QState`) and carries over between its submissions, as NVN's command-buffer state
//! does on a queue. Rendering is dynamic rendering over the bound targets, begun at the first draw or clear after a
//! target change and ended by anything that cannot run inside it (copies, dispatches, barriers); a full barrier
//! follows each of those. Window origin: NVN's default lower-left origin is Vulkan's framebuffer orientation once the
//! picture is flipped at present, so viewports are flipped only for an upper-left origin; the winding is inverted
//! whenever they are not (Vulkan measures a triangle's area with the opposite sign).

use super::queue::{Post, Sub};
use super::shader::{InKind, Module, Res};
use super::{layout as L, Gpu};
use crate::nvn::obj::*;
use crate::nvn::types::*;
use crate::tex::format::{self, Kind};
use ash::vk;
use ash::vk::Handle;
use gpu_allocator::MemoryLocation;
use std::sync::Arc;

const DRV_SIZE: usize = 0xA00;

#[path = "render_chain.rs"]
pub(super) mod render_chain;

#[derive(Clone, Copy)]
struct Rt {
    tex: Option<tex_t>,
    view: Option<view_t>,
}

impl Rt {
    /// The same texture object through the same view (or none in both).
    fn same(&self, o: &Rt) -> bool {
        match (self.tex, o.tex) {
            (None, None) => true,
            (Some(a), Some(b)) => a.serial == b.serial && self.view == o.view,
            _ => false,
        }
    }
}

/// A clear asked for while no pass was open, kept until the pass begins (`clear_load`): the colour slot (8: the
/// depth / stencil target), the aspects, the value and the scissor of that moment.
#[derive(Clone, Copy)]
struct PendClear {
    slot: usize,
    aspects: vk::ImageAspectFlags,
    value: vk::ClearValue,
    scissor: Option<[i32; 4]>,
}

/// The render targets a state names: the colour slots, how many, the depth / stencil target.
type Targets = ([Rt; 8], usize, Rt);

/// What kept clears come to when their pass begins (`resolve_clears`): per colour slot and for depth and stencil the
/// value the attachment is cleared to as it is loaded, and the clears still to be drawn into the open pass, in order.
#[derive(Default)]
struct ClearPlan {
    color: [Option<vk::ClearValue>; 8],
    depth: Option<vk::ClearValue>,
    stencil: Option<vk::ClearValue>,
    after: Vec<(vk::ClearAttachment, vk::ClearRect)>,
}

impl ClearPlan {
    /// The colour slot has a clear of either kind.
    fn touches_color(&self, i: usize) -> bool {
        self.color[i].is_some()
            || self.after.iter().any(|(a, _)| {
                a.aspect_mask == vk::ImageAspectFlags::COLOR && a.color_attachment as usize == i
            })
    }
    /// The depth / stencil target has a clear of either kind.
    fn touches_ds(&self) -> bool {
        self.depth.is_some()
            || self.stencil.is_some()
            || self.after.iter().any(|(a, _)| a.aspect_mask != vk::ImageAspectFlags::COLOR)
    }
}

/// Kept clears into a plan for a pass of `extent` (`scale`: its targets' resolution scale): a clear that covers the
/// whole pass becomes the attachment's load value and replaces what was kept for that attachment before it; one a
/// scissor cuts short stays a clear drawn after the pass has begun, as does every clear of a layered pass (`one_layer`
/// false: a drawn clear reaches layer 0 alone, a load value every layer).
fn resolve_clears(pend: &[PendClear], extent: vk::Extent2D, scale: f32, one_layer: bool) -> ClearPlan {
    let mut plan = ClearPlan::default();
    let ds = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
    for p in pend {
        let r = clear_rect_of(extent, scale, p.scissor);
        if r.rect.extent.width == 0 || r.rect.extent.height == 0 || p.aspects.is_empty() {
            continue;
        }
        let whole = one_layer && r.rect.offset == vk::Offset2D::default() && r.rect.extent == extent;
        let color = p.aspects == vk::ImageAspectFlags::COLOR;
        if whole {
            // what was kept for these aspects before is overwritten by this clear
            plan.after.retain_mut(|(a, _)| {
                if color {
                    !(a.aspect_mask == vk::ImageAspectFlags::COLOR && a.color_attachment as usize == p.slot)
                } else if a.aspect_mask.intersects(ds) {
                    a.aspect_mask &= !p.aspects;
                    !a.aspect_mask.is_empty()
                } else {
                    true
                }
            });
            if color {
                plan.color[p.slot] = Some(p.value);
            } else {
                if p.aspects.contains(vk::ImageAspectFlags::DEPTH) {
                    plan.depth = Some(p.value);
                }
                if p.aspects.contains(vk::ImageAspectFlags::STENCIL) {
                    plan.stencil = Some(p.value);
                }
            }
        } else {
            plan.after.push((
                vk::ClearAttachment {
                    aspect_mask: p.aspects,
                    color_attachment: if color { p.slot as u32 } else { 0 },
                    clear_value: p.value,
                },
                r,
            ));
        }
    }
    plan
}

/// `NXGFX_CLEAR_LOAD` (`1` on, `0` off; on by default on iOS, off elsewhere): a clear asked for while no pass is open
/// is kept until the pass begins and becomes the load value of its attachment, instead of a pass begun at once that
/// loads every attachment and draws the clear into it. A tile-based GPU (every iOS device) pays for a drawn clear
/// with a load and a store of every tile of every attachment: New Super Mario Bros. U Deluxe clears five or six times
/// a frame in passes of their own, each about a millisecond of an A14's GPU at 1920x1080 (docs/waves/IOS-IPA.md §8k).
/// Kept clears whose targets are set again by the time a draw comes go into that draw's pass; any other record that
/// would have ended the pass, or other targets at the next draw, makes them a pass of their own holding the cleared
/// attachments alone (nothing loaded, nothing else stored).
fn clear_load() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("NXGFX_CLEAR_LOAD").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => cfg!(target_os = "ios"),
    })
}

pub struct QState {
    pub origin_ll: bool,
    prog: [Option<Arc<Module>>; 6],
    blend: [blend_st; 8],
    color: color_st,
    chmask: u32,
    ms: ms_st,
    poly: poly_st,
    ds: ds_st,
    vattr: [u32; 32],
    nvattr: usize,
    vstream: [vs_st; 16],
    vbuf: [(u64, u64); 16],
    /// counts the vertex attribute / stream / buffer binds (vertex input skipped while nothing of it changed)
    vgen: u64,
    ubo: [[(u64, u64); 16]; 7],
    ssbo: [[(u64, u64); 16]; 7],
    tex: [[u32; 256]; 7],
    samp: [[u32; 128]; 7],
    img: [[u32; 32]; 7],
    tex_pool: usize,
    samp_pool: usize,
    rt_n: usize,
    rt: [Rt; 8],
    rt_depth: Rt,
    /// Actual views supplied to the open rendering instance, for the opt-in attachment diagnostic.
    chain_views: [vk::ImageView; 9],
    vp: [[f32; 4]; 16],
    vp_origin: u32,
    depth_range: [f32; 2],
    scissor: Option<[i32; 4]>,
    stencil: [[u32; 3]; 2],
    poly_off: [f32; 3],
    blend_color: [f32; 4],
    prim_restart: (bool, u32),
    line_width: f32,
    depth_clamp: bool,
    rast_discard: bool,
    cons_raster: bool,
    patch: u32,
    // per submission
    in_pass: bool,
    pass_extent: vk::Extent2D,
    /// the resolution scale of the open pass's targets (1 unless `resolution` scales render targets)
    pass_scale: f32,
    pass_formats: ([i32; 8], usize, i32, u8),
    /// SAMPLES_PASSED counting is on (ResetCounter); the occlusion query open in the current pass
    vis_on: bool,
    occl_q: Option<u32>,
    /// the size of the last pass with colour targets (shadows=0 tells shadow-map passes by a depth-only size of their own)
    last_color: vk::Extent2D,
    /// clears kept until their pass begins (`clear_load`), and the targets they were asked for
    pend: Vec<PendClear>,
    pend_rt: Option<Targets>,
    /// NVN2 push constants: c[24] of the graphics (0) and compute (1) groups
    push: Box<[[u8; 0x800]; 2]>,
    /// conditional render: draws and clears go when true
    render_on: bool,
    alpha_ref: f32,
    /// the bound pixel shader takes output 1 as target 0's second source (dual-source variant)
    dual: bool,
    depth_bounds: (bool, f32, f32),
    sample_mask: u32,
    point_size: f32,
    tess_levels: [f32; 6],
    provoking_last: bool,
    vp_swizzle: [u32; 16],
    tf: [(u64, u64); 4],
    tf_on: bool,
    /// transform feedback: buffers of the capture open around the current draw (0: none), and whether the next
    /// draw continues the capture (its counters) rather than starting at the buffers' start
    tf_active: u32,
    tf_cont: bool,
    /// a mesh draw's records (buffer, offset, bytes) and their stride in words (push constant byte 12)
    mesh_rec: Option<(vk::Buffer, u64, u64)>,
    mesh_stride: u32,
    /// Opt-in, one-shot raw-pointer initializer probe; reads are queued at existing pass boundaries.
    raw_probe: std::cell::RefCell<Option<super::gmem::probe::Probe>>,
    /// Observe the actual selected shader's binding, including later descriptor-cache hits, without rebuilding it.
    raw_probe_source: std::cell::Cell<Option<(u64, vk::DescriptorBufferInfo, bool)>>,
    /// graphics program keys bound whose modules the library did not have (the draw waits for the live translator)
    missing: Vec<(crate::nvn::prog::ShaderKey, u32)>,
    /// block aliases of compressed targets to copy into their images when the pass ends
    copyback: Vec<(
        vk::Image,
        vk::Image,
        u32,
        u32,
        vk::Extent2D,
        vk::Extent2D,
        u32,
    )>,
    /// a stage's generations of what its driver banks hold (c0: storage buffers, compute's uniform table, dispatch
    /// size; c2: texture, sampler and image handles), new at every bind that changes them, and the banks built for them
    bgen: [[u64; 2]; 7],
    cbank: std::cell::RefCell<[[Option<CBank>; 2]; 7]>,
    /// a stage's texture and image descriptors as last resolved (`TexPart`)
    tpart: std::cell::RefCell<[Option<TexPart>; 7]>,
    /// a stage's whole set as last written into the descriptor buffer, and what it was made from (`SetKey`)
    sets: std::cell::RefCell<super::lost::bindings::SetCache<SetKey>>,
    /// a stage's last sets in host memory, one per module, newest first (`Shadow`, descriptor buffers): bound again
    /// when the key is the same, patched for the next set of that module when only its uniform buffers or push
    /// constants changed
    shadow: std::cell::RefCell<[Vec<Box<Shadow>>; 7]>,
    /// (segment seeding, `set_seed_on`) the host copies the queue's state held when the stream this segment is of
    /// began: a module's copy is taken from here when `shadow` has none (`patch_set`)
    seed: Option<Arc<Seeds>>,
    /// the id of the c2 bank `banks` returned last
    c2id: std::cell::Cell<u64>,
    /// the vertex input and vertex buffers last set in this queue's command buffer: (submission, layout words,
    /// buffers by stream) (Pokemon Legends Z-A's draws repeat them: they were set again at every draw)
    vin_last: std::cell::RefCell<(u64, u64, [(vk::Buffer, u64); 32])>,
    /// what the vertex input last set in submission `vin_last.0` was made from: (vertex binds' generation, the vertex
    /// shader's inputs, the pools' generation); the same again sets nothing (Donkey Kong Bananza: 4.4 ms a frame of
    /// vertex input over ~4,500 draws, most repeating the draw before)
    vin_from: std::cell::Cell<(u64, usize, u64)>,
    /// the dynamic state and descriptor-buffer offsets last set in this queue's command buffer (`DynShadow`)
    dyns: std::cell::RefCell<DynShadow>,
    /// push constants' generation (new at every PushConstants)
    pgen: u64,
    /// inline uniform updates' generation (new at every UPDATE_UB): a set whose storage-buffer address is read from a
    /// uniform buffer's memory depends on it, not only on the binding (`SetDeps::ubo_read`)
    ugen: u64,
    /// staged constant blocks by (kind, key): where they are in submission `serial` (support buffer by pass size,
    /// a module's c1, the push banks by generation; each was hashed and staged again at every draw)
    scache: std::cell::RefCell<std::collections::HashMap<(u8, u64), (u64, (vk::Buffer, u64))>>,
    ndve: NdveTransaction,
    /// a segment of a stream is translated (`run_segmented`): the stream's pre-pass made its ordered global effects
    /// (event signals' pending writes, fence values, counter notes) and evaluated its waits and render conditions; the
    /// conditions' results, in record order, are in `seg_rc`
    seg: bool,
    seg_rc: std::collections::VecDeque<bool>,
    /// the guest memory its deferred push constants and buffer binds read, as the pre-pass read it (in record order;
    /// audit L6: read once, not again by the segment later)
    seg_mem: std::collections::VecDeque<Vec<u8>>,
    /// this submission's inline uniform updates (UPDATE_UB), in order (`UbUpdates`): handle and address reads from
    /// uniform banks on the CPU see them, as the GPU will (nxnative `ubo_read`). A segment starts with the updates of
    /// the stream before it (the pre-pass queues them; `fork_state` carries them).
    ub_upd: UbUpdates,
    /// inline uniform updates made while a pass is open and kept until it ends (`ub_inpass`): the draws after one
    /// bind its staged bytes in place of the pool's range, and the copies into the pool are made when the pass ends
    /// (`flush_inpass`). Empty outside a pass; a segment starts and ends with none (it ends its pass).
    inpass: Vec<InPassUpdate>,
    /// their generation in the set keys (`SetKey::inl`): new at every kept update, 0 while none is kept
    inl: u64,
}

/// One inline uniform update kept until its pass ends: guest [dst, dst + n), its bytes staged at `stage` (`len`
/// bytes: `n` rounded up to 256, zeros after the update's), and where the pool's buffer holds the range.
#[derive(Clone, Copy)]
struct InPassUpdate {
    dst: u64,
    n: u64,
    stage: (vk::Buffer, u64),
    len: u64,
    pool: (vk::Buffer, u64),
}

/// Inline uniform updates inside a pass keep it open (`NXGFX_UB_INPASS`: `1` on, `0` off; on by default on iOS, off
/// elsewhere). Each pass ended and begun again costs a tile-based GPU a store and a load of every attachment (15
/// passes a frame in NSMBU's course, about 0.1 ms each on an A14). Off, an update ends the pass and copies at once.
///
/// Two cases. A uniform binding that lies wholly inside the update binds the update's staged bytes. A binding the
/// update lies inside, or that straddles it, binds a copy of the block made for that draw (`ub_scratch`): NSMBU
/// binds a whole 64 KiB buffer and updates 0x40 bytes of it before each of 15 draws a frame
/// (docs/waves/IOS-IPA.md §8l, §8m).
pub(super) fn ub_inpass() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("NXGFX_UB_INPASS").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => UB_INPASS_DEFAULT,
    })
}

/// `ub_inpass` where `NXGFX_UB_INPASS` is not set.
const UB_INPASS_DEFAULT: bool = cfg!(target_os = "ios");

/// How a uniform binding of `n` bytes at `a`, bound as `range` bytes (`ub_bound`), is given to a draw while inline
/// updates are kept in the open pass.
#[derive(Debug, PartialEq, Clone, Copy)]
enum UbHow {
    /// no kept update meets it: the pool's buffer
    Pool,
    /// it lies wholly inside the kept update that last met it: that update's staged bytes (`inpass_staged`)
    Staged,
    /// a kept update covers part of it: a copy of the block with the updates over it (`ub_scratch`)
    Scratch,
}

fn ub_how(kept: &[InPassUpdate], a: u64, n: u64, range: u64) -> UbHow {
    if !inpass_meets(kept, a, range.max(n)) {
        return UbHow::Pool;
    }
    let whole = kept.iter().rposition(|u| a >= u.dst && a + n <= u.dst + u.n);
    let last = kept.iter().rposition(|u| a < u.dst + u.n && u.dst < a + range.max(n));
    if whole.is_some() && whole == last {
        UbHow::Staged
    } else {
        UbHow::Scratch
    }
}

/// Why no copy can stand for the block [a, a + range) at a draw (`ub_scratch`), None when one can. The copy is the
/// pool's buffer as it is before this recording's main commands, with the recording's inline updates laid over it:
/// it lacks whatever else the recording's main commands wrote there on the GPU (`other`: a buffer copy, a clear,
/// transform feedback, a compute store, a counter), and a block that is not one range of one pool's buffer cannot be
/// copied as one. `room`: the bytes from `a` to the end of its pool; `aliased`: the address is a sparse virtual
/// pool's, or the recording binds raw global memory, where a write may come by another address.
fn ub_scratch_refused(a: u64, range: u64, room: u64, aliased: bool, other: &[(u64, u64)]) -> Option<&'static str> {
    if range == 0 || room < range {
        return Some("it is not one range of one pool");
    }
    if aliased {
        return Some("its memory can be written by another address");
    }
    if other.iter().any(|&(w, m)| w < a + range && a < w.saturating_add(m)) {
        return Some("the GPU wrote there earlier in this recording, not by an inline update");
    }
    None
}

/// The parts of the inline updates `upd` ((guest address, bytes), in the order they were made) that show in the
/// block [a, a + len) once all are applied: (update, offset in the update, offset in the block, bytes). A later
/// update hides what an earlier one wrote at the same bytes, so the parts do not overlap and can be copied in any
/// order.
fn overlay_plan(a: u64, len: u64, upd: &[(u64, u64)]) -> Vec<(usize, u64, u64, u64)> {
    let mut covered: Vec<(u64, u64)> = Vec::new();
    let mut out = Vec::new();
    for (i, &(d, n)) in upd.iter().enumerate().rev() {
        let (lo, hi) = (d.max(a), d.saturating_add(n).min(a + len));
        if lo >= hi {
            continue;
        }
        let mut parts = vec![(lo, hi)];
        for &(cl, ch) in &covered {
            let mut next = Vec::with_capacity(parts.len() + 1);
            for (pl, ph) in parts {
                if ch <= pl || ph <= cl {
                    next.push((pl, ph));
                    continue;
                }
                if pl < cl {
                    next.push((pl, cl));
                }
                if ch < ph {
                    next.push((ch, ph));
                }
            }
            parts = next;
        }
        for (pl, ph) in parts {
            out.push((i, pl - d, pl - a, ph - pl));
            covered.push((pl, ph));
        }
    }
    out
}

/// A copy of the uniform block [a, a + len) as a draw in the open pass must see it, in staging memory: (buffer,
/// offset). The pool's buffer holds the block without the updates kept in the pass (their copies are made when
/// the pass ends), and no buffer copy can be recorded inside a pass, so the copy is recorded into the commands
/// that run right before this recording's main ones (`Sub::mid`): the pool's range as every earlier command left
/// it, then the parts of this recording's inline updates that show (`overlay_plan`: those kept in the pass, and
/// those made earlier whose copies into the pool are in the main commands and so come later). The caller has
/// asked `ub_scratch_refused`. One copy per block, length and number of updates so far.
fn ub_scratch(g: &Gpu, sub: &mut Sub, a: u64, len: u64) -> Option<(vk::Buffer, u64)> {
    let key = (a, len, sub.inl_upd.len());
    if let Some(&r) = sub.memo_scratch.get(&key) {
        return Some(r);
    }
    let (pb, po, _) = resolve_cached(g, sub, a, len)?;
    let (chunk, off) = sub.stage_alloc(g, len);
    let buf = sub.stage_ptr(chunk).1;
    let ranges: Vec<(u64, u64)> = sub.inl_upd.iter().map(|u| (u.0, u.1)).collect();
    let plan = overlay_plan(a, len, &ranges);
    let cb = sub.mid_cb(g);
    unsafe {
        g.dev().cmd_copy_buffer(
            cb,
            pb,
            buf,
            &[vk::BufferCopy {
                src_offset: po,
                dst_offset: off,
                size: len,
            }],
        )
    };
    super::queue::full_barrier(g, cb);
    for &(i, from, to, n) in &plan {
        let (_, _, sb, so) = sub.inl_upd[i];
        unsafe {
            g.dev().cmd_copy_buffer(
                cb,
                sb,
                buf,
                &[vk::BufferCopy {
                    src_offset: so + from,
                    dst_offset: off + to,
                    size: n,
                }],
            )
        };
    }
    super::queue::full_barrier(g, cb);
    super::perf::inc(super::perf::C::UbScratch);
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
        crate::vklog!(
            "inline uniform update: a draw in its pass binds a copy of the block at {a:#x}, {len:#x} bytes, with \
             {} parts of {} updates over it (NXGFX_UB_INPASS)",
            plan.len(),
            ranges.len()
        );
    }
    sub.memo_scratch.insert(key, (buf, off));
    Some((buf, off))
}

/// The staged bytes that stand for the pool's [a, a + n) while its update is kept (`QState::inpass`): the last
/// kept update that holds the whole range, as (buffer, offset, bytes left in its staged copy).
fn inpass_staged(kept: &[InPassUpdate], a: u64, n: u64) -> Option<(vk::Buffer, u64, u64)> {
    kept.iter()
        .rev()
        .find(|u| a >= u.dst && a + n <= u.dst + u.n)
        .map(|u| (u.stage.0, u.stage.1 + (a - u.dst), u.len - (a - u.dst)))
}

/// Whether guest [a, a + n) meets a kept update's range.
fn inpass_meets(kept: &[InPassUpdate], a: u64, n: u64) -> bool {
    a != 0 && n != 0 && kept.iter().any(|u| a < u.dst + u.n && u.dst < a.saturating_add(n))
}

/// Whether a plain draw may go on in the open pass while updates are kept: nothing it can read of the pool's
/// buffers meets a kept range, except uniform bindings that lie wholly inside the update that last covered them
/// (those bind the staged bytes, `ubo_info`). Asked of everything bound, used by the draw's shaders or not: a
/// uniform binding that straddles a kept range, a storage buffer or a vertex buffer over one, or an index buffer
/// there (`index`: its address and the most bytes the draw reads of it, (0, 0) for none) reads the pool's buffer,
/// which does not hold the update yet.
#[cfg(test)]
fn inpass_draw_ok(qs: &QState, index: (u64, u64)) -> bool {
    inpass_conflict(qs, index, &ScratchCtx { max_ubo: 65536, raw: false, other: &[] }).is_none()
}

/// What `inpass_conflict` asks about a block that would need a copy (`ub_scratch_refused`): the device's largest
/// uniform range, whether the recording binds raw global memory, and what its main commands wrote on the GPU.
struct ScratchCtx<'a> {
    max_ubo: u64,
    raw: bool,
    other: &'a [(u64, u64)],
}

/// `inpass_draw_ok`'s reason for a draw that may not go on: what reads which kept range through the pool.
fn inpass_conflict(qs: &QState, index: (u64, u64), sc: &ScratchCtx) -> Option<String> {
    let kept = &qs.inpass;
    if qs.tf_on || qs.tf_active != 0 {
        return Some("transform feedback is on".into());
    }
    for st in 0..7 {
        for (k, &(a, n)) in qs.ubo[st].iter().enumerate() {
            if a == 0 || n == 0 {
                continue;
            }
            // a kept update over part of the binding (or a later one over part of a binding an earlier one held
            // whole): the pool's buffer lacks it and no staged copy holds the block; a copy of the block is made
            // for the draw (`ubo_info`), unless one cannot stand for it
            let room = room_cached(a);
            let range = ub_bound(n, room, sc.max_ubo);
            if ub_how(kept, a, n, range) == UbHow::Scratch {
                let aliased = sc.raw || crate::nvn::vpool::is_sparse(a);
                if let Some(why) = ub_scratch_refused(a, range, room, aliased, sc.other) {
                    return Some(format!(
                        "stage {st}'s uniform binding {k} at {a:#x}+{n:#x} holds an update and cannot be copied: {why}"
                    ));
                }
            }
        }
        for (k, &(a, n)) in qs.ssbo[st].iter().enumerate() {
            if inpass_meets(kept, a, n) {
                return Some(format!("stage {st}'s storage binding {k} at {a:#x}+{n:#x} is over an update"));
            }
        }
    }
    if let Some((k, &(a, n))) = qs.vbuf.iter().enumerate().find(|(_, &(a, n))| inpass_meets(kept, a, n)) {
        return Some(format!("vertex buffer {k} at {a:#x}+{n:#x} is over an update"));
    }
    inpass_meets(kept, index.0, index.1)
        .then(|| format!("the index buffer at {:#x}+{:#x} is over an update", index.0, index.1))
}

/// `mem::note_gpu_write` for an inline uniform update's copy into its pool: not one of the writes a block's copy
/// lacks (`Sub::gpu_wr`), since the copy has the update's bytes laid over it (`Sub::inl_upd`).
fn note_inline_write(g: &Gpu, sub: &mut Sub, a: u64, n: u64) {
    let k = sub.gpu_wr.len();
    super::mem::note_gpu_write(g, sub, a, n);
    sub.gpu_wr.truncate(k);
}

/// The kept updates' copies into the pool's buffers, in the order they were made; the pass has just ended.
fn flush_inpass(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    if qs.inpass.is_empty() {
        return;
    }
    for u in std::mem::take(&mut qs.inpass) {
        unsafe {
            g.dev().cmd_copy_buffer(
                sub.main,
                u.stage.0,
                u.pool.0,
                &[vk::BufferCopy {
                    src_offset: u.stage.1,
                    dst_offset: u.pool.1,
                    size: u.n,
                }],
            )
        };
        note_inline_write(g, sub, u.dst, u.n);
    }
    qs.inl = 0;
    barrier(g, sub);
}

/// Inline uniform updates queued in one submission: (guest address, offset into `bytes`, length), and the span of
/// guest addresses they cover.
#[derive(Default, Clone)]
struct UbUpdates {
    list: Vec<(u64, u32, u32)>,
    bytes: Vec<u8>,
    span: (u64, u64),
}

impl UbUpdates {
    fn push(&mut self, dst: u64, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if self.list.is_empty() {
            self.span = (dst, dst + data.len() as u64);
        } else {
            self.span = (self.span.0.min(dst), self.span.1.max(dst + data.len() as u64));
        }
        self.list.push((dst, self.bytes.len() as u32, data.len() as u32));
        self.bytes.extend_from_slice(data);
    }
    fn clear(&mut self) {
        self.list.clear();
        self.bytes.clear();
    }
    /// The 4 bytes at `a` with the queued updates over them applied, in order, on top of `mem`.
    fn word(&self, a: u64, mem: u32) -> u32 {
        if self.list.is_empty() || a + 4 <= self.span.0 || self.span.1 <= a {
            return mem;
        }
        let mut w = mem.to_le_bytes();
        for &(d, o, n) in &self.list {
            let (lo, hi) = (d.max(a), (d + n as u64).min(a + 4));
            for x in lo..hi {
                w[(x - a) as usize] = self.bytes[o as usize + (x - d) as usize];
            }
        }
        u32::from_le_bytes(w)
    }
}

#[derive(Clone)]
struct ComputeSnapshot {
    shader: Arc<Module>,
    dispatch: p_dispatch,
    ubo: [(u64, u64); 16],
    ssbo: [(u64, u64); 16],
    tex: [u32; 256],
    samp: [u32; 128],
    img: [u32; 32],
    tex_pool: usize,
    samp_pool: usize,
    push: [u8; 0x800],
    pool_generation: u64,
    textures: Vec<(i32, u32, Option<super::tables::CapturedTexture>)>,
    images: Vec<(i32, u32, Option<super::tables::CapturedTexture>)>,
}

#[derive(Default)]
struct NdveTransaction {
    pending: Vec<ComputeSnapshot>,
}

/// A stage's texture / image descriptors as last resolved: valid for the same module while its handle bank (c2), the
/// pools' bases and the submission stand (Pokemon Legends Z-A binds new uniform buffers at nearly every draw and its
/// textures far less often: their views and samplers were looked up again at each, ~2 ms a frame). Not kept for a
/// shader that reads handles from a uniform buffer (bindless) or for buffer textures.
struct TexPart {
    module: (usize, crate::nvn::prog::ShaderKey),
    gen: u64,
    pools: (i32, i32),
    serial: u64,
    image_gen: u64,
    imgs: Vec<(u32, vk::DescriptorType, vk::DescriptorImageInfo)>,
}

/// What a stage's descriptor set is made from, when nothing else goes into it (`set_key`): the same key in the same
/// submission and descriptor-buffer chunk is the same set, and its offset is bound again instead of building and
/// writing it (Donkey Kong Bananza: 15,400 sets a frame, 27 ms, most of them the set of the draw before).
#[derive(Clone, Copy, PartialEq)]
struct SetKey {
    module: (usize, crate::nvn::prog::ShaderKey),
    bgen: [u64; 2],
    ubo: [(u64, u64); 16],
    pgen: u64,
    /// (the inline-update generation, the uniform buffers whose memory the set reads a storage address from, by bit
    /// (bank - 3)): (0, 0) for a set that reads none
    ugen: (u64, u16),
    /// the generation of the inline uniform updates kept in the open pass (`QState::inl`; 0 with none): a set
    /// made while one is kept may bind its staged bytes in place of the pool's range
    inl: u64,
    extent: (u32, u32),
    pools: (i32, i32),
    dispatch: [u32; 3],
    base_instance: u32,
    serial: u64,
    image_gen: u64,
    chunk: usize,
    /// a task / mesh shader's draw records (`Res::MeshDraw`): each mesh draw stages its own {count, first}, so a set
    /// reused from an earlier draw read that draw's `first` (lane K2)
    mesh: (u64, u64, u64),
}

/// A stage's last set as written into the descriptor buffer, kept in host memory with the key it was made for: a set
/// whose key differs from it only in uniform buffers or push constants is this copy with those slots written again
/// (`patch_set`) instead of the whole set resolved and written (MKW binds new uniform buffers at nearly every draw).
#[derive(Clone)]
struct Shadow {
    /// the module the set is of
    module: (usize, crate::nvn::prog::ShaderKey),
    /// the key (None: the copy is of a set no key covers, or of an unfinished patch)
    key: Option<SetKey>,
    /// where the keyed set was written (in the key's submission and chunk)
    off: u64,
    /// the bytes are a whole set as written into a chunk (a set written without the fill leaves them stale)
    valid: bool,
    /// the whole set: the filled buffer slots, the set's own descriptors, zeros elsewhere
    bytes: Vec<u8>,
    /// POOL_GEN sampled before the set's descriptors were resolved
    memory_generation: u64,
    /// the loss ring's record of the set's buffer descriptors (`lost::ring::note_set`)
    ring: [(u32, i32, u64, u64, u64); super::lost::ring::MAXB],
    nr: usize,
    /// (segment seeding) `image::TEX_DUE` when its texture slots were resolved, and whether one of them is a twin view
    /// (`image::is_twin_view`: copied per submission, never taken over into another one)
    due: u64,
    twin: bool,
}

/// `NXGFX_SET_SEED` (default on; `0` the old path): a segment of a stream starts with the stage sets' host copies the
/// queue's state held when the stream began (`QState::seed`), so its first set of a module is patched from that copy
/// instead of built whole (SET-FAST: ~700 whole sets a frame, 95-97 % "no copy of the module", each segment starting
/// empty). A copy from another submission is patched with every slot that has a per-submission effect made again
/// (`CL_SUBMIT`: staged banks, push constants and support bytes, storage buffers and images with their GPU-write notes,
/// draw records); only its uniform-buffer and sampled-texture slots are kept, as a patch keeps them.
fn set_seed_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| set_patch_on() && std::env::var("NXGFX_SET_SEED").as_deref() != Ok("0"))
}

/// Stage sets are written in host memory first and patched from their copy (`Shadow`) unless `NXGFX_SET_PATCH=0`, the
/// fill is off (`NXGFX_DB_FILL=0`: unbound slots keep what the chunk held) or a descriptor diagnosis reads the chunk
/// (`NXGFX_DB_POISON`, `NXGFX_MESH_BINDINGS`).
fn set_patch_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("NXGFX_SET_PATCH").as_deref() != Ok("0")
            && db_fill_on()
            && !db_poison_on()
            && !super::lost::bindings::enabled()
    })
}

/// Host copies kept per stage (one per module, the least recently written replaced): draws interleave shaders per
/// stage, each with its own sets (MKW's race: with 8, a third of the whole sets found no copy of their module; 128 left
/// its ~520 whole sets a frame as they were, MKW-PERF3).
const SHADOWS: usize = 32;

/// The host copy for a set of `module` about to be written: that module's, or a new one, or the least recently written
/// one's; moved to the front (newest).
fn shadow_slot(list: &mut Vec<Box<Shadow>>, module: (usize, crate::nvn::prog::ShaderKey)) -> &mut Shadow {
    let i = match list.iter().position(|s| s.module == module) {
        Some(i) => i,
        None if list.len() < SHADOWS => {
            list.push(Box::new(Shadow {
                module,
                key: None,
                off: 0,
                valid: false,
                bytes: Vec::new(),
                memory_generation: 0,
                ring: Default::default(),
                nr: 0,
                due: 0,
                twin: false,
            }));
            list.len() - 1
        }
        None => list.len() - 1,
    };
    list[..=i].rotate_right(1);
    let s = &mut list[0];
    if s.module != module {
        // another module's copy: nothing of it is this module's set
        s.module = module;
        s.key = None;
        s.valid = false;
    }
    s
}

/// What a stage-set slot is made from, for patching (`res_class`, `patch_classes`): bits 0..16 the uniform buffer
/// c(3 + k) bound there (or a storage address read from its memory), then these.
const CL_PUSH: u32 = 1 << 16;
/// c0: the bank bound itself, or a storage buffer whose address is read from it
const CL_C0: u32 = 1 << 17;
/// c2: the bank bound itself, or a storage buffer whose address is read from it
const CL_C2: u32 = 1 << 18;
const CL_SUPPORT: u32 = 1 << 19;
const CL_MESH: u32 = 1 << 20;
/// textures and images (their handles are in c2; the views depend on the pools and the registered images)
const CL_TEX: u32 = 1 << 21;
/// a slot with a per-submission effect (staged bytes, a GPU-write note, a draw record): made again in every submission
/// (only a seeded copy from another submission asks for it: `patch_classes`)
const CL_SUBMIT: u32 = 1 << 22;

/// The classes stage-set resource `r` depends on, `CL_SUBMIT` for every slot but a uniform buffer bound directly and a
/// sampled texture (resolved from global state only: the pools, the registered images).
fn res_class(r: &Res) -> u32 {
    let sub = match r {
        Res::Cbuf { bank: 3..=18 } | Res::Tex { .. } | Res::Pool => 0,
        _ => CL_SUBMIT,
    };
    res_class_of(r) | sub
}

/// `res_class` without `CL_SUBMIT` (0: only on the module and the submission).
fn res_class_of(r: &Res) -> u32 {
    let slot = |s: i32| match s {
        0 => CL_C0,
        -1 | 2 => CL_C2,
        3..=18 => 1 << (s - 3),
        24..=29 => CL_PUSH,
        _ => 0,
    };
    match r {
        Res::Cbuf { bank: 24..=29 } => CL_PUSH,
        Res::Cbuf { bank } => slot(*bank as i32),
        Res::Support => CL_SUPPORT,
        Res::Sbuf { cb_slot: super::gmem::CB_SLOT, .. } => u32::MAX,
        Res::Sbuf { cb_slot, .. } => slot(*cb_slot),
        Res::Tex { .. } | Res::Img { .. } => CL_TEX,
        Res::MeshDraw => CL_MESH,
        Res::Pool => 0,
    }
}

/// The classes whose slots a set keyed `new` needs written again over the module's set keyed `old` (`patch_set`);
/// None when it is another module's or another submission's set (staging is per submission). Every other slot names
/// what a whole set would: a slot's class holds everything its descriptor is made from.
#[cfg(test)]
fn patch_classes(old: &SetKey, new: &SetKey) -> Option<u32> {
    patch_classes_x(old, new, false)
}

/// `patch_classes`; `cross`: a copy of another submission is patched too (segment seeding), with every `CL_SUBMIT`
/// slot made again.
fn patch_classes_x(old: &SetKey, new: &SetKey, cross: bool) -> Option<u32> {
    if old.module != new.module || (old.serial != new.serial && !cross) {
        return None;
    }
    let mut c = ubos_changed(old, new) as u32;
    if old.serial != new.serial {
        c |= CL_SUBMIT;
    }
    if old.pgen != new.pgen {
        c |= CL_PUSH;
    }
    // an inline update may have rewritten a storage address in a uniform buffer's memory: those slots again
    if old.ugen.0 != new.ugen.0 {
        c |= new.ugen.1 as u32;
    }
    // a uniform binding may name a kept update's staged bytes in one and the pool's buffer in the other: every
    // uniform slot again
    if old.inl != new.inl {
        c |= 0xffff;
    }
    if old.bgen[0] != new.bgen[0] || old.base_instance != new.base_instance || old.dispatch != new.dispatch {
        c |= CL_C0;
    }
    if old.bgen[1] != new.bgen[1] {
        c |= CL_C2 | CL_TEX;
    }
    if old.image_gen != new.image_gen || old.pools != new.pools {
        c |= CL_TEX;
    }
    if old.extent != new.extent {
        c |= CL_SUPPORT;
    }
    if old.mesh != new.mesh {
        c |= CL_MESH;
    }
    Some(c)
}

/// (diagnosis, `NXGFX_PROFILE=1`) why stage sets were built whole: what differed from the module's last set, counted
/// and logged every 20,000 whole sets. `copy` (no last set): 0 the stage keeps no copy of the module, 1 its copy is not
/// a valid set, 2 it is one but unkeyed, 3 the set has raw global memory (never patched).
fn note_set_miss(old: Option<&SetKey>, new: Option<&SetKey>, copy: u8) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    const NAMES: [&str; 16] = [
        "no key", "no last set", "c0", "c2", "base instance/dispatch", "submission", "images", "pools",
        "extent", "draw records", "uniforms read as addresses", "pools changed/other",
        "(no last set: no copy of the module", "a copy not valid", "a valid copy unkeyed", "raw global memory)",
    ];
    static N: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
    static ALL: AtomicU64 = AtomicU64::new(0);
    if !super::perf::fine() {
        return;
    }
    if old.is_none() && new.is_some() {
        N[12 + copy.min(3) as usize].fetch_add(1, Relaxed);
    }
    let i = match (old, new) {
        (_, None) => 0,
        (None, _) => 1,
        (Some(o), Some(n)) if o.bgen[0] != n.bgen[0] => 2,
        (Some(o), Some(n)) if o.bgen[1] != n.bgen[1] => 3,
        (Some(o), Some(n)) if o.base_instance != n.base_instance || o.dispatch != n.dispatch => 4,
        (Some(o), Some(n)) if o.serial != n.serial => 5,
        (Some(o), Some(n)) if o.image_gen != n.image_gen => 6,
        (Some(o), Some(n)) if o.pools != n.pools => 7,
        (Some(o), Some(n)) if o.extent != n.extent => 8,
        (Some(o), Some(n)) if o.mesh != n.mesh => 9,
        (Some(o), Some(n)) if o.module == n.module && (ubos_changed(o, n) != 0 || o.ugen != n.ugen) => 10,
        _ => 11,
    };
    N[i].fetch_add(1, Relaxed);
    if ALL.fetch_add(1, Relaxed) % 20000 == 19999 {
        let s: Vec<String> = (0..16).map(|k| format!("{} {}", NAMES[k], N[k].swap(0, Relaxed))).collect();
        crate::vklog!("whole stage sets, last 20000, by what differed from the module's last set: {}", s.join(", "));
    }
}

/// (diagnosis, `NXGFX_PROFILE=1`) the classes stage-set patches remade, counted and logged every 100,000 patches.
fn note_patch(classes: u32) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    const NAMES: [&str; 7] = ["uniform buffers", "push", "c0", "c2", "support", "draw records", "textures"];
    static N: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
    static ALL: AtomicU64 = AtomicU64::new(0);
    if !super::perf::fine() {
        return;
    }
    if classes & 0xffff != 0 {
        N[0].fetch_add(1, Relaxed);
    }
    for (k, n) in N.iter().enumerate().skip(1) {
        if classes & (1 << (15 + k)) != 0 {
            n.fetch_add(1, Relaxed);
        }
    }
    if ALL.fetch_add(1, Relaxed) % 100_000 == 99_999 {
        let s: Vec<String> = (0..7).map(|k| format!("{} {}", NAMES[k], N[k].swap(0, Relaxed))).collect();
        let part = |i: usize| {
            let n = SET_PARTS[i][3].swap(0, Relaxed).max(1) as f64;
            let v: Vec<String> = (0..3).map(|k| format!("{:.0}", SET_PARTS[i][k].swap(0, Relaxed) as f64 / n)).collect();
            format!("{} ({n:.0} sets)", v.join("/"))
        };
        crate::vklog!(
            "stage-set patches, last 100000, by class remade: {}; ns a set before the bindings / bindings / chunk copy: whole {}, patched {}",
            s.join(", "),
            part(0),
            part(1)
        );
    }
}

/// (diagnosis, `NXGFX_PROFILE=1`) `stage_set`'s parts, [whole, patched]: ns before the bindings loop (banks, checks),
/// in it, copying the host set into the chunk; the sets counted.
static SET_PARTS: [[std::sync::atomic::AtomicU64; 4]; 2] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 4] }; 2];

fn note_set_part(patch: bool, part: usize, t: Option<std::time::Instant>) {
    if let Some(t) = t {
        SET_PARTS[patch as usize][part].fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The uniform buffers (bit k: c(3 + k)) whose bound range differs between two keys.
fn ubos_changed(old: &SetKey, new: &SetKey) -> u16 {
    let mut v = 0u16;
    for k in 0..16 {
        if old.ubo[k] != new.ubo[k] {
            v |= 1 << k;
        }
    }
    v
}

/// The key of stage set `m` for this draw, or None when the set reads something the key does not cover: texture
/// handles from a uniform buffer or a bound buffer (bindless), buffer textures, the resolution scale, a pass dump.
fn set_key(
    g: &Gpu,
    sub: &Sub,
    qs: &QState,
    m: &Module,
    dispatch: [u32; 3],
    base_instance: u32,
) -> Option<SetKey> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("NXGFX_SET_CACHE").as_deref() != Ok("0"))
        || passdump::active()
        || super::scale::active()
        || (m.stage == 5 && super::indlog::watched(&m.key))
    {
        return None;
    }
    let d = facts(m).deps?;
    let st = m.stage as usize;
    // an indirect dispatch's set points at a c0 of its own (`private_c0`): never reused
    if private_c0(st, facts(m).need[0].1) {
        return None;
    }
    // the dispatch size and the base instance are in c0 only, and matter only to a set that reads their words
    let (di, bi) = if !d.c0 || !d.draw {
        ([0; 3], 0)
    } else if st == 5 {
        (dispatch, 0)
    } else {
        ([0; 3], base_instance)
    };
    Some(SetKey {
        module: (m as *const Module as usize, m.key),
        bgen: [
            if d.c0 { qs.bgen[st][0] } else { 0 },
            if d.c2 { qs.bgen[st][1] } else { 0 },
        ],
        ubo: masked_ubos(&qs.ubo[st], d.ubo),
        pgen: if d.push { qs.pgen } else { 0 },
        ugen: ub_read_key(qs, &d),
        inl: if d.ubo != 0 { qs.inl } else { 0 },
        extent: if d.support {
            (qs.pass_extent.width, qs.pass_extent.height)
        } else {
            (0, 0)
        },
        pools: pool_bases(qs),
        dispatch: di,
        base_instance: bi,
        serial: sub.serial,
        image_gen: set_image_gen(g),
        chunk: sub.db_cur,
        mesh: match qs.mesh_rec {
            Some((b, o, r)) if m.res.iter().any(|(_, r)| matches!(r, Res::MeshDraw)) => {
                (vk::Handle::as_raw(b), o, r)
            }
            _ => (0, 0, 0),
        },
    })
}

/// `SetKey::ugen`: a set that reads a storage buffer's address from a uniform buffer's memory is keyed by the inline
/// updates queued since (`QState::ugen`), since an UPDATE_UB rewrites that memory under the same binding (a set built
/// before it was bound again after it, holding the old address); other sets are not.
fn ub_read_key(qs: &QState, d: &SetDeps) -> (u64, u16) {
    if d.ubo_read != 0 {
        (qs.ugen, d.ubo_read)
    } else {
        (0, 0)
    }
}

/// What a stage set reads of the queue's state besides its module, the submission, the pools and the images
/// (`set_deps`): the key holds only these, so a bind the shader does not read keeps its set (MKW: ~5,000 sets a
/// frame, ~4% reused, while the game binds new uniform buffers and push constants at nearly every draw).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SetDeps {
    /// c0 (storage-buffer table; compute's uniform table, dispatch size; a graphics stage's base instance)
    c0: bool,
    /// c2 (texture, sampler and image handles)
    c2: bool,
    /// the uniform buffers c3..c18 bound in the set or read for a storage buffer's address, by bit (bank - 3)
    ubo: u16,
    /// of those, the ones whose memory a storage buffer's address is read from (an inline update can change it
    /// under the same binding: `QState::ugen`)
    ubo_read: u16,
    /// the push-constant banks c24..c29
    push: bool,
    /// the support buffer (the pass extent)
    support: bool,
    /// c0's draw words (`reads_draw_words`: the base instance, compute's dispatch size)
    draw: bool,
}

/// What a module's stage set needs, read from its bindings once (`Module::facts`): each draw read them again, six passes
/// over the bindings a set (MKW: ~4,000 sets a frame).
#[derive(Debug)]
pub(super) struct Facts {
    deps: Option<SetDeps>,
    need: [(bool, bool); 2],
    draw: bool,
    /// its texture part can be kept (`TexPart`): every texture / image handle in c2, no buffer texture
    tex_cacheable: bool,
    /// it binds raw global memory (`gmem::CB_SLOT`)
    raw: bool,
    /// the bytes it can read of uniform bank c(3 + k) (`shader::cbuf_used`); `u64::MAX`: no bound known
    ub_used: [u64; 16],
}

/// `Facts::ub_used` from a module's words and bindings.
fn ub_used(m: &Module) -> [u64; 16] {
    let mut out = [u64::MAX; 16];
    let used = super::shader::cbuf_used(&m.words);
    for (binding, r) in &m.res {
        if let Res::Cbuf { bank: k @ 3..=18 } = r {
            if let Some(&(_, n)) = used.iter().find(|(b, _)| b == binding) {
                out[(*k - 3) as usize] = n;
            }
        }
    }
    out
}

fn facts(m: &Module) -> &Facts {
    m.facts.get_or_init(|| Facts {
        ub_used: ub_used(m),
        deps: set_deps(m),
        need: bank_needs(m),
        draw: reads_draw_words(m),
        tex_cacheable: m.res.iter().all(|(_, r)| match r {
            Res::Tex { cbuf_slot, ty, .. } | Res::Img { cbuf_slot, ty, .. } => {
                let (t, s) = tex_slots(*cbuf_slot);
                (t == 2 || t == -1) && (s == 2 || s == -1) && *ty != 2
            }
            _ => true,
        }),
        raw: m
            .res
            .iter()
            .any(|(_, r)| matches!(r, Res::Sbuf { cb_slot: super::gmem::CB_SLOT, .. })),
    })
}

/// Whether a set of `m` reads the words of c0 that each draw or dispatch writes (a graphics stage's base instance at
/// 0x644, compute's dispatch size at 0x200..0x20c): c0 bound itself, or a storage-buffer record or a handle read over
/// them. A set that reads c0 only for other storage-buffer records (their addresses) is the same set for every base
/// instance: MKW draws with a new base instance at most draws, and each one made its storage buffers and c0 again.
fn reads_draw_words(m: &Module) -> bool {
    let (lo, hi) = if m.stage == 5 { (0x200u32, 0x20cu32) } else { (0x644, 0x648) };
    // NVN2 compute's copy of the dispatch size (`C0_DISPATCH_NVN2`)
    let (lo2, hi2) = if m.stage == 5 {
        (C0_DISPATCH_NVN2 as u32, C0_DISPATCH_NVN2 as u32 + 12)
    } else {
        (lo, hi)
    };
    m.res.iter().any(|(_, r)| match r {
        Res::Cbuf { bank: 0 } => true,
        Res::Sbuf { cb_slot: 0, cb_off, .. } => {
            let end = cb_off.saturating_add(12);
            (*cb_off < hi && lo < end) || (*cb_off < hi2 && lo2 < end)
        }
        Res::Tex { cbuf_slot, .. } | Res::Img { cbuf_slot, .. } => {
            let (t, s) = tex_slots(*cbuf_slot);
            t == 0 || s == 0
        }
        _ => false,
    })
}

/// The set's dependencies, or None when it reads texture handles from somewhere other than c2 (bindless) or binds
/// a buffer texture (the key does not cover those).
fn set_deps(m: &Module) -> Option<SetDeps> {
    let mut d = SetDeps::default();
    let slot = |d: &mut SetDeps, s: i32| match s {
        0 => d.c0 = true,
        -1 | 2 => d.c2 = true,
        3..=18 => d.ubo |= 1 << (s - 3),
        // a storage buffer whose address the game pushed (`bank_u64`)
        24..=29 => d.push = true,
        _ => {}
    };
    for (_, r) in &m.res {
        match r {
            Res::Tex { cbuf_slot, ty, .. } | Res::Img { cbuf_slot, ty, .. } => {
                let (t, s) = tex_slots(*cbuf_slot);
                if !((t == 2 || t == -1) && (s == 2 || s == -1) && *ty != 2) {
                    return None;
                }
                d.c2 = true;
            }
            Res::Cbuf { bank } => match *bank {
                24..=29 => d.push = true,
                b => slot(&mut d, b as i32),
            },
            Res::Sbuf { cb_slot, .. } if *cb_slot != super::gmem::CB_SLOT => {
                slot(&mut d, *cb_slot);
                if (3..=18).contains(cb_slot) {
                    d.ubo_read |= 1 << (cb_slot - 3);
                }
            }
            Res::Support => d.support = true,
            _ => {}
        }
    }
    d.draw = d.c0 && reads_draw_words(m);
    Some(d)
}

/// Which of c0 / c2 a stage set of `m` uses: (its bytes are read: storage-buffer addresses, texture handles; the bank
/// is bound itself), for `QState::banks`.
fn bank_needs(m: &Module) -> [(bool, bool); 2] {
    let mut n = [(false, false); 2];
    let mut read = |s: i32| match s {
        0 => n[0].0 = true,
        -1 | 2 => n[1].0 = true,
        _ => {}
    };
    for (_, r) in &m.res {
        match r {
            Res::Tex { cbuf_slot, .. } | Res::Img { cbuf_slot, .. } => {
                let (t, s) = tex_slots(*cbuf_slot);
                read(t);
                read(s);
            }
            Res::Sbuf { cb_slot, .. } if *cb_slot != super::gmem::CB_SLOT => read(*cb_slot),
            _ => {}
        }
    }
    for (_, r) in &m.res {
        match r {
            Res::Cbuf { bank: 0 } => n[0].1 = true,
            Res::Cbuf { bank: 2 } => n[1].1 = true,
            _ => {}
        }
    }
    n
}

/// The uniform buffers of `mask` (bit k: c(3 + k)); the others as unbound.
fn masked_ubos(ubo: &[(u64, u64); 16], mask: u16) -> [(u64, u64); 16] {
    let mut v = [(0, 0); 16];
    for (k, u) in ubo.iter().enumerate() {
        if mask >> k & 1 != 0 {
            v[k] = *u;
        }
    }
    v
}

/// A stage's c0 or c2 as last built: valid while its generation (and for c0 the dispatch size and base instance)
/// stands; where it was staged in submission `serial` (Pokemon Legends: Z-A, ~1,700 draws a frame: building, hashing
/// and staging 5 KB a stage a draw was most of the descriptor work; a uniform buffer bind, the most common one, changes
/// neither bank of a graphics stage, and a texture bind only c2)
struct CBank {
    gen: u64,
    dispatch: [u32; 3],
    base_instance: u32,
    bytes: Arc<Vec<u8>>,
    staged: Option<(u64, (vk::Buffer, u64))>,
    /// c2's sources as built (texture, sampler, image handles): a bind of the same handles keeps the bank unbuilt
    src: Option<Box<C2Src>>,
    /// new whenever the bytes change (what depends on them is kept by it)
    id: u64,
}

type C2Src = ([u32; 256], [u32; 128], [u32; 32]);

/// The bytes of a bank a set does not read (`QState::banks`).
fn empty_bank() -> Arc<Vec<u8>> {
    static E: std::sync::OnceLock<Arc<Vec<u8>>> = std::sync::OnceLock::new();
    E.get_or_init(|| Arc::new(Vec::new())).clone()
}

fn new_bgen() -> u64 {
    static G: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    G.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl QState {
    /// `bytes` staged in `sub`, once per submission for the same (kind, key).
    fn staged(
        &self,
        g: &Gpu,
        sub: &mut Sub,
        kind: u8,
        key: u64,
        bytes: impl FnOnce() -> Vec<u8>,
    ) -> (vk::Buffer, u64) {
        let mut c = self.scache.borrow_mut();
        if let Some(&(serial, r)) = c.get(&(kind, key)) {
            if serial == sub.serial {
                return r;
            }
        }
        if c.len() > 4096 {
            c.clear();
        }
        let r = sub.stage_bytes(g, &bytes());
        c.insert((kind, key), (sub.serial, r));
        r
    }

    /// c0 of stage `st` changes (storage buffers; compute's uniform buffers)
    fn bump0(&mut self, st: usize) {
        if st < 7 {
            self.bgen[st][0] = new_bgen();
        }
    }
    /// c2 of stage `st` changes (texture, sampler, image handles)
    fn bump2(&mut self, st: usize) {
        if st < 7 {
            self.bgen[st][1] = new_bgen();
        }
    }

    /// c0 / c2 of stage `st` and where they are staged in `sub` (built and staged again only when they changed).
    /// `need[i]` = (the set reads bank i's bytes, the set binds the bank itself): a bank the set does not read is
    /// neither built nor staged (empty bytes, a null buffer), one it only reads is not staged (MKW: c0 holds the
    /// base instance, new at most draws, and was built and staged again for every stage of them).
    fn banks(
        &self,
        g: &Gpu,
        sub: &mut Sub,
        st: usize,
        dispatch: [u32; 3],
        base_instance: u32,
        need: [(bool, bool); 2],
        draw0: bool,
    ) -> (
        Arc<Vec<u8>>,
        Arc<Vec<u8>>,
        (vk::Buffer, u64),
        (vk::Buffer, u64),
    ) {
        let mut cb = self.cbank.borrow_mut();
        let [b0, b2] = &mut cb[st];
        // c2 does not depend on the dispatch size or base instance
        let (di, bi) = if st == 5 {
            (dispatch, 0)
        } else {
            ([0; 3], base_instance)
        };
        // c0's draw words (base instance, dispatch size) count only when the set binds c0 or reads them
        // (`reads_draw_words`): a bank built for another draw has the same storage-buffer records; it keeps the draw
        // words it was built with, so a set that does read them builds it again
        let draw0 = draw0 || need[0].1;
        // a bind that leaves the bytes as they were (the same handles bound again) keeps the staged copy
        let renew = |slot: &mut Option<CBank>,
                     gen: u64,
                     di: [u32; 3],
                     bi: u32,
                     draw: bool,
                     build: &dyn Fn() -> Vec<u8>| {
            if slot.as_ref().is_some_and(|c| {
                c.gen == gen && (!draw || (c.dispatch == di && c.base_instance == bi))
            }) {
                return;
            }
            let bytes = build();
            match slot {
                Some(c) if *c.bytes == bytes => {
                    c.gen = gen;
                    c.dispatch = di;
                    c.base_instance = bi;
                }
                _ => {
                    *slot = Some(CBank {
                        gen,
                        dispatch: di,
                        base_instance: bi,
                        bytes: Arc::new(bytes),
                        staged: None,
                        src: None,
                        id: new_bgen(),
                    })
                }
            }
        };
        if need[0].0 || need[0].1 {
            renew(b0, self.bgen[st][0], di, bi, draw0, &|| {
                c0_bytes(self, st, dispatch, base_instance)
            });
        }
        // c2: the handles themselves compared first (a few hundred words; building the bank wrote 2.5 KB)
        let gen2 = self.bgen[st][1];
        if need[1].0 || need[1].1 {
            if let Some(c) = b2.as_mut() {
                if c.gen != gen2
                    && c.src.as_ref().is_some_and(|s| {
                        s.0 == self.tex[st] && s.1 == self.samp[st] && s.2 == self.img[st]
                    })
                {
                    c.gen = gen2;
                }
            }
            if !b2.as_ref().is_some_and(|c| c.gen == gen2) {
                renew(b2, gen2, [0; 3], 0, true, &|| c2_bytes(self, st));
                if let Some(c) = b2.as_mut() {
                    c.src = Some(Box::new((self.tex[st], self.samp[st], self.img[st])));
                }
            }
        }
        // an indirect dispatch's c0: a copy of its own, which the GPU copy of the record writes into
        let private = private_c0(st, need[0].1).then(|| {
            let s = sub.stage_bytes_fresh(g, &b0.as_ref().unwrap().bytes);
            INDIRECT_C0.with(|c| c.set((true, Some(s))));
            s
        });
        // staged once per submission (equal bytes staged earlier in it are shared: equal sets are bound again)
        let mut staged = |c: &mut CBank| match c.staged {
            Some((serial, s)) if serial == sub.serial => s,
            _ => {
                let s = sub.stage_bytes(g, &c.bytes);
                c.staged = Some((sub.serial, s));
                s
            }
        };
        let none = (vk::Buffer::null(), 0);
        let (s0, s2) = (
            if let Some(s) = private {
                s
            } else if need[0].1 {
                staged(b0.as_mut().unwrap())
            } else {
                none
            },
            if need[1].1 { staged(b2.as_mut().unwrap()) } else { none },
        );
        let bytes = |c: &Option<CBank>, n: (bool, bool)| match c {
            Some(c) if n.0 || n.1 => c.bytes.clone(),
            _ => empty_bank(),
        };
        if let Some(c) = b2.as_ref().filter(|_| need[1].0 || need[1].1) {
            self.c2id.set(c.id);
        }
        (bytes(b0, need[0]), bytes(b2, need[1]), s0, s2)
    }

    pub fn new(origin_ll: bool) -> QState {
        let mut blend = [blend_st(0); 8];
        for (i, b) in blend.iter_mut().enumerate() {
            b.set(blend_field::TARGET, i as u32);
            b.set(blend_field::SRC_RGB, blend_func::ONE);
            b.set(blend_field::DST_RGB, blend_func::ZERO);
            b.set(blend_field::SRC_A, blend_func::ONE);
            b.set(blend_field::DST_A, blend_func::ZERO);
            b.set(blend_field::EQ_RGB, blend_eq::ADD);
            b.set(blend_field::EQ_A, blend_eq::ADD);
        }
        let mut ds = ds_st(0);
        ds.set(ds_field::DW, 1);
        ds.set(ds_field::DF, cmp::LESS);
        ds.set(ds_field::SF_F, cmp::ALWAYS);
        ds.set(ds_field::SF_B, cmp::ALWAYS);
        for f in [
            ds_field::FAIL_F,
            ds_field::ZFAIL_F,
            ds_field::ZPASS_F,
            ds_field::FAIL_B,
            ds_field::ZFAIL_B,
            ds_field::ZPASS_B,
        ] {
            ds.set(f, stencil_op::KEEP);
        }
        QState {
            origin_ll,
            prog: Default::default(),
            blend,
            color: color_st::new(0, logic_op::COPY, cmp::ALWAYS),
            chmask: 0xffff_ffff,
            ms: ms_st {
                enable: 1,
                a2c_dither: 1,
                ..Default::default()
            },
            poly: poly_st::new(face::NONE, front_face::CCW, polygon_mode::FILL, 0),
            cons_raster: false,
            ds,
            vattr: [0; 32],
            nvattr: 0,
            vstream: [vs_st::default(); 16],
            vbuf: [(0, 0); 16],
            vgen: 0,
            ubo: [[(0, 0); 16]; 7],
            ssbo: [[(0, 0); 16]; 7],
            tex: [[0; 256]; 7],
            samp: [[0; 128]; 7],
            img: [[0; 32]; 7],
            tex_pool: 0,
            samp_pool: 0,
            rt_n: 0,
            rt: [Rt {
                tex: None,
                view: None,
            }; 8],
            rt_depth: Rt {
                tex: None,
                view: None,
            },
            vp: [[0.0; 4]; 16],
            vp_origin: 0,
            depth_range: [0.0, 1.0],
            scissor: None,
            stencil: [[0xff, 0xff, 0]; 2],
            poly_off: [0.0; 3],
            blend_color: [0.0; 4],
            prim_restart: (false, u32::MAX),
            line_width: 1.0,
            depth_clamp: false,
            rast_discard: false,
            patch: 3,
            in_pass: false,
            pass_extent: vk::Extent2D::default(),
            chain_views: [vk::ImageView::null(); 9],
            pass_scale: 1.0,
            pass_formats: ([0; 8], 0, 0, 1),
            copyback: Vec::new(),
            bgen: core::array::from_fn(|_| [new_bgen(), new_bgen()]),
            cbank: Default::default(),
            tpart: Default::default(),
            sets: Default::default(),
            shadow: Default::default(),
            seed: None,
            c2id: Default::default(),
            vin_last: std::cell::RefCell::new((0, 0, [(vk::Buffer::null(), u64::MAX); 32])),
            vin_from: std::cell::Cell::new((u64::MAX, 0, 0)),
            dyns: Default::default(),
            pgen: new_bgen(),
            ugen: new_bgen(),
            scache: Default::default(),
            ndve: Default::default(),
            ub_upd: Default::default(),
            inpass: Vec::new(),
            inl: 0,
            vis_on: false,
            occl_q: None,
            last_color: vk::Extent2D::default(),
            pend: Vec::new(),
            pend_rt: None,
            missing: Vec::new(),
            push: Box::new([[0; 0x800]; 2]),
            render_on: true,
            alpha_ref: 0.0,
            dual: false,
            depth_bounds: (false, 0.0, 1.0),
            sample_mask: u32::MAX,
            point_size: 1.0,
            tess_levels: [1.0; 6],
            provoking_last: true,
            vp_swizzle: [0x0302_0100; 16],
            tf: [(0, 0); 4],
            tf_on: false,
            tf_active: 0,
            tf_cont: false,
            mesh_rec: None,
            mesh_stride: 0,
            raw_probe: std::cell::RefCell::new(None),
            raw_probe_source: std::cell::Cell::new(None),
            seg: false,
            seg_rc: Default::default(),
            seg_mem: Default::default(),
        }
    }

    /// The queue's state as a new segment of a stream starts from it: the state records' fields copied, no pass open,
    /// every per-submission cache empty (a segment records into a command buffer of its own).
    fn fork_state(&self) -> QState {
        let mut q = QState::new(self.origin_ll);
        q.prog = self.prog.clone();
        q.blend = self.blend;
        q.color = self.color;
        q.chmask = self.chmask;
        q.ms = self.ms;
        q.poly = self.poly;
        q.ds = self.ds;
        q.vattr = self.vattr;
        q.nvattr = self.nvattr;
        q.vstream = self.vstream;
        q.vbuf = self.vbuf;
        q.vgen = self.vgen;
        q.ubo = self.ubo;
        q.ssbo = self.ssbo;
        q.tex = self.tex;
        q.samp = self.samp;
        q.img = self.img;
        q.tex_pool = self.tex_pool;
        q.samp_pool = self.samp_pool;
        q.rt_n = self.rt_n;
        q.rt = self.rt;
        q.rt_depth = self.rt_depth;
        q.vp = self.vp;
        q.vp_origin = self.vp_origin;
        q.depth_range = self.depth_range;
        q.scissor = self.scissor;
        q.stencil = self.stencil;
        q.poly_off = self.poly_off;
        q.blend_color = self.blend_color;
        q.prim_restart = self.prim_restart;
        q.line_width = self.line_width;
        q.depth_clamp = self.depth_clamp;
        q.rast_discard = self.rast_discard;
        q.cons_raster = self.cons_raster;
        q.patch = self.patch;
        q.vis_on = self.vis_on;
        q.last_color = self.last_color;
        q.push = self.push.clone();
        q.render_on = self.render_on;
        q.alpha_ref = self.alpha_ref;
        q.dual = self.dual;
        q.depth_bounds = self.depth_bounds;
        q.sample_mask = self.sample_mask;
        q.point_size = self.point_size;
        q.tess_levels = self.tess_levels;
        q.provoking_last = self.provoking_last;
        q.vp_swizzle = self.vp_swizzle;
        q.tf = self.tf;
        q.tf_on = self.tf_on;
        q.tf_cont = self.tf_cont;
        q.mesh_stride = self.mesh_stride;
        q.missing = self.missing.clone();
        q.bgen = self.bgen;
        q.pgen = self.pgen;
        q.ugen = self.ugen;
        // the stream's inline uniform updates before the segment (its handle reads see them, as the GPU will)
        q.ub_upd = self.ub_upd.clone();
        // the seeds (`set_seed_on`), shared: gathered at parallel runs' joins from the segments' copies, which are
        // moved there, never copied (a copy of this state's own copies at every fork cost the replay thread more than
        // the seeds saved)
        if set_seed_on() {
            q.seed = self.seed.clone();
        }
        q
    }

    /// The state fields that differ between two states (`NXGFX_TRANSLATE_CHECK=1`: a segment's pre-pass entry state
    /// against the state the segment before it left). Generations are left out (each side makes its own).
    fn state_diff(&self, o: &QState) -> Vec<&'static str> {
        fn pod<T>(a: &T, b: &T) -> bool {
            let n = core::mem::size_of::<T>();
            // SAFETY: plain-data state words read as bytes, both of the same type
            unsafe {
                core::slice::from_raw_parts(a as *const T as *const u8, n)
                    == core::slice::from_raw_parts(b as *const T as *const u8, n)
            }
        }
        let prog = |q: &QState| q.prog.clone().map(|m| m.map(|m| m.key));
        let rt = |q: &QState| q.rt.map(|r| r.tex.map(|t| t.serial));
        let mut d = Vec::new();
        let mut chk = |same: bool, name: &'static str| {
            if !same {
                d.push(name)
            }
        };
        chk(prog(self) == prog(o), "programs");
        chk(pod(&self.blend, &o.blend), "blend");
        chk(pod(&self.color, &o.color), "colour");
        chk(self.chmask == o.chmask, "channel mask");
        chk(pod(&self.ds, &o.ds), "depth/stencil");
        chk(pod(&self.poly, &o.poly), "polygon");
        chk(self.vattr == o.vattr && self.nvattr == o.nvattr, "vertex attributes");
        chk(self.vbuf == o.vbuf && self.vgen == o.vgen, "vertex buffers");
        chk(self.ubo == o.ubo, "uniform buffers");
        chk(self.ssbo == o.ssbo, "storage buffers");
        chk(self.tex == o.tex && self.samp == o.samp && self.img == o.img, "handles");
        chk(self.tex_pool == o.tex_pool && self.samp_pool == o.samp_pool, "pools");
        chk(self.rt_n == o.rt_n && rt(self) == rt(o), "targets");
        chk(pod(&self.vp, &o.vp) && self.scissor == o.scissor, "viewports");
        chk(self.stencil == o.stencil, "stencil");
        chk(self.render_on == o.render_on && self.vis_on == o.vis_on, "conditions");
        chk(self.push[..] == o.push[..], "push constants");
        chk(self.missing.len() == o.missing.len(), "missing shaders");
        // the rest of what `fork_state` carries (audit L5)
        chk(pod(&self.ms, &o.ms), "multisample");
        chk(pod(&self.vstream, &o.vstream), "vertex streams");
        chk(self.origin_ll == o.origin_ll, "origin");
        // (by texture and view, not bytes: an Option has padding)
        let views = |q: &QState| {
            (q.rt.map(|r| r.view), q.rt_depth.tex.map(|t| t.serial), q.rt_depth.view)
        };
        chk(views(self) == views(o), "depth target / target views");
        chk(
            self.vp_origin == o.vp_origin && pod(&self.depth_range, &o.depth_range),
            "viewport origin / depth range",
        );
        chk(pod(&self.poly_off, &o.poly_off), "polygon offset");
        chk(pod(&self.blend_color, &o.blend_color), "blend colour");
        chk(self.prim_restart == o.prim_restart, "primitive restart");
        chk(pod(&self.line_width, &o.line_width), "line width");
        chk(
            self.depth_clamp == o.depth_clamp
                && self.rast_discard == o.rast_discard
                && self.cons_raster == o.cons_raster
                && self.patch == o.patch,
            "clamp / discard / conservative / patch",
        );
        chk(pod(&self.alpha_ref, &o.alpha_ref), "alpha reference");
        chk(self.depth_bounds == o.depth_bounds, "depth bounds");
        chk(self.sample_mask == o.sample_mask, "sample mask");
        chk(pod(&self.point_size, &o.point_size), "point size");
        chk(pod(&self.tess_levels, &o.tess_levels), "tessellation levels");
        chk(self.provoking_last == o.provoking_last, "provoking vertex");
        chk(self.vp_swizzle == o.vp_swizzle, "viewport swizzle");
        chk(
            self.tf == o.tf && self.tf_on == o.tf_on && self.tf_cont == o.tf_cont,
            "transform feedback",
        );
        chk(self.mesh_stride == o.mesh_stride, "mesh stride");
        chk(self.dual == o.dual, "dual source");
        chk(
            self.ub_upd.list == o.ub_upd.list && self.ub_upd.bytes == o.ub_upd.bytes,
            "inline uniform updates",
        );
        // (not `last_color`: set when a pass begins, which the pre-pass does not do, and read only with shadows=0,
        // which keeps a stream in one piece)
        d
    }
}

fn barrier(g: &Gpu, sub: &Sub) {
    super::queue::full_barrier(g, sub.main);
}

/// Append counters that are indirect draw arguments (Donkey Kong Bananza's terrain). Every chunk has a 64-byte record
/// the CPU never touches, one NVNdrawElementsIndirectData, all zero. The depth pre-pass draws the chunk with a
/// passthrough geometry shader that has the record as a written storage buffer: per visible triangle it adds 3 to
/// word 0 and stores the indices behind the old count into a second buffer. The shading pass draws that list with
/// DrawElementsIndirect(arguments = the record). DKB also resets these records through a raw-pointer vertex shader;
/// this legacy fallback was added before those stores worked. An indirect draw whose arguments a draw's shader wrote as a storage
/// buffer in the same frame gets one instance when its record says none, and its count goes back to 0 when the next
/// frame begins. Records written by dispatches or by the CPU are not touched. `NXGFX_APPEND_RESET=0` turns it off.
mod append {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct St {
        /// address -> the frame a draw last bound it as a written storage buffer
        bound: HashMap<u64, u64>,
        /// records in use by indirect draws
        on: Vec<u64>,
        started: u64,
    }
    static ST: Mutex<Option<St>> = Mutex::new(None);

    fn enabled() -> bool {
        static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *V.get_or_init(|| std::env::var("NXGFX_APPEND_RESET").as_deref() != Ok("0"))
    }
    fn frame() -> u64 {
        super::super::present::frames() + 2
    }

    pub fn bound(a: u64) {
        if !enabled() {
            return;
        }
        let mut g = ST.lock().unwrap();
        let s = g.get_or_insert_with(|| St {
            bound: HashMap::new(),
            on: Vec::new(),
            started: 0,
        });
        if s.bound.len() > 65536 {
            let f = frame();
            s.bound.retain(|_, v| *v + 600 >= f);
        }
        s.bound.insert(a, frame());
    }

    fn fill(g: &Gpu, sub: &mut Sub, a: u64, v: u32) {
        if let Some((b, o, _)) = super::super::mem::resolve(g, sub, a, 4) {
            unsafe {
                super::super::queue::full_barrier(g, sub.main);
                g.dev().cmd_fill_buffer(sub.main, b, o, 4, v);
                super::super::queue::full_barrier(g, sub.main);
            }
            super::super::mem::note_gpu_write(g, sub, a, 4);
        }
    }

    /// An indirect draw with its arguments at `ind` (inside the pass: fills end and reopen it).
    pub fn draw(g: &Gpu, sub: &mut Sub, qs: &mut QState, ind: u64, indexed: bool) {
        if !enabled() {
            return;
        }
        let f = frame();
        let (resets, fresh) = {
            let mut gl = ST.lock().unwrap();
            let Some(s) = gl.as_mut() else { return };
            let mut resets = Vec::new();
            if s.started != f {
                s.started = f;
                let bound = &s.bound;
                s.on.retain(|a| bound.get(a).is_some_and(|&b| b + 600 >= f));
                resets = s.on.clone();
            }
            let recent = ind != 0 && s.bound.get(&ind).is_some_and(|&b| b + 1 >= f);
            let fresh = recent && !s.on.contains(&ind) && s.on.len() < 8192;
            if fresh {
                s.on.push(ind);
            }
            (resets, fresh)
        };
        if resets.is_empty() && !fresh {
            return;
        }
        // fills cannot run inside a pass: the draw opens its pass again
        end_pass(g, sub, qs);
        for a in resets {
            fill(g, sub, a, 0);
            super::super::perf::inc(super::super::perf::C::AppendReset);
        }
        if fresh {
            // SAFETY: the record in guest memory (the CPU's view of the instance count)
            let inst = unsafe { core::ptr::read_unaligned((ind + 4) as *const u32) };
            if inst == 0 {
                fill(g, sub, ind + 4, 1);
            }
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::vklog!("append counters: a draw's shader appends to the arguments of a later indirect {}draw ({ind:#x}); such counts start each frame at 0, and a record with 0 instances draws once (NXGFX_APPEND_RESET=0 turns it off)", if indexed { "indexed " } else { "" });
            }
        }
    }
}

/// Resolve canonical raw backing separately from the final successful view-creation interpretation.
/// Missing/evicted metadata and unsupported subresources remain unknown, including stand-in views.
fn chain_resource(g: &Gpu, serial: u64, view: vk::ImageView) -> Option<render_chain::Resource> {
    let imgs = g.images.lock().unwrap();
    let im = imgs.by_serial.get(&imgs.live(serial))?;
    let mut owner = im;
    for _ in 0..16 {
        let Some(next) = owner.alias_of else { break };
        owner = imgs.by_serial.get(&imgs.live(next))?;
    }
    if owner.alias_of.is_some() {
        return None;
    }
    Some(render_chain::resolve_images(
        owner,
        im,
        vk::Handle::as_raw(view),
        super::image::resolved_view(im, view),
    ))
}

fn chain_pass_end(g: &Gpu, sub: &mut Sub, qs: &QState, at: render_chain::Point) {
    use render_chain::{Observation, Sample};
    for slot in 0..9 {
        if slot != 8 && slot >= qs.rt_n {
            continue;
        }
        let rt = if slot == 8 { qs.rt_depth } else { qs.rt[slot] };
        let Some(t) = rt.tex else { continue };
        let Some(resource) = chain_resource(g, t.serial, qs.chain_views[slot]) else {
            continue;
        };
        let Some((mut sample, n)) = render_chain::reserve(at, resource) else {
            continue;
        };
        if sample == Sample::Recorded {
            match g.buffer(
                n,
                vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::GpuToCpu,
                "render chain",
            ) {
                Ok(buf) => {
                    let copy = vk::BufferImageCopy::default()
                        .image_subresource(
                            vk::ImageSubresourceLayers::default()
                                .aspect_mask(vk::ImageAspectFlags::from_raw(resource.aspect))
                                .layer_count(1),
                        )
                        .image_extent(vk::Extent3D {
                            width: resource.width,
                            height: resource.height,
                            depth: 1,
                        });
                    super::queue::full_barrier(g, sub.main);
                    // SAFETY: verified actual attachment, single sample/level/layer, tightly packed
                    // allocation reserved within the diagnostic byte cap. Pass has already ended.
                    unsafe {
                        g.dev().cmd_copy_image_to_buffer(
                            sub.main,
                            <vk::Image as vk::Handle>::from_raw(resource.image),
                            vk::ImageLayout::GENERAL,
                            buf.buf,
                            &[copy],
                        );
                    }
                    super::queue::full_barrier(g, sub.main);
                    let ptr = buf.ptr as usize;
                    sub.transient.push(buf);
                    let path = passdump::dir().join(resource.raw_filename(at, slot));
                    sub.post.push(Post::Callback(Box::new(move |_g| {
                        // SAFETY: this exact submission completed; transient storage is freed after callbacks.
                        let bytes =
                            unsafe { core::slice::from_raw_parts(ptr as *const u8, n as usize) };
                        let result = path
                            .parent()
                            .map_or(Ok(()), std::fs::create_dir_all)
                            .and_then(|_| std::fs::write(&path, bytes));
                        match result {
                            Ok(()) => crate::vklog!(
                                "render chain completed {at:?} slot {slot}: {} bytes at {}",
                                n,
                                path.display()
                            ),
                            Err(e) => crate::log::red(&format!(
                                "render chain output failed {at:?} slot {slot}: {e}"
                            )),
                        }
                    })));
                }
                Err(e) => {
                    sample = Sample::AllocationFailed;
                    crate::log::red(&format!(
                        "render chain allocation failed {at:?} slot {slot}: {e}"
                    ));
                }
            }
        }
        render_chain::producer(Observation {
            at,
            slot,
            resource,
            sample,
        });
    }
}

/// Pass dumps (diagnostics): `NXGFX_DUMP_AT_S=<s>[,<s>...]` (or the control command `passdump`): at each moment the
/// colour targets of one frame's passes as they leave them, `<dir>/pass-<frame>-<n>-<target>-<w>x<h>-<format>.png`
/// (`NXGFX_DUMP_DIR`, default `captures`), with one log line per pass (its draws, targets, formats).
pub mod passdump {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    static FRAME: AtomicU64 = AtomicU64::new(0); // the frame being dumped (0: none)
    static PASS: AtomicU64 = AtomicU64::new(0);
    static REQ: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    static INIT: std::sync::Once = std::sync::Once::new();

    pub fn request_now() {
        REQ.lock().unwrap().push(0.0);
    }

    /// The frame being replayed is being dumped (its draws' resources are logged too).
    pub fn active() -> bool {
        let f = FRAME.load(Ordering::Relaxed);
        f != 0 && super::super::present::frames() + 1 == f
    }
    pub fn pass_no() -> u64 {
        PASS.load(Ordering::Relaxed)
    }

    /// Every present: starts a dump frame when one is due.
    pub fn frame(n: u64, secs: f64) {
        INIT.call_once(|| {
            if let Ok(v) = std::env::var("NXGFX_DUMP_AT_S") {
                REQ.lock()
                    .unwrap()
                    .extend(v.split(',').filter_map(|x| x.trim().parse::<f64>().ok()));
            }
            // the verbose frame log's moments are dump frames too
            REQ.lock().unwrap().extend(super::super::framelog::times());
        });
        if FRAME.load(Ordering::Relaxed) != 0 && FRAME.load(Ordering::Relaxed) + 1 <= n {
            super::super::framelog::close(FRAME.load(Ordering::Relaxed));
            FRAME.store(0, Ordering::Relaxed);
        }
        if super::super::framelog::enabled() {
            super::super::framelog::report(stamps_left);
        }
        let mut r = REQ.lock().unwrap();
        if let Some(i) = r.iter().position(|&t| t <= secs) {
            r.remove(i);
            FRAME.store(n + 1, Ordering::Relaxed);
            PASS.store(0, Ordering::Relaxed);
            crate::vklog!("pass dump: frame {}", n + 1);
        }
    }

    pub(super) fn dir() -> std::path::PathBuf {
        std::env::var("NXGFX_DUMP_DIR")
            .map(Into::into)
            .unwrap_or_else(|_| "captures".into())
    }

    /// `NXGFX_DUMP_TEX=<w>x<h>`: a sampled texture of that size, once per dump frame, is read back at the end of the
    /// pass that sampled it: `tex-<frame>-ser<serial>-gpu.bin` (the image's level 0 as the GPU has it, tightly packed)
    /// and `tex-<frame>-ser<serial>-mem.bin` (its storage in guest memory, as laid out by the game), with a log line.
    static TEXQ: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    static TEXDONE: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
    pub fn want_tex(serial: u64, w: u32, h: u32) {
        let Ok(sz) = std::env::var("NXGFX_DUMP_TEX") else {
            return;
        };
        if sz != format!("{w}x{h}") {
            return;
        }
        let f = FRAME.load(Ordering::Relaxed);
        let mut d = TEXDONE.lock().unwrap();
        if d.contains(&(f, serial)) {
            return;
        }
        d.push((f, serial));
        TEXQ.lock().unwrap().push(serial);
    }
    fn dump_textures(g: &Gpu, sub: &mut Sub, f: u64) {
        let q: Vec<u64> = std::mem::take(&mut *TEXQ.lock().unwrap());
        for serial in q {
            let (img, tex, fmt, ext) = {
                let imgs = g.images.lock().unwrap();
                let Some(im) = imgs.by_serial.get(&serial) else {
                    continue;
                };
                (im.image, im.tex, im.format, im.extent)
            };
            let (mut bpb, mut bw, mut bh) = crate::tex::layout::fmt_bpb(tex.d.format);
            // compressed images as their blocks; an ASTC texture's image is decoded: as its RGBA8 texels when decoded
            // to RGBA8 (the -gpu.bin is then texels, the -mem.bin the ASTC blocks), left out when re-encoded as BC7
            let decoded =
                crate::tex::format::tex_format(tex.d.format).is_some_and(|tf| tf.astc.is_some());
            if decoded
                && matches!(fmt, vk::Format::R8G8B8A8_UNORM | vk::Format::R8G8B8A8_SRGB)
            {
                (bpb, bw, bh) = (4, 1, 1);
            }
            if bpb == 0 || decoded && (bw != 1 || bh != 1) {
                continue;
            }
            // a 3D texture: every depth slice, one after another
            let n = ext.width.div_ceil(bw) as u64
                * ext.height.div_ceil(bh) as u64
                * bpb as u64
                * ext.depth.max(1) as u64;
            let Ok(buf) = g.buffer(
                n,
                vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::GpuToCpu,
                "texture dump",
            ) else {
                continue;
            };
            let r = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: 0,
                    base_array_layer: 0,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D::default(),
                image_extent: vk::Extent3D {
                    width: ext.width,
                    height: ext.height,
                    depth: ext.depth.max(1),
                },
            };
            super::super::queue::full_barrier(g, sub.main);
            unsafe {
                g.dev().cmd_copy_image_to_buffer(
                    sub.main,
                    img,
                    vk::ImageLayout::GENERAL,
                    buf.buf,
                    &[r],
                )
            };
            super::super::queue::full_barrier(g, sub.main);
            let ptr = buf.ptr as usize;
            sub.transient.push(buf);
            // the storage now, as the CPU sees it
            let mem: Vec<u8> = if !tex.mem.is_null()
                && super::super::mem::room(tex.mem as u64) >= tex.l.size
            {
                unsafe { core::slice::from_raw_parts(tex.mem as *const u8, tex.l.size as usize) }
                    .to_vec()
            } else {
                Vec::new()
            };
            let d = dir();
            crate::vklog!(
                "texture dump {f}: ser{serial} {}x{} format {:#x} ({fmt:?}) at {:#x} ({} bytes of storage, layout {:?})",
                tex.d.width,
                tex.d.height,
                tex.d.format,
                tex.mem as u64,
                tex.l.size,
                tex.l
            );
            sub.post.push(Post::Callback(Box::new(move |_g: &Gpu| {
                let src = unsafe { core::slice::from_raw_parts(ptr as *const u8, n as usize) };
                let _ = std::fs::create_dir_all(&d);
                let _ = std::fs::write(d.join(format!("tex-{f:06}-ser{serial}-gpu.bin")), src);
                let _ = std::fs::write(d.join(format!("tex-{f:06}-ser{serial}-mem.bin")), &mem);
            })));
        }
    }

    pub fn pass_end(g: &Gpu, sub: &mut Sub, qs: &QState) {
        let f = FRAME.load(Ordering::Relaxed);
        if f == 0 || super::super::present::frames() + 1 != f {
            return;
        }
        dump_textures(g, sub, f);
        let p = PASS.fetch_add(1, Ordering::Relaxed);
        if render_chain::enabled() {
            chain_pass_end(
                g,
                sub,
                qs,
                render_chain::Point {
                    frame: f,
                    submission: sub.serial,
                    pass: p,
                },
            );
        }
        let mut desc = vec![];
        for i in 0..qs.rt_n {
            let Some(t) = qs.rt[i].tex else { continue };
            let Some(tf) = crate::tex::format::tex_format(t.d.format) else {
                continue;
            };
            let vw = qs.rt[i]
                .view
                .map(|v| {
                    format!(
                        " v{:#x} L{}+{} lv{}",
                        v.bits, v.min_layer, v.nlayers, v.base_level
                    )
                })
                .unwrap_or_default();
            desc.push(format!(
                "{i}:{:?} {}x{}x{} ser{} @{:p}{vw}",
                tf.vk, t.d.width, t.d.height, t.d.depth, t.serial, t.mem
            ));
            let (bpb, bw, bh) = crate::tex::layout::fmt_bpb(t.d.format);
            if bw != 1
                || bh != 1
                || bpb == 0
                || !matches!(tf.kind, Kind::Float | Kind::Uint | Kind::Sint)
            {
                continue;
            }
            // NXGFX_DUMP_PNG=0: the log lines only (dumps every few seconds over a long run)
            // NXGFX_DUMP_PNG=<w>x<h>: pictures of targets of that size only
            match std::env::var("NXGFX_DUMP_PNG").as_deref() {
                Ok("0") => continue,
                // the frame log's frames: no pictures unless asked for (a read-back would be in its GPU times)
                Err(_) if super::super::framelog::enabled() => continue,
                Ok(sz) if sz.contains('x') && sz != format!("{}x{}", t.d.width, t.d.height) => {
                    continue
                }
                _ => {}
            }
            // Bound readback memory while tracing a small part of a large frame.
            if let Ok(passes) = std::env::var("NXGFX_DUMP_PASSES") {
                if !passes.split(',').any(|s| s.trim().parse::<u64>() == Ok(p)) {
                    continue;
                }
            }
            let v = qs.rt[i].view;
            let level = v
                .filter(|v| v.bits & VW_LEVELS != 0)
                .map(|v| v.base_level as u32)
                .unwrap_or(0);
            let layer = v
                .filter(|v| v.bits & VW_LAYERS != 0)
                .map(|v| v.min_layer as u32)
                .unwrap_or(0);
            let (w, mut h) = ((t.d.width >> level).max(1), (t.d.height >> level).max(1));
            let img = {
                g.images
                    .lock()
                    .unwrap()
                    .by_serial
                    .get(&t.serial)
                    .map(|im| (im.image, im.ty, im.extent.depth))
            };
            let Some((img, ty, depth)) = img else { continue };
            // a 3D target: its depth slices from the view's first one on, stacked top to bottom in one picture (a
            // layered pass writes one slice per primitive)
            let (layer, z, slices) = if ty == vk::ImageType::TYPE_3D {
                let d = (depth >> level).max(1);
                (0, layer.min(d - 1), d - layer.min(d - 1))
            } else {
                (layer, 0, 1)
            };
            let row_h = h;
            h *= slices;
            let n = w as u64 * h as u64 * bpb as u64;
            let Ok(buf) = g.buffer(
                n,
                vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::GpuToCpu,
                "pass dump",
            ) else {
                continue;
            };
            let r = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: level,
                    base_array_layer: layer,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D {
                    x: 0,
                    y: 0,
                    z: z as i32,
                },
                image_extent: vk::Extent3D {
                    width: w,
                    height: row_h,
                    depth: slices,
                },
            };
            unsafe {
                g.dev().cmd_copy_image_to_buffer(
                    sub.main,
                    img,
                    vk::ImageLayout::GENERAL,
                    buf.buf,
                    &[r],
                )
            };
            super::super::queue::full_barrier(g, sub.main);
            let ptr = buf.ptr as usize;
            let path = dir().join(format!("pass-{f:06}-{p:03}-t{i}-{w}x{h}-{:?}.png", tf.vk));
            let fmt = tf.vk;
            sub.transient.push(buf);
            sub.post.push(Post::Callback(Box::new(move |_g: &Gpu| {
                let np = (w * h) as usize;
                // SAFETY: the read-back buffer, kept until after this callback
                let src = unsafe { core::slice::from_raw_parts(ptr as *const u8, n as usize) };
                if std::env::var("NXGFX_DUMP_RAW").as_deref() == Ok("1") {
                    let _ = std::fs::create_dir_all(dir());
                    let _ = std::fs::write(path.with_extension("bin"), src);
                }
                let mut out = vec![0u8; np * 4];
                if super::super::shot::to_rgba8(fmt, src, np, &mut out) {
                    let _ = std::fs::create_dir_all(dir());
                    let _ = super::super::shot::png_write(&path, &out, w, h);
                }
            })));
        }
        let ds = qs
            .rt_depth
            .tex
            .map(|t| {
                format!(
                    " depth {}x{} fmt {:#x} ser{} @{:p}",
                    t.d.width, t.d.height, t.d.format, t.serial, t.mem
                )
            })
            .unwrap_or_default();
        crate::vklog!(
            "pass dump {f}/{p}: extent {}x{}, targets [{}]{ds}; ended by {}",
            qs.pass_extent.width,
            qs.pass_extent.height,
            desc.join(", "),
            pass_ends::current()
        );
        super::super::framelog::end(p, pass_ends::current());
        // the GPU's clock as the pass leaves it (one line per submission at its completion, `stamps`)
        if let Some(q) = sub.take_query() {
            unsafe {
                g.dev().cmd_write_timestamp2(
                    sub.main,
                    vk::PipelineStageFlags2::ALL_COMMANDS,
                    sub.query,
                    q,
                )
            };
            STAMPS.lock().unwrap().push((vk::Handle::as_raw(sub.query), q, f, p));
            STAMPED.store(true, Ordering::Relaxed);
        }
    }

    /// (query pool, query, frame, pass) of the dump frames' passes whose submissions have not completed
    static STAMPS: Mutex<Vec<(u64, u32, u64, u64)>> = Mutex::new(Vec::new());
    static STAMPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// timeline values of the submissions of a dump frame, with whether each carries the frame's present
    static SUBS: Mutex<Vec<(u64, bool, std::time::Instant)>> = Mutex::new(Vec::new());

    /// Whether a pass of `frame` still waits for its stamp (its submission has not completed).
    fn stamps_left(frame: u64) -> bool {
        STAMPS.lock().unwrap().iter().any(|s| s.2 == frame)
    }

    /// A submission handed to the driver: remembered while a frame is being dumped (its game work and its present).
    pub fn note_submit(value: u64, present: bool) {
        let f = FRAME.load(Ordering::Relaxed);
        let n = super::super::present::frames();
        if f != 0 && (n + 1 == f || n == f) {
            SUBS.lock().unwrap().push((value, present, std::time::Instant::now()));
            STAMPED.store(true, Ordering::Relaxed);
        }
    }

    /// A submission completed (`ts`: its timestamp queries in ns, 0 its start and 1 its end): for a dump frame's, its
    /// GPU time against the wall time since it was handed over, and the GPU's clock from pass to pass.
    pub fn stamps(pool: vk::QueryPool, value: u64, ts: &[u64]) {
        if !STAMPED.load(Ordering::Relaxed) {
            return;
        }
        let sub = {
            let mut l = SUBS.lock().unwrap();
            l.iter().position(|s| s.0 == value).map(|i| l.remove(i))
        };
        let mine: Vec<(u32, u64, u64)> = {
            let mut l = STAMPS.lock().unwrap();
            let raw = vk::Handle::as_raw(pool);
            let v = l.iter().filter(|s| s.0 == raw).map(|s| (s.1, s.2, s.3)).collect();
            l.retain(|s| s.0 != raw);
            v
        };
        let Some((_, present, at)) = sub else { return };
        let (t0, t1) = (ts.first().copied().unwrap_or(0), ts.get(1).copied().unwrap_or(0));
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 / 1e6;
        let mut prev = t0;
        let mut parts = vec![];
        for (q, f, p) in &mine {
            let t = ts.get(*q as usize).copied().unwrap_or(0);
            if t != 0 {
                parts.push(format!("{p}:{:.2}", ms(prev, t)));
                super::super::framelog::gpu(*f, *p, ms(prev, t));
                prev = t;
            }
        }
        let line = format!(
            "submission {value}{}: GPU {:.2} ms by its timestamps, {:.2} ms from the hand-over to the notice of its completion; {} passes, the GPU's clock from each pass's end to the next's (ms): [{}], then {:.2} to the end",
            if present { " (the present)" } else { "" },
            ms(t0, t1),
            at.elapsed().as_secs_f64() * 1e3,
            mine.len(),
            parts.join(" "),
            ms(prev, t1)
        );
        crate::vklog!("pass dump: {line}");
        if super::super::framelog::enabled() {
            super::super::framelog::submission(line);
            super::super::framelog::report(stamps_left);
        }
    }
}

/// `NXGFX_PASS_RING=1` (diagnosis, OOT-FLASH2): a 16 x 9 grid of texels of every pass's colour and depth targets, and of
/// every texture copy's destination, copied back in every frame (one 1x1 copy region a texel, no full-target read-back)
/// into a short ring, written out by a fault capture (`shot::fault`) for the frames around its present: the first pass
/// whose texels go wrong in the faulting frame names the pass (its targets and shaders), against the frames before.
pub mod pass_ring {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const GX: u32 = 16;
    const GY: u32 = 9;
    /// bytes a texel takes in the read-back buffer (a copy's buffer offset is a multiple of the texel's size and of 4)
    const SLOT: u64 = 16;
    const CAP: usize = 6000;

    struct Rec {
        frame: u64,
        sub: u64,
        lane: usize,
        /// the pass (or copy) ordinal in its submission on its thread
        pass: u32,
        /// `t<i>` a colour target, `d` the depth target, `copy<-ser<src>>` a texture copy's destination
        what: String,
        serial: u64,
        w: u32,
        h: u32,
        fmt: vk::Format,
        depth: bool,
        shaders: String,
        /// the grid's texels, row by row: RGBA8 (colour) or the depth aspect's raw 32-bit word
        px: Vec<u8>,
    }
    static R: Mutex<VecDeque<Rec>> = Mutex::new(VecDeque::new());

    thread_local! {
        /// (submission, passes ended in it on this thread)
        static PASS: std::cell::Cell<(u64, u32)> = const { std::cell::Cell::new((u64::MAX, 0)) };
    }

    pub fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("NXGFX_PASS_RING").as_deref() == Ok("1"))
    }

    fn next_pass(sub: &Sub) -> u32 {
        PASS.with(|c| {
            let (s, n) = c.get();
            let n = if s == sub.serial { n + 1 } else { 0 };
            c.set((sub.serial, n));
            n
        })
    }

    /// The level and layer a target view names.
    fn level_layer(v: Option<view_t>) -> (u32, u32) {
        let level = v.filter(|v| v.bits & VW_LEVELS != 0).map(|v| v.base_level as u32).unwrap_or(0);
        let layer = v.filter(|v| v.bits & VW_LAYERS != 0).map(|v| v.min_layer as u32).unwrap_or(0);
        (level, layer)
    }

    /// The grid of texture `t`'s image (level, layer) copied back after the work recorded so far, into the ring.
    #[allow(clippy::too_many_arguments)]
    fn sample(g: &Gpu, sub: &mut Sub, t: &tex_t, level: u32, layer: u32, pass: u32, what: String, shaders: String) {
        let Some(tf) = crate::tex::format::tex_format(t.d.format) else {
            return;
        };
        let depth = matches!(tf.kind, Kind::Depth | Kind::DepthStencil);
        let (bpb, bw, bh) = crate::tex::layout::fmt_bpb(t.d.format);
        if !depth && (bw != 1 || bh != 1 || !matches!(bpb, 1 | 2 | 4 | 8 | 16)) {
            return;
        }
        let img = g.images.lock().unwrap().by_serial.get(&t.serial).map(|im| (im.image, im.extent));
        let Some((img, ext)) = img else { return };
        // the image's own extent (a scaled target is larger than the texture says)
        let (w, h) = ((ext.width >> level).max(1), (ext.height >> level).max(1));
        let n = (GX * GY) as u64;
        let Ok(buf) = g.buffer(n * SLOT, vk::BufferUsageFlags::TRANSFER_DST, MemoryLocation::GpuToCpu, "pass ring")
        else {
            return;
        };
        let aspect = if depth { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::COLOR };
        let regions: Vec<vk::BufferImageCopy> = (0..n as u32)
            .map(|k| vk::BufferImageCopy {
                buffer_offset: k as u64 * SLOT,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: vk::ImageSubresourceLayers {
                    aspect_mask: aspect,
                    mip_level: level,
                    base_array_layer: layer,
                    layer_count: 1,
                },
                image_offset: vk::Offset3D {
                    x: ((k % GX) * 2 + 1) as i32 * w as i32 / (2 * GX) as i32,
                    y: ((k / GX) * 2 + 1) as i32 * h as i32 / (2 * GY) as i32,
                    z: 0,
                },
                image_extent: vk::Extent3D { width: 1, height: 1, depth: 1 },
            })
            .collect();
        super::super::queue::full_barrier(g, sub.main);
        unsafe { g.dev().cmd_copy_image_to_buffer(sub.main, img, vk::ImageLayout::GENERAL, buf.buf, &regions) };
        super::super::queue::full_barrier(g, sub.main);
        let ptr = buf.ptr as usize;
        sub.transient.push(buf);
        let (frame, serial, lane, fmt, tserial) = (sub.frame, sub.serial, sub.lane, tf.vk, t.serial);
        sub.post.push(Post::Callback(Box::new(move |_g: &Gpu| {
            let mut px = vec![0u8; n as usize * 4];
            for k in 0..n as usize {
                let len = if depth { 4 } else { bpb as usize };
                // SAFETY: the read-back buffer, kept until after this callback
                let src = unsafe { core::slice::from_raw_parts((ptr + k * SLOT as usize) as *const u8, len) };
                if depth {
                    px[k * 4..k * 4 + 4].copy_from_slice(src);
                } else {
                    let _ = super::super::shot::to_rgba8(fmt, src, 1, &mut px[k * 4..k * 4 + 4]);
                }
            }
            let mut r = R.lock().unwrap();
            if r.len() >= CAP {
                r.pop_front();
            }
            r.push_back(Rec { frame, sub: serial, lane, pass, what, serial: tserial, w, h, fmt, depth, shaders, px });
        })));
    }

    pub fn pass_end(g: &Gpu, sub: &mut Sub, qs: &QState) {
        if !on() {
            return;
        }
        let pass = next_pass(sub);
        let mut shaders = String::new();
        for (i, m) in qs.prog.iter().enumerate() {
            if let Some(m) = m {
                use std::fmt::Write;
                let _ = write!(shaders, "{i}:");
                for b in m.key {
                    let _ = write!(shaders, "{b:02x}");
                }
                shaders.push(' ');
            }
        }
        for i in 0..qs.rt_n {
            let Some(t) = qs.rt[i].tex else { continue };
            let (level, layer) = level_layer(qs.rt[i].view);
            sample(g, sub, &t, level, layer, pass, format!("t{i}"), shaders.clone());
        }
        if let Some(t) = qs.rt_depth.tex {
            let (level, layer) = level_layer(qs.rt_depth.view);
            sample(g, sub, &t, level, layer, pass, "d".into(), shaders);
        }
    }

    /// A texture copy into `d` (level, layer) from `s` was recorded: its destination's grid after it.
    pub fn copied(g: &Gpu, sub: &mut Sub, s: &tex_t, d: &tex_t, level: u32, layer: u32) {
        if !on() {
            return;
        }
        let pass = next_pass(sub);
        let what = format!("copy<-ser{} {}x{} L{level}/{layer}", s.serial, s.d.width, s.d.height);
        sample(g, sub, d, level, layer, pass, what, String::new());
    }

    /// The records of the frames `present - 3 ..= present + 1` into `path`, in submission and pass order: per pass
    /// target, its fully white texels (of 144) and mean luma (colour) or its distinct words (depth), and the texels.
    pub fn dump(present: u64, path: &std::path::Path) {
        if !on() {
            return;
        }
        let r = R.lock().unwrap();
        let mut v: Vec<&Rec> = r.iter().filter(|x| x.frame + 3 >= present && x.frame <= present + 1).collect();
        v.sort_by(|a, b| (a.frame, a.sub, a.pass, &a.what).cmp(&(b.frame, b.sub, b.pass, &b.what)));
        let mut s = String::new();
        for x in v {
            let summary = if x.depth {
                let mut w: Vec<&[u8]> = x.px.chunks_exact(4).collect();
                w.sort();
                w.dedup();
                format!("distinct {}", w.len())
            } else {
                let (mut white, mut luma) = (0u32, 0u64);
                for p in x.px.chunks_exact(4) {
                    white += (p[0] >= 250 && p[1] >= 250 && p[2] >= 250) as u32;
                    luma += (p[0] as u64 * 3 + p[1] as u64 * 6 + p[2] as u64) / 10;
                }
                format!("white {white} luma {}", luma / (x.px.len() as u64 / 4).max(1))
            };
            let hex: String = x
                .px
                .chunks_exact(4)
                .map(|p| format!("{:02x}{:02x}{:02x}{:02x} ", p[0], p[1], p[2], p[3]))
                .collect();
            s.push_str(&format!(
                "f{} s{} l{} p{} {} ser{} {}x{} {:?} {summary} [{}] {}\n",
                x.frame,
                x.sub,
                x.lane,
                x.pass,
                x.what,
                x.serial,
                x.w,
                x.h,
                x.fmt,
                x.shaders.trim_end(),
                hex
            ));
        }
        drop(r);
        let _ = std::fs::write(path, s);
    }
}

/// `NXGFX_RUN_RING=1` (diagnosis, OOT-FLASH2): the parallel runs' joins: per run, the frame, the submission, each
/// segment's draws and the segments translated again at the join (gave up, or overlapped an older segment's change);
/// a fault capture writes the frames around it to `fault-NN-runs.txt`.
pub mod run_ring {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    static R: Mutex<VecDeque<(u64, u64, String)>> = Mutex::new(VecDeque::new());

    fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("NXGFX_RUN_RING").as_deref() == Ok("1"))
    }

    pub fn note(frame: u64, sub: u64, sizes: &[u64], redone: &[usize], takeovers: &[(usize, u64, u64)]) {
        if !on() {
            return;
        }
        let t: Vec<String> = takeovers.iter().map(|(k, o, n)| format!("{k}:ser{o}->ser{n}")).collect();
        let s = format!("draws {sizes:?} redone {redone:?} takeovers [{}]", t.join(" "));
        let mut r = R.lock().unwrap();
        if r.len() >= 4096 {
            r.pop_front();
        }
        r.push_back((frame, sub, s));
    }

    pub fn dump(present: u64, path: &std::path::Path) {
        if !on() {
            return;
        }
        let r = R.lock().unwrap();
        let mut s = String::new();
        for (f, sub, t) in r.iter().filter(|x| x.0 + 6 >= present && x.0 <= present + 1) {
            s.push_str(&format!("f{f} s{sub} {t}\n"));
        }
        drop(r);
        let _ = std::fs::write(path, s);
    }
}

/// NVN2's DrawMeshTasks*: the bound task and mesh shaders through VK_EXT_mesh_shader. Direct: `x` (`y`, `z`)
/// workgroups. Indirect: the game's records ({count, first}, 3D {x, y, z}) are written by the GPU earlier in the same
/// submission, so the workgroup counts are copied on the GPU into Vulkan's {x, y, z} records (outside the pass) and
/// drawn from there; with a count buffer, MultiDraw…IndirectCount reads the draw count on the GPU too.
/// A checkpoint before a draw or dispatch (vk/lost.rs: what the GPU was doing if it stops responding).
fn checkpoint(g: &Gpu, sub: &Sub, qs: &QState, direct: bool, what: impl FnOnce() -> String) -> u64 {
    super::lost::checkpoint(g, sub.main, direct, || {
        // one string, no part strings (hundreds a frame on the translation lanes)
        use std::fmt::Write;
        let mut s = what();
        s.push_str(" with shaders [");
        let mut first = true;
        for (i, m) in qs.prog.iter().enumerate() {
            if let Some(m) = m {
                if !first {
                    s.push(' ');
                }
                first = false;
                let _ = write!(s, "{i}:");
                for b in m.key {
                    let _ = write!(s, "{b:02x}");
                }
            }
        }
        s.push(']');
        s
    })
}

#[path = "mesh_contract.rs"]
mod mesh_contract;

struct MeshDeviceContract {
    task_grid: mesh_contract::GridLimits,
    mesh_grid: mesh_contract::GridLimits,
    task: mesh_contract::Limits,
    mesh: mesh_contract::Limits,
}

fn mesh_limits(g: &Gpu) -> &'static MeshDeviceContract {
    static L: std::sync::OnceLock<MeshDeviceContract> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut mp = vk::PhysicalDeviceMeshShaderPropertiesEXT::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut mp);
        unsafe {
            g.d.instance
                .get_physical_device_properties2(g.d.pdev, &mut p2)
        };
        use mesh_contract::{GridLimits, Limits};
        MeshDeviceContract {
            task_grid: GridLimits { axes: mp.max_task_work_group_count, total: mp.max_task_work_group_total_count },
            mesh_grid: GridLimits { axes: mp.max_mesh_work_group_count, total: mp.max_mesh_work_group_total_count },
            task: Limits {
                local: GridLimits { axes: mp.max_task_work_group_size, total: mp.max_task_work_group_invocations },
                shared: mp.max_task_shared_memory_size, payload: mp.max_task_payload_size,
                combined: mp.max_task_payload_and_shared_memory_size, vertices: 0, primitives: 0,
                output: [0; 5],
            },
            mesh: Limits {
                local: GridLimits { axes: mp.max_mesh_work_group_size, total: mp.max_mesh_work_group_invocations },
                shared: mp.max_mesh_shared_memory_size, payload: mp.max_task_payload_size,
                combined: mp.max_mesh_payload_and_shared_memory_size,
                vertices: mp.max_mesh_output_vertices, primitives: mp.max_mesh_output_primitives,
                output: [mp.max_mesh_output_memory_size, mp.max_mesh_payload_and_output_memory_size,
                    mp.max_mesh_output_components, mp.mesh_output_per_vertex_granularity,
                    mp.mesh_output_per_primitive_granularity],
            },
        }
    })
}

fn mesh_stage_contract(m: &Module, limits: mesh_contract::Limits) -> Result<mesh_contract::Stage, &'static str> {
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<(u64, mesh_contract::Stage)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, stage)) = cache.iter().find(|(id, _)| *id == m.id) { return Ok(stage.clone()); }
        let stage = mesh_contract::reflect(&m.words)?;
        mesh_contract::validate(&stage, limits)?;
        if cache.len() == 128 { cache.remove(0); }
        cache.push((m.id, stage.clone()));
        Ok(stage)
    })
}

static CLAMP_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/spv/clamp_counts_comp.spv"));

/// The clamp kernel (`shaders/clamp_counts.comp`): (layout, pipeline), made once; None when it cannot be.
fn clamp_pipe(g: &Gpu) -> Option<(vk::PipelineLayout, vk::Pipeline)> {
    static P: std::sync::OnceLock<Option<(vk::PipelineLayout, vk::Pipeline)>> =
        std::sync::OnceLock::new();
    *P.get_or_init(|| unsafe {
        if !g.d.caps.bda {
            return None;
        }
        let pcr = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(32)];
        let layout = g
            .dev()
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&pcr),
                None,
            )
            .ok()?;
        let w: Vec<u32> = CLAMP_SPV
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let m = g
            .dev()
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&w), None)
            .ok()?;
        let st = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(m)
            .name(c"main");
        let flags = if g.d.caps.descbuf {
            vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT
        } else {
            vk::PipelineCreateFlags::empty()
        };
        let p = g
            .dev()
            .create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default()
                    .flags(flags)
                    .stage(st)
                    .layout(layout)],
                None,
            )
            .ok()?[0];
        g.dev().destroy_shader_module(m, None);
        Some((layout, p))
    })
}

/// Indirect records `n` x `stride` bytes at (b, o) copied into staging with their first three words held to `maxv`
/// (outside a pass: a copy and a dispatch). A count from garbage made the GPU fault or work for ever (GPU resets).
/// `NXGFX_CLAMP_INDIRECT=0`: the records as they are. Returns where to read them from.
fn clamp_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_CLAMP_INDIRECT").as_deref() != Ok("0"))
}

/// `n` records of `stride` bytes, the last `last` bytes long; `maxv`: the first three words' limits, and (when not 0) the
/// limit of word 0 x word 1.
fn clamped_indirect(
    g: &Gpu,
    sub: &mut Sub,
    b: vk::Buffer,
    o: u64,
    n: u32,
    stride: u32,
    last: u32,
    maxv: [u32; 4],
) -> (vk::Buffer, u64) {
    if !clamp_on() || n == 0 || stride % 4 != 0 || last < 12 {
        return (b, o);
    }
    let Some((layout, pipe)) = clamp_pipe(g) else {
        return (b, o);
    };
    let bytes = (n as u64 - 1) * stride as u64 + last as u64;
    let (sb, so) = sub.stage_bytes_fresh(g, &vec![0u8; bytes as usize]);
    let Some(addr) = sub.addr_of(sb).map(|a| a + so) else {
        return (b, o);
    };
    let dev = g.dev();
    unsafe {
        dev.cmd_copy_buffer(
            sub.main,
            b,
            sb,
            &[vk::BufferCopy {
                src_offset: o,
                dst_offset: so,
                size: bytes,
            }],
        );
        super::queue::full_barrier(g, sub.main);
        dev.cmd_bind_pipeline(sub.main, vk::PipelineBindPoint::COMPUTE, pipe);
        let pc: [u32; 8] = [
            addr as u32,
            (addr >> 32) as u32,
            n,
            stride / 4,
            maxv[0],
            maxv[1],
            maxv[2],
            maxv[3],
        ];
        dev.cmd_push_constants(
            sub.main,
            layout,
            vk::ShaderStageFlags::COMPUTE,
            0,
            core::slice::from_raw_parts(pc.as_ptr() as *const u8, 32),
        );
        dev.cmd_dispatch(sub.main, 1, 1, 1);
        super::queue::full_barrier(g, sub.main);
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| crate::vklog!("indirect counts are held to the device's limits before they are read (NXGFX_CLAMP_INDIRECT=0 off)"));
    (sb, so)
}

/// The device's compute workgroup count limits.
fn compute_limits(g: &Gpu) -> [u32; 4] {
    let l = g.d.props.limits.max_compute_work_group_count;
    [l[0], l[1], l[2], 0]
}

/// An indirect draw's limits: 16M vertices or indices, 256K instances, 256M of the two together (a garbage record
/// drew for seconds; NXGFX_DRAW_LIMIT = the product's limit in millions).
fn draw_limits() -> [u32; 4] {
    static P: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let prod = *P.get_or_init(|| {
        std::env::var("NXGFX_DRAW_LIMIT")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .map(|m| m.saturating_mul(1 << 20))
            .unwrap_or(1 << 28)
    });
    [1 << 24, 1 << 18, u32::MAX, prod]
}

/// [a, a + n) as the pools hold it: a sparse virtual pool's range at the physical memory it maps (None when it maps
/// none), any other address as it is (`mem::note_gpu_write` names GPU writes this way).
fn pool_address(a: u64, n: u64) -> Option<u64> {
    if crate::nvn::vpool::is_sparse(a) {
        crate::nvn::vpool::translate(a, n)
    } else {
        Some(a)
    }
}

/// A plain indirect draw's record, held to `draw_limits` before the draw reads it. The copy and the dispatch may not be
/// inside a render pass: the pass ends here (the draw's set-up begins it again), unless this recording already holds
/// the record (`clampwin`: then the pass stays open). At a record not held, the records after it are held with it
/// when the game is walking an array of them.
fn clamped_draw_record(
    g: &Gpu,
    sub: &mut Sub,
    qs: &mut QState,
    ind: u64,
    rec: u32,
) -> Option<(vk::Buffer, u64)> {
    // (the diagnostics that read each record at its draw keep the record-by-record path)
    let windows = clamp_on()
        && super::clampwin::on()
        && !super::indlog::on()
        && !qs.tf_on
        && qs.raw_probe.borrow().is_none();
    if qs.tf_on {
        // transform feedback writes buffers without a note of where
        sub.clamp.clear();
    }
    if windows {
        if let Some(held) = sub.clamp.find(sub.serial, ind, rec) {
            super::clampwin::HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Some(held);
        }
    }
    // (remembered on the thread with the lane caches: MKW's mesh draws resolved their record under the pools' lock)
    let (b, o, _) = if super::mem::lane_caches() {
        resolve_cached(g, sub, ind, rec as u64)?
    } else {
        super::mem::resolve(g, sub, ind, rec as u64)?
    };
    if !clamp_on() {
        return Some((b, o));
    }
    end_pass(g, sub, qs);
    if windows {
        super::clampwin::MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let room = room_cached(ind);
        let (stride, before, n) = sub.clamp.plan(sub.serial, ind, rec, room);
        // the window's bytes as one range of its pool: with the records before this one, else from this one on, else
        // this record alone. (The records before it are asked for only when they lie in the record's own pool: the
        // room from the first of them is then this record's room and the bytes between; a range outside the pools
        // is an error to `resolve`.)
        let bytes = |n: u32| (n as u64 - 1) * stride as u64 + rec as u64;
        let after = n - before;
        let mut win = None;
        // (half as many before it at each try, down to none: a record near its pool's start)
        let mut before = before;
        loop {
            let n = before + after;
            let back = before as u64 * stride as u64;
            let first = ind.checked_sub(back).filter(|f| back == 0 || room_cached(*f) == room + back);
            if let Some(first) = first.filter(|_| n >= 2) {
                if let Some((wb, wo, _)) = super::mem::resolve(g, sub, first, bytes(n)) {
                    win = Some((first, wb, wo, before, n));
                }
            }
            if win.is_some() || before == 0 {
                break;
            }
            before /= 2;
        }
        let Some((first, wb, wo, before, n)) = win else {
            let used = clamped_indirect(g, sub, b, o, 1, rec, rec, draw_limits());
            if used != (b, o) {
                if let Some(at) = pool_address(ind, rec as u64) {
                    sub.clamp.add(sub.serial, [ind, at], rec, 1, rec, used.0, used.1);
                }
            }
            return Some(used);
        };
        let used = clamped_indirect(g, sub, wb, wo, n, stride, rec, draw_limits());
        // (held only as a staged copy: where the clamp could not be made, the records are read where they are)
        if used != (wb, wo) {
            if let Some(at) = pool_address(first, bytes(n)) {
                sub.clamp.add(sub.serial, [first, at], stride, n, rec, used.0, used.1);
            }
        }
        return Some((used.0, used.1 + before as u64 * stride as u64));
    }
    let used = clamped_indirect(g, sub, b, o, 1, rec, rec, draw_limits());
    if super::indlog::on() {
        let keys = format!(
            "vs {} ps {}",
            super::indlog::hex(qs.prog[0].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
        );
        super::indlog::records(g, sub, "draw", &keys, ind, used, rec / 4, None);
    }
    if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
        p.before_indirect(g, sub, ind, (b, o), used, rec);
    }
    Some(used)
}

fn mesh_draw(g: &Gpu, sub: &mut Sub, qs: &mut QState, m: crate::nvn::cmd2::p_mesh) {
    let draw_checkpoint = checkpoint(g, sub, qs, false, || {
        format!(
            "a mesh draw ({}, {} {}x{}x{}, first {}, n {}, stride {})",
            if m.ind != 0 { "indirect" } else { "direct" },
            if m.three_d != 0 { "3D" } else { "1D" },
            m.x,
            m.y,
            m.z,
            m.first,
            m.n,
            m.stride
        )
    });
    // a mesh pipeline has no vertex input: the next draw sets it again
    qs.vin_last.borrow_mut().0 = 0;
    if !g.d.caps.mesh {
        crate::log::red_once("task and mesh draws: the device has no VK_EXT_mesh_shader, they are not drawn");
        super::perf::inc(super::perf::C::DrawsSkipped);
        return;
    }
    let limits = mesh_limits(g);
    let has_task = qs.prog[3].as_ref().is_some_and(|m| m.mesh == 1);
    let contract = (|| {
        let mesh = qs.prog[4].as_ref().filter(|m| m.mesh == 2).ok_or("missing mesh stage")?;
        let mesh = mesh_stage_contract(mesh, limits.mesh)?;
        if let Some(task) = qs.prog[3].as_ref().filter(|m| m.mesh == 1) {
            let task = mesh_stage_contract(task, limits.task)?;
            if task.payload != mesh.payload { return Err("task/mesh payload interface mismatch"); }
        } else if mesh.payload != 0 { return Err("taskless mesh declares task payload"); }
        Ok::<_, &'static str>(())
    })();
    // A draw outside the device's mesh contract is not recorded: skipping it is GPU-safe, so the process
    // continues (status 72 is reserved for states that cannot be recovered).
    if let Err(why) = contract {
        crate::log::red_once(&format!("mesh draw not drawn: {why}"));
        super::perf::inc(super::perf::C::DrawsSkipped);
        return;
    }
    let indirect = m.ind != 0;
    if !indirect && super::indlog::on() {
        let keys = format!(
            "ts {} ms {} ps {}",
            super::indlog::hex(qs.prog[3].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[4].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
        );
        super::indlog::direct(sub, "dmesh", &keys, [m.x as u32, m.y as u32, m.first as u32]);
    }
    // Indirect execution remains the held pre-alignment path. Its GPU-generated
    // counts/total validation are unresolved; CPU admission must not reject every
    // valid indirect draw or pretend a CPU read proves its GPU arguments.
    // NXGFX_MESH_REF=1 (diagnosis, lane K): mkw-recomp's rule for MKW's mesh draws: only direct 1D draws, from group 0
    // (its `first` ignored); indirect, 3D and multi draws skipped
    static REF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // 1 = both; skip = only the skipping; first0 = only `first` dropped
    let mode =
        REF.get_or_init(|| std::env::var("NXGFX_MESH_REF").is_ok_and(|v| v == "1" || v == "skip"));
    static FIRST0: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let first0 = *FIRST0
        .get_or_init(|| std::env::var("NXGFX_MESH_REF").is_ok_and(|v| v == "1" || v == "first0"));
    // skipind / skip3d (diagnosis): only the indirect, or only the 3D, mesh draws skipped
    static PART: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    let (skip_ind, skip_3d) =
        *PART.get_or_init(|| match std::env::var("NXGFX_MESH_REF").as_deref() {
            Ok("skipind") => (true, false),
            Ok("skip3d") => (false, true),
            _ => (false, false),
        });
    if (*mode && (indirect || m.three_d != 0))
        || (skip_ind && indirect)
        || (skip_3d && m.three_d != 0)
    {
        crate::log::red_once(
            "NXGFX_MESH_REF: indirect / 3D mesh draws skipped (mkw-recomp's rule)",
        );
        super::perf::inc(super::perf::C::DrawsSkipped);
        return;
    }
    let m = if first0 {
        crate::nvn::cmd2::p_mesh { first: 0, ..m }
    } else {
        m
    };
    // indirect: build {x, y, z} records first (a copy is not allowed inside a pass)
    let mut args: Option<(vk::Buffer, u64, u32)> = None;
    let mut rec_copy: Option<(vk::Buffer, u64, u64)> = None;
    if indirect {
        let plan = mesh_contract::indirect_layout(m.n, m.stride, m.three_d != 0);
        let (n, src_stride, span) = (plan.count, plan.stride, plan.span);
        let Some((sb, so, _)) = super::mem::resolve(g, sub, m.ind, span) else {
            crate::log::red_once(&format!(
                "DrawMeshTasksIndirect record at {:#x} is in no memory pool: draw skipped",
                m.ind
            ));
            super::perf::inc(super::perf::C::DrawsSkipped);
            return;
        };
        end_pass(g, sub, qs);
        let ones: Vec<u8> = (0..n)
            .flat_map(|_| [0u32, 1, 1])
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let (ab, ao) = sub.stage_bytes_fresh(g, &ones);
        let dev = g.dev();
        let regions: Vec<vk::BufferCopy> = (0..n as u64)
            .map(|i| vk::BufferCopy {
                src_offset: so + i * src_stride,
                dst_offset: ao + i * 12,
                size: plan.count_bytes,
            })
            .collect();
        unsafe { dev.cmd_copy_buffer(sub.main, sb, ab, &regions) };
        // the records the task shader reads `first` from: a copy of their own, taken here with the counts (an aligned
        // binding, and the values the draw's counts came from)
        let (rb, ro) = sub.stage_bytes_fresh(g, &vec![0u8; span as usize]);
        unsafe {
            dev.cmd_copy_buffer(
                sub.main,
                sb,
                rb,
                &[vk::BufferCopy {
                    src_offset: so,
                    dst_offset: ro,
                    size: span,
                }],
            )
        };
        rec_copy = Some((rb, ro, span));
        barrier(g, sub);
        // Restore the prior clamp plumbing with the prior task-axis limits. This
        // is scope containment under the GPU hold, not a complete indirect fix.
        let l = limits.task_grid.axes;
        let (ab, ao) = clamped_indirect(g, sub, ab, ao, n, 12, 12, [l[0], l[1], l[2], 0]);
        if super::indlog::on() {
            let keys = format!(
                "ts {} ms {} ps {}",
                super::indlog::hex(qs.prog[3].as_ref().map(|m| &m.key)),
                super::indlog::hex(qs.prog[4].as_ref().map(|m| &m.key)),
                super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
            );
            let cnt = (m.cnt != 0)
                .then(|| super::mem::resolve(g, sub, m.cnt, 4).map(|(b, o, _)| (b, o)))
                .flatten();
            super::indlog::records(g, sub, "mesh", &keys, m.ind, (ab, ao), n.min(32) * 3, cnt);
        }
        args = Some((ab, ao, n));
    }
    // the draw records the task / mesh shader reads its first workgroup from (lane S: `mesh_draw`, stride at push
    // constant byte 12): the game's records for an indirect draw, a staged {count, first} for a direct one, zero for 3D
    if indirect {
        qs.mesh_rec = rec_copy;
        qs.mesh_stride = mesh_contract::indirect_layout(m.n, m.stride, m.three_d != 0).shader_stride;
        if m.three_d != 0 {
            let (b, o) = sub.stage_bytes(g, &[0u8; 16]);
            qs.mesh_rec = Some((b, o, 16));
        }
    } else {
        let rec: [u32; 4] = [
            m.x.max(0) as u32,
            if m.three_d != 0 {
                0
            } else {
                m.first.max(0) as u32
            },
            0,
            0,
        ];
        let bytes: Vec<u8> = rec.iter().flat_map(|x| x.to_le_bytes()).collect();
        let (b, o) = sub.stage_bytes(g, &bytes);
        qs.mesh_rec = Some((b, o, 16));
        qs.mesh_stride = 0;
    }
    let ok = draw_setup_ex(g, sub, qs, prim::TRIANGLES, 0, true);
    if !ok {
        qs.mesh_rec = None;
        qs.mesh_stride = 0;
        return;
    }
    let ms = &g.d.mesh;
    match args {
        None => {
            let (x, y, z) = if m.three_d != 0 {
                (m.x, m.y, m.z)
            } else {
                (m.x, 1, 1)
            };
            let limits = if has_task { limits.task_grid } else { limits.mesh_grid };
            let groups = (|| {
                let groups = [u32::try_from(x), u32::try_from(y), u32::try_from(z)];
                let groups = [groups[0].clone().map_err(|_| "negative mesh grid")?,
                    groups[1].clone().map_err(|_| "negative mesh grid")?,
                    groups[2].clone().map_err(|_| "negative mesh grid")?];
                mesh_contract::grid(groups, limits)?;
                Ok::<_, &'static str>(groups)
            })();
            // Guest grid values outside the device limits (or negative) are skipped, not clamped:
            // a partial grid would draw a wrong result.
            let [x, y, z] = match groups {
                Ok(groups) => groups,
                Err(why) => {
                    crate::log::red_once(&format!("mesh draw not drawn: {why}"));
                    super::perf::inc(super::perf::C::DrawsSkipped);
                    [0, 0, 0]
                }
            };
            if x > 0 && y > 0 && z > 0 {
                mesh_binding_evidence(sub, qs, draw_checkpoint);
                unsafe { ms.cmd_draw_mesh_tasks(sub.main, x, y, z) };
            }
        }
        Some((ab, ao, n)) => {
            if m.cnt != 0 {
                match super::mem::resolve(g, sub, m.cnt, 4) {
                    Some((cb, co, _)) => {
                        mesh_binding_evidence(sub, qs, draw_checkpoint);
                        unsafe {
                            ms.cmd_draw_mesh_tasks_indirect_count(sub.main, ab, ao, cb, co, n, 12)
                        }
                    }
                    None => crate::log::red_once(&format!(
                        "mesh draw count at {:#x} is in no memory pool: draw skipped",
                        m.cnt
                    )),
                }
            } else {
                stale_check(sub, ab, "mesh draw records");
                mesh_binding_evidence(sub, qs, draw_checkpoint);
                unsafe { ms.cmd_draw_mesh_tasks_indirect(sub.main, ab, ao, n, 12) };
            }
        }
    }
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if k & 0xfff == 0 {
        crate::vklog!(
            "mesh draws so far: {}; this one {} ({} {} {}), indirect {}",
            k + 1,
            if m.three_d != 0 { "3D" } else { "1D" },
            m.x,
            m.y,
            m.z,
            indirect
        );
    }
    qs.mesh_rec = None;
    qs.mesh_stride = 0;
}

fn mesh_binding_evidence(sub: &Sub, qs: &QState, checkpoint: u64) {
    use super::lost::bindings;
    if checkpoint != 0 {
        let s = LAST_SETS.with(|l| l.get());
        let bound = BOUND_DB.with(|b| b.get());
        super::lost::ring::note_draw(checkpoint, sub.serial, bound, [s[1], s[3], s[4]]);
    }
    if !bindings::enabled() || checkpoint == 0 {
        return;
    }
    let (missing_stages, stages) = qs
        .sets
        .borrow()
        .capture(|r| super::lost::binding_id(r.buffer, r.address));
    bindings::record(bindings::Draw {
        checkpoint,
        setup_last: super::lost::last_recorded_checkpoint().max(checkpoint),
        serial: sub.serial,
        command_buffer: vk::Handle::as_raw(sub.main),
        frame: sub.frame,
        pool_epoch: super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire),
        missing_stages,
        stages,
    });
}

/// MultiDraw{Arrays,Elements}IndirectCount: Vulkan's indirect draws with a count the GPU reads.
fn multi_draw(g: &Gpu, sub: &mut Sub, qs: &mut QState, m: crate::nvn::cmd2::p_multi_draw) {
    checkpoint(g, sub, qs, false, || "an indirect multi-draw".to_string());
    if m.max <= 0 {
        return;
    }
    let indexed = m.itype >= 0;
    let base = p_draw {
        prim: m.prim,
        instances: 1,
        ..Default::default()
    };
    let rec_n = if indexed { 20 } else { 16 };
    let stride = if m.stride > 0 { m.stride as u32 } else { rec_n };
    let span = stride as u64 * (m.max as u64 - 1) + rec_n as u64;
    let (Some((ib, io, _)), Some((cb, co, _))) = (
        super::mem::resolve(g, sub, m.ind, span),
        super::mem::resolve(g, sub, m.cnt, 4),
    ) else {
        return;
    };
    // the records held to the draw limits first (outside the pass); the count is held to m.max by Vulkan
    let raw = (ib, io);
    let (ib, io) = if clamp_on() && stride % 4 == 0 && m.max <= 4096 {
        end_pass(g, sub, qs);
        clamped_indirect(g, sub, ib, io, m.max as u32, stride, rec_n, draw_limits())
    } else {
        (ib, io)
    };
    if super::indlog::on() {
        end_pass(g, sub, qs);
        let keys = format!(
            "vs {} ps {} stride {stride}",
            super::indlog::hex(qs.prog[0].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
        );
        let words = ((span / 4) as u32).min(64);
        super::indlog::records(g, sub, "multi", &keys, m.ind, (ib, io), words, Some((cb, co)));
    }
    if !qs.in_pass {
        if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
            p.before_multi(
                g,
                sub,
                m.ind,
                raw,
                (ib, io),
                rec_n,
                stride,
                m.max as u32,
                (cb, co),
            );
        }
    }
    if !draw_setup(g, sub, qs, base.prim, 0) {
        return;
    }
    let dev = g.dev();
    unsafe {
        if indexed {
            let ity = match m.itype {
                index_type::U8 if g.d.caps.index_u8 => vk::IndexType::UINT8_EXT,
                index_type::U16 => vk::IndexType::UINT16,
                _ => vk::IndexType::UINT32,
            };
            let Some((xb, xo, _)) = super::mem::resolve(g, sub, m.ibuf, 1) else {
                return;
            };
            dev.cmd_bind_index_buffer(sub.main, xb, xo, ity);
            dev.cmd_draw_indexed_indirect_count(sub.main, ib, io, cb, co, m.max as u32, stride);
        } else {
            dev.cmd_draw_indirect_count(sub.main, ib, io, cb, co, m.max as u32, stride);
        }
    }
}

/// DrawTexture: the texture's source rectangle drawn into the destination rectangle of colour target 0 (a filtered
/// blit; NVN draws it without the bound program, depth test or blending).
fn draw_texture(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: crate::nvn::cmd2::p_draw_tex) {
    if !qs.render_on {
        return;
    }
    let (tb, _) = pool_bases(qs);
    let id = (d.handle & 0xfffff) as i32 + tb;
    g.materialize(id);
    let Some((serial, _)) = g.tables.tex_at(id) else {
        crate::log::red_once("DrawTexture of an unregistered texture");
        return;
    };
    let serial = g.images.lock().unwrap().live(serial);
    let Some(Rt {
        tex: Some(dst),
        view,
    }) = qs.rt.first().copied()
    else {
        return;
    };
    end_pass(g, sub, qs);
    let src_img = {
        let mut imgs = g.images.lock().unwrap();
        g.prepare_image(&mut imgs, serial, sub);
        imgs.by_serial.get(&serial).map(|im| (im.image, im.tf))
    };
    let Some((si, stf)) = src_img else { return };
    let Some((di, _, _, _)) = target_image(g, sub, &dst) else {
        return;
    };
    let level = view
        .filter(|v| v.bits & VW_LEVELS != 0)
        .map(|v| v.base_level as u32)
        .unwrap_or(0);
    let (ss, ds) = (img_scale(g, serial), img_scale(g, dst.serial));
    let o = |v: [f32; 4], i: usize, s: f32| vk::Offset3D {
        x: (v[i] * s) as i32,
        y: (v[i + 1] * s) as i32,
        z: i as i32 / 2,
    };
    let r = vk::ImageBlit {
        src_subresource: vk::ImageSubresourceLayers {
            aspect_mask: super::image::upload_aspect(&stf),
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        src_offsets: [o(d.src, 0, ss), o(d.src, 2, ss)],
        dst_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: 0,
            layer_count: 1,
        },
        dst_offsets: [o(d.dst, 0, ds), o(d.dst, 2, ds)],
    };
    unsafe {
        g.dev().cmd_blit_image(
            sub.main,
            si,
            vk::ImageLayout::GENERAL,
            di,
            vk::ImageLayout::GENERAL,
            &[r],
            vk::Filter::LINEAR,
        )
    };
    barrier(g, sub);
}

/// Closes the open occlusion query: its samples join the sum at completion.
fn end_query(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    if let Some(q) = qs.occl_q.take() {
        unsafe { g.dev().cmd_end_query(sub.main, sub.occl, q) };
        sub.post.push(Post::Occl { q });
    }
}

/// Linear render targets the CPU can read (NVN_TEXTURE_FLAGS_LINEAR / LINEAR_RENDER_TARGET in a pool the CPU can
/// access; on by default): on the console the pool is the CPU's memory too, so what the GPU draws
/// there the CPU reads (Mario Kart World draws its decoded animations into an 8x1218 RGBA16F linear target that its CPU
/// animation decoder reads). At the end of a pass each such target's level / layer is copied into its storage, which
/// reaches guest memory at the submission's fence (the write-back). `NXGFX_RT_READBACK=0` off.
fn linear_rt_readback(g: &Gpu, sub: &mut Sub, qs: &QState) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("NXGFX_RT_READBACK").as_deref() != Ok("0")) {
        return;
    }
    use crate::nvn::types::{mem_flags, tex_flags};
    for i in 0..qs.rt_n {
        let Some(t) = qs.rt[i].tex else { continue };
        let lin = t.d.flags as u32 & (tex_flags::LINEAR | tex_flags::LINEAR_RENDER_TARGET) != 0;
        if !lin
            || t.mem.is_null()
            || t.pool.is_null()
            || t.d.target == target::T3D
            || t.d.stride == 0
        {
            continue;
        }
        if unsafe { (*t.pool).flags } & mem_flags::CPU_NO_ACCESS != 0 {
            continue;
        }
        let (bpb, bw, bh) = crate::tex::layout::fmt_bpb(t.d.format);
        if bw != 1 || bh != 1 || bpb == 0 || img_scale(g, t.serial) != 1.0 {
            continue;
        }
        let v = qs.rt[i].view;
        let level = v
            .filter(|v| v.bits & crate::nvn::obj::VW_LEVELS != 0)
            .map(|v| v.base_level as u32)
            .unwrap_or(0);
        let layer = v
            .filter(|v| v.bits & crate::nvn::obj::VW_LAYERS != 0)
            .map(|v| v.min_layer as u32)
            .unwrap_or(0);
        if level != 0 {
            continue; // a linear texture has one level
        }
        let (w, h) = (t.d.width.max(1), t.d.height.max(1));
        let row = t.d.stride as u64;
        let bytes = row * (h as u64 - 1) + w as u64 * bpb as u64;
        let addr = t.mem as u64 + layer as u64 * t.l.layer_size;
        let image = {
            let imgs = g.images.lock().unwrap();
            let Some(im) = imgs.by_serial.get(&t.serial) else {
                continue;
            };
            if im.tf.astc.is_some() || im.tf.expand3 != 0 || im.bc7 {
                continue;
            }
            im.image
        };
        let Some((b, o, _)) = super::mem::resolve(g, sub, addr, bytes) else {
            continue;
        };
        if row % bpb as u64 != 0 {
            continue;
        }
        let r = vk::BufferImageCopy {
            buffer_offset: o,
            buffer_row_length: (row / bpb as u64) as u32,
            buffer_image_height: h,
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: layer,
                layer_count: 1,
            },
            image_offset: vk::Offset3D::default(),
            image_extent: vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            },
        };
        unsafe {
            g.dev()
                .cmd_copy_image_to_buffer(sub.main, image, vk::ImageLayout::GENERAL, b, &[r])
        };
        super::mem::note_gpu_write(g, sub, addr, bytes);
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
            crate::vklog!(
                "linear render target ser{} {w}x{h} format {:#x} stride {row} at {addr:#x}: read back into its memory for the CPU (the console's shared memory)",
                t.serial,
                t.d.format
            );
        }
        barrier(g, sub);
    }
}

/// What ends render passes (diagnostics, MKW-2): each open pass ended is counted by the record being emitted then
/// (`at`, set where records are dispatched) or by the end of its stream or segment. A game that changes its targets
/// between every few draws makes hundreds of passes a frame (Mario Kart World's Free Roam: ~560 passes on the scene's
/// targets and ~450 on the minimap's 588x588 ones), and this says which record does it. One line with the translate
/// lines, every 600 frames.
pub(super) mod pass_ends {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    const N: usize = crate::nvn::obj::op::COUNT as usize + 1;
    /// the pseudo-record of a pass ended with its stream or segment
    pub const STREAM_END: u32 = crate::nvn::obj::op::COUNT;
    static BY: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
    /// SetRenderTargets records that named the targets of the open pass (`same_targets`)
    pub static SAME_RT: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        static CUR: std::cell::Cell<u32> = const { std::cell::Cell::new(STREAM_END) };
    }

    /// The record this thread emits now.
    pub fn at(opc: u32) {
        CUR.set(opc.min(STREAM_END));
    }

    /// What this thread is emitting now, by name (the pass dump's "ended by").
    pub fn current() -> String {
        name(CUR.get())
    }

    /// An open pass was ended.
    pub fn ended() {
        BY[CUR.get() as usize].fetch_add(1, Relaxed);
    }

    fn name(opc: u32) -> String {
        use crate::nvn::obj::op;
        match opc {
            op::SET_RT => "render targets set".into(),
            op::DISPATCH => "dispatch".into(),
            op::COPY_B2B => "buffer copy".into(),
            op::COPY_B2T => "buffer to texture copy".into(),
            op::COPY_T2B => "texture to buffer copy".into(),
            op::COPY_T2T => "texture copy".into(),
            op::COPY_STRIDE => "strided copy".into(),
            op::CLEAR_TEX => "texture clear".into(),
            op::CLEAR_BUF => "buffer clear".into(),
            op::UPDATE_UB => "uniform update".into(),
            op::BARRIER => "barrier".into(),
            op::DOWNSAMPLE => "downsample".into(),
            op::RESOLVE_DEPTH => "depth resolve".into(),
            op::DRAW_TEX => "texture draw".into(),
            op::WAIT_EVENT | op::WAIT_SYNC => "wait".into(),
            STREAM_END => "the stream's or segment's end".into(),
            o => format!("record {o}"),
        }
    }

    /// The counts since the last call, per frame over `frames`, largest first.
    pub fn line(frames: f64) -> String {
        let mut v: Vec<(u32, u64)> = (0..N as u32)
            .map(|i| (i, BY[i as usize].swap(0, Relaxed)))
            .filter(|x| x.1 > 0)
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        let parts: Vec<String> = v
            .iter()
            .map(|(o, n)| format!("{} {:.1}", name(*o), *n as f64 / frames))
            .collect();
        format!(
            "passes ended a frame, by what ended them: {}; of the render target sets, {:.1} a frame named the open pass's own targets again",
            parts.join(", "),
            SAME_RT.swap(0, Relaxed) as f64 / frames
        )
    }

    #[cfg(test)]
    mod tests {
        /// An ended pass is counted under the record its thread was emitting, and the line names it per frame.
        #[test]
        fn ended_passes_are_counted_by_record() {
            use crate::nvn::obj::op;
            // (this thread only: the counters are shared, so the line is searched, not compared whole)
            super::at(op::SET_RT);
            for _ in 0..1200 {
                super::ended();
            }
            super::at(op::DISPATCH);
            for _ in 0..600 {
                super::ended();
            }
            let l = super::line(600.0);
            assert!(l.starts_with("passes ended a frame, by what ended them: "), "{l}");
            assert!(l.contains("render targets set 2.0"), "{l}");
            assert!(l.contains("dispatch 1.0"), "{l}");
        }
    }
}

/// Ends the open pass; clears kept for a pass that never began (`clear_load`) are made first, in a pass of their own.
fn end_pass(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    if !qs.in_pass && !qs.pend.is_empty() {
        flush_clears(g, sub, qs);
    }
    end_pass_open(g, sub, qs);
}

/// The kept clears as a pass of their own over the targets they were asked for: the cleared attachments alone.
fn flush_clears(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    let Some((rt, n, depth)) = qs.pend_rt.take() else {
        qs.pend.clear();
        return;
    };
    let now: Targets = (qs.rt, qs.rt_n, qs.rt_depth);
    (qs.rt, qs.rt_n, qs.rt_depth) = (rt, n, depth);
    if begin_pass_as(g, sub, qs, true) {
        end_pass_open(g, sub, qs);
    }
    qs.pend.clear();
    (qs.rt, qs.rt_n, qs.rt_depth) = now;
}

/// Keeps a clear until its pass begins (`clear_load`; no pass is open). Clears kept for other targets are made first.
fn keep_clear(g: &Gpu, sub: &mut Sub, qs: &mut QState, c: PendClear) {
    if !qs.pend.is_empty() && !pend_targets_set(qs) {
        flush_clears(g, sub, qs);
    }
    if qs.pend.is_empty() {
        qs.pend_rt = Some((qs.rt, qs.rt_n, qs.rt_depth));
    }
    qs.pend.push(c);
}

/// Whether the targets set now are those the kept clears were asked for.
fn pend_targets_set(qs: &QState) -> bool {
    qs.pend_rt.as_ref().is_some_and(|(rt, n, depth)| {
        *n == qs.rt_n && (0..*n).all(|i| rt[i].same(&qs.rt[i])) && depth.same(&qs.rt_depth)
    })
}

fn end_pass_open(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    end_query(g, sub, qs);
    if qs.in_pass {
        pass_ends::ended();
        unsafe { g.dev().cmd_end_rendering(sub.main) };
        qs.in_pass = false;
        barrier(g, sub);
        // the inline uniform updates kept while the pass was open reach the pool's buffers now (`ub_inpass`)
        flush_inpass(g, sub, qs);
        if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
            p.after_init_pass(g, sub);
        }
        passdump::pass_end(g, sub, qs);
        pass_ring::pass_end(g, sub, qs);
        linear_rt_readback(g, sub, qs);
        // compressed targets drawn through a block alias: the texels become the blocks
        // (through a buffer: an image copy cannot name a level smaller than one block, a buffer copy can)
        for (src, dst, level, layer, e, texels, bpb) in qs.copyback.drain(..) {
            let size = e.width as u64 * e.height as u64 * bpb as u64;
            let Ok(tmp) = g.buffer(
                size,
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::GpuOnly,
                "block copy",
            ) else {
                continue;
            };
            let sub_l = |mip, layer| vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: mip,
                base_array_layer: layer,
                layer_count: 1,
            };
            let up = vk::BufferImageCopy {
                buffer_offset: 0,
                buffer_row_length: 0,
                buffer_image_height: 0,
                image_subresource: sub_l(0, 0),
                image_offset: vk::Offset3D::default(),
                image_extent: vk::Extent3D {
                    width: e.width,
                    height: e.height,
                    depth: 1,
                },
            };
            let down = vk::BufferImageCopy {
                image_subresource: sub_l(level, layer),
                image_extent: vk::Extent3D {
                    width: texels.width,
                    height: texels.height,
                    depth: 1,
                },
                ..up
            };
            unsafe {
                g.dev().cmd_copy_image_to_buffer(
                    sub.main,
                    src,
                    vk::ImageLayout::GENERAL,
                    tmp.buf,
                    &[up],
                );
                super::queue::full_barrier(g, sub.main);
                g.dev().cmd_copy_buffer_to_image(
                    sub.main,
                    tmp.buf,
                    dst,
                    vk::ImageLayout::GENERAL,
                    &[down],
                );
            }
            barrier(g, sub);
            sub.transient.push(tmp);
        }
    }
}

pub fn end(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    end_part(g, sub, qs);
    qs.ub_upd.clear();
}

/// The end of a stream's first part (`kick_on`): the open pass ended as at the stream's end; the stream's inline
/// uniform updates stay queued, since the rest of the stream reads handles through them too.
pub fn end_part(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    flush_ndve(g, sub, qs);
    pass_ends::at(pass_ends::STREAM_END);
    end_pass(g, sub, qs);
}

/// The image of a texture snapshot for writing (render target, copy destination): made GPU-owned, prepared in the
/// upload command buffer when new. Returns (image, format info, extent, levels, layers, samples).
fn target_image(
    g: &Gpu,
    sub: &mut Sub,
    t: &tex_t,
) -> Option<(
    vk::Image,
    format::TexFormat,
    vk::Extent3D,
    vk::SampleCountFlags,
)> {
    target_image_as(g, sub, t, false)
}

/// `target_image`; `copy`: the write is a copy into the texture (`tex_gpu_copied`).
fn target_image_as(
    g: &Gpu,
    sub: &mut Sub,
    t: &tex_t,
    copy: bool,
) -> Option<(
    vk::Image,
    format::TexFormat,
    vk::Extent3D,
    vk::SampleCountFlags,
)> {
    let mut imgs = super::gate::lock(&g.images, 2);
    let serial = target_set_up_as(g, &mut imgs, sub, t, copy)?;
    let im = imgs.by_serial.get(&serial)?;
    Some((im.image, im.tf, im.extent, im.samples))
}

/// `target_image`'s work under the images' lock the caller holds: the serial whose image the write goes to (made
/// GPU-owned, prepared in the upload command buffer when new). A caller that goes on to that image's view does so under
/// the same hold (`attach_view_layers`).
fn target_set_up(g: &Gpu, imgs: &mut super::image::Images, sub: &mut Sub, t: &tex_t) -> Option<u64> {
    target_set_up_as(g, imgs, sub, t, false)
}

fn target_set_up_as(
    g: &Gpu,
    imgs: &mut super::image::Images,
    sub: &mut Sub,
    t: &tex_t,
    copy: bool,
) -> Option<u64> {
    // (the image a later segment's takeover holds now, when this use comes first in the stream: audit M1)
    let serial = g.ensure_target(imgs, t)?;
    g.prepare_image(imgs, serial, sub);
    if copy {
        g.tex_gpu_copied(imgs, serial);
    } else {
        g.tex_gpu_written(imgs, serial);
    }
    static WB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *WB.get_or_init(|| std::env::var("NXGFX_TEX_WB").as_deref() == Ok("1"))
        && t.l.size <= 512 << 10
    {
        sub.tex_wb.push(serial);
    }
    Some(serial)
}

/// `NXGFX_ATTACH_ONE_LOCK` (default on; `0`: off, OOT-FLASH2): a pass's target is set up and its view taken under one
/// hold of the images' lock. Set up under one hold and looked up again under a second, another translation lane could
/// take the image over in between (OoT makes a new texture object over each render target's storage every frame, and
/// the objects of two frames pass the image back and forth inside one parallel run); the second lookup then found no
/// image, and the pass ran with that attachment left out, silently, for a frame (Fault A). With `0` each such miss is
/// logged and noted as a fault.
fn attach_one_lock() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_ATTACH_ONE_LOCK").as_deref() != Ok("0"))
}
fn source_image(
    g: &Gpu,
    sub: &mut Sub,
    t: &tex_t,
) -> Option<(vk::Image, format::TexFormat, vk::Extent3D)> {
    let mut imgs = g.images.lock().unwrap();
    let serial = g.ensure_target(&mut imgs, t)?;
    g.prepare_image(&mut imgs, serial, sub);
    let im = imgs.by_serial.get(&serial)?;
    Some((im.image, im.tf, im.extent))
}
/// Texture copies from an ASTC texture kept as RGBA8 into a BC7 image, encoded to BC7 (`image::copy_astc_into_bc7`).
static ASTC_BC7_COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Copies traced (`NXGFX_COPY_TRACE`).
static COPY_TRACED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `NXGFX_COPY_TRACE=1` (diagnostics): every texture copy into a sparse texture is logged (at most 4000).
fn copy_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_COPY_TRACE").as_deref() == Ok("1"))
}

/// The resolution scale of a texture's image (1 when nothing is scaled).
fn img_scale(g: &Gpu, serial: u64) -> f32 {
    if !super::scale::active() {
        return 1.0;
    }
    g.images
        .lock()
        .unwrap()
        .by_serial
        .get(&serial)
        .map(|im| im.scale)
        .unwrap_or(1.0)
}

/// The layers a render target's view covers (a layered pass draws into all of them).
fn attach_layers(im: &super::image::Image, v: Option<&view_t>) -> u32 {
    let lvl = v
        .filter(|v| v.bits & VW_LEVELS != 0)
        .map(|v| v.base_level as u32)
        .unwrap_or(0);
    let total = if im.ty == vk::ImageType::TYPE_3D {
        (im.extent.depth >> lvl).max(1)
    } else {
        im.layers
    };
    view_layers_of(total, v)
}

/// The layers a pass draws into through view `v` of a target with `total` layers (a 3D target: depth slices).
fn view_layers_of(total: u32, v: Option<&view_t>) -> u32 {
    match v.filter(|v| v.bits & VW_LAYERS != 0) {
        Some(v) => super::image::view_layers(v.nlayers, total.saturating_sub(v.min_layer as u32)),
        None => total,
    }
}

fn attach_view_layers(
    g: &Gpu,
    sub: &mut Sub,
    qs: &mut QState,
    t: &tex_t,
    v: Option<&view_t>,
) -> Option<(
    (
        vk::ImageView,
        vk::Format,
        vk::Extent2D,
        vk::SampleCountFlags,
        Kind,
    ),
    u32,
)> {
    let (mut imgs, serial) = if attach_one_lock() {
        let mut imgs = super::gate::lock(&g.images, 2);
        let serial = target_set_up(g, &mut imgs, sub, t)?;
        (imgs, serial)
    } else {
        let _ = target_image(g, sub, t)?;
        let imgs = super::gate::lock(&g.images, 2);
        let serial = imgs.target_serial(t.serial);
        if !imgs.by_serial.contains_key(&serial) {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let d = format!(
                "render target ser{} ({}x{} fmt {:#x}) lost its image between its set-up and its view after present {}: \
                 the pass runs without it (NXGFX_ATTACH_ONE_LOCK=0)",
                t.serial,
                t.d.width,
                t.d.height,
                t.d.format,
                super::present::frames()
            );
            drop(imgs);
            if n < 200 {
                crate::vklog!("{d}");
            }
            super::shot::fault::note("attach-lost", &d);
            return None;
        }
        (imgs, serial)
    };
    let im = imgs.by_serial.get_mut(&serial)?;
    let lvl = v
        .filter(|v| v.bits & VW_LEVELS != 0)
        .map(|v| v.base_level as u32)
        .unwrap_or(0);
    let layer = v
        .filter(|v| v.bits & VW_LAYERS != 0)
        .map(|v| v.min_layer as u32)
        .unwrap_or(0);
    let e = vk::Extent2D {
        width: (im.extent.width >> lvl).max(1),
        height: (im.extent.height >> lvl).max(1),
    };
    let fmt = g.raw_view_format(im, v);
    let (samples, kind) = (im.samples, im.tf.kind);
    // a compressed texture rendered through an uncompressed view of its block size (a game encoding blocks on the
    // GPU): Vulkan cannot render into a compressed image, so the pass draws into an image of the view's format, one
    // texel per block, copied into the blocks at the end of the pass
    if !im.usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) && fmt != im.format {
        let (_, bw, bh) = crate::tex::layout::fmt_bpb(t.d.format);
        if bw > 1 || bh > 1 || im.bc7 {
            let (bw, bh) = if im.bc7 { (4, 4) } else { (bw, bh) };
            let be = vk::Extent2D {
                width: e.width.div_ceil(bw),
                height: e.height.div_ceil(bh),
            };
            let dst = im.image;
            let im_bc7 = im.bc7;
            drop(imgs);
            let (img, view) = block_alias(g, sub, fmt, be)?;
            let bpb = crate::tex::layout::fmt_bpb(t.d.format)
                .0
                .max(if im_bc7 { 16 } else { 0 });
            qs.copyback.push((img, dst, lvl, layer, be, e, bpb));
            return Some(((view, fmt, be, samples, Kind::Float), 1));
        }
    }
    let fmt = g.view_format(im, v);
    let layers = attach_layers(im, v);
    if im.ty == vk::ImageType::TYPE_3D {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
            crate::vklog!(
                "3D render target ser{} {}x{}x{} drawn as {layers} layers (view {:?})",
                t.serial,
                im.extent.width,
                im.extent.height,
                im.extent.depth,
                v.map(|v| (v.bits, v.min_layer, v.nlayers, v.base_level, v.target))
            );
        }
    }
    let view = g.image_view(im, v, true)?;
    super::image::life_log(t, || {
        format!(
            "a pass's attachment: view {:#x} of image {:#x} ({} layers) as ser{serial} in submission {} lane {}",
            vk::Handle::as_raw(view),
            vk::Handle::as_raw(im.image),
            layers,
            sub.serial,
            sub.lane
        )
    });
    Some(((view, fmt, e, samples, kind), layers))
}

/// An uncompressed image standing in for a compressed render target (one texel per block), kept per format and size.
fn block_alias(
    g: &Gpu,
    sub: &mut Sub,
    fmt: vk::Format,
    e: vk::Extent2D,
) -> Option<(vk::Image, vk::ImageView)> {
    type Alias = (vk::Format, vk::Extent2D, vk::Image, vk::ImageView);
    static ALIASES: std::sync::Mutex<Vec<Alias>> = std::sync::Mutex::new(Vec::new());
    let mut a = ALIASES.lock().unwrap();
    if let Some(x) = a.iter().find(|x| x.0 == fmt && x.1 == e) {
        return Some((x.2, x.3));
    }
    // (a first-use initialization in the upload buffer: `gate::pass_pre`)
    if !super::gate::pass_pre(true) {
        return None;
    }
    // (its layout set in the upload buffer: a parallel run's shared one, audit H1)
    let _pre = super::gate::pre_lock();
    let ci = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(fmt)
        .extent(vk::Extent3D {
            width: e.width,
            height: e.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let img = unsafe { g.dev().create_image(&ci, None) }.ok()?;
    let req = unsafe { g.dev().get_image_memory_requirements(img) };
    let al = g
        .alloc
        .lock()
        .unwrap()
        .allocate(&gpu_allocator::vulkan::AllocationCreateDesc {
            name: "block alias",
            requirements: req,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: super::image_scheme(img),
        });
    // a refusal below gives back what was made (each later use of the format and size tries again)
    let Ok(al) = al else {
        unsafe { g.dev().destroy_image(img, None) };
        return None;
    };
    let undo = |al: gpu_allocator::vulkan::Allocation| {
        unsafe { g.dev().destroy_image(img, None) };
        let _ = g.alloc.lock().unwrap().free(al);
    };
    if unsafe { g.dev().bind_image_memory(img, al.memory(), al.offset()) }.is_err() {
        undo(al);
        return None;
    }
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let vci = vk::ImageViewCreateInfo::default()
        .image(img)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(fmt)
        .subresource_range(range);
    let Ok(view) = (unsafe { g.dev().create_image_view(&vci, None) }) else {
        undo(al);
        return None;
    };
    std::mem::forget(al); // kept for the process (one per format and size)
    let b = [vk::ImageMemoryBarrier2::default()
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::GENERAL)
        .image(img)
        .subresource_range(range)];
    unsafe {
        g.dev().cmd_pipeline_barrier2(
            sub.pre,
            &vk::DependencyInfo::default().image_memory_barriers(&b),
        )
    };
    crate::vklog!(
        "compressed render target: an uncompressed {fmt:?} {}x{} stands in for its blocks",
        e.width,
        e.height
    );
    a.push((fmt, e, img, view));
    Some((img, view))
}

fn begin_pass(g: &Gpu, sub: &mut Sub, qs: &mut QState) -> bool {
    if qs.in_pass {
        return true;
    }
    // clears kept for other targets than this pass's are made first, in a pass of their own
    if !qs.pend.is_empty() && !pend_targets_set(qs) {
        flush_clears(g, sub, qs);
    }
    begin_pass_as(g, sub, qs, false)
}

/// Begins the pass over the targets set, with the clears kept for it (`clear_load`). `clears_only`: a pass for those
/// clears alone, holding only the attachments they touch (false when there is nothing to clear).
fn begin_pass_as(g: &Gpu, sub: &mut Sub, qs: &mut QState, clears_only: bool) -> bool {
    let pend = std::mem::take(&mut qs.pend);
    qs.pend_rt = None;
    let mut colors = Vec::new();
    let mut formats = [0i32; 8];
    let mut extent = vk::Extent2D {
        width: u32::MAX,
        height: u32::MAX,
    };
    let mut samples = vk::SampleCountFlags::TYPE_1;
    let mut layers = u32::MAX;
    // the verbose frame log: the attachments as the driver is given them
    let flog = passdump::active() && super::framelog::enabled();
    let mut fl_atts: Vec<super::framelog::Att> = Vec::new();
    let fl_att = |slot: String, serial: u64, fmt: vk::Format, e: vk::Extent2D, s: vk::SampleCountFlags| {
        super::framelog::Att {
            slot,
            serial,
            format: format!("{fmt:?}"),
            w: e.width,
            h: e.height,
            samples: s.as_raw(),
            load: "load",
            store: "store",
        }
    };
    for i in 0..qs.rt_n {
        let r = qs.rt[i];
        let a = r
            .tex
            .and_then(|t| attach_view_layers(g, sub, qs, &t, r.view.as_ref()));
        match a {
            Some(((view, fmt, e, s, _), nl)) => {
                if flog {
                    fl_atts.push(fl_att(format!("c{i}"), r.tex.map_or(0, |t| t.serial), fmt, e, s));
                }
                layers = layers.min(nl);
                colors.push(
                    vk::RenderingAttachmentInfo::default()
                        .image_view(view)
                        .image_layout(vk::ImageLayout::GENERAL)
                        .load_op(vk::AttachmentLoadOp::LOAD)
                        .store_op(vk::AttachmentStoreOp::STORE),
                );
                formats[i] = fmt.as_raw();
                extent.width = extent.width.min(e.width);
                extent.height = extent.height.min(e.height);
                samples = s;
            }
            None => colors
                .push(vk::RenderingAttachmentInfo::default().image_view(vk::ImageView::null())),
        }
    }
    let mut depth = None;
    let mut dfmt = 0;
    if let Some(t) = qs.rt_depth.tex {
        let dv = qs.rt_depth.view;
        if let Some(((view, fmt, e, s, kind), nl)) = attach_view_layers(g, sub, qs, &t, dv.as_ref())
        {
            if flog {
                let slot = match kind {
                    Kind::Stencil => "stencil",
                    Kind::DepthStencil => "depth+stencil",
                    _ => "depth",
                };
                fl_atts.push(fl_att(slot.into(), t.serial, fmt, e, s));
            }
            layers = layers.min(nl);
            depth = Some((view, kind));
            dfmt = fmt.as_raw();
            extent.width = extent.width.min(e.width);
            extent.height = extent.height.min(e.height);
            samples = s;
        }
    }
    if extent.width == u32::MAX {
        let set = qs.rt[..qs.rt_n].iter().filter(|r| r.tex.is_some()).count();
        // With no target at all (none set, none failing to attach) the GPU draws nothing either; only a program
        // that writes storage or captures transform feedback would have an effect the skip loses.
        let side_effects = qs.prog[..5].iter().flatten().any(|m| {
            m.xfb.is_some()
                || m.res.iter().any(|(_, r)| {
                    matches!(r, Res::Img { .. } | Res::Sbuf { written: true, .. })
                })
        });
        let what = format!(
            "a draw with no render target bound ({} colour slots, {set} with a texture, depth {})",
            qs.rt_n,
            if qs.rt_depth.tex.is_some() { "set" } else { "none" }
        );
        // (docs/46 F3) every such draw counts (the per-frame line); the text below is said once
        super::perf::inc(super::perf::C::NoTargetDraws);
        if set == 0 && qs.rt_depth.tex.is_none() && !side_effects {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                crate::vklog!("{what}: its program writes no storage, so it draws nothing, as on the GPU")
            });
        } else {
            super::shot::fault::no_target(&what, qs.rt[..qs.rt_n].iter().map(|r| r.tex.as_ref()), qs.rt_depth.tex.as_ref(), qs.prog[1].as_deref().map(|m| m.key), sub.serial);
            crate::log::red_once(&format!("{what}: skipped"));
        }
        return false;
    }
    // the targets' resolution scale (render targets are scaled together; a pass mixing scales draws at the first's)
    qs.pass_scale = 1.0;
    if super::scale::active() {
        let mut ss: Vec<f32> = qs.rt[..qs.rt_n]
            .iter()
            .filter_map(|r| r.tex)
            .map(|t| img_scale(g, t.serial))
            .collect();
        if let Some(t) = qs.rt_depth.tex {
            ss.push(img_scale(g, t.serial));
        }
        if let Some(&s0) = ss.first() {
            qs.pass_scale = s0;
            if ss.iter().any(|&s| s != s0) {
                crate::log::red_once("resolution scale: a pass draws into targets of different scales (a target the game did not make compressible): drawn at the first one's");
            }
        }
    }
    let layer_count = layers.clamp(1, g.d.props.limits.max_framebuffer_layers);
    // the clears kept for this pass: load values where they cover it, clears drawn after it has begun where not
    let plan = resolve_clears(&pend, extent, qs.pass_scale, layer_count == 1);
    for (i, c) in colors.iter_mut().enumerate() {
        if clears_only && !plan.touches_color(i) {
            // a pass for the clears alone leaves the other attachments out: nothing of them is loaded or stored
            *c = vk::RenderingAttachmentInfo::default().image_view(vk::ImageView::null());
        } else if let Some(v) = plan.color[i] {
            *c = c.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(v);
        }
    }
    let ds_used = !clears_only || plan.touches_ds();
    if clears_only
        && !ds_used
        && colors.iter().all(|c| c.image_view == vk::ImageView::null())
    {
        return false;
    }
    let da = depth.filter(|_| ds_used).map(|(v, _)| {
        let base = vk::RenderingAttachmentInfo::default()
            .image_view(v)
            .image_layout(vk::ImageLayout::GENERAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE);
        let with = |c: Option<vk::ClearValue>| match c {
            Some(v) => base.load_op(vk::AttachmentLoadOp::CLEAR).clear_value(v),
            None => base,
        };
        [with(plan.depth), with(plan.stencil)]
    });
    let mut ri = vk::RenderingInfo::default()
        .render_area(vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        })
        // a layered pass: as many layers as every attachment's view has (the shaders choose one per primitive)
        .layer_count(layer_count)
        .color_attachments(&colors);
    let da_arr;
    if let (Some(d), Some((_, kind))) = (da, depth) {
        da_arr = d;
        if kind != Kind::Stencil {
            ri = ri.depth_attachment(&da_arr[0]);
        }
        if matches!(kind, Kind::DepthStencil | Kind::Stencil) {
            ri = ri.stencil_attachment(&da_arr[1]);
        }
    }
    // NXGFX_CHECKPOINTS=all: the pass's targets (texture serial, address, view)
    super::lost::checkpoint(g, sub.main, true, || {
        let mut d: Vec<String> = Vec::new();
        let imgs = g.images.lock().unwrap();
        let img = |t: &tex_t| match imgs.by_serial.get(&t.serial) {
            Some(im) => {
                let aliased = imgs
                    .by_serial
                    .values()
                    .filter(|a| a.alias_of == Some(t.serial))
                    .count();
                // the image's memory: its allocation's device memory (as the address binding report saw it) + offset
                let at = im
                    .alloc
                    .as_ref()
                    .and_then(|al| {
                        let mem = unsafe { al.memory() };
                        super::lost::bound_at(vk::Handle::as_raw(mem)).map(|(a, n)| {
                            format!(
                                " in memory {:#x} at {:#x} (+{:#x} of {:#x})",
                                vk::Handle::as_raw(mem),
                                a + al.offset(),
                                al.offset(),
                                n
                            )
                        })
                    })
                    .unwrap_or_default();
                format!(
                    "image {:#x} {}x{}x{} levels {} {:?}{}{}{}{}",
                    vk::Handle::as_raw(im.image),
                    im.extent.width,
                    im.extent.height,
                    im.layers,
                    im.levels,
                    im.format,
                    if im.alias_of.is_some() { " alias" } else { "" },
                    if aliased > 0 {
                        format!(", {aliased} alias image(s) over its memory")
                    } else {
                        String::new()
                    },
                    if im.sparse.is_some() { " sparse" } else { "" },
                    at
                )
            }
            None => "no image".to_string(),
        };
        for i in 0..qs.rt_n {
            if let Some(t) = qs.rt[i].tex {
                d.push(format!(
                    "c{i} ser{} at {:#x} view {:#x} {}",
                    t.serial,
                    t.mem as u64,
                    vk::Handle::as_raw(colors[i].image_view),
                    img(&t)
                ));
            }
        }
        if let (Some(t), Some((v, _))) = (qs.rt_depth.tex, depth) {
            d.push(format!(
                "depth ser{} at {:#x} view {:#x} {}",
                t.serial,
                t.mem as u64,
                vk::Handle::as_raw(v),
                img(&t)
            ));
        }
        drop(imgs);
        format!(
            "a pass {}x{} into [{}]",
            extent.width,
            extent.height,
            d.join(", ")
        )
    });
    if passdump::active() && render_chain::enabled() {
        qs.chain_views = [vk::ImageView::null(); 9];
        for (slot, attachment) in colors.iter().enumerate() {
            qs.chain_views[slot] = attachment.image_view;
        }
        qs.chain_views[8] = depth.map(|(view, _)| view).unwrap_or_default();
    }
    if flog {
        // what the clears kept for this pass made of each attachment: a load value, or left out of a clears-only pass
        fl_atts.retain_mut(|a| {
            match a.slot.strip_prefix('c').and_then(|i| i.parse::<usize>().ok()) {
                Some(i) => {
                    if colors[i].load_op == vk::AttachmentLoadOp::CLEAR {
                        a.load = "clear";
                    }
                    colors[i].image_view != vk::ImageView::null()
                }
                None => {
                    let cleared = if a.slot == "stencil" { plan.stencil } else { plan.depth };
                    if cleared.is_some() {
                        a.load = "clear";
                    }
                    ds_used
                }
            }
        });
        super::framelog::begin(super::framelog::Pass {
            frame: super::present::frames() + 1,
            sub: sub.serial,
            area: (extent.width, extent.height),
            layers: layer_count,
            atts: fl_atts,
            clears_only,
            drawn_clears: plan.after.len() as u32,
            ..Default::default()
        });
    }
    unsafe { g.dev().cmd_begin_rendering(sub.main, &ri) };
    for (a, r) in &plan.after {
        unsafe { g.dev().cmd_clear_attachments(sub.main, &[*a], &[*r]) };
    }
    if !pend.is_empty() {
        super::perf::add(
            super::perf::C::ClearsLoaded,
            plan.color.iter().flatten().count() as u64
                + plan.depth.is_some() as u64
                + plan.stencil.is_some() as u64,
        );
        if clears_only {
            super::perf::inc(super::perf::C::ClearPasses);
        }
    }
    super::perf::inc(super::perf::C::Passes);
    super::perf::render_size(extent.width, extent.height, depth.is_some());
    qs.in_pass = true;
    qs.pass_extent = extent;
    if formats[..qs.rt_n].iter().any(|&f| f != 0) {
        qs.last_color = extent;
    }
    qs.pass_formats = (formats, qs.rt_n, dfmt, samples.as_raw() as u8);
    true
}

fn blend_factor(f: u32) -> vk::BlendFactor {
    use vk::BlendFactor as B;
    match f {
        1 => B::ZERO,
        2 => B::ONE,
        3 => B::SRC_COLOR,
        4 => B::ONE_MINUS_SRC_COLOR,
        5 => B::SRC_ALPHA,
        6 => B::ONE_MINUS_SRC_ALPHA,
        7 => B::DST_ALPHA,
        8 => B::ONE_MINUS_DST_ALPHA,
        9 => B::DST_COLOR,
        10 => B::ONE_MINUS_DST_COLOR,
        11 => B::SRC_ALPHA_SATURATE,
        16 => B::SRC1_COLOR,
        17 => B::ONE_MINUS_SRC1_COLOR,
        18 => B::SRC1_ALPHA,
        19 => B::ONE_MINUS_SRC1_ALPHA,
        97 => B::CONSTANT_COLOR,
        98 => B::ONE_MINUS_CONSTANT_COLOR,
        99 => B::CONSTANT_ALPHA,
        100 => B::ONE_MINUS_CONSTANT_ALPHA,
        _ => B::ONE,
    }
}

/// Vulkan's shader already represents OmapTargets as per-component stores. The ROP mask only needs to suppress a
/// physical target whose location the shader does not write; applying the component nibble again is Metal behavior
/// and can misassociate partial vector stores with attachment channels.
fn fragment_write_masks(chmask: u32, omap: u32, n: usize) -> Vec<vk::ColorComponentFlags> {
    (0..n)
        .map(|i| {
            let shader_writes_location = omap >> (4 * i) & 0xf != 0;
            vk::ColorComponentFlags::from_raw(if shader_writes_location {
                chmask >> (4 * i) & 0xf
            } else {
                0
            })
        })
        .collect()
}

/// SRC1 factors with no second source: SRC1_COLOR / SRC1_ALPHA as ZERO, their ONE_MINUS forms as ONE.
fn zero_src1(f: u32) -> u32 {
    match f {
        16 | 18 => 1,
        17 | 19 => 2,
        _ => f,
    }
}

/// The alpha test applied in the pixel shader (`NXGFX_ALPHA_TEST=0` off).
pub static A_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The draw's blend state as color-blend attachment states and one hash (the static blend fallback): the
/// same state the eds3 dynamic commands would set, computed here once, so the pipeline key and the
/// dynamic site cannot drift. The write masks fold NVN's channel state with the output map exactly as
/// `fragment_write_masks` does for the dynamic form.
fn blend_states(qs: &QState, n: usize) -> (u64, Vec<vk::PipelineColorBlendAttachmentState>) {
    let n = n.min(8);
    let omap = qs.prog[1].as_ref().and_then(|m| m.omap).unwrap_or(u32::MAX);
    let wm = fragment_write_masks(qs.chmask, omap, n);
    let atts: Vec<vk::PipelineColorBlendAttachmentState> = (0..n)
        .map(|i| {
            let b = qs.blend[i];
            // a second source the shader does not give counts as zero (nvn_mtl.m blend_zero_src1)
            let bf = |f: u32| {
                if i == 0 && qs.dual {
                    blend_factor(f)
                } else {
                    blend_factor(zero_src1(f))
                }
            };
            vk::PipelineColorBlendAttachmentState::default()
                .blend_enable((qs.color.blend_en() >> i & 1) != 0)
                .src_color_blend_factor(bf(b.get(blend_field::SRC_RGB)))
                .dst_color_blend_factor(bf(b.get(blend_field::DST_RGB)))
                .color_blend_op(blend_op(b.get(blend_field::EQ_RGB)))
                .src_alpha_blend_factor(bf(b.get(blend_field::SRC_A)))
                .dst_alpha_blend_factor(bf(b.get(blend_field::DST_A)))
                .alpha_blend_op(blend_op(b.get(blend_field::EQ_A)))
                .color_write_mask(wm[i])
        })
        .collect();
    // FNV-1a 64 over the state's raw fields: the hash only ever names states within one process
    let mut h: u64 = 0xcbf29ce484222325;
    for a in &atts {
        for v in [
            a.blend_enable as u32,
            a.src_color_blend_factor.as_raw() as u32,
            a.dst_color_blend_factor.as_raw() as u32,
            a.color_blend_op.as_raw() as u32,
            a.src_alpha_blend_factor.as_raw() as u32,
            a.dst_alpha_blend_factor.as_raw() as u32,
            a.alpha_blend_op.as_raw() as u32,
            a.color_write_mask.as_raw(),
        ] {
            h ^= v as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    (h, atts)
}

fn blend_op(e: u32) -> vk::BlendOp {
    match e {
        2 => vk::BlendOp::SUBTRACT,
        3 => vk::BlendOp::REVERSE_SUBTRACT,
        4 => vk::BlendOp::MIN,
        5 => vk::BlendOp::MAX,
        _ => vk::BlendOp::ADD,
    }
}
fn stencil_op_vk(o: u32) -> vk::StencilOp {
    use vk::StencilOp as S;
    match o {
        2 => S::ZERO,
        3 => S::REPLACE,
        4 => S::INCREMENT_AND_CLAMP,
        5 => S::DECREMENT_AND_CLAMP,
        6 => S::INVERT,
        7 => S::INCREMENT_AND_WRAP,
        8 => S::DECREMENT_AND_WRAP,
        _ => S::KEEP,
    }
}
fn topology(p: i32) -> vk::PrimitiveTopology {
    use vk::PrimitiveTopology as T;
    match p {
        prim::POINTS => T::POINT_LIST,
        prim::LINES => T::LINE_LIST,
        prim::LINE_LOOP | prim::LINE_STRIP => T::LINE_STRIP,
        prim::TRIANGLES | prim::QUADS => T::TRIANGLE_LIST,
        prim::TRIANGLE_STRIP | prim::QUAD_STRIP => T::TRIANGLE_STRIP,
        prim::TRIANGLE_FAN | prim::POLYGON => T::TRIANGLE_FAN,
        prim::LINES_ADJACENCY => T::LINE_LIST_WITH_ADJACENCY,
        prim::LINE_STRIP_ADJACENCY => T::LINE_STRIP_WITH_ADJACENCY,
        prim::TRIANGLES_ADJACENCY => T::TRIANGLE_LIST_WITH_ADJACENCY,
        prim::TRIANGLE_STRIP_ADJACENCY => T::TRIANGLE_STRIP_WITH_ADJACENCY,
        _ => T::PATCH_LIST,
    }
}

/// A zero-filled buffer that stands in for unbound uniform, storage and vertex bindings.
static ZERO: std::sync::OnceLock<super::Buf> = std::sync::OnceLock::new();
/// (diagnosis, lane K2; with `NXGFX_ADDR_REPORT`) a buffer named "staging" or "scratch" that is not this submission's
/// own, about to be read by the GPU: the stale staged range MKW's early faults read (a red line with what binds it)
/// The size a storage buffer bound with size 0 gets at most (`NXGFX_SBUF0_MB`, default 1 MB).
fn sbuf0_cap() -> u64 {
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("NXGFX_SBUF0_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1)
            << 20
    })
}

/// A storage binding of `n` bytes at `a`, held in a sparse virtual pool to the mapped, physically contiguous run from
/// `a` (`vpool::run_len`): the binding resolves only over mapped pages, and one unmapped page put the whole binding on
/// the 64 KiB zero / scratch buffer. Past the run the shader reads 0 and its writes are dropped (robustBufferAccess2):
/// exact when the run ends at an unmapped page; a known limitation when the next page is mapped but not contiguous
/// (that data is then out of the binding's reach). nxnative binds "a sparse pool's mapped run" (PRAGMATA's GI voxeliser /
/// Resident Evil 4: a 0xc0000-byte run mapped at the base of a 1 GB sparse pool, bound with size 0 = 1 MB here).
/// Outside sparse pools, and when `a`'s own page is unmapped, `n` is kept.
fn sparse_bound(a: u64, n: u64) -> u64 {
    if n == 0 || !crate::nvn::vpool::is_sparse(a) {
        return n;
    }
    // the run is held to the physical pool behind `a` too (`mem::room`): two physical pools back to back in host
    // memory form one contiguous run that `resolve` still rejects (NVN2-FIX audit)
    match crate::nvn::vpool::run_len(a, n) {
        0 => n,
        r => match super::mem::room(a) {
            0 => r,
            p => r.min(p),
        },
    }
}

/// NXGFX_SBUF_TO_END=0: read-only storage buffers bound with the size the game gave (as before lane K3).
fn sbuf_to_end() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_SBUF_TO_END").as_deref() != Ok("0"))
}

/// The device range [buffer + o, + n) handed to the GPU, for the loss report (diagnostics, lane K3).
fn use_note(sub: &Sub, b: vk::Buffer, o: u64, n: u64, what: &'static str) {
    super::lost::ring::note_use(sub.serial, vk::Handle::as_raw(b), o, n, what);
    if super::lost::level() < 2 {
        return;
    }
    if let Some(a) = sub.addr_of(b).or_else(|| super::mem::buffer_address(b)) {
        super::lost::note_use(a + o, n, what);
    }
}

fn stale_check(sub: &Sub, b: vk::Buffer, what: &str) {
    if let Some(n) = super::lost::buf_name(vk::Handle::as_raw(b)) {
        if (n == "staging" || n == "scratch") && !sub.owns(b) {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                crate::log::red(&format!(
                    "stale {n} buffer {:#x} bound by {what} in submission {} (not its own)",
                    vk::Handle::as_raw(b),
                    sub.serial
                ));
            }
        }
    }
}

fn zero_buffer(g: &Gpu, sub: &mut Sub) -> vk::Buffer {
    let mut fresh = false;
    let b = ZERO.get_or_init(|| {
        fresh = true;
        g.buffer(
            65536,
            vk::BufferUsageFlags::UNIFORM_BUFFER
                | vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::VERTEX_BUFFER
                | vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuOnly,
            "zero",
        )
        .expect("zero buffer")
    });
    if fresh {
        let sink = SINK.get_or_init(|| {
            g.buffer(
                65536,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
                MemoryLocation::GpuOnly,
                "descriptor sink",
            )
            .expect("descriptor sink buffer")
        });
        let _pre = super::gate::pre_lock();
        unsafe {
            g.dev()
                .cmd_fill_buffer(sub.pre, b.buf, 0, vk::WHOLE_SIZE, 0);
            g.dev()
                .cmd_fill_buffer(sub.pre, sink.buf, 0, vk::WHOLE_SIZE, 0)
        };
        super::queue::full_barrier(g, sub.pre);
    }
    b.buf
}

/// What a stage set's storage slots that its shader does not bind name (descriptor buffers): a buffer of its own that
/// nothing reads, so a stray access through such a slot reaches neither freed memory nor the zero buffer.
static SINK: std::sync::OnceLock<super::Buf> = std::sync::OnceLock::new();

/// A writable missing binding must never alias ZERO (also used for uniforms and vertex attributes), or another
/// missing binding. DKB's unbound compute slots 14/15 contain atomics and stores. Use non-memoized staging so their
/// writes stay in this binding's submission-owned scratch; read-only fallbacks keep sharing the immutable zero.
fn missing_storage(
    g: &Gpu,
    sub: &mut Sub,
    zero: vk::Buffer,
    written: bool,
) -> vk::DescriptorBufferInfo {
    let (buffer, offset) = if written {
        static BYTES: [u8; 65536] = [0; 65536];
        sub.stage_bytes_fresh(g, &BYTES)
    } else {
        (zero, 0)
    };
    vk::DescriptorBufferInfo {
        buffer,
        offset,
        range: 65536,
    }
}

/// Where NVN2 compute shaders read the dispatch's workgroup counts x, y, z in c0 (NVN1: 0x200).
const C0_DISPATCH_NVN2: usize = 0x4;

/// A compute c0's dispatch size: at 0x200, and for an NVN2 game also at `C0_DISPATCH_NVN2`.
fn put_dispatch(v: &mut [u8], dispatch: [u32; 3], nvn2: bool) {
    for (i, d) in dispatch.iter().enumerate() {
        v[0x200 + 4 * i..0x204 + 4 * i].copy_from_slice(&d.to_le_bytes());
        if nvn2 {
            v[C0_DISPATCH_NVN2 + 4 * i..C0_DISPATCH_NVN2 + 4 + 4 * i]
                .copy_from_slice(&d.to_le_bytes());
        }
    }
}

thread_local! {
    /// An indirect dispatch's c0 (`dispatch_guest`): (its c0 is staged privately for this dispatch, where it was staged).
    /// The CPU does not know the group counts the GPU wrote into the record, so the dispatch copies the record into its
    /// own c0 on the GPU (nxnative nvn_mtl.m `dispatch_`); a c0 shared with another set would get them too.
    static INDIRECT_C0: std::cell::Cell<(bool, Option<(vk::Buffer, u64)>)> =
        const { std::cell::Cell::new((false, None)) };
}

/// Whether stage `st`'s set gets a c0 of its own, staged for this dispatch only and kept out of the set cache: an
/// indirect dispatch's compute set that binds c0 (`INDIRECT_C0`).
fn private_c0(st: usize, binds_c0: bool) -> bool {
    st == 5 && binds_c0 && INDIRECT_C0.with(|c| c.get().0)
}

/// The copies of an indirect dispatch's record (12 bytes at `src`) into its c0 staged at `c0`: the dispatch size at
/// 0x200, and for an NVN2 game also at `C0_DISPATCH_NVN2` (as `put_dispatch` writes a direct one's).
fn indirect_c0_copies(src: u64, c0: u64, nvn2: bool) -> Vec<vk::BufferCopy> {
    let mut v = vec![vk::BufferCopy {
        src_offset: src,
        dst_offset: c0 + 0x200,
        size: 12,
    }];
    if nvn2 {
        v.push(vk::BufferCopy {
            src_offset: src,
            dst_offset: c0 + C0_DISPATCH_NVN2 as u64,
            size: 12,
        });
    }
    v
}

/// Compute's uniform table in c0 (0x210 + 16 r: 64-bit address, 32-bit size, ending at 0x310). NVN2's compute shaders
/// read a row's first 8 bytes as a bindless constant buffer handle, which NVN2's driver writes there in the hardware's
/// layout (`device::ucb_handle`, nxnative c0 DMSH_C0_CS_UBO); NVN's read the address itself.
fn put_cs_ubos(v: &mut [u8], ubo: &[(u64, u64); 16], nvn2: bool) {
    for (r, &(a, n)) in ubo.iter().enumerate() {
        let o = 0x210 + 0x10 * r;
        if o + 12 <= 0x310 {
            let w = if nvn2 && a != 0 {
                crate::nvn::device::ucb_handle(a, n)
            } else {
                a
            };
            v[o..o + 8].copy_from_slice(&w.to_le_bytes());
            v[o + 8..o + 12].copy_from_slice(&(n as u32).to_le_bytes());
        }
    }
}

/// The driver's constant segment c0 of a stage: storage buffer table, compute dispatch size and uniform table, base
/// instance.
fn c0_bytes(qs: &QState, st: usize, dispatch: [u32; 3], base_instance: u32) -> Vec<u8> {
    let mut v = vec![0u8; DRV_SIZE];
    // NVN stages 3 and 4 hold NVN2's task and mesh shaders' storage tables (nxnative dmsh_abi.h)
    let base = match st {
        0 => 0x110,
        5 => 0x310,
        2 => 0x410,
        1 => 0x510,
        3 => 0x670,
        4 => 0x770,
        _ => 0,
    };
    if base != 0 {
        for r in 0..16 {
            let (a, n) = qs.ssbo[st][r];
            let o = base + 0x10 * r;
            v[o..o + 8].copy_from_slice(&a.to_le_bytes());
            v[o + 8..o + 12].copy_from_slice(&(n as u32).to_le_bytes());
        }
    }
    if st == 5 {
        // NVN2 compute reads them at 0x4 (nxnative dmsh_abi.h DMSH_C0_DISPATCH_NVN2, written for NVN2 games only):
        // Ocarina of Time's sky irradiance pass sums over (x * 32) * (y * 32) samples and divided by 0, every sum
        // was Inf / NaN and the forest's forward pass and fog turned the whole frame NaN (white)
        let nvn2 = crate::nvn::device::SWITCH2.load(std::sync::atomic::Ordering::Relaxed);
        put_dispatch(&mut v, dispatch, nvn2);
        put_cs_ubos(&mut v, &qs.ubo[5], nvn2);
    } else {
        v[0x644..0x648].copy_from_slice(&base_instance.to_le_bytes());
    }
    v
}

/// The handle table c2 of a stage: one 32-bit handle word every 8 bytes per slot.
fn c2_bytes(qs: &QState, st: usize) -> Vec<u8> {
    let mut v = vec![0u8; DRV_SIZE];
    let mut put = |o: usize, h: u32| v[o..o + 4].copy_from_slice(&h.to_le_bytes());
    for r in 0..41 {
        put(0x20 + 8 * r, qs.tex[st][r]);
    }
    for r in 0..8 {
        put(0x120 + 8 * r, qs.img[st][r]);
    }
    for r in 0..128 {
        put(0x168 + 8 * r, qs.tex[st][128 + r]);
        put(0x568 + 8 * r, qs.samp[st][r]);
    }
    v
}

/// The words of constant bank `slot` of a stage as the shader reads them: c0 / c2 as the host builds them, c1 the
/// shader's constants, c3 + r the game's uniform buffer (read from guest memory).
/// A texture's `cbuf_slot` as (the texture word's bank, the sampler word's bank): Ryujinx packs a separate sampler
/// in another bank as `texture slot | (sampler slot + 1) << 16` (Unity's NVN shaders: 0x30002, both words in c2).
fn tex_slots(s: i32) -> (i32, i32) {
    if s < 0 {
        return (s, s);
    }
    let (t, hi) = (s & 0xffff, (s as u32) >> 16);
    (t, if hi != 0 { hi as i32 - 1 } else { t })
}

/// The handle a texture / image binding reads: the word at its first offset, or for a two-word handle (kind 1,
/// `handle >> 28`) both words ORed, as the shader ORs them; they hold the texture and the sampler in either order.
/// Unreal Engine 5.4's lighting shaders on the Switch 2 put the shared sampler's word first, so the texture ID of the
/// first word alone was 0 (nxnative `ubo_bind_handle`).
fn handle_word(
    qs: &QState,
    st: usize,
    m: &Module,
    c0: &[u8],
    c2: &[u8],
    cbuf_slot: i32,
    handle: u32,
) -> u32 {
    let (t, s) = tex_slots(cbuf_slot);
    let w = bank_word(qs, st, m, c0, c2, t, handle & 0x3fff);
    if handle >> 28 == 1 {
        w | bank_word(qs, st, m, c0, c2, s, handle >> 14 & 0x3fff)
    } else {
        w
    }
}

fn bank_word(
    qs: &QState,
    st: usize,
    m: &Module,
    c0: &[u8],
    c2: &[u8],
    slot: i32,
    word: u32,
) -> u32 {
    let at = 4 * word as usize;
    let rd = |b: &[u8]| -> u32 {
        b.get(at..at + 4)
            .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
            .unwrap_or(0)
    };
    match slot {
        0 => rd(c0),
        -1 | 2 => rd(c2),
        1 => m.c1.as_deref().map(rd).unwrap_or(0),
        s if (3..19).contains(&s) => {
            let (a, n) = qs.ubo[st][(s - 3) as usize];
            if a == 0 || at as u64 + 4 > n && at as u64 + 4 > ub_bound(n, super::mem::room(a), 65536)
            {
                0
            } else {
                let mem = unsafe { core::ptr::read_unaligned((a + at as u64) as *const u32) };
                qs.ub_upd.word(a + at as u64, mem)
            }
        }
        s @ 24..=29 => rd(push_bank(qs, st, s as u32)),
        _ => 0,
    }
}

/// The bytes of NVN2 push-constant bank c`bank` (24..=29) a stage reads, as `push_info` binds them: c24 its group's
/// whole block (compute: group 1), c25..c29 the graphics group's block 1..5 (nxnative NVN_RB_SBUFQ / NVN_RB_PUSH).
fn push_bank(qs: &QState, st: usize, bank: u32) -> &[u8] {
    if bank == 24 {
        &qs.push[(st == 5) as usize][..]
    } else {
        let b = (bank - 24) as usize * 0x100;
        &qs.push[0][b..b + 0x100]
    }
}

/// A storage buffer record's address word: an NVN2 handle decoded (and whether it was one); NVN has no such handles,
/// and its words are taken as they are.
fn decode_record_addr(v: u64, nvn2: bool) -> (u64, bool) {
    if nvn2 {
        crate::nvn::device::ucb_handle_addr(v)
    } else {
        (v, false)
    }
}

/// A storage buffer record `{u64 address, u32 size}` at `byte` of bank `slot`: (address, size). The address word may
/// be an NVN2 bindless handle (`device::ucb_handle`: the compute uniform table, a pushed handle), decoded to its
/// address and the size it carries; an address the game pushed (8 bytes only, nxnative NVN_RB_SBUFQ) carries no size
/// (0: the binding runs to the end of its pool, as a buffer bound with size 0).
fn bank_u64(
    qs: &QState,
    st: usize,
    m: &Module,
    c0: &[u8],
    c2: &[u8],
    slot: i32,
    byte: u32,
) -> (u64, u64) {
    let lo = bank_word(qs, st, m, c0, c2, slot, byte / 4) as u64;
    let hi = bank_word(qs, st, m, c0, c2, slot, byte / 4 + 1) as u64;
    let nvn2 = crate::nvn::device::SWITCH2.load(std::sync::atomic::Ordering::Relaxed);
    record_addr_size(lo | hi << 32, nvn2, st, slot, byte, || {
        bank_word(qs, st, m, c0, c2, slot, byte / 4 + 2) as u64
    })
}

/// A storage buffer record's (address, size) from its address word `v`; `size` reads the record's size word, which
/// only a plain address in a bank with records has. NVN2 compute's uniform table in c0 (rows 0x210 + 16 r) holds
/// only `ucb_handle`s and is decoded as one always: a handle of size 0 has no bit at 45 or above and would read as
/// the plain address `a >> 4`. A decoded handle's size is its own (`(v >> 45) * 16`, up to 8 MB): taking the record's
/// size word or none cut handle-addressed buffers over 1 MB at 1 MB and noted small written ones as GPU-written
/// over a whole MB.
fn record_addr_size(
    v: u64,
    nvn2: bool,
    st: usize,
    slot: i32,
    byte: u32,
    size: impl FnOnce() -> u64,
) -> (u64, u64) {
    use crate::nvn::device::ucb_handle_size;
    if nvn2 && st == 5 && slot == 0 && (0x210..0x310).contains(&byte) && (byte - 0x210) % 16 == 0 {
        let a = (v & ((1 << 45) - 1)) << 4;
        return (a, handle_bound(a, ucb_handle_size(v)));
    }
    let (a, handle) = decode_record_addr(v, nvn2);
    if handle {
        (a, handle_bound(a, ucb_handle_size(v)))
    } else if (24..=29).contains(&slot) {
        (a, 0)
    } else {
        (a, size())
    }
}

/// The bytes to bind for a decoded handle of size `s` at `a` (NVN2-FIX audit): the saturated size field (2^19 - 1
/// units, "8 MB or more") means no known size, so 0 (to the end of its pool, as a size-0 binding); outside sparse
/// pools the size is held to the pool's window (`mem::room`), since a handle whose rounded size runs past its pool
/// failed to resolve and put the whole binding on the zero buffer (nxnative bounds these bindings by the buffer
/// that holds them, `nvn_mtl.m` SBUFU / SBUFQ). Sparse pools are bounded by `sparse_bound`.
fn handle_bound(a: u64, s: u64) -> u64 {
    if s >= ((1 << 19) - 1) * 16 {
        return 0;
    }
    if s == 0 || crate::nvn::vpool::is_sparse(a) {
        return s;
    }
    match super::mem::room(a) {
        0 => s,
        r => s.min(r),
    }
}

/// The NVN target a shader's sampler type asks for (dimension | array 0x100 | multisample 0x400).
fn target_of(ty: u32) -> i32 {
    let arr = ty & 0x100 != 0;
    match ty & 0xff {
        1 => {
            if arr {
                target::T1D_ARRAY
            } else {
                target::T1D
            }
        }
        4 => target::T3D,
        5 => {
            if arr {
                target::CUBE_ARRAY
            } else {
                target::CUBE
            }
        }
        _ if ty & 0x400 != 0 => {
            if arr {
                target::T2D_MS_ARRAY
            } else {
                target::T2D_MS
            }
        }
        _ => {
            if arr {
                target::T2D_ARRAY
            } else {
                target::T2D
            }
        }
    }
}

/// The view of a registered texture ID with the type the shader declares; a stand-in when there is none.
/// `ty`: the shader's texture type, and in bits 16.. the format a storage image is declared with (Res::Img::fmt).
/// Views keyed per texture ID, stage sets by `Tables::set_generation` (TRANSLATE-REUSE change 7; OOT-COMBO: Ocarina
/// of Time moves the tables' generation 40-60 times a frame by registrations of single IDs and pool descriptor
/// writes, each emptying the view memo for every texture). `NXGFX_VIEW_ID_KEY=0`: both by the tables' generation.
fn view_by_id() -> bool {
    static BY_ID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BY_ID.get_or_init(|| std::env::var("NXGFX_VIEW_ID_KEY").as_deref() != Ok("0"))
}

/// What a stage set's textures and samplers were made from (`SetKey::image_gen`, `TexPart`; `view_by_id`).
fn set_image_gen(g: &Gpu) -> u64 {
    if view_by_id() {
        g.tables.set_generation()
    } else {
        g.tables.generation()
    }
}

fn tex_view(g: &Gpu, sub: &mut Sub, id: i32, ty: u32, storage: bool) -> vk::ImageView {
    // (MEM6) a bound use: the pool release keeps this ID's image
    super::poolreads::touch(id);
    let by_id = view_by_id();
    let version = |g: &Gpu| if by_id { g.tables.view_version(id) } else { g.tables.generation() };
    let gen = version(g);
    // the thread's kept view (docs/38 H-02): valid across submissions while the ID's version and its image's
    // generation hold (`viewfast`)
    let fast = by_id && super::viewfast::on();
    if fast {
        if let Some(v) = super::viewfast::lookup(id, ty, storage, gen) {
            return vk::Handle::from_raw(v);
        }
    }
    if let Some(&v) = sub.memo_views.get(&(id, ty, storage, gen)) {
        return v;
    }
    // a parallel run's segments share their lookups as the serial translation's one submission does (`gate::view_get`:
    // each segment's own memo started empty, and every miss took the images' lock; TRANSLATE-COST)
    let key = (id, ty, storage, gen);
    if let Some(v) = super::gate::view_get(&key) {
        let v = vk::Handle::from_raw(v);
        sub.memo_views.insert(key, v);
        return v;
    }
    super::viewfast::clear_cacheable();
    let v = tex_view_uncached(g, sub, id, ty, storage);
    if gen == version(g) {
        sub.memo_views.insert(key, v);
        super::gate::view_put(key, vk::Handle::as_raw(v));
        if fast {
            super::viewfast::store_if_cacheable(id, ty, storage, gen, vk::Handle::as_raw(v));
        }
    }
    super::viewfast::clear_cacheable();
    v
}

fn note_storage_write(
    g: &Gpu,
    sub: &mut Sub,
    imgs: &mut super::image::Images,
    serial: u64,
    view: vk::ImageView,
) {
    let serial = imgs.live(serial);
    // A stand-in receives no writes to the registered texture.
    let real = imgs.by_serial.get(&serial).is_some_and(|im| {
        im.usage.contains(vk::ImageUsageFlags::STORAGE) && im.views.values().any(|&v| v == view)
    });
    if real {
        g.tex_gpu_written(imgs, serial);
        static WB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *WB.get_or_init(|| std::env::var("NXGFX_TEX_WB").as_deref() == Ok("1"))
            && imgs.by_serial[&serial].tex.l.size <= 512 << 10
        {
            sub.tex_wb.push(serial);
        }
    }
}

/// Pool reflection omits individual Res::Img entries. Inspect its already-remapped bindings once per module;
/// only a shader declaring the storage-image pool can take ownership (a sampled-only pool shader cannot).
fn uses_storage_pool(m: &Module) -> bool {
    if !m.uses_pool {
        return false;
    }
    static CACHE: std::sync::Mutex<
        Option<std::collections::HashMap<(usize, crate::nvn::prog::ShaderKey), bool>>,
    > = std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    *cache
        .get_or_insert_with(Default::default)
        .entry((m as *const Module as usize, m.key))
        .or_insert_with(|| {
            super::shader::reflect(&m.words).is_ok_and(|r| {
                r.vars
                    .iter()
                    .any(|&(_, set, binding)| set == L::POOL_SET && binding == L::B_IMG)
            })
        })
}

/// Resolve storage use before opening a pass or consulting descriptor caches. Ownership is a property of this
/// draw/dispatch, not of a cache miss or optional CPU readback. All upgrades precede resolution of sampled views
/// in every stage, so a shader sampling and storing the same backing cannot retain a pre-upgrade view.
/// Returns, per stage, the storage images bound to an emulated storage format's view (`storemu`): (stage, [(binding,
/// conversion)]); those stages run as their packing variant (`emulate_storage`).
fn prepare_storage_bindings(
    g: &Gpu,
    sub: &mut Sub,
    qs: &mut QState,
    mods: &[Arc<Module>],
    dispatch: [u32; 3],
    base_instance: u32,
) -> Vec<(u32, Vec<(u32, super::storemu::Emul)>)> {
    let mut emulated = Vec::new();
    for m in mods {
        if !m
            .res
            .iter()
            .any(|(_, r)| matches!(r, Res::Img { ty, .. } if *ty != 2))
        {
            continue;
        }
        let st = m.stage as usize;
        let (c0, c2, _, _) = qs.banks(g, sub, st, dispatch, base_instance, [(true, false); 2], true);
        let tb = pool_bases(qs).0;
        let mut binds = Vec::new();
        for (binding, r) in &m.res {
            let Res::Img {
                handle,
                cbuf_slot,
                ty,
                fmt,
            } = r
            else {
                continue;
            };
            if *ty == 2 {
                continue;
            }
            let word = handle_word(qs, st, m, &c0, &c2, *cbuf_slot, *handle);
            let id = (word & 0xfffff) as i32 + tb;
            g.materialize(id);
            let upgrade = g.tables.tex_at(id).is_some_and(|(s, _)| {
                let imgs = g.images.lock().unwrap();
                imgs.by_serial
                    .get(&imgs.live(s))
                    .is_some_and(|im| !im.usage.contains(vk::ImageUsageFlags::STORAGE))
            });
            if upgrade {
                end_pass(g, sub, qs);
            }
            let view = tex_view(g, sub, id, *ty | (*fmt as u32) << 16, true);
            if let Some((serial, registered)) = g.tables.tex_at(id) {
                let mut imgs = g.images.lock().unwrap();
                note_storage_write(g, sub, &mut imgs, serial, view);
                // a formatless image whose storage view is an emulated format's (E5B9G9R9 as R32_UINT): the format
                // the game asked for (the image's own or its registered view's) says what the shader's texel is
                let live = imgs.live(serial);
                // only formatless bindings can need a variant: formatted ones skip the view lookup (every title's
                // storage bindings pass here)
                let emul = imgs.by_serial.get(&live).filter(|_| *fmt == 0).and_then(|im| {
                    let requested = g.view_format(im, registered.as_ref());
                    let e = super::storemu::emulation(im.format, requested, im.format_of_view(view)?);
                    if e.is_some() {
                        static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                            crate::vklog!("texture ID {id} ser{live}: storage of a {:?} image asked as {requested:?} through its emulated view: {e:?}", im.format);
                        }
                    }
                    e
                });
                if let Some(e) = emul {
                    binds.push((*binding, e));
                }
            }
        }
        if !binds.is_empty() {
            emulated.push((m.stage, binds));
        }
    }
    emulated
}

/// The stages of `mods` with storage images bound to emulated views (`prepare_storage_bindings`) replaced by their
/// packing variants. A stage whose variant cannot be made keeps its module (said in red once).
fn emulate_storage(
    g: &Gpu,
    mods: &mut [Arc<Module>],
    emulated: &[(u32, Vec<(u32, super::storemu::Emul)>)],
) {
    for (stage, binds) in emulated {
        if let Some(m) = mods.iter_mut().find(|m| m.stage == *stage) {
            if let Some(v) = g.shaders.with_storage_emulation(g.dev(), m, binds) {
                *m = v;
            }
        }
    }
}

/// NXGFX_STORAGE_PROBE=<texture ID>: four uncached bindings during normal play and four during a pass dump.
/// This distinguishes a missing STORAGE usage from a target mismatch without readbacks or extra image creation.
fn storage_probe_due(id: i32) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering};
    static ID: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();
    static NORMAL: AtomicU32 = AtomicU32::new(0);
    static DUMP: AtomicU32 = AtomicU32::new(0);
    if *ID.get_or_init(|| std::env::var("NXGFX_STORAGE_PROBE").ok()?.parse().ok()) != Some(id) {
        return false;
    }
    let n = if passdump::active() { &DUMP } else { &NORMAL };
    let used = n.load(Ordering::Relaxed);
    used < 4
        && n.compare_exchange(used, used + 1, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
}

fn storage_probe_state(g: &Gpu, imgs: &super::image::Images, serial: u64) -> String {
    let Some(im) = imgs.by_serial.get(&serial) else {
        return format!("ser{serial} absent ({})", imgs.whereabouts(serial));
    };
    let owner = im.alias_of.unwrap_or(serial);
    let backing = imgs.by_serial.get(&owner).map(|o| {
        (
            o.alloc.is_some(),
            o.sparse.is_some(),
            o.format,
            o.extent,
            o.tex.d.flags,
        )
    });
    format!(
        "ser{serial} image {:#x} storage {:#x} NVN fmt {:#x} flags {:#x} target {} size {}x{}x{} Vulkan {:?} extent {:?} samples {:?} usage {:?} native-features {:?} alias {:?} owner {owner} backing {backing:?}",
        vk::Handle::as_raw(im.image), im.tex.mem as u64, im.tex.d.format, im.tex.d.flags,
        im.tex.d.target, im.tex.d.width, im.tex.d.height, im.tex.d.depth, im.format,
        im.extent, im.samples, im.usage, g.d.format_features(im.format), im.alias_of,
    )
}

/// Games use a tiny 2D image as an initialized fallback for optional shader slots of any image type. It cannot be a
/// real 3D/cube resource: it has one layer, one sample and no dimension over 16 texels. Bind the shader-typed zero
/// image for that sentinel while retaining target diagnostics for ordinary live textures.
fn generic_typed_placeholder(
    source: i32,
    extent: vk::Extent3D,
    layers: u32,
    samples: vk::SampleCountFlags,
    want: i32,
) -> bool {
    source == target::T2D
        && want != target::T2D
        && extent.width <= 16
        && extent.height <= 16
        && extent.depth == 1
        && layers == 1
        && samples == vk::SampleCountFlags::TYPE_1
}

/// Whether a texture of NVN target `base` gets a view of the target the shader declares (`want`). `cube_ok`: the
/// image is square 2D layers of whole cubes, made cube compatible (image.rs).
fn view_compatible(base: i32, want: i32, cube_ok: bool) -> bool {
    match (base, want) {
        (a, b) if a == b => true,
        (target::T2D_ARRAY, target::CUBE | target::CUBE_ARRAY) if cube_ok => true,
        (target::T2D | target::RECTANGLE, target::T2D) => true,
        (
            target::T2D | target::T2D_ARRAY | target::CUBE | target::CUBE_ARRAY | target::RECTANGLE,
            target::T2D_ARRAY | target::T2D,
        ) => true,
        (target::CUBE_ARRAY, target::CUBE) | (target::CUBE, target::CUBE_ARRAY) => true,
        // a multisampled sampler type over a single-sample texture: the view type is the same in Vulkan
        (target::T2D | target::T2D_MS, target::T2D_MS | target::T2D) => true,
        (target::T2D_ARRAY | target::T2D_MS_ARRAY, target::T2D_MS_ARRAY | target::T2D_ARRAY) => {
            true
        }
        // a multisample-array fetch (Ampere TLD.MS over a 2D array) of a 2D texture: the TIC decides on the console,
        // so the texture reads as one layer; in Vulkan a 2D image takes a one-layer 2D-array view (Mario Kart World)
        (target::T2D | target::T2D_MS, target::T2D_MS_ARRAY) => true,
        _ => false,
    }
}

/// Whether a texture viewed as `base` and sampled as `want` gets a cube twin (`cube_twin_view` then checks the image
/// is one square 2D layer). A one-layer 2D-array view of a 2D image counts (Mario Kart 8 Deluxe's race start: a
/// 1024x1024 2D texture registered with a 2D-array view, sampled as a cube). Sampled as a 3D texture, the same views
/// get a one-slice 3D twin (SONIC X SHADOW GENERATIONS; `cube_twin_view` checks for one 2D layer of any shape). A 3D
/// texture sampled as 2D gets a 2D twin of its first slice (Mario Kart World's texture ID 337).
fn cube_twin_target(base: i32, want: i32) -> bool {
    (matches!(base, target::T2D | target::RECTANGLE | target::T2D_ARRAY)
        && matches!(want, target::CUBE | target::CUBE_ARRAY | target::T3D))
        || (base == target::T3D && matches!(want, target::T2D | target::T2D_ARRAY))
}

#[cfg(test)]
mod cube_twin_target_tests {
    use super::*;

    #[test]
    fn two_d_and_one_layer_array_views_sampled_as_cubes_get_a_twin() {
        assert!(cube_twin_target(target::T2D, target::CUBE));
        assert!(cube_twin_target(target::RECTANGLE, target::CUBE_ARRAY));
        assert!(cube_twin_target(target::T2D_ARRAY, target::CUBE), "MK8D: a 2D-array view of a 2D image");
        assert!(!cube_twin_target(target::T3D, target::CUBE));
        assert!(!cube_twin_target(target::T2D_ARRAY, target::T2D_ARRAY));
        assert!(cube_twin_target(target::T2D, target::T3D), "SXSG: a 2D texture sampled as 3D");
        assert!(!cube_twin_target(target::T3D, target::T3D));
        assert!(cube_twin_target(target::T3D, target::T2D), "MKW ID 337: a 3D texture sampled as 2D");
        assert!(cube_twin_target(target::T3D, target::T2D_ARRAY));
        assert!(!cube_twin_target(target::T3D, target::T2D_MS));
    }
}

fn tex_view_uncached(g: &Gpu, sub: &mut Sub, id: i32, ty: u32, storage: bool) -> vk::ImageView {
    let (ty, ifmt) = (ty & 0xffff, (ty >> 16) as u16);
    let want = target_of(ty);
    let probe = storage && storage_probe_due(id);
    // (MEM6) a slot whose image the pool release let go, bound by a draw: made again now (a parallel segment off the
    // gate's frontier gives up and is translated again in order, as for an image not made yet below)
    if super::poolreads::release_on()
        && g.tables.placeholder_at(id)
        && (super::poolreads::released(id)
            || g.tables.tex_at(id).is_some_and(|(s, _)| super::gate::lock(&g.images, 2).by_serial.contains_key(&s)))
    {
        if super::gate::parallel() && !super::gate::pass(true) {
            return dummy_view(g, sub, want, storage);
        }
        if !super::poolreads::bound_use(g, id) {
            super::poolreads::rebind_live(g, id);
        }
    }
    // (MKW-CHECK) a slot scrubbed when the parked image of the released object it still names was evicted: made again
    // from that object's registration, as `remake_released` does for a parked one (its `note_tex` clears the mark); a
    // parallel segment off the gate's frontier gives up and is translated again in order
    if g.tables.placeholder_at(id) {
        if let Some(serial) = g.scrubbed_remake_due(id) {
            if super::gate::parallel() && !super::gate::pass(true) {
                return dummy_view(g, sub, want, storage);
            }
            g.remake_released(id, serial);
        }
    }
    if g.tables.placeholder_at(id) {
        // the slot's image went (`image.rs` `scrub_slots`): counted and logged as the stand-in it binds (MKW-TEXLIFE)
        super::image::texlife::PLACEHOLDER_STAND_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        note_stand_in(id, want, storage, || match g.tables.tex_at(id) {
            Some((serial, _)) => format!(
                "its slot names texture ser{serial}, whose image went (a placeholder: {}){}",
                g.images.lock().unwrap().whereabouts(serial),
                super::image::textrace::dump(serial)
            ),
            None => "a placeholder with nothing registered".to_string(),
        });
        return dummy_view(g, sub, want, storage);
    }
    g.materialize(id);
    if let Some((serial, view)) = g.tables.tex_at(id) {
        let mut imgs = super::gate::lock(&g.images, 2);
        let reg_serial = serial;
        let mut serial = imgs.live(serial);
        // A parallel segment may look the texture up before an earlier segment of the stream has made its image (a
        // target drawn there: Mario Kart World's shadow maps, new objects each frame); the zero stand-in would be
        // bound where the stream order samples the image (a dark, sharp-edged turn). Unless at the gate's frontier,
        // the segment gives up and is translated again at the join, in order (MKW-RECORD dark turn check).
        if !imgs.by_serial.contains_key(&serial)
            && super::gate::parallel()
            && !super::gate::pass(true)
        {
            drop(imgs);
            return dummy_view(g, sub, want, storage);
        }
        // the slot still names a texture object released since (finalized after its first use): its image made again
        // from the registration, as the console's descriptor still samples the storage (MKW-RENDER)
        if !imgs.by_serial.contains_key(&serial) {
            drop(imgs);
            g.remake_released(id, reg_serial);
            imgs = super::gate::lock(&g.images, 2);
            serial = imgs.live(reg_serial);
        }
        if probe {
            let declared = crate::tex::format::tex_format(ifmt as i32)
                .map(|f| (f.vk, g.d.format_features(f.vk)));
            crate::vklog!("storage probe ID {id} frame {} pass {} sub {} before: {}; want target {want} shader-format {ifmt:#x} {declared:?} registered-view {view:?} image_noflag {}",
                super::present::frames() + 1, passdump::pass_no(), sub.serial,
                storage_probe_state(g, &imgs, serial), super::image::image_noflag_on());
        }
        // bound as an image without the IMAGE flag (`image_noflag`): its image gets storage use now
        let mut upgraded = 0;
        if storage {
            if let Some(t) = imgs
                .by_serial
                .get(&serial)
                .filter(|im| !im.usage.contains(vk::ImageUsageFlags::STORAGE))
                .map(|im| im.tex)
            {
                if (super::image::want_image(&t) || super::image::image_noflag_on())
                    && super::gate::pass(true)
                {
                    let cb = sub.main;
                    upgraded = g.upgrade_storage(&mut imgs, &[t.mem as u64], sub, cb);
                }
            }
        }
        if probe {
            crate::vklog!(
                "storage probe ID {id} after: {}; upgraded {upgraded}",
                storage_probe_state(g, &imgs, serial)
            );
        }
        // an upload's reading and laying out of the storage made without the images' lock, which every other lane's
        // view lookup takes (MKW-SPIKE); `prepare_image` records it
        // the image's generation before it is prepared (docs/38 H-02: a move after this leaves an older stamp)
        let sgen = super::viewfast::serial_gen(serial);
        // an ASTC texture's upload decoded ahead at its registration (`texahead`), when its storage is unchanged
        g.take_ahead(&mut imgs, serial);
        if super::image::upload_unlocked_on() {
            imgs = g.decode_unlocked(imgs, serial);
        }
        g.prepare_image(&mut imgs, serial, sub);
        if let Some(im) = imgs.by_serial.get_mut(&serial) {
            if generic_typed_placeholder(im.tex.d.target, im.extent, im.layers, im.samples, want) {
                super::image::life_log(&im.tex, || {
                    format!("sampled as ID {id} (registered ser{reg_serial}) in submission {}: a typed placeholder", sub.serial)
                });
                return dummy_view(g, sub, want, storage);
            }
            let mut v = view.unwrap_or_default();
            let base_target = if v.bits & VW_TARGET != 0 {
                v.target as i32
            } else {
                im.tex.d.target
            };
            // a square 2D array of whole cubes is made cube compatible (image.rs): viewed as a cube where the shader
            // samples one (environment maps kept as 2D arrays)
            let first = if v.bits & VW_LAYERS != 0 {
                v.min_layer as u32
            } else {
                0
            };
            let cube_ok = im.ty == vk::ImageType::TYPE_2D
                && im.extent.width == im.extent.height
                && im.layers >= 6
                && im.layers % 6 == 0
                && first + 6 <= im.layers
                && im.samples == vk::SampleCountFlags::TYPE_1;
            let compatible = view_compatible(base_target, want, cube_ok);
            // a 2D texture sampled as a cube: its one layer in every face (the descriptor decides on the console);
            // NXGFX_CUBE_TWIN=0: the zero stand-in as before (A/B comparisons)
            static TWIN_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !compatible
                && !*TWIN_OFF.get_or_init(|| std::env::var("NXGFX_CUBE_TWIN").as_deref() == Ok("0"))
                && !storage
                && cube_twin_target(base_target, want)
            {
                if let Some(view) = g.cube_twin_view(im, view.as_ref(), want, sub) {
                    return view;
                }
            }
            if compatible && (!storage || im.usage.contains(vk::ImageUsageFlags::STORAGE)) {
                if base_target != want {
                    v.bits |= VW_TARGET;
                    v.target = want as u8;
                }
                // the shader's declared format, when the texel is the same size (a bit cast of a mutable-format image)
                static FMT_OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                if storage
                    && ifmt != 0
                    && !*FMT_OFF
                        .get_or_init(|| std::env::var("NXGFX_IMG_FORMAT").as_deref() == Ok("0"))
                {
                    let cur = if v.bits & VW_FORMAT != 0 {
                        v.format as i32
                    } else {
                        im.tex.d.format
                    };
                    if cur != ifmt as i32
                        && crate::tex::layout::fmt_bpb(cur)
                            == crate::tex::layout::fmt_bpb(ifmt as i32)
                        && crate::tex::layout::fmt_bpb(cur).1 == 1
                    {
                        v.bits |= VW_FORMAT;
                        v.format = ifmt;
                    }
                }
                let view = if storage {
                    g.storage_view(im, Some(&v))
                } else {
                    g.image_view(im, Some(&v), false)
                };
                if let Some(view) = view {
                    if probe {
                        crate::vklog!(
                            "storage probe ID {id}: real storage view {:#x}",
                            vk::Handle::as_raw(view)
                        );
                    }
                    super::image::life_log(&im.tex, || {
                        format!(
                            "sampled as ID {id} (registered ser{reg_serial}) in submission {} lane {}: view {:#x} of image {:#x}{}",
                            sub.serial,
                            sub.lane,
                            vk::Handle::as_raw(view),
                            vk::Handle::as_raw(im.image),
                            if super::gate::given_up() { " (segment given up)" } else { "" }
                        )
                    });
                    if !probe {
                        super::viewfast::note_cacheable(serial, sgen);
                    }
                    return view;
                }
            } else if !compatible {
                crate::log::red_once(&format!("texture ID {id}: target {base_target} bound where the shader samples target {want}"));
                static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                crate::vklog!(
                    "texture ID {id} target mismatch: registered ser{reg_serial} live ser{serial} NVN target {} {}x{}x{} levels {} fmt {:#x} flags {:#x} mem {:#x} size {:#x}; image {:?} {:?} layers {} levels {} usage {:?} alias {:?}; view {view:?}",
                    im.tex.d.target, im.tex.d.width, im.tex.d.height, im.tex.d.depth, im.tex.d.levels,
                    im.tex.d.format, im.tex.d.flags, im.tex.mem as u64, im.tex.l.size, im.ty, im.extent,
                    im.layers, im.levels, im.usage, im.alias_of,
                );
                }
            } else {
                crate::log::red_once(&format!("texture ID {id} ser{serial}: storage image requested but Vulkan image lacks STORAGE usage ({:?}, {:?}); a zero storage stand-in is bound", im.format, im.usage));
            }
        }
    }
    if probe {
        crate::vklog!("storage probe ID {id}: ZERO storage stand-in, writes do not reach the registered texture");
    }
    // a buffer texture read through the translator's wrapped 1D fetch (a 2D read): its texels as 2D rows
    if !storage && want == target::T2D && g.tables.tex_at(id).is_none() {
        if let Some(b) = g.tables.buf_tex_at(id) {
            if let Some(view) = g.buffer_rows_view(sub, &b) {
                return view;
            }
        }
    }
    note_stand_in(id, want, storage, || match g.tables.tex_at(id) {
        Some((serial, _)) => format!(
            "its slot names texture ser{serial}, which has no image now ({}){}",
            g.images.lock().unwrap().whereabouts(serial),
            super::image::textrace::dump(serial)
        ),
        None => match g.tables.buf_tex_at(id) {
            // registered with target BUFFER: a texel buffer, which a shader sampling it as an image cannot read
            Some(t) => format!(
                "a buffer texture is registered there (format {:#x}, {} texels at {:#x}), not an image",
                t.d.format, t.d.width, t.mem as u64
            ),
            None => "nothing is registered there".to_string(),
        },
    });
    dummy_view(g, sub, want, storage)
}

/// A bound use of texture ID `id` that binds the zero stand-in: logged (the harness counts these lines) and noted for a
/// fault capture, each ID at most once every 600 frames, with what its slot holds (no registration, or a texture whose
/// image is gone: Mario Kart 8 Deluxe's black stretches are a tone-mapping input bound as the stand-in).
fn note_stand_in(id: i32, want: i32, storage: bool, what: impl FnOnce() -> String) {
    static LAST: std::sync::Mutex<Option<std::collections::HashMap<i32, u64>>> =
        std::sync::Mutex::new(None);
    let f = super::present::frames();
    let mut l = LAST.lock().unwrap();
    let m = l.get_or_insert_with(Default::default);
    let due = m.get(&id).is_none_or(|&at| f >= at + 600 || super::image::textrace::on() && at != f);
    if due && m.len() < 4096 {
        m.insert(id, f);
        drop(l);
        let what = what();
        crate::vklog!(
            "texture ID {id} (target {want}{}) at frame {f}: {what}: a zero stand-in is bound",
            if storage { ", image" } else { "" }
        );
        super::shot::fault::note("stand-in", &format!("texture ID {id} (target {want}) at frame {f}: {what}"));
    }
}

/// 1x1 zero images standing in for unbound textures, one per view type.
static DUMMY: std::sync::Mutex<Option<(vk::Image, vk::Image, Vec<(i32, bool, vk::ImageView)>)>> =
    std::sync::Mutex::new(None);

/// The zero stand-in's view for `target` when the stand-in images exist already (made at the first unbound texture);
/// None before. For the texture pool's slots of an image that goes (`image.rs` `scrub_slots`).
pub fn dummy_view_ready(g: &Gpu, target: i32, storage: bool) -> Option<vk::ImageView> {
    if DUMMY.lock().unwrap().is_none() {
        return None;
    }
    let mut d = DUMMY.lock().unwrap();
    Some(dummy_view_of(g, d.as_mut()?, target, storage))
}

fn dummy_view(g: &Gpu, sub: &mut Sub, target: i32, storage: bool) -> vk::ImageView {
    let mut d = DUMMY.lock().unwrap();
    if d.is_none() {
        let mk = |ty: vk::ImageType, layers: u32, cube: bool| {
            let ci = vk::ImageCreateInfo::default()
                .flags(if cube {
                    vk::ImageCreateFlags::CUBE_COMPATIBLE
                } else {
                    vk::ImageCreateFlags::empty()
                })
                .image_type(ty)
                .format(vk::Format::R8G8B8A8_UNORM)
                .extent(vk::Extent3D {
                    width: 1,
                    height: 1,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(layers)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(
                    vk::ImageUsageFlags::SAMPLED
                        | vk::ImageUsageFlags::STORAGE
                        | vk::ImageUsageFlags::TRANSFER_DST,
                );
            let i = unsafe { g.dev().create_image(&ci, None) }.unwrap();
            let req = unsafe { g.dev().get_image_memory_requirements(i) };
            let a = g
                .alloc
                .lock()
                .unwrap()
                .allocate(&gpu_allocator::vulkan::AllocationCreateDesc {
                    name: "dummy",
                    requirements: req,
                    location: MemoryLocation::GpuOnly,
                    linear: false,
                    allocation_scheme: super::image_scheme(i),
                })
                .unwrap();
            unsafe { g.dev().bind_image_memory(i, a.memory(), a.offset()) }.unwrap();
            std::mem::forget(a);
            i
        };
        let i2 = mk(vk::ImageType::TYPE_2D, 6, true);
        let i3 = mk(vk::ImageType::TYPE_3D, 1, false);
        let _pre = super::gate::pre_lock();
        for (im, layers) in [(i2, 6), (i3, 1)] {
            let range = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: layers,
            };
            let b = [vk::ImageMemoryBarrier2::default()
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::GENERAL)
                .image(im)
                .subresource_range(range)];
            unsafe {
                g.dev().cmd_pipeline_barrier2(
                    sub.pre,
                    &vk::DependencyInfo::default().image_memory_barriers(&b),
                );
                g.dev().cmd_clear_color_image(
                    sub.pre,
                    im,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue { float32: [0.0; 4] },
                    &[range],
                );
            }
        }
        super::queue::full_barrier(g, sub.pre);
        *d = Some((i2, i3, Vec::new()));
    }
    dummy_view_of(g, d.as_mut().unwrap(), target, storage)
}

fn dummy_view_of(
    g: &Gpu,
    d: &mut (vk::Image, vk::Image, Vec<(i32, bool, vk::ImageView)>),
    target: i32,
    storage: bool,
) -> vk::ImageView {
    let (i2, i3, views) = d;
    if let Some(v) = views.iter().find(|v| v.0 == target && v.1 == storage) {
        return v.2;
    }
    let (img, vt, layers) = match target {
        target::T3D => (*i3, vk::ImageViewType::TYPE_3D, 1),
        target::CUBE => (*i2, vk::ImageViewType::CUBE, 6),
        target::CUBE_ARRAY => (*i2, vk::ImageViewType::CUBE_ARRAY, 6),
        target::T2D_ARRAY | target::T2D_MS_ARRAY => (*i2, vk::ImageViewType::TYPE_2D_ARRAY, 1),
        _ => (*i2, vk::ImageViewType::TYPE_2D, 1),
    };
    let mut usage = vk::ImageViewUsageCreateInfo::default().usage(if storage {
        vk::ImageUsageFlags::STORAGE
    } else {
        vk::ImageUsageFlags::SAMPLED
    });
    let ci = vk::ImageViewCreateInfo::default()
        .image(img)
        .view_type(vt)
        .format(vk::Format::R8G8B8A8_UNORM)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: layers,
        })
        .push_next(&mut usage);
    let v = unsafe { g.dev().create_image_view(&ci, None) }.unwrap();
    views.push((target, storage, v));
    v
}

fn dummy_sampler(g: &Gpu) -> vk::Sampler {
    let p = samp_par {
        minf: 1,
        magf: 1,
        ws: 1,
        wt: 1,
        wr: 1,
        cmp_func: 2,
        lod_max: 1000.0,
        aniso: 1.0,
        ..Default::default()
    };
    g.tables.sampler(&g.d, &p)
}

/// Ryujinx's support buffer as lane C's shaders read it: alpha test off, no BGRA targets, the viewport's inverse and
/// size, render scale 1.
fn support_bytes(w: f32, h: f32) -> Vec<u8> {
    let mut v = vec![0u8; 1392];
    let put = |v: &mut Vec<u8>, o: usize, f: f32| v[o..o + 4].copy_from_slice(&f.to_le_bytes());
    put(&mut v, 144, 2.0 / w.max(1.0));
    put(&mut v, 148, 2.0 / h.max(1.0));
    put(&mut v, 152, 1.0);
    put(&mut v, 160, w);
    put(&mut v, 164, h);
    put(&mut v, 168, 1.0);
    for i in 0..73 {
        for k in 0..4 {
            put(&mut v, 192 + 16 * i + 4 * k, 1.0);
        }
    }
    v
}

/// The support buffer with render scales: [0] the pass's (pixel shaders), then one per texture / image binding.
fn support_bytes_scaled(w: f32, h: f32, scales: &[f32]) -> Vec<u8> {
    let mut v = support_bytes(w, h);
    for (i, s) in scales.iter().enumerate().take(73) {
        v[192 + 16 * i..196 + 16 * i].copy_from_slice(&s.to_le_bytes());
    }
    v
}

/// The render scales a stage's shader reads (the translator's TexelFetchScale): index 0 the pass's, 1 + k the k-th
/// texture binding's image, then the images'. A pixel shader gets them negative (its fetches keep their sub-texel).
fn binding_scales(
    g: &Gpu,
    qs: &QState,
    st: usize,
    m: &Module,
    c0: &[u8],
    c2: &[u8],
    pass: f32,
) -> Vec<f32> {
    let (tb, _) = pool_bases(qs);
    let ntex = m
        .res
        .iter()
        .filter(|(b, r)| {
            matches!(r, Res::Tex { .. }) && (L::TEX_BASE..L::TEX_BASE + L::TEX_N).contains(b)
        })
        .count();
    let mut v = vec![1.0f32; 1 + ntex + L::IMG_N as usize];
    v[0] = pass;
    let imgs = g.images.lock().unwrap();
    for (b, r) in &m.res {
        let (handle, cbuf_slot, ty, idx) = match r {
            Res::Tex {
                handle,
                cbuf_slot,
                ty,
            } if (L::TEX_BASE..L::TEX_BASE + L::TEX_N).contains(b) => {
                (*handle, *cbuf_slot, *ty, (b - L::TEX_BASE) as usize)
            }
            Res::Img {
                handle,
                cbuf_slot,
                ty,
                ..
            } if (L::IMG_BASE..L::IMG_BASE + L::IMG_N).contains(b) => {
                (*handle, *cbuf_slot, *ty, ntex + (b - L::IMG_BASE) as usize)
            }
            _ => continue,
        };
        if ty == 2 || 1 + idx >= v.len() {
            continue;
        }
        let word = handle_word(qs, st, m, c0, c2, cbuf_slot, handle);
        let tid = (word & 0xfffff) as i32 + tb;
        if let Some((serial, _)) = g.tables.tex_at(tid) {
            if let Some(im) = imgs.by_serial.get(&imgs.live(serial)) {
                if im.scale != 1.0 {
                    v[1 + idx] = if st == 1 { -im.scale } else { im.scale };
                }
            }
        }
    }
    v
}

/// The bytes a uniform binding of size `n` gives the GPU: the size rounded up to 256 as both drivers write it
/// (NVN1 method 0x8e0 `(n + 0xff) & ~0xff`, NVN2 0xe02 `((n + 0xff) >> 8) << 20`; nxnative `ub_bound`), so a read
/// between the size and the next multiple of 256 gives the memory there, not 0 (Ocarina of Time binds 16, 64, 144,
/// 192, 464 ... bytes). Held to `room`, the bytes to the end of its pool (unless the binding itself runs past it),
/// and to `cap`.
fn ub_bound(n: u64, room: u64, cap: u64) -> u64 {
    let r = n.div_ceil(256) * 256;
    r.min(room.max(n)).min(cap)
}

/// `mem::room(a)`, remembered on this thread by address while no pool came, went or got its buffer (`POOL_GEN`) and no
/// virtual pool's mapping changed (`vpool::generation`). `room`'s own cache keeps 8 pool windows; Mario Kart World binds
/// uniform buffers from hundreds of pools a frame, and each miss took the pool lock, which the completion thread holds
/// while it lands write-backs: ~15% of the translation lanes' time was spent waiting there (TRANSLATE-COST profile).
/// `NXGFX_ADDR_CACHE=0` off.
fn room_cached(a: u64) -> u64 {
    if !addr_cache_on() {
        return super::mem::room(a);
    }
    thread_local! {
        static C: std::cell::RefCell<(u64, u64, std::collections::HashMap<u64, u64, super::mem::AddrHash>)> =
            std::cell::RefCell::new((0, 0, std::collections::HashMap::default()));
    }
    // the generations read before the lookup: a change during it makes the entry miss next time (the pools' layout
    // only, with the lane caches: a sync deferring CPU writes changes no pool's extent)
    let gen = super::mem::room_gen();
    let vgen = crate::nvn::vpool::generation();
    let hit = C.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != gen || c.1 != vgen || c.2.len() >= 1 << 14 {
            c.0 = gen;
            c.1 = vgen;
            c.2.clear();
        }
        c.2.get(&a).copied()
    });
    addr_cache_count(0, hit.is_some());
    if let Some(r) = hit {
        return r;
    }
    let r = super::mem::room(a);
    C.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 == gen && c.1 == vgen {
            c.2.insert(a, r);
        }
    });
    r
}

/// `NXGFX_ADDR_CACHE=0`: `room_cached` and `resolve_cached` ask `mem` every time (as before TRANSLATE-COST). Off too
/// in the gate's reference mode (`NXGFX_TRANSLATE_GATE=all`): there every `mem::resolve` must reach the gate
/// (`gate::pass_pre`), and a remembered answer would skip it.
fn addr_cache_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| addr_cache_wanted(std::env::var("NXGFX_ADDR_CACHE").ok().as_deref(), super::gate::all()))
}

fn addr_cache_wanted(switch: Option<&str>, gate_all: bool) -> bool {
    switch != Some("0") && !gate_all
}

#[cfg(test)]
mod addr_cache_tests {
    #[test]
    fn the_gates_reference_mode_turns_the_address_memos_off() {
        assert!(super::addr_cache_wanted(None, false));
        assert!(super::addr_cache_wanted(Some("1"), false));
        assert!(!super::addr_cache_wanted(Some("0"), false));
        assert!(!super::addr_cache_wanted(None, true), "NXGFX_TRANSLATE_GATE=all: every resolve reaches the gate");
        assert!(!super::addr_cache_wanted(Some("1"), true));
    }
}

/// Hits and misses of `room_cached` (k 0) and `resolve_cached` (k 1), counted on the thread and added to
/// `ADDR_CACHE` every 4,096 calls (the translate line).
fn addr_cache_count(k: usize, hit: bool) {
    thread_local! {
        static N: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
    }
    N.with(|n| {
        let mut v = n.get();
        v[k * 2 + !hit as usize] += 1;
        if v.iter().sum::<u64>() >= 4096 {
            for (i, x) in v.iter().enumerate() {
                seg_stats::ADDR_CACHE[i].fetch_add(*x, std::sync::atomic::Ordering::Relaxed);
            }
            v = [0; 4];
        }
        n.set(v);
    });
}

/// `mem::resolve(g, sub, a, n)`, remembered on this thread by (a, n) while no pool came, went, got its buffer or had
/// CPU writes deferred (`POOL_GEN`, which a deferral moves) and no virtual pool's mapping changed. A second resolve of
/// the same range then does nothing but find it (the buffer is made, the granules bound, the deferred writes in it
/// uploaded), as `resolve`'s own cache of 16 windows assumes; past those it took the pool lock, which the completion
/// thread holds while it lands write-backs (TRANSLATE-COST profile: 8.5 % of the lanes' time). Failures are not kept.
/// `NXGFX_ADDR_CACHE=0` off.
fn resolve_cached(g: &Gpu, sub: &mut Sub, a: u64, n: u64) -> Option<(vk::Buffer, u64, u64)> {
    if !addr_cache_on() {
        return super::mem::resolve(g, sub, a, n);
    }
    type Map = std::collections::HashMap<(u64, u64), (vk::Buffer, u64, u64), super::mem::AddrHash>;
    thread_local! {
        static C: std::cell::RefCell<(u64, u64, Map)> = std::cell::RefCell::new((0, 0, Map::default()));
    }
    let gen = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
    let vgen = crate::nvn::vpool::generation();
    let hit = C.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != gen || c.1 != vgen || c.2.len() >= 1 << 14 {
            c.0 = gen;
            c.1 = vgen;
            c.2.clear();
        }
        c.2.get(&(a, n)).copied()
    });
    addr_cache_count(1, hit.is_some());
    if hit.is_some() {
        return hit;
    }
    let r = super::mem::resolve(g, sub, a, n);
    if let Some(r) = r {
        // kept only when nothing moved the generation while it was resolved (its own buffer or a deferral did)
        let now = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
        C.with(|c| {
            let mut c = c.borrow_mut();
            if c.0 == gen && c.1 == vgen && now == gen {
                c.2.insert((a, n), r);
            }
        });
    }
    r
}

/// Uniform bank c`bank` (3..=18) of a stage set: the bound range `(a, n)` in its pool, or the zero buffer.
fn ubo_info(
    g: &Gpu,
    sub: &mut Sub,
    m: &Module,
    bank: u32,
    (a, n): (u64, u64),
    zero: vk::Buffer,
    max_ubo: u64,
    kept: &[InPassUpdate],
) -> vk::DescriptorBufferInfo {
    let range = if a != 0 && n != 0 {
        ub_bound(n, room_cached(a), max_ubo)
    } else {
        0
    };
    // inline updates kept while their pass is open (`ub_inpass`): the pool's buffer does not hold them yet
    if range != 0 && !kept.is_empty() {
        match ub_how(kept, a, n, range) {
            UbHow::Pool => {}
            // the update's staged bytes stand for the pool's range
            UbHow::Staged => {
                if let Some((buffer, offset, left)) = inpass_staged(kept, a, n) {
                    return vk::DescriptorBufferInfo {
                        buffer,
                        offset,
                        range: range.min(left),
                    };
                }
            }
            // a copy of the block with the updates over it, as long as what this module can read of the block
            // (`Facts::ub_used`); a module that reads none of the updated bytes binds the pool's buffer
            UbHow::Scratch => {
                let used = facts(m).ub_used[(bank - 3) as usize];
                let len = used.div_ceil(256).saturating_mul(256).min(range);
                if inpass_meets(kept, a, len) {
                    if let Some((buffer, offset)) = ub_scratch(g, sub, a, len) {
                        return vk::DescriptorBufferInfo {
                            buffer,
                            offset,
                            range: len,
                        };
                    }
                    crate::log::red_once(&format!(
                        "uniform bank c{bank} at {a:#x} (+{n:#x}) holds an inline update kept in the open pass and \
                         no copy of it could be made: the draw reads it without the update"
                    ));
                }
            }
        }
    }
    let r = if range != 0 {
        resolve_cached(g, sub, a, range)
    } else {
        None
    };
    match r {
        Some((buf, off, _)) => {
            if off % g.d.caps.uniform_align != 0 {
                crate::log::red_once(&format!(
                    "uniform buffer at {a:#x}: offset not aligned to {}",
                    g.d.caps.uniform_align
                ));
            }
            vk::DescriptorBufferInfo {
                buffer: buf,
                offset: off,
                range,
            }
        }
        None => {
            if a != 0 {
                let k: String = m.key.iter().map(|b| format!("{b:02x}")).collect();
                let st = m.stage;
                crate::log::red_once(&format!("shader {k} (stage {st}): uniform bank c{bank} at {a:#x} (+{n:#x}) is in no memory pool: zeros bound"));
            }
            vk::DescriptorBufferInfo {
                buffer: zero,
                offset: 0,
                range: max_ubo,
            }
        }
    }
}

/// Push-constant bank c`bank` (24..=29) of a stage set: the push constants staged in this submission.
fn push_info(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    st: usize,
    bank: u32,
) -> vk::DescriptorBufferInfo {
    if bank == 24 {
        let grp = (st == 5) as usize;
        let (buf, off) = qs.staged(g, sub, 2 + grp as u8, qs.pgen, || qs.push[grp][..].to_vec());
        return vk::DescriptorBufferInfo {
            buffer: buf,
            offset: off,
            range: 0x800,
        };
    }
    // graphics stage i reads its push block 1 + i through its own bank (NVN2)
    let b = (bank - 24) as usize * 0x100;
    let (buf, off) = qs.staged(g, sub, bank as u8, qs.pgen, || {
        qs.push[0][b..b + 0x100].to_vec()
    });
    vk::DescriptorBufferInfo {
        buffer: buf,
        offset: off,
        range: 0x100,
    }
}

/// The descriptor set of one stage of the draw or dispatch. `only` (descriptor buffers, `patch_set`): the set is the
/// module's host copy (`Shadow`, at the front) with the slots of these classes (`res_class`) made again.
fn stage_set(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    m: &Module,
    dispatch: [u32; 3],
    base_instance: u32,
    only: Option<u32>,
) -> (SetRef, Option<Arc<super::lost::bindings::Stage>>, Option<super::lost::bindings::RawVersion>, u64) {
    // Covers ordinary UBO/SSBO backing even when no raw-table resource is present.
    // Resolution may itself create backing. If this epoch changes, publication
    // declines caching this encoding rather than assigning it the later epoch.
    let memory_generation = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
    // read before any texture is resolved: a storage write during it leaves the copy older (`Shadow::due`)
    let tex_due = super::image::tex_due();
    let t_part = super::perf::fine().then(std::time::Instant::now);
    super::queue::wait_diag::phase("descriptors: banks");
    let st = m.stage as usize;

    let zero = zero_buffer(g, sub);
    let max_ubo = (g.d.props.limits.max_uniform_buffer_range as u64).min(65536);
    let (need, draw0) = if super::scale::active() || passdump::active() {
        ([(true, true); 2], true)
    } else {
        (facts(m).need, facts(m).draw)
    };
    let (c0, c2, c0s, c2s) = super::perf::timed_fine(super::perf::C::BankNs, || {
        qs.banks(g, sub, st, dispatch, base_instance, need, draw0)
    });
    // the handle bank's identity (its bytes are kept while they stay the same)
    let c2id = qs.c2id.get();
    let (c0, c2) = (&c0[..], &c2[..]);
    let (tb, sb) = pool_bases(qs);
    let mut bufs: Vec<(u32, vk::DescriptorType, vk::DescriptorBufferInfo)> = Vec::new();
    let mut raw_bindings = Vec::new();
    let mut imgs: Vec<(u32, vk::DescriptorType, vk::DescriptorImageInfo)> = Vec::new();
    let mut tbufs: Vec<(u32, vk::DescriptorType, vk::BufferView)> = Vec::new();
    // descriptor buffers: buffer textures by address
    let mut taddrs: Vec<(u32, vk::DescriptorType, vk::DescriptorAddressInfoEXT)> = Vec::new();
    let watched = st == 5 && super::indlog::watched(&m.key);
    let dumping = passdump::active() || watched;
    let mut said: Vec<String> = Vec::new();
    // the texture part of the last set of this stage, when nothing it depends on changed
    let cacheable = !dumping && facts(m).tex_cacheable;
    let mkey = (m as *const Module as usize, m.key);
    let image_gen = set_image_gen(g);
    let cached = cacheable
        && qs.tpart.borrow()[st].as_ref().is_some_and(|t| {
            t.module == mkey
                && t.gen == c2id
                && t.pools == (tb, sb)
                && t.serial == sub.serial
                && t.image_gen == image_gen
        });
    if cached {
        imgs.extend_from_slice(&qs.tpart.borrow()[st].as_ref().unwrap().imgs);
    }
    note_set_part(only.is_some(), 0, t_part);
    let t_part = t_part.map(|_| std::time::Instant::now());
    for (b, r) in &m.res {
        let b = *b;
        if cached && matches!(r, Res::Tex { .. } | Res::Img { .. }) {
            continue;
        }
        // a patch: the slots of the classes that did not change are the copy's
        if only.is_some_and(|c| res_class(r) & c == 0) {
            continue;
        }
        match r {
            Res::Support => {
                let (wi, hi) = (qs.pass_extent.width.max(1), qs.pass_extent.height.max(1));
                let (buf, off) = if super::scale::active() {
                    // the render scale of the pass and of each texture / image binding (resolution scale)
                    let ps = if st == 1 { qs.pass_scale } else { 1.0 };
                    let (wi, hi) = (
                        ((wi as f32 / qs.pass_scale).round() as u32).max(1),
                        ((hi as f32 / qs.pass_scale).round() as u32).max(1),
                    );
                    let sc = binding_scales(g, qs, st, m, &c0, &c2, ps);
                    let mut key = Vec::with_capacity(8 + 4 * sc.len());
                    key.extend_from_slice(&wi.to_le_bytes());
                    key.extend_from_slice(&hi.to_le_bytes());
                    for s in &sc {
                        key.extend_from_slice(&s.to_bits().to_le_bytes());
                    }
                    let k = super::queue::memo_hash(&key) as u64;
                    qs.staged(g, sub, 31, k, || {
                        support_bytes_scaled(wi as f32, hi as f32, &sc)
                    })
                } else {
                    qs.staged(g, sub, 0, (wi as u64) << 32 | hi as u64, || {
                        support_bytes(wi as f32, hi as f32).to_vec()
                    })
                };
                bufs.push((
                    b,
                    vk::DescriptorType::UNIFORM_BUFFER,
                    vk::DescriptorBufferInfo {
                        buffer: buf,
                        offset: off,
                        range: 1392,
                    },
                ));
            }
            Res::Cbuf { bank } => {
                let info = match *bank {
                    0 => vk::DescriptorBufferInfo {
                        buffer: c0s.0,
                        offset: c0s.1,
                        range: DRV_SIZE as u64,
                    },
                    1 => match &m.c1 {
                        Some(c1) if !c1.is_empty() => {
                            let (buf, off) = qs.staged(
                                g,
                                sub,
                                1,
                                c1.as_ptr() as u64 ^ (c1.len() as u64) << 48,
                                || c1.to_vec(),
                            );
                            vk::DescriptorBufferInfo {
                                buffer: buf,
                                offset: off,
                                range: (c1.len() as u64).min(max_ubo),
                            }
                        }
                        _ => vk::DescriptorBufferInfo {
                            buffer: zero,
                            offset: 0,
                            range: max_ubo,
                        },
                    },
                    2 => vk::DescriptorBufferInfo {
                        buffer: c2s.0,
                        offset: c2s.1,
                        range: DRV_SIZE as u64,
                    },
                    k @ 24..=29 => push_info(g, sub, qs, st, k),
                    k @ 3..=18 => {
                        let (a, n) = qs.ubo[st][(k - 3) as usize];
                        let nf = (n.min(64) / 4) as usize;
                        if dumping
                            && a != 0
                            && nf > 0
                            && !crate::nvn::vpool::is_sparse(a)
                            && super::mem::room(a) >= 4 * nf as u64
                        {
                            // SAFETY: guest memory inside a registered pool (identity mapped)
                            let f = unsafe { core::slice::from_raw_parts(a as *const f32, nf) };
                            // NXGFX_DUMP_RAW=1: the whole bank as the guest memory holds it, once per address
                            if std::env::var("NXGFX_DUMP_RAW").as_deref() == Ok("1")
                                && super::mem::room(a) >= n
                            {
                                let p = passdump::dir().join(format!("cbuf-{a:x}-{n:x}.bin"));
                                if !p.exists() {
                                    // SAFETY: as above, `room` covers the bank's `n` bytes
                                    let b = unsafe { core::slice::from_raw_parts(a as *const u8, n as usize) };
                                    let _ = std::fs::create_dir_all(passdump::dir());
                                    let _ = std::fs::write(p, b);
                                }
                            }
                            said.push(format!(
                                "c{k}@{a:#x}+{n:#x}={:?}",
                                f.iter()
                                    .map(|v| (v * 1000.0).round() / 1000.0)
                                    .collect::<Vec<_>>()
                            ));
                        } else if dumping {
                            said.push(format!("c{k}@{a:#x}+{n:#x}"));
                        }
                        ubo_info(g, sub, m, k, (a, n), zero, max_ubo, &qs.inpass)
                    }
                    _ => vk::DescriptorBufferInfo {
                        buffer: zero,
                        offset: 0,
                        range: max_ubo,
                    },
                };
                bufs.push((b, vk::DescriptorType::UNIFORM_BUFFER, info));
            }
            Res::Sbuf {
                cb_slot: super::gmem::CB_SLOT,
                cb_off,
                written,
            } => {
                // Delay the paired snapshot until all ordinary resources have backing.
                raw_bindings.push((b, *cb_off / 4, *written));
            }
            Res::Sbuf {
                cb_slot,
                cb_off,
                written,
            } => {
                let (a, mut n) = bank_u64(qs, st, m, &c0, &c2, *cb_slot, *cb_off);
                let bound_n = n;
                // A buffer bound with size 0 is still the memory at its address: an NVN shader holds the address and
                // reads and writes through it, the size is only what the driver tells it. Donkey Kong Bananza binds the
                // list its depth-sampling dispatch appends to this way. It runs to the end of its pool, at most 1 MB
                // (NXGFX_SBUF0_MB=<n> another cap; with robustBufferAccess2 an access past it is dropped, lane K3).
                if a != 0 && n == 0 {
                    n = room_cached(a).min(sbuf0_cap());
                    super::perf::inc(super::perf::C::SbufSize0);
                    if *written {
                        super::perf::inc(super::perf::C::SbufSize0Written);
                    }
                    static SAID: std::sync::atomic::AtomicBool =
                        std::sync::atomic::AtomicBool::new(false);
                    if n > 0 && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        crate::vklog!("a storage buffer bound with size 0 ({a:#x}): bound to the end of its memory pool, {n} bytes (later ones are not logged)");
                    }
                }
                // A buffer the shader only reads runs to the end of its pool: an NVN shader's global loads are not held
                // to the size in c0 (MKW's text vertex shader reads one 64-byte glyph record per instance from a binding
                // of 0x100 bytes: past the fourth glyph it read zeros and the letters were dropped; mkw-recomp
                // vk_exec_bind.c binds read-only buffers to the end of their backing). NXGFX_SBUF_TO_END=0 off.
                if !*written
                    && a != 0
                    && n != 0
                    && sbuf_to_end()
                    && !crate::nvn::vpool::is_sparse(a)
                {
                    let r =
                        room_cached(a).min(g.d.props.limits.max_storage_buffer_range as u64);
                    if r > n {
                        n = r;
                    }
                }
                n = sparse_bound(a, n);
                if *written && st < 5 && a != 0 {
                    append::bound(a);
                }
                if dumping {
                    // pass dumps: the storage buffer's address, bound size and its first words in guest memory
                    let nf = (bound_n.min(160) / 4) as usize;
                    // (not a sparse virtual pool's address: its range is not CPU-accessible)
                    let f: Vec<f32> = if a != 0
                        && nf > 0
                        && !crate::nvn::vpool::is_sparse(a)
                        && super::mem::room(a) >= 4 * nf as u64
                    {
                        // SAFETY: guest memory inside a registered pool (identity mapped)
                        unsafe { core::slice::from_raw_parts(a as *const f32, nf) }.to_vec()
                    } else {
                        Vec::new()
                    };
                    said.push(format!("s{cb_slot}:{cb_off:#x}@{a:#x}+{bound_n:#x} w{} {f:?}", *written as u8));
                }
                let info = match if a != 0 && n != 0 {
                    resolve_cached(g, sub, a, n)
                } else {
                    None
                } {
                    Some((buf, off, _)) => {
                        if *written {
                            super::mem::note_gpu_write(g, sub, a, n);
                        }
                        if off % g.d.caps.storage_align != 0 {
                            crate::log::red_once(&format!(
                                "storage buffer at {a:#x}: offset not aligned to {}",
                                g.d.caps.storage_align
                            ));
                        }
                        vk::DescriptorBufferInfo {
                            buffer: buf,
                            offset: off,
                            range: n,
                        }
                    }
                    None => {
                        if a != 0 {
                            let k: String = m.key.iter().map(|b| format!("{b:02x}")).collect();
                            let fallback = if *written {
                                "private zero-initialized scratch"
                            } else {
                                "read-only zero buffer"
                            };
                            crate::log::red_once(&format!("shader {k} (stage {st}): storage buffer {cb_slot}:{cb_off:#x} at {a:#x} (+{n:#x}) is in no memory pool: 64 KiB {fallback} bound"));
                        }
                        missing_storage(g, sub, zero, *written)
                    }
                };
                if watched && a != 0 && info.range >= 4 {
                    // (diagnosis, NXGFX_INDIRECT_LOG_WATCH) the binding's first words as the GPU has them now
                    let what = format!(
                        "cs {} s{cb_slot}:{cb_off:#x} w{} +{bound_n:#x}",
                        super::indlog::hex(Some(&m.key)),
                        *written as u8
                    );
                    let words = (info.range / 4).min(24) as u32;
                    super::indlog::records(g, sub, "sbuf", &what, a, (info.buffer, info.offset), words, None);
                }
                if st == 3 && a != 0 {
                    // (diagnosis, lane K3: MKW's task shaders index a ring of 48-byte records in s0 with the game's
                    // counts) each task shader's storage buffers as finally bound, once per shader and slot
                    static SEEN: std::sync::Mutex<Vec<([u8; 8], u32)>> =
                        std::sync::Mutex::new(Vec::new());
                    let mut s = SEEN.lock().unwrap();
                    let id = (m.key, *cb_off);
                    if s.len() < 64 && !s.contains(&id) {
                        s.push(id);
                        let k: String = m.key.iter().map(|b| format!("{b:02x}")).collect();
                        crate::vklog!("task shader {k}: storage buffer c0+{cb_off:#x} at {a:#x}, size {bound_n:#x} as bound, final descriptor range {:#x}, {:#x} to its pool's end, written {written}", info.range, super::mem::room(a));
                    }
                }
                if st == 0
                    && *cb_slot == 0
                    && *cb_off == 0x110
                    && super::gmem::probe::matches(&m.key)
                {
                    qs.raw_probe_source
                        .set(Some((sub.serial, info, info.buffer == zero)));
                }
                bufs.push((b, vk::DescriptorType::STORAGE_BUFFER, info));
            }
            Res::Tex {
                handle,
                cbuf_slot,
                ty,
            }
            | Res::Img {
                handle,
                cbuf_slot,
                ty,
                ..
            } => {
                let is_img = matches!(r, Res::Img { .. });
                let ifmt = if let Res::Img { fmt, .. } = r {
                    *fmt
                } else {
                    0
                };
                let word = handle_word(qs, st, m, &c0, &c2, *cbuf_slot, *handle);
                let kind = handle >> 28;
                let tid = (word & 0xfffff) as i32 + tb;
                if *ty == 2 {
                    // a buffer texture / buffer image: a texel buffer view over its memory
                    let dt = if is_img {
                        vk::DescriptorType::STORAGE_TEXEL_BUFFER
                    } else {
                        vk::DescriptorType::UNIFORM_TEXEL_BUFFER
                    };
                    if let Some(t) = g.tables.buf_tex_at(tid) {
                        if g.d.caps.descbuf {
                            if let Some(ai) = g.texel_addr(sub, &t, is_img) {
                                if is_img {
                                    super::mem::note_gpu_write(
                                        g,
                                        sub,
                                        t.mem as u64,
                                        t.d.width as u64
                                            * crate::tex::layout::fmt_bpb(t.d.format).0 as u64,
                                    );
                                }
                                taddrs.push((b, dt, ai));
                            }
                            continue;
                        }
                        if let Some(v) = g.texel_view(sub, &t, is_img) {
                            if is_img {
                                super::mem::note_gpu_write(
                                    g,
                                    sub,
                                    t.mem as u64,
                                    t.d.width as u64
                                        * crate::tex::layout::fmt_bpb(t.d.format).0 as u64,
                                );
                            }
                            tbufs.push((b, dt, v));
                        }
                    }
                    continue;
                }
                let sid = match kind {
                    // kind 1: `word` holds both words of the handle (`handle_word`)
                    0 | 1 => (word >> 20) as i32,
                    2 => (handle >> 14 & 0x3fff) as i32,
                    _ => {
                        crate::log::red_once("constant sampler handles are not bound yet");
                        0
                    }
                } + sb;
                let view = super::perf::timed_fine(super::perf::C::TexViewNs, || {
                    tex_view(g, sub, tid, *ty | (ifmt as u32) << 16, is_img)
                });
                if dumping && render_chain::enabled() {
                    if let Some((serial, _)) = g.tables.tex_at(tid) {
                        if let Some(resource) = chain_resource(g, serial, view) {
                            render_chain::consumer(
                                render_chain::Point {
                                    frame: super::present::frames() + 1,
                                    submission: sub.serial,
                                    pass: passdump::pass_no(),
                                },
                                m.stage,
                                m.key,
                                b,
                                is_img,
                                resource,
                            );
                        }
                    }
                }
                // NXGFX_LOG_SHADER=<key> (diagnosis, lane K): every texture / image this shader is bound to, with its image
                static LOGK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
                static LOGN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let logk =
                    LOGK.get_or_init(|| std::env::var("NXGFX_LOG_SHADER").unwrap_or_default());
                if !logk.is_empty()
                    && m.key.iter().map(|b| format!("{b:02x}")).collect::<String>() == *logk
                    && LOGN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60
                {
                    let what = g
                        .tables
                        .tex_at(tid)
                        .and_then(|(serial, v)| {
                            let imgs = g.images.lock().unwrap();
                            let serial = imgs.live(serial);
                            imgs.by_serial.get(&serial).map(|im| {
                                let d = &im.tex.d;
                                format!(
                                    "ser{serial} fmt{:#x} {}x{}x{} levels {} t{} at {:#x} v{:?}",
                                    d.format,
                                    d.width,
                                    d.height,
                                    d.depth,
                                    d.levels,
                                    d.target,
                                    im.tex.mem as u64,
                                    v.map(|v| (v.base_level, v.min_layer, v.format))
                                )
                            })
                        })
                        .unwrap_or_else(|| "no registered image".into());
                    crate::log::red(&format!(
                        "shader {logk}: {}{b} = handle word {word:#x} id {tid}: {what}; view {}",
                        if is_img { "img" } else { "tex" },
                        if view == vk::ImageView::null() {
                            "null"
                        } else {
                            "made"
                        }
                    ));
                }
                if dumping {
                    let what = g
                        .tables
                        .tex_at(tid)
                        .and_then(|(serial, v)| {
                            let imgs = g.images.lock().unwrap();
                            let serial = imgs.live(serial);
                            imgs.by_serial.get(&serial).map(|im| {
                                let d = &im.tex.d;
                                passdump::want_tex(serial, d.width, d.height);
                                super::framelog::sampled(serial);
                                format!(
                                    "ser{serial} fmt{:#x} {}x{}x{} t{} v{:?}",
                                    d.format,
                                    d.width,
                                    d.height,
                                    d.depth,
                                    d.target,
                                    v.map(|v| (
                                        v.bits,
                                        v.target,
                                        v.base_level,
                                        v.min_layer,
                                        v.format,
                                        v.swz,
                                        im.tex.swizzle(),
                                        im.format
                                    ))
                                )
                            })
                        })
                        .unwrap_or_else(|| "none".into());
                    let filt = g
                        .tables
                        .samp_filters(sid)
                        .map(|(mi, ma)| format!("(min {mi} mag {ma})"))
                        .unwrap_or_default();
                    said.push(format!(
                        "{}{b}=id{tid}/s{sid}{filt} ty{ty}: {what}",
                        if is_img { "img" } else { "tex" }
                    ));
                }
                if is_img {
                    imgs.push((
                        b,
                        vk::DescriptorType::STORAGE_IMAGE,
                        vk::DescriptorImageInfo {
                            sampler: vk::Sampler::null(),
                            image_view: view,
                            image_layout: vk::ImageLayout::GENERAL,
                        },
                    ));
                } else {
                    let s = g.tables.samp_at_cached(sid).unwrap_or_else(|| dummy_sampler(g));
                    imgs.push((
                        b,
                        vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                        vk::DescriptorImageInfo {
                            sampler: s,
                            image_view: view,
                            image_layout: vk::ImageLayout::GENERAL,
                        },
                    ));
                }
            }
            Res::Pool => {}
            Res::MeshDraw => {
                let info = match qs.mesh_rec {
                    Some((buf, off, range)) => vk::DescriptorBufferInfo {
                        buffer: buf,
                        offset: off,
                        range,
                    },
                    None => {
                        crate::log::red_once("a task / mesh shader's draw records are not bound (a draw that is not a mesh draw)");
                        vk::DescriptorBufferInfo {
                            buffer: zero,
                            offset: 0,
                            range: 65536,
                        }
                    }
                };
                bufs.push((b, vk::DescriptorType::STORAGE_BUFFER, info));
            }
        }
    }
    let mut raw_version = None;
    if !raw_bindings.is_empty() {
        let pair = super::gmem::bindings(g, sub);
        raw_version = pair.map(|p| p.token);
        for (binding, word, written) in raw_bindings {
            let info = pair.map(|p| p.descriptors[usize::from(word != 0)])
                .unwrap_or_else(|| missing_storage(g, sub, zero, written));
            bufs.push((binding, vk::DescriptorType::STORAGE_BUFFER, info));
        }
    }
    if cacheable && !cached && only.is_none_or(|c| c & CL_TEX != 0) {
        qs.tpart.borrow_mut()[st] = Some(TexPart {
            module: mkey,
            gen: c2id,
            pools: (tb, sb),
            serial: sub.serial,
            image_gen,
            imgs: imgs.clone(),
        });
    }
    if dumping {
        let k: String = m.key.iter().map(|b| format!("{b:02x}")).collect();
        crate::vklog!(
            "pass dump {}: stage {st} {k}: {}",
            passdump::pass_no(),
            said.join("; ")
        );
    }
    note_set_part(only.is_some(), 1, t_part);
    if t_part.is_some() {
        SET_PARTS[only.is_some() as usize][3].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    if g.d.caps.descbuf {
        let mut sh = qs.shadow.borrow_mut();
        let mut host = set_patch_on().then(|| shadow_slot(&mut sh[st], mkey));
        if let Some(h) = host.as_deref_mut().filter(|_| only.is_none()) {
            h.memory_generation = memory_generation;
        }
        // (segment seeding) what its texture slots were resolved against
        if let Some(h) = host.as_deref_mut().filter(|_| set_seed_on() && only.is_none_or(|c| c & CL_TEX != 0)) {
            h.due = tex_due;
            h.twin = imgs.iter().any(|(_, _, i)| super::image::is_twin_view(i.image_view));
        }
        let (off, evidence) = write_db_set(g, sub, m, &bufs, &imgs, &taddrs, host, only.is_some());
        return (SetRef::Buf(off), evidence, raw_version, memory_generation);
    }
    // the same writes for the same stage layout earlier in this submission: that set is bound again
    let tk = super::perf::fine().then(std::time::Instant::now);
    let mut key: Vec<u8> = Vec::with_capacity(16 + 32 * (bufs.len() + imgs.len() + tbufs.len()));
    key.extend_from_slice(&(st as u64).to_le_bytes());
    for (b, ty, i) in &bufs {
        key.extend_from_slice(&[*b as u8, ty.as_raw() as u8]);
        key.extend_from_slice(&vk::Handle::as_raw(i.buffer).to_le_bytes());
        key.extend_from_slice(&i.offset.to_le_bytes());
        key.extend_from_slice(&i.range.to_le_bytes());
    }
    for (b, ty, i) in &imgs {
        key.extend_from_slice(&[*b as u8, ty.as_raw() as u8]);
        key.extend_from_slice(&vk::Handle::as_raw(i.image_view).to_le_bytes());
        key.extend_from_slice(&vk::Handle::as_raw(i.sampler).to_le_bytes());
    }
    for (b, ty, v) in &tbufs {
        key.extend_from_slice(&[*b as u8, ty.as_raw() as u8]);
        key.extend_from_slice(&vk::Handle::as_raw(*v).to_le_bytes());
    }
    let kh = super::queue::memo_hash(&key);
    let tw = super::perf::fine().then(std::time::Instant::now);
    if let (Some(tk), Some(tw)) = (tk, tw) {
        super::perf::add(super::perf::C::SetKeyNs, (tw - tk).as_nanos() as u64);
    }
    if let Some(&set) = sub.memo_sets.get(&kh) {
        return (SetRef::Set(set), None, raw_version, memory_generation);
    }
    let set = sub.alloc_set(g, g.layout.stage_sets[st]);
    super::perf::inc(super::perf::C::DescSets);
    sub.memo_sets.insert(kh, set);
    let mut writes: Vec<vk::WriteDescriptorSet> = bufs
        .iter()
        .map(|(b, ty, i)| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(*b)
                .descriptor_type(*ty)
                .buffer_info(std::slice::from_ref(i))
        })
        .collect();
    writes.extend(imgs.iter().map(|(b, ty, i)| {
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(*b)
            .descriptor_type(*ty)
            .image_info(std::slice::from_ref(i))
    }));
    writes.extend(tbufs.iter().map(|(b, ty, v)| {
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(*b)
            .descriptor_type(*ty)
            .texel_buffer_view(std::slice::from_ref(v))
    }));
    unsafe { g.dev().update_descriptor_sets(&writes, &[]) };
    if let Some(tw) = tw {
        super::perf::add(super::perf::C::SetWriteNs, tw.elapsed().as_nanos() as u64);
    }
    (SetRef::Set(set), None, raw_version, memory_generation)
}

/// Descriptor buffers: stage set `m` keyed `k` from the module's last set (`Shadow`): (its offset, true) when that set
/// has this very key (written earlier in this submission and chunk: bound again), else that set with the slots of
/// every class that changed (`patch_classes`: uniform buffers, push constants, c0 and the storage buffers read from it,
/// c2 and the textures...) made again by `stage_set`, copied into the current chunk: (its offset, false). None (the
/// whole set is built) when there is no such set of this submission, or a pool changed (before or while patching: the
/// copy's other descriptors are as old as a cached set's). Every slot names what a whole set would: the slots of a
/// class that did not change are made from exactly what they were made from before.
fn patch_set(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    m: &Module,
    k: &SetKey,
    dispatch: [u32; 3],
    base_instance: u32,
) -> Option<(u64, bool)> {
    use std::sync::atomic::Ordering::Acquire;
    let st = m.stage as usize;
    let gen = super::mem::POOL_GEN.load(Acquire);
    let mut sh = qs.shadow.borrow_mut();
    let list = &mut sh[st];
    let seeded = list.iter().all(|s| s.module != k.module) && seed_into(qs, list, st, k, gen);
    let i = list.iter().position(|s| s.module == k.module)?;
    let h = &mut list[i];
    let old = h.key.as_ref()?;
    if !h.valid || h.memory_generation != gen {
        return None;
    }
    // the same set written earlier in this chunk (an older one than the set cache keeps): bound again
    if old == k {
        return Some((h.off, true));
    }
    let mut classes = patch_classes_x(old, k, set_seed_on())?;
    if old.serial != k.serial {
        // a copy of another submission (a seed): its texture slots stand only while no texture's storage was written
        // behind the graphics layer since, and never for a twin view (copied per submission)
        if h.twin {
            return None;
        }
        if h.due != super::image::tex_due() {
            classes |= CL_TEX;
        }
        if seeded {
            super::perf::inc(super::perf::C::SetsSeeded);
        }
    }
    note_patch(classes);
    // the module's copy to the front, unkeyed while it is patched (`stage_set` writes the front one)
    list[..=i].rotate_right(1);
    list[0].key = None;
    drop(sh);
    let (set, _, _, _) = stage_set(g, sub, qs, m, dispatch, base_instance, Some(classes));
    let SetRef::Buf(off) = set else { return None };
    // a resolve made a pool's buffer: the copy's other descriptors may be older than a fresh set's (this one is not
    // used: the whole set is built; the copy stays unkeyed until then)
    if super::mem::POOL_GEN.load(Acquire) != gen {
        return None;
    }
    let mut sh = qs.shadow.borrow_mut();
    // the copy is this whole set, written there (not a patch that could not be made: `write_db_set`)
    let h = sh[st].first_mut().filter(|h| h.module == k.module && h.valid && h.off == off)?;
    h.key = Some(*k);
    h.off = off;
    super::perf::inc(super::perf::C::SetsPatched);
    Some((off, false))
}

/// Segment seeding's copies by stage, one per module, newest first (`QState::seed`): the queue's stage-set copies
/// gathered over its streams (every segment's, at a parallel run's join), shared by the states forked from it.
type Seeds = [Vec<Arc<Shadow>>; 7];

/// Most seeds kept per stage (MKW's race frame: a few hundred modules over all its streams).
const SEEDS: usize = 160;

/// The valid, keyed copies of `lists` as seeds, moved out of them (a segment's state that is dropped).
fn seeds_of(lists: &mut [Vec<Box<Shadow>>; 7]) -> Seeds {
    let keep = |s: &Shadow| s.valid && s.key.is_some() && !s.twin;
    std::array::from_fn(|st| std::mem::take(&mut lists[st]).into_iter().filter(|s| keep(s)).map(Arc::from).collect())
}

/// `newer` (newest first) over `older`: per stage, a module's newest copy first, at most `SEEDS`.
fn seeds_merge(newer: Vec<Seeds>, older: Option<&Seeds>) -> Arc<Seeds> {
    Arc::new(std::array::from_fn(|st| {
        let mut out: Vec<Arc<Shadow>> = Vec::new();
        let mut seen: std::collections::HashSet<(usize, crate::nvn::prog::ShaderKey), super::mem::AddrHash> =
            Default::default();
        for s in newer.iter().map(|n| &n[st]).chain(older.map(|o| &o[st])).flatten() {
            if out.len() >= SEEDS {
                break;
            }
            if seen.insert(s.module) {
                out.push(s.clone());
            }
        }
        out
    }))
}

/// Segment seeding: the module's copy from the seeds (`QState::seed`) put into `list` (the stage's copies, at the
/// front) when it is a valid, keyed whole set of the same pools' generation; whether it was.
fn seed_into(qs: &QState, list: &mut Vec<Box<Shadow>>, st: usize, k: &SetKey, gen: u64) -> bool {
    if !set_seed_on() {
        return false;
    }
    let Some(s) = qs.seed.as_ref().and_then(|seed| seed[st].iter().find(|s| s.module == k.module)) else {
        return false;
    };
    if !(s.valid && s.key.is_some() && s.memory_generation == gen && !s.twin) {
        // (the seed is older than the pools: counted beside the seeded sets)
        super::perf::inc(super::perf::C::SeedsStale);
        return false;
    }
    let s = Box::new((**s).clone());
    if list.len() < SHADOWS {
        list.insert(0, s);
    } else {
        // the least recently written copy goes
        list.pop();
        list.insert(0, s);
    }
    true
}

/// A stage's descriptors: a set (classic) or its offset in the submission's descriptor buffer.
#[derive(Clone, Copy)]
enum SetRef {
    Set(vk::DescriptorSet),
    Buf(u64),
}

/// Descriptor buffers: a stage set written into the submission's current chunk (vkGetDescriptorEXT: a few
/// nanoseconds a descriptor, against ~40 ns for a vkUpdateDescriptorSets write and a set allocation; 2,170 sets of
/// 15 uniform buffers took 0.12 ms against 1.8 ms on this machine's RTX 5090, tests/desc_bench.rs). Every set is
/// written: no key, no hash. With `host` (`set_patch_on`) the set is made in that copy, all of it written (zeros where
/// nothing is bound), then copied into the chunk; the copy is left marked valid (`key` still None). `patch`: the copy
/// is a valid whole set already (`patch_set` checked it; the fill it was made with stays on): only the descriptors
/// given are written over it.
#[allow(clippy::too_many_arguments)]
/// A stage set's offset about to be handed to the GPU (`vkCmdSetDescriptorBufferOffsetsEXT`): the chunk bound now
/// (index, size) must be the chunk the set was written in (`cur`) and hold the whole set (`off` + `size`).
fn db_offset_check(bound: Option<(usize, u64)>, cur: usize, off: u64, size: u64) -> Result<(), String> {
    let Some((b, n)) = bound else {
        return Err(format!("no chunk is bound (the set is at +{off:#x} of chunk {cur})"));
    };
    if b != cur {
        return Err(format!("chunk {b} is bound, the set was written in chunk {cur} at +{off:#x}"));
    }
    if off + size > n {
        return Err(format!("the set at +{off:#x} ({size} bytes) ends past its chunk of {n:#x} bytes"));
    }
    Ok(())
}

fn write_db_set(
    g: &Gpu,
    sub: &mut Sub,
    m: &Module,
    bufs: &[(u32, vk::DescriptorType, vk::DescriptorBufferInfo)],
    imgs: &[(u32, vk::DescriptorType, vk::DescriptorImageInfo)],
    taddrs: &[(u32, vk::DescriptorType, vk::DescriptorAddressInfoEXT)],
    mut host: Option<&mut Shadow>,
    patch: bool,
) -> (u64, Option<Arc<super::lost::bindings::Stage>>) {
    let tw = super::perf::fine().then(std::time::Instant::now);
    let l = &g.layout;
    let p = &g.d.db_props;
    let off = sub.db_alloc(l.db_stage_size);
    let chunk_ptr = sub.db[sub.db_cur].ptr;
    let fill = db_fill_on()
        && ZERO.get().is_some_and(|b| b.addr != 0)
        && SINK.get().is_some_and(|b| b.addr != 0);
    // (never otherwise: a patch's descriptors are only some of the set's; written alone, the copy is marked invalid
    // below and `patch_set` builds the whole set instead)
    let partial = patch;
    let patch = patch && host.as_deref().is_some_and(|h| h.valid) && fill;
    if let Some(h) = host.as_deref_mut().filter(|_| !patch) {
        h.key = None;
        h.valid = false;
        h.nr = 0;
        h.bytes.resize(l.db_stage_size as usize, 0);
    }
    // without the fill the chunk's unbound slots are left as they are: no copy
    let mut host = host.filter(|_| fill);
    // where the set is written: (base pointer, the set's offset from it)
    let (ptr, set_off) = match host.as_deref_mut() {
        Some(h) => (h.bytes.as_mut_ptr() as usize, 0),
        None => (chunk_ptr, off),
    };
    let mut evidence = super::lost::bindings::enabled().then(|| super::lost::bindings::Stage {
        serial: sub.serial,
        chunk: sub.db_cur,
        offset: off,
        stage: m.stage,
        shader: m.key,
        pool_epoch: super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire),
        ranges: Vec::new(),
        omitted: 0,
    });
    let zero = ZERO.get().map(|b| b.addr).unwrap_or(0);
    // Every uniform / storage slot of the set is written: first the slots the shader does not bind (uniform: the zero
    // buffer; storage: the sink), then its own below. Descriptor-buffer memory is reused by later recordings, so a slot
    // left alone still held what an earlier recording wrote there: a storage descriptor naming that recording's staging,
    // freed since, and a GPU access through it lost the device (MKW-LOSS: the canary runs saw MKW's GPU write through
    // such a slot of a vertex shader's set that binds no storage buffer). NXGFX_DB_FILL=0 leaves them (diagnosis).
    let sink = SINK.get().map(|b| b.addr).unwrap_or(0);
    if fill && zero != 0 && sink != 0 && !patch {
        static T: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let t = T.get_or_init(|| {
            let mut v = vec![0u8; l.db_stage_size as usize];
            for b in 0..64u32 {
                let ty = super::layout::stage_binding_type(b);
                let ai = vk::DescriptorAddressInfoEXT::default().address(db_fill_target(ty, zero, sink)).range(65536);
                let gi = if ty == vk::DescriptorType::UNIFORM_BUFFER {
                    vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_uniform_buffer: &ai })
                } else {
                    vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_storage_buffer: &ai })
                };
                let size = super::device::desc_size(p, ty);
                unsafe { super::tables::put_descriptor(&g.d, v.as_mut_ptr() as usize, l.db_stage_off[b as usize], &gi, size) };
            }
            v
        });
        if host.is_some() {
            // the host copy whole: the filled buffer slots, zeros elsewhere (it is copied into the chunk whole)
            unsafe { core::ptr::copy_nonoverlapping(t.as_ptr(), ptr as *mut u8, t.len()) };
        } else {
            // the buffer slots' span, each slot written whole
            let (start, end) = db_fill_span(&l.db_stage_off, |b| super::device::desc_size(p, super::layout::stage_binding_type(b)));
            unsafe { core::ptr::copy_nonoverlapping(t.as_ptr().add(start), (ptr + set_off as usize + start) as *mut u8, end - start) };
        }
    }
    // the distinct buffers' addresses (a set names a few: a staging chunk, the zero buffer, some pools)
    let mut seen: [(vk::Buffer, u64); 8] = [(vk::Buffer::null(), 0); 8];
    let mut ns = 0;
    // the loss ring's record of this set (fixed size, no allocation)
    let mut ring = [(0u32, 0i32, 0u64, 0u64, 0u64); super::lost::ring::MAXB];
    let mut nr = 0;
    for (b, ty, info) in bufs {
        stale_check(sub, info.buffer, "a descriptor");
        let base = match seen[..ns].iter().find(|x| x.0 == info.buffer) {
            Some(x) => x.1,
            None => {
                let a = sub
                    .addr_of(info.buffer)
                    .or_else(|| (ZERO.get().map(|z| z.buf) == Some(info.buffer)).then_some(zero))
                    .or_else(|| super::mem::buffer_address(info.buffer))
                    .unwrap_or(0);
                if ns < seen.len() {
                    seen[ns] = (info.buffer, a);
                    ns += 1;
                }
                a
            }
        };
        if base == 0 {
            crate::log::red_once(
                "descriptor buffers: a buffer bound to a shader has no device address: zeros bound",
            );
        }
        let (a, range) = if base != 0 {
            (base + info.offset, info.range)
        } else {
            (zero, 65536)
        };
        let rec = (*b, ty.as_raw(), a, range, vk::Handle::as_raw(info.buffer));
        if patch {
            // the copy's record of the set: this slot's entry replaced
            if let Some(h) = host.as_deref_mut() {
                if let Some(e) = h.ring[..h.nr].iter_mut().find(|e| e.0 == *b) {
                    *e = rec;
                }
            }
        } else if nr < ring.len() {
            ring[nr] = rec;
            nr += 1;
        }
        if let Some(e) = evidence.as_mut() {
            let buffer = if base != 0 {
                info.buffer
            } else {
                ZERO.get().unwrap().buf
            };
            let handle = vk::Handle::as_raw(buffer);
            e.push(super::lost::bindings::Range {
                binding: *b,
                kind: ty.as_raw(),
                buffer: handle,
                offset: if base != 0 { info.offset } else { 0 },
                address: a,
                size: range,
                binding_id: super::lost::binding_id(handle, a),
                owned: sub.owns(buffer),
            });
        }
        super::lost::note_use(
            a,
            range,
            if *ty == vk::DescriptorType::UNIFORM_BUFFER {
                "a uniform buffer descriptor"
            } else {
                "a storage buffer descriptor"
            },
        );
        let ai = vk::DescriptorAddressInfoEXT::default()
            .address(a)
            .range(range);
        let (gi, size) = if *ty == vk::DescriptorType::UNIFORM_BUFFER {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_uniform_buffer: &ai,
                    }),
                super::device::desc_size(p, vk::DescriptorType::UNIFORM_BUFFER),
            )
        } else {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_storage_buffer: &ai,
                    }),
                super::device::desc_size(p, vk::DescriptorType::STORAGE_BUFFER),
            )
        };
        unsafe {
            super::tables::put_descriptor(&g.d, ptr, set_off + l.db_stage_off[*b as usize], &gi, size)
        };
    }
    for (b, ty, info) in imgs {
        let (gi, size) = if *ty == vk::DescriptorType::COMBINED_IMAGE_SAMPLER {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_combined_image_sampler: info,
                    }),
                p.combined_image_sampler_descriptor_size,
            )
        } else {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_storage_image: info,
                    }),
                p.storage_image_descriptor_size,
            )
        };
        unsafe {
            super::tables::put_descriptor(&g.d, ptr, set_off + l.db_stage_off[*b as usize], &gi, size)
        };
    }
    for (b, ty, ai) in taddrs {
        if let Some(e) = evidence.as_mut() {
            e.push(super::lost::bindings::Range {
                binding: *b,
                kind: ty.as_raw(),
                buffer: 0,
                offset: 0,
                address: ai.address,
                size: ai.range,
                binding_id: None,
                owned: false,
            });
        }
        super::lost::note_use(ai.address, ai.range, "a texel buffer descriptor");
        let (gi, size) = if *ty == vk::DescriptorType::UNIFORM_TEXEL_BUFFER {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_uniform_texel_buffer: ai,
                    }),
                super::device::desc_size(p, vk::DescriptorType::UNIFORM_TEXEL_BUFFER),
            )
        } else {
            (
                vk::DescriptorGetInfoEXT::default()
                    .ty(*ty)
                    .data(vk::DescriptorDataEXT {
                        p_storage_texel_buffer: ai,
                    }),
                super::device::desc_size(p, vk::DescriptorType::STORAGE_TEXEL_BUFFER),
            )
        };
        unsafe {
            super::tables::put_descriptor(&g.d, ptr, set_off + l.db_stage_off[*b as usize], &gi, size)
        };
    }
    let mut noted = (ring, nr);
    if let Some(h) = host {
        // the set made in the host copy goes into the chunk in one copy
        let tc = tw.map(|_| std::time::Instant::now());
        unsafe {
            core::ptr::copy_nonoverlapping(h.bytes.as_ptr(), (chunk_ptr + off as usize) as *mut u8, h.bytes.len())
        };
        note_set_part(partial, 2, tc);
        if !patch {
            h.ring = ring;
            h.nr = nr;
        }
        noted = (h.ring, h.nr);
        // a whole set (written whole, or a patch over a whole set) where it was written; a patch that could not be
        // made is not one
        h.valid = patch || !partial;
        h.off = off;
    }
    super::perf::inc(super::perf::C::DescSets);
    if m.mesh != 0 || m.stage == 1 {
        super::lost::ring::note_set(sub.serial, sub.db_cur, sub.db[sub.db_cur].addr, off, m.stage, m.key, &noted.0[..noted.1]);
    }
    if db_poison_on() {
        sub.db_log.push((sub.db_cur, off, m.stage));
        if let Some(k) = db_canary(g) {
            let slots = bufs.iter().filter(|x| (32..64).contains(&x.0)).fold(0u32, |a, x| a | 1 << (x.0 - 32));
            k.note_write(sub.db[sub.db_cur].addr, off, sub.serial, m.key, m.stage, slots);
        }
    }
    if let Some(tw) = tw {
        super::perf::add(super::perf::C::SetWriteNs, tw.elapsed().as_nanos() as u64);
    }
    (off, evidence.map(Arc::new))
}

fn pool_bases(qs: &QState) -> (i32, i32) {
    let tb = if qs.tex_pool != 0 {
        crate::nvn::pool::dpool_base_of(qs.tex_pool as *const dpool_t, true)
    } else {
        0
    };
    let sb = if qs.samp_pool != 0 {
        crate::nvn::pool::dpool_base_of(qs.samp_pool as *const dpool_t, false)
    } else {
        0
    };
    (tb, sb)
}

fn push_constants(g: &Gpu, sub: &Sub, qs: &QState, flipped: bool) {
    let (tb, sb) = pool_bases(qs);
    // 16: the alpha test's function and reference (shaders::link::ALPHA_PUSH_OFFSET)
    let pc: [u32; 6] = [
        tb as u32,
        sb as u32,
        flipped as u32,
        qs.mesh_stride,
        qs.color.alpha_func(),
        qs.alpha_ref.to_bits(),
    ];
    let bytes = unsafe { core::slice::from_raw_parts(pc.as_ptr() as *const u8, 24) };
    unsafe {
        g.dev()
            .cmd_push_constants(sub.main, g.layout.pipeline, g.layout.push_stages, 0, bytes)
    };
}

/// `NXGFX_DB_POISON=1` (diagnosis, MKW-LOSS): when a submission is recycled, the stage sets its descriptor buffer held
/// are overwritten with uniform / storage descriptors naming an address nothing is mapped at (0x7f00_0000_0000 + 64 KB
/// a binding). A later submission that reads a descriptor it did not write then faults at that address, at once,
/// instead of reading the previous submission's (stale) descriptors.
pub(crate) fn db_poison_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_DB_POISON").as_deref() == Ok("1"))
}

pub(crate) const DB_POISON: u64 = 0x7f00_0000_0000;

fn db_fill_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| db_fill_wanted(std::env::var("NXGFX_DB_FILL").ok().as_deref()))
}

/// Every stage set's buffer slots are written unless `NXGFX_DB_FILL=0`.
fn db_fill_wanted(v: Option<&str>) -> bool {
    v != Some("0")
}

/// The address an unbound buffer slot of type `ty` names: uniform slots the zero buffer (read-only), storage slots
/// the sink (never the zero buffer: a write through it would change what every unbound uniform reads).
fn db_fill_target(ty: vk::DescriptorType, zero: u64, sink: u64) -> u64 {
    if ty == vk::DescriptorType::UNIFORM_BUFFER {
        zero
    } else {
        sink
    }
}

/// The byte span of a stage set that holds its 64 buffer slots (`off[b]` the slot's offset, `size(b)` its descriptor
/// size): what the fill copies.
fn db_fill_span(off: &[u64], size: impl Fn(u32) -> usize) -> (usize, usize) {
    let start = off[..64].iter().copied().min().unwrap_or(0) as usize;
    let end = (0..64u32).map(|b| off[b as usize] as usize + size(b)).max().unwrap_or(start);
    (start, end.max(start))
}

#[cfg(test)]
mod set_patch_tests {
    use super::*;

    /// NVN2 compute reads the dispatch size at c0 + 0x4 (Ocarina of Time's sky irradiance pass divided by the
    /// sample count it makes of words 1 and 2); NVN1 at 0x200 only, its words 1..3 stay 0.
    #[test]
    fn nvn2_compute_reads_the_dispatch_size_at_0x4() {
        let word = |v: &[u8], o: usize| u32::from_le_bytes(v[o..o + 4].try_into().unwrap());
        let mut v = vec![0u8; DRV_SIZE];
        put_dispatch(&mut v, [8, 8, 1], true);
        assert_eq!([word(&v, 4), word(&v, 8), word(&v, 12)], [8, 8, 1]);
        assert_eq!([word(&v, 0x200), word(&v, 0x204), word(&v, 0x208)], [8, 8, 1]);
        assert_eq!(word(&v, 0), 0);
        assert_eq!(word(&v, 0x10), 0, "NVN2's per-shader layout from 0x10 is left alone");
        let mut v1 = vec![0u8; DRV_SIZE];
        put_dispatch(&mut v1, [8, 8, 1], false);
        assert_eq!([word(&v1, 4), word(&v1, 8), word(&v1, 12)], [0, 0, 0]);
        assert_eq!(word(&v1, 0x200), 8);
        // a compute set that binds c0 itself depends on the dispatch words
        let mut cs = module(vec![(1, Res::Cbuf { bank: 0 })]);
        cs.stage = 5;
        assert!(reads_draw_words(&cs));
    }

    /// An indirect dispatch copies its record into its own c0 where the shader reads the group counts: 0x200, and
    /// 0x4 for NVN2; only while `dispatch_guest` marks it, only for the compute set that binds c0, and that set is
    /// never taken from (or put in) the set cache.
    #[test]
    fn indirect_dispatch_copies_its_record_into_a_private_c0() {
        let c = indirect_c0_copies(0x40, 0x1000, true);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].src_offset, c[0].dst_offset, c[0].size), (0x40, 0x1200, 12));
        assert_eq!((c[1].src_offset, c[1].dst_offset, c[1].size), (0x40, 0x1004, 12));
        let c1 = indirect_c0_copies(0x40, 0x1000, false);
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].dst_offset, 0x1200);
        assert!(!private_c0(5, true), "a direct dispatch shares c0");
        INDIRECT_C0.with(|c| c.set((true, None)));
        assert!(private_c0(5, true));
        assert!(!private_c0(5, false), "a set that does not bind c0 cannot read the counts");
        assert!(!private_c0(0, true), "graphics stages are not dispatches");
        INDIRECT_C0.with(|c| c.set((false, None)));
    }

    /// NVN2 push-constant banks c24..c29 resolve to the pushed bytes (c24 the stage's group, c25.. the graphics
    /// group's blocks), a pushed storage buffer address carries no size, an NVN2 handle decodes to its address (NVN's
    /// words stay as they are), and such a set is keyed and patched by the push constants. Before: 0 for all of them.
    #[test]
    fn pushed_buffer_addresses_and_handles_resolve() {
        let mut qs = QState::new(false);
        qs.push[1][0x10..0x18].copy_from_slice(&0x8000_1000u64.to_le_bytes());
        qs.push[1][0x18..0x1c].copy_from_slice(&0x40u32.to_le_bytes());
        qs.push[0][0x10..0x14].copy_from_slice(&7u32.to_le_bytes());
        qs.push[0][0x208..0x20c].copy_from_slice(&9u32.to_le_bytes());
        let mut cs = module(vec![(32, Res::Sbuf { cb_slot: 24, cb_off: 0x10, written: true })]);
        cs.stage = 5;
        let gs = module(vec![]);
        let (c0, c2) = (vec![0u8; DRV_SIZE], vec![0u8; DRV_SIZE]);
        assert_eq!(bank_word(&qs, 5, &cs, &c0, &c2, 24, 4), 0x8000_1000, "compute reads group 1");
        assert_eq!(bank_word(&qs, 0, &gs, &c0, &c2, 24, 4), 7, "graphics reads group 0");
        assert_eq!(bank_word(&qs, 1, &gs, &c0, &c2, 26, 2), 9, "c26 is block 2 of group 0");
        assert_eq!(bank_word(&qs, 1, &gs, &c0, &c2, 26, 0x40), 0, "past the block");
        assert_eq!(bank_u64(&qs, 5, &cs, &c0, &c2, 24, 0x10), (0x8000_1000, 0), "pushed: no size");
        let h = crate::nvn::device::ucb_handle(0x8000_1000, 0x40);
        assert_eq!(decode_record_addr(h, true), (0x8000_1000, true));
        assert_eq!(decode_record_addr(h, false), (h, false), "NVN has no bindless handles");
        assert_eq!(decode_record_addr(0x8000_1000, true), (0x8000_1000, false));
        let d = set_deps(&cs).unwrap();
        assert!(d.push && !d.c0, "keyed by the push constants");
        assert_eq!(res_class(&Res::Sbuf { cb_slot: 27, cb_off: 0, written: false }), CL_PUSH | CL_SUBMIT);
    }

    /// NVN2 compute's uniform table in c0 holds hardware handles (size kept at +8); NVN's the address.
    #[test]
    fn nvn2_compute_uniform_table_holds_handles() {
        let word64 = |v: &[u8], o: usize| u64::from_le_bytes(v[o..o + 8].try_into().unwrap());
        let mut ubo = [(0u64, 0u64); 16];
        ubo[7] = (0x8300_1000, 144);
        let mut v = vec![0u8; DRV_SIZE];
        put_cs_ubos(&mut v, &ubo, true);
        assert_eq!(word64(&v, 0x280), crate::nvn::device::ucb_handle(0x8300_1000, 144));
        assert_eq!(u32::from_le_bytes(v[0x288..0x28c].try_into().unwrap()), 144);
        assert_eq!(word64(&v, 0x210), 0, "an unbound slot stays 0");
        let mut v1 = vec![0u8; DRV_SIZE];
        put_cs_ubos(&mut v1, &ubo, false);
        assert_eq!(word64(&v1, 0x280), 0x8300_1000, "Link's Awakening reads the address at 0x280");
    }

    /// A set reading a storage buffer's address from a uniform buffer's memory is keyed by the inline updates since:
    /// an UPDATE_UB that rewrites the address under the same binding gives a new key, and a patch remakes those
    /// slots. Before, the key held the binding only and the set with the old address was bound again (audit of
    /// 78c7f82, MEDIUM 1). A set that only binds the uniform buffer keeps its key.
    #[test]
    fn inline_updates_renew_sets_reading_addresses_from_uniform_memory() {
        let mut qs = QState::new(false);
        let reads = module(vec![
            (0, Res::Cbuf { bank: 3 }),
            (32, Res::Sbuf { cb_slot: 5, cb_off: 0x38, written: false }),
        ]);
        let binds = module(vec![(0, Res::Cbuf { bank: 5 })]);
        let (dr, db) = (set_deps(&reads).unwrap(), set_deps(&binds).unwrap());
        assert_eq!((dr.ubo, dr.ubo_read), (0b101, 0b100));
        assert_eq!(db.ubo_read, 0);
        let before = ub_read_key(&qs, &dr);
        assert_eq!(ub_read_key(&qs, &dr), before, "no update: the same key");
        qs.ugen = new_bgen(); // UPDATE_UB
        let after = ub_read_key(&qs, &dr);
        assert_ne!(before, after);
        assert_eq!(after.1, 0b100);
        assert_eq!(ub_read_key(&qs, &db), (0, 0), "a bound uniform buffer is the same descriptor after an update");
        let (mut old, mut new) = (key(), key());
        old.ugen = before;
        new.ugen = after;
        assert!(old != new, "the set cache misses");
        assert_eq!(patch_classes(&old, &new), Some(0b100), "the c5 slots are made again");
    }

    /// A decoded NVN2 handle's size is its own field ((v >> 45) * 16), not the record's size word nor 0 (1 MB to the
    /// pool end); a pushed plain address has none; NVN2 compute's uniform table rows (c0 0x210 + 16 r) are decoded as
    /// handles always, so a handle of size 0 (no bit at 45 or above) is not read as the address `a >> 4`.
    #[test]
    fn handle_records_keep_their_size_and_the_compute_table_always_decodes() {
        use crate::nvn::device::ucb_handle;
        let no_size_word = || -> u64 { panic!("a handle or a pushed address has no size word") };
        let big = ucb_handle(0x8000_0000, 3 << 20);
        assert_eq!(record_addr_size(big, true, 0, 26, 0x10, no_size_word), (0x8000_0000, 3 << 20), "3 MB, not 1 MB");
        // the saturated size field means "8 MB or more": no known size, bound to the pool end like size 0
        let huge = ucb_handle(0x8000_0000, 100 << 20);
        assert_eq!(record_addr_size(huge, true, 0, 26, 0x10, no_size_word), (0x8000_0000, 0), "saturated");
        assert_eq!(handle_bound(0x8000_0000, 0x40), 0x40, "no pool known: the handle's size");
        let small = ucb_handle(0x8000_1000, 0x40);
        assert_eq!(record_addr_size(small, true, 5, 24, 0x10, no_size_word), (0x8000_1000, 0x40));
        assert_eq!(record_addr_size(0x8000_1000, true, 5, 24, 0x10, no_size_word), (0x8000_1000, 0), "pushed: no size");
        assert_eq!(record_addr_size(0x8000_1000, true, 0, 5, 0x40, || 0x80), (0x8000_1000, 0x80), "a plain record");
        assert_eq!(record_addr_size(small, false, 0, 5, 0x40, || 0x80), (small, 0x80), "NVN: no handles");
        // compute's uniform table: a size-0 handle is still a handle
        let zero = ucb_handle(0x8300_1000, 0);
        assert_eq!(zero, 0x8300_1000 >> 4, "no bit at 45 or above");
        assert_eq!(record_addr_size(zero, true, 5, 0, 0x280, no_size_word), (0x8300_1000, 0));
        assert_eq!(record_addr_size(ucb_handle(0x8300_1000, 144), true, 5, 0, 0x210, no_size_word), (0x8300_1000, 144));
        // outside the table, a graphics stage, or NVN: as before
        assert_eq!(record_addr_size(zero, true, 5, 0, 0x310, || 4), (zero, 4));
        assert_eq!(record_addr_size(zero, true, 0, 0, 0x280, || 4), (zero, 4));
        assert_eq!(record_addr_size(0x8300_1000, false, 5, 0, 0x280, || 4), (0x8300_1000, 4));
    }

    /// A storage binding in a sparse pool is held to the mapped, contiguous run from its address (PRAGMATA / RE4: a
    /// 0xc0000-byte run at the base of a much larger sparse pool, bound with size 0 = 1 MB, failed to resolve and the
    /// whole binding fell to the zero buffer); outside sparse pools, or at an unmapped page, the size is kept.
    #[test]
    fn sparse_storage_bindings_cover_the_mapped_run() {
        use crate::nvn::obj::pool_t;
        use crate::nvn::types::mem_flags;
        use crate::nvn::vpool;
        let pool = |size: u64, mem: *mut u8, flags: u32| pool_t {
            magic: 0,
            flags,
            mem,
            size,
            vp: core::ptr::null_mut(),
            vmode: 0,
            serial: 0,
        };
        let mut phys = vec![0u8; 0xc0000];
        let ph = pool(0xc0000, phys.as_mut_ptr(), 0);
        let mut s = pool(0x400000, core::ptr::null_mut(), mem_flags::VIRTUAL);
        s.mem = vpool::initialize(&mut s) as *mut u8;
        let base = s.mem as u64;
        let rq = vpool::MapReq { phys: &ph, poff: 0, voff: 0, size: 0xc0000, storage_class: 0, pad: 0 };
        assert!(vpool::map(&mut s, &[rq]));
        assert_eq!(vpool::translate(base, 1 << 20), None, "1 MB does not resolve: the old binding");
        assert_eq!(sparse_bound(base, 1 << 20), 0xc0000);
        assert_eq!(vpool::translate(base, sparse_bound(base, 1 << 20)), Some(phys.as_ptr() as u64));
        assert_eq!(sparse_bound(base + 0x1000, 0x100), 0x100, "inside the run: kept");
        assert_eq!(sparse_bound(base + 0x100000, 0x100), 0x100, "an unmapped page: kept (no binding)");
        assert_eq!(sparse_bound(0x10, 0x100), 0x100, "not sparse");
        vpool::finalize(&mut s);
    }

    /// A two-word handle (kind 1) is both words ORed: the sampler's word may come first (UE5.4 on the Switch 2),
    /// where the first word alone named texture 0. One-word handles read their word.
    #[test]
    fn two_word_texture_handles_or_both_words() {
        let qs = QState::new(false);
        let m = module(vec![]);
        let c0 = vec![0u8; DRV_SIZE];
        let mut c2 = vec![0u8; DRV_SIZE];
        c2[0x20..0x24].copy_from_slice(&(5u32 << 20).to_le_bytes());
        c2[0x28..0x2c].copy_from_slice(&0x123u32.to_le_bytes());
        let two = 1 << 28 | (0x28 / 4) << 14 | 0x20 / 4;
        assert_eq!(handle_word(&qs, 0, &m, &c0, &c2, -1, two), 0x123 | 5 << 20);
        assert_eq!(handle_word(&qs, 0, &m, &c0, &c2, -1, 0x28 / 4), 0x123);
        assert_eq!(handle_word(&qs, 0, &m, &c0, &c2, -1, 0x20 / 4), 5 << 20);
    }

    /// A handle read from a uniform bank on the CPU sees the inline updates queued over it in this submission, in
    /// order, byte by byte (nxnative `ubo_read`); before, it read the memory the GPU had not updated yet.
    #[test]
    fn uniform_reads_see_this_submissions_inline_updates() {
        let mut mem = vec![0u8; 64];
        mem[8..12].copy_from_slice(&0x11u32.to_le_bytes());
        let a = mem.as_ptr() as u64;
        let mut qs = QState::new(false);
        qs.ubo[0][0] = (a, 64);
        let m = module(vec![]);
        let (c0, c2) = (vec![0u8; DRV_SIZE], vec![0u8; DRV_SIZE]);
        assert_eq!(bank_word(&qs, 0, &m, &c0, &c2, 3, 2), 0x11);
        qs.ub_upd.push(a + 8, &0x22u32.to_le_bytes());
        assert_eq!(bank_word(&qs, 0, &m, &c0, &c2, 3, 2), 0x22);
        qs.ub_upd.push(a + 10, &[0x33]);
        assert_eq!(bank_word(&qs, 0, &m, &c0, &c2, 3, 2), 0x33_0022, "the later update wins its byte");
        assert_eq!(bank_word(&qs, 0, &m, &c0, &c2, 3, 3), 0, "a word no update covers");
        qs.ub_upd.clear();
        assert_eq!(bank_word(&qs, 0, &m, &c0, &c2, 3, 2), 0x11, "the next submission reads memory");
        drop(mem);
    }

    /// A uniform binding gives the GPU its size rounded up to 256 (both drivers), within its pool and the cap.
    #[test]
    fn uniform_bindings_round_up_to_256() {
        assert_eq!(ub_bound(16, 1 << 20, 65536), 256);
        assert_eq!(ub_bound(464, 1 << 20, 65536), 512);
        assert_eq!(ub_bound(512, 1 << 20, 65536), 512);
        assert_eq!(ub_bound(144, 200, 65536), 200, "the pool ends first");
        assert_eq!(ub_bound(144, 100, 65536), 144, "a binding past its pool keeps its size");
        assert_eq!(ub_bound(65500, 1 << 20, 65536), 65536);
        assert_eq!(ub_bound(16, 0, 65536), 16, "no pool known");
    }

    fn module(res: Vec<(u32, Res)>) -> Module {
        Module {
            key: [1; 8],
            stage: 0,
            module: vk::ShaderModule::null(),
            entry: std::ffi::CString::default(),
            res,
            uses_pool: false,
            inputs: Vec::new(),
            c1: None,
            id: 0,
            omap: None,
            mesh: 0,
            xfb: None,
            words: Vec::new(),
            per_primitive: Vec::new(),
            facts: Default::default(),
        }
    }

    fn key() -> SetKey {
        SetKey {
            module: (16, [1; 8]),
            bgen: [3, 4],
            ubo: [(0, 0); 16],
            pgen: 5,
            ugen: (0, 0),
            inl: 0,
            extent: (64, 64),
            pools: (0, 0),
            dispatch: [0; 3],
            base_instance: 0,
            serial: 9,
            image_gen: 2,
            chunk: 0,
            mesh: (0, 0, 0),
        }
    }

    /// A set depends on the banks, uniform buffers and push constants its shader binds, nothing else: a uniform
    /// buffer it does not bind (MKW: new ones at nearly every draw) leaves its key as it was.
    #[test]
    fn the_key_covers_only_what_the_set_reads() {
        let m = module(vec![
            (0, Res::Cbuf { bank: 3 }),
            (1, Res::Cbuf { bank: 25 }),
            (32, Res::Sbuf { cb_slot: 0, cb_off: 0x110, written: false }),
            (33, Res::Sbuf { cb_slot: 5, cb_off: 0x40, written: true }),
            (64, Res::Tex { handle: 1, cbuf_slot: 2, ty: 1 }),
        ]);
        let d = set_deps(&m).unwrap();
        assert_eq!(
            d,
            SetDeps { c0: true, c2: true, ubo: 0b101, ubo_read: 0b100, push: true, support: false, draw: false }
        );
        let only_c3 = set_deps(&module(vec![(0, Res::Cbuf { bank: 3 }), (1, Res::Support)])).unwrap();
        assert_eq!(
            only_c3,
            SetDeps { c0: false, c2: false, ubo: 1, ubo_read: 0, push: false, support: true, draw: false }
        );
        // texture handles read from a uniform buffer (bindless): no key
        assert!(set_deps(&module(vec![(64, Res::Tex { handle: 1, cbuf_slot: 3, ty: 1 })])).is_none());
        let mut ubo = [(0x1000u64, 0x100u64); 16];
        ubo[7] = (0x9000, 0x40);
        let a = masked_ubos(&ubo, only_c3.ubo);
        ubo[7] = (0xa000, 0x40);
        assert_eq!(a, masked_ubos(&ubo, only_c3.ubo), "an unbound uniform buffer does not change the key");
        ubo[0] = (0xb000, 0x100);
        assert_ne!(a, masked_ubos(&ubo, only_c3.ubo), "a bound one does");
    }

    /// The base instance (graphics, c0 + 0x644) and the dispatch size (compute, c0 + 0x200..0x20c) are in the key only
    /// of a set that binds c0 or reads a record over those words: a set reading other storage records from c0 is the
    /// same set for every base instance (MKW: a new base instance at most draws remade its storage buffers).
    #[test]
    fn draw_words_count_only_for_sets_that_read_them() {
        let records = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x510, written: false })]);
        assert!(!reads_draw_words(&records));
        assert!(!set_deps(&records).unwrap().draw);
        let bound = module(vec![(0, Res::Cbuf { bank: 0 })]);
        assert!(reads_draw_words(&bound) && set_deps(&bound).unwrap().draw);
        // a record whose 12 bytes reach the base instance word, from either side
        for off in [0x639, 0x640, 0x644, 0x647] {
            let m = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: off, written: false })]);
            assert!(reads_draw_words(&m), "record at {off:#x}");
        }
        let past = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x648, written: false })]);
        assert!(!reads_draw_words(&past));
        let below = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x638, written: false })]);
        assert!(!reads_draw_words(&below));
        // compute: the dispatch size
        let mut cs = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x1f8, written: false })]);
        cs.stage = 5;
        assert!(reads_draw_words(&cs));
        cs.res = vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x310, written: false })];
        assert!(!reads_draw_words(&cs));
        // a handle read from c0
        let tex = module(vec![(64, Res::Tex { handle: 1, cbuf_slot: 0, ty: 1 })]);
        assert!(reads_draw_words(&tex));
        // another bank's record at the same offset is not c0
        let other = module(vec![(32, Res::Sbuf { cb_slot: 3, cb_off: 0x644, written: false })]);
        assert!(!reads_draw_words(&other));
    }

    /// A module's facts, read once, are what the bindings say (the same answers as asking each time).
    #[test]
    fn module_facts_match_its_bindings() {
        let raw = super::super::gmem::CB_SLOT;
        let cases = [
            module(vec![(0, Res::Cbuf { bank: 0 }), (64, Res::Tex { handle: 1, cbuf_slot: 2, ty: 1 })]),
            module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x110, written: true }), (1, Res::Support)]),
            module(vec![(64, Res::Tex { handle: 1, cbuf_slot: 3, ty: 1 })]),
            module(vec![(64, Res::Tex { handle: 1, cbuf_slot: 2, ty: 2 })]),
            module(vec![(32, Res::Sbuf { cb_slot: raw, cb_off: 0, written: false })]),
        ];
        for m in &cases {
            let f = facts(m);
            assert_eq!(f.deps, set_deps(m));
            assert_eq!(f.need, bank_needs(m));
            assert_eq!(f.draw, reads_draw_words(m));
            assert!(std::ptr::eq(f, facts(m)), "read once");
        }
        assert!(facts(&cases[0]).tex_cacheable && facts(&cases[0]).draw && !facts(&cases[0]).raw);
        assert!(!facts(&cases[2]).tex_cacheable, "handles from a uniform buffer");
        assert!(!facts(&cases[3]).tex_cacheable, "a buffer texture");
        assert!(facts(&cases[4]).raw);
    }

    /// One host copy per module, newest first; a new module past `SHADOWS` takes the least recently written one's
    /// place, unkeyed until its set is written (a stale copy is never patched for another module).
    #[test]
    fn host_copies_are_kept_per_module_newest_first() {
        let mut list = Vec::new();
        for i in 0..SHADOWS {
            let s = shadow_slot(&mut list, (i, [0; 8]));
            s.key = Some(key());
            s.valid = true;
        }
        assert_eq!(list.len(), SHADOWS);
        assert_eq!(list[0].module.0, SHADOWS - 1);
        shadow_slot(&mut list, (2, [0; 8]));
        assert_eq!(list[0].module.0, 2, "written again: newest");
        assert!(list[0].key.is_some(), "its copy is kept for the writer to replace");
        let s = shadow_slot(&mut list, (SHADOWS + 100, [0; 8]));
        assert_eq!(s.module.0, SHADOWS + 100);
        assert!(s.key.is_none() && !s.valid, "another module's copy is not this module's set");
        assert_eq!(list.len(), SHADOWS);
        assert!(list.iter().all(|s| s.module.0 != 0), "module 0 was the least recently written");
        assert_eq!(list.iter().filter(|s| s.module.0 == 2).count(), 1);
    }

    /// A bank is built when the set reads it (storage addresses, texture handles) and staged only when the set binds
    /// it; a set that does neither leaves it alone (its base instance changed at most of MKW's draws).
    #[test]
    fn banks_are_built_and_staged_only_for_sets_that_use_them() {
        let none = module(vec![(0, Res::Cbuf { bank: 3 }), (1, Res::Support)]);
        assert_eq!(bank_needs(&none), [(false, false); 2]);
        let sbuf = module(vec![(32, Res::Sbuf { cb_slot: 0, cb_off: 0x110, written: false })]);
        assert_eq!(bank_needs(&sbuf), [(true, false), (false, false)]);
        let tex = module(vec![(64, Res::Tex { handle: 1, cbuf_slot: -1, ty: 1 })]);
        assert_eq!(bank_needs(&tex), [(false, false), (true, false)]);
        let bound = module(vec![(0, Res::Cbuf { bank: 0 }), (1, Res::Cbuf { bank: 2 })]);
        assert_eq!(bank_needs(&bound), [(false, true), (false, true)]);
        let raw = module(vec![(32, Res::Sbuf { cb_slot: super::super::gmem::CB_SLOT, cb_off: 0, written: false })]);
        assert_eq!(bank_needs(&raw), [(false, false); 2]);
    }

    /// A patch makes again every slot whose class changed between the module's last key and this one: each key field
    /// names the classes made from it, and a slot's class covers everything its descriptor is made from (a storage
    /// buffer whose address is read from c0, c2 or a uniform buffer is in that bank's class). Another module's or
    /// another submission's set is never patched (staging is per submission).
    #[test]
    fn a_patch_remakes_every_slot_whose_inputs_changed() {
        let old = key();
        let mut new = key();
        new.ubo[0] = (0x2000, 0x100);
        new.pgen = 6;
        new.chunk = 3;
        assert_eq!(patch_classes(&old, &new), Some(0b1 | CL_PUSH));
        let mut same = key();
        same.chunk = 1;
        assert_eq!(patch_classes(&old, &same), Some(0), "only the place differs");
        let cases: [(fn(&mut SetKey), u32); 10] = [
            // an inline update since: the storage buffers whose address is read from c5's memory
            (|k| k.ugen = (7, 0b100), 0b100),
            (|k| k.bgen[0] += 1, CL_C0),
            (|k| k.base_instance += 1, CL_C0),
            (|k| k.dispatch[0] += 1, CL_C0),
            (|k| k.bgen[1] += 1, CL_C2 | CL_TEX),
            (|k| k.image_gen += 1, CL_TEX),
            (|k| k.pools.1 += 1, CL_TEX),
            (|k| k.extent.0 += 1, CL_SUPPORT),
            (|k| k.mesh.1 += 1, CL_MESH),
            (|k| k.ubo[5] = (0x40, 0x10), 1 << 5),
        ];
        for (change, classes) in cases {
            let mut k = key();
            change(&mut k);
            assert_eq!(patch_classes(&old, &k), Some(classes));
        }
        for change in [|k: &mut SetKey| k.serial += 1, |k: &mut SetKey| k.module.0 += 1] {
            let mut k = key();
            change(&mut k);
            assert_eq!(patch_classes(&old, &k), None);
        }
        // the slots each class makes again (`CL_SUBMIT`: also every slot with a per-submission effect)
        assert_eq!(res_class(&Res::Cbuf { bank: 3 }), 1);
        assert_eq!(res_class(&Res::Cbuf { bank: 18 }), 1 << 15);
        assert_eq!(res_class(&Res::Cbuf { bank: 27 }), CL_PUSH | CL_SUBMIT);
        assert_eq!(res_class(&Res::Cbuf { bank: 0 }), CL_C0 | CL_SUBMIT);
        assert_eq!(res_class(&Res::Cbuf { bank: 2 }), CL_C2 | CL_SUBMIT);
        assert_eq!(res_class(&Res::Cbuf { bank: 1 }), CL_SUBMIT, "c1 is the module's own, staged");
        assert_eq!(res_class(&Res::Sbuf { cb_slot: 0, cb_off: 0x110, written: true }), CL_C0 | CL_SUBMIT);
        assert_eq!(res_class(&Res::Sbuf { cb_slot: -1, cb_off: 0x20, written: false }), CL_C2 | CL_SUBMIT);
        assert_eq!(res_class(&Res::Sbuf { cb_slot: 5, cb_off: 0x40, written: false }), 1 << 2 | CL_SUBMIT);
        assert_eq!(
            res_class(&Res::Sbuf { cb_slot: super::super::gmem::CB_SLOT, cb_off: 0, written: false }),
            u32::MAX
        );
        assert_eq!(res_class(&Res::Tex { handle: 1, cbuf_slot: 2, ty: 1 }), CL_TEX);
        assert_eq!(res_class(&Res::Img { handle: 1, cbuf_slot: 2, ty: 1, fmt: 0 }), CL_TEX | CL_SUBMIT);
        assert_eq!(res_class(&Res::Support), CL_SUPPORT | CL_SUBMIT);
        assert_eq!(res_class(&Res::MeshDraw), CL_MESH | CL_SUBMIT);
    }

    /// Segment seeding: a copy of another submission is patched only when asked (`cross`), with every `CL_SUBMIT`
    /// slot made again besides what changed; so only uniform buffers bound directly and sampled textures are kept from
    /// it. Within one submission nothing changes (no patch ever names `CL_SUBMIT`).
    #[test]
    fn a_seed_of_another_submission_remakes_its_per_submission_slots() {
        let old = key();
        let mut k = key();
        k.serial += 1;
        assert_eq!(patch_classes_x(&old, &k, false), None);
        assert_eq!(patch_classes_x(&old, &k, true), Some(CL_SUBMIT));
        k.ubo[0] = (0x2000, 0x100);
        assert_eq!(patch_classes_x(&old, &k, true), Some(1 | CL_SUBMIT));
        k.image_gen += 1;
        assert_eq!(patch_classes_x(&old, &k, true), Some(1 | CL_SUBMIT | CL_TEX));
        let mut same = key();
        same.ubo[0] = (0x2000, 0x100);
        assert_eq!(patch_classes_x(&old, &same, true), patch_classes(&old, &same), "same submission: as before");
        let mut other = key();
        other.module.0 += 1;
        assert_eq!(patch_classes_x(&old, &other, true), None, "another module's set");
        // kept from the seed: a directly bound uniform buffer, a sampled texture; nothing else
        let kept = |r: &Res| res_class(r) & CL_SUBMIT == 0;
        assert!(kept(&Res::Cbuf { bank: 3 }) && kept(&Res::Tex { handle: 1, cbuf_slot: 2, ty: 1 }));
        for r in [
            Res::Cbuf { bank: 1 },
            Res::Cbuf { bank: 24 },
            Res::Sbuf { cb_slot: 5, cb_off: 0x40, written: false },
            Res::Img { handle: 1, cbuf_slot: 2, ty: 1, fmt: 0 },
            Res::Support,
            Res::MeshDraw,
        ] {
            assert!(!kept(&r));
        }
    }
}

#[cfg(test)]
mod db_fill_tests {
    use super::*;

    /// OOT-LOAD: a set's offset is only handed to the GPU against the chunk it was written in, and inside it.
    #[test]
    fn a_set_offset_is_checked_against_the_bound_chunk() {
        let mb4 = 4u64 << 20;
        assert!(db_offset_check(Some((2, mb4)), 2, mb4 - 1600, 1600).is_ok());
        assert!(db_offset_check(Some((2, mb4)), 2, mb4 - 1599, 1600).is_err(), "one byte past the chunk");
        assert!(db_offset_check(Some((1, mb4)), 2, 0, 1600).is_err(), "written in another chunk than bound");
        assert!(db_offset_check(None, 0, 0, 1600).is_err(), "nothing bound");
    }

    /// MKW-LOSS: unbound slots are written by default, so none keeps an earlier recording's descriptor.
    #[test]
    fn unbound_slots_are_written_by_default() {
        assert!(db_fill_wanted(None), "on without the variable (before the fix it was off unless =1)");
        assert!(db_fill_wanted(Some("1")));
        assert!(!db_fill_wanted(Some("0")), "=0 turns it off (diagnosis)");
    }

    /// Storage slots name the sink, never the zero buffer; uniform slots the zero buffer.
    #[test]
    fn storage_slots_name_the_sink() {
        let (zero, sink) = (0x1000, 0x2000);
        for b in 0..64u32 {
            let ty = super::super::layout::stage_binding_type(b);
            let t = db_fill_target(ty, zero, sink);
            if b < 32 {
                assert_eq!(t, zero, "uniform slot {b}");
            } else {
                assert_eq!(t, sink, "storage slot {b}");
            }
        }
    }

    /// The copied span covers every buffer slot whole, in any binding order.
    #[test]
    fn the_span_covers_every_buffer_slot() {
        let size = |b: u32| if b < 32 { 8 } else { 16 };
        // NVIDIA's order (uniform slots first) and a reversed one
        let fwd: Vec<u64> = (0..64u64).map(|b| if b < 32 { b * 8 } else { 256 + (b - 32) * 16 }).collect();
        let rev: Vec<u64> = (0..64u64).map(|b| if b >= 32 { (63 - b) * 16 } else { 512 + (31 - b) * 8 }).collect();
        for off in [fwd, rev] {
            let (s, e) = db_fill_span(&off, size);
            for b in 0..64u32 {
                assert!(s <= off[b as usize] as usize && off[b as usize] as usize + size(b) <= e, "slot {b}");
            }
        }
    }
}

/// Overwrites the stage sets `sub` wrote (chunks up to `db_cur`, the last up to `db_used`) with the poison set.
pub(crate) fn db_poison(g: &Gpu, sub: &mut Sub) {
    static T: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let l = &g.layout;
    let p = &g.d.db_props;
    if std::env::var("NXGFX_DB_POISON_ZERO").as_deref() == Ok("1") && ZERO.get().is_none() {
        return;
    }
    let t = T.get_or_init(|| {
        let mut v = vec![0u8; l.db_stage_size as usize];
        // NXGFX_DB_POISON_ZERO=1: the same writes naming the zero buffer instead (harmless: the cost alone)
        let zero = (std::env::var("NXGFX_DB_POISON_ZERO").as_deref() == Ok("1"))
            .then(|| ZERO.get().map(|z| z.addr))
            .flatten();
        // NXGFX_DB_POISON_FREED=1: a buffer's range freed right after its descriptors are made (a read faults there,
        // and the loss report names the draw)
        let freed = (std::env::var("NXGFX_DB_POISON_FREED").as_deref() == Ok("1"))
            .then(|| {
                g.buffer(
                    // past the allocator's block size: memory of its own, unmapped when freed
                    300 << 20,
                    vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::UNIFORM_BUFFER,
                    MemoryLocation::GpuOnly,
                    "poison",
                )
                .ok()
            })
            .flatten();
        let zero = zero.or(freed.as_ref().map(|b| b.addr));
        for b in 0..64u32 {
            let ty = super::layout::stage_binding_type(b);
            let ai = vk::DescriptorAddressInfoEXT::default()
                .address(zero.unwrap_or(DB_POISON + b as u64 * 0x10000))
                .range(0x10000);
            let gi = if ty == vk::DescriptorType::UNIFORM_BUFFER {
                vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_uniform_buffer: &ai })
            } else {
                vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_storage_buffer: &ai })
            };
            let size = super::device::desc_size(p, ty);
            unsafe { super::tables::put_descriptor(&g.d, v.as_mut_ptr() as usize, l.db_stage_off[b as usize], &gi, size) };
        }
        if let Some(b) = freed {
            crate::vklog!("MKW-LOSS poison: descriptors name freed buffer range {:#x} +{:#x}", b.addr, b.size);
            g.free_buffer(b);
        }
        v
    });
    // NXGFX_DB_POISON=ubo / sbuf: only the uniform (0-31) / storage (32-63) bindings
    static WHICH: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
    let (b0, b1) = *WHICH.get_or_init(|| match std::env::var("NXGFX_DB_POISON_ONLY").as_deref() {
        Ok("ubo") => (0, 32),
        Ok("sbuf") => (32, 64),
        Ok(r) if r.contains('-') => {
            let mut it = r.split('-').map(|x| x.parse::<u32>().unwrap_or(0));
            (it.next().unwrap_or(0), it.next().unwrap_or(64).min(64))
        }
        _ => (0, 64),
    });
    // NXGFX_DB_POISON_STAGES=<mask>: only the sets these stages wrote (bit n: stage n; default all)
    static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let mask = *MASK.get_or_init(|| {
        std::env::var("NXGFX_DB_POISON_STAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(0x3f)
    });
    let canary = db_canary(g);
    for &(chunk, off, stage) in &sub.db_log {
        if mask & (1 << stage) == 0 {
            continue;
        }
        let Some(c) = sub.db.get(chunk) else { continue };
        if let Some(k) = canary {
            for b in b0..b1 {
                let ty = super::layout::stage_binding_type(b);
                let Some(at) = k.claim((sub.serial, c.addr, off, stage, b)) else { continue };
                let ai = vk::DescriptorAddressInfoEXT::default().address(at).range(CANARY_STRIDE);
                let gi = if ty == vk::DescriptorType::UNIFORM_BUFFER {
                    vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_uniform_buffer: &ai })
                } else {
                    vk::DescriptorGetInfoEXT::default().ty(ty).data(vk::DescriptorDataEXT { p_storage_buffer: &ai })
                };
                let size = super::device::desc_size(p, ty);
                unsafe { super::tables::put_descriptor(&g.d, c.ptr, off + l.db_stage_off[b as usize], &gi, size) };
            }
            continue;
        }
        {
            for b in b0..b1 {
                let ty = super::layout::stage_binding_type(b);
                let at = l.db_stage_off[b as usize] as usize;
                let n = super::device::desc_size(p, ty);
                unsafe {
                    core::ptr::copy_nonoverlapping(t.as_ptr().add(at), (c.ptr + off as usize + at) as *mut u8, n)
                };
            }
        }
    }
    sub.db_log.clear();
}

/// `NXGFX_DB_POISON_CANARY=1` (with `NXGFX_DB_POISON`; diagnosis, MKW-LOSS round 2): the poisoned slots name 64-byte
/// regions of a host-visible canary buffer, one region per (chunk, set place, storage slot) of the first 160 set places of
/// each chunk, instead of an unmapped address. Each completion scans the canary: a region the GPU wrote names whose stale
/// set was used, the set the completed recording wrote at that place (shader, storage slots written) and the draws
/// that bound it.
pub(crate) struct DbCanary {
    buf: super::Buf,
    tags: std::sync::Mutex<Vec<(u64, u64, u64, u32, u32)>>,
    chunks: std::sync::Mutex<Vec<u64>>,
    /// (chunk address, offset) -> (recording, shader, stage, storage slots written) of the last set written there
    writes: std::sync::Mutex<std::collections::HashMap<(u64, u64), (u64, [u8; 8], u32, u32)>>,
    /// (chunk address, offset) -> the last draw or dispatch bound with the set there (bind point, its stages)
    draws: std::sync::Mutex<std::collections::HashMap<(u64, u64), String>>,
    /// every set bound in order: (recording, graphics, stage, offset, the draw's stages)
    seq: std::sync::Mutex<Vec<(u64, bool, u32, u64, String)>>,
}

const CANARY_SETS: usize = 160;
const CANARY_N: usize = 1 << 18;
const CANARY_STRIDE: u64 = 64;

fn db_canary(g: &Gpu) -> Option<&'static DbCanary> {
    static C: std::sync::OnceLock<Option<DbCanary>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        if std::env::var("NXGFX_DB_POISON_CANARY").as_deref() != Ok("1") {
            return None;
        }
        let size = CANARY_N as u64 * CANARY_STRIDE;
        let buf = g
            .buffer(
                size,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::UNIFORM_BUFFER,
                MemoryLocation::GpuToCpu,
                "canary",
            )
            .ok()?;
        if buf.ptr.is_null() || buf.addr == 0 {
            return None;
        }
        unsafe { core::ptr::write_bytes(buf.ptr, 0, size as usize) };
        crate::vklog!("MKW-LOSS canary: poisoned slots name {:#x} +{size:#x}", buf.addr);
        Some(DbCanary {
            buf,
            tags: std::sync::Mutex::new(vec![(0, 0, 0, 0, 0); CANARY_N]),
            chunks: std::sync::Mutex::new(Vec::new()),
            writes: std::sync::Mutex::new(std::collections::HashMap::new()),
            draws: std::sync::Mutex::new(std::collections::HashMap::new()),
            seq: std::sync::Mutex::new(Vec::new()),
        })
    })
    .as_ref()
}

impl DbCanary {
    /// A zeroed region for `tag` (recording, chunk address, offset, stage, binding): its device address. One region per
    /// place a set can start (chunk, offset / 1536: sets are 1600 bytes apart), so no later poisoning of another place
    /// reuses it.
    fn claim(&self, tag: (u64, u64, u64, u32, u32)) -> Option<u64> {
        // one region per storage slot of the first CANARY_SETS set places of each chunk
        let place = (tag.2 / 1536) as usize;
        if place >= CANARY_SETS || tag.4 < 32 {
            return None;
        }
        let i = {
            let mut ch = self.chunks.lock().unwrap();
            let ci = ch.iter().position(|&a| a == tag.1).unwrap_or_else(|| {
                ch.push(tag.1);
                ch.len() - 1
            });
            (ci * CANARY_SETS + place) * 32 + (tag.4 as usize - 32)
        };
        if i >= CANARY_N {
            return None;
        }
        unsafe { core::ptr::write_bytes(self.buf.ptr.add(i * CANARY_STRIDE as usize), 0, CANARY_STRIDE as usize) };
        self.tags.lock().unwrap()[i] = tag;
        Some(self.buf.addr + i as u64 * CANARY_STRIDE)
    }

    /// A set written (canary mode): its place, recording, shader, stage and the storage slots written.
    fn note_write(&self, chunk: u64, off: u64, serial: u64, shader: [u8; 8], stage: u32, slots: u32) {
        if ((off / 1536) as usize) < CANARY_SETS {
            self.writes.lock().unwrap().insert((chunk, off), (serial, shader, stage, slots));
        }
    }
}


/// The canary scan at the completion of timeline `value` (recording `sub`, before it is recycled).
pub(crate) fn db_canary_scan(g: &Gpu, sub: &Sub, value: u64) {
    let Some(k) = db_canary(g) else { return };
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tags = k.tags.lock().unwrap();
    for i in 0..CANARY_N {
        let p = unsafe { k.buf.ptr.add(i * CANARY_STRIDE as usize) } as *const [u64; 8];
        let w = unsafe { core::ptr::read_volatile(p) };
        if w.iter().all(|&x| x == 0) {
            continue;
        }
        unsafe { core::ptr::write_bytes(p as *mut u8, 0, CANARY_STRIDE as usize) };
        let (serial, caddr, off, stage, b) = tags[i];
        let chunk = sub.db.iter().position(|c| c.addr == caddr);
        let own = chunk.and_then(|ci| {
            sub.db_log.iter().find(|&&(c, o, _)| c == ci && o.abs_diff(off) < g.layout.db_stage_size).map(|&(_, o, st)| (o, st))
        });
        let used = chunk.map(|ci| if ci < sub.db_cur { "a full chunk" } else if ci == sub.db_cur && off < sub.db_used { "below its use" } else { "beyond its use" });
        // the last set written at that place (normally the completed recording's own)
        let last = own.and_then(|(o, _)| k.writes.lock().unwrap().get(&(caddr, o)).copied());
        let last = last.map(|(s, key, st, slots)| {
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            let d = k.draws.lock().unwrap().get(&(caddr, own.map_or(off, |o| o.0))).cloned();
            format!("recording {s} stage {st} shader {hex} storage slots written {slots:#010x}, bound for {d:?}")
        });
        if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 80 {
            crate::vklog!(
                "MKW-LOSS canary: timeline {value} (recording {}, chunks {:x?}, cur {} used {:#x}) wrote through binding {b} of the stage {stage} set recording {serial} wrote at {caddr:#x} +{off:#x}: its own chunk {chunk:?} ({used:?}), its own set there (offset, stage): {own:x?}, last written there: {last:?}; words {:x?}",
                sub.serial,
                sub.db.iter().map(|c| c.addr).collect::<Vec<_>>(),
                sub.db_cur,
                sub.db_used,
                &w[..4]
            );
            // what this recording bound after the set there, until that set index was set again
            if let Some((o, st)) = own {
                let q = k.seq.lock().unwrap();
                let mut after = false;
                let mut n = 0;
                let mut last = String::new();
                for (s, gfx, est, eoff, desc) in q.iter() {
                    if *s != sub.serial {
                        continue;
                    }
                    if !after {
                        after = *gfx && *est == st && *eoff == o;
                        continue;
                    }
                    if *desc != last || n < 24 {
                        crate::vklog!("MKW-LOSS canary:   then {desc}: stage {est} set at {eoff:#x}{}", if *gfx { "" } else { " (compute)" });
                        last = desc.clone();
                        n += 1;
                    }
                    if (*gfx && *est == st && *eoff != o) || n >= 24 {
                        crate::vklog!("MKW-LOSS canary:   (stage {est} set again at {eoff:#x})");
                        break;
                    }
                }
            }
        }
    }
}

thread_local! {
    /// The (descriptor-buffer chunk, offset) each graphics stage's set was last bound at on this thread (the loss ring's
    /// mesh draw records).
    static LAST_SETS: std::cell::Cell<[(u64, u64); 6]> = const { std::cell::Cell::new([(u64::MAX, 0); 6]) };
    /// The stage-set descriptor buffer this thread last bound (its device address).
    static BOUND_DB: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };}

/// `NXGFX_DRAW_RING=1` (diagnosis, OOT-FLASH): the last stage sets bound, one record each (the replay's frame, the
/// submission, the stage, the module, how the set was made: `R` reused, `P` patched, `W` whole; the c3 binding), written
/// out by a fault capture (`shot::fault`) for the frames around its present, to compare a broken frame with its
/// neighbours.
pub mod draw_ring {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct Rec {
        frame: u64,
        sub: u64,
        stage: u8,
        key: [u8; 8],
        path: u8,
        c3: (u64, u64),
    }
    static R: Mutex<VecDeque<Rec>> = Mutex::new(VecDeque::new());
    const CAP: usize = 1 << 16;

    pub fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("NXGFX_DRAW_RING").as_deref() == Ok("1"))
    }

    pub fn note(sub: u64, stage: u8, key: [u8; 8], path: u8, c3: (u64, u64)) {
        if !on() {
            return;
        }
        let frame = super::super::present::frames();
        let mut r = R.lock().unwrap();
        if r.len() >= CAP {
            r.pop_front();
        }
        r.push_back(Rec { frame, sub, stage, key, path, c3 });
    }

    /// The records of the frames `present - 4 ..= present + 1` into `path`, one line each.
    pub fn dump(present: u64, path: &std::path::Path) {
        if !on() {
            return;
        }
        let mut s = String::new();
        for x in R.lock().unwrap().iter() {
            if x.frame + 4 >= present && x.frame <= present + 1 {
                let k: String = x.key.iter().map(|b| format!("{b:02x}")).collect();
                s.push_str(&format!(
                    "{} {} {} {k} {} {:#x}+{:#x}\n",
                    x.frame, x.sub, x.stage, x.path as char, x.c3.0, x.c3.1
                ));
            }
        }
        let _ = std::fs::write(path, s);
    }
}

fn bind_sets(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    mods: &[Arc<Module>],
    bp: vk::PipelineBindPoint,
    dispatch: [u32; 3],
    base_instance: u32,
) {
    // (diagnosis, OOT-FLASH2) `NXGFX_PAR_SERIALIZE=sets`: a parallel run's lanes build their stage sets one at a time
    static SETS_ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = (par_serialize() == 2 && super::gate::parallel())
        .then(|| SETS_ONE.lock().unwrap_or_else(|e| e.into_inner()));
    LAST_SETS.with(|l| l.set([(u64::MAX, 0); 6]));
    if super::lost::bindings::enabled() {
        qs.sets
            .borrow_mut()
            .begin(mods.iter().map(|m| m.stage as usize));
    }
    let pool = mods.iter().any(|m| m.uses_pool);
    if pool {
        let gen = g.tables.pool_generation();
        let pending = super::image::lazy_waiting() != 0 || g.tables.has_pending_images();
        if sub.pool_snapshot.is_none_or(|(old, _, _)| old != gen) || pending {
            // making the waiting images is a first-use initialization in the upload buffer (`gate::pass_pre`); a newer
            // snapshot alone changes nothing (the game registers textures at any time)
            if super::gate::pass_pre(pending) {
                g.prepare_pool_images(sub);
                sub.pool_snapshot = Some(g.tables.snapshot(g));
                sub.db_bound = None;
            }
        }
        if mods.iter().any(|m| uses_storage_pool(m)) {
            let views = g.tables.storage_views(pool_bases(qs).0);
            let mut imgs = g.images.lock().unwrap();
            for (serial, view) in views {
                note_storage_write(g, sub, &mut imgs, serial, view);
            }
        }
    }
    if g.d.caps.descbuf {
        // descriptor buffers: the draw's sets in one chunk, the pool set's buffer and that chunk bound, then offsets
        // Two sets a module: a patch that is discarded (a pool change while it was made) has already taken its own
        // offset before the whole set is written at a new one, so a draw can write up to twice its module count; the
        // chunk must hold all of them (MKW-PERF2 audit: one set past a full chunk's end).
        sub.db_reserve(g, g.layout.db_stage_size * 2 * mods.len().max(1) as u64);
        if sub.db_bound != Some(sub.db_cur) {
            let usage = vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT
                | vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT;
            let pool_addr = sub
                .pool_snapshot
                .map(|(_, _, addr)| addr)
                .unwrap_or_else(|| g.tables.db.as_ref().unwrap().addr);
            let infos = [
                vk::DescriptorBufferBindingInfoEXT::default()
                    .address(pool_addr)
                    .usage(usage),
                vk::DescriptorBufferBindingInfoEXT::default()
                    .address(sub.db[sub.db_cur].addr)
                    .usage(usage),
            ];
            unsafe { g.d.db.cmd_bind_descriptor_buffers(sub.main, &infos) };
            qs.dyns.borrow_mut().forget_offsets();
            sub.db_bound = Some(sub.db_cur);
            BOUND_DB.with(|b| b.set(sub.db[sub.db_cur].addr));
            super::lost::note_set(b'B', 0, sub.serial, sub.db_cur, 0);
        }
        for m in mods {
            let st = m.stage as usize;
            let uses_raw = facts(m).raw;
            let raw = if uses_raw { sub.gmem.as_ref().map(|v| v.token()) } else { None };
            let key = set_key(g, sub, qs, m, dispatch, base_instance);
            let hit = key.filter(|_| !uses_raw || raw.is_some()).and_then(|k| {
                qs.sets.borrow().hit_version(st, k, raw,
                    super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire))
            });
            let reused = hit.is_some();
            let mut ring_path = b'R';
            let (set, evidence) = match hit {
                Some((off, evidence)) => {
                    super::perf::inc(super::perf::C::SetsReused);
                    (SetRef::Buf(off), evidence)
                }
                None => {
                    // the module's last set with the slots of what changed made again
                    let patched = key.filter(|_| !uses_raw && set_patch_on()).and_then(|k| {
                        super::perf::timed(super::perf::C::SetNs, || {
                            patch_set(g, sub, qs, m, &k, dispatch, base_instance)
                        })
                        .map(|r| (k, r))
                    });
                    if let Some((k, (off, again))) = patched {
                        ring_path = b'P';
                        if again {
                            super::perf::inc(super::perf::C::SetsReused);
                        }
                        let gen = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
                        qs.sets.borrow_mut().store_version(st, Some(k), off, None, None, gen, gen);
                        (SetRef::Buf(off), None)
                    } else {
                    ring_path = b'W';
                    if super::perf::fine() {
                        let mkey = (Arc::as_ptr(m) as usize, m.key);
                        let sh = qs.shadow.borrow();
                        let old = sh[st].iter().find(|s| s.module == mkey && s.valid).and_then(|s| s.key.as_ref());
                        let copy = match sh[st].iter().find(|s| s.module == mkey) {
                            _ if uses_raw => 3,
                            None => 0,
                            Some(s) if !s.valid => 1,
                            Some(_) => 2,
                        };
                        note_set_miss(old, key.as_ref(), copy);
                    }
                    let (set, evidence, captured_raw, captured_memory) = super::perf::timed(super::perf::C::SetNs, || {
                        stage_set(g, sub, qs, m, dispatch, base_instance, None)
                    });
                    // the key again: building the set may have moved to a new descriptor-buffer chunk
                    if let (SetRef::Buf(off), Some(old)) = (set, key) {
                        let key = set_key(g, sub, qs, m, dispatch, base_instance)
                            .filter(|k| k.image_gen == old.image_gen && (!uses_raw || captured_raw.is_some()));
                        // the host copy is of this set (unkeyed when the pools changed while it was made: as the cache)
                        let mkey = (Arc::as_ptr(m) as usize, m.key);
                        if let Some(h) = qs.shadow.borrow_mut()[st].first_mut().filter(|h| h.module == mkey) {
                            let gen = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
                            h.key = key.filter(|_| h.valid && h.memory_generation == gen && !uses_raw);
                        }
                        qs.sets.borrow_mut().store_version(st, key, off, evidence.clone(), captured_raw,
                            captured_memory,
                            super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire));
                    }
                    (set, evidence)
                    }
                }
            };
            if draw_ring::on() && st < qs.ubo.len() {
                draw_ring::note(sub.serial, m.stage as u8, m.key, ring_path, qs.ubo[st][0]);
            }
            if let SetRef::Buf(off) = set {
                if let Some(k) = db_canary(g).filter(|_| ((off / 1536) as usize) < CANARY_SETS) {
                    let d: Vec<String> = mods
                        .iter()
                        .map(|x| format!("{}:{}", x.stage, x.key.iter().map(|b| format!("{b:02x}")).collect::<String>()))
                        .collect();
                    let desc = format!("{bp:?} [{}]", d.join(" "));
                    let mut q = k.seq.lock().unwrap();
                    if q.len() > 400_000 {
                        q.drain(..100_000);
                    }
                    q.push((sub.serial, bp == vk::PipelineBindPoint::GRAPHICS, m.stage, off, desc.clone()));
                    drop(q);
                    k.draws.lock().unwrap().insert((sub.db[sub.db_cur].addr, off), desc);
                }
                if st < 6 {
                    LAST_SETS.with(|l| {
                        let mut v = l.get();
                        v[st] = (sub.db_cur as u64, off);
                        l.set(v);
                    });
                }
                // the set's offset is read from the chunk bound now: it must be the chunk the set was written in, and
                // the set must lie inside it (OOT-LOAD)
                let bound = sub.db_bound.map(|b| (b, sub.db.get(b).map_or(0, |c| c.size)));
                if let Err(e) = db_offset_check(bound, sub.db_cur, off, g.layout.db_stage_size) {
                    crate::log::red(&format!(
                        "descriptor buffers: stage {st} set of shader {} in submission {}: {e}",
                        m.key.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                        sub.serial
                    ));
                }
                if super::lost::bindings::enabled() {
                    qs.sets
                        .borrow_mut()
                        .select(st, sub.serial, sub.db_cur, off, m.key, evidence);
                }
                super::lost::note_set(
                    if reused { b'H' } else { b'W' },
                    st as u8,
                    sub.serial,
                    sub.db_cur,
                    off,
                );
                // (SET-FAST) graphics only: compute work in these command buffers also binds classic sets
                if bp != vk::PipelineBindPoint::GRAPHICS
                    || qs.dyns.borrow_mut().set_offset(sub.serial, bp, m.stage, off)
                {
                    unsafe {
                        g.d.db.cmd_set_descriptor_buffer_offsets(
                            sub.main,
                            bp,
                            g.layout.pipeline,
                            m.stage,
                            &[1],
                            &[off],
                        )
                    };
                } else {
                    super::perf::inc(super::perf::C::DynSkipped);
                }
            }
        }
        if pool
            && (bp != vk::PipelineBindPoint::GRAPHICS
                || qs.dyns.borrow_mut().set_offset(sub.serial, bp, L::POOL_SET, u64::MAX))
        {
            unsafe {
                g.d.db.cmd_set_descriptor_buffer_offsets(
                    sub.main,
                    bp,
                    g.layout.pipeline,
                    L::POOL_SET,
                    &[0],
                    &[0],
                )
            };
        }
        return;
    }
    for m in mods {
        let (set, _, _, _) = super::perf::timed(super::perf::C::SetNs, || {
            stage_set(g, sub, qs, m, dispatch, base_instance, None)
        });
        if let SetRef::Set(set) = set {
            unsafe {
                g.dev().cmd_bind_descriptor_sets(
                    sub.main,
                    bp,
                    g.layout.pipeline,
                    m.stage,
                    &[set],
                    &[],
                )
            };
        }
    }
    if pool {
        unsafe {
            g.dev().cmd_bind_descriptor_sets(
                sub.main,
                bp,
                g.layout.pipeline,
                L::POOL_SET,
                &[sub.pool_snapshot.unwrap().1],
                &[],
            )
        };
    }
}

/// Alpha to coverage as the game sets it; the control command `a2c 0` (or `NXGFX_A2C=0`) turns it off live
/// (diagnostics: dithered foliage and hair).
pub static A2C: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// `fps_target`'s frame skip (nxconfig), read again when the settings change.
fn frame_skip() -> u32 {
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    static GEN: AtomicU64 = AtomicU64::new(0);
    static V: AtomicU32 = AtomicU32::new(0);
    let g = nxconfig::generation();
    if GEN.swap(g, Ordering::Relaxed) != g {
        let n = nxconfig::frame_skip();
        if V.swap(n, Ordering::Relaxed) != n || g == 1 {
            crate::vklog!(
                "fps_target: frame skip {n} (every {} frame drawn, the game keeps its own rate)",
                n + 1
            );
        }
    }
    V.load(Ordering::Relaxed)
}

/// The `shadows` option (nxconfig), read again when the settings change.
fn shadows_on() -> bool {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    static GEN: AtomicU64 = AtomicU64::new(0);
    static ON: AtomicBool = AtomicBool::new(true);
    let g = nxconfig::generation();
    if GEN.swap(g, Ordering::Relaxed) != g {
        ON.store(nxconfig::flag("shadows"), Ordering::Relaxed);
    }
    ON.load(Ordering::Relaxed)
}

fn scissor_clamp() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_SCISSOR_CLAMP").as_deref() != Ok("0"))
}

/// `r` intersected with [0, e) (an empty rectangle when they do not meet).
fn clamp_rect(r: vk::Rect2D, e: vk::Extent2D) -> vk::Rect2D {
    let x0 = (r.offset.x.max(0) as u32).min(e.width);
    let y0 = (r.offset.y.max(0) as u32).min(e.height);
    let x1 = ((r.offset.x.max(0) as u64 + r.extent.width as u64).min(e.width as u64)) as u32;
    let y1 = ((r.offset.y.max(0) as u64 + r.extent.height as u64).min(e.height as u64)) as u32;
    let changed = x0 as i32 != r.offset.x
        || y0 as i32 != r.offset.y
        || x1 - x0.min(x1) != r.extent.width
        || y1 - y0.min(y1) != r.extent.height;
    if changed {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| crate::vklog!("a scissor past its pass's targets ({:?} in {}x{}): held to them (later ones are not logged)", r, e.width, e.height));
    }
    vk::Rect2D {
        offset: vk::Offset2D {
            x: x0 as i32,
            y: y0 as i32,
        },
        extent: vk::Extent2D {
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        },
    }
}

/// Everything a draw needs bound; false when it cannot be drawn (it is skipped).
fn draw_setup(g: &Gpu, sub: &mut Sub, qs: &mut QState, prim_ty: i32, base_instance: u32) -> bool {
    draw_setup_ex(g, sub, qs, prim_ty, base_instance, false)
}

/// As `draw_setup`; `mesh`: a task / mesh draw (NVN2), its program's task and mesh shaders in places 3 and 4.
/// `NXGFX_SKIP_PS=<key>[,<key>...]` (diagnosis, with a replay): draws with one of these pixel shaders are skipped, to
/// find which draw puts something into a target.
fn skip_ps(qs: &QState) -> bool {
    static KEYS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        std::env::var("NXGFX_SKIP_PS")
            .map(|v| {
                v.split(',')
                    .map(|x| x.trim().to_lowercase())
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    });
    if keys.is_empty() {
        return false;
    }
    let Some(m) = qs.prog[1].as_ref() else {
        return false;
    };
    let k: String = m.key.iter().map(|b| format!("{b:02x}")).collect();
    keys.iter().any(|x| *x == k)
}

fn draw_setup_ex(
    g: &Gpu,
    sub: &mut Sub,
    qs: &mut QState,
    prim_ty: i32,
    base_instance: u32,
    mesh: bool,
) -> bool {
    if skip_ps(qs) {
        return false;
    }
    if !qs.missing.is_empty() {
        // shaders the build did not translate: wait for the live translator (once per set), then bind what came
        let keys: Vec<_> = qs.missing.iter().map(|m| m.0).collect();
        let dev = g.dev();
        // a shader that came but cannot be built (refused) ends the wait as well
        super::live::wait_for(&keys, || {
            keys.iter()
                .all(|k| g.shaders.get_ex(dev, k, true).is_some() || g.shaders.refused(k))
        });
        let missing = std::mem::take(&mut qs.missing);
        for (k, stages) in missing {
            match g.shaders.get(dev, &k) {
                Some(m) if stages & (1 << m.stage) != 0 => {
                    let s = m.stage as usize;
                    qs.prog[s] = Some(m);
                }
                Some(_) => {}
                None => qs.missing.push((k, stages)),
            }
        }
    }
    let first = if mesh {
        qs.prog[4].clone().filter(|m| m.mesh == 2)
    } else {
        qs.prog[0].clone()
    };
    let Some(mut vs) = first else {
        crate::log::red_once(if mesh {
            "a mesh draw with no mesh shader bound"
        } else {
            "draw with no vertex shader bound"
        });
        super::perf::inc(super::perf::C::DrawsSkipped);
        super::perf::inc(super::perf::C::SkipNoShader);
        return false;
    };
    let mut emulated = Vec::new();
    if qs.prog[..5].iter().flatten().any(|m| {
        m.res
            .iter()
            .any(|(_, r)| matches!(r, Res::Img { ty, .. } if *ty != 2))
    }) {
        let image_mods: Vec<_> = qs.prog[..5]
            .iter()
            .flatten()
            .filter(|m| (m.mesh != 0) == mesh || m.stage == 1)
            .cloned()
            .collect();
        emulated = prepare_storage_bindings(g, sub, qs, &image_mods, [0; 3], base_instance);
    }
    if !super::perf::timed(super::perf::C::PassNs, || begin_pass(g, sub, qs)) {
        super::perf::inc(super::perf::C::DrawsSkipped);
        super::perf::inc(super::perf::C::SkipNoTarget);
        return false;
    }
    if !qs.render_on {
        super::perf::inc(super::perf::C::DrawsSkipped);
        return false;
    }
    // fps_target 30 / 20: the game keeps its 60 steps a second, only every 2nd / 3rd frame is drawn
    let skip = frame_skip();
    if skip > 0 && super::present::frames() % (skip as u64 + 1) != 0 {
        super::perf::inc(super::perf::C::DrawsSkipped);
        return false;
    }
    // shadows=0: a depth-only pass of a size other than the last colour pass's is a shadow map; its draws are skipped
    if !shadows_on()
        && qs.pass_formats.0[..qs.pass_formats.1]
            .iter()
            .all(|&f| f == 0)
        && qs.pass_formats.2 != 0
        && qs.pass_extent != qs.last_color
    {
        super::perf::inc(super::perf::C::DrawsSkipped);
        return false;
    }
    if let Some(q) = (qs.vis_on && qs.occl_q.is_none())
        .then(|| sub.take_occl())
        .flatten()
    {
        let flags = if g.d.caps.occlusion_precise {
            vk::QueryControlFlags::PRECISE
        } else {
            vk::QueryControlFlags::empty()
        };
        unsafe { g.dev().cmd_begin_query(sub.main, sub.occl, q, flags) };
        qs.occl_q = Some(q);
    }
    // a mesh draw: the task (if any) and mesh shaders and the pixel shader; any other draw leaves task and mesh shaders out
    let mods: Vec<Arc<Module>> = if mesh {
        let mut v: Vec<Arc<Module>> = [3usize, 4, 1]
            .iter()
            .filter_map(|&s| qs.prog[s].clone())
            .filter(|m| m.stage == 1 || m.mesh != 0)
            .collect();
        // the pixel shader reads the mesh shader's per-primitive outputs per primitive
        let locs = v
            .iter()
            .find(|m| m.mesh == 2)
            .map(|m| m.per_primitive.clone())
            .unwrap_or_default();
        if !locs.is_empty() {
            if let Some(i) = v.iter().position(|m| m.stage == 1) {
                if let Some(pp) = g.shaders.per_primitive(g.dev(), &v[i].key, &locs) {
                    v[i] = pp;
                }
            }
        }
        v
    } else {
        [0usize, 1, 2, 3, 4]
            .iter()
            .filter_map(|&s| qs.prog[s].clone())
            .filter(|m| m.mesh == 0)
            .collect()
    };
    // Match the vertex shader's input classes to the actual fetch formats before choosing a pipeline variant.
    let mut mods = mods;
    if !mesh {
        let mut inputs = Vec::new();
        for &(loc, kind) in &vs.inputs {
            let Some(&word) = qs
                .vattr
                .get(loc as usize)
                .filter(|_| (loc as usize) < qs.nvattr)
            else {
                continue;
            };
            let attr = va_st(word);
            if attr.fmt() == 0 {
                continue;
            }
            if let Some(fetch) =
                super::shader::vertex_fetch_kind(format::vertex_format(attr.fmt() as i32))
            {
                if fetch != kind {
                    inputs.push((loc, fetch));
                }
            }
        }
        if !inputs.is_empty() {
            inputs.sort_by_key(|&(loc, _)| loc);
            let Some(typed) = g.shaders.with_vertex_inputs(g.dev(), &vs, &inputs) else {
                super::perf::inc(super::perf::C::DrawsSkipped);
                super::perf::inc(super::perf::C::SkipNoShader);
                return false;
            };
            if let Some(m) = mods.iter_mut().find(|m| m.stage == 0) {
                *m = typed.clone();
            }
            vs = typed;
        }
    }
    // Transform feedback uses the last vertex-processing stage's capture variant.
    let mut xfb_layout = None;
    if qs.tf_on && !mesh && g.d.caps.xfb {
        let last = if mods.iter().any(|m| m.stage == 2) {
            2
        } else if mods.iter().any(|m| m.stage == 4) {
            4
        } else {
            0
        };
        if let Some(i) = mods.iter().position(|m| m.stage == last) {
            match super::xfb::variant_module(g.dev(), &mods[i]) {
                Some(v) => {
                    xfb_layout = mods[i].xfb.clone();
                    mods[i] = v;
                }
                None if mods[i].xfb.is_none() => crate::log::red_once("transform feedback on, but the vertex stage's reflection names no capture: not written"),
                None => {}
            }
        }
    }
    // the pixel shader for the blend and alpha state: target 0 blending with a second source (dual-source variant) and
    // NVN's alpha test (in the shader, as nxnative does)
    let mut dual = false;
    if let Some(i) = mods.iter().position(|m| m.stage == 1) {
        let n = qs.pass_formats.1;
        let b0 = qs.blend[0];
        let src1 = |f: u32| (16..=19).contains(&f);
        let wants_dual = n > 0
            && qs.chmask & 0xf != 0
            && qs.color.blend_en() & 1 != 0
            && [
                blend_field::SRC_RGB,
                blend_field::DST_RGB,
                blend_field::SRC_A,
                blend_field::DST_A,
            ]
            .iter()
            .any(|&f| src1(b0.get(f)));
        let af = qs.color.alpha_func();
        let alpha =
            af != cmp::ALWAYS && af != 0 && A_TEST.load(std::sync::atomic::Ordering::Relaxed);
        let try_dual = wants_dual && g.d.caps.dual_src;
        if try_dual || alpha {
            match g
                .shaders
                .fragment_variant(g.dev(), &mods[i], try_dual, alpha)
            {
                Some(v) => {
                    mods[i] = v;
                    dual = try_dual;
                }
                // without the dual-source part, the alpha test alone
                None if try_dual && alpha => {
                    if let Some(v) = g.shaders.fragment_variant(g.dev(), &mods[i], false, true) {
                        mods[i] = v;
                    }
                }
                None => {}
            }
        }
    }
    qs.dual = dual;
    // storage images bound to an emulated format's view: those stages pack and unpack their texels
    emulate_storage(g, &mut mods, &emulated);
    let mut key = super::pipe::GfxKey::default();
    for m in &mods {
        key.shaders[m.stage as usize] = m.key;
    }
    let (formats, n, dfmt, samples) = qs.pass_formats;
    key.colors = formats;
    key.ncolor = n as u8;
    key.depth = dfmt;
    key.samples = samples;
    // the static vertex-input fallback: without VK_EXT_vertex_input_dynamic_state the layout is part of the pipeline,
    // so its hash is part of the key and the layout is recorded for the pipeline build (docs/43 R1)
    if !mesh && !g.d.caps.vin {
        let layout = vin_layout(g, qs, &vs);
        super::pipe::store_vin(
            layout.hash,
            super::pipe::StaticVin {
                binds: layout.classic_binds,
                attrs: layout.classic_attrs,
                divisors: layout.divisors,
            },
        );
        key.vin = layout.hash;
    }
    // the static blend fallback: without eds3's blend trio the per-attachment blend state is part of the pipeline,
    // so its hash is part of the key and the state is recorded for the pipeline build (MoltenVK, measured)
    if !g.d.caps.blend_dyn {
        let (hash, atts) = blend_states(qs, n as usize);
        super::pipe::store_blend(hash, super::pipe::StaticBlend { atts });
        key.blend = hash;
    }
    // the static clip-range fallback: without eds3's depth-clip-negative-one-to-one state the device's depth mode is
    // part of the pipeline (MoltenVK, measured), so it is part of the key
    key.clip = super::pipe::static_clip(
        g.d.caps.eds3_clip_neg,
        crate::nvn::device::DEPTH_ZERO.load(std::sync::atomic::Ordering::Relaxed),
    );
    let Some(pipe) = super::perf::timed(super::perf::C::PipeLookNs, || g.gfx_pipeline(&key, &mods))
    else {
        super::perf::inc(super::perf::C::DrawsSkipped);
        super::perf::inc(super::perf::C::SkipNoPipeline);
        return false;
    };
    super::perf::inc(super::perf::C::Draws);
    let dev = g.dev();
    let cb = sub.main;
    unsafe { dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe) };
    bind_sets(
        g,
        sub,
        qs,
        &mods,
        vk::PipelineBindPoint::GRAPHICS,
        [0; 3],
        base_instance,
    );

    // The terrain geometry shader's append counter is its first storage binding (c0+0x410), not the index list
    // at c0+0x420. Observe draw setup rather than stage_set so descriptor-cache hits count as well.
    if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
        if let Some(m) = mods.iter().find(|m| {
            m.stage == 2
                && m.res.iter().any(|(_, r)| {
                    matches!(
                        r,
                        Res::Sbuf {
                            cb_slot: 0,
                            cb_off: 0x410,
                            written: true
                        }
                    )
                })
        }) {
            p.geometry_record(sub, qs.ssbo[2][0].0, &m.key);
        }
    }

    // viewport and origin
    let o = if qs.vp_origin != 0 {
        qs.vp_origin == 2
    } else {
        !qs.origin_ll
    };
    let upper_left = o;
    push_constants(g, sub, qs, upper_left);
    let [x, y, w, h] = qs.vp[0];
    let ps = qs.pass_scale;
    let (x, y, w, h) = if w == 0.0 || h == 0.0 {
        (
            x * ps,
            y * ps,
            qs.pass_extent.width as f32,
            qs.pass_extent.height as f32,
        )
    } else {
        (x * ps, y * ps, w * ps, h * ps)
    };
    let vp = if upper_left {
        vk::Viewport {
            x,
            y: y + h,
            width: w,
            height: -h,
            min_depth: qs.depth_range[0].clamp(0.0, 1.0),
            max_depth: qs.depth_range[1].clamp(0.0, 1.0),
        }
    } else {
        vk::Viewport {
            x,
            y,
            width: w,
            height: h,
            min_depth: qs.depth_range[0].clamp(0.0, 1.0),
            max_depth: qs.depth_range[1].clamp(0.0, 1.0),
        }
    };
    let sc = match qs.scissor {
        Some([sx, sy, sw, sh]) if ps != 1.0 => {
            let (x0, y0) = (
                super::scale::coord(sx.max(0), ps),
                super::scale::coord(sy.max(0), ps),
            );
            let (x1, y1) = (
                super::scale::coord((sx + sw).max(0), ps),
                super::scale::coord((sy + sh).max(0), ps),
            );
            vk::Rect2D {
                offset: vk::Offset2D { x: x0, y: y0 },
                extent: vk::Extent2D {
                    width: (x1 - x0).max(0) as u32,
                    height: (y1 - y0).max(0) as u32,
                },
            }
        }
        Some([sx, sy, sw, sh]) => vk::Rect2D {
            offset: vk::Offset2D {
                x: sx.max(0),
                y: sy.max(0),
            },
            extent: vk::Extent2D {
                width: sw.max(0) as u32,
                height: sh.max(0) as u32,
            },
        },
        None => vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: qs.pass_extent,
        },
    };
    // held inside the pass's render area: Vulkan leaves fragments outside it undefined, and NVIDIA writes them, past
    // the end of the target's image (Super Smash Bros. Ultimate's full-screen pass into a 1920x1080 target with a larger
    // scissor: "invalid write" just past a memory block, in no memory of ours, and the device lost; NXGFX_SCISSOR_CLAMP=0 off)
    let sc = if scissor_clamp() {
        clamp_rect(sc, qs.pass_extent)
    } else {
        sc
    };
    let ds = qs.ds;
    let poly = qs.poly;
    let raster = raster_probe(qs);
    let raster_mask = raster.map(|(_, mask)| mask).unwrap_or(0);
    if let Some((phase, mask)) = raster {
        static SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let bit = 1 << phase;
        if SEEN.fetch_or(bit, std::sync::atomic::Ordering::Relaxed) & bit == 0 {
            crate::vklog!("raster probe phase {phase}: depth-off {} cull-off {}, native EQUAL/write=0, cull {} front {} upper-left {upper_left} discard {}, viewport {vp:?} scissor {sc:?}, depth target {:?}",
                mask & 1 != 0, mask & 2 != 0, poly.cull(), poly.front(), qs.rast_discard,
                qs.rt_depth.tex.map(|t| (t.serial, t.mem as u64, t.d.format)));
        }
    }
    // (SET-FAST) only the states that differ from what this command buffer holds are set (`DynShadow`)
    let mut dyb = qs.dyns.borrow_mut();
    let dy = &mut *dyb;
    dy.begin(sub.serial, mesh);
    let mut skipped = 0u64;
    let sk = &mut skipped;
    unsafe {
        let vpk = [vp.x, vp.y, vp.width, vp.height, vp.min_depth, vp.max_depth].map(f32::to_bits);
        if dyn_new(&mut dy.vp, vpk, sk) {
            dev.cmd_set_viewport_with_count(cb, &[vp]);
        }
        let sck = [sc.offset.x, sc.offset.y, sc.extent.width as i32, sc.extent.height as i32];
        if dyn_new(&mut dy.sc, sck, sk) {
            dev.cmd_set_scissor_with_count(cb, &[sc]);
        }
        if qs.line_width != 1.0 {
            crate::log::red_once("line widths other than 1 are drawn 1 pixel wide");
        }
        if dyn_new(&mut dy.line, (), sk) {
            dev.cmd_set_line_width(cb, 1.0);
        }
        let off_on = poly.offset_en() & (1 << poly.mode().min(2)) != 0;
        if dyn_new(&mut dy.bias_en, off_on, sk) {
            dev.cmd_set_depth_bias_enable(cb, off_on);
        }
        if dyn_new(&mut dy.bias, qs.poly_off.map(f32::to_bits), sk) {
            dev.cmd_set_depth_bias(cb, qs.poly_off[1], qs.poly_off[2], qs.poly_off[0]);
        }
        if dyn_new(&mut dy.bconst, qs.blend_color.map(f32::to_bits), sk) {
            dev.cmd_set_blend_constants(cb, &qs.blend_color);
        }
        let (b0, b1) = (
            qs.depth_bounds.1.clamp(0.0, 1.0),
            qs.depth_bounds.2.clamp(0.0, 1.0),
        );
        if dyn_new(&mut dy.dbounds, [b0.to_bits(), b1.to_bits()], sk) {
            dev.cmd_set_depth_bounds(cb, b0, b1);
        }
        let dbt = qs.depth_bounds.0 && g.d.caps.depth_bounds;
        if dyn_new(&mut dy.dbt, dbt, sk) {
            dev.cmd_set_depth_bounds_test_enable(cb, dbt);
        }
        if dyn_new(&mut dy.stencil, qs.stencil, sk) {
            for (i, f) in [vk::StencilFaceFlags::FRONT, vk::StencilFaceFlags::BACK]
                .iter()
                .enumerate()
            {
                dev.cmd_set_stencil_compare_mask(cb, *f, qs.stencil[i][0]);
                dev.cmd_set_stencil_write_mask(cb, *f, qs.stencil[i][1]);
                dev.cmd_set_stencil_reference(cb, *f, qs.stencil[i][2]);
            }
        }
        let cull = if raster_mask & 2 != 0 {
            vk::CullModeFlags::NONE
        } else {
            vk::CullModeFlags::from_raw(poly.cull())
        };
        if dyn_new(&mut dy.cull, cull.as_raw(), sk) {
            dev.cmd_set_cull_mode(cb, cull);
        }
        // NVN CW = 0 / CCW = 1; Vulkan COUNTER_CLOCKWISE = 0 / CLOCKWISE = 1. Unflipped, the winding inverts.
        let ccw = poly.front() == front_face::CCW;
        let vk_ccw = if upper_left { ccw } else { !ccw };
        let front = if vk_ccw {
            vk::FrontFace::COUNTER_CLOCKWISE
        } else {
            vk::FrontFace::CLOCKWISE
        };
        if dyn_new(&mut dy.front, front.as_raw(), sk) {
            dev.cmd_set_front_face(cb, front);
        }
        if !mesh {
            let t = topology(prim_ty);
            if dyn_new(&mut dy.topo, t.as_raw(), sk) {
                dev.cmd_set_primitive_topology(cb, t);
            }
        }
        if passdump::active() {
            crate::vklog!(
                "pass dump {}: depth test {} write {} func {} stencil test {}, cull {:#x}, color mask {:#x} output map {:#x}, blend enables {:#x}, target 0 blend rgb {}*src {} {}*dst, alpha {}*src {} {}*dst, blend constant {:?}, logic op {:#x}, alpha to coverage {}, alpha test {}",
                passdump::pass_no(),
                ds.get(ds_field::DT),
                ds.get(ds_field::DW),
                ds.get(ds_field::DF),
                ds.get(ds_field::ST),
                poly.cull(),
                qs.chmask,
                qs.prog[1].as_ref().and_then(|m| m.omap).unwrap_or(u32::MAX),
                qs.color.blend_en(),
                qs.blend[0].get(blend_field::SRC_RGB),
                qs.blend[0].get(blend_field::EQ_RGB),
                qs.blend[0].get(blend_field::DST_RGB),
                qs.blend[0].get(blend_field::SRC_A),
                qs.blend[0].get(blend_field::EQ_A),
                qs.blend[0].get(blend_field::DST_A),
                qs.blend_color,
                qs.color.logic_op(),
                qs.ms.a2c,
                qs.color.alpha_func()
            );
        }
        let dt = ds.get(ds_field::DT) != 0 && raster_mask & 1 == 0;
        let dw = ds.get(ds_field::DW) != 0;
        if passdump::active() && super::framelog::enabled() {
            super::framelog::draw(dt || dw || ds.get(ds_field::ST) != 0);
        }
        let df = super::tables::compare_op(ds.get(ds_field::DF));
        if dyn_new(&mut dy.depth, (dt, dw, df.as_raw()), sk) {
            dev.cmd_set_depth_test_enable(cb, dt);
            dev.cmd_set_depth_write_enable(cb, dw);
            dev.cmd_set_depth_compare_op(cb, df);
        }
        let st_en = ds.get(ds_field::ST) != 0;
        if dyn_new(&mut dy.st_en, st_en, sk) {
            dev.cmd_set_stencil_test_enable(cb, st_en);
        }
        let sop = [
            stencil_op_vk(ds.get(ds_field::FAIL_F)),
            stencil_op_vk(ds.get(ds_field::ZPASS_F)),
            stencil_op_vk(ds.get(ds_field::ZFAIL_F)),
            stencil_op_vk(ds.get(ds_field::FAIL_B)),
            stencil_op_vk(ds.get(ds_field::ZPASS_B)),
            stencil_op_vk(ds.get(ds_field::ZFAIL_B)),
        ];
        let (sf, sb) = (
            super::tables::compare_op(ds.get(ds_field::SF_F)),
            super::tables::compare_op(ds.get(ds_field::SF_B)),
        );
        let sopk = [
            sop[0].as_raw(),
            sop[1].as_raw(),
            sop[2].as_raw(),
            sf.as_raw(),
            sop[3].as_raw(),
            sop[4].as_raw(),
            sop[5].as_raw(),
            sb.as_raw(),
        ];
        if dyn_new(&mut dy.sop, sopk, sk) {
            dev.cmd_set_stencil_op(cb, vk::StencilFaceFlags::FRONT, sop[0], sop[1], sop[2], sf);
            dev.cmd_set_stencil_op(cb, vk::StencilFaceFlags::BACK, sop[3], sop[4], sop[5], sb);
        }
        if dyn_new(&mut dy.discard, qs.rast_discard, sk) {
            dev.cmd_set_rasterizer_discard_enable(cb, qs.rast_discard);
        }
        if !mesh {
            let restart = qs.prim_restart.0
                && !matches!(
                    prim_ty,
                    prim::POINTS | prim::LINES | prim::TRIANGLES | prim::QUADS | prim::PATCHES
                );
            if dyn_new(&mut dy.restart, restart, sk) {
                dev.cmd_set_primitive_restart_enable(cb, restart);
            }
        }
        let caps = g.d.caps;
        if caps.logic_op_dyn {
            let lo = qs.color.logic_op() as i32;
            if dyn_new(&mut dy.logic, lo, sk) {
                g.d.eds2.cmd_set_logic_op(cb, vk::LogicOp::from_raw(lo));
            }
        }
        // (only a tessellation pipeline has it dynamic: any other disturbs it, so it is always set)
        if caps.patch_dyn && !mesh && mods.iter().any(|m| m.stage == 3 || m.stage == 4) {
            g.d.eds2.cmd_set_patch_control_points(cb, qs.patch.max(1));
        }
        let e3 = &g.d.eds3;
        if caps.eds3_poly {
            let pm = match poly.mode() {
                0 => vk::PolygonMode::POINT,
                1 => vk::PolygonMode::LINE,
                _ => vk::PolygonMode::FILL,
            };
            if dyn_new(&mut dy.poly, pm.as_raw(), sk) {
                e3.cmd_set_polygon_mode(cb, pm);
            }
        }
        let sflag = vk::SampleCountFlags::from_raw(samples.max(1) as u32);
        if caps.eds3_samples && dyn_new(&mut dy.samples, sflag.as_raw(), sk) {
            e3.cmd_set_rasterization_samples(cb, sflag);
        }
        if caps.eds3_sample_mask && dyn_new(&mut dy.smask, (sflag.as_raw(), qs.sample_mask), sk) {
            e3.cmd_set_sample_mask(cb, sflag, &[qs.sample_mask]);
        }
        if caps.eds3_a2c {
            let a2c = qs.ms.a2c != 0 && A2C.load(std::sync::atomic::Ordering::Relaxed);
            if dyn_new(&mut dy.a2c, a2c, sk) {
                e3.cmd_set_alpha_to_coverage_enable(cb, a2c);
            }
        }
        if caps.eds3_logic_en {
            let le = qs.color.logic_op() != logic_op::COPY;
            if dyn_new(&mut dy.logic_en, le, sk) {
                e3.cmd_set_logic_op_enable(cb, le);
            }
        }
        if caps.eds3_clamp && dyn_new(&mut dy.clamp, qs.depth_clamp, sk) {
            e3.cmd_set_depth_clamp_enable(cb, qs.depth_clamp);
        }
        if caps.eds3_clip_neg {
            let neg = !crate::nvn::device::DEPTH_ZERO.load(std::sync::atomic::Ordering::Relaxed);
            if dyn_new(&mut dy.clip, neg, sk) {
                e3.cmd_set_depth_clip_negative_one_to_one(cb, neg);
            }
        }
        if caps.eds3_cons_raster {
            let cm = conservative_raster_mode(qs.cons_raster);
            if dyn_new(&mut dy.cons, cm.as_raw(), sk) {
                e3.cmd_set_conservative_rasterization_mode(cb, cm);
            }
        } else if qs.cons_raster {
            crate::log::red_once(
                "SetConservativeRasterEnable: VK_EXT_conservative_rasterization is unavailable",
            );
        }
        // the blend state is dynamic only where the driver has eds3's trio; the static fallback has it in the
        // pipeline that draw just bound (the key's blend hash), so there is nothing to set here
        if caps.blend_dyn && n > 0 {
            // (fixed arrays: three heap vectors a draw on every lane before)
            let n = n.min(8);
            let en: [vk::Bool32; 8] =
                core::array::from_fn(|i| (qs.color.blend_en() >> i & 1) as vk::Bool32);
            let en = &en[..n];
            let eq: [vk::ColorBlendEquationEXT; 8] = core::array::from_fn(|i| {
                if i >= n {
                    return vk::ColorBlendEquationEXT::default();
                }
                {
                    let b = qs.blend[i];
                    // a second source the shader does not give counts as zero (nvn_mtl.m blend_zero_src1)
                    let bf = |f: u32| {
                        if i == 0 && qs.dual {
                            blend_factor(f)
                        } else {
                            blend_factor(zero_src1(f))
                        }
                    };
                    vk::ColorBlendEquationEXT {
                        src_color_blend_factor: bf(b.get(blend_field::SRC_RGB)),
                        dst_color_blend_factor: bf(b.get(blend_field::DST_RGB)),
                        color_blend_op: blend_op(b.get(blend_field::EQ_RGB)),
                        src_alpha_blend_factor: bf(b.get(blend_field::SRC_A)),
                        dst_alpha_blend_factor: bf(b.get(blend_field::DST_A)),
                        alpha_blend_op: blend_op(b.get(blend_field::EQ_A)),
                    }
                }
            });
            // The shader's scalar output stores select components. The dynamic mask is NVN's channel state, disabled
            // only for locations absent from the output map; do not apply OmapTargets twice.
            let omap = qs.prog[1].as_ref().and_then(|m| m.omap).unwrap_or(u32::MAX);
            if dyn_new(&mut dy.blend_en, (n, qs.color.blend_en() & ((1u32 << n) - 1)), sk) {
                e3.cmd_set_color_blend_enable(cb, 0, en);
            }
            let eqk: [[i32; 6]; 8] = core::array::from_fn(|i| {
                let e = &eq[i];
                [
                    e.src_color_blend_factor.as_raw(),
                    e.dst_color_blend_factor.as_raw(),
                    e.color_blend_op.as_raw(),
                    e.src_alpha_blend_factor.as_raw(),
                    e.dst_alpha_blend_factor.as_raw(),
                    e.alpha_blend_op.as_raw(),
                ]
            });
            if dyn_new(&mut dy.blend_eq, (n, eqk), sk) {
                e3.cmd_set_color_blend_equation(cb, 0, &eq[..n]);
            }
            if dyn_new(&mut dy.wmask, (n, qs.chmask, omap), sk) {
                let wm = fragment_write_masks(qs.chmask, omap, n);
                e3.cmd_set_color_write_mask(cb, 0, &wm);
            }
        }
    }
    drop(dyb);
    if skipped != 0 {
        super::perf::add(super::perf::C::DynSkipped, skipped);
    }

    if !mesh {
        super::perf::timed(super::perf::C::VtxNs, || vertex_input(g, sub, qs, &vs));
    }
    if let Some(l) = xfb_layout {
        tf_begin(g, sub, qs, &l);
        super::perf::inc(super::perf::C::TfCaptures);
    }
    true
}

/// The vertex input layout of a draw, in its dynamic (`VK_EXT_vertex_input_dynamic_state`) and static forms. `hash`
/// names the layout: the dynamic path skips re-setting an unchanged layout with it; the static fallback uses it as
/// `GfxKey::vin` (docs/43 R1). Buffer resolution is not here (it needs the submission).
struct VinLayout<'a> {
    binds: Vec<vk::VertexInputBindingDescription2EXT<'a>>,
    attrs: Vec<vk::VertexInputAttributeDescription2EXT<'a>>,
    classic_binds: Vec<vk::VertexInputBindingDescription>,
    classic_attrs: Vec<vk::VertexInputAttributeDescription>,
    divisors: Vec<vk::VertexInputBindingDivisorDescriptionEXT>,
    streams_used: u32,
    need_zero: bool,
    /// the vertex buffer the unused attributes read (the highest binding the device allows, docs/43 R17): 31 on
    /// NVIDIA (`maxVertexInputBindings` 32), 30 on MoltenVK (31 — binding 31 crossed Metal's 31 vertex buffers and
    /// its vertex descriptor asserted)
    zero_bind: u32,
    hash: u64,
}

/// The layout of the current draw, taken from the shader's inputs and the queue's attribute/stream state.
fn vin_layout(g: &Gpu, qs: &QState, vs: &Module) -> VinLayout<'static> {
    let mut binds: Vec<vk::VertexInputBindingDescription2EXT> = Vec::new();
    let mut attrs: Vec<vk::VertexInputAttributeDescription2EXT> = Vec::new();
    let mut classic_binds: Vec<vk::VertexInputBindingDescription> = Vec::new();
    let mut classic_attrs: Vec<vk::VertexInputAttributeDescription> = Vec::new();
    let mut divisors: Vec<vk::VertexInputBindingDivisorDescriptionEXT> = Vec::new();
    let mut streams_used = 0u32;
    let mut need_zero = false;
    // the highest vertex binding the device allows: the unused attributes' buffer (see VinLayout::zero_bind)
    let zero_bind = g
        .d
        .props
        .limits
        .max_vertex_input_bindings
        .min(32)
        .saturating_sub(1);
    for &(loc, kind) in &vs.inputs {
        let a = va_st(if (loc as usize) < qs.nvattr {
            qs.vattr[loc as usize]
        } else {
            0
        });
        if a.fmt() != 0 {
            let s = a.stream().min(15);
            streams_used |= 1 << s;
            let f = format::vertex_format(a.fmt() as i32);
            attrs.push(
                vk::VertexInputAttributeDescription2EXT::default()
                    .location(loc)
                    .binding(s)
                    .format(f)
                    .offset(a.offset()),
            );
            classic_attrs.push(
                vk::VertexInputAttributeDescription::default()
                    .location(loc)
                    .binding(s)
                    .format(f)
                    .offset(a.offset()),
            );
        } else {
            need_zero = true;
            let f = match kind {
                InKind::Float => vk::Format::R32G32B32A32_SFLOAT,
                InKind::Sint => vk::Format::R32G32B32A32_SINT,
                InKind::Uint => vk::Format::R32G32B32A32_UINT,
            };
            attrs.push(
                vk::VertexInputAttributeDescription2EXT::default()
                    .location(loc)
                    .binding(zero_bind)
                    .format(f)
                    .offset(0),
            );
            classic_attrs.push(
                vk::VertexInputAttributeDescription::default()
                    .location(loc)
                    .binding(zero_bind)
                    .format(f)
                    .offset(0),
            );
        }
    }
    for s in 0..16u32 {
        if streams_used & (1 << s) == 0 {
            continue;
        }
        let st = qs.vstream[s as usize];
        let (rate, div) = if st.divisor == 0 {
            (vk::VertexInputRate::VERTEX, 1u32)
        } else {
            (vk::VertexInputRate::INSTANCE, st.divisor)
        };
        let div = if div > 1 && !g.d.caps.divisor {
            crate::log::red_once("vertex divisor > 1 without VK_EXT_vertex_attribute_divisor");
            1
        } else {
            div
        };
        binds.push(
            vk::VertexInputBindingDescription2EXT::default()
                .binding(s)
                .stride(st.stride)
                .input_rate(rate)
                .divisor(div),
        );
        classic_binds.push(
            vk::VertexInputBindingDescription::default()
                .binding(s)
                .stride(st.stride)
                .input_rate(rate),
        );
        if div > 1 {
            divisors.push(
                vk::VertexInputBindingDivisorDescriptionEXT::default()
                    .binding(s)
                    .divisor(div),
            );
        }
    }
    if need_zero {
        binds.push(
            vk::VertexInputBindingDescription2EXT::default()
                .binding(zero_bind)
                .stride(0)
                .input_rate(vk::VertexInputRate::VERTEX)
                .divisor(1),
        );
        classic_binds.push(
            vk::VertexInputBindingDescription::default()
                .binding(zero_bind)
                .stride(0)
                .input_rate(vk::VertexInputRate::VERTEX),
        );
    }
    // the layout as one hash (no allocation: this runs at every draw); the same fields name the static pipeline
    let mut key = 0xcbf29ce484222325u64;
    let mut mix = |v: u32| key = (key ^ v as u64).wrapping_mul(0x100000001b3);
    for b in &binds {
        mix(b.binding);
        mix(b.stride);
        mix(b.input_rate.as_raw() as u32);
        mix(b.divisor);
    }
    mix(u32::MAX);
    for a in &attrs {
        mix(a.location);
        mix(a.binding);
        mix(a.format.as_raw() as u32);
        mix(a.offset);
    }
    VinLayout {
        binds,
        attrs,
        classic_binds,
        classic_attrs,
        divisors,
        streams_used,
        need_zero,
        zero_bind,
        hash: key,
    }
}

fn vertex_input(g: &Gpu, sub: &mut Sub, qs: &QState, vs: &Module) {
    let from = (
        qs.vgen,
        vs.inputs.as_ptr() as usize ^ (vs.inputs.len() << 48),
        super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire),
    );
    if qs.vin_last.borrow().0 == sub.serial && qs.vin_from.get() == from && vin_skip_on() {
        super::perf::inc(super::perf::C::VinSkipped);
        return;
    }
    qs.vin_from.set(from);
    let layout = vin_layout(g, qs, vs);
    let mut bufs: Vec<(u32, vk::Buffer, u64)> = Vec::new();
    for s in 0..16u32 {
        if layout.streams_used & (1 << s) == 0 {
            continue;
        }
        let (a, n) = qs.vbuf[s as usize];
        match if a != 0 {
            resolve_cached(g, sub, a, n.max(1))
        } else {
            None
        } {
            Some((b, o, _)) => bufs.push((s, b, o)),
            None => {
                let z = zero_buffer(g, sub);
                bufs.push((s, z, 0));
            }
        }
    }
    if layout.need_zero {
        let z = zero_buffer(g, sub);
        bufs.push((layout.zero_bind, z, 0));
    }
    // what this command buffer has set already is not set again
    let mut last = qs.vin_last.borrow_mut();
    if last.0 != sub.serial {
        *last = (sub.serial, 0, [(vk::Buffer::null(), u64::MAX); 32]);
    }
    unsafe {
        // the dynamic vertex input is set per draw only where the driver has the state; without it the layout was
        // baked into the pipeline already (the static fallback, docs/43 R1)
        if g.d.caps.vin && last.1 != layout.hash {
            g.d.vin.cmd_set_vertex_input(sub.main, &layout.binds, &layout.attrs);
            last.1 = layout.hash;
        }
        for (s, b, o) in bufs {
            if last.2[s as usize] != (b, o) {
                stale_check(sub, b, "a vertex buffer");
                use_note(
                    sub,
                    b,
                    o,
                    1 << 24,
                    "a vertex buffer (16 MB from its start assumed)",
                );
                g.dev().cmd_bind_vertex_buffers(sub.main, s, &[b], &[o]);
                last.2[s as usize] = (b, o);
            }
        }
    }
}

/// NXGFX_VIN_SKIP=0: vertex input set up at every draw.
/// (SET-FAST) The dynamic state the draw path last set in one command buffer: a `vkCmdSet*` whose values equal the
/// last ones is not emitted again (Turbo `ds_same`, nxnative `g_ed`; MKW ~30 calls a draw). Keyed by the submission
/// serial: each submission (child segments included) is a freshly begun command buffer, where nothing is set yet.
/// Every graphics pipeline has the same dynamic list (`pipe.rs` `dynamic_states`) but for the pipeline class: a mesh
/// pipeline has no topology / primitive restart (forgotten when the class changes) and only a tessellation pipeline
/// has patch control points (never deduplicated). No other graphics pipeline is bound into these command buffers.
/// Also the stage sets' descriptor-buffer offsets (one universal layout: a pipeline change keeps them bound).
#[derive(Default)]
struct DynShadow {
    serial: u64,
    mesh: Option<bool>,
    vp: Option<[u32; 6]>,
    sc: Option<[i32; 4]>,
    line: Option<()>,
    bias_en: Option<bool>,
    bias: Option<[u32; 3]>,
    bconst: Option<[u32; 4]>,
    dbounds: Option<[u32; 2]>,
    dbt: Option<bool>,
    stencil: Option<[[u32; 3]; 2]>,
    cull: Option<u32>,
    front: Option<i32>,
    topo: Option<i32>,
    depth: Option<(bool, bool, i32)>,
    st_en: Option<bool>,
    sop: Option<[i32; 8]>,
    discard: Option<bool>,
    restart: Option<bool>,
    logic: Option<i32>,
    poly: Option<i32>,
    samples: Option<u32>,
    smask: Option<(u32, u32)>,
    a2c: Option<bool>,
    logic_en: Option<bool>,
    clamp: Option<bool>,
    clip: Option<bool>,
    cons: Option<i32>,
    blend_en: Option<(usize, u32)>,
    blend_eq: Option<(usize, [[i32; 6]; 8])>,
    wmask: Option<(usize, u32, u32)>,
    /// the descriptor-buffer offset bound per set index (stage sets 0..5, the pool set), by bind point
    sets: [[Option<u64>; 8]; 2],
}

impl DynShadow {
    /// The shadow for command buffer `serial` and a pipeline of class `mesh`: empty in a new command buffer; the
    /// states a mesh pipeline lacks are forgotten when the class changes.
    fn begin(&mut self, serial: u64, mesh: bool) {
        if self.serial != serial || !dyn_dedupe_on() {
            *self = DynShadow {
                serial,
                ..Default::default()
            };
        }
        if self.mesh != Some(mesh) {
            self.topo = None;
            self.restart = None;
            self.mesh = Some(mesh);
        }
    }

    /// The set offset bound at (`bp`, `set`) in this command buffer, recorded; false when it is already bound there.
    fn set_offset(&mut self, serial: u64, bp: vk::PipelineBindPoint, set: u32, off: u64) -> bool {
        if self.serial != serial || !dyn_dedupe_on() {
            *self = DynShadow {
                serial,
                ..Default::default()
            };
        }
        let slot = &mut self.sets[(bp == vk::PipelineBindPoint::COMPUTE) as usize][set as usize & 7];
        if *slot == Some(off) {
            return false;
        }
        *slot = Some(off);
        true
    }

    /// Bound descriptor buffers moved: every offset must be set again.
    fn forget_offsets(&mut self) {
        self.sets = Default::default();
    }
}

/// `v` differs from what `slot` last held (recorded): the state is to be set; else `skipped` counts it.
fn dyn_new<T: PartialEq + Copy>(slot: &mut Option<T>, v: T, skipped: &mut u64) -> bool {
    if *slot == Some(v) {
        *skipped += 1;
        return false;
    }
    *slot = Some(v);
    true
}

#[cfg(test)]
mod dyn_shadow_tests {
    use super::{dyn_new, DynShadow};
    use ash::vk;

    /// A state equal to the command buffer's is skipped; a new command buffer, a changed value or (for topology and
    /// primitive restart) a change of pipeline class sets it again.
    #[test]
    fn states_are_set_once_per_command_buffer_and_value() {
        let mut d = DynShadow::default();
        let mut sk = 0;
        d.begin(7, false);
        assert!(dyn_new(&mut d.cull, 2, &mut sk));
        assert!(!dyn_new(&mut d.cull, 2, &mut sk));
        assert!(dyn_new(&mut d.cull, 1, &mut sk));
        assert!(dyn_new(&mut d.topo, 3, &mut sk));
        assert!(!dyn_new(&mut d.topo, 3, &mut sk));
        assert_eq!(sk, 2);
        // a mesh draw between: its pipeline has no topology, the next ordinary draw sets it again (cull is kept)
        d.begin(7, true);
        d.begin(7, false);
        assert!(dyn_new(&mut d.topo, 3, &mut sk));
        assert!(!dyn_new(&mut d.cull, 1, &mut sk));
        // another command buffer holds nothing
        d.begin(8, false);
        assert!(dyn_new(&mut d.cull, 1, &mut sk));
    }

    /// Set offsets: the same offset at the same set is bound once per command buffer and descriptor-buffer binding.
    #[test]
    fn set_offsets_are_bound_once_until_the_buffers_move() {
        let g = vk::PipelineBindPoint::GRAPHICS;
        let mut d = DynShadow::default();
        assert!(d.set_offset(3, g, 1, 4096));
        assert!(!d.set_offset(3, g, 1, 4096));
        assert!(d.set_offset(3, g, 0, 4096));
        assert!(d.set_offset(3, g, 1, 8192));
        d.forget_offsets();
        assert!(d.set_offset(3, g, 1, 8192));
        assert!(d.set_offset(4, g, 1, 8192));
    }
}

/// `NXGFX_DYN_DEDUPE=0`: every dynamic state and set offset is set at every draw, as before SET-FAST.
fn dyn_dedupe_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_DYN_DEDUPE").as_deref() != Ok("0"))
}

fn vin_skip_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_VIN_SKIP").as_deref() != Ok("0"))
}

/// The indirect count is GPU-owned: the residency lookahead cannot require bytes beyond the backing window.
/// vkCmdBindIndexBuffer itself binds the buffer tail, not a range of this size. Direct draws keep their old span.
fn index_binding_span(indirect: bool, count: i32, index_bytes: u64, room: u64) -> Option<u64> {
    if !matches!(index_bytes, 1 | 2 | 4) {
        return None;
    }
    if indirect {
        let n = room.min(1 << 20) / index_bytes * index_bytes;
        (n != 0).then_some(n)
    } else {
        Some((count.max(0) as u64 * index_bytes).max(1).min(1 << 20))
    }
}

fn conservative_raster_mode(on: bool) -> vk::ConservativeRasterizationModeEXT {
    if on {
        vk::ConservativeRasterizationModeEXT::OVERESTIMATE
    } else {
        vk::ConservativeRasterizationModeEXT::DISABLED
    }
}

/// One-run raster comparison for a selected VS's color-writing EQUAL pass only. Native until AT+STEP, then
/// depth off, culling off, both off, and native again (each phase STEP seconds). The prepass is not selected.
/// NXGFX_RASTER_PROBE_VS=<key>, NXGFX_RASTER_PROBE_AT_S=100, NXGFX_RASTER_PROBE_STEP_S=5.
fn raster_probe(qs: &QState) -> Option<(u8, u8)> {
    struct Config {
        key: [u8; 8],
        start: f64,
        step: f64,
    }
    static C: std::sync::OnceLock<Option<Config>> = std::sync::OnceLock::new();
    let c = C
        .get_or_init(|| {
            let text = std::env::var("NXGFX_RASTER_PROBE_VS").ok()?;
            if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let mut key = [0; 8];
            for (i, b) in key.iter_mut().enumerate() {
                *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
            }
            let start = std::env::var("NXGFX_RASTER_PROBE_AT_S")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(100.0);
            let step = std::env::var("NXGFX_RASTER_PROBE_STEP_S")
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(5.0);
            if !start.is_finite() || start < 0.0 || !step.is_finite() || step < 1.0 {
                return None;
            }
            Some(Config { key, start, step })
        })
        .as_ref()?;
    if qs.prog[0].as_ref()?.key != c.key
        || qs.chmask & 0xf == 0
        || qs.pass_formats.1 == 0
        || qs.pass_formats.0[0] == 0
        || qs.ds.get(ds_field::DT) == 0
        || qs.ds.get(ds_field::DW) != 0
        || qs.ds.get(ds_field::DF) != cmp::EQUAL
    {
        return None;
    }
    Some(raster_probe_phase(crate::log::elapsed(), c.start, c.step))
}

fn raster_probe_phase(now: f64, start: f64, step: f64) -> (u8, u8) {
    let phase = (((now - start).max(0.0) / step).floor() as u8).min(4);
    (
        phase,
        match phase {
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 0,
        },
    )
}

fn raster_probe_index(qs: &QState, d: &p_draw_idx, room: u64, span: Option<u64>, resolved: bool) {
    let Some((phase, _)) = raster_probe(qs) else {
        return;
    };
    static SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let bit = 1 << phase;
    if SEEN.fetch_or(bit, std::sync::atomic::Ordering::Relaxed) & bit != 0 {
        return;
    }
    let vs = qs.prog[0].as_ref().unwrap();
    let bound = qs.vin_last.borrow();
    let attrs: Vec<_> = vs
        .inputs
        .iter()
        .map(|&(loc, kind)| {
            let a = va_st(
                qs.vattr
                    .get(loc as usize)
                    .filter(|_| (loc as usize) < qs.nvattr)
                    .copied()
                    .unwrap_or(0),
            );
            let s = a.stream().min(15) as usize;
            let binding = if a.fmt() == 0 { 31 } else { s };
            let (buffer, offset) = bound.2[binding];
            (
                loc,
                kind,
                a.fmt(),
                a.offset(),
                binding,
                if binding == 31 {
                    0
                } else {
                    qs.vstream[s].stride
                },
                qs.vbuf[s],
                vk::Handle::as_raw(buffer),
                offset,
                ZERO.get().is_some_and(|z| z.buf == buffer),
            )
        })
        .collect();
    crate::vklog!("raster probe phase {phase}: index resolved {resolved}, indirect {:#x}, ibuf {:#x} type {} room {room:#x} residency {span:x?}; attrs (location,source-kind,format,offset,binding,stride,(guest,size),VkBuffer,buffer-offset,zero-fallback) {attrs:x?}", d.ind, d.ibuf, d.itype);
}

/// Index data of a quads draw as triangles (u32), from a vertex range or from the game's index buffer.
fn quads_indices(n: u32, src: Option<(&[u8], i32)>) -> Vec<u32> {
    let get = |i: u32| -> u32 {
        match src {
            None => i,
            Some((b, ty)) => match ty {
                index_type::U8 => b.get(i as usize).copied().unwrap_or(0) as u32,
                index_type::U16 => {
                    u16::from_le_bytes([b[2 * i as usize], b[2 * i as usize + 1]]) as u32
                }
                _ => u32::from_le_bytes(b[4 * i as usize..4 * i as usize + 4].try_into().unwrap()),
            },
        }
    };
    let mut v = Vec::with_capacity((n / 4 * 6) as usize);
    for q in 0..n / 4 {
        let b = q * 4;
        v.extend_from_slice(&[
            get(b),
            get(b + 1),
            get(b + 2),
            get(b),
            get(b + 2),
            get(b + 3),
        ]);
    }
    v
}

fn draw(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: p_draw) {
    if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
        p.next_frame();
    }
    if d.ind == 0 && d.prim != prim::QUADS {
        if let Some(vs) = qs.prog[0].as_ref() {
            if let Some(p) = super::gmem::probe::arm(vs.key, d.first, d.count, qs.ssbo[0][0].0) {
                *qs.raw_probe.borrow_mut() = Some(p);
            }
        }
    }
    checkpoint(g, sub, qs, d.ind == 0, || {
        format!(
            "a draw of {} vertices x{}{}",
            d.count,
            d.instances,
            if d.ind != 0 {
                format!(", indirect at {:#x}", d.ind)
            } else {
                String::new()
            }
        )
    });
    let inst = if d.instances <= 0 {
        1
    } else {
        d.instances as u32
    };
    if d.ind == 0 && super::indlog::on() {
        let keys = format!(
            "vs {} ps {}",
            super::indlog::hex(qs.prog[0].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
        );
        super::indlog::direct(sub, "ddraw", &keys, [d.count as u32, inst, d.first as u32]);
    }
    append::draw(g, sub, qs, d.ind, false);
    let rec = if d.ind != 0 {
        clamped_draw_record(g, sub, qs, d.ind, 16)
    } else {
        None
    };
    if !draw_setup(g, sub, qs, d.prim, d.base_instance as u32) {
        if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
            p.skipped();
        }
        return;
    }
    if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
        if let (Some(vs), Some((_, info, zero))) = (
            qs.prog[0].as_ref(),
            qs.raw_probe_source
                .get()
                .filter(|(serial, _, _)| *serial == sub.serial),
        ) {
            p.source_binding(&vs.key, info, zero);
        }
    }
    if passdump::active() {
        super::framelog::verts(d.count as u64, inst as u64, d.ind != 0);
    }
    let dev = g.dev();
    if d.ind != 0 {
        if let Some((b, o)) = rec {
            stale_check(sub, b, "an indirect draw record");
            use_note(sub, b, o, 16, "an indirect draw record");
            unsafe { dev.cmd_draw_indirect(sub.main, b, o, 1, 16) };
        }
        return;
    }
    if d.prim == prim::QUADS {
        let idx = quads_indices(d.count as u32, None);
        let bytes =
            unsafe { core::slice::from_raw_parts(idx.as_ptr() as *const u8, idx.len() * 4) };
        let (b, o) = sub.stage_bytes(g, bytes);
        unsafe {
            dev.cmd_bind_index_buffer(sub.main, b, o, vk::IndexType::UINT32);
            dev.cmd_draw_indexed(
                sub.main,
                idx.len() as u32,
                inst,
                0,
                d.first,
                d.base_instance as u32,
            );
        }
        return;
    }
    if d.prim == prim::LINE_LOOP {
        crate::log::red_once("LINE_LOOP drawn as a line strip (the closing segment is missing)");
    }
    unsafe {
        dev.cmd_draw(
            sub.main,
            d.count as u32,
            inst,
            d.first as u32,
            d.base_instance as u32,
        )
    };
    if let Some(p) = qs.raw_probe.borrow_mut().as_mut() {
        if let Some(vs) = qs.prog[0].as_ref() {
            p.issued(&vs.key);
        }
    }
}

fn draw_idx(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: p_draw_idx) {
    checkpoint(g, sub, qs, d.ind == 0, || {
        format!(
            "an indexed draw of {} indices x{}{}",
            d.count,
            d.instances,
            if d.ind != 0 {
                format!(", indirect at {:#x}", d.ind)
            } else {
                String::new()
            }
        )
    });
    let inst = if d.instances <= 0 {
        1
    } else {
        d.instances as u32
    };
    let isz = match d.itype {
        index_type::U8 => 1u64,
        index_type::U16 => 2,
        _ => 4,
    };
    if d.ind == 0 && super::indlog::on() {
        let keys = format!(
            "vs {} ps {}",
            super::indlog::hex(qs.prog[0].as_ref().map(|m| &m.key)),
            super::indlog::hex(qs.prog[1].as_ref().map(|m| &m.key))
        );
        super::indlog::direct(sub, "ddraw", &keys, [d.count as u32, inst, d.base_vertex as u32]);
    }
    append::draw(g, sub, qs, d.ind, true);
    let rec = if d.ind != 0 {
        clamped_draw_record(g, sub, qs, d.ind, 20)
    } else {
        None
    };
    if !draw_setup(g, sub, qs, d.prim, d.base_instance as u32) {
        return;
    }
    if passdump::active() {
        super::framelog::verts(d.count as u64, inst as u64, d.ind != 0);
    }
    let dev = g.dev();
    if d.prim == prim::QUADS && d.ind == 0 {
        let src = unsafe {
            core::slice::from_raw_parts(d.ibuf as *const u8, (d.count as u64 * isz) as usize)
        };
        let idx = quads_indices(d.count as u32, Some((src, d.itype)));
        let bytes =
            unsafe { core::slice::from_raw_parts(idx.as_ptr() as *const u8, idx.len() * 4) };
        let (b, o) = sub.stage_bytes(g, bytes);
        unsafe {
            dev.cmd_bind_index_buffer(sub.main, b, o, vk::IndexType::UINT32);
            dev.cmd_draw_indexed(
                sub.main,
                idx.len() as u32,
                inst,
                0,
                d.base_vertex,
                d.base_instance as u32,
            );
        }
        return;
    }
    let ity = match d.itype {
        index_type::U8 if g.d.caps.index_u8 => vk::IndexType::UINT8_EXT,
        index_type::U16 => vk::IndexType::UINT16,
        index_type::U32 => vk::IndexType::UINT32,
        _ => {
            // u8 indices widened to u16 on the CPU
            let src = unsafe {
                core::slice::from_raw_parts(d.ibuf as *const u8, d.count.max(0) as usize)
            };
            let w: Vec<u16> = src.iter().map(|&b| b as u16).collect();
            let bytes =
                unsafe { core::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2) };
            let (b, o) = sub.stage_bytes(g, bytes);
            unsafe {
                dev.cmd_bind_index_buffer(sub.main, b, o, vk::IndexType::UINT16);
                dev.cmd_draw_indexed(
                    sub.main,
                    d.count as u32,
                    inst,
                    0,
                    d.base_vertex,
                    d.base_instance as u32,
                );
            }
            return;
        }
    };
    if qs.prim_restart.0 {
        let all = match d.itype {
            index_type::U8 => 0xff,
            index_type::U16 => 0xffff,
            _ => u32::MAX,
        };
        if qs.prim_restart.1 != all && qs.prim_restart.1 != u32::MAX {
            crate::log::red_once("primitive restart with an index other than all ones");
        }
    }
    let room = if d.ind != 0 {
        room_cached(d.ibuf)
    } else {
        0
    };
    let span = index_binding_span(d.ind != 0, d.count, isz, room);
    let resolved = span.and_then(|n| resolve_cached(g, sub, d.ibuf, n));
    raster_probe_index(qs, &d, room, span, resolved.is_some());
    let Some((ib, io, _)) = resolved else {
        return;
    };
    let n = span.unwrap();
    unsafe {
        stale_check(sub, ib, "an index buffer");
        use_note(sub, ib, io, n.max(1).min(1 << 20), "an index buffer");
        dev.cmd_bind_index_buffer(sub.main, ib, io, ity);
        if d.ind != 0 {
            if let Some((b, o)) = rec {
                stale_check(sub, b, "an indexed indirect record");
                dev.cmd_draw_indexed_indirect(sub.main, b, o, 1, 20);
            }
        } else {
            dev.cmd_draw_indexed(
                sub.main,
                d.count as u32,
                inst,
                0,
                d.base_vertex,
                d.base_instance as u32,
            );
        }
    }
}

const DKB_NDSR: crate::nvn::prog::ShaderKey = 0x14a8aaf3e0a9edbdu64.to_be_bytes();

#[derive(Clone, Copy)]
struct NdsrImage {
    format: vk::Format,
    ty: vk::ImageType,
    extent: vk::Extent3D,
    samples: vk::SampleCountFlags,
    usage: vk::ImageUsageFlags,
}

fn ndsr_copy_plan(
    key: crate::nvn::prog::ShaderKey,
    source: NdsrImage,
    destination: NdsrImage,
) -> Option<vk::Filter> {
    (key == DKB_NDSR
        && source.format == vk::Format::B10G11R11_UFLOAT_PACK32
        && destination.format == source.format
        && source.ty == vk::ImageType::TYPE_2D
        && destination.ty == vk::ImageType::TYPE_2D
        && source.samples == vk::SampleCountFlags::TYPE_1
        && destination.samples == vk::SampleCountFlags::TYPE_1
        && source.extent.width > 0
        && source.extent.height > 0
        && destination.extent.width > 0
        && destination.extent.height > 0
        && source.usage.contains(vk::ImageUsageFlags::TRANSFER_SRC)
        && destination
            .usage
            .contains(vk::ImageUsageFlags::TRANSFER_DST))
    .then_some(vk::Filter::LINEAR)
}

/// DKB's terminal NDSR shader is a tensor-core network. The translated kernel leaves its correctly bound output
/// black; nxnative's NDSR path likewise substitutes an ordered image blit for terminal network execution.
fn dkb_ndsr_copy(g: &Gpu, sub: &mut Sub, qs: &QState, cs: &Module, dispatch: [u32; 3]) -> bool {
    if cs.key != DKB_NDSR {
        return false;
    }
    let st = cs.stage as usize;
    let (c0, c2, _, _) = qs.banks(g, sub, st, dispatch, 0, [(true, false); 2], true);
    let tb = pool_bases(qs).0;
    let id_of = |handle: u32, cbuf_slot: i32| {
        let word = handle_word(qs, st, cs, &c0, &c2, cbuf_slot, handle);
        (word & 0xfffff) as i32 + tb
    };
    let source_id = cs.res.iter().find_map(|(_, r)| match r {
        Res::Tex {
            handle,
            cbuf_slot,
            ty,
        } if *ty != 2 => Some(id_of(*handle, *cbuf_slot)),
        _ => None,
    });
    let destination_id = cs.res.iter().find_map(|(_, r)| match r {
        Res::Img {
            handle,
            cbuf_slot,
            ty,
            ..
        } if *ty != 2 => Some(id_of(*handle, *cbuf_slot)),
        _ => None,
    });
    let (Some(source_id), Some(destination_id)) = (source_id, destination_id) else {
        return false;
    };
    g.materialize(source_id);
    g.materialize(destination_id);
    let (Some((source_serial, _)), Some((destination_serial, _))) =
        (g.tables.tex_at(source_id), g.tables.tex_at(destination_id))
    else {
        return false;
    };
    let mut imgs = g.images.lock().unwrap();
    let source_serial = imgs.live(source_serial);
    let destination_serial = imgs.live(destination_serial);
    if source_serial == destination_serial {
        return false;
    }
    g.prepare_image(&mut imgs, source_serial, sub);
    g.prepare_image(&mut imgs, destination_serial, sub);
    let Some(source) = imgs.by_serial.get(&source_serial) else {
        return false;
    };
    let Some(destination) = imgs.by_serial.get(&destination_serial) else {
        return false;
    };
    let source_desc = NdsrImage {
        format: source.format,
        ty: source.ty,
        extent: source.extent,
        samples: source.samples,
        usage: source.usage,
    };
    let destination_desc = NdsrImage {
        format: destination.format,
        ty: destination.ty,
        extent: destination.extent,
        samples: destination.samples,
        usage: destination.usage,
    };
    let Some(mut filter) = ndsr_copy_plan(cs.key, source_desc, destination_desc) else {
        return false;
    };
    let features = g.d.format_features(source_desc.format);
    if !features.contains(vk::FormatFeatureFlags::BLIT_SRC | vk::FormatFeatureFlags::BLIT_DST) {
        return false;
    }
    if !features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR) {
        filter = vk::Filter::NEAREST;
    }
    let (source_image, destination_image) = (source.image, destination.image);
    let layer = vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    let blit = vk::ImageBlit {
        src_subresource: layer,
        src_offsets: [
            vk::Offset3D::default(),
            vk::Offset3D {
                x: source_desc.extent.width as i32,
                y: source_desc.extent.height as i32,
                z: 1,
            },
        ],
        dst_subresource: layer,
        dst_offsets: [
            vk::Offset3D::default(),
            vk::Offset3D {
                x: destination_desc.extent.width as i32,
                y: destination_desc.extent.height as i32,
                z: 1,
            },
        ],
    };
    super::queue::full_barrier(g, sub.main);
    unsafe {
        g.dev().cmd_blit_image(
            sub.main,
            source_image,
            vk::ImageLayout::GENERAL,
            destination_image,
            vk::ImageLayout::GENERAL,
            &[blit],
            filter,
        )
    };
    super::queue::full_barrier(g, sub.main);
    g.tex_gpu_written(&mut imgs, destination_serial);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        crate::vklog!(
            "DKB NDSR: terminal network replaced by ordered scene blit, ser{source_serial} {}x{} -> ser{destination_serial} {}x{}",
            source_desc.extent.width,
            source_desc.extent.height,
            destination_desc.extent.width,
            destination_desc.extent.height,
        )
    });
    true
}

#[cfg(test)]
mod ndsr_output_tests {
    use super::{ndsr_copy_plan, NdsrImage, DKB_NDSR};
    use ash::vk;

    fn image(w: u32, h: u32, usage: vk::ImageUsageFlags) -> NdsrImage {
        NdsrImage {
            format: vk::Format::B10G11R11_UFLOAT_PACK32,
            ty: vk::ImageType::TYPE_2D,
            extent: vk::Extent3D {
                width: w,
                height: h,
                depth: 1,
            },
            samples: vk::SampleCountFlags::TYPE_1,
            usage,
        }
    }

    #[test]
    fn dkb_terminal_ndsr_copies_exact_sampled_input_to_storage_output() {
        let source = image(
            1440,
            810,
            vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_SRC,
        );
        let destination = image(
            2880,
            1620,
            vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_DST,
        );

        assert_eq!(
            ndsr_copy_plan(DKB_NDSR, source, destination),
            Some(vk::Filter::LINEAR)
        );
        assert_eq!(ndsr_copy_plan([0; 8], source, destination), None);
        assert_eq!(
            ndsr_copy_plan(
                DKB_NDSR,
                source,
                image(2880, 1620, vk::ImageUsageFlags::STORAGE),
            ),
            None,
            "an output that cannot receive the ordered write must run no host substitution"
        );
    }
}

fn compute_image_ids(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    cs: &Module,
    dispatch: [u32; 3],
) -> (Vec<(i32, u32, i32)>, Vec<(i32, u32, i32)>) {
    let st = cs.stage as usize;
    let (c0, c2, _, _) = qs.banks(g, sub, st, dispatch, 0, [(true, false); 2], true);
    let tb = pool_bases(qs).0;
    let id = |handle: u32, cbuf_slot: i32| {
        if !matches!(tex_slots(cbuf_slot).0, -1 | 2) { return 0; }
        let word = handle_word(qs, st, cs, &c0, &c2, cbuf_slot, handle);
        (word & 0xfffff) as i32 + tb
    };
    let mut textures = Vec::new();
    let mut images = Vec::new();
    for (_, resource) in &cs.res {
        match resource {
            Res::Tex {
                handle,
                cbuf_slot,
                ty,
            } => textures.push((*cbuf_slot, *handle, if *ty == 3 { id(*handle, *cbuf_slot) } else { 0 })),
            Res::Img {
                handle,
                cbuf_slot,
                ty,
                fmt,
            } => images.push((*cbuf_slot, *handle, if *ty == 3 && *fmt == 0 { id(*handle, *cbuf_slot) } else { 0 })),
            _ => {}
        }
    }
    (textures, images)
}

fn compute_snapshot(
    g: &Gpu,
    sub: &mut Sub,
    qs: &QState,
    shader: Arc<Module>,
    dispatch: p_dispatch,
) -> ComputeSnapshot {
    let dimensions = [
        dispatch.x.max(0) as u32,
        dispatch.y.max(0) as u32,
        dispatch.z.max(0) as u32,
    ];
    let (texture_ids, image_ids) = compute_image_ids(g, sub, qs, &shader, dimensions);
    let owner = |(bank, handle, id)| {
        let captured = g.tables.capture_texture(id, |serial| {
            let imgs = g.images.lock().unwrap();
            imgs.by_serial.get(&serial).and_then(|im| im.backing_creation()).map(|c| c.id)
        });
        (bank, handle, captured)
    };
    let textures = texture_ids.into_iter().map(owner).collect();
    let images = image_ids.into_iter().map(owner).collect();
    ComputeSnapshot {
        shader,
        dispatch,
        ubo: qs.ubo[5],
        ssbo: qs.ssbo[5],
        tex: qs.tex[5],
        samp: qs.samp[5],
        img: qs.img[5],
        tex_pool: qs.tex_pool,
        samp_pool: qs.samp_pool,
        push: qs.push[1],
        pool_generation: super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire),
        textures,
        images,
    }
}

fn replay_compute_snapshot(g: &Gpu, sub: &mut Sub, qs: &mut QState, s: &ComputeSnapshot) {
    let saved = (
        qs.prog[5].clone(),
        qs.ubo[5],
        qs.ssbo[5],
        qs.tex[5],
        qs.samp[5],
        qs.img[5],
        qs.tex_pool,
        qs.samp_pool,
        qs.push[1],
    );
    qs.prog[5] = Some(s.shader.clone());
    qs.ubo[5] = s.ubo;
    qs.ssbo[5] = s.ssbo;
    qs.tex[5] = s.tex;
    qs.samp[5] = s.samp;
    qs.img[5] = s.img;
    qs.tex_pool = s.tex_pool;
    qs.samp_pool = s.samp_pool;
    qs.push[1] = s.push;
    qs.bump0(5);
    qs.bump2(5);
    qs.pgen = new_bgen();
    dispatch_guest(g, sub, qs, s.dispatch);
    (
        qs.prog[5],
        qs.ubo[5],
        qs.ssbo[5],
        qs.tex[5],
        qs.samp[5],
        qs.img[5],
        qs.tex_pool,
        qs.samp_pool,
        qs.push[1],
    ) = saved;
    qs.bump0(5);
    qs.bump2(5);
    qs.pgen = new_bgen();
}

fn flush_ndve(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    let pending = std::mem::take(&mut qs.ndve.pending);
    super::newndve::prepare::replay_in_order(pending, |snapshot| {
        replay_compute_snapshot(g, sub, qs, snapshot);
    });
}

fn ndve_image_binding(
    g: &Gpu,
    _sub: &mut Sub,
    binding: super::tables::CapturedTexture,
    format: vk::Format,
    sampled: bool,
    storage: bool,
) -> Option<super::newndve::ImageBinding> {
    let captured = binding.registration;
    let (id, serial, registered, generation) = (captured.id, captured.serial, captured.view, binding.creation);
    if g.tables.registration_at(id) != Some(captured) || serial == 0 || generation == 0 { return None; }
    // Observation only: no materialization, upload, storage upgrade or write intent.
    // A cold/aliased/replaced backing has no proof and must use the ordinary guest path.
    let imgs = g.images.lock().unwrap();
    let image = imgs.by_serial.get(&serial)?;
    if image.format != format || image.needs_init || image.needs_upload
        || image.alias_of.is_some() || image.backing_creation()?.id != generation
        || image.sparse.is_some() || image.ty != vk::ImageType::TYPE_2D
        || image.extent.depth != 1 || image.samples != vk::SampleCountFlags::TYPE_1
        || image.scale != 1.0 { return None; }
    let view = |storage| {
        let key = super::image::ViewKey { view: registered.unwrap_or_default(),
            has: registered.is_some(), attach: false, storage };
        let v = image.prepared_view(&key)?;
        let want_format = if storage { super::image::unorm_twin(format).unwrap_or(format) } else { format };
        (v.format == want_format.as_raw() && v.view_type == vk::ImageViewType::TYPE_2D.as_raw()
            && v.aspect == vk::ImageAspectFlags::COLOR.as_raw()
            && v.base_level == 0 && v.levels == 1 && v.base_layer == 0 && v.layers == 1
            && v.components == [vk::ComponentSwizzle::IDENTITY.as_raw(); 4]).then_some(v.view)
    };
    let sampled_view = if sampled { view(false)? } else { 0 };
    let storage_view = if storage { view(true)? } else { 0 };
    let resolved = super::newndve::ImageBinding {
        id,
        serial,
        width: image.extent.width,
        height: image.extent.height,
        format: image.format.as_raw(),
        image: vk::Handle::as_raw(image.image),
        sampled_view,
        storage_view,
        usage: image.usage.as_raw(),
        generation,
        guest: super::newndve::Span { address: image.tex.mem as u64, size: image.tex.l.size },
    };
    drop(imgs);
    (g.tables.registration_at(id) == Some(captured)).then_some(resolved)
}

fn ndve_operand_image(
    g: &Gpu,
    sub: &mut Sub,
    ids: &[(i32, u32, Option<super::tables::CapturedTexture>)],
    register: u32,
    image: bool,
    width: u32,
    height: u32,
    format: vk::Format,
    sampled: bool,
    storage: bool,
) -> Option<super::newndve::ImageBinding> {
    let binding = super::newndve::prepare::operand(ids.iter().copied(), image, register).ok()??;
    ndve_image_binding(g, sub, binding, format, sampled, storage)
        .filter(|b| b.width == width && b.height == height)
}

fn ndve_registration_captures(network: &[ComputeSnapshot], resampler: &ComputeSnapshot)
    -> Result<[super::tables::CapturedTexture; 6], String> {
    let first = network.first().ok_or("missing first NDVE dispatch")?;
    let last = network.last().ok_or("missing terminal NDVE dispatch")?;
    let role = |s: &ComputeSnapshot, image, register| {
        let entries = if image { &s.images } else { &s.textures };
        super::newndve::prepare::operand(entries.iter().copied(), image, register)
            .map_err(str::to_string)?.ok_or_else(|| "uncaptured NDVE registration".to_string())
    };
    Ok([role(first, false, 1)?, role(last, false, 4)?, role(last, true, 0)?,
        role(resampler, false, 0)?, role(resampler, false, 3)?, role(resampler, true, 1)?])
}

fn ndve_frame_resources(
    g: &Gpu,
    sub: &mut Sub,
    network: &[ComputeSnapshot],
    resampler: &ComputeSnapshot,
) -> Result<super::newndve::FrameResources, &'static str> {
    if network.len() != super::newndve::NETWORK_DISPATCHES || resampler.dispatch.ind != 0
        || resampler.dispatch.x <= 0 || resampler.dispatch.y <= 0 || resampler.dispatch.z <= 0 {
        return Err("incomplete network or indirect/empty resampler");
    }
    let generation = super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire);
    if network.iter().chain(std::iter::once(resampler)).any(|s| s.pool_generation != generation) {
        return Err("NDVE pool backing changed during capture");
    }
    let first = &network[0];
    let terminal = &network[network.len() - 1];
    let picture = ndve_operand_image(
        g,
        sub,
        &first.textures,
        1, false,
        1920,
        1080,
        vk::Format::R8G8B8A8_UNORM,
        true,
        false,
    )
    .ok_or("first layer picture")?;
    let terminal_picture = ndve_operand_image(
        g,
        sub,
        &terminal.textures,
        4, false,
        1920,
        1080,
        vk::Format::R8G8B8A8_UNORM,
        true,
        false,
    )
    .ok_or("terminal picture")?;
    if terminal_picture.id != picture.id || terminal_picture.serial != picture.serial {
        return Err("picture identity changed");
    }
    let network_output = ndve_operand_image(
        g,
        sub,
        &terminal.images,
        0, true,
        1920,
        1080,
        vk::Format::A2B10G10R10_UNORM_PACK32,
        false,
        true,
    )
    .ok_or("network output")?;
    let resample_picture = ndve_operand_image(
        g,
        sub,
        &resampler.textures,
        0, false,
        1920,
        1080,
        vk::Format::A2B10G10R10_UNORM_PACK32,
        true,
        false,
    )
    .ok_or("resampler picture")?;
    if resample_picture.id != network_output.id
        || resample_picture.serial != network_output.serial
        || resample_picture.image != network_output.image
    {
        return Err("resampler input ownership");
    }
    let network_output = super::newndve::ImageBinding {
        sampled_view: resample_picture.sampled_view,
        ..network_output
    };
    let dither = ndve_operand_image(
        g,
        sub,
        &resampler.textures,
        3, false,
        512,
        512,
        vk::Format::A2B10G10R10_UNORM_PACK32,
        true,
        false,
    )
    .ok_or("dither image")?;
    let final_output = ndve_operand_image(
        g,
        sub,
        &resampler.images,
        1, true,
        2560,
        1440,
        vk::Format::R8G8B8A8_SRGB,
        false,
        true,
    )
    .ok_or("resampler output")?;
    let mut constants = [0; 96];
    constants.copy_from_slice(&resampler.push[..96]);
    let resources = super::newndve::FrameResources {
        picture,
        network_output,
        dither,
        final_output,
        resample_weights: super::newndve::Span {
            address: resampler.ssbo[2].0,
            size: resampler.ssbo[2].1,
        },
        constants,
    };
    if let Err(reason) = resources.validate(picture.id) {
        crate::log::red_once(&format!(
            "NDVE resolved resources rejected ({reason}): {resources:?}"
        ));
        return Err(reason);
    }
    Ok(resources)
}

fn ndve_info(
    g: &Gpu,
    sub: &mut Sub,
    address: u64,
    size: u64,
) -> Result<vk::DescriptorBufferInfo, String> {
    let _ = sub;
    let (buffer, offset) = super::mem::prepared_span(g, address, size)
        .ok_or_else(|| format!("guest range {address:#x}+{size:#x}"))?;
    Ok(vk::DescriptorBufferInfo {
        buffer,
        offset,
        range: size,
    })
}

fn ndve_scratch(g: &Gpu, sub: &mut Sub, size: u64) -> Result<vk::DescriptorBufferInfo, String> {
    let (buffer, offset) = sub
        .gpu_scratch(g, size)
        .ok_or_else(|| format!("scratch allocation {size:#x}"))?;
    Ok(vk::DescriptorBufferInfo {
        buffer,
        offset,
        range: size,
    })
}

fn ndve_copy_image_to_buffer(
    g: &Gpu,
    sub: &mut Sub,
    binding: super::newndve::ImageBinding,
    buffer: vk::DescriptorBufferInfo,
) {
    ndve_copy_raw_image(g, sub, vk::Image::from_raw(binding.image), binding.generation, binding.width, binding.height, buffer);
}

fn ndve_copy_raw_image(g: &Gpu, sub: &mut Sub, image: vk::Image, generation: u64, width: u32, height: u32,
    buffer: vk::DescriptorBufferInfo) {
    super::newndve::trace::record(super::newndve::trace::Record {
        serial: sub.serial, kind: 1, groups: [width, height, 1],
        buffers: [[vk::Handle::as_raw(buffer.buffer), buffer.offset, buffer.range], [0; 3], [0; 3], [0; 3], [0; 3]],
        views: [vk::Handle::as_raw(image), 0, 0],
        image_generations: [generation, 0, 0],
        backing_generation: super::mem::POOL_GEN.load(std::sync::atomic::Ordering::Acquire),
        ..Default::default()
    });
    let copy = vk::BufferImageCopy::default()
        .buffer_offset(buffer.offset)
        .image_subresource(
            vk::ImageSubresourceLayers::default()
                .aspect_mask(vk::ImageAspectFlags::COLOR)
                .layer_count(1),
        )
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        });
    unsafe {
        g.dev().cmd_copy_image_to_buffer(
            sub.main,
            image,
            vk::ImageLayout::GENERAL,
            buffer.buffer,
            &[copy],
        )
    };
    super::queue::full_barrier(g, sub.main);
}

struct PreparedNdveFrame {
    resources: super::newndve::FrameResources,
    graph: super::newndve::kernels::PreparedGraph,
    private_network: super::newndve::private_image::PrivateImage,
    private_final: super::newndve::private_image::PrivateImage,
    picture: vk::DescriptorBufferInfo,
    dither: vk::DescriptorBufferInfo,
    network_output: vk::DescriptorBufferInfo,
    final_output: vk::DescriptorBufferInfo,
    comparison: PreparedNdveComparison,
}

impl PreparedNdveFrame {
    fn record(self, g: &Gpu, sub: &mut Sub) -> PreparedNdveComparison {
        use super::newndve::private_image::PrivateImage;
        let network_generation = self.private_network.generation;
        let final_generation = self.private_final.generation;
        let network_image = self.private_network.retain(sub);
        let final_image = self.private_final.retain(sub);
        PrivateImage::initialize(g, sub, network_image);
        PrivateImage::initialize(g, sub, final_image);
        ndve_copy_image_to_buffer(g, sub, self.resources.picture, self.picture);
        ndve_copy_image_to_buffer(g, sub, self.resources.dither, self.dither);
        self.graph.record(g, sub);
        ndve_copy_raw_image(g, sub, network_image, network_generation, 1920, 1080, self.network_output);
        ndve_copy_raw_image(g, sub, final_image, final_generation, 2560, 1440, self.final_output);
        self.comparison
    }
}

struct PreparedNdveComparison {
    kernels: &'static super::newndve::kernels::Kernels<'static>,
    compares: [super::newndve::kernels::PreparedDispatch; 2],
    guest_network: vk::DescriptorBufferInfo,
    guest_final: vk::DescriptorBufferInfo,
    count_buffer: vk::Buffer,
    ptr: usize,
}

fn ndve_host_graph(
    g: &Gpu,
    sub: &mut Sub,
    network: &[ComputeSnapshot],
    resources: super::newndve::FrameResources,
) -> Result<PreparedNdveFrame, String> {
    use super::newndve::kernels::{prepare_graph, GraphBuffers};
    use super::newndve::private_image::PrivateImage;
    // This unconditional gate is independent of recognition and preparation success.
    super::queue::submission_safety::live_ndve_permission()?;
    let picture = ndve_scratch(g, sub, 1920 * 1080 * 4)?;
    let dither = ndve_scratch(g, sub, 512 * 512 * 4)?;
    let network_output = ndve_scratch(g, sub, 1920 * 1080 * 4)?;
    let final_output = ndve_scratch(g, sub, 2560 * 1440 * 4)?;
    let private_network = PrivateImage::new(g, 1920, 1080, vk::Format::A2B10G10R10_UNORM_PACK32)?;
    let private_final = PrivateImage::new(g, 2560, 1440, vk::Format::R8G8B8A8_UNORM)?;
    let offsets = super::newndve::offsets();
    let mut weights = [vk::DescriptorBufferInfo::default(); 12];
    let mut bias = [vk::DescriptorBufferInfo::default(); 12];
    for i in 0..12 {
        let [t, k, n] = super::newndve::LAYERS[i + 1].kernel.shape();
        weights[i] = ndve_info(
            g,
            sub,
            network[0].ssbo[2].0 + offsets[i].0,
            u64::from(t * k * n * 2),
        )?;
        bias[i] = ndve_info(
            g,
            sub,
            network[0].ssbo[2].0 + offsets[i].1,
            u64::from(n * 2),
        )?;
    }
    let resample_weights = ndve_info(g, sub, resources.resample_weights.address, 0x3000)?;
    let graph = prepare_graph(
        g,
        sub,
        GraphBuffers {
            picture,
            network_output,
            final_output,
            dither,
            weights,
            bias,
            resample_weights,
            picture_view: vk::ImageView::from_raw(resources.picture.sampled_view),
            network_sampled_view: private_network.view,
            network_storage_view: private_network.view,
            dither_view: vk::ImageView::from_raw(resources.dither.sampled_view),
            final_storage_view: private_final.view,
            view_generations: [resources.picture.generation, private_network.generation,
                resources.dither.generation, private_final.generation],
        },
    )?;
    let prepared = ndve_prepare_compare(g, sub, network_output, final_output)?;
    // No fallible graph or comparison preparation follows this boundary. Every
    // private image owner transfers before its first use; scratch/pools already
    // belong to this submission. Guest outputs are never graph destinations.
    Ok(PreparedNdveFrame { resources, graph, private_network, private_final,
        picture, dither, network_output, final_output, comparison: prepared })
}

fn ndve_prepare_compare(
    g: &Gpu,
    sub: &mut Sub,
    network: vk::DescriptorBufferInfo,
    final_image: vk::DescriptorBufferInfo,
) -> Result<PreparedNdveComparison, String> {
    let guest_network = ndve_scratch(g, sub, 1920 * 1080 * 4)?;
    let guest_final = ndve_scratch(g, sub, 2560 * 1440 * 4)?;
    let count = g.buffer(
        512,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        MemoryLocation::GpuToCpu,
        "NDVE shadow counters",
    )?;
    let ptr = count.ptr as usize;
    let count_buffer = count.buf;
    // Ownership must precede even the fill, and survive either compare's error.
    // Recorded commands may still reference the buffer when this function returns Err.
    sub.transient.push(count);
    let counter = |offset| vk::DescriptorBufferInfo {
        buffer: count_buffer,
        offset,
        range: 8,
    };
    let a = super::newndve::kernels::prepare_image_compare(
        g,
        sub,
        1920,
        1080,
        false,
        network,
        guest_network,
        counter(0),
    )?;
    let b = super::newndve::kernels::prepare_image_compare(
        g,
        sub,
        2560,
        1440,
        true,
        final_image,
        guest_final,
        counter(256),
    )?;
    Ok(PreparedNdveComparison { kernels: super::newndve::kernels::shared(g)?, compares: [a, b],
        guest_network, guest_final, count_buffer, ptr })
}

fn ndve_shadow_compare(g: &Gpu, sub: &mut Sub, resources: super::newndve::FrameResources,
    prepared: PreparedNdveComparison) {
    ndve_copy_image_to_buffer(g, sub, resources.network_output, prepared.guest_network);
    ndve_copy_image_to_buffer(g, sub, resources.final_output, prepared.guest_final);
    unsafe { g.dev().cmd_fill_buffer(sub.main, prepared.count_buffer, 0, 512, 0) };
    super::queue::full_barrier(g, sub.main);
    for dispatch in prepared.compares { prepared.kernels.issue(sub, dispatch); }
    let ptr = prepared.ptr;
    sub.post.push(Post::Callback(Box::new(move |_| {
        let counts = unsafe { core::slice::from_raw_parts(ptr as *const u32, 66) };
        if counts[0] == 0 && counts[64] == 0 {
            crate::vklog!(
                "NDVE shadow observation: outputs match this frame only; live integration remains quarantined",
            );
        } else {
            crate::log::red(&format!(
                "NDVE guest shadow mismatch: network {} texels (max {}/1023), resampler {} texels (max {}/255)",
                counts[0], counts[1], counts[64], counts[65]
            ));
        }
    })));
}

fn ndve_dispatch(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: p_dispatch) -> bool {
    use super::newndve::{Dispatch, Mode, Span, KEYS, NETWORK_DISPATCHES, WEIGHT_BYTES};
    if super::newndve::mode() == Mode::Off {
        return false;
    }
    let Some(cs) = qs.prog[5].clone() else {
        flush_ndve(g, sub, qs);
        return false;
    };
    let key = u64::from_be_bytes(cs.key);
    if qs.ndve.pending.is_empty() {
        if key == KEYS[1] {
            let snapshot = compute_snapshot(g, sub, qs, cs, d);
            qs.ndve.pending.push(snapshot);
            return true;
        }
        return false;
    }
    let position = qs.ndve.pending.len() + 1;
    if position <= NETWORK_DISPATCHES && key == KEYS[position] {
        let snapshot = compute_snapshot(g, sub, qs, cs, d);
        qs.ndve.pending.push(snapshot);
        return true;
    }
    if position == NETWORK_DISPATCHES + 1 && key == KEYS[13] {
        let final_dispatch = compute_snapshot(g, sub, qs, cs, d);
        let table = Span {
            address: qs.ndve.pending[0].ssbo[2].0,
            size: WEIGHT_BYTES,
        };
        let observed: Vec<_> = qs
            .ndve
            .pending
            .iter()
            .map(|s| Dispatch {
                key: u64::from_be_bytes(s.shader.key),
                weights: Span {
                    address: s.ssbo[2].0,
                    size: s.ssbo[2].1,
                },
                bias: Span {
                    address: s.ssbo[3].0,
                    size: s.ssbo[3].1,
                },
                groups: [
                    s.dispatch.x.max(0) as u32,
                    s.dispatch.y.max(0) as u32,
                    s.dispatch.z.max(0) as u32,
                ],
                indirect: s.dispatch.ind != 0,
            })
            .collect();
        if let Err(reason) = super::newndve::validate_sequence(&observed, table) {
            crate::log::red_once(&format!(
                "NDVE frame preflight failed ({reason}); all guest dispatches replayed"
            ));
            flush_ndve(g, sub, qs);
            replay_compute_snapshot(g, sub, qs, &final_dispatch);
            return true;
        }
        let prepared = ndve_registration_captures(&qs.ndve.pending, &final_dispatch).and_then(|captures| {
            g.tables.prepare_captured(&captures, || {
                let resources = ndve_frame_resources(g, sub, &qs.ndve.pending, &final_dispatch)
                    .map_err(str::to_string)?;
                let host = ndve_host_graph(g, sub, &qs.ndve.pending, resources)?;
                Ok((resources, host))
            })
        });
        let ((resources, host), epoch) = match prepared {
            Ok(prepared) => prepared,
            Err(reason) => {
                crate::log::red_once(&format!(
                    "NDVE host graph preflight failed ({reason}); all guest dispatches replayed"
                ));
                flush_ndve(g, sub, qs);
                replay_compute_snapshot(g, sub, qs, &final_dispatch);
                return true;
            }
        };
        // A matching frame cannot certify later resources, weights or frames.
        // Replacement is quarantined; no global one-frame certification latch.
        if !g.tables.registration_unchanged(epoch) {
            flush_ndve(g, sub, qs);
            replay_compute_snapshot(g, sub, qs, &final_dispatch);
            return true;
        }
        let host = host.record(g, sub);
        flush_ndve(g, sub, qs);
        replay_compute_snapshot(g, sub, qs, &final_dispatch);
        // Registration can change concurrently while guest replay acquires images.
        // Never hold a table lock across replay. The monotonic epoch detects even
        // change-and-restore and withholds the entire shadow observation on change.
        if g.tables.registration_unchanged(epoch) {
            ndve_shadow_compare(g, sub, resources, host);
        }
        return true;
    }
    flush_ndve(g, sub, qs);
    if key == KEYS[1] {
        let snapshot = compute_snapshot(g, sub, qs, cs, d);
        qs.ndve.pending.push(snapshot);
        true
    } else {
        false
    }
}

fn dispatch(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: p_dispatch) {
    if ndve_dispatch(g, sub, qs, d) {
        return;
    }
    dispatch_guest(g, sub, qs, d);
}

fn dispatch_guest(g: &Gpu, sub: &mut Sub, qs: &mut QState, d: p_dispatch) {
    super::queue::wait_diag::phase("dispatch: end pass");
    let ck = checkpoint(g, sub, qs, false, || {
        format!(
            "a dispatch of {}x{}x{} groups{}",
            d.x,
            d.y,
            d.z,
            if d.ind != 0 {
                format!(", indirect at {:#x}", d.ind)
            } else {
                String::new()
            }
        )
    });
    end_pass(g, sub, qs);
    let Some(cs) = qs.prog[5].clone() else {
        crate::log::red_once("dispatch with no compute shader bound");
        return;
    };
    // This is also used to replay immutable NDVE snapshots after a failed preflight.
    super::newndve::before_dispatch(u64::from_be_bytes(cs.key));
    let dimensions = [d.x.max(0) as u32, d.y.max(0) as u32, d.z.max(0) as u32];
    if d.ind == 0 && dkb_ndsr_copy(g, sub, qs, &cs, dimensions) {
        super::perf::inc(super::perf::C::Dispatches);
        return;
    }
    // an indirect dispatch's group counts held to the device's limits, before the dispatch's own bindings
    super::queue::wait_diag::phase("dispatch: indirect/storage preparation");
    let ind = if d.ind != 0 {
        super::mem::resolve(g, sub, d.ind, 12)
            .map(|(b, o, _)| clamped_indirect(g, sub, b, o, 1, 12, 12, compute_limits(g)))
    } else {
        None
    };
    super::perf::inc(super::perf::C::Dispatches);
    let emulated = prepare_storage_bindings(
        g,
        sub,
        qs,
        std::slice::from_ref(&cs),
        [d.x as u32, d.y as u32, d.z as u32],
        0,
    );
    // storage images bound to an emulated format's view: the shader's packing variant (`storemu`)
    let mut m = [cs];
    emulate_storage(g, &mut m, &emulated);
    let [cs] = m;
    super::queue::wait_diag::phase("dispatch: compute pipeline");
    // a first-invocation counter reset run on its own before the rest, behind a barrier (`spvfix::first_store`,
    // mkw-recomp 00ae28b): in one dispatch nothing orders workgroup 0 ahead of the others, and a workgroup that appended
    // before the reset lost its entries (MKW's scenery lists: trees and bushes in and out frame to frame). Every
    // dispatch of such a program: a direct one runs the reset over one workgroup on the axes its test names and the
    // dispatch's own count on the others (`first_store_groups`); an indirect one (the count is the GPU's) over the same
    // record, whose other workgroups fail the test and return at once
    let split = g
        .shaders
        .first_store_parts(g.dev(), &cs)
        .and_then(|(form, first, rest)| Some((g.compute_pipeline(&first)?, g.compute_pipeline(&rest)?, form)));
    let pre = split.map(|s| (s.0, s.2));
    let Some(pipe) = split.map(|s| s.1).or_else(|| g.compute_pipeline(&cs)) else {
        return;
    };
    unsafe {
        g.dev().cmd_bind_pipeline(
            sub.main,
            vk::PipelineBindPoint::COMPUTE,
            pre.map_or(pipe, |p| p.0),
        )
    };
    super::queue::wait_diag::phase("dispatch: descriptor sets");
    // NXGFX_INDIRECT_C0=0 (diagnosis): the CPU-side counts (0) as before
    static COPY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let copy = *COPY.get_or_init(|| std::env::var("NXGFX_INDIRECT_C0").as_deref() != Ok("0"));
    INDIRECT_C0.with(|c| c.set((copy && ind.is_some(), None)));
    bind_sets(
        g,
        sub,
        qs,
        std::slice::from_ref(&cs),
        vk::PipelineBindPoint::COMPUTE,
        [d.x as u32, d.y as u32, d.z as u32],
        0,
    );
    if ck != 0 && g.d.caps.descbuf {
        // the loss ring's record of where this dispatch reads its descriptors (OOT-LOAD)
        let (chunk, off) = LAST_SETS.with(|l| l.get())[5];
        let chunk = sub.db.get(chunk as usize).map_or((0, 0), |c| (c.addr, c.size));
        let pool = if cs.uses_pool {
            let a = sub.pool_snapshot.map(|(_, _, a)| a).filter(|&a| a != 0);
            (a.or_else(|| g.tables.db.as_ref().map(|d| d.addr)).unwrap_or(0), g.layout.db_pool_size)
        } else {
            (0, 0)
        };
        let b = super::lost::ring::DescBinding { chunk, set: (off, g.layout.db_stage_size), pool };
        super::lost::ring::note_dispatch(ck, sub.serial, b);
    }
    let c0 = INDIRECT_C0.with(|c| c.replace((false, None)).1);
    // indirect: the GPU-written group counts copied into this dispatch's own c0 before it reads them (nxnative
    // nvn_mtl.m `dispatch_`); the CPU-side counts are 0, and a shader dividing or looping by them got Inf / NaN
    if let (Some((b, o)), Some((cb, co))) = (ind, c0) {
        let nvn2 = crate::nvn::device::SWITCH2.load(std::sync::atomic::Ordering::Relaxed);
        unsafe {
            g.dev()
                .cmd_copy_buffer(sub.main, b, cb, &indirect_c0_copies(o, co, nvn2))
        };
        barrier(g, sub);
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            crate::vklog!(
                "indirect dispatch {n}: compute {} reads c0, its group counts copied there on the GPU",
                cs.key.iter().map(|b| format!("{b:02x}")).collect::<String>()
            );
        }
    }
    if super::indlog::on() {
        let keys = format!("cs {}", super::indlog::hex(Some(&cs.key)));
        match ind {
            Some(r) => super::indlog::records(g, sub, "dispatch", &keys, d.ind, r, 3, None),
            None => super::indlog::direct(sub, "dispatch", &keys, dimensions),
        }
    }
    super::queue::wait_diag::phase("dispatch: push/issue/barrier");
    // a dispatch is what writes indirect draw records (the game's culling): the records held before it are dropped
    // whole, whatever its bindings said it writes (`clampwin`)
    sub.clamp.clear();
    push_constants(g, sub, qs, false);
    unsafe {
        if d.ind != 0 {
            if let Some((b, o)) = ind {
                stale_check(sub, b, "an indirect dispatch record");
                if pre.is_some() {
                    // the reset from the dispatch's own record (its first invocation stores, the others return after
                    // the test), then the program without it; sets and push constants stay (one pipeline layout)
                    g.dev().cmd_dispatch_indirect(sub.main, b, o);
                    barrier(g, sub);
                    g.dev()
                        .cmd_bind_pipeline(sub.main, vk::PipelineBindPoint::COMPUTE, pipe);
                    FIRST_STORE_SPLITS_INDIRECT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                g.dev().cmd_dispatch_indirect(sub.main, b, o);
            }
        } else {
            if let Some((_, form)) = pre {
                // the reset alone (one workgroup on the tested axes: the dispatch's first invocation), then the
                // program without it; the sets and push constants stay (the same pipeline layout)
                let [x, y, z] = first_store_groups(form, dimensions);
                g.dev().cmd_dispatch(sub.main, x, y, z);
                barrier(g, sub);
                g.dev()
                    .cmd_bind_pipeline(sub.main, vk::PipelineBindPoint::COMPUTE, pipe);
                FIRST_STORE_SPLITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            g.dev().cmd_dispatch(
                sub.main,
                d.x.max(0) as u32,
                d.y.max(0) as u32,
                d.z.max(0) as u32,
            );
        }
    }
    barrier(g, sub);
}

/// Dispatches split by `spvfix::first_store` (their reset run first, on its own), since start (MKW-TEXLIFE): direct,
/// and indirect (MKW-FLICK).
pub static FIRST_STORE_SPLITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static FIRST_STORE_SPLITS_INDIRECT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The workgroups of a direct dispatch's first part (`spvfix::first_store`): one on each axis the test names (`form`,
/// bit 0 x, 1 y, 2 z), the dispatch's own count on the others, where every workgroup's first invocation passes the
/// test (those axes are one invocation wide); none when the dispatch has none.
fn first_store_groups(form: u8, groups: [u32; 3]) -> [u32; 3] {
    let mut out = groups;
    for (axis, n) in out.iter_mut().enumerate() {
        if form & (1 << axis) != 0 {
            *n = (*n).min(1);
        }
    }
    out
}

#[cfg(test)]
mod first_store_groups_tests {
    #[test]
    fn the_first_part_is_one_workgroup_on_the_tested_axes() {
        // MKW-TEXLIFE's form 1 (one row) and 2 (x and y), the scenery lists' 8x8 test of all three
        assert_eq!(super::first_store_groups(0b001, [40, 1, 1]), [1, 1, 1]);
        assert_eq!(super::first_store_groups(0b011, [6, 5, 1]), [1, 1, 1]);
        assert_eq!(super::first_store_groups(0b111, [3, 3, 2]), [1, 1, 1]);
        // an untested axis keeps its count: each of its workgroups' first invocation resets, as in the dispatch
        assert_eq!(super::first_store_groups(0b001, [40, 3, 2]), [1, 3, 2]);
        // an empty dispatch stays empty
        assert_eq!(super::first_store_groups(0b001, [0, 1, 1]), [0, 1, 1]);
        assert_eq!(super::first_store_groups(0b001, [5, 0, 1]), [1, 0, 1]);
    }
}

fn clear_rect(qs: &QState) -> vk::ClearRect {
    clear_rect_of(qs.pass_extent, qs.pass_scale, qs.scissor)
}

/// The rectangle a clear covers in a pass of `pass_extent` whose targets are scaled by `ps`, under `scissor`.
fn clear_rect_of(pass_extent: vk::Extent2D, ps: f32, scissor: Option<[i32; 4]>) -> vk::ClearRect {
    let full = vk::Rect2D {
        offset: vk::Offset2D::default(),
        extent: pass_extent,
    };
    let sc = scissor.map(|[x, y, w, h]| {
        if ps == 1.0 {
            [x, y, w, h]
        } else {
            let (x0, y0) = (super::scale::coord(x, ps), super::scale::coord(y, ps));
            [
                x0,
                y0,
                super::scale::coord(x + w, ps) - x0,
                super::scale::coord(y + h, ps) - y0,
            ]
        }
    });
    let rect = match sc {
        Some([x, y, w, h]) => {
            let x0 = x.max(0) as u32;
            let y0 = y.max(0) as u32;
            let x1 = ((x + w).max(0) as u32).min(pass_extent.width);
            let y1 = ((y + h).max(0) as u32).min(pass_extent.height);
            vk::Rect2D {
                offset: vk::Offset2D {
                    x: x0 as i32,
                    y: y0 as i32,
                },
                extent: vk::Extent2D {
                    width: x1.saturating_sub(x0),
                    height: y1.saturating_sub(y0),
                },
            }
        }
        None => full,
    };
    vk::ClearRect {
        rect,
        base_array_layer: 0,
        layer_count: 1,
    }
}

fn region_copy(
    t: &tex_t,
    view: Option<&view_t>,
    r: &NVNcopyRegion,
    tf: &format::TexFormat,
) -> (vk::ImageSubresourceLayers, vk::Offset3D, vk::Extent3D) {
    let level = view
        .filter(|v| v.bits & VW_LEVELS != 0)
        .map(|v| v.base_level as u32)
        .unwrap_or(0);
    let layer0 = view
        .filter(|v| v.bits & VW_LAYERS != 0)
        .map(|v| v.min_layer as u32)
        .unwrap_or(0);
    let is3d = t.d.target == target::T3D;
    (
        vk::ImageSubresourceLayers {
            aspect_mask: super::image::upload_aspect(tf),
            mip_level: level,
            base_array_layer: if is3d {
                layer0
            } else {
                layer0 + r.zoffset.max(0) as u32
            },
            layer_count: if is3d { 1 } else { r.depth.max(1) as u32 },
        },
        vk::Offset3D {
            x: r.xoffset,
            y: r.yoffset,
            z: if is3d { r.zoffset } else { 0 },
        },
        vk::Extent3D {
            width: r.width.max(1) as u32,
            height: r.height.max(1) as u32,
            depth: if is3d { r.depth.max(1) as u32 } else { 1 },
        },
    )
}

/// A buffer <-> texture copy's buffer layout (texels per row, rows per image) and byte size.
fn buffer_layout(t: &tex_t, r: &NVNcopyRegion, strides: Option<p_copy_strides>) -> (u32, u32, u64) {
    let (bpb, bw, bh) = crate::tex::layout::fmt_bpb(t.d.format);
    let tight_row = (r.width.max(1) as u32).div_ceil(bw) as u64 * bpb as u64;
    let rows = (r.height.max(1) as u32).div_ceil(bh) as u64;
    let s = strides.unwrap_or_default();
    let row = if s.row > 0 { s.row as u64 } else { tight_row };
    let img = if s.image > 0 {
        s.image as u64
    } else {
        row * rows
    };
    let row_texels = if s.row > 0 && bpb > 0 {
        (row / bpb as u64) as u32 * bw
    } else {
        0
    };
    let img_rows = if s.image > 0 && row > 0 {
        (img / row) as u32 * bh
    } else {
        0
    };
    (row_texels, img_rows, img * r.depth.max(1) as u64)
}

// Texture snapshots travel with the record. Their original absolute pointers do not:
// flattening, async queueing and offline capture all move the record's bytes.
// An invalid snapshot is the recorder's explicit fallback to the guest object.
unsafe fn record_texture<T>(rec: &[u8], index: usize, fallback: *const tex_t) -> tex_t {
    let off = 8 + snap_off(core::mem::size_of::<T>()) + index * core::mem::size_of::<tex_t>();
    if off + core::mem::size_of::<tex_t>() <= rec.len() {
        let t = core::ptr::read_unaligned(rec.as_ptr().add(off) as *const tex_t);
        if t.magic == MAGIC_TEX {
            return t;
        }
    }
    *fallback
}

#[cfg(test)]
mod record_texture_tests {
    use super::*;

    #[test]
    fn copied_record_uses_owned_snapshot_instead_of_original_pointer() {
        let off = 8 + snap_off(core::mem::size_of::<p_set_rt>());
        let mut rec = vec![0u8; off + 2 * core::mem::size_of::<tex_t>()];
        for i in 0..2 {
            let mut t: tex_t = unsafe { core::mem::zeroed() };
            t.magic = MAGIC_TEX;
            t.serial = 100 + i as u64;
            unsafe {
                core::ptr::write_unaligned(
                    rec.as_mut_ptr()
                        .add(off + i * core::mem::size_of::<tex_t>())
                        as *mut tex_t,
                    t,
                );
            }
        }
        let moved = rec.clone();
        drop(rec);
        for i in 0..2 {
            let t = unsafe { record_texture::<p_set_rt>(&moved, i, core::ptr::null()) };
            assert_eq!(t.serial, 100 + i as u64);
        }
    }

    #[test]
    fn invalid_or_missing_snapshot_retains_guest_fallback() {
        let t: tex_t = unsafe { core::mem::zeroed() };
        let mut t = t;
        t.serial = 42;
        let rec = vec![
            0u8;
            8 + snap_off(core::mem::size_of::<p_clear_tex>())
                + core::mem::size_of::<tex_t>()
        ];
        for bytes in [&rec[..], &[][..]] {
            assert_eq!(
                unsafe { record_texture::<p_clear_tex>(bytes, 0, &t) }.serial,
                42
            );
        }
    }
}

fn rd_payload<T: Copy>(rec: &[u8]) -> T {
    // SAFETY: payload structs are plain data for which all-zero is valid (short records read as zero-extended).
    let mut t: T = unsafe { core::mem::zeroed() };
    let n = core::mem::size_of::<T>().min(rec.len() - 8);
    unsafe { core::ptr::copy_nonoverlapping(rec.as_ptr().add(8), &mut t as *mut T as *mut u8, n) };
    t
}
unsafe fn rd_at<T: Copy>(rec: &[u8], off: usize) -> T {
    core::ptr::read_unaligned(rec.as_ptr().add(8 + off) as *const T)
}

/// Whether the wait at the start of a parked stream now passes.
pub fn wait_passes(g: &Gpu, stream: &[u8]) -> bool {
    if stream.len() < 8 {
        return true;
    }
    let h = unsafe { rd::<op_hdr>(stream.as_ptr()) };
    if h.op != op::WAIT_EVENT {
        return true;
    }
    let (addr, mode, value): (u64, u32, u32) =
        unsafe { (rd_at(stream, 0), rd_at(stream, 8), rd_at(stream, 12)) };
    event_wait_passes(g, addr, mode, value)
}

/// (MKW-PIPE) Whether a parked stream may run on at once without a pool sync of its own (`queue::chain_parked`): it
/// starts at an event wait that a GPU signal already recorded passes (that signal's work comes first in the queue),
/// or that the event's value passes while no CPU signal was made since the last pool sync (`cpu_quiet`: what the CPU
/// wrote before a signal it made later would not be in that sync).
pub fn wait_passes_chained(g: &Gpu, stream: &[u8], cpu_quiet: bool) -> bool {
    if stream.len() < 24 || unsafe { rd::<op_hdr>(stream.as_ptr()) }.op != op::WAIT_EVENT {
        return false;
    }
    let (addr, mode, value): (u64, u32, u32) =
        unsafe { (rd_at(stream, 0), rd_at(stream, 8), rd_at(stream, 12)) };
    let cur = unsafe {
        (*(addr as *const std::sync::atomic::AtomicU32)).load(std::sync::atomic::Ordering::Acquire)
    };
    let pending = g.q.pending_signals.lock().unwrap().get(&addr).map(|&(m, v, _)| (m, v));
    chainable(cur, pending, mode, value, cpu_quiet)
}

/// `wait_passes_chained`'s rule: the event's value `cur`, the GPU signal recorded for it (mode, value), the wait.
fn chainable(cur: u32, pending: Option<(u32, u32)>, mode: u32, value: u32, cpu_quiet: bool) -> bool {
    if crate::nvn::sync::event_passes(cur, mode, value) {
        return cpu_quiet;
    }
    matches!(pending, Some((m, v)) if m == event_signal::WRITE && crate::nvn::sync::event_passes(v, mode, value))
}

#[cfg(test)]
mod chain_tests {
    use super::*;
    /// A parked stream runs on without a sync of its own when a GPU signal recorded so far passes its wait, or when
    /// the event's value passes and no CPU signal came after the last sync; never on a wait nothing passes yet.
    #[test]
    fn a_wait_chains_on_recorded_gpu_signals_or_a_quiet_cpu() {
        let geq = event_wait::GEQUAL_WRAP;
        let w = event_signal::WRITE;
        assert!(chainable(0, Some((w, 3)), geq, 3, false), "a recorded GPU WRITE signal passes it");
        assert!(!chainable(0, Some((w, 2)), geq, 3, true), "a recorded signal short of the value does not");
        assert!(!chainable(0, Some((event_signal::ADD, 5)), geq, 3, true), "an ADD signal's sum is not known");
        assert!(!chainable(0, None, geq, 3, true), "nothing passes it");
        assert!(chainable(4, None, geq, 3, true), "the value passes it, no CPU signal since the sync");
        assert!(!chainable(4, None, geq, 3, false), "the value passes it after a CPU signal: a new sync first");
        assert!(chainable(6, Some((w, 7)), event_wait::EQUAL, 7, false), "EQUAL by a recorded signal");
        assert!(
            !chainable(7, Some((w, 7)), event_wait::EQUAL, 7, false),
            "the value passes it already after a CPU signal: not chained, even with a recorded signal"
        );
    }
}

/// The event wait at the start of a parked stream: (address, mode << 32 | value), for the chain trace.
pub fn wait_of(stream: &[u8]) -> (u64, u64) {
    if stream.len() < 24 || unsafe { rd::<op_hdr>(stream.as_ptr()) }.op != op::WAIT_EVENT {
        return (0, 0);
    }
    let (addr, mode, value): (u64, u32, u32) =
        unsafe { (rd_at(stream, 0), rd_at(stream, 8), rd_at(stream, 12)) };
    (addr, (mode as u64) << 32 | value as u64)
}

/// What a parked stream waits for (its first record), for the log.
pub fn wait_desc(stream: &[u8]) -> String {
    if stream.len() < 24 {
        return "a sync of another parked queue".into();
    }
    let h = unsafe { rd::<op_hdr>(stream.as_ptr()) };
    if h.op != op::WAIT_EVENT {
        return format!("record {} first", h.op);
    }
    let (addr, mode, value): (u64, u32, u32) =
        unsafe { (rd_at(stream, 0), rd_at(stream, 8), rd_at(stream, 12)) };
    let cur = unsafe {
        (*(addr as *const std::sync::atomic::AtomicU32)).load(std::sync::atomic::Ordering::Acquire)
    };
    format!("event at {addr:#x} holds {cur:#x}, the wait wants mode {mode} value {value:#x} ({} bytes of records behind it)", stream.len())
}

fn event_wait_passes(g: &Gpu, addr: u64, mode: u32, value: u32) -> bool {
    let cur = unsafe {
        (*(addr as *const std::sync::atomic::AtomicU32)).load(std::sync::atomic::Ordering::Acquire)
    };
    if crate::nvn::sync::event_passes(cur, mode, value) {
        return true;
    }
    // a GPU WRITE signal encoded before and still in flight releases it: the queue runs it first
    matches!(g.q.pending_signals.lock().unwrap().get(&addr), Some(&(m, v, _)) if m == event_signal::WRITE && crate::nvn::sync::event_passes(v, mode, value))
}

/// Replays `stream` (canonical records). Returns the offset of a wait that parks the queue, if any.
pub fn run(g: &Gpu, sub: &mut Sub, qs: &mut QState, stream: &[u8]) -> Option<usize> {
    let mut p = 0usize;
    let timing = op_times::on();
    while p + 8 <= stream.len() {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        if sz < 8 || p + sz > stream.len() {
            crate::log::red("replay: a record does not fit its stream");
            break;
        }
        let rec = &stream[p..p + sz];
        super::queue::wait_diag::record(p, h.op, qs.prog[5].as_ref().map(|m| m.key));
        let t0 = timing.then(std::time::Instant::now);
        let ok = record(g, sub, qs, h.op, rec);
        if let Some(t0) = t0 {
            op_times::add(h.op, t0.elapsed().as_nanos() as u64);
        }
        if !ok {
            return Some(p);
        }
        p += sz;
    }
    None
}

/// `NXGFX_KICK` (`1` on, `0` off; on by default on iOS, off elsewhere): a frame's stream is handed to the GPU in
/// parts, each once the records up to its cut (`kick_cuts`) are translated, so the GPU works on the frame's first
/// part while the rest is translated and encoded. In one submission the GPU got nothing until all of it was ready:
/// on an iPad (A14) 5 ms after the pool sync, of a frame whose length is that wait plus the GPU's 16 ms
/// (docs/waves/IOS-IPA.md §8k). `NXGFX_KICK_AT=<percent>[,<percent>...]`: the shares of the stream's draws before
/// each cut. A quarter leaves the rest enough draws to be translated in segments on the lanes (`translate_min`);
/// with a third, New Super Mario Bros. U Deluxe's rest fell under it and was translated on the replay thread alone,
/// which cost more than the early start gave in handheld mode (docs/waves/IOS-IPA.md §8k has the runs). A long
/// stream (`KICK_TWICE_DRAWS`) is cut after a twentieth as well: in Super Mario Odyssey the quarter's record sat
/// 69 % into the stream, so the GPU waited 10 ms for the first part, and with the early cut alone it ran out of work
/// for 4 ms before the rest arrived (docs/waves/ODYSSEY-SPEED.md).
pub fn kick_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("NXGFX_KICK").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => cfg!(target_os = "ios"),
    })
}

/// `NXGFX_KICK_AT`'s shares, ascending; None when unset (`kick_cuts` then picks them by the stream's length).
pub fn kick_percents() -> Option<&'static [usize]> {
    static N: std::sync::OnceLock<Option<Vec<usize>>> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let mut v: Vec<usize> = std::env::var("NXGFX_KICK_AT")
            .ok()?
            .split(',')
            .filter_map(|p| p.trim().parse::<usize>().ok())
            .map(|p| p.clamp(1, 99))
            .collect();
        v.sort_unstable();
        (!v.is_empty()).then_some(v)
    })
    .as_deref()
}

/// The fewest draws of a stream that is cut twice.
const KICK_TWICE_DRAWS: usize = 256;

/// The fewest draws a stream has for a hand-over in two parts (a smaller one is translated in less time than a
/// second submission costs).
const KICK_MIN_DRAWS: usize = 64;

/// Where a stream is cut for `kick_on`, ascending: for each share, the offset of the first SetRenderTargets record
/// with at least that percent of the stream's draws before it and at least a quarter of them after it. No shares
/// given: a quarter, and a twentieth too for a stream of `KICK_TWICE_DRAWS` draws. None: a stream with fewer than
/// `KICK_MIN_DRAWS` draws, with no such record, with a wait in it (it may park: one piece, as before) or malformed.
pub fn kick_cuts(stream: &[u8], percents: Option<&[usize]>) -> Vec<usize> {
    let mut p = 0usize;
    let mut draws = 0usize;
    // (offset, draws before it) of every SetRenderTargets record
    let mut sets: Vec<(usize, usize)> = Vec::new();
    while p + 8 <= stream.len() {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        if sz < 8 || p + sz > stream.len() {
            return Vec::new();
        }
        match h.op {
            op::WAIT_EVENT | op::WAIT_SYNC => return Vec::new(),
            op::SET_RT => sets.push((p, draws)),
            o if is_draw(o) => draws += 1,
            _ => {}
        }
        p += sz;
    }
    if draws < KICK_MIN_DRAWS {
        return Vec::new();
    }
    let shares = percents.unwrap_or(if draws >= KICK_TWICE_DRAWS { &[5, 25] } else { &[25] });
    let mut cuts: Vec<usize> = shares
        .iter()
        .filter_map(|percent| {
            let want = (draws * percent).div_ceil(100).max(1);
            sets.iter()
                .find(|(_, before)| *before >= want)
                .filter(|(_, before)| draws - before >= draws / 4)
                .map(|(at, _)| *at)
        })
        .collect();
    // two shares that name one record are one cut
    cuts.dedup();
    cuts
}

#[cfg(test)]
mod kick_tests {
    use super::*;

    fn rec(opc: u32, payload: usize) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&opc.to_le_bytes());
        v.extend_from_slice(&((8 + payload) as u32).to_le_bytes());
        v.resize(8 + payload, 0);
        v
    }
    /// `passes` passes of `each` draws: a SetRenderTargets record, then the draws.
    fn frame(passes: usize, each: usize) -> (Vec<u8>, Vec<usize>) {
        let (mut s, mut at) = (Vec::new(), Vec::new());
        for _ in 0..passes {
            at.push(s.len());
            s.extend(rec(op::SET_RT, 16));
            for _ in 0..each {
                s.extend(rec(op::DRAW, 24));
            }
        }
        (s, at)
    }

    /// The cut is at the first SetRenderTargets record with the asked share of the draws before it.
    #[test]
    fn the_cut_is_at_a_target_change_after_the_asked_share() {
        let (s, at) = frame(10, 10);
        assert_eq!(kick_cuts(&s, Some(&[33])), [at[4]], "34 of 100 draws wanted: 40 are before the fifth pass");
        assert_eq!(kick_cuts(&s, Some(&[50])), [at[5]]);
        assert_eq!(kick_cuts(&s, Some(&[1])), [at[1]], "never before the first draw");
        assert_eq!(kick_cuts(&s, Some(&[21, 29])), [at[3]], "two shares at one record are one cut");
    }

    /// A short stream is cut after a quarter; a long one after a twentieth as well.
    #[test]
    fn a_long_stream_is_cut_twice() {
        let (s, at) = frame(10, 10);
        assert_eq!(kick_cuts(&s, None), [at[3]]);
        let (s, at) = frame(40, 10);
        assert_eq!(kick_cuts(&s, None), [at[2], at[10]]);
        // one large pass holding the quarter: the early cut still hands the small passes over
        let (mut s, _) = frame(3, 10);
        let big = s.len();
        s.extend(rec(op::SET_RT, 16));
        for _ in 0..300 {
            s.extend(rec(op::DRAW, 24));
        }
        let (tail, _) = frame(8, 20);
        let rest = s.len();
        s.extend(tail);
        assert_eq!(kick_cuts(&s, None), [big, rest]);
    }

    /// No cut: too few draws, too little left after it, a wait in the stream, or a record that does not fit.
    #[test]
    fn small_parking_and_broken_streams_stay_in_one_piece() {
        let (s, _) = frame(6, 10);
        assert!(kick_cuts(&s, Some(&[33])).is_empty(), "60 draws");
        let (s, _) = frame(10, 10);
        assert!(kick_cuts(&s, Some(&[90])).is_empty(), "less than a quarter of the draws would be left");
        let (mut w, _) = frame(10, 10);
        w.extend(rec(op::WAIT_EVENT, 16));
        assert!(kick_cuts(&w, Some(&[33])).is_empty());
        let mut b = s.clone();
        b.extend_from_slice(&[1, 0, 0, 0, 0xff, 0xff, 0, 0]);
        assert!(kick_cuts(&b, Some(&[33])).is_empty());
        // one pass holding every draw has no target change to cut at
        let (s, _) = frame(1, 100);
        assert!(kick_cuts(&s, Some(&[33])).is_empty());
    }
}

// ---------- segmented translation (MKW-RECORD steps 3-4) ----------
//
// A long stream is cut into segments at records that end the pass anyway (targets, barriers, dispatches, copies,
// texture clears); each segment is translated from the queue state its first record sees into a command buffer of its
// own (a child submission, `Sub::children`), and they are submitted in order with the stream's submission. A pre-pass
// over the stream works out each segment's entry state with the state records alone (`is_state_op`, SetRenderTargets'
// targets, a counter reset's samples-passed switch) and makes the ordered global effects (`global_op`), waits and
// render conditions in stream order, so the segments need nothing from each other.

/// `NXGFX_TRANSLATE_THREADS`: translation lanes for a stream's segments (0: one piece, as before; 1: in segments one
/// after another on the replay thread; N > 1: in parallel on the replay thread and N - 1 translation threads, `par`).
/// Default `TRANSLATE_LANES` (MKW-RECORD step 6).
pub fn translate_lanes() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("NXGFX_TRANSLATE_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(TRANSLATE_LANES)
    })
}

/// The default number of translation lanes (`translate_lanes`).
const TRANSLATE_LANES: usize = 6;

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Streams with fewer draws stay in one piece (`NXGFX_TRANSLATE_MIN`, 64).
fn translate_min() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| env_usize("NXGFX_TRANSLATE_MIN", 64))
}

/// A segment ends at the first cut point after this many draws (`NXGFX_TRANSLATE_SEG`, 256).
fn translate_seg() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| env_usize("NXGFX_TRANSLATE_SEG", 256).max(1))
}

/// A segment is also cut before a draw inside a pass once it holds this many draws (`NXGFX_TRANSLATE_MIDCUT`, 256;
/// 0: only at records that end the pass). Mario Kart World's race draws ~1,300 of its ~2,000 draws a frame in one pass.
fn translate_midcut() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| env_usize("NXGFX_TRANSLATE_MIDCUT", 256))
}

/// `NXGFX_TRANSLATE_CHECK=1` (diagnosis): each segment's pre-pass entry state is compared with the state the segment
/// before it left; differences are logged.
fn translate_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_TRANSLATE_CHECK").as_deref() == Ok("1"))
}

fn is_draw(opc: u32) -> bool {
    matches!(opc, op::DRAW | op::DRAW_IDX | op::MULTI_DRAW | op::DRAW_TEX | op::MESH)
}

/// Records before which a segment may start: each ends the pass first and changes no state a later draw reads from
/// the pass itself. An inline uniform update is one only where it ends the pass (not with `ub_inpass`: a segment
/// cut there would end the pass the update is meant to keep open).
fn is_cut(opc: u32) -> bool {
    if opc == op::UPDATE_UB {
        return !ub_inpass();
    }
    matches!(
        opc,
        op::SET_RT
            | op::BARRIER
            | op::DISPATCH
            | op::COPY_B2B
            | op::CLEAR_BUF
            | op::COPY_B2T
            | op::COPY_T2B
            | op::COPY_T2T
            | op::CLEAR_TEX
    )
}

/// Whether a segment holding `draws` draws ends before record `opc`: None, or Some(inside a pass). At a record that
/// ends the pass anyway once it holds `target`; before a draw once it holds `midcut` (0: never).
fn cut_before(opc: u32, draws: usize, target: usize, midcut: usize) -> Option<bool> {
    if draws >= target && is_cut(opc) {
        Some(false)
    } else if midcut != 0 && draws >= midcut && is_draw(opc) {
        Some(true)
    } else {
        None
    }
}

/// One segment of a stream: records [start, end) translated from `entry`, with its render conditions' results.
struct Segment {
    start: usize,
    end: usize,
    entry: QState,
    rc: std::collections::VecDeque<bool>,
    /// the guest bytes its deferred push constants and buffer binds read in the pre-pass (`QState::seg_mem`)
    mem: std::collections::VecDeque<Vec<u8>>,
}

/// What the pre-pass's state record `opc` read from guest memory, as the segment will take it (`QState::seg_mem`):
/// the bytes now in `shadow` (None: it reads none).
fn deferred_bytes(shadow: &QState, opc: u32, rec: &[u8]) -> Option<Vec<u8>> {
    match opc {
        op::PUSH_CONST => {
            let p: crate::nvn::cmd2::p_push_const = rd_payload(rec);
            let (o, n) = (p.offset as usize, p.size as usize);
            (p.deferred != 0 && o + n <= 0x800)
                .then(|| shadow.push[(p.compute != 0) as usize][o..o + n].to_vec())
        }
        op::BUFS_DEFERRED => {
            let b: crate::nvn::cmd2::p_bufs_deferred = rd_payload(rec);
            let st = b.stage as usize;
            (st < 7).then(|| {
                let mut v = Vec::new();
                for i in 0..b.n.clamp(0, 16) {
                    let k = (b.first + i) as usize;
                    if k >= 16 {
                        break;
                    }
                    let (a, n) = if b.ssbo != 0 { shadow.ssbo[st][k] } else { shadow.ubo[st][k] };
                    v.extend_from_slice(&a.to_le_bytes());
                    v.extend_from_slice(&n.to_le_bytes());
                }
                v
            })
        }
        _ => None,
    }
}

/// Segment statistics (a `[vk] translate` line every 600 presents).
pub mod seg_stats {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub static STREAMS: AtomicU64 = AtomicU64::new(0);
    pub static SERIAL: AtomicU64 = AtomicU64::new(0);
    pub static SEGMENTS: AtomicU64 = AtomicU64::new(0);
    pub static LARGEST: AtomicU64 = AtomicU64::new(0);
    pub static PRE_NS: AtomicU64 = AtomicU64::new(0);
    pub static RUN_NS: AtomicU64 = AtomicU64::new(0);
    pub static DIFFS: AtomicU64 = AtomicU64::new(0);
    /// streams kept in one piece by: a diagnosis or switch, the queue's state (transform feedback, NDVE, a probe),
    /// transform feedback records, too few draws
    pub static WHY: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    /// write-back ranges submitted (every submission, segmented or not)
    pub static WB_RANGES: AtomicU64 = AtomicU64::new(0);
    /// streams translated in parallel, and their segments translated again at the join
    pub static PAR: AtomicU64 = AtomicU64::new(0);
    pub static REDO: AtomicU64 = AtomicU64::new(0);
    /// cuts made before a draw inside a pass (`translate_midcut`)
    pub static MIDCUT: AtomicU64 = AtomicU64::new(0);
    /// the replay thread's time waiting for the other lanes at the end of a parallel run
    pub static JOIN_WAIT_NS: AtomicU64 = AtomicU64::new(0);
    /// the lanes' translation time, all lanes together
    pub static LANE_NS: AtomicU64 = AtomicU64::new(0);
    /// parallel segments translated by the translation threads [0] and by the replay thread [1]
    pub static LANE0_SEGS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    /// translation threads joining a parallel run: how many, and their time from the run's start to joining it
    pub static WAKES: AtomicU64 = AtomicU64::new(0);
    pub static WAKE_NS: AtomicU64 = AtomicU64::new(0);
    /// `room_cached` hits, misses; `resolve_cached` hits, misses (every thread, counted in batches)
    pub static ADDR_CACHE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    pub fn frame(frame: u64) {
        // (no line while segments are off: audit L3)
        if frame % 600 != 0 || super::translate_lanes() == 0 {
            return;
        }
        let s = STREAMS.swap(0, Relaxed);
        let w = WHY.each_ref().map(|x| x.swap(0, Relaxed));
        crate::vklog!("{}", super::pass_ends::line(600.0));
        crate::vklog!("{}", super::super::clampwin::line(600.0));
        if super::translate_lanes() > 1 {
            crate::vklog!(
                "translate (parallel), over the last 600 frames: {} streams in parallel, {} cuts inside a pass, lanes translated {:.2} ms a frame together (waiting for locks: pools {:.2} ms at GPU writes, {:.2} ms at resolves, images {:.2} ms), the replay thread waited {:.2} ms a frame for the lanes, {} segments translated again; the gate asked {} times, {} segments gave up; asked at {}; {} uses of an object a later segment's takeover holds; views shared between segments: {} found, {} looked up; segments translated by the threads {}, by the replay thread {}; a thread joined a run {:.3} ms after it began",
                PAR.swap(0, Relaxed),
                MIDCUT.swap(0, Relaxed),
                LANE_NS.swap(0, Relaxed) as f64 / 600.0 / 1e6,
                super::super::gate::LOCK_NS[0].swap(0, Relaxed) as f64 / 600.0 / 1e6,
                super::super::gate::LOCK_NS[1].swap(0, Relaxed) as f64 / 600.0 / 1e6,
                super::super::gate::LOCK_NS[2].swap(0, Relaxed) as f64 / 600.0 / 1e6,
                JOIN_WAIT_NS.swap(0, Relaxed) as f64 / 600.0 / 1e6,
                REDO.swap(0, Relaxed),
                super::super::gate::ASKED.swap(0, Relaxed),
                super::super::gate::GAVE_UP.swap(0, Relaxed),
                super::super::gate::sites(),
                super::super::gate::TAKEN_LATER.swap(0, Relaxed),
                super::super::gate::VIEW_HITS[0].swap(0, Relaxed),
                super::super::gate::VIEW_HITS[1].swap(0, Relaxed),
                LANE0_SEGS[0].swap(0, Relaxed),
                LANE0_SEGS[1].swap(0, Relaxed),
                {
                    let (n, ns) = (WAKES.swap(0, Relaxed), WAKE_NS.swap(0, Relaxed));
                    ns as f64 / n.max(1) as f64 / 1e6
                },
            );
        }
        crate::vklog!(
            "translate, per frame over the last 600: {:.1} streams in segments ({:.1} in one piece: switches {}, queue state {}, feedback records {}, few draws {} in all), {:.1} segments, largest {} draws, pre-pass {:.2} ms, segments {:.2} ms; {} entry-state differences (NXGFX_TRANSLATE_CHECK); {:.1} write-back ranges; queries refused (a submission's 256 used up): {} timestamp, {} occlusion; the shared upload buffer's lock waited {:.3} ms a frame; address caches a frame: room {:.0} found / {:.0} asked mem, resolve {:.0} found / {:.0} asked mem",
            s as f64 / 600.0,
            SERIAL.swap(0, Relaxed) as f64 / 600.0,
            w[0],
            w[1],
            w[2],
            w[3],
            SEGMENTS.swap(0, Relaxed) as f64 / 600.0,
            LARGEST.swap(0, Relaxed),
            PRE_NS.swap(0, Relaxed) as f64 / 600.0 / 1e6,
            RUN_NS.swap(0, Relaxed) as f64 / 600.0 / 1e6,
            DIFFS.swap(0, Relaxed),
            WB_RANGES.swap(0, Relaxed) as f64 / 600.0,
            super::super::queue::QUERIES_OUT[0].swap(0, Relaxed),
            super::super::queue::QUERIES_OUT[1].swap(0, Relaxed),
            super::super::gate::LOCK_NS[3].swap(0, Relaxed) as f64 / 600.0 / 1e6,
            ADDR_CACHE[0].swap(0, Relaxed) as f64 / 600.0,
            ADDR_CACHE[1].swap(0, Relaxed) as f64 / 600.0,
            ADDR_CACHE[2].swap(0, Relaxed) as f64 / 600.0,
            ADDR_CACHE[3].swap(0, Relaxed) as f64 / 600.0,
        );
    }
}

/// Whether a stream may be translated in segments: enough draws, and nothing that carries state from a draw to the
/// next one inside the pass machinery (transform feedback, mesh draws), no diagnosis that follows one command buffer.
/// Some(whether it holds a record translated on the replay thread only, `is_rare`) when it may, None when not (one
/// walk over the stream for both).
fn segmentable(qs: &QState, stream: &[u8]) -> Option<bool> {
    use std::sync::atomic::Ordering::Relaxed;
    if translate_lanes() == 0 {
        return None;
    }
    if passdump::active()
        || super::defer::active()
        || db_poison_on()
        || super::lost::bindings::enabled()
        || super::newndve::mode() != super::newndve::Mode::Off
        || std::env::var("NXGFX_SKIP_PS").is_ok()
        || !shadows_on()
    {
        seg_stats::WHY[0].fetch_add(1, Relaxed);
        return None;
    }
    if !qs.ndve.pending.is_empty() || qs.raw_probe.borrow().is_some() || qs.tf_on || qs.tf_active != 0 {
        seg_stats::WHY[1].fetch_add(1, Relaxed);
        return None;
    }
    let (mut p, mut draws, mut rare) = (0usize, 0usize, false);
    while p + 8 <= stream.len() {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        if sz < 8 || p + sz > stream.len() {
            return None;
        }
        match h.op {
            // a capture continues from draw to draw (`tf_cont`); a mesh draw's records live within the draw
            op::TF_BIND | op::TF_STATE => {
                seg_stats::WHY[2].fetch_add(1, Relaxed);
                return None;
            }
            o if is_draw(o) => draws += 1,
            o if is_rare(o) => rare = true,
            _ => {}
        }
        p += sz;
    }
    if draws < translate_min() {
        seg_stats::WHY[3].fetch_add(1, Relaxed);
        return None;
    }
    Some(rare)
}

/// Whether an inline uniform update of `n` bytes at `dst` (a record of `len` bytes) is queued for the handle reads that
/// follow it (`ub_upd`): its bytes are in the record and its range lies in one pool buffer. The one rule of the record
/// and of the segments' pre-pass (audit L1: the record asked whether `resolve` succeeded, the pre-pass `room`), read
/// before the record's `resolve` makes the pool's buffer.
fn ub_update_kept(dst: u64, n: u64, len: usize) -> bool {
    n > 0 && 24 + n as usize <= len && super::mem::room(dst) >= n
}

/// (MKW-AHEAD) `NXGFX_TRANSLATE_BALANCE` (default on; 0: off): a stream translated in parallel is cut into about one
/// segment per lane, of equal draws, instead of segments of `NXGFX_TRANSLATE_SEG` / `_MIDCUT` draws. Mario Kart World's
/// two long parts of its frame (~700-850 draws each, up to their waits) became 3-4 segments of 256 (or 6-7 of 128) on
/// 6 lanes: the part waited for its slowest lane's second segment while the others idled.
fn translate_balance() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("NXGFX_TRANSLATE_BALANCE").as_deref() != Ok("0");
        crate::vklog!(
            "translate: a stream's segments {}",
            if on {
                "one per lane, of equal draws up to its first wait that parks (NXGFX_TRANSLATE_BALANCE=0: fixed sizes)"
            } else {
                "of fixed sizes (NXGFX_TRANSLATE_BALANCE=0)"
            }
        );
        on
    })
}

/// Fewest draws in a balanced segment (`balanced_target`).
const BALANCE_MIN: usize = 32;

/// A balanced segment's draws: `draws` (up to the stream's first wait that parks) over `lanes`, at least
/// `BALANCE_MIN`, at most `max` (the fixed size).
fn balanced_target(draws: usize, lanes: usize, max: usize) -> usize {
    draws.div_ceil(lanes.max(1)).clamp(BALANCE_MIN, max.max(BALANCE_MIN))
}

/// The segment size for `stream` when balanced (`translate_balance`): None when off or not translated in parallel.
/// Draws are counted up to the first event wait that does not pass now (a wait passed by the stream's own earlier
/// signal is counted as parking: the segments then come out smaller, never fewer).
fn balanced_seg(g: &Gpu, stream: &[u8]) -> Option<usize> {
    let lanes = translate_lanes();
    if lanes < 2 || !translate_balance() {
        return None;
    }
    let (mut p, mut draws) = (0usize, 0usize);
    while p + 8 <= stream.len() {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        if sz < 8 || p + sz > stream.len() {
            break;
        }
        if is_draw(h.op) {
            draws += 1;
        } else if h.op == op::WAIT_EVENT && sz >= 24 {
            let (addr, mode, value): (u64, u32, u32) =
                unsafe { (rd_at(&stream[p..], 0), rd_at(&stream[p..], 8), rd_at(&stream[p..], 12)) };
            if !event_wait_passes(g, addr, mode, value) {
                break;
            }
        }
        p += sz;
    }
    Some(balanced_target(draws, lanes, translate_seg().max(translate_midcut())))
}

#[cfg(test)]
mod balance_tests {
    use super::*;
    /// A stream's draws up to its park are spread over the lanes in equal segments, within the bounds.
    #[test]
    fn segments_are_one_per_lane_within_bounds() {
        assert_eq!(balanced_target(830, 6, 256), 139, "830 draws on 6 lanes");
        assert_eq!(balanced_target(700, 6, 256), 117);
        assert_eq!(balanced_target(100, 6, 256), BALANCE_MIN, "never below the minimum");
        assert_eq!(balanced_target(4000, 6, 256), 256, "never above the fixed size");
        assert_eq!(balanced_target(500, 0, 256), 256, "no lanes: one piece capped by the fixed size");
    }
}

/// The pre-pass: the stream's segments and the offset of a wait that parks it (as `run` returns). Makes the stream's
/// ordered global effects.
fn plan(g: &Gpu, qs: &QState, stream: &[u8]) -> (Vec<Segment>, Option<usize>) {
    let (target, midcut) = match balanced_seg(g, stream) {
        Some(n) => (n, n),
        None => (translate_seg(), translate_midcut()),
    };
    let mut shadow = qs.fork_state();
    let mut segs = Vec::new();
    let mut cur = Segment {
        start: 0,
        end: 0,
        entry: qs.fork_state(),
        rc: Default::default(),
        mem: Default::default(),
    };
    let (mut p, mut draws) = (0usize, 0usize);
    let mut park = None;
    while p + 8 <= stream.len() {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        let rec = &stream[p..p + sz];
        // a natural cut (the record ends the pass anyway), or one before a draw inside a long pass: the segment before
        // it ends the rendering instance and the next begins it again (every attachment loads and stores, so the
        // pixels are the same; an open occlusion query becomes two, summed)
        if let Some(mid) = cut_before(h.op, draws, target, midcut).filter(|_| p > cur.start) {
            if mid {
                seg_stats::MIDCUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            cur.end = p;
            let next = Segment {
                start: p,
                end: 0,
                entry: shadow.fork_state(),
                rc: Default::default(),
                mem: Default::default(),
            };
            segs.push(std::mem::replace(&mut cur, next));
            draws = 0;
        }
        if is_draw(h.op) {
            draws += 1;
        }
        let ok = if is_state_op(h.op) {
            let r = state_op(g, &mut shadow, h.op, rec);
            if h.op == op::RENDER_COND {
                cur.rc.push_back(shadow.render_on);
            }
            if let Some(b) = deferred_bytes(&shadow, h.op, rec) {
                cur.mem.push_back(b);
            }
            r
        } else {
            match h.op {
                op::SET_RT => set_rt_state(&mut shadow, rec),
                op::RESET_COUNTER => {
                    let kind: u64 = unsafe { rd_at(rec, 0) };
                    if kind as u32 == counter::SAMPLES_PASSED {
                        shadow.vis_on = true;
                    }
                }
                op::SIGNAL_EVENT | op::FENCE_SYNC | op::REPORT_COUNTER => global_op(g, h.op, rec),
                // the stream's inline uniform updates so far: later segments' handle reads see them (`ub_upd`), by the
                // record's own rule (`ub_update_kept`, read-only: no pool is made here)
                op::UPDATE_UB => {
                    let [dst, n]: [u64; 2] = unsafe { rd_at(rec, 0) };
                    shadow.ugen = new_bgen();
                    if ub_update_kept(dst, n, rec.len()) {
                        shadow.ub_upd.push(dst, &rec[24..24 + n as usize]);
                    }
                }
                _ => {}
            }
            if h.op == op::WAIT_EVENT {
                let (addr, mode, value): (u64, u32, u32) =
                    unsafe { (rd_at(rec, 0), rd_at(rec, 8), rd_at(rec, 12)) };
                event_wait_passes(g, addr, mode, value)
            } else {
                true
            }
        };
        if !ok {
            park = Some(p);
            break;
        }
        p += sz;
    }
    cur.end = p;
    if cur.end > cur.start {
        segs.push(cur);
    }
    (segs, park)
}

/// Replays `stream` in segments when it qualifies (`segmentable`): None when it does not (the caller runs it in one
/// piece); else what `run` returns. `child` makes a child submission; each segment is translated into one, joined
/// into `sub` (its posts, write-backs and query counts) and kept in `sub.children`, submitted in order after `sub`'s
/// own command buffers. The queue's state after the stream is the last segment's.
pub fn run_segmented(
    g: &'static Gpu,
    sub: &mut Sub,
    qs: &mut QState,
    stream: &[u8],
    child: &mut dyn FnMut() -> Sub,
) -> Option<Option<usize>> {
    let Some(rare) = segmentable(qs, stream) else {
        if translate_lanes() != 0 {
            seg_stats::SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        return None;
    };
    use std::sync::atomic::Ordering::Relaxed;
    let t0 = std::time::Instant::now();
    let (segs, park) = plan(g, qs, stream);
    seg_stats::PRE_NS.fetch_add(t0.elapsed().as_nanos() as u64, Relaxed);
    seg_stats::STREAMS.fetch_add(1, Relaxed);
    seg_stats::SEGMENTS.fetch_add(segs.len() as u64, Relaxed);
    let t1 = std::time::Instant::now();
    let n = segs.len();
    if translate_lanes() > 1 && n > 1 && (!rare || rare_split()) && par_stream_allowed() {
        let mut q = if rare {
            run_mixed(g, sub, stream, segs, child)
        } else {
            par::run(g, sub, stream, segs, child)
        };
        q.seg = false;
        q.seg_rc.clear();
        *qs = q;
        seg_stats::RUN_NS.fetch_add(t1.elapsed().as_nanos() as u64, Relaxed);
        return Some(park);
    }
    let mut segs = segs.into_iter().peekable();
    let mut last: Option<QState> = None;
    while let Some(s) = segs.next() {
        let mut c = child();
        super::queue::child_begin(sub, &mut c);
        let mut wq = s.entry;
        wq.seg = true;
        wq.seg_rc = s.rc;
        wq.seg_mem = s.mem;
        let draws = translate_segment(g, &mut c, &mut wq, stream, s.start, s.end);
        seg_stats::LARGEST.fetch_max(draws, Relaxed);
        if translate_check() {
            if let Some(next) = segs.peek() {
                let d = next.entry.state_diff(&wq);
                if !d.is_empty() {
                    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                    seg_stats::DIFFS.fetch_add(1, Relaxed);
                    if N.fetch_add(1, Relaxed) < 20 {
                        crate::vklog!(
                            "translate check: segment at {} of a stream of {} bytes ({n} segments) starts from a state that differs from the one before it left in: {}",
                            next.start,
                            stream.len(),
                            d.join(", ")
                        );
                    }
                }
            }
        }
        super::queue::child_join(sub, c);
        last = Some(wq);
    }
    if let Some(mut q) = last {
        q.seg = false;
        q.seg_rc.clear();
        *qs = q;
    }
    seg_stats::RUN_NS.fetch_add(t1.elapsed().as_nanos() as u64, Relaxed);
    Some(park)
}

/// `NXGFX_PAR_SERIALIZE` (diagnosis, OOT-FLASH2): 1 a parallel run's segments are translated one at a time (in the
/// lanes' order); `sets` only their stage sets are built one at a time; unset 0.
fn par_serialize() -> u8 {
    static V: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *V.get_or_init(|| match std::env::var("NXGFX_PAR_SERIALIZE").as_deref() {
        Ok("1") => 1,
        Ok("sets") => 2,
        Ok("records") => 3,
        Ok("draws") => 4,
        Ok("nondraws") => 5,
        _ => 0,
    })
}

/// `NXGFX_PAR_STREAMS=<mask>` (diagnosis, OOT-FLASH2): only the segmented streams of a frame whose place in it (0 the
/// frame's first segmented stream, 1 the second, ...; 63 and on share bit 63) has its bit set are translated in
/// parallel; the others take the serial segment path (`NXGFX_TRANSLATE_THREADS=1`'s). Unset: every stream.
fn par_stream_allowed() -> bool {
    static MASK: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let Some(mask) = *MASK.get_or_init(|| {
        std::env::var("NXGFX_PAR_STREAMS").ok().and_then(|v| {
            let v = v.trim();
            match v.strip_prefix("0x") {
                Some(h) => u64::from_str_radix(h, 16).ok(),
                None => v.parse().ok(),
            }
        })
    }) else {
        return true;
    };
    // (frame, segmented streams of it so far): only the replay thread asks
    static AT: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((u64::MAX, 0));
    let f = super::present::frames();
    let mut a = AT.lock().unwrap();
    if a.0 != f {
        *a = (f, 0);
    }
    let k = a.1.min(63);
    a.1 += 1;
    mask >> k & 1 != 0
}

/// Whether `stream` holds a record that is translated on the replay thread only (DLSS, a downsample, a depth resolve:
/// rare, with their own images and passes): its segments are translated one after another there.
fn is_rare(opc: u32) -> bool {
    matches!(opc, op::DLSS | op::DOWNSAMPLE | op::RESOLVE_DEPTH)
}

/// A stream holding a rare record (`is_rare`) is translated one segment after another on the replay thread, all of
/// it (as before TRANSLATE-COST). `NXGFX_TRANSLATE_RARE_SPLIT=1`: only the segments holding one (`run_mixed`). Off by
/// default (lead, 2026-11-26): no title measured uses it (MKW never takes this path), so its ordering is unverified.
fn rare_split() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_TRANSLATE_RARE_SPLIT").as_deref() == Ok("1"))
}

/// Whether segment `s` of `stream` holds a rare record.
fn seg_has_rare(stream: &[u8], s: &Segment) -> bool {
    let mut p = s.start;
    while p + 8 <= s.end {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        if is_rare(h.op) {
            return true;
        }
        p += (h.size as usize).max(8);
    }
    false
}

/// A stream with rare records (Mario Kart World: one a frame): the segments holding one are translated on the replay
/// thread at their place, the runs of segments between them in parallel (`par::run`), one run after another. Every
/// segment records its first-use initializations into the parent's upload buffer, as a parallel run's do, so the buffer
/// holds them in the order they were made (audit H1). A parallel run that translated a segment again at its join (that
/// one recorded into its own upload buffer, which runs after the parent's) ends the sharing: from there on every
/// segment is translated on the replay thread into its own upload buffer, in order, as the sequential path does.
/// Returns the queue's state after the last segment.
fn run_mixed(
    g: &'static Gpu,
    sub: &mut Sub,
    stream: &[u8],
    segs: Vec<Segment>,
    child: &mut dyn FnMut() -> Sub,
) -> QState {
    let mut shared = true;
    let mut last: Option<QState> = None;
    let mut group: Vec<Segment> = Vec::new();
    for s in segs {
        if !seg_has_rare(stream, &s) {
            group.push(s);
            continue;
        }
        mixed_group(g, sub, stream, std::mem::take(&mut group), child, &mut shared, &mut last);
        mixed_check(&last, Some(&s));
        last = Some(mixed_serial(g, sub, stream, s, child, shared));
    }
    mixed_group(g, sub, stream, group, child, &mut shared, &mut last);
    last.expect("a stream in segments has segments")
}

/// A run of `run_mixed`'s segments without a rare record: in parallel while the upload buffer is shared, else one
/// after another.
fn mixed_group(
    g: &'static Gpu,
    sub: &mut Sub,
    stream: &[u8],
    group: Vec<Segment>,
    child: &mut dyn FnMut() -> Sub,
    shared: &mut bool,
    last: &mut Option<QState>,
) {
    use std::sync::atomic::Ordering::Relaxed;
    if group.len() >= 2 && *shared {
        mixed_check(last, group.first());
        let before = seg_stats::REDO.load(Relaxed);
        *last = Some(par::run(g, sub, stream, group, child));
        if seg_stats::REDO.load(Relaxed) != before {
            *shared = false;
        }
        return;
    }
    for s in group {
        mixed_check(last, Some(&s));
        *last = Some(mixed_serial(g, sub, stream, s, child, *shared));
    }
}

/// `NXGFX_TRANSLATE_CHECK` across `run_mixed`'s pieces: segment `next` starts from the state the one before it left.
fn mixed_check(last: &Option<QState>, next: Option<&Segment>) {
    if !translate_check() {
        return;
    }
    if let (Some(l), Some(n)) = (last, next) {
        let d = n.entry.state_diff(l);
        if !d.is_empty() && seg_stats::DIFFS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
            crate::vklog!(
                "translate check (mixed): segment at {} starts from a state that differs from the one before it left in: {}",
                n.start,
                d.join(", ")
            );
        }
    }
}

/// One segment of `run_mixed` on the replay thread, into a child of `sub`; `shared`: its first-use initializations go
/// into the parent's upload buffer. Returns the queue's state after it.
fn mixed_serial(
    g: &'static Gpu,
    sub: &mut Sub,
    stream: &[u8],
    s: Segment,
    child: &mut dyn FnMut() -> Sub,
    shared: bool,
) -> QState {
    let mut c = child();
    super::queue::child_begin(sub, &mut c);
    let own = shared.then(|| super::queue::share_pre(&super::queue::child_init(sub), &mut c));
    let mut wq = s.entry;
    wq.seg = true;
    wq.seg_rc = s.rc;
    wq.seg_mem = s.mem;
    let draws = translate_segment(g, &mut c, &mut wq, stream, s.start, s.end);
    seg_stats::LARGEST.fetch_max(draws, std::sync::atomic::Ordering::Relaxed);
    if let Some(own) = own {
        super::queue::unshare_pre(&mut c, own);
    }
    super::queue::child_join(sub, c);
    wq
}

/// Records [start, stop) of `stream` into the child `c` from the state `wq`, and ends its pass; a segment of a parallel
/// run that gives up at the gate (`gate`) stops at once. Returns the draws translated.
fn translate_segment(
    g: &Gpu,
    c: &mut Sub,
    wq: &mut QState,
    stream: &[u8],
    start: usize,
    stop: usize,
) -> u64 {
    let timing = op_times::on();
    let gated = super::gate::parallel();
    let (mut p, mut draws) = (start, 0u64);
    while p < stop {
        let h = unsafe { rd::<op_hdr>(stream.as_ptr().add(p)) };
        let sz = h.size as usize;
        let rec = &stream[p..p + sz];
        super::queue::wait_diag::record(p, h.op, wq.prog[5].as_ref().map(|m| m.key));
        let t = timing.then(std::time::Instant::now);
        // (diagnosis, OOT-FLASH2) `NXGFX_PAR_SERIALIZE=records|draws|nondraws`: those records one at a time across lanes
        static REC_ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let one = gated
            && match par_serialize() {
                3 => true,
                4 => is_draw(h.op),
                5 => !is_draw(h.op),
                _ => false,
            };
        let _one = one.then(|| REC_ONE.lock().unwrap_or_else(|e| e.into_inner()));
        let ok = record(g, c, wq, h.op, rec);
        drop(_one);
        // a segment's waits were evaluated by the pre-pass (it ends where the stream parks): none parks here (audit L8)
        debug_assert!(ok, "a wait parked inside a segment");
        if let Some(t) = t {
            op_times::add(h.op, t.elapsed().as_nanos() as u64);
        }
        draws += is_draw(h.op) as u64;
        p += sz;
        if gated && super::gate::given_up() {
            break;
        }
    }
    // `end` but for its clearing of the inline uniform updates: those are the submission's (the stream's caller ends
    // it once the last segment's state is the queue's)
    flush_ndve(g, c, wq);
    end_pass(g, c, wq);
    // (outside any pass now: the log is copied to host-cached memory as at submission)
    super::gmem::end_submit(g, c);
    draws
}

/// Parallel translation of a stream's segments (MKW-RECORD step 4, `NXGFX_TRANSLATE_THREADS` = N > 1). The replay
/// thread (lane 0) and N - 1 persistent `vk translate` threads (lanes 1.., a command pool each) take the segments in
/// order from a counter and translate each into a child submission from its entry state; shared state changes only
/// through the gate (`gate`). The replay thread then joins them in stream order: a child whose result stands joins
/// its parent; any other is dropped (retired with the parent, never submitted) and its segment translated again here,
/// from its entry state.
mod par {
    use super::super::{gate, queue};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::{Arc, Condvar, Mutex};

    /// Moved to or shared with the translation threads: QState holds the queue's state as plain data and `RefCell`
    /// caches; each value is used by one thread at a time (taken from its slot under the slot's lock).
    struct Own<T>(T);
    unsafe impl<T> Send for Own<T> {}
    unsafe impl<T> Sync for Own<T> {}

    struct Job {
        g: &'static Gpu,
        stream: Own<(*const u8, usize)>,
        segs: Vec<Mutex<Option<Own<Segment>>>>,
        out: Vec<Mutex<Option<Own<(Sub, QState, u64)>>>>,
        next: AtomicUsize,
        init: queue::ChildInit,
        run: gate::Run,
        /// translation threads inside this job
        busy: Mutex<usize>,
        idle: Condvar,
        /// when it was handed out (the lanes' wake-up time, `seg_stats::WAKE_NS`)
        t0: std::time::Instant,
    }

    struct Pool {
        job: Option<Arc<Job>>,
        gen: u64,
    }
    static POOL: Mutex<Pool> = Mutex::new(Pool { job: None, gen: 0 });
    static WAKE: Condvar = Condvar::new();

    fn start(lanes: usize) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            for lane in 1..lanes {
                std::thread::Builder::new()
                    .name(format!("vk translate {lane}"))
                    .spawn(move || worker(lane))
                    .expect("translation thread");
            }
            crate::vklog!("translate: {lanes} lanes (the replay thread and {} translation threads)", lanes - 1);
        });
    }

    fn worker(lane: usize) {
        let mut seen = 0;
        loop {
            let job = {
                let mut p = POOL.lock().unwrap();
                loop {
                    if let Some(j) = p.job.as_ref().filter(|_| p.gen != seen) {
                        let j = j.clone();
                        seen = p.gen;
                        *j.busy.lock().unwrap() += 1;
                        break j;
                    }
                    p = WAKE.wait(p).unwrap();
                }
            };
            let g = job.g;
            seg_stats::WAKE_NS.fetch_add(job.t0.elapsed().as_nanos() as u64, Relaxed);
            seg_stats::WAKES.fetch_add(1, Relaxed);
            work(&job, &mut || queue::lane_sub(g, lane), false);
            let mut b = job.busy.lock().unwrap();
            *b -= 1;
            if *b == 0 {
                job.idle.notify_all();
            }
        }
    }

    /// Takes segments until none is left.
    fn work(job: &Job, mk: &mut dyn FnMut() -> Sub, replay: bool) {
        loop {
            let k = job.next.fetch_add(1, Relaxed);
            if k >= job.segs.len() {
                return;
            }
            seg_stats::LANE0_SEGS[replay as usize].fetch_add(1, Relaxed);
            let Some(Own(s)) = job.segs[k].lock().unwrap().take() else {
                continue;
            };
            let mut c = mk();
            queue::child_begin_with(&job.init, &mut c);
            // first-use initializations go into the parent's upload buffer, in the order they are made (audit H1)
            let own_pre = queue::share_pre(&job.init, &mut c);
            let mut wq = s.entry;
            wq.seg = true;
            wq.seg_rc = s.rc;
            wq.seg_mem = s.mem;
            // SAFETY: the stream outlives the job (`run` waits until no thread is inside it)
            let stream = unsafe { std::slice::from_raw_parts(job.stream.0 .0, job.stream.0 .1) };
            // (diagnosis, OOT-FLASH2) `NXGFX_PAR_SERIALIZE=1`: one segment translated at a time, in the order the lanes
            // get here (not the stream's): separates a race between simultaneous translations from an order effect
            static ONE: Mutex<()> = Mutex::new(());
            let _one = (par_serialize() == 1).then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()));
            job.run.enter(k);
            let t = std::time::Instant::now();
            let draws = translate_segment(job.g, &mut c, &mut wq, stream, s.start, s.end);
            seg_stats::LANE_NS.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
            job.run.leave(k);
            queue::unshare_pre(&mut c, own_pre);
            *job.out[k].lock().unwrap() = Some(Own((c, wq, draws)));
        }
    }

    /// Translates `segs` in parallel and joins them into `sub`; returns the queue's state after the last one.
    pub(super) fn run(
        g: &'static Gpu,
        sub: &mut Sub,
        stream: &[u8],
        segs: Vec<Segment>,
        child: &mut dyn FnMut() -> Sub,
    ) -> QState {
        use std::sync::atomic::Ordering::Relaxed;
        start(translate_lanes());
        // objects made once (the zero buffer, the stand-in images): made here, before any segment could
        let _ = zero_buffer(g, sub);
        if DUMMY.lock().unwrap().is_none() {
            let _ = dummy_view(g, sub, target::T2D, false);
        }
        let n = segs.len();
        // entry states kept for segments translated again at the join
        let mut again: Vec<Option<Segment>> = segs
            .iter()
            .map(|s| {
                Some(Segment {
                    start: s.start,
                    end: s.end,
                    entry: s.entry.fork_state(),
                    rc: s.rc.clone(),
                    mem: s.mem.clone(),
                })
            })
            .collect();
        let job = Arc::new(Job {
            g,
            stream: Own((stream.as_ptr(), stream.len())),
            segs: segs.into_iter().map(|s| Mutex::new(Some(Own(s)))).collect(),
            out: (0..n).map(|_| Mutex::new(None)).collect(),
            next: AtomicUsize::new(0),
            init: queue::child_init(sub),
            run: gate::Run::new(n),
            busy: Mutex::new(0),
            idle: Condvar::new(),
            t0: std::time::Instant::now(),
        });
        {
            let mut p = POOL.lock().unwrap();
            p.gen += 1;
            p.job = Some(job.clone());
        }
        WAKE.notify_all();
        // the replay thread's children come from the command pool of the parent's upload buffer, which the lanes
        // record into meanwhile (`queue::share_pre`): made under that buffer's lock
        work(
            &job,
            &mut || {
                let _l = gate::pre_pool_lock();
                child()
            },
            true,
        );
        POOL.lock().unwrap().job = None;
        let tw = std::time::Instant::now();
        {
            let mut b = job.busy.lock().unwrap();
            while *b > 0 {
                b = job.idle.wait(b).unwrap();
            }
        }
        seg_stats::JOIN_WAIT_NS.fetch_add(tw.elapsed().as_nanos() as u64, Relaxed);
        seg_stats::PAR.fetch_add(1, Relaxed);
        let mut later = 0u64;
        let mut last: Option<QState> = None;
        let mut gathered: Vec<Seeds> = Vec::new();
        let mut redone: Vec<usize> = Vec::new();
        let mut sizes: Vec<u64> = Vec::new();
        for k in 0..n {
            let Some(Own((c, wq, draws))) = job.out[k].lock().unwrap().take() else {
                unreachable!("segment {k} of {n} was not translated");
            };
            seg_stats::LARGEST.fetch_max(draws, Relaxed);
            sizes.push(draws);
            let s = again[k].take().unwrap();
            let (c, wq) = if job.run.stands(k, &mut later) {
                (c, wq)
            } else {
                // translated again from its entry state, in order (nothing else is translated now)
                seg_stats::REDO.fetch_add(1, Relaxed);
                redone.push(k);
                sub.dropped.push(c);
                let mut c = child();
                queue::child_begin_with(&job.init, &mut c);
                let mut wq = s.entry;
                wq.seg = true;
                wq.seg_rc = s.rc;
                wq.seg_mem = s.mem;
                let before = gate::changes();
                job.run.redo(Some(k));
                translate_segment(g, &mut c, &mut wq, stream, s.start, s.end);
                job.run.redo(None);
                if gate::changes() != before {
                    // every later parallel result was made before this change
                    later = u64::MAX;
                    job.run.changed_at_join();
                }
                (c, wq)
            };
            if translate_check() {
                if let Some(Some(next)) = again.get(k + 1) {
                    let d = next.entry.state_diff(&wq);
                    if !d.is_empty() && seg_stats::DIFFS.fetch_add(1, Relaxed) < 20 {
                        crate::vklog!(
                            "translate check (parallel): segment at {} ({n} segments) starts from a state that differs from the one before it left in: {}",
                            next.start,
                            d.join(", ")
                        );
                    }
                }
            }
            queue::child_join(sub, c);
            // (segment seeding) the copies of every segment but the last, gathered for the streams after this one
            if let Some(prev) = last.replace(wq) {
                if set_seed_on() {
                    gathered.push(seeds_of(&mut prev.shadow.borrow_mut()));
                }
            }
        }
        queue::child_settle(sub, &job.init);
        super::run_ring::note(sub.frame, sub.serial, &sizes, &redone, &job.run.takeover_list());
        let last: QState = last.expect("a parallel run has segments");
        if set_seed_on() && !gathered.is_empty() {
            // newest first (the last segment's own copies stay its state's working copies)
            gathered.reverse();
            let mut last = last;
            last.seed = Some(seeds_merge(gathered, last.seed.as_deref()));
            return last;
        }
        last
    }
}

/// Replay time by record kind (`NXGFX_OP_TIMES=1`, diagnosis): every 600 presents a `[vk] replay by record` line
/// with the kinds that took the most time, per frame.
pub mod op_times {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
    static N: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
    pub fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("NXGFX_OP_TIMES").as_deref() == Ok("1"))
    }
    pub fn add(op: u32, ns: u64) {
        let i = (op as usize).min(127);
        NS[i].fetch_add(ns, Ordering::Relaxed);
        N[i].fetch_add(1, Ordering::Relaxed);
    }
    /// Called once a present: the line every 600.
    pub fn frame(frame: u64) {
        if !on() || frame % 600 != 0 {
            return;
        }
        let mut v: Vec<(u64, u64, usize)> = (0..128)
            .map(|i| (NS[i].swap(0, Ordering::Relaxed), N[i].swap(0, Ordering::Relaxed), i))
            .filter(|x| x.1 > 0)
            .collect();
        v.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let total: u64 = v.iter().map(|x| x.0).sum();
        let parts: Vec<String> = v
            .iter()
            .take(14)
            .map(|&(ns, n, i)| format!("op {i}: {:.2} ms ({:.0} x {:.2} us)", ns as f64 / 600.0 / 1e6, n as f64 / 600.0, ns as f64 / n as f64 / 1e3))
            .collect();
        crate::vklog!("replay by record, per frame over the last 600: {:.2} ms in all; {}", total as f64 / 600.0 / 1e6, parts.join(", "));
    }
}

/// One record; false = this wait parks the queue.
fn record(g: &Gpu, sub: &mut Sub, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    let r = record_op(g, sub, qs, opc, rec);
    // a capture is open around one draw only (no other pipeline may be bound while it is active)
    if qs.tf_active > 0 {
        tf_end(g, sub, qs);
    }
    r
}

/// The four capture counters (Vulkan continues a capture of several draws from them).
fn tf_counters(g: &Gpu) -> Option<vk::Buffer> {
    static B: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let b = B.get_or_init(|| {
        g.buffer(
            16,
            vk::BufferUsageFlags::TRANSFORM_FEEDBACK_COUNTER_BUFFER_EXT,
            MemoryLocation::GpuOnly,
            "transform feedback counters",
        )
        .ok()
        .map(|b| {
            let h = vk::Handle::as_raw(b.buf) as usize;
            std::mem::forget(b);
            h
        })
    });
    b.map(|h| vk::Handle::from_raw(h as u64))
}

/// Opens the capture of the draw about to be recorded (its pipeline uses the capture variant).
fn tf_begin(g: &Gpu, sub: &mut Sub, qs: &mut QState, l: &super::xfb::Layout) {
    let xfb = &g.d.xfb;
    let mut bufs = vec![];
    let mut offs = vec![];
    let mut sizes = vec![];
    for i in 0..l.nbuf as usize {
        let (a, n) = qs.tf[i];
        match if a != 0 && n != 0 {
            super::mem::resolve(g, sub, a, n)
        } else {
            None
        } {
            Some((b, o, _)) if o % 4 == 0 => {
                super::mem::note_gpu_write(g, sub, a, n);
                bufs.push(b);
                offs.push(o);
                sizes.push(n);
            }
            _ => {
                crate::log::red_once(&format!("transform feedback buffer {i} ({a:#x}, {n} bytes) is in no memory pool or not word aligned: the capture is not written"));
                bufs.push(zero_buffer(g, sub));
                offs.push(0);
                sizes.push(16);
            }
        }
    }
    let cb = sub.main;
    unsafe {
        (xfb.fp().cmd_bind_transform_feedback_buffers_ext)(
            cb,
            0,
            bufs.len() as u32,
            bufs.as_ptr(),
            offs.as_ptr(),
            sizes.as_ptr(),
        )
    };
    let cnt = tf_counters(g);
    match (qs.tf_cont, cnt) {
        (true, Some(c)) => {
            let cs: Vec<vk::Buffer> = (0..l.nbuf).map(|_| c).collect();
            let co: Vec<u64> = (0..l.nbuf as u64).map(|i| 4 * i).collect();
            unsafe {
                (xfb.fp().cmd_begin_transform_feedback_ext)(
                    cb,
                    0,
                    cs.len() as u32,
                    cs.as_ptr(),
                    co.as_ptr(),
                )
            };
        }
        _ => unsafe {
            (xfb.fp().cmd_begin_transform_feedback_ext)(
                cb,
                0,
                0,
                core::ptr::null(),
                core::ptr::null(),
            )
        },
    }
    qs.tf_active = l.nbuf;
}

fn tf_end(g: &Gpu, sub: &mut Sub, qs: &mut QState) {
    let n = qs.tf_active;
    qs.tf_active = 0;
    qs.tf_cont = true;
    let cb = sub.main;
    match tf_counters(g) {
        Some(c) => {
            let cs: Vec<vk::Buffer> = (0..n).map(|_| c).collect();
            let co: Vec<u64> = (0..n as u64).map(|i| 4 * i).collect();
            unsafe {
                (g.d.xfb.fp().cmd_end_transform_feedback_ext)(
                    cb,
                    0,
                    cs.len() as u32,
                    cs.as_ptr(),
                    co.as_ptr(),
                )
            };
        }
        None => unsafe {
            (g.d.xfb.fp().cmd_end_transform_feedback_ext)(
                cb,
                0,
                0,
                core::ptr::null(),
                core::ptr::null(),
            )
        },
    }
}

fn record_op(g: &Gpu, sub: &mut Sub, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    // Binding records may build a later immutable dispatch snapshot. Any command
    // with externally visible work first replays an incomplete transaction.
    if !matches!(
        opc,
        op::BIND_PROGRAM
            | op::BIND_UBO
            | op::BIND_UBO_SMALL
            | op::BIND_SSBO
            | op::BIND_TEX
            | op::BIND_SAMP
            | op::BIND_IMG
            | op::BIND_TEX1
            | op::SET_TEX_POOL
            | op::SET_SAMP_POOL
            | op::PUSH_CONST
            | op::BUFS_DEFERRED
            | op::BARRIER
            | op::DISPATCH
    ) {
        flush_ndve(g, sub, qs);
    }
    // a pass dump also names the work between draws that writes images or memory (clears, copies, dispatches, render
    // conditions), so a target's content that no draw explains can be traced to its op
    if passdump::active() {
        let name = match opc {
            op::CLEAR_COLOR => "clear colour",
            op::CLEAR_DS => "clear depth / stencil",
            op::CLEAR_TEX => "clear texture",
            op::CLEAR_BUF => "clear buffer",
            op::COPY_B2B => "copy buffer to buffer",
            op::COPY_B2T => "copy buffer to texture",
            op::COPY_T2B => "copy texture to buffer",
            op::COPY_T2T => "copy texture to texture",
            op::COPY_STRIDE => "strided copy",
            op::DISPATCH => "dispatch",
            op::RENDER_COND => "render condition",
            op::DOWNSAMPLE => "downsample",
            op::RESOLVE_DEPTH => "resolve depth",
            op::DRAW_TEX => "draw texture",
            _ => "",
        };
        if !name.is_empty() {
            super::framelog::op(name);
            let head: Vec<String> = rec
                .chunks_exact(4)
                .take(8)
                .map(|c| format!("{:x}", u32::from_le_bytes(c.try_into().unwrap())))
                .collect();
            let rect = if matches!(opc, op::CLEAR_COLOR | op::CLEAR_DS) {
                let r = clear_rect(qs).rect;
                format!(
                    " rect {},{} {}x{}",
                    r.offset.x, r.offset.y, r.extent.width, r.extent.height
                )
            } else {
                String::new()
            };
            crate::vklog!(
                "pass dump {}: op {name} [{}]{rect}{}",
                passdump::pass_no(),
                head.join(" "),
                if !qs.render_on {
                    " (render condition false)"
                } else {
                    ""
                }
            );
        }
    }
    if is_state_op(opc) {
        return state_op(g, qs, opc, rec);
    }
    emit_op(g, sub, qs, opc, rec)
}

/// The records that only change the queue's state (`QState`): they record no command and touch no submission, so
/// the state a stream leaves can be worked out ahead of its commands (MKW-RECORD: segments of one stream are
/// translated from the state their first record sees). `state_op` and `state_op2` run them.
fn is_state_op(opc: u32) -> bool {
    matches!(
        opc,
        op::END
            | op::WAIT_SYNC
            | op::VIEWPORTS
            | op::SCISSOR
            | op::DEPTH_RANGE
            | op::BIND_PROGRAM
            | op::BIND_STATE
            | op::BIND_VATTR
            | op::BIND_VSTREAM
            | op::BIND_VBUF
            | op::BIND_VBUF1
            | op::BIND_UBO
            | op::BIND_UBO_SMALL
            | op::BIND_SSBO
            | op::BIND_TEX
            | op::BIND_SAMP
            | op::BIND_IMG
            | op::BIND_TEX1
            | op::SET_TEX_POOL
            | op::SET_SAMP_POOL
            | op::STENCIL
            | op::POLY_OFFSET
            | op::BLEND_COLOR
            | op::PRIM_RESTART
            | op::LINE_WIDTH
            | op::DEPTH_CLAMP
            | op::RAST_DISCARD
            | op::CONS_RASTER
            | op::PATCH_SIZE
            | op::PUSH_CONST
            | op::BUFS_DEFERRED
            | op::RENDER_COND
            | op::ALPHA_REF
            | op::DEPTH_BOUNDS
            | op::SAMPLE_MASK
            | op::POINT_SIZE
            | op::TESS_LEVELS
            | op::PROVOKING
            | op::VP_SWIZZLE
            | op::TF_BIND
            | op::TF_STATE
    )
}

/// SetRenderTargets' state: the targets (the pass they were drawn in is ended first by the caller).
/// Whether a SetRenderTargets record names exactly the targets set now (`set_rt_state` would leave the state as it
/// is): the same count, the same texture objects with the same views in every colour slot, the same depth target.
/// A record with a target that is not an initialized texture is never the same (it takes the old path, which logs it).
fn same_targets(qs: &QState, rec: &[u8]) -> bool {
    let r: p_set_rt = rd_payload(rec);
    if r.n.clamp(0, 8) as usize != qs.rt_n {
        return false;
    }
    let same = |cur: &Rt, t: Option<tex_t>, view: Option<view_t>| match (cur.tex, t) {
        (None, None) => true,
        (Some(c), Some(t)) => t.valid() && c.serial == t.serial && cur.view == view,
        _ => false,
    };
    for i in 0..qs.rt_n {
        let t = (!r.color[i].is_null())
            .then(|| unsafe { record_texture::<p_set_rt>(rec, i, r.color[i]) });
        let view = (t.is_some() && r.has_cview[i] != 0).then_some(r.cview[i]);
        if !same(&qs.rt[i], t, view) {
            return false;
        }
    }
    let t = (!r.depth.is_null())
        .then(|| unsafe { record_texture::<p_set_rt>(rec, qs.rt_n, r.depth) });
    let view = (t.is_some() && r.has_dview != 0).then_some(r.dview);
    same(&qs.rt_depth, t, view)
}

#[cfg(test)]
mod clear_load_tests {
    use super::*;

    fn color(slot: usize, v: f32, scissor: Option<[i32; 4]>) -> PendClear {
        PendClear {
            slot,
            aspects: vk::ImageAspectFlags::COLOR,
            value: vk::ClearValue { color: vk::ClearColorValue { float32: [v; 4] } },
            scissor,
        }
    }
    fn ds(aspects: vk::ImageAspectFlags, depth: f32, scissor: Option<[i32; 4]>) -> PendClear {
        PendClear {
            slot: 8,
            aspects,
            value: vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth, stencil: 7 } },
            scissor,
        }
    }
    const E: vk::Extent2D = vk::Extent2D { width: 1920, height: 1080 };
    fn red(v: Option<vk::ClearValue>) -> Option<f32> {
        v.map(|v| unsafe { v.color.float32[0] })
    }

    /// A kept clear that covers the pass is its attachment's load value (no scissor, or one at least as large as
    /// the pass); one a scissor cuts short is drawn after the pass begins, with the rectangle a drawn clear has.
    #[test]
    fn whole_clears_load_and_cut_ones_are_drawn() {
        let p = resolve_clears(
            &[color(0, 0.5, None), color(1, 0.25, Some([0, 0, 2048, 2048])), color(2, 1.0, Some([0, 0, 1920, 512]))],
            E,
            1.0,
            true,
        );
        assert_eq!(red(p.color[0]), Some(0.5));
        assert_eq!(red(p.color[1]), Some(0.25));
        assert!(p.color[2].is_none());
        assert_eq!(p.after.len(), 1);
        assert_eq!(p.after[0].0.color_attachment, 2);
        assert_eq!(p.after[0].1.rect.extent, vk::Extent2D { width: 1920, height: 512 });
        assert!(p.touches_color(0) && p.touches_color(2) && !p.touches_color(3) && !p.touches_ds());
    }

    /// Order is kept: a whole clear replaces what was kept for its attachment before it, a cut one after a whole one
    /// is drawn over the load value, and the last whole clear's value is the one loaded.
    #[test]
    fn later_clears_win_as_when_drawn_in_order() {
        let cut = Some([10, 10, 100, 100]);
        let p = resolve_clears(&[color(0, 0.1, cut), color(0, 0.2, None), color(0, 0.3, None)], E, 1.0, true);
        assert_eq!(red(p.color[0]), Some(0.3));
        assert!(p.after.is_empty(), "the cut clear before the whole ones is overwritten by them");
        let p = resolve_clears(&[color(0, 0.2, None), color(0, 0.1, cut), color(1, 0.4, cut)], E, 1.0, true);
        assert_eq!(red(p.color[0]), Some(0.2));
        assert_eq!(p.after.len(), 2);
        assert_eq!(unsafe { p.after[0].0.clear_value.color.float32[0] }, 0.1);
    }

    /// Depth and stencil are loaded apart: a clear of one aspect leaves the other loaded from the image, and a whole
    /// clear of one aspect takes only that aspect out of a cut clear of both kept before it.
    #[test]
    fn depth_and_stencil_are_planned_by_aspect() {
        let (d, s) = (vk::ImageAspectFlags::DEPTH, vk::ImageAspectFlags::STENCIL);
        let p = resolve_clears(&[ds(d, 1.0, None)], E, 1.0, true);
        assert!(p.depth.is_some() && p.stencil.is_none() && p.touches_ds());
        assert_eq!(unsafe { p.depth.unwrap().depth_stencil.depth }, 1.0);
        let p = resolve_clears(&[ds(d | s, 0.5, Some([0, 0, 8, 8])), ds(d, 1.0, None)], E, 1.0, true);
        assert!(p.depth.is_some() && p.stencil.is_none());
        assert_eq!(p.after.len(), 1);
        assert_eq!(p.after[0].0.aspect_mask, s);
        let p = resolve_clears(&[ds(d | s, 0.0, None)], E, 1.0, true);
        assert!(p.depth.is_some() && p.stencil.is_some() && p.after.is_empty());
        // nothing to clear: no aspects, or a scissor outside the pass
        let p = resolve_clears(&[ds(vk::ImageAspectFlags::empty(), 0.0, None), color(0, 1.0, Some([4000, 0, 8, 8]))], E, 1.0, true);
        assert!(!p.touches_ds() && !p.touches_color(0));
    }

    /// A layered pass draws its clears as before (a drawn clear reaches layer 0 alone, a load value every layer).
    #[test]
    fn a_layered_pass_keeps_its_clears_drawn() {
        let p = resolve_clears(&[color(0, 0.5, None)], E, 1.0, false);
        assert!(p.color[0].is_none());
        assert_eq!(p.after.len(), 1);
        assert_eq!(p.after[0].1.rect.extent, E);
        assert_eq!((p.after[0].1.base_array_layer, p.after[0].1.layer_count), (0, 1));
    }

    /// Kept clears go into the next pass only when the targets set then are the ones they were asked for.
    #[test]
    fn kept_clears_belong_to_their_targets() {
        let mut qs = QState::new(false);
        assert!(!pend_targets_set(&qs), "nothing kept");
        qs.rt_n = 1;
        qs.pend_rt = Some((qs.rt, qs.rt_n, qs.rt_depth));
        assert!(pend_targets_set(&qs));
        qs.rt_n = 2;
        assert!(!pend_targets_set(&qs), "another count of colour targets");
        qs.rt_n = 1;
        qs.rt[0].view = Some(view_t { min_layer: 1, ..Default::default() });
        assert!(pend_targets_set(&qs), "no texture in the slot either way: the view alone is nothing");
    }
}

#[cfg(test)]
mod same_targets_tests {
    use super::*;

    /// A SetRenderTargets record of `colors` (serial, view) and a depth target, snapshots after the payload.
    fn record(colors: &[(u64, Option<view_t>)], depth: Option<(u64, Option<view_t>)>) -> Vec<u8> {
        let off = 8 + snap_off(core::mem::size_of::<p_set_rt>());
        let mut rec = vec![0u8; off + 9 * core::mem::size_of::<tex_t>()];
        let mut r: p_set_rt = unsafe { core::mem::zeroed() };
        r.n = colors.len() as i32;
        let put = |rec: &mut Vec<u8>, i: usize, serial: u64| {
            let mut t: tex_t = unsafe { core::mem::zeroed() };
            t.magic = MAGIC_TEX;
            t.serial = serial;
            unsafe {
                core::ptr::write_unaligned(
                    rec.as_mut_ptr().add(off + i * core::mem::size_of::<tex_t>()) as *mut tex_t,
                    t,
                )
            };
        };
        // (the pointers only say "set": the snapshots in the record are what is read)
        let set = core::ptr::NonNull::<tex_t>::dangling().as_ptr() as *const tex_t;
        for (i, (serial, view)) in colors.iter().enumerate() {
            r.color[i] = set;
            if let Some(v) = view {
                r.cview[i] = *v;
                r.has_cview[i] = 1;
            }
            put(&mut rec, i, *serial);
        }
        if let Some((serial, view)) = depth {
            r.depth = set;
            if let Some(v) = view {
                r.dview = v;
                r.has_dview = 1;
            }
            put(&mut rec, colors.len(), serial);
        }
        unsafe { core::ptr::write_unaligned(rec.as_mut_ptr().add(8) as *mut p_set_rt, r) };
        rec
    }

    /// A view that sets its layers with a count of 0 takes every layer from its first on, as NVN does: a layered pass
    /// through it (Yoshi's colour grading LUT, one instance per slice of a 32-deep 3D target) draws into all of them.
    #[test]
    fn a_view_of_zero_layers_takes_the_rest() {
        let all = view_t { bits: VW_LAYERS, min_layer: 0, nlayers: 0, ..Default::default() };
        assert_eq!(view_layers_of(32, Some(&all)), 32);
        let from4 = view_t { bits: VW_LAYERS, min_layer: 4, nlayers: 0, ..Default::default() };
        assert_eq!(view_layers_of(32, Some(&from4)), 28);
        let two = view_t { bits: VW_LAYERS, min_layer: 4, nlayers: 2, ..Default::default() };
        assert_eq!(view_layers_of(32, Some(&two)), 2);
        let past = view_t { bits: VW_LAYERS, min_layer: 30, nlayers: 8, ..Default::default() };
        assert_eq!(view_layers_of(32, Some(&past)), 2);
        assert_eq!(view_layers_of(32, None), 32);
        assert_eq!(super::super::image::view_layers(0, 0), 1);
    }

    /// The targets set again are the same; another texture, another view, another count or another depth target
    /// are not.
    #[test]
    fn only_the_very_same_targets_are_the_same() {
        let layer1 = view_t { bits: 2, min_layer: 1, nlayers: 1, ..Default::default() };
        let mut qs = QState::new(false);
        let set = record(&[(10, None), (11, Some(layer1))], Some((20, None)));
        set_rt_state(&mut qs, &set);
        assert!(qs.rt[0].tex.is_some_and(|t| t.serial == 10), "the test's record is read as a real one");
        assert!(same_targets(&qs, &set));
        assert!(!same_targets(&qs, &record(&[(10, None), (12, Some(layer1))], Some((20, None)))));
        assert!(!same_targets(&qs, &record(&[(10, None), (11, None)], Some((20, None)))));
        let layer2 = view_t { min_layer: 2, ..layer1 };
        assert!(!same_targets(&qs, &record(&[(10, None), (11, Some(layer2))], Some((20, None)))));
        assert!(!same_targets(&qs, &record(&[(10, None)], Some((20, None)))));
        assert!(!same_targets(&qs, &record(&[(10, None), (11, Some(layer1))], Some((21, None)))));
        assert!(!same_targets(&qs, &record(&[(10, None), (11, Some(layer1))], None)));
        // no depth target on both sides
        let flat = record(&[(10, None)], None);
        set_rt_state(&mut qs, &flat);
        assert!(same_targets(&qs, &flat));
    }
}

fn set_rt_state(qs: &mut QState, rec: &[u8]) {
    let r: p_set_rt = rd_payload(rec);
    qs.rt_n = r.n.clamp(0, 8) as usize;
    for i in 0..8 {
        qs.rt[i] = Rt {
            tex: None,
            view: None,
        };
        if i < qs.rt_n && !r.color[i].is_null() {
            let t = unsafe { record_texture::<p_set_rt>(rec, i, r.color[i]) };
            if !t.valid() {
                crate::log::red_once("SetRenderTargets: a colour target is not an initialized texture");
            }
            if t.valid() {
                qs.rt[i] = Rt {
                    tex: Some(t),
                    view: if r.has_cview[i] != 0 {
                        Some(r.cview[i])
                    } else {
                        None
                    },
                };
            }
        }
    }
    qs.rt_depth = Rt {
        tex: None,
        view: None,
    };
    if !r.depth.is_null() {
        let t = unsafe { record_texture::<p_set_rt>(rec, qs.rt_n, r.depth) };
        if t.valid() {
            qs.rt_depth = Rt {
                tex: Some(t),
                view: if r.has_dview != 0 {
                    Some(r.dview)
                } else {
                    None
                },
            };
        }
    }
}

/// The ordered global effects of a record (MKW-RECORD): a GPU event signal's pending write (later waits of this
/// stream pass on it), a fence sync's value, a counter report's note (later render conditions read it). They run in
/// stream order: by `record_op` on the serial path, by the stream's pre-pass when it is translated in segments.
fn global_op(g: &Gpu, opc: u32, rec: &[u8]) {
    match opc {
        op::SIGNAL_EVENT => {
            let (addr, mode, value): (u64, u32, u32) =
                unsafe { (rd_at(rec, 0), rd_at(rec, 8), rd_at(rec, 12)) };
            let mut ps = g.q.pending_signals.lock().unwrap();
            if mode == event_signal::WRITE {
                ps.insert(addr, (mode, value, g.q.last_fence() + 1));
            } else {
                ps.remove(&addr);
            }
        }
        op::FENCE_SYNC => {
            let s: u64 = unsafe { rd_at(rec, 0) };
            if s != 0 {
                let so = s as *mut sync_t;
                unsafe {
                    (*so).fenced = 1;
                    (*so).fence = g.q.last_fence() + 1;
                }
            }
        }
        op::REPORT_COUNTER => {
            let (kind, addr): (u64, u64) = unsafe { (rd_at(rec, 0), rd_at(rec, 8)) };
            let kind = kind as u32;
            super::counters::rc_note(
                addr,
                kind == counter::TIMESTAMP || kind == counter::TIMESTAMP_TOP,
            );
            if kind == counter::SAMPLES_PASSED {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| crate::vklog!("samples-passed (occlusion) reports in use: each present now waits for the replay to catch up, so their results come back as without asynchronous replay (NXGFX_OCCL_SYNC=0 off)"));
                super::queue::OCCL_FRAME.store(
                    super::present::frames().max(1),
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
        }
        _ => {}
    }
}

/// A record that records commands or changes the submission (every record `is_state_op` leaves out): render targets
/// and clears here, the rest in `emit_op2` and `emit_op3`.
fn emit_op(g: &Gpu, sub: &mut Sub, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    let dev = g.dev();
    pass_ends::at(opc);
    if passdump::active() && super::framelog::enabled() {
        super::framelog::record(opc);
    }
    match opc {
        op::SET_RT => {
            // (counted only: the targets of the open pass set again, where nothing changes and the pass could go on.
            // Mario Kart World does it ~13 times a frame of ~400 passes: keeping the pass there was tried in MKW-2
            // and moved nothing that could be measured, so the pass ends as before)
            if qs.in_pass && same_targets(qs, rec) {
                pass_ends::SAME_RT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            // (clears kept for a pass that has not begun stay kept: their targets may be set again before a draw)
            end_pass_open(g, sub, qs);
            set_rt_state(qs, rec);
            if passdump::active() {
                crate::vklog!(
                    "pass dump {}: render targets set: colour {:?}, depth {:?}",
                    passdump::pass_no(),
                    qs.rt[..qs.rt_n].iter().map(|r| r.tex.map_or(0, |t| t.serial)).collect::<Vec<_>>(),
                    qs.rt_depth.tex.map(|t| t.serial)
                );
            }
        }
        op::CLEAR_COLOR => {
            // conditional rendering covers clears too (agl's clear-once records)
            if !qs.render_on {
                return true;
            }
            super::perf::inc(super::perf::C::Clears);
            let c: p_clear_color = rd_payload(rec);
            let i = c.index.clamp(0, 7) as usize;
            if i >= qs.rt_n || qs.rt[i].tex.is_none() {
                return true;
            }
            if c.mask & 0xf != 0xf {
                crate::log::red_once("ClearColor with a partial channel mask clears every channel");
            }
            let kind = qs.rt[i]
                .tex
                .and_then(|t| format::tex_format(t.d.format))
                .map(|f| f.kind)
                .unwrap_or(Kind::Float);
            let v = match kind {
                Kind::Uint => vk::ClearColorValue {
                    uint32: c.rgba.map(|x| x as u32),
                },
                Kind::Sint => vk::ClearColorValue {
                    int32: c.rgba.map(|x| x as i32),
                },
                _ => vk::ClearColorValue { float32: c.rgba },
            };
            if !qs.in_pass && clear_load() {
                // kept until the pass begins: the attachment's load value where it covers the pass
                if passdump::active() {
                    crate::vklog!(
                        "pass dump {}: clear colour {i} of ser{} kept for its pass (scissor {:?})",
                        passdump::pass_no(),
                        qs.rt[i].tex.map_or(0, |t| t.serial),
                        qs.scissor
                    );
                }
                let c = PendClear {
                    slot: i,
                    aspects: vk::ImageAspectFlags::COLOR,
                    value: vk::ClearValue { color: v },
                    scissor: qs.scissor,
                };
                keep_clear(g, sub, qs, c);
                return true;
            }
            if !begin_pass(g, sub, qs) {
                return true;
            }
            let a = [vk::ClearAttachment {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                color_attachment: i as u32,
                clear_value: vk::ClearValue { color: v },
            }];
            let r = clear_rect(qs);
            if passdump::active() {
                crate::vklog!(
                    "pass dump {}: clear colour {i} of ser{} {:?}",
                    passdump::pass_no(),
                    qs.rt[i].tex.map_or(0, |t| t.serial),
                    r.rect
                );
            }
            if r.rect.extent.width > 0 && r.rect.extent.height > 0 {
                unsafe { dev.cmd_clear_attachments(sub.main, &a, &[r]) };
            }
        }
        op::CLEAR_DS => {
            if !qs.render_on {
                return true;
            }
            super::perf::inc(super::perf::C::Clears);
            let c: p_clear_ds = rd_payload(rec);
            let Some(t) = qs.rt_depth.tex else {
                return true;
            };
            let kind = format::tex_format(t.d.format)
                .map(|f| f.kind)
                .unwrap_or(Kind::Depth);
            let mut asp = vk::ImageAspectFlags::empty();
            if c.depth_mask != 0 && kind != Kind::Stencil {
                asp |= vk::ImageAspectFlags::DEPTH;
            }
            if c.stencil_mask != 0 && matches!(kind, Kind::DepthStencil | Kind::Stencil) {
                asp |= vk::ImageAspectFlags::STENCIL;
            }
            if !qs.in_pass && clear_load() {
                // kept until the pass begins: the attachment's load value where it covers the pass. A stencil
                // clear under a partial write mask clears every bit when drawn too (vkCmdClearAttachments)
                let c = PendClear {
                    slot: 8,
                    aspects: asp,
                    value: vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: c.depth.clamp(0.0, 1.0),
                            stencil: c.stencil as u32,
                        },
                    },
                    scissor: qs.scissor,
                };
                keep_clear(g, sub, qs, c);
                return true;
            }
            if !begin_pass(g, sub, qs) {
                return true;
            }
            if !asp.is_empty() {
                let a = [vk::ClearAttachment {
                    aspect_mask: asp,
                    color_attachment: 0,
                    clear_value: vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: c.depth.clamp(0.0, 1.0),
                            stencil: c.stencil as u32,
                        },
                    },
                }];
                let r = clear_rect(qs);
                if r.rect.extent.width > 0 && r.rect.extent.height > 0 {
                    unsafe { dev.cmd_clear_attachments(sub.main, &a, &[r]) };
                }
            }
        }
        _ => return emit_op2(g, sub, qs, opc, rec),
    }
    true
}

/// A state record (`is_state_op`); the rest of them in `state_op2`.
fn state_op(g: &Gpu, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    let dev = g.dev();
    match opc {
        op::END | op::WAIT_SYNC => {}
        op::VIEWPORTS => {
            let v: p_viewports = rd_payload(rec);
            if v.first == 0 {
                qs.vp_origin = v.v[0][4].to_bits();
            }
            for i in 0..v.n.clamp(0, 16) as usize {
                let k = v.first as usize + i;
                if k < 16 {
                    qs.vp[k] = [v.v[i][0], v.v[i][1], v.v[i][2], v.v[i][3]];
                }
            }
        }
        op::SCISSOR => {
            let s: p_scissor = rd_payload(rec);
            qs.scissor = Some([s.x, s.y, s.w, s.h]);
        }
        op::DEPTH_RANGE => {
            let d: p_depth_range = rd_payload(rec);
            qs.depth_range = [d.n, d.f];
        }
        op::BIND_PROGRAM => {
            let mut b: p_bind_program = rd_payload(rec);
            // NVN2's task and mesh stage bits take the tessellation stages' places
            b.stages = (b.stages & 0x3f)
                | if b.stages & 0x40 != 0 { 8 } else { 0 }
                | if b.stages & 0x80 != 0 { 16 } else { 0 };
            if b.prog.is_null() {
                for s in 0..6 {
                    if b.stages & (1 << s) != 0 {
                        qs.prog[s] = None;
                    }
                }
                return true;
            }
            let pr = unsafe { &*b.prog };
            if pr.magic != MAGIC_PROG {
                crate::log::red_once("BindProgram of a finalized program");
                return true;
            }
            let keys = unsafe { crate::nvn::prog::prog_keys(pr) };
            for s in 0..6 {
                if b.stages & (1 << s) != 0 {
                    qs.prog[s] = None;
                }
            }
            if b.stages & 0x1f != 0 {
                qs.missing.clear();
            }
            for k in keys {
                match g.shaders.get(dev, &k) {
                    Some(m) => {
                        let s = m.stage as usize;
                        if b.stages & (1 << s) != 0 {
                            qs.prog[s] = Some(m);
                        }
                    }
                    None if b.stages & 0x1f != 0 => qs.missing.push((k, b.stages as u32)),
                    None => {}
                }
            }
        }
        op::BIND_STATE => {
            let b: p_bind_state = rd_payload(rec);
            let u32_ = u32::from_le_bytes(b.bytes[..4].try_into().unwrap());
            let u64_ = u64::from_le_bytes(b.bytes[..8].try_into().unwrap());
            match b.kind {
                0 => {
                    let bs = blend_st(u64_);
                    qs.blend[bs.get(blend_field::TARGET) as usize & 7] = bs;
                }
                1 => qs.color = color_st(u32_),
                2 => qs.chmask = u32_,
                3 => qs.ms = unsafe { core::ptr::read_unaligned(b.bytes.as_ptr() as *const ms_st) },
                4 => qs.poly = poly_st(u32_),
                5 => qs.ds = ds_st(u64_),
                _ => {}
            }
        }
        op::BIND_VATTR => {
            let n: i32 = unsafe { rd_at(rec, 4) };
            let n = n.clamp(0, 32) as usize;
            for i in 0..n {
                qs.vattr[i] = unsafe { rd_at(rec, 8 + 4 * i) };
            }
            qs.nvattr = n;
            qs.vgen += 1;
        }
        op::BIND_VSTREAM => {
            let n: i32 = unsafe { rd_at(rec, 4) };
            for i in 0..n.clamp(0, 16) as usize {
                qs.vstream[i] = unsafe { rd_at(rec, 8 + 8 * i) };
            }
            qs.vgen += 1;
        }
        op::BIND_VBUF => {
            let first: i32 = unsafe { rd_at(rec, 0) };
            let n: i32 = unsafe { rd_at(rec, 4) };
            for i in 0..n.clamp(0, 16) as usize {
                let r: NVNbufferRange = unsafe { rd_at(rec, 8 + 16 * i) };
                let k = first as usize + i;
                if k < 16 {
                    qs.vbuf[k] = (r.address, r.size);
                }
            }
            qs.vgen += 1;
        }
        op::BIND_VBUF1 => {
            let b: p_bind_vbuf1 = rd_payload(rec);
            if (b.index as usize) < 16 {
                qs.vbuf[b.index as usize] = (b.addr, b.size as u64);
            }
            qs.vgen += 1;
        }
        op::BIND_UBO | op::BIND_UBO_SMALL => {
            let b: p_bind_buf = if opc == op::BIND_UBO {
                rd_payload(rec)
            } else {
                let s: p_bind_ubo_small = rd_payload(rec);
                p_bind_buf {
                    stage: s.stage as i32,
                    index: s.index as i32,
                    addr: s.addr,
                    size: s.size as u64,
                }
            };
            if (b.stage as usize) < 7 && (b.index as usize) < 16 {
                qs.ubo[b.stage as usize][b.index as usize] = (b.addr, b.size);
                // only compute's c0 carries a uniform table
                if b.stage == 5 {
                    qs.bump0(5);
                }
            }
        }
        op::BIND_SSBO => {
            let b: p_bind_buf = rd_payload(rec);
            if (b.stage as usize) < 7 && (b.index as usize) < 16 {
                qs.ssbo[b.stage as usize][b.index as usize] = (b.addr, b.size);
                qs.bump0(b.stage as usize);
            }
        }
        op::BIND_TEX | op::BIND_SAMP | op::BIND_IMG => {
            let (stage, first, n): (i32, i32, i32) =
                unsafe { (rd_at(rec, 0), rd_at(rec, 4), rd_at(rec, 8)) };
            let (defer, src): (i32, u64) = unsafe { (rd_at(rec, 12), rd_at(rec, 16)) };
            if (stage as usize) < 7 {
                qs.bump2(stage as usize);
                for i in 0..n.clamp(0, 32) as usize {
                    // a deferred bind reads the game's handle array now, as the queue runs it
                    let h: u64 = if defer != 0 && src != 0 {
                        unsafe { core::ptr::read_unaligned((src + 8 * i as u64) as *const u64) }
                    } else {
                        unsafe { rd_at(rec, 24 + 8 * i) }
                    };
                    let k = first as usize + i;
                    match opc {
                        op::BIND_TEX if k < 256 => qs.tex[stage as usize][k] = h as u32,
                        op::BIND_SAMP if k < 128 => qs.samp[stage as usize][k] = h as u32,
                        op::BIND_IMG if k < 32 => qs.img[stage as usize][k] = h as u32,
                        _ => {}
                    }
                }
            }
        }
        op::BIND_TEX1 => {
            let b: p_bind_tex1 = rd_payload(rec);
            if (b.stage as usize) < 7 && (b.slot as usize) < 256 {
                qs.tex[b.stage as usize][b.slot as usize] = b.h as u32;
                qs.bump2(b.stage as usize);
            }
        }
        op::SET_TEX_POOL => qs.tex_pool = rd_payload::<usize>(rec),
        op::SET_SAMP_POOL => qs.samp_pool = rd_payload::<usize>(rec),
        op::STENCIL => {
            let s: p_stencil = rd_payload(rec);
            let v = match s.which {
                0 => s.value_mask,
                1 => s.mask,
                _ => s.r#ref,
            } as u32;
            for f in 0..2 {
                if s.face as u32 & (1 << f) != 0 {
                    qs.stencil[f][s.which.clamp(0, 2) as usize] = v;
                }
            }
        }
        op::POLY_OFFSET => {
            let o: p_poly_offset = rd_payload(rec);
            qs.poly_off = [o.factor, o.units, o.clamp];
        }
        op::BLEND_COLOR => qs.blend_color = rd_payload::<p_blend_color>(rec).rgba,
        op::PRIM_RESTART => {
            let r: p_prim_restart = rd_payload(rec);
            qs.prim_restart = (r.on != 0, r.index);
        }
        op::LINE_WIDTH => qs.line_width = rd_payload::<p_line_width>(rec).w,
        op::DEPTH_CLAMP => qs.depth_clamp = rd_payload::<p_depth_clamp>(rec).on != 0,
        op::RAST_DISCARD => qs.rast_discard = rd_payload::<p_rast_discard>(rec).on != 0,
        op::CONS_RASTER => qs.cons_raster = rd_payload::<p_rast_discard>(rec).on != 0,
        op::PATCH_SIZE => qs.patch = rd_payload::<p_patch_size>(rec).n.max(1) as u32,
        _ => return state_op2(g, qs, opc, rec),
    }
    true
}

/// Records that record commands: draws, dispatches, copies, events, counters.
fn emit_op2(g: &Gpu, sub: &mut Sub, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    let dev = g.dev();
    // inline uniform updates are kept while their pass is open (`ub_inpass`): only another update, or a plain draw
    // that reads none of their ranges through the pool's buffers, goes on in that pass; anything else ends it
    // first (an indirect or multi draw, a draw over a kept range, every other record), which makes the copies
    if !qs.inpass.is_empty() {
        let sc = ScratchCtx {
            max_ubo: (g.d.props.limits.max_uniform_buffer_range as u64).min(65536),
            raw: sub.gmem.is_some(),
            other: &sub.gpu_wr,
        };
        let why = match opc {
            op::UPDATE_UB => None,
            op::DRAW => {
                let d: p_draw = rd_payload(rec);
                if d.ind != 0 || d.mdi_cnt != 0 {
                    Some("an indirect draw".to_string())
                } else {
                    inpass_conflict(qs, (0, 0), &sc)
                }
            }
            op::DRAW_IDX => {
                let d: p_draw_idx = rd_payload(rec);
                // at most four bytes an index, whatever its type
                let bytes = (d.count.max(0) as u64 * 4).max(1);
                if d.ind != 0 || d.mdi_cnt != 0 {
                    Some("an indirect draw".to_string())
                } else {
                    inpass_conflict(qs, (d.ibuf, bytes), &sc)
                }
            }
            // a record that ends the pass anyway, or one this rule does not cover
            _ => Some(String::new()),
        };
        if let Some(why) = why {
            if !why.is_empty() {
                // a pass this rule could not keep open: counted as the update that ended it, and the first few said
                super::perf::inc(super::perf::C::UbPassEnds);
                static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 6 {
                    crate::vklog!("inline uniform update: its pass is ended before a draw after all: {why} (NXGFX_UB_INPASS)");
                }
            }
            end_pass(g, sub, qs);
        }
    }
    match opc {
        op::DRAW => draw(g, sub, qs, rd_payload(rec)),
        op::DRAW_IDX => draw_idx(g, sub, qs, rd_payload(rec)),
        op::DISPATCH => dispatch(g, sub, qs, rd_payload(rec)),
        op::BARRIER => {
            end_pass(g, sub, qs);
            barrier(g, sub);
        }
        op::COPY_B2B => {
            end_pass(g, sub, qs);
            let [src, dst, n]: [u64; 3] = unsafe { rd_at(rec, 0) };
            if let (Some((sb, so, _)), Some((db, doff, _))) = (
                super::mem::resolve(g, sub, src, n),
                super::mem::resolve(g, sub, dst, n),
            ) {
                unsafe {
                    dev.cmd_copy_buffer(
                        sub.main,
                        sb,
                        db,
                        &[vk::BufferCopy {
                            src_offset: so,
                            dst_offset: doff,
                            size: n,
                        }],
                    )
                };
                super::mem::note_gpu_write(g, sub, dst, n);
                barrier(g, sub);
            }
        }
        op::UPDATE_UB => {
            super::perf::inc(super::perf::C::UbUpdates);
            let [dst, n]: [u64; 2] = unsafe { rd_at(rec, 0) };
            let data = &rec[24..24 + n as usize];
            // inside a pass the update is kept and the pass stays open (`ub_inpass`): the draws after it bind the
            // staged bytes, the copy into the pool's buffer is made when the pass ends. Not where the update's
            // range is one a draw may read through the pool's buffer (`inpass_draw_ok` at each draw)
            if qs.in_pass && ub_inpass() && n != 0 {
                if let Some((db, doff, _)) = super::mem::resolve(g, sub, dst, n) {
                    qs.ugen = new_bgen();
                    if ub_update_kept(dst, n, rec.len()) {
                        qs.ub_upd.push(dst, data);
                    }
                    let len = (n + 255) & !255;
                    let stage = if len == n {
                        sub.stage_bytes(g, data)
                    } else {
                        let mut padded = vec![0u8; len as usize];
                        padded[..n as usize].copy_from_slice(data);
                        sub.stage_bytes(g, &padded)
                    };
                    qs.inpass.push(InPassUpdate { dst, n, stage, len, pool: (db, doff) });
                    sub.inl_upd.push((dst, n, stage.0, stage.1));
                    qs.inl = new_bgen();
                    return true;
                }
            }
            if qs.in_pass {
                super::perf::inc(super::perf::C::UbPassEnds);
            }
            end_pass(g, sub, qs);
            // a cached set holding a storage address read from uniform memory is stale after this (`SetKey::ugen`)
            qs.ugen = new_bgen();
            // queued for handle reads by the same rule as the segments' pre-pass (audit L1), before the pool is made
            if ub_update_kept(dst, n, rec.len()) {
                qs.ub_upd.push(dst, data);
            }
            if let Some((db, doff, _)) = super::mem::resolve(g, sub, dst, n) {
                let (sb, so) = sub.stage_bytes(g, data);
                unsafe {
                    dev.cmd_copy_buffer(
                        sub.main,
                        sb,
                        db,
                        &[vk::BufferCopy {
                            src_offset: so,
                            dst_offset: doff,
                            size: n,
                        }],
                    )
                };
                if ub_inpass() {
                    // a block's copy made later in this recording runs before this copy: it lays the bytes over
                    sub.inl_upd.push((dst, n, sb, so));
                    note_inline_write(g, sub, dst, n);
                } else {
                    super::mem::note_gpu_write(g, sub, dst, n);
                }
                barrier(g, sub);
            }
        }
        op::CLEAR_BUF => {
            end_pass(g, sub, qs);
            let c: p_clear_buf = rd_payload(rec);
            if let Some((b, o, _)) = super::mem::resolve(g, sub, c.addr, c.size) {
                unsafe { dev.cmd_fill_buffer(sub.main, b, o, c.size & !3, c.value) };
                super::mem::note_gpu_write(g, sub, c.addr, c.size);
                barrier(g, sub);
            }
        }
        op::COPY_B2T | op::COPY_T2B => {
            super::perf::inc(super::perf::C::TexCopies);
            end_pass(g, sub, qs);
            let c: p_copy_b2t = rd_payload(rec);
            if c.tex.is_null() {
                return true;
            }
            let t = unsafe { record_texture::<p_copy_b2t>(rec, 0, c.tex) };
            let strides = (rec.len() - 8 >= COPY_STRIDES_OFF + 16)
                .then(|| unsafe { rd_at::<p_copy_strides>(rec, COPY_STRIDES_OFF) });
            let (row, img_rows, bytes) = buffer_layout(&t, &c.r, strides);
            let view = (c.has_view != 0).then_some(c.view);
            let img = if opc == op::COPY_B2T {
                target_image_as(g, sub, &t, true).map(|x| (x.0, x.1))
            } else {
                source_image(g, sub, &t).map(|x| (x.0, x.1))
            };
            let Some((image, tf)) = img else { return true };
            if tf.expand3 != 0 || tf.astc.is_some() {
                crate::log::red_once(
                    "buffer <-> texture copy of an RGB or ASTC texture is not converted yet",
                );
                return true;
            }
            // a BC texture on a device without BC (its image is RGBA8, `tex::bcdec`): the buffer's blocks are
            // decoded on the CPU from the game's memory and the texels copied in; the other way is not converted
            if let Some(bc) = tf.bcdec {
                if opc != op::COPY_B2T {
                    crate::log::red_once(
                        "texture -> buffer copy of a BC texture decoded on the CPU is not converted",
                    );
                    return true;
                }
                let (bpb, bw, _) = crate::tex::layout::fmt_bpb(t.d.format);
                let (sl, off, ext) = region_copy(&t, view.as_ref(), &c.r, &tf);
                let row_bytes = if row > 0 {
                    (row / bw.max(1)) as usize * bpb as usize
                } else {
                    ext.width.div_ceil(bw.max(1)) as usize * bpb as usize
                };
                let slices = c.r.depth.max(1) as usize;
                let slice_bytes = (bytes as usize) / slices;
                // SAFETY: the copy's source range in the game's memory, as the buffer copy below would read it
                let src = unsafe { core::slice::from_raw_parts(c.src as usize as *const u8, bytes as usize) };
                let texels: Vec<u8> = src
                    .chunks(slice_bytes.max(1))
                    .take(slices)
                    .flat_map(|s| crate::tex::bcdec::decode_packed(bc, s, row_bytes, ext.width, ext.height))
                    .collect();
                let (b, o) = sub.stage_bytes(g, &texels);
                let r = vk::BufferImageCopy {
                    buffer_offset: o,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: sl,
                    image_offset: off,
                    image_extent: ext,
                };
                unsafe {
                    dev.cmd_copy_buffer_to_image(sub.main, b, image, vk::ImageLayout::GENERAL, &[r])
                };
                barrier(g, sub);
                return true;
            }
            if opc == op::COPY_B2T {
                super::mem::sync_range(g, sub, c.src, bytes);
            }
            let Some((b, o, _)) = super::mem::resolve(g, sub, c.src, bytes) else {
                return true;
            };
            let (sl, off, ext) = region_copy(&t, view.as_ref(), &c.r, &tf);
            let r = vk::BufferImageCopy {
                buffer_offset: o,
                buffer_row_length: row,
                buffer_image_height: img_rows,
                image_subresource: sl,
                image_offset: off,
                image_extent: ext,
            };
            if img_scale(g, t.serial) != 1.0 {
                let imgs = g.images.lock().unwrap();
                if let Some(im) = imgs.by_serial.get(&t.serial) {
                    super::image::copy_buf_img(g, sub.main, im, b, r, opc == op::COPY_B2T);
                }
            } else {
                unsafe {
                    if opc == op::COPY_B2T {
                        dev.cmd_copy_buffer_to_image(
                            sub.main,
                            b,
                            image,
                            vk::ImageLayout::GENERAL,
                            &[r],
                        );
                    } else {
                        dev.cmd_copy_image_to_buffer(
                            sub.main,
                            image,
                            vk::ImageLayout::GENERAL,
                            b,
                            &[r],
                        );
                    }
                }
            }
            if opc == op::COPY_T2B {
                super::mem::note_gpu_write(g, sub, c.src, bytes);
            }
            barrier(g, sub);
        }
        op::COPY_T2T => {
            super::perf::inc(super::perf::C::TexCopies);
            end_pass(g, sub, qs);
            let c: p_copy_t2t = rd_payload(rec);
            if c.src.is_null() || c.dst.is_null() {
                return true;
            }
            let (s, d) = unsafe {
                (
                    record_texture::<p_copy_t2t>(rec, 0, c.src),
                    record_texture::<p_copy_t2t>(rec, 1, c.dst),
                )
            };
            let Some((si, stf, _)) = source_image(g, sub, &s) else {
                return true;
            };
            let Some((di, dtf, dsize, _)) = target_image_as(g, sub, &d, true) else {
                return true;
            };
            let (ssl, soff, sext) = region_copy(&s, (c.has_sv != 0).then_some(&c.sv), &c.sr, &stf);
            let (dsl, doff, dext) = region_copy(&d, (c.has_dv != 0).then_some(&c.dv), &c.dr, &dtf);
            // NXGFX_COPY_TRACE=1 (diagnostics, MKW-ATLAS): every copy into a sparse texture, its source, formats and
            // the physical pages behind the destination layer's last tile and its page past the tiles
            if copy_trace() && crate::nvn::vpool::is_sparse(d.mem as u64) {
                let n = COPY_TRACED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n < 4000 {
                    let pages = super::sparse::layer_pages(di, dsl.base_array_layer);
                    crate::vklog!(
                        "copy trace {n}: ser{} {:?} {}x{} (levels {}) level {} layer {}+{} at {},{} {}x{} -> ser{} {:?} level {} layer {}+{} at {},{} {}x{}; dst layer's last tile / tail page physical {:x?}",
                        s.serial, stf.vk, s.d.width, s.d.height, s.d.levels, ssl.mip_level, ssl.base_array_layer,
                        ssl.layer_count, soff.x, soff.y, sext.width, sext.height, d.serial, dtf.vk, dsl.mip_level,
                        dsl.base_array_layer, dsl.layer_count, doff.x, doff.y, dext.width, dext.height, pages
                    );
                }
            }
            // an ASTC texture kept as RGBA8 into one re-encoded as BC7: a blit cannot write a block-compressed image
            // (such a copy wrote nothing), so the source's ASTC blocks are encoded to BC7 and copied (MKW's terrain
            // material arrays: MKW-2)
            if super::image::astc_into_bc7(&stf, dtf.vk) && sext == dext {
                if super::image::copy_astc_into_bc7(
                    g, sub, s.serial, ssl, soff, sext, di, dsize, dsl, doff,
                ) {
                    let n = ASTC_BC7_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if n <= 8 || n.is_power_of_two() {
                        crate::vklog!(
                            "texture copy {n} from an ASTC texture kept as RGBA8 into a BC7 image: encoded to BC7 (ser{} {}x{} level {} layer {} -> ser{} level {} layer {} at {},{})",
                            s.serial, sext.width, sext.height, ssl.mip_level, ssl.base_array_layer, d.serial,
                            dsl.mip_level, dsl.base_array_layer, doff.x, doff.y
                        );
                    }
                    barrier(g, sub);
                    pass_ring::copied(g, sub, &s, &d, dsl.mip_level, dsl.base_array_layer);
                    return true;
                }
                crate::log::red_once(&format!(
                    "a texture copy from an ASTC texture kept as RGBA8 into a BC7 image could not be encoded ({}x{} at {},{} -> {},{}): blitted, which writes nothing",
                    sext.width, sext.height, soff.x, soff.y, doff.x, doff.y
                ));
            }
            let (ss, ds) = (img_scale(g, s.serial), img_scale(g, d.serial));
            if ss != 1.0 || ds != 1.0 {
                // resolution scale: a blit of the regions at each image's scale (the game's region sizes kept)
                let flt = if c.flags & 1 != 0 || ss != ds {
                    super::scale::filter(g, dtf.vk, dtf.kind)
                } else {
                    vk::Filter::NEAREST
                };
                let at = |o: vk::Offset3D, s: f32| vk::Offset3D {
                    x: super::scale::coord(o.x, s),
                    y: super::scale::coord(o.y, s),
                    z: o.z,
                };
                let end = |o: vk::Offset3D, e: vk::Extent3D, s: f32| vk::Offset3D {
                    x: super::scale::coord(o.x + e.width as i32, s),
                    y: super::scale::coord(o.y + e.height as i32, s),
                    z: o.z + e.depth as i32,
                };
                let r = vk::ImageBlit {
                    src_subresource: ssl,
                    src_offsets: [at(soff, ss), end(soff, sext, ss)],
                    dst_subresource: dsl,
                    dst_offsets: [at(doff, ds), end(doff, dext, ds)],
                };
                unsafe {
                    dev.cmd_blit_image(
                        sub.main,
                        si,
                        vk::ImageLayout::GENERAL,
                        di,
                        vk::ImageLayout::GENERAL,
                        &[r],
                        flt,
                    )
                };
                barrier(g, sub);
                return true;
            }
            unsafe {
                if sext == dext && stf.vk == dtf.vk {
                    let r = vk::ImageCopy {
                        src_subresource: ssl,
                        src_offset: soff,
                        dst_subresource: dsl,
                        dst_offset: doff,
                        extent: sext,
                    };
                    dev.cmd_copy_image(
                        sub.main,
                        si,
                        vk::ImageLayout::GENERAL,
                        di,
                        vk::ImageLayout::GENERAL,
                        &[r],
                    );
                } else {
                    let end = |o: vk::Offset3D, e: vk::Extent3D| vk::Offset3D {
                        x: o.x + e.width as i32,
                        y: o.y + e.height as i32,
                        z: o.z + e.depth as i32,
                    };
                    let r = vk::ImageBlit {
                        src_subresource: ssl,
                        src_offsets: [soff, end(soff, sext)],
                        dst_subresource: dsl,
                        dst_offsets: [doff, end(doff, dext)],
                    };
                    let filter = if c.flags & 1 != 0 {
                        vk::Filter::LINEAR
                    } else {
                        vk::Filter::NEAREST
                    };
                    dev.cmd_blit_image(
                        sub.main,
                        si,
                        vk::ImageLayout::GENERAL,
                        di,
                        vk::ImageLayout::GENERAL,
                        &[r],
                        filter,
                    );
                }
            }
            barrier(g, sub);
            pass_ring::copied(g, sub, &s, &d, dsl.mip_level, dsl.base_array_layer);
        }
        op::CLEAR_TEX => {
            end_pass(g, sub, qs);
            let c: p_clear_tex = rd_payload(rec);
            if c.tex.is_null() {
                return true;
            }
            let t = unsafe { record_texture::<p_clear_tex>(rec, 0, c.tex) };
            let Some((image, tf, ext, _)) = target_image(g, sub, &t) else {
                return true;
            };
            let view = (c.has_view != 0).then_some(c.view);
            let (sl, off, e) = region_copy(&t, view.as_ref(), &c.r, &tf);
            if off.x != 0
                || off.y != 0
                || e.width < (ext.width >> sl.mip_level).max(1)
                || e.height < (ext.height >> sl.mip_level).max(1)
            {
                crate::log::red_once("ClearTexture of part of a level clears the whole level");
            }
            let range = vk::ImageSubresourceRange {
                aspect_mask: sl.aspect_mask,
                base_mip_level: sl.mip_level,
                level_count: 1,
                base_array_layer: sl.base_array_layer,
                layer_count: sl.layer_count,
            };
            unsafe {
                if matches!(tf.kind, Kind::Depth | Kind::DepthStencil | Kind::Stencil) {
                    let v = vk::ClearDepthStencilValue {
                        depth: f32::from_bits(c.c[0]),
                        stencil: c.c[1],
                    };
                    dev.cmd_clear_depth_stencil_image(
                        sub.main,
                        image,
                        vk::ImageLayout::GENERAL,
                        &v,
                        &[range],
                    );
                } else {
                    let v = if c.is_uint != 0 {
                        vk::ClearColorValue { uint32: c.c }
                    } else {
                        vk::ClearColorValue {
                            float32: c.c.map(f32::from_bits),
                        }
                    };
                    dev.cmd_clear_color_image(
                        sub.main,
                        image,
                        vk::ImageLayout::GENERAL,
                        &v,
                        &[range],
                    );
                }
            }
            barrier(g, sub);
        }
        op::SIGNAL_EVENT => {
            let (addr, mode, value): (u64, u32, u32) =
                unsafe { (rd_at(rec, 0), rd_at(rec, 8), rd_at(rec, 12)) };
            sub.post.push(Post::Event { addr, mode, value });
            if !qs.seg {
                global_op(g, opc, rec);
            }
        }
        op::WAIT_EVENT => {
            let (addr, mode, value): (u64, u32, u32) =
                unsafe { (rd_at(rec, 0), rd_at(rec, 8), rd_at(rec, 12)) };
            // a segment's waits passed in its stream's pre-pass (the stream ends at the first that does not)
            if !qs.seg && !event_wait_passes(g, addr, mode, value) {
                end_pass(g, sub, qs);
                return false;
            }
        }
        op::FENCE_SYNC => {
            if !qs.seg {
                global_op(g, opc, rec);
            }
        }
        op::REPORT_COUNTER => {
            let (kind, addr): (u64, u64) = unsafe { (rd_at(rec, 0), rd_at(rec, 8)) };
            let kind = kind as u32;
            if !qs.seg {
                global_op(g, opc, rec);
            }
            if kind == counter::SAMPLES_PASSED {
                end_query(g, sub, qs);
                sub.post.push(Post::OcclReport { addr });
            } else {
                if kind != counter::TIMESTAMP && kind != counter::TIMESTAMP_TOP {
                    crate::log::red_once(&format!("counter report of type {kind}: reported as 0 (timestamps and samples passed are counted)"));
                }
                let stage = if kind == counter::TIMESTAMP_TOP {
                    vk::PipelineStageFlags2::TOP_OF_PIPE
                } else {
                    vk::PipelineStageFlags2::ALL_COMMANDS
                };
                let q = sub.take_query().unwrap_or(u32::MAX);
                if q != u32::MAX {
                    unsafe { dev.cmd_write_timestamp2(sub.main, stage, sub.query, q) };
                }
                sub.post.push(Post::Counter {
                    addr,
                    kind,
                    query: q,
                });
            }
        }
        _ => return emit_op3(g, sub, qs, opc, rec),
    }
    true
}

/// State records (`is_state_op`), continued.
fn state_op2(g: &Gpu, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    match opc {
        op::PUSH_CONST => {
            let p: crate::nvn::cmd2::p_push_const = rd_payload(rec);
            let (o, n) = (p.offset as usize, p.size as usize);
            if o + n <= 0x800 {
                qs.pgen = new_bgen();
                // a segment: the bytes its stream's pre-pass read
                let read = (qs.seg && p.deferred != 0)
                    .then(|| qs.seg_mem.pop_front())
                    .flatten();
                let grp = &mut qs.push[(p.compute != 0) as usize][o..o + n];
                if let Some(b) = read.filter(|b| b.len() == n) {
                    grp.copy_from_slice(&b);
                } else if p.deferred != 0 {
                    unsafe {
                        core::ptr::copy_nonoverlapping(p.src as *const u8, grp.as_mut_ptr(), n)
                    };
                } else {
                    let at = core::mem::size_of::<crate::nvn::cmd2::p_push_const>();
                    grp.copy_from_slice(&rec[8 + at..8 + at + n]);
                }
            }
        }
        op::BUFS_DEFERRED => {
            let b: crate::nvn::cmd2::p_bufs_deferred = rd_payload(rec);
            if (b.stage as usize) < 7 {
                if b.ssbo != 0 || b.stage == 5 {
                    qs.bump0(b.stage as usize);
                }
                // a segment: the entries its stream's pre-pass read
                let read = qs.seg.then(|| qs.seg_mem.pop_front()).flatten();
                for i in 0..b.n.clamp(0, 16) {
                    let k = (b.first + i) as usize;
                    if k >= 16 {
                        break;
                    }
                    let r: [u64; 2] = match read.as_ref().and_then(|v| v.get(16 * i as usize..16 * i as usize + 16)) {
                        Some(e) => unsafe { core::ptr::read_unaligned(e.as_ptr() as *const [u64; 2]) },
                        None => unsafe {
                            core::ptr::read_unaligned((b.src + 16 * i as u64) as *const [u64; 2])
                        },
                    };
                    if b.ssbo != 0 {
                        qs.ssbo[b.stage as usize][k] = (r[0], r[1]);
                    } else {
                        qs.ubo[b.stage as usize][k] = (r[0], r[1]);
                    }
                }
            }
        }
        // a segment's conditions were evaluated in order by its stream's pre-pass (the counters they read are noted
        // there, the stream's later reports among them)
        op::RENDER_COND if qs.seg => qs.render_on = qs.seg_rc.pop_front().unwrap_or(true),
        op::RENDER_COND => {
            let r: crate::nvn::cmd2::p_render_cond = rd_payload(rec);
            qs.render_on = match r.mode {
                2 => true,
                3 => false,
                m if r.addr != 0 => {
                    // the counters at addr and addr + 16 as the GPU will find them (counters.rs rc_value); not known: drawn
                    match (
                        super::counters::rc_value(r.addr),
                        super::counters::rc_value(r.addr + 16),
                    ) {
                        (Some(x), Some(y)) => {
                            if m == 0 {
                                x == y
                            } else {
                                x != y
                            }
                        }
                        _ => true,
                    }
                }
                _ => true,
            };
            // (the counters only for a conditional mode: address 0 is no report memory)
            if passdump::active() && r.addr != 0 && r.mode < 2 {
                crate::vklog!(
                    "pass dump {}: render condition mode {} at {:#x}: counters {:?} / {:?}, rendering {}",
                    passdump::pass_no(),
                    r.mode,
                    r.addr,
                    super::counters::rc_value(r.addr),
                    super::counters::rc_value(r.addr + 16),
                    qs.render_on
                );
            }
        }
        op::ALPHA_REF => qs.alpha_ref = rd_payload::<crate::nvn::cmd2::p_f32x4>(rec).v[0],
        op::DEPTH_BOUNDS => {
            let p: crate::nvn::cmd2::p_f32x4 = rd_payload(rec);
            qs.depth_bounds = (p.i[0] != 0, p.v[0], p.v[1]);
        }
        op::SAMPLE_MASK => {
            qs.sample_mask = rd_payload::<crate::nvn::cmd2::p_f32x4>(rec).i[0] as u32
        }
        op::POINT_SIZE => qs.point_size = rd_payload::<crate::nvn::cmd2::p_f32x4>(rec).v[0],
        op::TESS_LEVELS => {
            let p: crate::nvn::cmd2::p_f32x4 = rd_payload(rec);
            if p.i[0] == 0 {
                qs.tess_levels[4..6].copy_from_slice(&p.v[..2]);
            } else {
                qs.tess_levels[..4].copy_from_slice(&p.v);
            }
        }
        op::PROVOKING => qs.provoking_last = rd_payload::<crate::nvn::cmd2::p_f32x4>(rec).i[0] != 0,
        op::VP_SWIZZLE => {
            let p: crate::nvn::cmd2::p_f32x4 = rd_payload(rec);
            if (0..16).contains(&p.i[0]) {
                qs.vp_swizzle[p.i[0] as usize] = p.i[1] as u32;
                if p.i[1] as u32 != 0x0302_0100 {
                    crate::log::red_once("viewport swizzles other than the identity are not applied (VK_NV_viewport_swizzle)");
                }
            }
        }
        op::TF_BIND => {
            let b: crate::nvn::cmd2::p_tf_bind = rd_payload(rec);
            if (0..4).contains(&b.index) {
                qs.tf[b.index as usize] = (b.addr, b.size);
            }
        }
        op::TF_STATE => {
            let s: crate::nvn::cmd2::p_tf_state = rd_payload(rec);
            match s.what & 0xff {
                0 => {
                    qs.tf_on = true;
                    qs.tf_cont = false;
                }
                3 => qs.tf_on = true,
                1 | 2 => qs.tf_on = false,
                _ => crate::log::red_once("DrawTransformFeedback is not replayed yet (a draw of the count a capture wrote)"),
            }
            if qs.tf_on && !g.d.caps.xfb {
                crate::log::red_once("transform feedback: the device has no VK_EXT_transform_feedback, captures are not written");
            }
        }
        _ => {}
    }
    true
}

/// Records that record commands, continued.
fn emit_op3(g: &Gpu, sub: &mut Sub, qs: &mut QState, opc: u32, rec: &[u8]) -> bool {
    let dev = g.dev();
    match opc {
        op::MULTI_DRAW => {
            let m: crate::nvn::cmd2::p_multi_draw = rd_payload(rec);
            multi_draw(g, sub, qs, m);
        }
        op::DRAW_TEX => {
            let d: crate::nvn::cmd2::p_draw_tex = rd_payload(rec);
            draw_texture(g, sub, qs, d);
        }
        op::MESH => {
            let m: crate::nvn::cmd2::p_mesh = rd_payload(rec);
            mesh_draw(g, sub, qs, m);
        }
        op::REPORT_VALUE => {
            let r: crate::nvn::cmd2::p_report_value = rd_payload(rec);
            let (a, v) = (r.addr, r.value);
            sub.post
                .push(Post::Callback(Box::new(move |_g: &Gpu| unsafe {
                    core::ptr::write_unaligned(a as *mut u32, v)
                })));
        }
        op::DOWNSAMPLE => {
            end_pass(g, sub, qs);
            let t: crate::nvn::cmd2::p_tex2 = rd_payload(rec);
            let Some((si, stf, sext)) = source_image(g, sub, &t.src) else {
                return true;
            };
            let Some((di, _dtf, dext, _)) = target_image(g, sub, &t.dst) else {
                return true;
            };
            let asp = super::image::upload_aspect(&stf);
            let sl = |l: u32| vk::ImageSubresourceLayers {
                aspect_mask: asp,
                mip_level: l,
                base_array_layer: 0,
                layer_count: 1,
            };
            let sl0 = if t.has_sv != 0 && t.sv.bits & VW_LEVELS != 0 {
                t.sv.base_level as u32
            } else {
                0
            };
            let dl0 = if t.has_dv != 0 && t.dv.bits & VW_LEVELS != 0 {
                t.dv.base_level as u32
            } else {
                0
            };
            let e = |x: vk::Extent3D, l: u32| vk::Offset3D {
                x: (x.width >> l).max(1) as i32,
                y: (x.height >> l).max(1) as i32,
                z: 1,
            };
            let r = vk::ImageBlit {
                src_subresource: sl(sl0),
                src_offsets: [vk::Offset3D::default(), e(sext, sl0)],
                dst_subresource: sl(dl0),
                dst_offsets: [vk::Offset3D::default(), e(dext, dl0)],
            };
            unsafe {
                dev.cmd_blit_image(
                    sub.main,
                    si,
                    vk::ImageLayout::GENERAL,
                    di,
                    vk::ImageLayout::GENERAL,
                    &[r],
                    if stf.kind == Kind::Float {
                        vk::Filter::LINEAR
                    } else {
                        vk::Filter::NEAREST
                    },
                )
            };
            barrier(g, sub);
        }
        op::DLSS => {
            end_pass(g, sub, qs);
            let d: crate::nvn::dlss::p_dlss = rd_payload(rec);
            if d.has & 3 != 3 {
                crate::log::red_once(
                    "EvaluateDlss without its input colour or output texture: skipped",
                );
                return true;
            }
            let Some((si, stf, sext)) = source_image(g, sub, &d.color) else {
                return true;
            };
            let Some((di, _dtf, dext, _)) = target_image(g, sub, &d.out) else {
                return true;
            };
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::vklog!("DLSS evaluation: {}x{} -> {}x{} (no DLSS network on this GPU path: the temporal stand-in `taau` with motion vectors {}, else a filtered upscale)", d.iw, d.ih, d.ow, d.oh, if d.has & 4 != 0 { "given" } else { "not given" });
            }
            let (iw, ih) = (
                if d.iw > 0 { d.iw } else { sext.width as i32 },
                if d.ih > 0 { d.ih } else { sext.height as i32 },
            );
            let (ow, oh) = (
                if d.ow > 0 { d.ow } else { dext.width as i32 },
                if d.oh > 0 { d.oh } else { dext.height as i32 },
            );
            // the temporal stand-in (`taau`): the game's motion vectors and history reset, images at their own size
            if d.has & 4 != 0
                && super::taau::on()
                && img_scale(g, d.color.serial) == 1.0
                && img_scale(g, d.out.serial) == 1.0
            {
                if let Some((mi, mtf, mext)) = source_image(g, sub, &d.motion) {
                    static SAID_MV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !SAID_MV.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        crate::vklog!(
                            "DLSS motion vectors: ser{} {}x{} {:?} at base {:?}, scale {:?}, jitter {:?}, network flags {:#x} (at the {} resolution); colour ser{} {:?} base {:?}",
                            d.motion.serial, mext.width, mext.height, mtf.vk, d.mbase, d.mv, d.jitter,
                            d.flags, if d.flags & super::taau::MV_LOW_RES != 0 { "input's" } else { "output's" },
                            d.color.serial, stf.vk, d.cbase
                        );
                    }
                    let e = super::taau::Eval {
                        cbase: d.cbase,
                        isize: [iw.min(sext.width as i32), ih.min(sext.height as i32)],
                        mbase: d.mbase,
                        mv: d.mv,
                        jitter: d.jitter,
                        osize: [
                            ow.min(dext.width as i32 - d.obase[0]),
                            oh.min(dext.height as i32 - d.obase[1]),
                        ],
                        reset: d.reset != 0,
                        mv_low_res: d.flags & super::taau::MV_LOW_RES != 0,
                    };
                    if let Some(h) = super::taau::record(g, sub, (si, stf.vk), (mi, mtf.vk), &e) {
                        let sl = vk::ImageSubresourceLayers {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            mip_level: 0,
                            base_array_layer: 0,
                            layer_count: 1,
                        };
                        let r = vk::ImageBlit {
                            src_subresource: sl,
                            src_offsets: [
                                vk::Offset3D::default(),
                                vk::Offset3D {
                                    x: e.osize[0],
                                    y: e.osize[1],
                                    z: 1,
                                },
                            ],
                            dst_subresource: sl,
                            dst_offsets: [
                                vk::Offset3D {
                                    x: d.obase[0],
                                    y: d.obase[1],
                                    z: 0,
                                },
                                vk::Offset3D {
                                    x: d.obase[0] + e.osize[0],
                                    y: d.obase[1] + e.osize[1],
                                    z: 1,
                                },
                            ],
                        };
                        unsafe {
                            dev.cmd_blit_image(
                                sub.main,
                                h,
                                vk::ImageLayout::GENERAL,
                                di,
                                vk::ImageLayout::GENERAL,
                                &[r],
                                vk::Filter::NEAREST,
                            )
                        };
                        barrier(g, sub);
                        return true;
                    }
                }
            }
            let asp = super::image::upload_aspect(&stf);
            let sl = vk::ImageSubresourceLayers {
                aspect_mask: asp,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            };
            // the game's rectangles at each image's resolution scale
            let (ss, ds) = (img_scale(g, d.color.serial), img_scale(g, d.out.serial));
            let (iw, ih) = if d.iw > 0 {
                (iw, ih)
            } else {
                ((iw as f32 / ss) as i32, (ih as f32 / ss) as i32)
            };
            let (ow, oh) = if d.ow > 0 {
                (ow, oh)
            } else {
                ((ow as f32 / ds) as i32, (oh as f32 / ds) as i32)
            };
            let c = |v: i32, s: f32| super::scale::coord(v, s);
            let r = vk::ImageBlit {
                src_subresource: sl,
                src_offsets: [
                    vk::Offset3D {
                        x: c(d.cbase[0], ss),
                        y: c(d.cbase[1], ss),
                        z: 0,
                    },
                    vk::Offset3D {
                        x: c(d.cbase[0] + iw, ss).min(sext.width as i32),
                        y: c(d.cbase[1] + ih, ss).min(sext.height as i32),
                        z: 1,
                    },
                ],
                dst_subresource: sl,
                dst_offsets: [
                    vk::Offset3D {
                        x: c(d.obase[0], ds),
                        y: c(d.obase[1], ds),
                        z: 0,
                    },
                    vk::Offset3D {
                        x: c(d.obase[0] + ow, ds).min(dext.width as i32),
                        y: c(d.obase[1] + oh, ds).min(dext.height as i32),
                        z: 1,
                    },
                ],
            };
            unsafe {
                dev.cmd_blit_image(
                    sub.main,
                    si,
                    vk::ImageLayout::GENERAL,
                    di,
                    vk::ImageLayout::GENERAL,
                    &[r],
                    vk::Filter::LINEAR,
                )
            };
            barrier(g, sub);
        }
        op::RESOLVE_DEPTH => {
            // NVN's depth resolve finishes the bound depth target's compressed / culled state so it can be read as a
            // texture. Vulkan keeps no such state: what remains is that its writes so far are
            // done and visible to what follows: the pass ends there and a barrier follows.
            end_pass(g, sub, qs);
            barrier(g, sub);
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::vklog!("ResolveDepthBuffer: the depth target's writes are made visible to later reads (end of pass, barrier; later ones are not logged)");
            }
        }
        op::RESET_COUNTER => {
            let kind: u64 = unsafe { rd_at(rec, 0) };
            if kind as u32 == counter::SAMPLES_PASSED {
                end_query(g, sub, qs);
                sub.post.push(Post::OcclReset);
                qs.vis_on = true;
            }
        }
        _ => crate::log::red_once(&format!("replay: record op {opc} is not implemented yet")),
    }
    true
}

#[cfg(test)]
mod downstream_tests {
    use super::*;

    fn kept(dst: u64, n: u64, stage_off: u64) -> InPassUpdate {
        InPassUpdate {
            dst,
            n,
            stage: (vk::Buffer::null(), stage_off),
            len: (n + 255) & !255,
            pool: (vk::Buffer::null(), dst),
        }
    }

    /// A uniform binding inside a kept inline update binds its staged bytes: the last update that holds the whole
    /// binding, at the binding's offset in it, with what is left of the staged copy; a binding no kept update
    /// holds whole keeps the pool's buffer.
    #[test]
    fn a_binding_inside_a_kept_update_takes_its_staged_bytes() {
        let k = [kept(0x1000, 0x1a0, 0x4000), kept(0x2000, 0x100, 0x5000), kept(0x1000, 0x1a0, 0x6000)];
        // the later update of the same range wins
        assert_eq!(inpass_staged(&k, 0x1000, 0x1a0), Some((vk::Buffer::null(), 0x6000, 0x200)));
        // a binding of a part of it, at its offset
        assert_eq!(inpass_staged(&k, 0x1100, 0x80), Some((vk::Buffer::null(), 0x6100, 0x100)));
        assert_eq!(inpass_staged(&k, 0x2000, 0x100), Some((vk::Buffer::null(), 0x5000, 0x100)));
        // past the update's end, before it, or elsewhere: the pool's buffer
        assert_eq!(inpass_staged(&k, 0x1100, 0x100), None);
        assert_eq!(inpass_staged(&k, 0xf00, 0x200), None);
        assert_eq!(inpass_staged(&k, 0x3000, 0x100), None);
        assert_eq!(inpass_staged(&[], 0x1000, 0x1a0), None);
    }

    /// A plain draw goes on in the open pass only while nothing it can read through the pool's buffers meets a kept
    /// update: a uniform binding inside the last update over it is fine (it binds the staged bytes); one that
    /// straddles an update, one a later update covers in part, a storage or vertex buffer over an update, an index
    /// buffer at one, or transform feedback end the pass first.
    #[test]
    fn a_draw_that_reads_a_kept_range_through_the_pool_ends_the_pass() {
        let mut qs = QState::new(false);
        qs.inpass = vec![kept(0x1000, 0x200, 0x4000)];
        qs.ubo[0][0] = (0x1000, 0x200);
        qs.ubo[1][2] = (0x1100, 0x40);
        qs.ubo[1][3] = (0x8000, 0x100); // elsewhere
        qs.ssbo[1][0] = (0x9000, 0x1000);
        qs.vbuf[0] = (0xa000, 0x1000);
        assert!(inpass_draw_ok(&qs, (0, 0)));
        assert!(inpass_draw_ok(&qs, (0x800, 0x800)), "an index buffer that ends where the update begins");
        assert!(inpass_draw_ok(&qs, (0x1200, 0x4000)), "one that begins where it ends");
        assert!(!inpass_draw_ok(&qs, (0x800, 0x801)), "an index buffer that runs into the update");
        // a uniform binding that straddles the update's end
        qs.ubo[2][0] = (0x1180, 0x100);
        assert!(!inpass_draw_ok(&qs, (0, 0)));
        qs.ubo[2][0] = (0, 0);
        // a later update over part of a binding the first one held whole
        qs.inpass.push(kept(0x1100, 0x20, 0x5000));
        assert!(!inpass_draw_ok(&qs, (0, 0)), "c0 at 0x1000+0x200 has the later bytes in neither copy");
        qs.inpass.pop();
        assert!(inpass_draw_ok(&qs, (0, 0)));
        // a storage buffer, then a vertex buffer, over the update
        qs.ssbo[4][5] = (0x11f0, 0x20);
        assert!(!inpass_draw_ok(&qs, (0, 0)));
        qs.ssbo[4][5] = (0, 0);
        qs.vbuf[3] = (0xf00, 0x101);
        assert!(!inpass_draw_ok(&qs, (0, 0)));
        qs.vbuf[3] = (0, 0);
        assert!(inpass_draw_ok(&qs, (0, 0)));
        qs.tf_on = true;
        assert!(!inpass_draw_ok(&qs, (0, 0)), "transform feedback writes pool memory in the pass");
    }

    /// NSMBU's pattern: a 64 KiB block bound whole and 0x40 bytes of it updated before each draw. The binding is
    /// given a copy, not the staged bytes and not the pool; a binding inside the update still takes the staged
    /// bytes, one the updates do not meet the pool.
    #[test]
    fn a_binding_that_holds_a_kept_update_takes_a_copy() {
        let k = [kept(0x1010, 0x40, 0x4000)];
        assert_eq!(ub_how(&k, 0x1000, 0x10000, 0x10000), UbHow::Scratch);
        assert_eq!(ub_how(&k, 0x1010, 0x40, 0x100), UbHow::Staged);
        assert_eq!(ub_how(&k, 0x1020, 0x10, 0x100), UbHow::Staged);
        assert_eq!(ub_how(&k, 0x1040, 0x40, 0x100), UbHow::Scratch, "a binding that straddles the update's end");
        assert_eq!(ub_how(&k, 0x2000, 0x100, 0x100), UbHow::Pool);
        assert_eq!(ub_how(&k, 0x1050, 0x100, 0x100), UbHow::Pool, "one that begins where the update ends");
        // the bytes a binding is rounded up by are read too: an update there needs the copy
        assert_eq!(ub_how(&k, 0xf80, 0x80, 0x100), UbHow::Scratch);
        // a later update over part of a binding that an earlier one held whole
        let k2 = [kept(0x1000, 0x200, 0x4000), kept(0x1100, 0x20, 0x5000)];
        assert_eq!(ub_how(&k2, 0x1000, 0x200, 0x200), UbHow::Scratch);
        assert_eq!(ub_how(&[], 0x1000, 0x200, 0x200), UbHow::Pool);
    }

    /// The copy is refused where it would lack bytes: the block not one range of one pool, memory that has
    /// another address, a GPU write of this recording that is no inline update.
    #[test]
    fn a_copy_is_refused_where_it_would_lack_a_write() {
        assert_eq!(ub_scratch_refused(0x1000, 0x10000, 0x20000, false, &[]), None);
        assert!(ub_scratch_refused(0x1000, 0x10000, 0x8000, false, &[]).is_some(), "the pool ends in the block");
        assert!(ub_scratch_refused(0x1000, 0, 0x8000, false, &[]).is_some());
        assert!(ub_scratch_refused(0x1000, 0x10000, 0x20000, true, &[]).is_some());
        let wrote = [(0x800, 0x800), (0x11000, 0x40)];
        assert_eq!(ub_scratch_refused(0x1000, 0x10000, 0x20000, false, &wrote), None, "writes at both edges");
        assert!(ub_scratch_refused(0x1000, 0x10000, 0x20000, false, &[(0x800, 0x801)]).is_some());
        assert!(ub_scratch_refused(0x1000, 0x10000, 0x20000, false, &[(0x10fff, 1)]).is_some());
    }

    /// What `ub_scratch` copies over the pool's bytes, checked against the updates applied one by one to a block
    /// of bytes: an update inside the block, at each edge, across each edge, outside, two of one range, one made
    /// outside a pass between two made inside (the list holds them all in order).
    #[test]
    fn the_copy_holds_the_updates_in_order() {
        let (a, len) = (0x1000u64, 0x100u64);
        let cases: [&[(u64, u64)]; 6] = [
            &[(0x1010, 0x40)],
            &[(0x1000, 0x10), (0x10f0, 0x10)],
            &[(0xff0, 0x20), (0x10f8, 0x20), (0x900, 0x100), (0x1100, 0x40)],
            &[(0x1010, 0x40), (0x1010, 0x40), (0x1010, 0x40)],
            &[(0x1010, 0x40), (0x1030, 0x40), (0x1020, 0x8), (0x1000, 0x100), (0x1040, 0x10)],
            &[],
        ];
        for upd in cases {
            // each update's bytes are its number + 1; the pool's are 0
            let mut want = vec![0u8; len as usize];
            for (i, &(d, n)) in upd.iter().enumerate() {
                for x in d.max(a)..(d + n).min(a + len) {
                    want[(x - a) as usize] = i as u8 + 1;
                }
            }
            let plan = overlay_plan(a, len, upd);
            let mut got = vec![0u8; len as usize];
            let mut seen = vec![false; len as usize];
            for &(i, from, to, n) in &plan {
                let (d, un) = upd[i];
                assert!(from + n <= un && to + n <= len, "{upd:x?}: a part outside its update or the block");
                assert_eq!(d + from, a + to, "{upd:x?}: a part moved");
                for x in to..to + n {
                    assert!(!seen[x as usize], "{upd:x?}: two parts over one byte");
                    seen[x as usize] = true;
                    got[x as usize] = i as u8 + 1;
                }
            }
            assert_eq!(got, want, "{upd:x?}");
        }
        // 15 updates of one range, as NSMBU makes them: one part, the last update's
        let same = [(0x1010u64, 0x40u64); 15];
        assert_eq!(overlay_plan(a, 0x10000, &same), vec![(14, 0, 0x10, 0x40)]);
    }

    /// A set made while an update is kept is not the set of the same bindings made before or after: the key holds
    /// the kept updates' generation, and a patch between the two writes every uniform slot again.
    #[test]
    fn a_set_key_changes_with_the_kept_updates() {
        let old = SetKey { inl: 0, ..patch_tests_key() };
        let new = SetKey { inl: 77, ..patch_tests_key() };
        assert!(old != new);
        assert_eq!(patch_classes(&old, &new), Some(0xffff));
        assert_eq!(patch_classes(&old, &old), Some(0));
    }

    fn patch_tests_key() -> SetKey {
        SetKey {
            module: (16, [1; 8]),
            bgen: [3, 4],
            ubo: [(0, 0); 16],
            pgen: 5,
            ugen: (0, 0),
            inl: 0,
            extent: (64, 64),
            pools: (0, 0),
            dispatch: [0; 3],
            base_instance: 0,
            serial: 9,
            image_gen: 1,
            chunk: 0,
            mesh: (0, 0, 0),
        }
    }

    /// A segment's entry state carries every state field and no pass or per-submission cache; `state_diff` names a
    /// field that differs.
    #[test]
    fn fork_keeps_state_and_drops_the_pass() {
        let mut a = QState::new(false);
        a.ubo[1][3] = (0x1000, 256);
        a.tex[0][7] = 42;
        a.render_on = false;
        a.push[1][5] = 9;
        a.vgen = 7;
        a.in_pass = true;
        a.vin_last.borrow_mut().0 = 99;
        a.seg = true;
        a.ub_upd.push(0x1000, &[1, 2, 3, 4]);
        let b = a.fork_state();
        assert!(b.state_diff(&a).is_empty(), "{:?}", b.state_diff(&a));
        // a segment's handle reads see the stream's inline uniform updates before it
        assert_eq!(b.ub_upd.word(0x1000, 0), 0x0403_0201);
        assert!(!b.in_pass && b.vin_last.borrow().0 == 0 && !b.seg);
        let mut c = a.fork_state();
        c.tex[0][7] = 43;
        c.stencil[0][0] = 1;
        assert_eq!(c.state_diff(&a), vec!["handles", "stencil"]);
        // every field the fork carries is compared (audit L5)
        let mut e = a.fork_state();
        e.line_width = 2.0;
        e.sample_mask = 1;
        e.depth_bounds.0 = true;
        e.tess_levels[2] = 3.0;
        e.vp_swizzle[1] = 5;
        assert_eq!(
            e.state_diff(&a),
            vec!["line width", "depth bounds", "sample mask", "tessellation levels", "viewport swizzle"]
        );
        assert!(is_cut(op::SET_RT) && is_cut(op::BARRIER) && !is_cut(op::DRAW_IDX));
        // step 5: a long pass is cut before a draw; a state record or a clear never starts a segment inside one
        assert_eq!(cut_before(op::DRAW_IDX, 256, 256, 256), Some(true));
        assert_eq!(cut_before(op::DRAW_IDX, 255, 256, 256), None);
        assert_eq!(cut_before(op::MESH, 300, 256, 256), Some(true));
        assert_eq!(cut_before(op::DRAW_IDX, 5000, 256, 0), None, "mid-pass cuts off");
        assert_eq!(cut_before(op::SET_RT, 256, 256, 256), Some(false));
        assert_eq!(cut_before(op::BIND_UBO, 900, 256, 256), None);
        assert_eq!(cut_before(op::CLEAR_COLOR, 900, 256, 256), None);
        assert!(!is_cut(op::CLEAR_COLOR), "a clear draws into the open pass");
    }

    /// No record that records commands, touches the submission or orders global effects is taken for a state record
    /// (a state record is run ahead of its stream's commands).
    #[test]
    fn state_records_record_nothing() {
        for o in [
            op::SET_RT,
            op::CLEAR_COLOR,
            op::CLEAR_DS,
            op::DRAW,
            op::DRAW_IDX,
            op::DISPATCH,
            op::BARRIER,
            op::COPY_B2B,
            op::UPDATE_UB,
            op::CLEAR_BUF,
            op::COPY_B2T,
            op::COPY_T2B,
            op::COPY_T2T,
            op::CLEAR_TEX,
            op::SIGNAL_EVENT,
            op::WAIT_EVENT,
            op::FENCE_SYNC,
            op::REPORT_COUNTER,
            op::RESET_COUNTER,
            op::MULTI_DRAW,
            op::DRAW_TEX,
            op::MESH,
            op::REPORT_VALUE,
            op::DOWNSAMPLE,
            op::DLSS,
            op::RESOLVE_DEPTH,
        ] {
            assert!(!is_state_op(o), "record {o}");
        }
        for o in [op::BIND_PROGRAM, op::BIND_TEX, op::PUSH_CONST, op::RENDER_COND, op::END] {
            assert!(is_state_op(o), "record {o}");
        }
    }

    #[test]
    fn indirect_index_binding_accepts_a_short_valid_backing_tail() {
        assert_eq!(index_binding_span(true, 0, 2, 2048), Some(2048));
        assert_eq!(index_binding_span(true, 0, 2, 21), Some(20));
        assert_eq!(index_binding_span(true, 0, 4, 3), None);
        assert_eq!(index_binding_span(true, 0, 2, 0), None);
        assert_eq!(index_binding_span(true, 0, 2, 2 << 20), Some(1 << 20));
        assert_eq!(index_binding_span(false, 54, 2, 0), Some(108));
        assert_eq!(index_binding_span(false, 0, 2, 0), Some(1));
    }

    #[test]
    fn raster_probe_separates_depth_and_culling_then_restores_native_state() {
        assert_eq!(raster_probe_phase(93.0, 100.0, 5.0), (0, 0));
        assert_eq!(raster_probe_phase(104.999, 100.0, 5.0), (0, 0));
        assert_eq!(raster_probe_phase(105.0, 100.0, 5.0), (1, 1));
        assert_eq!(raster_probe_phase(110.0, 100.0, 5.0), (2, 2));
        assert_eq!(raster_probe_phase(115.0, 100.0, 5.0), (3, 3));
        assert_eq!(raster_probe_phase(120.0, 100.0, 5.0), (4, 0));
        assert_eq!(raster_probe_phase(10000.0, 100.0, 5.0), (4, 0));
    }

    #[test]
    fn nvn_conservative_raster_maps_to_exact_vulkan_modes() {
        assert_eq!(
            conservative_raster_mode(false),
            vk::ConservativeRasterizationModeEXT::DISABLED
        );
        assert_eq!(
            conservative_raster_mode(true),
            vk::ConservativeRasterizationModeEXT::OVERESTIMATE
        );
    }

    #[test]
    fn a_2d_texture_takes_a_one_layer_view_for_a_multisample_array_fetch() {
        // Mario Kart World: target 1 bound where the shader declares 2D multisample array (target 6, not a cube)
        assert_eq!(target_of(3 | 0x100 | 0x400), target::T2D_MS_ARRAY);
        assert!(view_compatible(target::T2D, target::T2D_MS_ARRAY, false));
        assert!(view_compatible(target::T2D_MS, target::T2D_MS_ARRAY, false));
        // unchanged: a 2D texture is no cube, a 3D texture no 2D array
        assert!(!view_compatible(target::T2D, target::CUBE, false));
        assert!(!view_compatible(target::T3D, target::T2D_MS_ARRAY, false));
        assert!(!view_compatible(target::T2D_ARRAY, target::CUBE, false));
        assert!(view_compatible(target::T2D_ARRAY, target::CUBE, true));
    }

    #[test]
    fn a_square_one_layer_2d_colour_image_gets_a_cube_twin() {
        use crate::tex::format::Kind;
        let e = |w, h| vk::Extent3D {
            width: w,
            height: h,
            depth: 1,
        };
        let one = vk::SampleCountFlags::TYPE_1;
        let d2 = vk::ImageType::TYPE_2D;
        // Pokemon Legends Z-A: ser25641, 32x32 BC7, six levels, target 1, sampled as target 8
        assert!(super::super::image::cube_twin_fits(d2, e(32, 32), 1, one, Kind::Float));
        assert!(!super::super::image::cube_twin_fits(d2, e(64, 32), 1, one, Kind::Float));
        assert!(!super::super::image::cube_twin_fits(d2, e(32, 32), 6, one, Kind::Float));
        assert!(!super::super::image::cube_twin_fits(d2, e(32, 32), 1, one, Kind::Depth));
        assert!(!super::super::image::cube_twin_fits(
            d2,
            e(32, 32),
            1,
            vk::SampleCountFlags::TYPE_4,
            Kind::Float
        ));
        assert!(!super::super::image::cube_twin_fits(
            vk::ImageType::TYPE_3D,
            e(32, 32),
            1,
            one,
            Kind::Float
        ));
    }

    #[test]
    fn typed_placeholder_is_narrower_than_a_live_target_mismatch() {
        let small = vk::Extent3D {
            width: 16,
            height: 16,
            depth: 1,
        };
        assert!(generic_typed_placeholder(
            target::T2D,
            small,
            1,
            vk::SampleCountFlags::TYPE_1,
            target::CUBE
        ));
        assert!(generic_typed_placeholder(
            target::T2D,
            small,
            1,
            vk::SampleCountFlags::TYPE_1,
            target::T3D
        ));
        let large = vk::Extent3D {
            width: 320,
            height: 180,
            depth: 1,
        };
        assert!(!generic_typed_placeholder(
            target::T2D,
            large,
            1,
            vk::SampleCountFlags::TYPE_1,
            target::CUBE
        ));
        assert!(!generic_typed_placeholder(
            target::T2D_ARRAY,
            small,
            6,
            vk::SampleCountFlags::TYPE_1,
            target::CUBE
        ));
    }

    #[test]
    fn fragment_output_map_gates_locations_not_channels() {
        let raw = |m: Vec<vk::ColorComponentFlags>| {
            m.into_iter()
                .map(vk::ColorComponentFlags::as_raw)
                .collect::<Vec<_>>()
        };
        // DKB: location 0 stores RGBA, location 1 stores only G/B in SPIR-V, and location 2 is absent. The SPIR-V
        // stores select G/B; the attachment mask remains the game's RGBA state for both written locations.
        assert_eq!(
            raw(fragment_write_masks(0xffff_ffff, 0x6f, 3)),
            [0xf, 0xf, 0]
        );
        assert_eq!(raw(fragment_write_masks(0x0000_0345, 0x6f, 3)), [5, 4, 0]);
        // Other title patterns: sparse locations and single-component outputs are location gates, not component masks.
        assert_eq!(
            raw(fragment_write_masks(0xffff_ffff, 0x00f0_000f, 8)),
            [0xf, 0, 0, 0, 0, 0xf, 0, 0]
        );
        assert_eq!(
            raw(fragment_write_masks(0x89ab_cdef, 0x0000_0101, 4)),
            [0xf, 0, 0xd, 0]
        );
        assert_eq!(
            raw(fragment_write_masks(0xffff_ffff, u32::MAX, 3)),
            [0xf, 0xf, 0xf]
        );
    }
}
