//! The native Vulkan executor: Vulkan 1.3 with dynamic rendering and the core dynamic states. A
//! pass is a run of draws into one colour/depth address pair.
//!
//! 3DS-W5d: colour targets are GPU-resident. Each is a host image kept across passes and command
//! lists (`resident.rs` tracks which guest range it owns and whether the GPU or guest memory holds
//! the newer bytes). A pass uploads guest memory only when the guest wrote the range since the last
//! sync, clears when a fill covered it, and otherwise loads the image; it never reads back. Passes
//! are recorded into a batch (one of two slots: command buffer, fence, descriptor pool, and its half
//! of the data and staging buffers), submitted at the end of a command list without waiting. A
//! read-back (`flush_target`: copy, submit, wait, encode into guest memory) runs only when the
//! guest needs the bytes: a transfer/copy/DMA reading or partly overwriting the range, a texture
//! sampled from it, the LCD scan-out, a cache invalidate, another target drawn over it. Depth lives
//! in a host image per address, cleared by the memory fills that cover it.
//!
//! The device: `NXGFX_GPU=<index>` (the graphics crate's variable), else the first discrete GPU.

use crate::gx::{Draw, Target, Texture};
use crate::resident::{self, Start, Table};
use crate::shader::{self, pica, tev, transfer};
use crate::{tex, Guest};
use ash::vk;
use std::collections::HashMap;
use std::ffi::CStr;
use std::time::Instant;

const DATA_BYTES: u64 = 64 << 20;
const STAGING_BYTES: u64 = 64 << 20;
const READBACK_BYTES: u64 = 8 << 20;
/// each batch slot owns this share of the data and staging buffers
/// (3DS-W5d: with two, every third command list waited for the GPU to finish the first; Sonic
/// submits ~700 lists a second)
const SLOTS: usize = 4;
const SLOT_SETS: u32 = 4096;
const COLOR: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT_S8_UINT;
/// texture images kept across passes before the idle ones are dropped
const TEXTURE_IMAGES: usize = 768;
/// a texture image no pass used for this many passes is idle
const TEXTURE_IDLE_PASSES: u64 = 240;
/// resident colour targets kept before the least recently used one is read back and dropped
const TARGETS: usize = 24;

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

/// a resident colour target's host image
struct ColorImage {
    image: Image,
    /// in COLOR_ATTACHMENT_OPTIMAL (it was laid out once)
    initialized: bool,
    last_pass: u64,
}

/// a batch slot
struct Slot {
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    descriptors: vk::DescriptorPool,
    /// submitted, its fence not waited yet
    pending: bool,
    /// descriptor sets by (views, samplers) for this batch (3DS-W5d: a set per draw cost an
    /// allocate + 7 writes; most draws repeat their textures)
    sets: HashMap<([vk::ImageView; 3], [vk::Sampler; 3]), vk::DescriptorSet>,
    sets_used: u32,
}

/// what the executor did (cumulative; the front end's feed prints the per-second differences)
#[derive(Clone, Copy, Debug, Default)]
pub struct Profile {
    pub passes: u64,
    pub draws: u64,
    pub submits: u64,
    pub waits: u64,
    pub uploads: u64,
    pub clears: u64,
    pub keeps: u64,
    pub readbacks: u64,
    pub readback_bytes: u64,
    pub record_us: u64,
    pub wait_us: u64,
    pub readback_us: u64,
    pub upload_us: u64,
    pub pipeline_us: u64,
    pub sets_written: u64,
    pub sets_reused: u64,
    /// display transfers the GPU copy engine ran (3DS-W5e)
    pub gpu_transfers: u64,
    /// draws drawn with CPU vertices while their pipeline built on the worker (3DS-W5e)
    pub cpu_vertex_draws: u64,
    /// read-backs by why: transfer/copy input, DMA, texture, LCD, cache, fill/write merge, alias,
    /// eviction
    pub why: [u64; 8],
}

pub const WHY: [&str; 8] = ["transfer", "dma", "texture", "lcd", "cache", "write", "alias", "evict"];
pub const WHY_TRANSFER: usize = 0;
pub const WHY_DMA: usize = 1;
pub const WHY_TEXTURE: usize = 2;
pub const WHY_LCD: usize = 3;
pub const WHY_CACHE: usize = 4;
pub const WHY_WRITE: usize = 5;
const WHY_ALIAS: usize = 6;
const WHY_EVICT: usize = 7;

pub struct Vk {
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    pool: vk::CommandPool,
    slots: Vec<Slot>,
    /// the slot being recorded, and whether it is open
    slot: usize,
    recording: bool,
    data_used: u64,
    staging_used: u64,
    memory_types: vk::PhysicalDeviceMemoryProperties,
    data: Buffer,
    staging: Buffer,
    readback: Buffer,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    /// the PPF copy engine on the GPU (3DS-W5e, `shader::transfer`): its set layout, pipeline
    /// layout and pipeline (null when it did not build: the CPU path then does all transfers)
    copy_set_layout: vk::DescriptorSetLayout,
    copy_layout: vk::PipelineLayout,
    copy_pipeline: vk::Pipeline,
    copy_sampler: vk::Sampler,
    modules: HashMap<u64, vk::ShaderModule>,
    pipelines: HashMap<u64, vk::Pipeline>,
    /// 3DS-W5e: pipelines of switch-form vertex programs (1.2-1.5 s in the driver when cold)
    /// build on a worker; their draws use the stand-in meanwhile (`stand_in`)
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    compiled: std::sync::mpsc::Receiver<Done>,
    worker: Option<std::thread::JoinHandle<()>>,
    compiling: std::collections::HashSet<u64>,
    samplers: HashMap<u32, vk::Sampler>,
    dummy: Image,
    depths: HashMap<(u32, u32, u32), DepthTarget>,
    colors: HashMap<resident::Key, ColorImage>,
    /// which guest ranges the colour images own
    pub table: Table,
    /// sampled textures by (address, format, width, height, content hash), with the pass that
    /// last used each
    images: HashMap<(u32, u32, u32, u32, u64), (Image, u64)>,
    /// memory fills seen before their depth target existed: (start, end, value)
    fills: Vec<(u32, u32, u32)>,
    pass: Vec<Draw>,
    /// the command list being run (resident targets check guest bytes once a list)
    pub list: u64,
    pub name: String,
    pub passes: u64,
    pub draws: u64,
    pub profile: Profile,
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

fn us(since: Instant) -> u64 {
    since.elapsed().as_micros() as u64
}

fn key_of(t: &Target) -> resident::Key {
    (t.color, t.color_format, t.width, t.height)
}

impl Vk {
    pub fn new() -> Result<Vk, String> {
        unsafe { Self::create() }
    }

