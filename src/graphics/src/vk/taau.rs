//! NVN2's DLSS stand-in (`op::DLSS`): a temporal upscale (`shaders/dlss_taau.comp`) of the game's jittered input with
//! its motion vectors and history reset, the history clamped to the current colour's neighbourhood, as nxnative runs
//! MetalFX's temporal scaler there. Unreal turns its own temporal anti-aliasing off under DLSS, so a plain upscale
//! showed the jitter and the dithered masks raw (Yoshi and the Mysterious Book's habitat). The result is written into
//! a history image of the output's size (two, used in turn) and blitted into the game's output.
//! `NXGFX_DLSS_TEMPORAL=0`: the filtered blit as before.

use super::queue::Sub;
use super::Gpu;
use ash::vk;
use gpu_allocator::vulkan::{Allocation, AllocationCreateDesc, AllocationScheme};
use gpu_allocator::MemoryLocation;
use std::sync::Mutex;

static SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/spv/dlss_taau_comp.spv"));

/// The history's format.
pub const FMT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

/// The current colour's weight in each output (the history's 1 - this): MetalFX and DLSS keep about ten frames.
pub const CURRENT_WEIGHT: f32 = 0.1;

/// Whether the temporal stand-in runs (`NXGFX_DLSS_TEMPORAL=0`: the filtered blit).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_DLSS_TEMPORAL").as_deref() != Ok("0"))
}

/// One evaluation's numbers, in the game's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eval {
    /// the input rectangle in the colour texture: base and size
    pub cbase: [i32; 2],
    pub isize: [i32; 2],
    /// the motion vectors' rectangle base and their scale (to input pixels)
    pub mbase: [i32; 2],
    pub mv: [f32; 2],
    pub jitter: [f32; 2],
    pub osize: [i32; 2],
    pub reset: bool,
    /// the motion vectors are at the input's resolution, in input pixels (NGX's `MVLowRes`, network flag 2); else at
    /// the output's, in output pixels (Yoshi and the Mysterious Book: flags 0x48, a 1920x1080 RG16F texture)
    pub mv_low_res: bool,
}

/// NGX's network flag for motion vectors at the input's resolution.
pub const MV_LOW_RES: u32 = 2;

/// The shader's push constants (`dlss_taau.comp`'s PC): inr, mvr, outr, misc. `fresh`: the history holds nothing yet
/// (made now, or another output size), taken as a reset.
pub fn push(e: &Eval, fresh: bool) -> [f32; 16] {
    let reset = e.reset || fresh;
    [
        e.cbase[0] as f32,
        e.cbase[1] as f32,
        e.isize[0] as f32,
        e.isize[1] as f32,
        e.mbase[0] as f32,
        e.mbase[1] as f32,
        e.mv[0],
        e.mv[1],
        e.osize[0] as f32,
        e.osize[1] as f32,
        e.jitter[0],
        e.jitter[1],
        if reset { 1.0 } else { 0.0 },
        CURRENT_WEIGHT,
        if e.mv_low_res { 1.0 } else { 0.0 },
        0.0,
    ]
}

struct Hist {
    image: vk::Image,
    view: vk::ImageView,
    alloc: Option<Allocation>,
}

struct Taau {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipe: vk::Pipeline,
    linear: vk::Sampler,
    nearest: vk::Sampler,
    hist: Vec<Hist>,
    size: [i32; 2],
    next: usize,
}

static T: Mutex<Option<Taau>> = Mutex::new(None);
static FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn words(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn sampler(g: &Gpu, f: vk::Filter) -> Result<vk::Sampler, String> {
    let sci = vk::SamplerCreateInfo::default()
        .mag_filter(f)
        .min_filter(f)
        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
        .max_lod(0.0);
    unsafe { g.dev().create_sampler(&sci, None) }.map_err(|e| e.to_string())
}

impl Taau {
    fn new(g: &Gpu) -> Result<Taau, String> {
        let dev = g.dev();
        let bind = |b: u32, t: vk::DescriptorType| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(b)
                .descriptor_type(t)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let binds = [
            bind(0, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
            bind(1, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
            bind(2, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
            bind(3, vk::DescriptorType::STORAGE_IMAGE),
        ];
        let set_layout = unsafe {
            dev.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds),
                None,
            )
        }
        .map_err(|e| e.to_string())?;
        let pcr = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(64)];
        let sl = [set_layout];
        let layout = unsafe {
            dev.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&sl)
                    .push_constant_ranges(&pcr),
                None,
            )
        }
        .map_err(|e| e.to_string())?;
        let w = words(SPV);
        let m = unsafe {
            dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&w), None)
        }
        .map_err(|e| e.to_string())?;
        let st = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(m)
            .name(c"main");
        let pipe = unsafe {
            dev.create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default()
                    .stage(st)
                    .layout(layout)],
                None,
            )
        }
        .map_err(|(_, e)| e.to_string())?[0];
        unsafe { dev.destroy_shader_module(m, None) };
        crate::vklog!("DLSS: a temporal upscale with the game's motion vectors and history reset stands in for the network (NXGFX_DLSS_TEMPORAL=0: a filtered blit)");
        Ok(Taau {
            set_layout,
            layout,
            pipe,
            linear: sampler(g, vk::Filter::LINEAR)?,
            nearest: sampler(g, vk::Filter::NEAREST)?,
            hist: Vec::new(),
            size: [0, 0],
            next: 0,
        })
    }
}

const RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

fn make_hist(g: &Gpu, w: u32, h: u32) -> Result<Hist, String> {
    let dev = g.dev();
    let ci = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(FMT)
        .extent(vk::Extent3D {
            width: w,
            height: h,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(
            vk::ImageUsageFlags::STORAGE
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { dev.create_image(&ci, None) }.map_err(|e| e.to_string())?;
    let req = unsafe { dev.get_image_memory_requirements(image) };
    let a = g
        .alloc
        .lock()
        .unwrap()
        .allocate(&AllocationCreateDesc {
            name: "DLSS history",
            requirements: req,
            location: MemoryLocation::GpuOnly,
            linear: false,
            allocation_scheme: AllocationScheme::GpuAllocatorManaged,
        })
        .map_err(|e| e.to_string())?;
    unsafe { dev.bind_image_memory(image, a.memory(), a.offset()) }.map_err(|e| e.to_string())?;
    let view = unsafe {
        dev.create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(FMT)
                .subresource_range(RANGE),
            None,
        )
    }
    .map_err(|e| e.to_string())?;
    Ok(Hist {
        image,
        view,
        alloc: Some(a),
    })
}

fn view_of(g: &Gpu, image: vk::Image, fmt: vk::Format) -> Option<vk::ImageView> {
    let v = unsafe {
        g.dev().create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(fmt)
                .subresource_range(RANGE),
            None,
        )
    }
    .ok()?;
    g.q.defer_after_use(Box::new(move |g: &Gpu| unsafe {
        g.dev().destroy_image_view(v, None)
    }));
    Some(v)
}

/// Records the temporal upscale of `color` with `motion` into this output size's history image and returns it (in
/// GENERAL layout, the result at (0, 0) of the output's size) for the caller's copy into the game's output. None: off,
/// failed or a format it cannot sample (the caller blits as before).
pub fn record(
    g: &Gpu,
    sub: &mut Sub,
    color: (vk::Image, vk::Format),
    motion: (vk::Image, vk::Format),
    e: &Eval,
) -> Option<vk::Image> {
    if !on() || FAILED.load(std::sync::atomic::Ordering::Relaxed) || e.osize[0] <= 0 || e.osize[1] <= 0 {
        return None;
    }
    let sampled = |f: vk::Format| {
        g.d.format_features(f)
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
    };
    if !sampled(color.1) || !g.d.format_features(motion.1).contains(vk::FormatFeatureFlags::SAMPLED_IMAGE) {
        crate::log::red_once(&format!(
            "DLSS: input {:?} or motion vectors {:?} cannot be sampled: a filtered blit stands in",
            color.1, motion.1
        ));
        return None;
    }
    let mut lock = T.lock().unwrap();
    if lock.is_none() {
        match Taau::new(g) {
            Ok(t) => *lock = Some(t),
            Err(err) => {
                crate::log::red(&format!("DLSS temporal stand-in: {err}; a filtered blit stands in"));
                FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
                return None;
            }
        }
    }
    let t = lock.as_mut().unwrap();
    let dev = g.dev();
    let fresh = t.size != e.osize || t.hist.is_empty();
    if fresh {
        if !t.hist.is_empty() {
            super::queue::wait_fence(g.q.last_fence(), u64::MAX);
            for h in t.hist.drain(..) {
                unsafe {
                    dev.destroy_image_view(h.view, None);
                    dev.destroy_image(h.image, None);
                }
                if let Some(a) = h.alloc {
                    let _ = g.alloc.lock().unwrap().free(a);
                }
            }
        }
        for _ in 0..2 {
            match make_hist(g, e.osize[0] as u32, e.osize[1] as u32) {
                Ok(h) => t.hist.push(h),
                Err(err) => {
                    crate::log::red(&format!("DLSS history image: {err}; a filtered blit stands in"));
                    FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
                    return None;
                }
            }
        }
        t.size = e.osize;
        let b: Vec<vk::ImageMemoryBarrier2> = t
            .hist
            .iter()
            .map(|h| {
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .image(h.image)
                    .subresource_range(RANGE)
            })
            .collect();
        unsafe {
            dev.cmd_pipeline_barrier2(
                sub.main,
                &vk::DependencyInfo::default().image_memory_barriers(&b),
            );
            for h in &t.hist {
                dev.cmd_clear_color_image(
                    sub.main,
                    h.image,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue { float32: [0.0; 4] },
                    &[RANGE],
                );
            }
        }
    }
    let (cv, mv) = (view_of(g, color.0, color.1)?, view_of(g, motion.0, motion.1)?);
    let k = t.next;
    t.next = 1 - k;
    let (prev, cur) = (t.hist[1 - k].view, (t.hist[k].image, t.hist[k].view));
    super::queue::full_barrier(g, sub.main);
    let set = sub.alloc_set(g, t.set_layout);
    let img = |s: vk::Sampler, v: vk::ImageView| {
        [vk::DescriptorImageInfo {
            sampler: s,
            image_view: v,
            image_layout: vk::ImageLayout::GENERAL,
        }]
    };
    let (i0, i1, i2, i3) = (
        img(t.linear, cv),
        img(t.nearest, mv),
        img(t.linear, prev),
        img(vk::Sampler::null(), cur.1),
    );
    fn w(
        set: vk::DescriptorSet,
        b: u32,
        ty: vk::DescriptorType,
        i: &[vk::DescriptorImageInfo],
    ) -> vk::WriteDescriptorSet<'_> {
        vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(b)
            .descriptor_type(ty)
            .image_info(i)
    }
    let wr = [
        w(set, 0, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, &i0),
        w(set, 1, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, &i1),
        w(set, 2, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, &i2),
        w(set, 3, vk::DescriptorType::STORAGE_IMAGE, &i3),
    ];
    unsafe { dev.update_descriptor_sets(&wr, &[]) };
    let pc = push(e, fresh);
    let bytes = unsafe { core::slice::from_raw_parts(pc.as_ptr() as *const u8, 64) };
    unsafe {
        dev.cmd_bind_pipeline(sub.main, vk::PipelineBindPoint::COMPUTE, t.pipe);
        dev.cmd_bind_descriptor_sets(sub.main, vk::PipelineBindPoint::COMPUTE, t.layout, 0, &[set], &[]);
        dev.cmd_push_constants(sub.main, t.layout, vk::ShaderStageFlags::COMPUTE, 0, bytes);
        dev.cmd_dispatch(
            sub.main,
            (e.osize[0] as u32).div_ceil(8),
            (e.osize[1] as u32).div_ceil(8),
            1,
        );
    }
    super::queue::full_barrier(g, sub.main);
    Some(cur.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval() -> Eval {
        Eval {
            cbase: [0, 0],
            isize: [960, 540],
            mbase: [0, 0],
            mv: [1.0, 1.0],
            jitter: [0.25, -0.25],
            osize: [1920, 1080],
            reset: false,
            mv_low_res: false,
        }
    }

    /// The shader's push block in its order; a history reset or a fresh history takes the current colour alone.
    #[test]
    fn push_constants_in_the_shaders_order() {
        let p = push(&eval(), false);
        assert_eq!(&p[..4], &[0.0, 0.0, 960.0, 540.0]);
        assert_eq!(&p[6..8], &[1.0, 1.0]);
        assert_eq!(&p[8..12], &[1920.0, 1080.0, 0.25, -0.25]);
        assert_eq!((p[12], p[13], p[14]), (0.0, CURRENT_WEIGHT, 0.0));
        assert_eq!(push(&Eval { mv_low_res: true, ..eval() }, false)[14], 1.0, "input-resolution vectors");
        assert_eq!(push(&eval(), true)[12], 1.0, "a fresh history");
        assert_eq!(push(&Eval { reset: true, ..eval() }, false)[12], 1.0, "the game's reset");
    }

    /// The shader is in the build and holds the four bindings and the 64-byte push block the pipeline is made with.
    #[test]
    fn the_shader_is_built_with_its_bindings() {
        let w = words(SPV);
        assert_eq!(w.first(), Some(&0x0723_0203), "a SPIR-V module");
        // OpDecorate (71) <id> Binding (33) <n>, after the five-word header
        let mut binds = Vec::new();
        let mut i = 5;
        while i < w.len() {
            let (op, len) = (w[i] & 0xffff, (w[i] >> 16) as usize);
            if op == 71 && len == 4 && w[i + 2] == 33 {
                binds.push(w[i + 3]);
            }
            i += len.max(1);
        }
        binds.sort();
        assert_eq!(binds, vec![0, 1, 2, 3]);
    }
}
