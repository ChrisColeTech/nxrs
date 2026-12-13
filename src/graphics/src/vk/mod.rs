//! The Vulkan back end: replays the record layer's command lists on the GPU.
//!
//! | Module | Part |
//! |---|---|
//! | `device` | instance, device, features, validation counters |
//! | `layout` | the one pipeline layout every program shares (per-stage sets + the pool set) |
//! | `tables` | the pool descriptor set: texture, image and sampler IDs as bindless arrays |
//! | `mem` | memory pools on a discrete GPU: placement, CPU-write upload, GPU-write write-back |
//! | `image` | textures as images: creation, views, uploads from storage, texel reads and writes |
//! | `shader` | the shader library (SPIR-V by shader key) and its modules |
//! | `pipe` | pipelines by key, the key file and the memory-budgeted prewarm |
//! | `exec` | the replay of one submission's records |
//! | `queue` | submissions, the timeline, completion and its CPU-visible effects, queue parking, presents |
//! | `present` | the host window's swap chain and the pacing log |

pub mod arena;
// the probe app's own present, for a GPU the engine's device does not come up on (docs/47 M0)
#[cfg(target_vendor = "apple")]
pub mod bare;
pub mod capture;
pub mod census;
pub mod clampwin;
pub mod counters;
pub mod defer;
pub mod device;
pub mod exec;
pub mod framegen;
pub mod framelog;
pub mod gate;
pub mod gmem;
pub mod hotcopy;
pub mod image;
pub mod indlog;
pub mod layout;
pub mod lazy;
pub mod live;
pub mod lost;
pub mod lsfg;
pub mod mem;
pub mod newndve;
pub mod occl;
pub mod pcache;
pub mod perf;
pub mod pipe;
pub mod poolreads;
pub mod present;
pub mod queue;
pub mod rt;
pub mod rtclass;
pub mod scale;
pub mod screen;
pub mod seal;
pub mod shader;
pub mod shot;
pub mod sparse;
pub mod spvfix;
pub mod storemu;
pub mod taau;
pub mod tables;
pub mod texahead;
pub mod upscale;
pub mod upskip;
pub mod uptrace;
pub mod viewfast;
pub mod vmstacks;
pub mod wbdiff;
pub mod xfb;

use ash::vk;
use gpu_allocator::vulkan::{
    Allocation, AllocationCreateDesc, AllocationScheme, Allocator, AllocatorCreateDesc,
};
use gpu_allocator::MemoryLocation;
use std::sync::{Mutex, OnceLock};

pub use device::{VALIDATION_ERRORS, VALIDATION_WARNINGS};

/// A buffer with its memory; `ptr` is its mapping when host-visible.
pub struct Buf {
    pub buf: vk::Buffer,
    pub alloc: Option<Allocation>,
    /// memory of an imported host range (no allocator)
    pub mem: vk::DeviceMemory,
    pub size: u64,
    pub ptr: *mut u8,
    /// the buffer's device address (0: none; descriptor buffers point at buffers by address)
    pub addr: u64,
}
unsafe impl Send for Buf {}
unsafe impl Sync for Buf {}

pub struct Gpu {
    pub d: device::Device,
    pub alloc: Mutex<Allocator>,
    pub layout: layout::Layout,
    pub tables: tables::Tables,
    pub mem: Mutex<mem::Pools>,
    pub images: Mutex<image::Images>,
    pub shaders: shader::Library,
    pub pipes: pipe::Pipes,
    pub q: queue::Queue,
    pub present: Mutex<present::Presenter>,
    pub astc: Mutex<Option<crate::tex::astc::Astc>>,
}

// The back end's state is behind its own locks; handles and game-memory addresses in it are plain values.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

static GPU: OnceLock<Result<&'static Gpu, String>> = OnceLock::new();