    /// The Vulkan loader, the engine's search (`graphics/vk/device.rs vulkan_entry`): `NXGFX_VULKAN_LIB`
    /// names it, then the dyld search, then the well-known paths — a shell's dyld search can miss
    /// /usr/local/lib (the M5's doctor refused while the game loaded the loader from there).
    fn vulkan_entry() -> Result<ash::Entry, String> {
        if let Ok(p) = std::env::var("NXGFX_VULKAN_LIB") {
            if !p.trim().is_empty() {
                // SAFETY: the loader is kept for the process's lifetime
                return unsafe { ash::Entry::load_from(p.trim()) }
                    .map_err(|e| format!("Vulkan loader (NXGFX_VULKAN_LIB={p}): {e}"));
            }
        }
        // SAFETY: as above
        if let Ok(entry) = unsafe { ash::Entry::load() } {
            return Ok(entry);
        }
        for p in ["/usr/local/lib/libvulkan.dylib", "/opt/homebrew/lib/libvulkan.dylib"] {
            // SAFETY: as above
            if let Ok(entry) = unsafe { ash::Entry::load_from(std::path::Path::new(p)) } {
                return Ok(entry);
            }
        }
        unsafe { ash::Entry::load() }.map_err(|e| format!("Vulkan loader: {e}"))
    }

