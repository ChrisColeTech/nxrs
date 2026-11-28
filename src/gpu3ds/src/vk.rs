//! The native Vulkan executor: Vulkan 1.3 with dynamic rendering and the core dynamic states. A
//! pass is a run of draws into one colour/depth address pair: the colour buffer is uploaded from
//! guest memory (detiled + converted to RGBA8), the draws run, and the result is read back and
//! written to guest memory (tiled + converted) when the pass ends. Depth lives in a host image per
//! address, cleared by the memory fills that cover it. Synchronous (submit + wait per pass).
//!
//! The device: `NXGFX_GPU=<index>` (the graphics crate's variable), else the first discrete GPU.

use crate::gx::{Draw, Target, Texture};
use crate::shader::{self, pica, tev};
use crate::{tex, Guest};
use ash::vk;
use std::collections::HashMap;
use std::ffi::CStr;

const DATA_BYTES: u64 = 64 << 20;
const STAGING_BYTES: u64 = 64 << 20;
const READBACK_BYTES: u64 = 8 << 20;
const COLOR: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT_S8_UINT;
/// texture images kept across passes before the idle ones are dropped
const TEXTURE_IMAGES: usize = 768;
/// a texture image no pass used for this many passes is idle
const TEXTURE_IDLE_PASSES: u64 = 240;

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    ptr: *mut u8,
}

struct Image {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
}

struct DepthTarget {
    image: Image,
    initialized: bool,
    clear: Option<(f32, u32)>,
}

pub struct Vk {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    memory_types: vk::PhysicalDeviceMemoryProperties,
    data: Buffer,
    staging: Buffer,
    readback: Buffer,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    descriptors: vk::DescriptorPool,
    modules: HashMap<u64, vk::ShaderModule>,
    pipelines: HashMap<u64, vk::Pipeline>,
    samplers: HashMap<u32, vk::Sampler>,
    dummy: Image,
    depths: HashMap<(u32, u32, u32), DepthTarget>,
    /// sampled textures by (address, format, width, height, content hash), with the pass that
    /// last used each
    images: HashMap<(u32, u32, u32, u32, u64), (Image, u64)>,
    /// memory fills seen before their depth target existed: (start, end, value)
    fills: Vec<(u32, u32, u32)>,
    pass: Vec<Draw>,
    pub name: String,
    pub passes: u64,
    pub draws: u64,
    pub shader_errors: Vec<String>,
    /// slow passes, named (3DS-W5b)
    pub slow: Vec<String>,
    /// pipelines that took long to build, named (3DS-W5c)
    pub slow_pipelines: Vec<String>,
}

// SAFETY: the executor is only used behind the Gpu's mutex; the raw mapped pointers belong to
// buffers it owns for its lifetime.
unsafe impl Send for Vk {}

fn vkerr(what: &str) -> impl Fn(vk::Result) -> String + '_ {
    move |e| format!("{what}: {e}")
}

impl Vk {
    pub fn new() -> Result<Vk, String> {
        unsafe { Self::create() }
    }