impl Gpu {
    /// The back end, created at the first call (nvnDeviceInitialize).
    pub fn get() -> Result<&'static Gpu, String> {
        GPU.get_or_init(|| Gpu::create().map(|g| &*Box::leak(Box::new(g))))
            .clone()
    }
    /// Runs `f` on the back end if it exists (a red line otherwise).
    pub fn with<R: Default>(f: impl FnOnce(&'static Gpu) -> R) -> R {
        match Gpu::get() {
            Ok(g) => f(g),
            Err(e) => {
                crate::log::red_once(&format!("no Vulkan device: {e}"));
                R::default()
            }
        }
    }
    pub fn try_get() -> Option<&'static Gpu> {
        GPU.get().and_then(|r| r.as_ref().ok().copied())
    }

    fn create() -> Result<Gpu, String> {
        // (diagnostic, NXGFX_MEM_STACKS=1) before the device: the driver's own commits keep their stacks
        vmstacks::install();
        let d = device::Device::new()?;
        let alloc = Allocator::new(&AllocatorCreateDesc {
            instance: d.instance.clone(),
            device: d.dev.clone(),
            physical_device: d.pdev,
            debug_settings: Default::default(),
            buffer_device_address: d.caps.bda,
            allocation_sizes: gpu_allocator::AllocationSizes::new(
                device_block_mb() << 20,
                64 << 20,
            ),
        })
        .map_err(|e| format!("allocator: {e}"))?;
        if small_memory() || own_memory() != (false, false) {
            let (images, buffers) = own_memory();
            crate::vklog!(
                "memory: little memory {} (iOS, or NXGFX_SMALL_MEM=1: 12 spare staging chunks and 1 spare scratch chunk kept); device memory of their own instead of a share of a block: images {}, buffers {} (NXGFX_OWN_MEM=images|all|none)",
                if small_memory() { "yes" } else { "no" },
                if images { "yes" } else { "no" },
                if buffers { "yes" } else { "no" }
            );
        }
        let layout = layout::Layout::new(&d)?;
        let tables = tables::Tables::new(&d, &layout)?;
        let q = queue::Queue::new(&d)?;
        let pipes = pipe::Pipes::new(&d);
        let g = Gpu {
            alloc: Mutex::new(alloc),
            layout,
            tables,
            mem: Mutex::new(mem::Pools::default()),
            images: Mutex::new(image::Images::default()),
            shaders: shader::Library::new(),
            pipes,
            q,
            present: Mutex::new(present::Presenter::default()),
            astc: Mutex::new(None),
            d,
        };
        #[cfg(target_os = "emscripten")]
        present::web_canvas(&mut g.present.lock().unwrap());
        Ok(g)
    }

    pub fn dev(&self) -> &ash::Device {
        &self.d.dev
    }

    /// A buffer in `loc` memory (mapped when host-visible).
    pub fn buffer(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        loc: MemoryLocation,
        name: &str,
    ) -> Result<Buf, String> {
        let size = size.max(16);
        // what this layer takes from system memory is capped: 8 GB or a quarter of the machine's
        // memory, NXGFX_HOST_MB (0 = no cap); over it the allocation is refused and its caller's fallback applies
        if loc != MemoryLocation::GpuOnly {
            let cap = host_cap();
            let live = HOST_LIVE.load(std::sync::atomic::Ordering::Relaxed);
            if live + size > cap {
                let n = HOST_REFUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if (n & n.wrapping_sub(1)) == 0 {
                    crate::log::red(&format!("system memory cap: {name} of {} MB refused, {} MB of this layer's in system memory, cap {} MB (NXGFX_HOST_MB); {} refused so far", size >> 20, live >> 20, cap >> 20, n + 1));
                }
                return Err(format!("{name}: over the system memory cap"));
            }
        }
        // buffers a shader reads get a device address (descriptor buffers name them by it)
        let bound = vk::BufferUsageFlags::UNIFORM_BUFFER
            | vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::UNIFORM_TEXEL_BUFFER
            | vk::BufferUsageFlags::STORAGE_TEXEL_BUFFER;
        let usage = if self.d.caps.bda && usage.intersects(bound) {
            usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
        } else {
            usage
        };
        let ci = vk::BufferCreateInfo::default()
            .size(size)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let (buf, a) = queue::submission_safety::create_bound_buffer(
            || {
                unsafe { self.dev().create_buffer(&ci, None) }
                    .map_err(|e| format!("vkCreateBuffer {name}: {e}"))
            },
            |buf| {
                let req = unsafe { self.dev().get_buffer_memory_requirements(*buf) };
                // End the allocator guard before the helper can enter error cleanup.
                let result = {
                    let mut allocator = self.alloc.lock().unwrap();
                    allocator.allocate(&AllocationCreateDesc {
                        name,
                        requirements: req,
                        location: loc,
                        linear: true,
                        allocation_scheme: buffer_scheme(*buf),
                    })
                };
                result.map_err(|e| format!("allocation {name} ({size} bytes): {e}"))
            },
            |buf, a| {
                unsafe { self.dev().bind_buffer_memory(*buf, a.memory(), a.offset()) }
                    .map_err(|e| format!("bind {name}: {e}"))
            },
            |buf| unsafe { self.dev().destroy_buffer(buf, None) },
            |a| {
                // HOST_LIVE has not been incremented yet; do not use free_buffer here.
                let _ = self.alloc.lock().unwrap().free(a);
            },
        )?;
        lost::name_object(vk::Handle::as_raw(buf), name);
        let ptr = a
            .mapped_ptr()
            .map(|p| p.as_ptr() as *mut u8)
            .unwrap_or(core::ptr::null_mut());
        if !ptr.is_null() {
            HOST_LIVE.fetch_add(a.size(), std::sync::atomic::Ordering::Relaxed);
            census::note_block(ptr, a.offset());
        }
        let addr = if usage.contains(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS) {
            unsafe {
                self.dev()
                    .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buf))
            }
        } else {
            0
        };
        lost::ring::note_mem(
            11,
            addr,
            size,
            vk::Handle::as_raw(buf),
            self.q.last_fence(),
            name,
        );
        Ok(Buf {
            buf,
            alloc: Some(a),
            mem: vk::DeviceMemory::null(),
            size,
            ptr,
            addr,
        })
    }

    pub fn free_buffer(&self, b: Buf) {
        lost::ring::note_free(
            1,
            b.addr,
            b.size,
            vk::Handle::as_raw(b.buf),
            self.q.last_fence(),
        );
        unsafe { self.dev().destroy_buffer(b.buf, None) };
        if let Some(a) = b.alloc {
            if let Some(p) = a.mapped_ptr() {
                HOST_LIVE.fetch_sub(a.size(), std::sync::atomic::Ordering::Relaxed);
                census::drop_block(p.as_ptr().cast(), a.offset());
            }
            let _ = self.alloc.lock().unwrap().free(a);
        }
        if b.mem != vk::DeviceMemory::null() {
            unsafe { self.dev().free_memory(b.mem, None) };
        }
    }

    /// nvnProgramFinalize: the replay resolves a program's modules when it is bound and keeps no pointer to it.
    pub fn prog_forget(&self, _serial: u64) {}

    pub fn timestamp_period(&self) -> f32 {
        self.d.caps.timestamp_period
    }
}