    unsafe fn create() -> Result<Vk, String> {
        // the loader: the same search the other lanes use (NXGFX_VULKAN_LIB, the dyld search, then the
        // well-known paths — a shell's dyld search can miss /usr/local/lib, docs/43 R19)
        let entry = match Self::vulkan_entry() {
            Ok(e) => e,
            Err(e) => return Err(format!("vulkan loader: {e}")),
        };
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        // MoltenVK is a portability driver: without VK_KHR_portability_enumeration the loader hides it and
        // the instance finds no driver (the Switch lane's device.rs arms the same flag, docs/43 R19)
        let mut exts: Vec<*const std::ffi::c_char> = Vec::new();
        #[cfg(target_os = "macos")]
        exts.push(ash::khr::portability_enumeration::NAME.as_ptr());
        let mut ci = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&exts);
        #[cfg(target_os = "macos")]
        {
            ci = ci.flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
        }
        let instance = entry
            .create_instance(&ci, None)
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
        // no discrete GPU and nothing named: the first Vulkan 1.3 device (Apple silicon's integrated GPU,
        // the only one a Mac has — the Switch lane's device.rs scores the same way)
        let (physical, name) = chosen.or_else(|| {
            devices.iter().enumerate().find(|(_, &p)| {
                instance.get_physical_device_properties(p).api_version >= vk::API_VERSION_1_3
            }).map(|(i, &p)| {
                let props = instance.get_physical_device_properties(p);
                let name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy().into_owned();
                (p, format!("{name} (device {i})"))
            })
        }).ok_or("no Vulkan 1.3 device")?;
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
        let cmds = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(SLOTS as u32),
            )
            .map_err(vkerr("command buffer"))?;
        let memory_types = instance.get_physical_device_memory_properties(physical);
        let data = make_buffer(&device, &memory_types, DATA_BYTES, vk::BufferUsageFlags::STORAGE_BUFFER)?;
        let staging = make_buffer(&device, &memory_types, STAGING_BYTES, vk::BufferUsageFlags::TRANSFER_SRC)?;
        let readback = make_buffer(&device, &memory_types, READBACK_BYTES, vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::STORAGE_BUFFER)?;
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
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: SLOT_SETS },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: 3 * SLOT_SETS },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 3 * SLOT_SETS },
        ];
        let mut slots = Vec::new();
        for cmd in cmds {
            let fence = device.create_fence(&vk::FenceCreateInfo::default(), None).map_err(vkerr("fence"))?;
            let descriptors = device
                .create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(SLOT_SETS).pool_sizes(&sizes), None)
                .map_err(vkerr("descriptor pool"))?;
            slots.push(Slot { cmd, fence, descriptors, pending: false, sets: HashMap::new(), sets_used: 0 });
        }
        let dummy = make_image(&device, &memory_types, 1, 1, COLOR, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST, vk::ImageAspectFlags::COLOR)?;
        let (copy_set_layout, copy_layout, copy_pipeline, copy_sampler) = copy_engine(&device)?;
        let copy_missing = copy_pipeline == vk::Pipeline::null();
        let (jobs, job_rx) = std::sync::mpsc::channel::<Job>();
        let (done_tx, compiled) = std::sync::mpsc::channel::<Done>();
        let worker_device = device.clone();
        let worker = std::thread::Builder::new()
            .name("gpu3ds pipelines".to_owned())
            .spawn(move || pipeline_worker(worker_device, layout, job_rx, done_tx))
            .ok();
        let mut vk = Vk {
            _entry: entry,
            instance,
            device,
            queue,
            pool,
            slots,
            slot: 0,
            recording: false,
            data_used: 0,
            staging_used: 0,
            memory_types,
            data,
            staging,
            readback,
            set_layout,
            layout,
            copy_set_layout,
            copy_layout,
            copy_pipeline,
            copy_sampler,
            modules: HashMap::new(),
            pipelines: HashMap::new(),
            jobs: worker.is_some().then_some(jobs),
            compiled,
            worker,
            compiling: Default::default(),
            samplers: HashMap::new(),
            dummy,
            depths: HashMap::new(),
            colors: HashMap::new(),
            table: Table::default(),
            images: HashMap::new(),
            fills: Vec::new(),
            pass: Vec::new(),
            list: 0,
            name,
            passes: 0,
            draws: 0,
            profile: Profile::default(),
            shader_errors: Vec::new(),
            slow: Vec::new(),
            slow_pipelines: Vec::new(),
        };
        if copy_missing {
            vk.shader_errors.push("the GPU copy engine did not build: transfers run on the CPU".to_owned());
        }
        // the dummy texture: one transparent black texel, shader-readable
        vk.begin()?;
        let (cmd, dummy_image) = (vk.cmd(), vk.dummy.image);
        barrier(&vk.device, cmd, dummy_image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        vk.submit(true)?;
        Ok(vk)
    }

    fn cmd(&self) -> vk::CommandBuffer {
        self.slots[self.slot].cmd
    }

    /// the slot's share of a buffer: (base, size)
    fn share(total: u64, slot: usize) -> (u64, u64) {
        let size = total / SLOTS as u64;
        (size * slot as u64, size)
    }

    /// opens the current slot's batch (waiting for its previous submission first)
    unsafe fn begin(&mut self) -> Result<(), String> {
        if self.recording {
            return Ok(());
        }
        let device = self.device.clone();
        let slot = &mut self.slots[self.slot];
        if slot.pending {
            let t = Instant::now();
            device.wait_for_fences(&[slot.fence], true, 10_000_000_000).map_err(vkerr("wait"))?;
            device.reset_fences(&[slot.fence]).map_err(vkerr("reset fence"))?;
            slot.pending = false;
            self.profile.waits += 1;
            self.profile.wait_us += us(t);
        }
        device.reset_descriptor_pool(slot.descriptors, vk::DescriptorPoolResetFlags::empty()).map_err(vkerr("pool reset"))?;
        slot.sets.clear();
        slot.sets_used = 0;
        device.reset_command_buffer(slot.cmd, vk::CommandBufferResetFlags::empty()).map_err(vkerr("reset"))?;
        device
            .begin_command_buffer(slot.cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))
            .map_err(vkerr("begin"))?;
        self.data_used = 0;
        self.staging_used = 0;
        self.recording = true;
        Ok(())
    }

    /// submits the open batch; `wait`: and waits for it (and with it everything before it)
    unsafe fn submit(&mut self, wait: bool) -> Result<(), String> {
        if !self.recording {
            if wait {
                self.wait_all()?;
            }
            return Ok(());
        }
        let slot = &mut self.slots[self.slot];
        self.device.end_command_buffer(slot.cmd).map_err(vkerr("end"))?;
        let cmds = [slot.cmd];
        self.device
            .queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], slot.fence)
            .map_err(vkerr("submit"))?;
        slot.pending = true;
        self.recording = false;
        self.profile.submits += 1;
        if wait {
            self.wait_all()?;
        } else {
            self.slot = (self.slot + 1) % SLOTS;
        }
        Ok(())
    }

    /// waits for every submitted batch (fence signals cover the work submitted before them)
    unsafe fn wait_all(&mut self) -> Result<(), String> {
        let t = Instant::now();
        let mut waited = false;
        for slot in self.slots.iter_mut().filter(|s| s.pending) {
            self.device.wait_for_fences(&[slot.fence], true, 10_000_000_000).map_err(vkerr("wait"))?;
            self.device.reset_fences(&[slot.fence]).map_err(vkerr("reset fence"))?;
            slot.pending = false;
            waited = true;
        }
        if waited {
            self.profile.waits += 1;
            self.profile.wait_us += us(t);
        }
        self.evict_textures();
        Ok(())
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

    /// a memory fill (already written to guest memory): a depth target it covers is cleared to the
    /// fill value; a colour target it covers whole clears at its next pass, one it covers in part
    /// was read back before the fill (`sync_partial`) and is now stale
    pub fn note_fill(&mut self, guest: &dyn Guest, start: u32, end: u32, value: u32) {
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
        self.table.filled(start, end, |key| uniform_color(guest, key));
    }

    /// ends the current pass (records it into the batch; nothing is read back)
    pub fn flush(&mut self, guest: &dyn Guest) {
        if self.pass.is_empty() {
            return;
        }
        let mut draws = std::mem::take(&mut self.pass);
        if let Err(e) = unsafe { self.run_pass(guest, &mut draws) } {
            self.shader_errors.push(format!("pass: {e}"));
        }
    }

    /// the end of a command list: the pass is recorded and the batch submitted, not waited for
    pub fn end_list(&mut self, guest: &dyn Guest) {
        self.flush(guest);
        if let Err(e) = unsafe { self.submit(false) } {
            self.shader_errors.push(format!("submit: {e}"));
        }
    }

    /// the guest is about to read [start, end): the resident targets there with newer bytes are
    /// read back into guest memory first
    pub fn sync_read(&mut self, guest: &dyn Guest, start: u32, end: u32, why: usize) {
        if self.pass.first().is_some_and(|d| {
            let (s, e) = Table::range(key_of(&d.target), tex::color_buffer_bpp(d.target.color_format));
            s < end && start < e
        }) {
            self.flush(guest);
        }
        for key in self.table.dirty_in(start, end, None) {
            self.flush_target(guest, key, why);
        }
    }

    /// a fill over [start, end) is about to be written: targets it covers only in part are read
    /// back first (their other bytes must survive); whole ones are cleared by `note_fill`
    pub fn sync_partial(&mut self, guest: &dyn Guest, start: u32, end: u32) {
        self.flush(guest);
        for key in self.table.dirty_in(start, end, None) {
            let s = self.table.targets[&key];
            if !(start <= s.start && s.end <= end) {
                self.flush_target(guest, key, WHY_WRITE);
            }
        }
    }

    /// guest memory in [start, end) was written (a transfer, copy or DMA output): the targets
    /// there upload at their next pass
    pub fn written(&mut self, start: u32, end: u32) {
        self.table.written(start, end);
    }

    /// reads a resident target back into guest memory (submit + wait), when the GPU holds newer
    /// bytes than guest memory
    fn flush_target(&mut self, guest: &dyn Guest, key: resident::Key, why: usize) {
        if !self.table.targets.get(&key).is_some_and(|s| s.dirty) {
            return;
        }
        if let Err(e) = unsafe { self.read_back(guest, key, why) } {
            self.shader_errors.push(format!("read back: {e}"));
            // the bytes cannot come back: the guest's copy is the truth from here on
            self.table.written(key.0, key.0 + 1);
        }
    }

    unsafe fn read_back(&mut self, guest: &dyn Guest, key: resident::Key, why: usize) -> Result<(), String> {
        let (address, format, w, h) = key;
        let Some(color) = self.colors.get(&key) else { return Err("no image".into()) };
        let image = color.image.image;
        let began = Instant::now();
        // 3DS-W5e: the GPU encodes the image into the guest's tiled layout; the CPU only copies
        if let Some(params) = transfer::Params::encode(w, h, format).filter(|_| self.copy_pipeline != vk::Pipeline::null()) {
            let encoded = self.copy_on_gpu(key, &params)?;
            let waited = Instant::now();
            guest.write(address, &encoded);
            self.table.synced(key, resident::fast_hash(&encoded));
            let p = &mut self.profile;
            p.readbacks += 1;
            p.readback_bytes += encoded.len() as u64;
            p.readback_us += us(waited);
            p.why[why.min(7)] += 1;
            let total = began.elapsed();
            if total.as_millis() >= 10 && self.slow.len() < 40 {
                self.slow.push(format!("gpu3ds read back {w}x{h} at {address:#x} ({}): {} ms", WHY[why.min(7)], total.as_millis()));
            }
            return Ok(());
        }
        self.begin()?;
        let cmd = self.cmd();
        let device = self.device.clone();
        barrier(&device, cmd, image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL);
        let region = vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 })
            .image_extent(vk::Extent3D { width: w, height: h, depth: 1 });
        device.cmd_copy_image_to_buffer(cmd, image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, self.readback.buffer, &[region]);
        barrier(&device, cmd, image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        self.submit(true)?;
        let waited = Instant::now();
        let bytes = (w * h * 4) as usize;
        // one sequential copy out of the mapped memory, then the per-pixel encode on host memory
        let out = std::slice::from_raw_parts(self.readback.ptr, bytes).to_vec();
        let mut encoded = vec![0u8; (w * h * tex::color_buffer_bpp(format)) as usize];
        guest.read(address, &mut encoded);
        tex::encode_color_buffer(format, w, h, &out, &mut encoded);
        guest.write(address, &encoded);
        self.table.synced(key, resident::fast_hash(&encoded));
        let p = &mut self.profile;
        p.readbacks += 1;
        p.readback_bytes += encoded.len() as u64;
        p.readback_us += us(waited);
        p.why[why.min(7)] += 1;
        let total = began.elapsed();
        if total.as_millis() >= 10 && self.slow.len() < 40 {
            self.slow.push(format!("gpu3ds read back {w}x{h} at {address:#x} ({}): {} ms", WHY[why.min(7)], total.as_millis()));
        }
        Ok(())
    }

    /// runs the GPU copy engine over a resident target (`shader::transfer`): records the dispatch,
    /// submits, waits, and returns the output bytes (guest layout)
    unsafe fn copy_on_gpu(&mut self, key: resident::Key, params: &transfer::Params) -> Result<Vec<u8>, String> {
        if params.out_bytes as u64 > READBACK_BYTES {
            return Err(format!("copy of {} bytes too large", params.out_bytes));
        }
        let Some(color) = self.colors.get(&key) else { return Err("no image".into()) };
        if !color.initialized {
            return Err("image never drawn".into());
        }
        let (image, view) = (color.image.image, color.image.view);
        if self.recording && self.slots[self.slot].sets_used + 1 > SLOT_SETS {
            self.submit(false)?;
        }
        self.begin()?;
        let cmd = self.cmd();
        let device = self.device.clone();
        let slot = &mut self.slots[self.slot];
        let layouts = [self.copy_set_layout];
        let set = device
            .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(slot.descriptors).set_layouts(&layouts))
            .map_err(vkerr("copy set"))?[0];
        slot.sets_used += 1;
        let image_info = [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: view, image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }];
        let sampler_info = [vk::DescriptorImageInfo { sampler: self.copy_sampler, image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }];
        let buffer_info = [vk::DescriptorBufferInfo { buffer: self.readback.buffer, offset: 0, range: READBACK_BYTES }];
        let writes = [
            vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&image_info),
            vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&sampler_info),
            vk::WriteDescriptorSet::default().dst_set(set).dst_binding(2).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&buffer_info),
        ];
        device.update_descriptor_sets(&writes, &[]);
        barrier(&device, cmd, image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
        device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, self.copy_pipeline);
        device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::COMPUTE, self.copy_layout, 0, &[set], &[]);
        let push: Vec<u8> = params.words().iter().flat_map(|w| w.to_le_bytes()).collect();
        device.cmd_push_constants(cmd, self.copy_layout, vk::ShaderStageFlags::COMPUTE, 0, &push);
        device.cmd_dispatch(cmd, params.groups(), 1, 1);
        barrier(&device, cmd, image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
        let to_host = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
            .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().memory_barriers(&to_host));
        self.submit(true)?;
        Ok(std::slice::from_raw_parts(self.readback.ptr, params.out_bytes as usize).to_vec())
    }

    /// a display transfer run on the GPU when its input is one dirty resident target the copy
    /// engine can read exactly as the CPU path would (`transfer::Params::display_transfer`): the
    /// output bytes land in guest memory and the target stays dirty (no read-back, no CPU pixel
    /// loop). Returns false when the CPU path must run it.
    pub fn display_transfer_on_gpu(&mut self, guest: &dyn Guest, t: &crate::transfer::DisplayTransfer) -> bool {
        if self.copy_pipeline == vk::Pipeline::null() {
            return false;
        }
        self.flush(guest);
        let (is, ie) = t.input_range();
        let dirty = self.table.dirty_in(is, ie, None);
        let [key] = dirty[..] else { return false };
        let Some(params) = transfer::Params::display_transfer(t, key) else { return false };
        let (os, oe) = t.output_range();
        self.sync_read(guest, os, oe, WHY_WRITE);
        match unsafe { self.copy_on_gpu(key, &params) } {
            Ok(bytes) => {
                guest.write(t.output_address(), &bytes);
                self.table.written(os, oe);
                self.profile.gpu_transfers += 1;
                true
            }
            Err(e) => {
                self.shader_errors.push(format!("gpu transfer: {e}"));
                false
            }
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

    /// a draw's pipeline, and whether its vertices must first run through the program on the CPU
    /// (the stand-in while the worker builds the draw's own pipeline)
    fn pipeline(&mut self, draw: &Draw) -> Option<(vk::Pipeline, bool)> {
        self.poll_compiled();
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
            return (p != vk::Pipeline::null()).then_some((p, false));
        }
        if self.compiling.contains(&key) {
            self.profile.cpu_vertex_draws += 1;
            return self.stand_in(draw, fs_key);
        }
        // 3DS-W5e (D6): a switch-form program's pipeline goes to the worker. 3DS-W5f: every new
        // pipeline does; structured ones also took 0.25-2.3 s in the driver on a cold cache
        // (20261128-220828: one command list held 7.1 s by three in-line builds)
        if self.jobs.is_some() {
            let fs = self.module(fs_key, || tev::fragment_glsl(&draw.fs), naga::ShaderStage::Fragment)?;
            let module = self.modules.get(&vs_key).copied().filter(|m| *m != vk::ShaderModule::null());
            let job = Job { key, vs_key, vs: draw.vs.clone(), module, fs, color_mask: draw.raster.color_mask, blend: draw.raster.blend };
            if self.jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok()) {
                self.compiling.insert(key);
                if self.slow_pipelines.len() < 200 {
                    let why = pica::structure(&draw.vs).err().unwrap_or_default();
                    self.slow_pipelines.push(format!("pipeline {key:016x}: vertex program {vs_key:016x} ({} words, switch: {why}) builds on the worker; CPU vertices meanwhile", draw.vs.code.len()));
                }
                self.profile.cpu_vertex_draws += 1;
                return self.stand_in(draw, fs_key);
            }
        }
        self.pipeline_now(draw, vs_key, fs_key, key).map(|p| (p, false))
    }

    fn pipeline_now(&mut self, draw: &Draw, vs_key: u64, fs_key: u64, key: u64) -> Option<vk::Pipeline> {
        let began = Instant::now();
        let new_vs = !self.modules.contains_key(&vs_key);
        let vs = self.module(vs_key, || pica::vertex_glsl(&draw.vs), naga::ShaderStage::Vertex);
        let vs_ms = began.elapsed().as_millis();
        let fsm = self.module(fs_key, || tev::fragment_glsl(&draw.fs), naga::ShaderStage::Fragment);
        let fs_ms = began.elapsed().as_millis() - vs_ms;
        let pipeline = match (vs, fsm) {
            (Some(vs), Some(fsm)) => unsafe { self.create_pipeline(vs, fsm, draw) },
            _ => None,
        };
        let total = began.elapsed().as_millis();
        self.profile.pipeline_us += us(began);
        // 3DS-W5d: every new vertex program's form and its first pipeline's time (the stutter)
        if new_vs && self.slow_pipelines.len() < 200 {
            let form = match pica::structure(&draw.vs) {
                Ok(_) => "structured".to_owned(),
                Err(why) => format!(
                    "switch ({why}); entry {} code {:08x?}",
                    draw.vs.entry,
                    draw.vs.code.iter().enumerate().filter(|(_, &w)| w != 0).map(|(i, w)| (i, *w)).collect::<Vec<_>>()
                ),
            };
            self.slow_pipelines.push(format!("vertex program {vs_key:016x}: {} words, {form}, first pipeline {total} ms", draw.vs.code.len()));
        }
        if total >= 50 && self.slow_pipelines.len() < 200 {
            self.slow_pipelines.push(format!(
                "pipeline {key:016x}: {total} ms (vertex GLSL->SPIR-V {vs_ms} ms for {} words{}, fragment {fs_ms} ms{}, driver {} ms)",
                draw.vs.code.len(),
                if pica::structured(&draw.vs).is_some() { " structured" } else { " switch" },
                if draw.fs.lighting.is_some() { " lit" } else { "" },
                total - vs_ms - fs_ms
            ));
        }
        self.pipelines.insert(key, pipeline.unwrap_or(vk::Pipeline::null()));
        pipeline
    }

    unsafe fn create_pipeline(&self, vs: vk::ShaderModule, fs: vk::ShaderModule, draw: &Draw) -> Option<vk::Pipeline> {
        make_pipeline(&self.device, self.layout, vs, fs, draw.raster.color_mask, draw.raster.blend)
    }

    /// takes the pipelines the worker finished (3DS-W5e)
    fn poll_compiled(&mut self) {
        while let Ok(done) = self.compiled.try_recv() {
            self.compiling.remove(&done.key);
            if let Some(module) = done.module {
                match self.modules.get(&done.vs_key) {
                    Some(_) => unsafe { self.device.destroy_shader_module(module, None) },
                    None => {
                        self.modules.insert(done.vs_key, module);
                    }
                }
            }
            if let Some(e) = done.error {
                if self.shader_errors.len() < 16 {
                    self.shader_errors.push(e);
                }
            }
            if self.slow_pipelines.len() < 200 {
                self.slow_pipelines.push(format!("pipeline {:016x}: built on the worker in {} ms (its draws used CPU vertices until now)", done.key, done.ms));
            }
            self.pipelines.insert(done.key, done.pipeline.unwrap_or(vk::Pipeline::null()));
        }
    }

    /// the stand-in while a draw's own pipeline builds on the worker: the vertex program runs on
    /// the CPU and the precomputed-outputs vertex shader (`pica::precomputed_glsl`) feeds the
    /// draw's own fragment shader with its own blend state. Returns (pipeline, CPU vertices).
    fn stand_in(&mut self, draw: &Draw, fs_key: u64) -> Option<(vk::Pipeline, bool)> {
        let pre_key = 3 ^ shader::hash_words(draw.vs.output_map.iter().copied().chain([draw.vs.output_mask]));
        let vs = self.module(pre_key, || pica::precomputed_glsl(&draw.vs), naga::ShaderStage::Vertex)?;
        let fsm = self.module(fs_key, || tev::fragment_glsl(&draw.fs), naga::ShaderStage::Fragment)?;
        let blend = draw.raster.blend.unwrap_or([0xFF; 6]);
        let key = 5 ^ shader::hash_words([pre_key as u32, (pre_key >> 32) as u32, fs_key as u32, (fs_key >> 32) as u32, draw.raster.color_mask].into_iter().chain(blend));
        if let Some(&p) = self.pipelines.get(&key) {
            return (p != vk::Pipeline::null()).then_some((p, true));
        }
        let began = Instant::now();
        let p = unsafe { self.create_pipeline(vs, fsm, draw) };
        self.profile.pipeline_us += us(began);
        self.pipelines.insert(key, p.unwrap_or(vk::Pipeline::null()));
        p.map(|p| (p, true))
    }

    /// runs each vertex of a draw through its vertex program on the CPU: the 16 input slots of
    /// every vertex become its 16 output registers (for the stand-in pipeline)
    fn cpu_vertices(draw: &mut Draw) {
        let unit = shader::interp::Unit { code: &draw.vs.code, desc: &draw.vs.desc, entry: draw.vs.entry, uniforms: &draw.uniforms };
        for v in draw.vertices.chunks_exact_mut(16) {
            let mut inputs = [[0.0f32; 4]; 16];
            inputs.copy_from_slice(v);
            let o = shader::interp::run(&unit, &inputs, None);
            v.copy_from_slice(&o);
        }
    }
}