    unsafe fn create() -> Result<Vk, String> {
        let entry = ash::Entry::load().map_err(|e| format!("vulkan loader: {e}"))?;
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let instance = entry
            .create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None)
            .map_err(vkerr("instance"))?;
        let devices = instance.enumerate_physical_devices().map_err(vkerr("devices"))?;
        let want = std::env::var("NXGFX_GPU").ok().and_then(|w| w.trim().parse::<usize>().ok());
        let mut chosen = None;
        for (i, &p) in devices.iter().enumerate() {
            let props = instance.get_physical_device_properties(p);
            if props.api_version < vk::API_VERSION_1_3 {
                continue;
            }
            let pick = match want {
                Some(n) => n == i,
                None => chosen.is_none() && props.device_type == vk::PhysicalDeviceType::DISCRETE_GPU,
            };
            if pick {
                let name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy().into_owned();
                chosen = Some((p, format!("{name} (device {i})")));
            }
        }
        let (physical, name) = chosen.ok_or("no Vulkan 1.3 device matches NXGFX_GPU")?;
        let family = instance
            .get_physical_device_queue_family_properties(physical)
            .iter()
            .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .ok_or("no graphics queue")? as u32;
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&priorities)];
        let mut features13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true).synchronization2(true);
        let device = instance
            .create_device(
                physical,
                &vk::DeviceCreateInfo::default().queue_create_infos(&queues).push_next(&mut features13),
                None,
            )
            .map_err(vkerr("device"))?;
        let queue = device.get_device_queue(family, 0);
        let pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
            .map_err(vkerr("pool"))?;
        let cmd = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1),
            )
            .map_err(vkerr("command buffer"))?[0];
        let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).map_err(vkerr("fence"))?;
        let memory_types = instance.get_physical_device_memory_properties(physical);
        let host = |usage| make_buffer(&device, &memory_types, DATA_BYTES, usage);
        let data = host(vk::BufferUsageFlags::STORAGE_BUFFER)?;
        let staging = make_buffer(&device, &memory_types, STAGING_BYTES, vk::BufferUsageFlags::TRANSFER_SRC)?;
        let readback = make_buffer(&device, &memory_types, READBACK_BYTES, vk::BufferUsageFlags::TRANSFER_DST)?;
        let mut bindings = vec![vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)];
        for unit in 0..3 {
            bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(1 + unit)
                    .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            );
            bindings.push(
                vk::DescriptorSetLayoutBinding::default()
                    .binding(4 + unit)
                    .descriptor_type(vk::DescriptorType::SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            );
        }
        let set_layout = device
            .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
            .map_err(vkerr("set layout"))?;
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            .size(16)];
        let set_layouts = [set_layout];
        let layout = device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges),
                None,
            )
            .map_err(vkerr("pipeline layout"))?;
        let sizes = [
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 4096 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 3 * 4096 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 3 * 4096 },
        ];
        let descriptors = device
            .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(4096).pool_sizes(&sizes), None)
            .map_err(vkerr("descriptor pool"))?;
        let dummy = make_image(&device, &memory_types, 1, 1, COLOR, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST, vk::ImageAspectFlags::COLOR)?;
        let vk = Vk {
            _entry: entry,
            instance,
            device,
            queue,
            pool,
            cmd,
            fence,
            memory_types,
            data,
            staging,
            readback,
            set_layout,
            layout,
            descriptors,
            modules: HashMap::new(),
            pipelines: HashMap::new(),
            samplers: HashMap::new(),
            dummy,
            depths: HashMap::new(),
            images: HashMap::new(),
            fills: Vec::new(),
            pass: Vec::new(),
            name,
            passes: 0,
            draws: 0,
            shader_errors: Vec::new(),
            slow: Vec::new(),
            slow_pipelines: Vec::new(),
        };
        // the dummy texture: one transparent black texel, shader-readable
        vk.begin()?;
        let dummy_image = vk.dummy.image;
        barrier(&vk.device, vk.cmd, dummy_image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        vk.submit()?;
        Ok(vk)
    }

    unsafe fn begin(&self) -> Result<(), String> {
        self.device.reset_command_buffer(self.cmd, vk::CommandBufferResetFlags::empty()).map_err(vkerr("reset"))?;
        self.device
            .begin_command_buffer(self.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))
            .map_err(vkerr("begin"))
    }

    unsafe fn submit(&self) -> Result<(), String> {
        self.device.end_command_buffer(self.cmd).map_err(vkerr("end"))?;
        let cmds = [self.cmd];
        self.device
            .queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], self.fence)
            .map_err(vkerr("submit"))?;
        self.device.wait_for_fences(&[self.fence], true, 10_000_000_000).map_err(vkerr("wait"))?;
        self.device.reset_fences(&[self.fence]).map_err(vkerr("reset fence"))
    }

    /// queues a draw; a draw into another target ends the current pass first
    pub fn draw(&mut self, guest: &dyn Guest, draw: Draw) {
        if let Some(first) = self.pass.first() {
            if first.target != draw.target {
                self.flush(guest);
            }
        }
        if draw.vertices.is_empty() || draw.target.width == 0 || draw.target.height == 0 || draw.target.color == 0 {
            return;
        }
        self.pass.push(draw);
        if self.pass.len() >= 2048 {
            self.flush(guest);
        }
    }

    /// a memory fill: a depth target it covers is cleared to the fill value
    pub fn note_fill(&mut self, start: u32, end: u32, value: u32) {
        self.fills.retain(|&(s, _, _)| s != start);
        self.fills.push((start, end, value));
        if self.fills.len() > 32 {
            self.fills.remove(0);
        }
        for ((address, _, _), depth) in self.depths.iter_mut() {
            if *address >= start && *address < end {
                // D24S8 (the common case): depth in bits 0-23, stencil 24-31
                depth.clear = Some(((value & 0xFF_FFFF) as f32 / 16_777_215.0, value >> 24));
            }
        }
    }

    /// runs the queued pass and writes the colour buffer back to guest memory
    pub fn flush(&mut self, guest: &dyn Guest) {
        if self.pass.is_empty() {
            return;
        }
        let draws = std::mem::take(&mut self.pass);
        if let Err(e) = unsafe { self.run_pass(guest, &draws) } {
            self.shader_errors.push(format!("pass: {e}"));
        }
    }

    fn module(&mut self, key: u64, glsl: impl FnOnce() -> String, stage: naga::ShaderStage) -> Option<vk::ShaderModule> {
        if let Some(&m) = self.modules.get(&key) {
            return (m != vk::ShaderModule::null()).then_some(m);
        }
        let source = glsl();
        let module = match shader::compile(&source, stage) {
            Ok(words) => unsafe {
                self.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).ok()
            },
            Err(e) => {
                if self.shader_errors.len() < 16 {
                    self.shader_errors.push(format!("{stage:?} shader {key:016x}: {e}"));
                }
                None
            }
        };
        self.modules.insert(key, module.unwrap_or(vk::ShaderModule::null()));
        module
    }

    fn pipeline(&mut self, draw: &Draw) -> Option<vk::Pipeline> {
        let vs_key = 1 ^ shader::hash_words(draw.vs.code.iter().chain(&draw.vs.desc).copied().chain([draw.vs.entry, draw.vs.output_mask]).chain(draw.vs.output_map));
        let fs_key = 2 ^ {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            draw.fs.hash(&mut h);
            h.finish()
        };
        let blend = draw.raster.blend.unwrap_or([0xFF; 6]);
        let key = shader::hash_words([vs_key as u32, (vs_key >> 32) as u32, fs_key as u32, (fs_key >> 32) as u32, draw.raster.color_mask].into_iter().chain(blend));
        if let Some(&p) = self.pipelines.get(&key) {
            return (p != vk::Pipeline::null()).then_some(p);
        }
        let began = std::time::Instant::now();
        let vs = self.module(vs_key, || pica::vertex_glsl(&draw.vs), naga::ShaderStage::Vertex);
        let vs_ms = began.elapsed().as_millis();
        let fsm = self.module(fs_key, || tev::fragment_glsl(&draw.fs), naga::ShaderStage::Fragment);
        let fs_ms = began.elapsed().as_millis() - vs_ms;
        let pipeline = match (vs, fsm) {
            (Some(vs), Some(fsm)) => unsafe { self.create_pipeline(vs, fsm, draw) },
            _ => None,
        };
        let total = began.elapsed().as_millis();
        if total >= 50 && self.slow_pipelines.len() < 200 {
            self.slow_pipelines.push(format!(
                "pipeline {key:016x}: {total} ms (vertex GLSL->SPIR-V {vs_ms} ms for {} words, fragment {fs_ms} ms{}, driver {} ms)",
                draw.vs.code.len(),
                if draw.fs.lighting.is_some() { " lit" } else { "" },
                total - vs_ms - fs_ms
            ));
        }
        self.pipelines.insert(key, pipeline.unwrap_or(vk::Pipeline::null()));
        pipeline
    }

    unsafe fn create_pipeline(&self, vs: vk::ShaderModule, fs: vk::ShaderModule, draw: &Draw) -> Option<vk::Pipeline> {
        let main = c"main";
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vs).name(main),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(fs).name(main),
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0).polygon_mode(vk::PolygonMode::FILL);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth = vk::PipelineDepthStencilStateCreateInfo::default();
        let mask = draw.raster.color_mask;
        let mut write = vk::ColorComponentFlags::empty();
        for (bit, flag) in [(1, vk::ColorComponentFlags::R), (2, vk::ColorComponentFlags::G), (4, vk::ColorComponentFlags::B), (8, vk::ColorComponentFlags::A)] {
            if mask & bit != 0 {
                write |= flag;
            }
        }
        let mut attachment = vk::PipelineColorBlendAttachmentState::default().color_write_mask(write);
        if let Some([eq_rgb, eq_a, src_rgb, dst_rgb, src_a, dst_a]) = draw.raster.blend {
            let op = |e: u32| vk::BlendOp::from_raw(e.min(4) as i32);
            let factor = |f: u32| vk::BlendFactor::from_raw(f.min(14) as i32);
            attachment = attachment
                .blend_enable(true)
                .color_blend_op(op(eq_rgb))
                .alpha_blend_op(op(eq_a))
                .src_color_blend_factor(factor(src_rgb))
                .dst_color_blend_factor(factor(dst_rgb))
                .src_alpha_blend_factor(factor(src_a))
                .dst_alpha_blend_factor(factor(dst_a));
        }
        let attachments = [attachment];
        let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let dynamic_states = [
            vk::DynamicState::VIEWPORT,
            vk::DynamicState::SCISSOR,
            vk::DynamicState::CULL_MODE,
            vk::DynamicState::FRONT_FACE,
            vk::DynamicState::DEPTH_TEST_ENABLE,
            vk::DynamicState::DEPTH_WRITE_ENABLE,
            vk::DynamicState::DEPTH_COMPARE_OP,
            vk::DynamicState::STENCIL_TEST_ENABLE,
            vk::DynamicState::STENCIL_OP,
            vk::DynamicState::STENCIL_COMPARE_MASK,
            vk::DynamicState::STENCIL_WRITE_MASK,
            vk::DynamicState::STENCIL_REFERENCE,
            vk::DynamicState::BLEND_CONSTANTS,
        ];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
        let formats = [COLOR];
        let mut rendering = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&formats)
            .depth_attachment_format(DEPTH)
            .stencil_attachment_format(DEPTH);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&multisample)
            .depth_stencil_state(&depth)
            .color_blend_state(&blend)
            .dynamic_state(&dynamic)
            .layout(self.layout)
            .push_next(&mut rendering);
        self.device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).ok().map(|p| p[0])
    }

    fn sampler(&mut self, texture: &Texture) -> vk::Sampler {
        let key = (texture.mag_linear as u32) | ((texture.min_linear as u32) << 1) | (texture.wrap_s << 4) | (texture.wrap_t << 8);
        if let Some(&s) = self.samplers.get(&key) {
            return s;
        }
        let wrap = |w: u32| match w {
            0 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
            1 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
            3 => vk::SamplerAddressMode::MIRRORED_REPEAT,
            _ => vk::SamplerAddressMode::REPEAT,
        };
        let filter = |l: bool| if l { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(filter(texture.mag_linear))
            .min_filter(filter(texture.min_linear))
            .address_mode_u(wrap(texture.wrap_s))
            .address_mode_v(wrap(texture.wrap_t))
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK)
            .max_lod(0.0);
        let sampler = unsafe { self.device.create_sampler(&info, None) }.unwrap_or_default();
        self.samplers.insert(key, sampler);
        sampler
    }

    unsafe fn run_pass(&mut self, guest: &dyn Guest, draws: &[Draw]) -> Result<(), String> {
        let pass_began = std::time::Instant::now();
        let target: Target = draws[0].target;
        let (w, h) = (target.width, target.height);
        let color_bytes = (w * h * 4) as u64;
        if color_bytes > READBACK_BYTES {
            return Err(format!("target {w}x{h} too large"));
        }
        // pipelines first (they may compile)
        let pipelines: Vec<Option<vk::Pipeline>> = draws.iter().map(|d| self.pipeline(d)).collect();
        let samplers: Vec<[vk::Sampler; 3]> = draws
            .iter()
            .map(|d| {
                let mut s = [vk::Sampler::null(); 3];
                for unit in 0..3 {
                    s[unit] = match &d.textures[unit] {
                        Some(t) => self.sampler(t),
                        None => self.sampler(&Texture {
                            address: 0,
                            format: 0,
                            width: 1,
                            height: 1,
                            hash: 0,
                            rgba: Default::default(),
                            mag_linear: false,
                            min_linear: false,
                            wrap_s: 0,
                            wrap_t: 0,
                        }),
                    };
                }
                s
            })
            .collect();
        let device = self.device.clone();
        let cmd = self.cmd;
        self.begin()?;
        // the colour target: guest memory -> staging -> image
        let color = make_image(&device, &self.memory_types, w, h, COLOR, vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC, vk::ImageAspectFlags::COLOR)?;
        let bpp = tex::color_buffer_bpp(target.color_format);
        let mut guest_color = vec![0u8; (w * h * bpp) as usize];
        guest.read(target.color, &mut guest_color);
        let rgba = tex::decode_color_buffer(target.color_format, w, h, &guest_color);
        std::ptr::copy_nonoverlapping(rgba.as_ptr(), self.staging.ptr, rgba.len());
        let mut staging_used = rgba.len() as u64;
        barrier(&device, cmd, color.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
        copy_to_image(&device, cmd, self.staging.buffer, 0, color.image, w, h, vk::ImageAspectFlags::COLOR);
        barrier(&device, cmd, color.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        // the depth target
        let depth_key = (target.depth, w, h);
        if !self.depths.contains_key(&depth_key) {
            let image = make_image(&device, &self.memory_types, w, h, DEPTH, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL)?;
            let fill = self.fills.iter().rev().find(|&&(s, e, _)| target.depth >= s && target.depth < e);
            let clear = fill.map_or((0.0, 0), |&(_, _, v)| ((v & 0xFF_FFFF) as f32 / 16_777_215.0, v >> 24));
            self.depths.insert(depth_key, DepthTarget { image, initialized: false, clear: Some(clear) });
        }
        let depth = self.depths.get_mut(&depth_key).unwrap();
        let depth_view = depth.image.view;
        let depth_clear = depth.clear.take();
        let ds = vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL;
        if !depth.initialized {
            barrier(&device, cmd, depth.image.image, ds, vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
            depth.initialized = true;
        }
        // textures: decoded RGBA -> staging -> images, kept across passes per content (3DS-W5c:
        // every pass re-created and re-uploaded every texture it sampled)
        let transient: Vec<Image> = Vec::new();
        let mut views: Vec<[vk::ImageView; 3]> = Vec::new();
        let pass_number = self.passes;
        for d in draws {
            let mut v = [self.dummy.view; 3];
            for unit in 0..3 {
                let Some(t) = &d.textures[unit] else { continue };
                let key = (t.address, t.format, t.width, t.height, t.hash);
                if let Some((image, used)) = self.images.get_mut(&key) {
                    *used = pass_number;
                    v[unit] = image.view;
                    continue;
                }
                let bytes = t.rgba.len() as u64;
                if staging_used + bytes > STAGING_BYTES {
                    continue;
                }
                let image = make_image(&device, &self.memory_types, t.width, t.height, COLOR, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST, vk::ImageAspectFlags::COLOR)?;
                std::ptr::copy_nonoverlapping(t.rgba.as_ptr(), self.staging.ptr.add(staging_used as usize), t.rgba.len());
                barrier(&device, cmd, image.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                copy_to_image(&device, cmd, self.staging.buffer, staging_used, image.image, t.width, t.height, vk::ImageAspectFlags::COLOR);
                barrier(&device, cmd, image.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                staging_used = (staging_used + bytes).next_multiple_of(16);
                v[unit] = image.view;
                self.images.insert(key, (image, pass_number));
            }
            views.push(v);
        }
        // the data buffer: the lookup tables (each distinct one once a pass), then per draw
        // vertices, uniforms, fragment constants (with the tables' offsets patched in)
        let mut used = 0u64;
        let mut table_at: HashMap<*const Vec<[f32; 4]>, u32> = HashMap::new();
        for d in draws {
            for (_, table) in &d.tables {
                let key = std::sync::Arc::as_ptr(table);
                let bytes = (table.len() * 16) as u64;
                if table_at.contains_key(&key) || used + bytes > DATA_BYTES / 4 {
                    continue;
                }
                std::ptr::copy_nonoverlapping(table.as_ptr() as *const u8, self.data.ptr.add(used as usize), bytes as usize);
                table_at.insert(key, (used / 16) as u32);
                used += bytes;
            }
        }
        let mut offsets = Vec::new();
        for d in draws {
            let need = ((d.vertices.len() + d.uniforms.len() + d.frag.len()) * 16) as u64;
            if used + need > DATA_BYTES {
                offsets.push(None);
                continue;
            }
            let base = (used / 16) as u32;
            let mut at = used as usize;
            for block in [&d.vertices, &d.uniforms, &d.frag] {
                std::ptr::copy_nonoverlapping(block.as_ptr() as *const u8, self.data.ptr.add(at), block.len() * 16);
                at += block.len() * 16;
            }
            let frag_at = at - d.frag.len() * 16;
            for (id, table) in &d.tables {
                if let Some(&offset) = table_at.get(&std::sync::Arc::as_ptr(table)) {
                    let slot = frag_at + (shader::FRAG_LUTS as usize * 4 + *id as usize) * 4;
                    std::ptr::copy_nonoverlapping((offset as f32).to_le_bytes().as_ptr(), self.data.ptr.add(slot), 4);
                }
            }
            offsets.push(Some([base, base + d.vertices.len() as u32, base + (d.vertices.len() + d.uniforms.len()) as u32, 0]));
            used = at as u64;
        }
        // descriptor sets
        device.reset_descriptor_pool(self.descriptors, vk::DescriptorPoolResetFlags::empty()).map_err(vkerr("pool reset"))?;
        let layouts = vec![self.set_layout; draws.len()];
        let sets = device
            .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.descriptors).set_layouts(&layouts))
            .map_err(vkerr("sets"))?;
        let buffer_info = [vk::DescriptorBufferInfo { buffer: self.data.buffer, offset: 0, range: DATA_BYTES }];
        for (i, set) in sets.iter().enumerate() {
            let images: Vec<[vk::DescriptorImageInfo; 1]> = (0..3)
                .map(|u| [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: views[i][u], image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }])
                .collect();
            let sampler_infos: Vec<[vk::DescriptorImageInfo; 1]> = (0..3)
                .map(|u| [vk::DescriptorImageInfo { sampler: samplers[i][u], image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }])
                .collect();
            let mut writes = vec![vk::WriteDescriptorSet::default()
                .dst_set(*set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&buffer_info)];
            for u in 0..3 {
                writes.push(vk::WriteDescriptorSet::default().dst_set(*set).dst_binding(1 + u as u32).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&images[u]));
                writes.push(vk::WriteDescriptorSet::default().dst_set(*set).dst_binding(4 + u as u32).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&sampler_infos[u]));
            }
            device.update_descriptor_sets(&writes, &[]);
        }
        // render
        let color_attachment = [vk::RenderingAttachmentInfo::default()
            .image_view(color.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE)];
        let mut depth_attachment = vk::RenderingAttachmentInfo::default()
            .image_view(depth_view)
            .image_layout(vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE);
        if let Some((d, s)) = depth_clear {
            depth_attachment = depth_attachment
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: d, stencil: s } });
        }
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: w, height: h } };
        let rendering = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&color_attachment)
            .depth_attachment(&depth_attachment)
            .stencil_attachment(&depth_attachment);
        device.cmd_begin_rendering(cmd, &rendering);
        for (i, d) in draws.iter().enumerate() {
            let (Some(pipeline), Some(offsets)) = (pipelines[i], offsets[i]) else { continue };
            device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
            device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[sets[i]], &[]);
            let push: Vec<u8> = offsets.iter().flat_map(|v| v.to_le_bytes()).collect();
            device.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, &push);
            let r = &d.raster;
            let [vx, vy, vw, vh] = r.viewport;
            device.cmd_set_viewport(cmd, 0, &[vk::Viewport { x: vx, y: h as f32 - vy - vh, width: vw.max(1.0), height: vh.max(1.0), min_depth: 0.0, max_depth: 1.0 }]);
            let scissor = match r.scissor {
                Some([x0, y0, x1, y1]) => {
                    let (x1, y1) = (x1.min(w - 1), y1.min(h - 1));
                    let (x0, y0) = (x0.min(x1), y0.min(y1));
                    vk::Rect2D { offset: vk::Offset2D { x: x0 as i32, y: (h - 1 - y1) as i32 }, extent: vk::Extent2D { width: x1 - x0 + 1, height: y1 - y0 + 1 } }
                }
                None => area,
            };
            device.cmd_set_scissor(cmd, 0, &[scissor]);
            device.cmd_set_front_face(cmd, vk::FrontFace::COUNTER_CLOCKWISE);
            device.cmd_set_cull_mode(cmd, match r.cull {
                1 => vk::CullModeFlags::BACK,
                2 => vk::CullModeFlags::FRONT,
                _ => vk::CullModeFlags::NONE,
            });
            let compare = |f: u32| match f & 7 {
                0 => vk::CompareOp::NEVER,
                1 => vk::CompareOp::ALWAYS,
                2 => vk::CompareOp::EQUAL,
                3 => vk::CompareOp::NOT_EQUAL,
                4 => vk::CompareOp::LESS,
                5 => vk::CompareOp::LESS_OR_EQUAL,
                6 => vk::CompareOp::GREATER,
                _ => vk::CompareOp::GREATER_OR_EQUAL,
            };
            let depth_on = r.depth_test.is_some() || r.depth_write;
            device.cmd_set_depth_test_enable(cmd, depth_on);
            device.cmd_set_depth_write_enable(cmd, r.depth_write);
            device.cmd_set_depth_compare_op(cmd, r.depth_test.map_or(vk::CompareOp::ALWAYS, compare));
            let face = vk::StencilFaceFlags::FRONT_AND_BACK;
            match r.stencil {
                Some([func, reference, input, write, fail, zfail, zpass]) => {
                    let op = |o: u32| vk::StencilOp::from_raw(o.min(7) as i32);
                    device.cmd_set_stencil_test_enable(cmd, true);
                    device.cmd_set_stencil_op(cmd, face, op(fail), op(zpass), op(zfail), compare(func));
                    device.cmd_set_stencil_compare_mask(cmd, face, input);
                    device.cmd_set_stencil_write_mask(cmd, face, write);
                    device.cmd_set_stencil_reference(cmd, face, reference);
                }
                None => {
                    device.cmd_set_stencil_test_enable(cmd, false);
                    device.cmd_set_stencil_op(cmd, face, vk::StencilOp::KEEP, vk::StencilOp::KEEP, vk::StencilOp::KEEP, vk::CompareOp::ALWAYS);
                    device.cmd_set_stencil_compare_mask(cmd, face, 0xFF);
                    device.cmd_set_stencil_write_mask(cmd, face, 0);
                    device.cmd_set_stencil_reference(cmd, face, 0);
                }
            }
            device.cmd_set_blend_constants(cmd, &r.blend_color);
            device.cmd_draw(cmd, (d.vertices.len() / 16) as u32, 1, 0, 0);
            self.draws += 1;
        }
        device.cmd_end_rendering(cmd);
        // read back
        barrier(&device, cmd, color.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
            .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
        device.cmd_copy_image_to_buffer(cmd, color.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, self.readback.buffer, &[region]);
        let recorded = pass_began.elapsed();
        let result = self.submit();
        let waited = pass_began.elapsed();
        if result.is_ok() {
            // one sequential copy out of the mapped memory, then the per-pixel encode on host memory
            let out = std::slice::from_raw_parts(self.readback.ptr, color_bytes as usize).to_vec();
            let mut encoded = guest_color;
            tex::encode_color_buffer(target.color_format, w, h, &out, &mut encoded);
            guest.write(target.color, &encoded);
            self.passes += 1;
        }
        // 3DS-W5b: where a slow pass's time goes (bounded)
        let total = pass_began.elapsed();
        if total.as_millis() >= 10 && self.slow.len() < 40 {
            self.slow.push(format!(
                "gpu3ds pass {w}x{h}, {} draws: {} ms (record {} ms, submit+wait {} ms, read back {} ms)",
                draws.len(),
                total.as_millis(),
                recorded.as_millis(),
                (waited - recorded).as_millis(),
                (total - waited).as_millis()
            ));
        }
        destroy_image(&device, color);
        for image in transient {
            destroy_image(&device, image);
        }
        // the texture images no pass used for a while go when there are many (the pass waited, so
        // none is in flight)
        if self.images.len() > TEXTURE_IMAGES {
            let keep_from = pass_number.saturating_sub(TEXTURE_IDLE_PASSES);
            let stale: Vec<_> = self.images.iter().filter(|(_, (_, used))| *used < keep_from).map(|(k, _)| *k).collect();
            for key in stale {
                if let Some((image, _)) = self.images.remove(&key) {
                    destroy_image(&device, image);
                }
            }
        }
        result
    }
}