/// The allocator's device-local block size in MB: `NXGFX_VK_BLOCK_MB` (4-256, default 256, the allocator's own).
/// MEM3 had set 64 (smaller blocks waste less when scenes free textures among each other's), but a burst of new
/// textures then made four times the device allocations: OoT `oot-saved` 47.2 / 13.9 FPS against 59.3 / 54.5 at 256,
/// with steady memory unchanged (22.8 vs 22.7 GB; MEM3's saving came from the shared spares), lead 2026-11-29.
///
/// Found 2026-12-12: the allocator in use (gpu-allocator 0.27.0) ignores the sizes it is given (`Allocator::new`
/// stores `AllocationSizes::default()`), so its blocks are 256 MiB device-local and 64 MiB host-visible whatever
/// this says, on every host. Left as it is here; `small_memory` does not rely on it.
fn device_block_mb() -> u64 {
    std::env::var("NXGFX_VK_BLOCK_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(256)
        .clamp(4, 256)
}

/// A host whose process has little memory to live in: iOS (an iPad with 4 GB gives an app 2.8 GB for everything:
/// the game's own memory, the GPU's, this layer's), or any host under `NXGFX_SMALL_MEM=1` (to see the same on a
/// Mac; `=0`: never). There:
///
/// | | elsewhere | here | why |
/// |---|---|---|---|
/// | a texture's device memory (`image_scheme`; buffers keep their blocks, `own_memory`) | a share of a 256 MiB block | an allocation of its own, of its size | with under 256 MiB of room left a block is refused, and every image, pool and buffer that needed a new one is not made (seen on an A14 iPad: black models, skipped draws, zeroed uniforms); and the blocks' unused parts were 60 to 440 MB |
/// | image arenas (`arena`) | 256 MiB each | not used | the same; an image's own memory goes back with it anyway |
/// | spare staging chunks kept (`queue`) | 32 (256 MiB) | 12 (96 MiB) | they were 256 MiB held for the next upload burst; fewer than the submissions in flight use makes new chunks every frame |
/// | spare scratch chunks kept | 4 (256 MiB) | 1 (8 MiB) | concurrent translation lanes each need scratch; oversized requests still get their full size |
pub fn small_memory() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        small_memory_of(std::env::var("NXGFX_SMALL_MEM").ok().as_deref(), cfg!(target_os = "ios"))
    })
}