/// a pipeline job for the worker (3DS-W5e)
struct Job {
    key: u64,
    vs_key: u64,
    vs: pica::VsKey,
    /// the vertex module when it exists already
    module: Option<vk::ShaderModule>,
    fs: vk::ShaderModule,
    color_mask: u32,
    blend: Option<[u32; 6]>,
}

/// what the worker built
struct Done {
    key: u64,
    vs_key: u64,
    /// a vertex module it made (the executor keeps it)
    module: Option<vk::ShaderModule>,
    pipeline: Option<vk::Pipeline>,
    error: Option<String>,
    ms: u128,
}

/// the pipeline worker: GLSL -> SPIR-V and the driver's pipeline build off the guest thread
fn pipeline_worker(device: ash::Device, layout: vk::PipelineLayout, jobs: std::sync::mpsc::Receiver<Job>, done: std::sync::mpsc::Sender<Done>) {
    for job in jobs {
        let began = Instant::now();
        let mut error = None;
        let mut made = None;
        let module = job.module.or_else(|| match shader::compile(&pica::vertex_glsl(&job.vs), naga::ShaderStage::Vertex) {
            Ok(words) => {
                made = unsafe { device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).ok() };
                made
            }
            Err(e) => {
                error = Some(format!("Vertex shader {:016x}: {e}", job.vs_key));
                None
            }
        });
        let pipeline = module.and_then(|vs| unsafe { make_pipeline(&device, layout, vs, job.fs, job.color_mask, job.blend) });
        let result = Done { key: job.key, vs_key: job.vs_key, module: made, pipeline, error, ms: began.elapsed().as_millis() };
        if done.send(result).is_err() {
            break;
        }
    }
}