impl Drop for Vk {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            for (_, d) in self.depths.drain() {
                destroy_image(&self.device, d.image);
            }
            for (_, (image, _)) in self.images.drain() {
                destroy_image(&self.device, image);
            }
            for (_, p) in self.pipelines.drain() {
                self.device.destroy_pipeline(p, None);
            }
            for (_, m) in self.modules.drain() {
                self.device.destroy_shader_module(m, None);
            }
            for (_, s) in self.samplers.drain() {
                self.device.destroy_sampler(s, None);
            }
            let dummy = std::mem::replace(&mut self.dummy, Image { image: vk::Image::null(), memory: vk::DeviceMemory::null(), view: vk::ImageView::null() });
            destroy_image(&self.device, dummy);
            for b in [&self.data, &self.staging, &self.readback] {
                self.device.destroy_buffer(b.buffer, None);
                self.device.free_memory(b.memory, None);
            }
            self.device.destroy_descriptor_pool(self.descriptors, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_descriptor_set_layout(self.set_layout, None);
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

fn memory_type(props: &vk::PhysicalDeviceMemoryProperties, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
    (0..props.memory_type_count).find(|&i| bits & (1 << i) != 0 && props.memory_types[i as usize].property_flags.contains(want))
}

unsafe fn make_buffer(device: &ash::Device, props: &vk::PhysicalDeviceMemoryProperties, size: u64, usage: vk::BufferUsageFlags) -> Result<Buffer, String> {
    let buffer = device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None).map_err(vkerr("buffer"))?;
    let req = device.get_buffer_memory_requirements(buffer);
    let host = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    // 3DS-W5b: a buffer the CPU reads back (the colour read-back) wants cached host memory:
    // reading the uncached type took 55-60 ms per 240x400 pass, every pass held the guest thread
    let cached = usage.contains(vk::BufferUsageFlags::TRANSFER_DST)
        .then(|| memory_type(props, req.memory_type_bits, host | vk::MemoryPropertyFlags::HOST_CACHED))
        .flatten();
    let index = cached.or_else(|| memory_type(props, req.memory_type_bits, host)).ok_or("no host-visible memory")?;
    let memory = device
        .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(index), None)
        .map_err(vkerr("buffer memory"))?;
    device.bind_buffer_memory(buffer, memory, 0).map_err(vkerr("bind buffer"))?;
    let ptr = device.map_memory(memory, 0, size, vk::MemoryMapFlags::empty()).map_err(vkerr("map"))? as *mut u8;
    Ok(Buffer { buffer, memory, ptr })
}