/// `small_memory` from the switch's value and the target.
fn small_memory_of(switch: Option<&str>, ios: bool) -> bool {
    match switch.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => ios,
    }
}

/// `small` where memory is small, `usual` elsewhere.
pub fn small_or<T>(small: T, usual: T) -> T {
    if small_memory() {
        small
    } else {
        usual
    }
}

/// What has device memory of its own instead of a share of a block: (images, buffers). `NXGFX_OWN_MEM=images`,
/// `all` or `none`; default: images where memory is small, nothing elsewhere.
///
/// Buffers keep their blocks. With memory of their own (the first form of `small_memory`), an A14 iPad lost its
/// device 18 s in, at the title's first scene change: `MTLCommandBuffer ... execution failed (code 9): Invalid
/// Resource`. A buffer in a block outlives its `free`: the block's Metal buffer stays while anything else is in
/// it, so a binding that still names the freed range (a slot of the update-after-bind sets no draw reads any
/// more) names a live object. A buffer of its own is gone at its free, and Metal refuses a command buffer whose
/// argument buffers name it. The Mac's GPU did not refuse it (60 s under Metal's API validation, clean). The
/// textures are where the memory is (two thirds of the allocator), and an image's Metal texture always was its
/// own.
pub fn own_memory() -> (bool, bool) {
    static V: OnceLock<(bool, bool)> = OnceLock::new();
    *V.get_or_init(|| own_memory_of(std::env::var("NXGFX_OWN_MEM").ok().as_deref(), small_memory()))
}

/// `own_memory` from the switch's value and whether memory is small.
fn own_memory_of(switch: Option<&str>, small: bool) -> (bool, bool) {
    match switch.map(str::trim) {
        Some("all") => (true, true),
        Some("images") => (true, false),
        Some("none") => (false, false),
        _ => (small, false),
    }
}

/// How an image's memory is allocated: from the allocator's blocks, or as its own (`own_memory`).
pub fn image_scheme(image: ash::vk::Image) -> AllocationScheme {
    if own_memory().0 {
        AllocationScheme::DedicatedImage(image)
    } else {
        AllocationScheme::GpuAllocatorManaged
    }
}

/// The same for a buffer.
pub fn buffer_scheme(buffer: ash::vk::Buffer) -> AllocationScheme {
    if own_memory().1 {
        AllocationScheme::DedicatedBuffer(buffer)
    } else {
        AllocationScheme::GpuAllocatorManaged
    }
}

/// Bytes of host-visible (system) memory this layer's buffers hold, and allocations refused over the cap.
pub static HOST_LIVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static HOST_REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn host_cap() -> u64 {
    static V: OnceLock<u64> = OnceLock::new();
    *V.get_or_init(|| {
        if let Some(mb) = std::env::var("NXGFX_HOST_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            return if mb == 0 { u64::MAX } else { mb << 20 };
        }
        let total = total_phys();
        (8u64 << 30).min(if total > 0 { total / 4 } else { 8 << 30 })
    })
}

#[cfg(windows)]
pub(crate) fn total_phys() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { core::mem::zeroed() };
    m.dwLength = core::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        m.ullTotalPhys
    } else {
        0
    }
}
#[cfg(target_os = "linux")]
pub(crate) fn total_phys() -> u64 {
    nxrt::sys::total_memory()
}
#[cfg(target_vendor = "apple")]
pub(crate) fn total_phys() -> u64 {
    nxrt::sys::total_memory()
}
/// The web: what the page may hold, the linear memory's limit (a page cannot see the machine's memory).
#[cfg(target_os = "emscripten")]
pub(crate) fn total_phys() -> u64 {
    nxrt::web::LINEAR_LIMIT
}

/// Validation messages counted since the process started (errors, warnings).
pub fn validation_counts() -> (u64, u64) {
    use std::sync::atomic::Ordering;
    (
        VALIDATION_ERRORS.load(Ordering::Relaxed),
        VALIDATION_WARNINGS.load(Ordering::Relaxed),
    )
}