unsafe fn make_pipeline(device: &ash::Device, layout: vk::PipelineLayout, vs: vk::ShaderModule, fs: vk::ShaderModule, mask: u32, blend: Option<[u32; 6]>) -> Option<vk::Pipeline> {
    {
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
        let mut write = vk::ColorComponentFlags::empty();
        for (bit, flag) in [(1, vk::ColorComponentFlags::R), (2, vk::ColorComponentFlags::G), (4, vk::ColorComponentFlags::B), (8, vk::ColorComponentFlags::A)] {
            if mask & bit != 0 {
                write |= flag;
            }
        }
        let mut attachment = vk::PipelineColorBlendAttachmentState::default().color_write_mask(write);
        if let Some([eq_rgb, eq_a, src_rgb, dst_rgb, src_a, dst_a]) = blend {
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
            .layout(layout)
            .push_next(&mut rendering);
        device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).ok().map(|p| p[0])
    }
}

impl Vk {
    fn sampler(&mut self, texture: Option<&Texture>) -> vk::Sampler {
        let (mag, min, ws, wt) = texture.map_or((false, false, 0, 0), |t| (t.mag_linear, t.min_linear, t.wrap_s, t.wrap_t));
        let key = (mag as u32) | ((min as u32) << 1) | (ws << 4) | (wt << 8);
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
            .mag_filter(filter(mag))
            .min_filter(filter(min))
            .address_mode_u(wrap(ws))
            .address_mode_v(wrap(wt))
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK)
            .max_lod(0.0);
        let sampler = unsafe { self.device.create_sampler(&info, None) }.unwrap_or_default();
        self.samplers.insert(key, sampler);
        sampler
    }

    /// the resident colour image of a target, made (and an old one read back and dropped) when new
    unsafe fn color_image(&mut self, guest: &dyn Guest, key: resident::Key) -> Result<(), String> {
        if self.colors.contains_key(&key) {
            return Ok(());
        }
        if self.colors.len() >= TARGETS {
            if let Some(old) = self.colors.iter().min_by_key(|(_, c)| c.last_pass).map(|(k, _)| *k) {
                self.flush_target(guest, old, WHY_EVICT);
                self.submit(true)?;
                if let Some(c) = self.colors.remove(&old) {
                    destroy_image(&self.device, c.image);
                }
                self.table.forget(old);
            }
        }
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::SAMPLED;
        let image = make_image(&self.device, &self.memory_types, key.2, key.3, COLOR, usage, vk::ImageAspectFlags::COLOR)?;
        self.colors.insert(key, ColorImage { image, initialized: false, last_pass: self.passes });
        Ok(())
    }

    unsafe fn run_pass(&mut self, guest: &dyn Guest, draws: &mut [Draw]) -> Result<(), String> {
        let pass_began = Instant::now();
        let target: Target = draws[0].target;
        let (w, h) = (target.width, target.height);
        let key = key_of(&target);
        let bpp = tex::color_buffer_bpp(target.color_format);
        let (start, end) = Table::range(key, bpp);
        if (w * h * 4) as u64 > READBACK_BYTES {
            return Err(format!("target {w}x{h} too large"));
        }
        // another target over these bytes with newer ones on the GPU lands in guest memory first
        for other in self.table.dirty_in(start, end, Some(key)) {
            self.flush_target(guest, other, WHY_ALIAS);
        }
        self.color_image(guest, key)?;
        // pipelines first (they may compile)
        let chosen: Vec<Option<(vk::Pipeline, bool)>> = draws.iter().map(|d| self.pipeline(d)).collect();
        // 3DS-W5e: a draw whose own pipeline is still building runs its vertex program here
        for (d, how) in draws.iter_mut().zip(&chosen) {
            if how.is_some_and(|(_, cpu)| cpu) {
                Self::cpu_vertices(d);
            }
        }
        let pipelines: Vec<Option<vk::Pipeline>> = chosen.iter().map(|c| c.map(|(p, _)| p)).collect();
        let draws: &[Draw] = draws;
        let samplers: Vec<[vk::Sampler; 3]> =
            draws.iter().map(|d| [0, 1, 2].map(|unit| self.sampler(d.textures[unit].as_ref()))).collect();
        // room in this batch: textures to upload, the colour upload, the data blocks, the sets
        let texture_bytes: u64 = draws
            .iter()
            .flat_map(|d| d.textures.iter().flatten())
            .filter(|t| !self.images.contains_key(&(t.address, t.format, t.width, t.height, t.hash)))
            .map(|t| (t.rgba.len() as u64).next_multiple_of(16))
            .sum();
        let data_bytes: u64 = draws.iter().map(|d| ((d.vertices.len() + d.uniforms.len() + d.frag.len()) * 16) as u64).sum::<u64>()
            + draws.iter().flat_map(|d| d.tables.iter()).map(|(_, t)| (t.len() * 16) as u64).sum::<u64>();
        let (_, data_share) = Self::share(DATA_BYTES, 0);
        let (_, staging_share) = Self::share(STAGING_BYTES, 0);
        let need_staging = texture_bytes.min(staging_share / 2) + (w * h * 4) as u64;
        if self.recording
            && (self.data_used + data_bytes > data_share
                || self.staging_used + need_staging > staging_share
                || self.slots[self.slot].sets_used + draws.len() as u32 > SLOT_SETS)
        {
            self.submit(false)?;
        }
        self.begin()?;
        let device = self.device.clone();
        let cmd = self.cmd();
        let (data_base, data_size) = Self::share(DATA_BYTES, self.slot);
        let (staging_base, staging_size) = Self::share(STAGING_BYTES, self.slot);
        // the colour target: kept, cleared, or uploaded from guest memory
        let list = self.list;
        let mut guest_color: Option<Vec<u8>> = None;
        let start_how = self.table.begin_pass(key, start, end, list, || {
            let mut bytes = vec![0u8; (end - start) as usize];
            guest.read(start, &mut bytes);
            let h = resident::fast_hash(&bytes);
            guest_color = Some(bytes);
            h
        });
        let color = self.colors.get_mut(&key).unwrap();
        color.last_pass = self.passes;
        let (color_image, color_view) = (color.image.image, color.image.view);
        let first_layout = if color.initialized { vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL } else { vk::ImageLayout::UNDEFINED };
        color.initialized = true;
        let mut clear_color = None;
        match start_how {
            Start::Upload => {
                let t = Instant::now();
                let bytes = guest_color.take().unwrap_or_else(|| {
                    let mut b = vec![0u8; (end - start) as usize];
                    guest.read(start, &mut b);
                    b
                });
                let rgba = tex::decode_color_buffer(target.color_format, w, h, &bytes);
                let at = staging_base + self.staging_used;
                std::ptr::copy_nonoverlapping(rgba.as_ptr(), self.staging.ptr.add(at as usize), rgba.len());
                self.staging_used = (self.staging_used + rgba.len() as u64).next_multiple_of(16);
                barrier(&device, cmd, color_image, vk::ImageAspectFlags::COLOR, first_layout, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                copy_to_image(&device, cmd, self.staging.buffer, at, color_image, w, h, vk::ImageAspectFlags::COLOR);
                barrier(&device, cmd, color_image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                self.profile.uploads += 1;
                self.profile.upload_us += us(t);
            }
            Start::Clear(c) => {
                barrier(&device, cmd, color_image, vk::ImageAspectFlags::COLOR, first_layout, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                clear_color = Some(c);
                self.profile.clears += 1;
            }
            Start::Keep => {
                barrier(&device, cmd, color_image, vk::ImageAspectFlags::COLOR, first_layout, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                self.profile.keeps += 1;
            }
        }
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
        let depth_from = if depth.initialized { vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL } else { vk::ImageLayout::UNDEFINED };
        barrier(&device, cmd, depth.image.image, ds, depth_from, vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        depth.initialized = true;
        // textures: decoded RGBA -> staging -> images, kept across passes per content
        let mut views: Vec<[vk::ImageView; 3]> = Vec::new();
        let pass_number = self.passes;
        for d in draws {
            let mut v = [self.dummy.view; 3];
            for unit in 0..3 {
                let Some(t) = &d.textures[unit] else { continue };
                let tkey = (t.address, t.format, t.width, t.height, t.hash);
                if let Some((image, used)) = self.images.get_mut(&tkey) {
                    *used = pass_number;
                    v[unit] = image.view;
                    continue;
                }
                let bytes = t.rgba.len() as u64;
                if self.staging_used + bytes > staging_size {
                    continue;
                }
                let image = make_image(&device, &self.memory_types, t.width, t.height, COLOR, vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST, vk::ImageAspectFlags::COLOR)?;
                let at = staging_base + self.staging_used;
                std::ptr::copy_nonoverlapping(t.rgba.as_ptr(), self.staging.ptr.add(at as usize), t.rgba.len());
                barrier(&device, cmd, image.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
                copy_to_image(&device, cmd, self.staging.buffer, at, image.image, t.width, t.height, vk::ImageAspectFlags::COLOR);
                barrier(&device, cmd, image.image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                self.staging_used = (self.staging_used + bytes).next_multiple_of(16);
                v[unit] = image.view;
                self.images.insert(tkey, (image, pass_number));
            }
            views.push(v);
        }
        // the data buffer (this slot's share): the lookup tables (each distinct one once a pass),
        // then per draw vertices, uniforms, fragment constants (with the tables' offsets patched in)
        let mut used = self.data_used;
        let mut table_at: HashMap<*const Vec<[f32; 4]>, u32> = HashMap::new();
        for d in draws {
            for (_, table) in &d.tables {
                let tkey = std::sync::Arc::as_ptr(table);
                let bytes = (table.len() * 16) as u64;
                if table_at.contains_key(&tkey) || used + bytes > data_size {
                    continue;
                }
                std::ptr::copy_nonoverlapping(table.as_ptr() as *const u8, self.data.ptr.add((data_base + used) as usize), bytes as usize);
                table_at.insert(tkey, ((data_base + used) / 16) as u32);
                used += bytes;
            }
        }
        let mut offsets = Vec::new();
        for d in draws {
            let need = ((d.vertices.len() + d.uniforms.len() + d.frag.len()) * 16) as u64;
            if used + need > data_size {
                offsets.push(None);
                continue;
            }
            let base = ((data_base + used) / 16) as u32;
            let mut at = (data_base + used) as usize;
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
            used = at as u64 - data_base;
        }
        self.data_used = used;
        // descriptor sets: one per distinct (textures, samplers) in this batch
        let mut sets = Vec::with_capacity(draws.len());
        for i in 0..draws.len() {
            sets.push(self.descriptor_set(views[i], samplers[i])?);
        }
        // render
        let mut color_attachment = vk::RenderingAttachmentInfo::default()
            .image_view(color_view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE);
        if let Some(c) = clear_color {
            color_attachment = color_attachment
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .clear_value(vk::ClearValue { color: vk::ClearColorValue { float32: c } });
        }
        let color_attachment = [color_attachment];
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
        let mut bound_pipeline = vk::Pipeline::null();
        let mut bound_set = vk::DescriptorSet::null();
        // 3DS-W5e: dynamic state is set when it changes (most draws of a pass share it); each is
        // set once at the pass's first draw
        device.cmd_set_front_face(cmd, vk::FrontFace::COUNTER_CLOCKWISE);
        let mut last_viewport: Option<[u32; 4]> = None;
        let mut last_scissor: Option<vk::Rect2D> = None;
        let mut last_cull: Option<vk::CullModeFlags> = None;
        let mut last_depth: Option<(bool, bool, Option<u32>)> = None;
        let mut last_stencil: Option<Option<[u32; 7]>> = None;
        let mut last_blend: Option<[u32; 4]> = None;
        for (i, d) in draws.iter().enumerate() {
            let (Some(pipeline), Some(offsets)) = (pipelines[i], offsets[i]) else { continue };
            if pipeline != bound_pipeline {
                device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, pipeline);
                bound_pipeline = pipeline;
            }
            if sets[i] != bound_set {
                device.cmd_bind_descriptor_sets(cmd, vk::PipelineBindPoint::GRAPHICS, self.layout, 0, &[sets[i]], &[]);
                bound_set = sets[i];
            }
            let mut push = [0u8; 16];
            for (slot, v) in push.chunks_exact_mut(4).zip(offsets) {
                slot.copy_from_slice(&v.to_le_bytes());
            }
            device.cmd_push_constants(cmd, self.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, &push);
            let r = &d.raster;
            let [vx, vy, vw, vh] = r.viewport;
            let viewport = vk::Viewport { x: vx, y: h as f32 - vy - vh, width: vw.max(1.0), height: vh.max(1.0), min_depth: 0.0, max_depth: 1.0 };
            let viewport_bits = [viewport.x, viewport.y, viewport.width, viewport.height].map(f32::to_bits);
            if last_viewport != Some(viewport_bits) {
                device.cmd_set_viewport(cmd, 0, &[viewport]);
                last_viewport = Some(viewport_bits);
            }
            let scissor = match r.scissor {
                Some([x0, y0, x1, y1]) => {
                    let (x1, y1) = (x1.min(w - 1), y1.min(h - 1));
                    let (x0, y0) = (x0.min(x1), y0.min(y1));
                    vk::Rect2D { offset: vk::Offset2D { x: x0 as i32, y: (h - 1 - y1) as i32 }, extent: vk::Extent2D { width: x1 - x0 + 1, height: y1 - y0 + 1 } }
                }
                None => area,
            };
            if last_scissor != Some(scissor) {
                device.cmd_set_scissor(cmd, 0, &[scissor]);
                last_scissor = Some(scissor);
            }
            if last_cull != Some(cull_mode(r.cull)) {
                device.cmd_set_cull_mode(cmd, cull_mode(r.cull));
                last_cull = Some(cull_mode(r.cull));
            }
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
            if last_depth != Some((depth_on, r.depth_write, r.depth_test)) {
                device.cmd_set_depth_test_enable(cmd, depth_on);
                device.cmd_set_depth_write_enable(cmd, r.depth_write);
                device.cmd_set_depth_compare_op(cmd, r.depth_test.map_or(vk::CompareOp::ALWAYS, compare));
                last_depth = Some((depth_on, r.depth_write, r.depth_test));
            }
            let face = vk::StencilFaceFlags::FRONT_AND_BACK;
            let stencil_changed = last_stencil != Some(r.stencil);
            last_stencil = Some(r.stencil);
            match r.stencil {
                _ if !stencil_changed => {}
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
            let blend_bits = r.blend_color.map(f32::to_bits);
            if last_blend != Some(blend_bits) {
                device.cmd_set_blend_constants(cmd, &r.blend_color);
                last_blend = Some(blend_bits);
            }
            device.cmd_draw(cmd, (d.vertices.len() / 16) as u32, 1, 0, 0);
            self.draws += 1;
        }
        device.cmd_end_rendering(cmd);
        self.passes += 1;
        self.profile.passes += 1;
        self.profile.draws += draws.len() as u64;
        self.profile.record_us += us(pass_began);
        let total = pass_began.elapsed();
        if total.as_millis() >= 10 && self.slow.len() < 40 {
            self.slow.push(format!("gpu3ds pass {w}x{h}, {} draws: {} ms recorded ({:?})", draws.len(), total.as_millis(), start_how));
        }
        Ok(())
    }

    /// this batch's descriptor set for a draw's textures and samplers (made once a batch)
    unsafe fn descriptor_set(&mut self, views: [vk::ImageView; 3], samplers: [vk::Sampler; 3]) -> Result<vk::DescriptorSet, String> {
        let slot = &mut self.slots[self.slot];
        if let Some(&set) = slot.sets.get(&(views, samplers)) {
            self.profile.sets_reused += 1;
            return Ok(set);
        }
        let layouts = [self.set_layout];
        let set = self
            .device
            .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(slot.descriptors).set_layouts(&layouts))
            .map_err(vkerr("sets"))?[0];
        slot.sets_used += 1;
        let buffer_info = [vk::DescriptorBufferInfo { buffer: self.data.buffer, offset: 0, range: DATA_BYTES }];
        let images: Vec<[vk::DescriptorImageInfo; 1]> = (0..3)
            .map(|u| [vk::DescriptorImageInfo { sampler: vk::Sampler::null(), image_view: views[u], image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL }])
            .collect();
        let sampler_infos: Vec<[vk::DescriptorImageInfo; 1]> = (0..3)
            .map(|u| [vk::DescriptorImageInfo { sampler: samplers[u], image_view: vk::ImageView::null(), image_layout: vk::ImageLayout::UNDEFINED }])
            .collect();
        let mut writes = vec![vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&buffer_info)];
        for u in 0..3 {
            writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1 + u as u32).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&images[u]));
            writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(4 + u as u32).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&sampler_infos[u]));
        }
        self.device.update_descriptor_sets(&writes, &[]);
        slot.sets.insert((views, samplers), set);
        self.profile.sets_written += 1;
        Ok(set)
    }

    /// the texture images no pass used for a while go when there are many; only when nothing is in
    /// flight (after a wait), and the batches' set caches forget them
    fn evict_textures(&mut self) {
        if self.images.len() <= TEXTURE_IMAGES || self.recording || self.slots.iter().any(|s| s.pending) {
            return;
        }
        let keep_from = self.passes.saturating_sub(TEXTURE_IDLE_PASSES);
        let stale: Vec<_> = self.images.iter().filter(|(_, (_, used))| *used < keep_from).map(|(k, _)| *k).collect();
        for key in stale {
            if let Some((image, _)) = self.images.remove(&key) {
                unsafe { destroy_image(&self.device, image) };
            }
        }
        for slot in &mut self.slots {
            slot.sets.clear();
        }
    }
}