unsafe fn make_image(
    device: &ash::Device,
    props: &vk::PhysicalDeviceMemoryProperties,
    width: u32,
    height: u32,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
    aspect: vk::ImageAspectFlags,
) -> Result<Image, String> {
    let image = device
        .create_image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D { width, height, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(usage),
            None,
        )
        .map_err(vkerr("image"))?;
    let req = device.get_image_memory_requirements(image);
    let index = memory_type(props, req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).ok_or("no device memory")?;
    let memory = device
        .allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(index), None)
        .map_err(vkerr("image memory"))?;
    device.bind_image_memory(image, memory, 0).map_err(vkerr("bind image"))?;
    let view = device
        .create_image_view(
            &vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .subresource_range(vk::ImageSubresourceRange { aspect_mask: aspect, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }),
            None,
        )
        .map_err(vkerr("view"))?;
    Ok(Image { image, memory, view })
}

unsafe fn destroy_image(device: &ash::Device, image: Image) {
    device.destroy_image_view(image.view, None);
    device.destroy_image(image.image, None);
    device.free_memory(image.memory, None);
}

unsafe fn barrier(device: &ash::Device, cmd: vk::CommandBuffer, image: vk::Image, aspect: vk::ImageAspectFlags, from: vk::ImageLayout, to: vk::ImageLayout) {
    let b = vk::ImageMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
        .old_layout(from)
        .new_layout(to)
        .image(image)
        .subresource_range(vk::ImageSubresourceRange { aspect_mask: aspect, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 });
    let barriers = [b];
    device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(&barriers));
}

#[allow(clippy::too_many_arguments)]
unsafe fn copy_to_image(device: &ash::Device, cmd: vk::CommandBuffer, buffer: vk::Buffer, offset: u64, image: vk::Image, width: u32, height: u32, aspect: vk::ImageAspectFlags) {
    let region = vk::BufferImageCopy::default()
        .buffer_offset(offset)
        .image_subresource(vk::ImageSubresourceLayers { aspect_mask: aspect, mip_level: 0, base_array_layer: 0, layer_count: 1 })
        .image_extent(vk::Extent3D { width, height, depth: 1 });
    device.cmd_copy_buffer_to_image(cmd, buffer, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);
}