/// the PICA cull mode (`0x040`: 0/3 keep all, 1 keep clockwise, 2 keep counter-clockwise) with
/// the front face counter-clockwise. The vertex stage negates y (the image lands upright, PICA row
/// 0 is the bottom), a vertical mirror of the PICA's window, which is Azahar's `flip_viewport`
/// case (`pica_to_vk.h`: cull front, front face CCW for keep-CW and CW for keep-CCW). 3DS-W5d:
/// the unflipped mapping culled the faces the title keeps: Green Hill's sky dome (seen from
/// inside) never drew and the near ground was thin.
pub fn cull_mode(pica: u32) -> vk::CullModeFlags {
    match pica & 3 {
        1 => vk::CullModeFlags::FRONT,
        2 => vk::CullModeFlags::BACK,
        _ => vk::CullModeFlags::NONE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culling_follows_the_flipped_viewport() {
        // keep clockwise: with the front face CCW in the mirrored image, the front faces go
        assert_eq!(cull_mode(1), vk::CullModeFlags::FRONT);
        assert_eq!(cull_mode(2), vk::CullModeFlags::BACK);
        assert_eq!(cull_mode(0), vk::CullModeFlags::NONE);
        assert_eq!(cull_mode(3), vk::CullModeFlags::NONE);
    }
}

/// the colour a whole-target fill left, when every pixel of the target's first tile decodes to
/// the same colour (a fill pattern of the format's own size), as the clear value
fn uniform_color(guest: &dyn Guest, key: resident::Key) -> Option<[f32; 4]> {
    let bpp = tex::color_buffer_bpp(key.1);
    let mut tile = vec![0u8; (64 * bpp) as usize];
    guest.read(key.0, &mut tile);
    let rgba = tex::decode_color_buffer(key.1, 8, 8, &tile);
    let first = &rgba[..4];
    rgba.chunks_exact(4).all(|p| p == first).then(|| [0, 1, 2, 3].map(|c| first[c] as f32 / 255.0))
}

impl Drop for Vk {
    fn drop(&mut self) {
        // the worker finishes its job in hand; what it built is destroyed with the rest
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.poll_compiled();
        unsafe {
            let _ = self.device.device_wait_idle();
            for (_, d) in self.depths.drain() {
                destroy_image(&self.device, d.image);
            }
            for (_, c) in self.colors.drain() {
                destroy_image(&self.device, c.image);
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
            for slot in &self.slots {
                self.device.destroy_descriptor_pool(slot.descriptors, None);
                self.device.destroy_fence(slot.fence, None);
            }
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_descriptor_set_layout(self.set_layout, None);
            self.device.destroy_pipeline(self.copy_pipeline, None);
            self.device.destroy_pipeline_layout(self.copy_layout, None);
            self.device.destroy_descriptor_set_layout(self.copy_set_layout, None);
            self.device.destroy_sampler(self.copy_sampler, None);
            self.device.destroy_command_pool(self.pool, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

/// the GPU copy engine (`shader::transfer`): set layout (target image, sampler, output words),
/// pipeline layout, compute pipeline (null if the shader does not build) and its nearest sampler
unsafe fn copy_engine(device: &ash::Device) -> Result<(vk::DescriptorSetLayout, vk::PipelineLayout, vk::Pipeline, vk::Sampler), String> {
    let binding = |b: u32, ty: vk::DescriptorType| {
        vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(ty).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)
    };
    let bindings = [
        binding(0, vk::DescriptorType::SAMPLED_IMAGE),
        binding(1, vk::DescriptorType::SAMPLER),
        binding(2, vk::DescriptorType::STORAGE_BUFFER),
    ];
    let set_layout = device
        .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)
        .map_err(vkerr("copy set layout"))?;
    let ranges = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).size(64)];
    let set_layouts = [set_layout];
    let layout = device
        .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts).push_constant_ranges(&ranges), None)
        .map_err(vkerr("copy pipeline layout"))?;
    let sampler = device
        .create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::NEAREST).min_filter(vk::Filter::NEAREST).max_lod(0.0), None)
        .map_err(vkerr("copy sampler"))?;
    let pipeline = match shader::compile(&shader::transfer::glsl(), naga::ShaderStage::Compute) {
        Ok(words) => {
            let module = device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).map_err(vkerr("copy module"))?;
            let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(module).name(c"main");
            let info = vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout);
            let made = device.create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
            device.destroy_shader_module(module, None);
            made.map_err(|(_, e)| format!("copy pipeline: {e}"))?[0]
        }
        // the CPU path stays for every transfer; the ledger names why
        Err(e) => {
            eprintln!("gpu3ds: copy shader: {e}");
            vk::Pipeline::null()
        }
    };
    Ok((set_layout, layout, pipeline, sampler))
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
