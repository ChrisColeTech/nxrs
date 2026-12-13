//! Instance, physical device choice, logical device with the features the replay relies on, and the validation
//! message counters the tests read.

use ash::ext::debug_utils;
use ash::vk;
use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicU64, Ordering};

pub static VALIDATION_ERRORS: AtomicU64 = AtomicU64::new(0);
pub static VALIDATION_WARNINGS: AtomicU64 = AtomicU64::new(0);

unsafe extern "system" fn debug_cb(
    sev: vk::DebugUtilsMessageSeverityFlagsEXT,
    ty: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut c_void,
) -> vk::Bool32 {
    if ty.contains(vk::DebugUtilsMessageTypeFlagsEXT::DEVICE_ADDRESS_BINDING) {
        super::lost::on_binding(data);
        return vk::FALSE;
    }
    let msg = if data.is_null() || (*data).p_message.is_null() {
        String::from("?")
    } else {
        CStr::from_ptr((*data).p_message)
            .to_string_lossy()
            .into_owned()
    };
    if sev.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        VALIDATION_ERRORS.fetch_add(1, Ordering::Relaxed);
        crate::log::red(&format!("[vk] validation error: {msg}"));
    } else if sev.contains(vk::DebugUtilsMessageSeverityFlagsEXT::WARNING)
        && !ty.contains(vk::DebugUtilsMessageTypeFlagsEXT::GENERAL)
    {
        VALIDATION_WARNINGS.fetch_add(1, Ordering::Relaxed);
        // performance notes (GENERAL layouts are the design here) are counted, not logged
        if !ty.contains(vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE) {
            crate::vklog!("validation warning: {msg}");
        }
    }
    vk::FALSE
}

/// What the device offers that the replay picks paths by.
#[derive(Clone, Copy, Debug, Default)]
pub struct Caps {
    pub host_import: bool,
    pub import_align: u64,
    pub divisor: bool,
    /// VK_EXT_vertex_input_dynamic_state (the vertex layout set per draw); without it, the vertex input is baked into
    /// each graphics pipeline instead (the MoltenVK / KosmicKrisp static fallback, docs/43 R1).
    pub vin: bool,
    /// extended dynamic state 3's blend trio (enable, equation, write mask per attachment); MoltenVK lacks it, so the
    /// blend state is baked into each pipeline instead (the same static fallback, measured 2026-12-10).
    pub blend_dyn: bool,
    pub index_u8: bool,
    pub custom_border: bool,
    pub eds3_samples: bool,
    pub eds3_clip_neg: bool,
    pub eds3_clamp: bool,
    pub eds3_poly: bool,
    pub eds3_a2c: bool,
    pub eds3_logic_en: bool,
    pub eds3_sample_mask: bool,
    pub eds3_cons_raster: bool,
    pub logic_op_dyn: bool,
    pub patch_dyn: bool,
    pub timestamp_period: f32,
    pub uniform_align: u64,
    pub storage_align: u64,
    pub occlusion_precise: bool,
    pub depth_bounds: bool,
    /// VK_EXT_memory_budget: the device-local heap's budget and use (VRAM eviction, `image.rs vram_budget`)
    pub mem_budget: bool,
    /// dual-source blending (a pixel shader's output 1 as target 0's second source)
    pub dual_src: bool,
    /// acceleration structures and ray queries (NVN2 ray tracing, `vk/rt.rs`; `NXGFX_RT=0` off)
    pub rt: bool,
    /// VK_NV_device_diagnostic_checkpoints (vk/lost.rs)
    pub checkpoints: bool,
    /// VK_EXT_device_fault (vk/lost.rs)
    pub device_fault: bool,
    /// VK_EXT_mesh_shader's task and mesh stages (NVN2's DrawMeshTasks*)
    pub mesh: bool,
    /// VK_EXT_transform_feedback (NVN's transform feedback)
    pub xfb: bool,
    /// VK_KHR_push_descriptor (frame generation's LSFG passes)
    pub push_desc: bool,
    /// sparse 2D images with aliased residency on the graphics queue (sparse textures)
    pub sparse: bool,
    /// sparse residency buffers on the graphics queue (memory pools backed in granules on first use, `mem.rs`)
    pub sparse_buffer: bool,
    /// VK_EXT_graphics_pipeline_library with fast linking: a new pipeline is linked from parts compiled once each
    pub gpl: bool,
    /// buffer device addresses (raw global memory: the memory pool table's deltas)
    pub bda: bool,
    /// VK_EXT_descriptor_buffer: the replay's descriptor sets are written into buffers (`descbuf`)
    pub descbuf: bool,
    /// every descriptor type the stage sets hold is update-after-bind (Vulkan 1.2's
    /// `descriptorBinding*UpdateAfterBind` for uniform buffers, storage buffers, sampled images, storage images and
    /// both texel buffers; sampled images and storage images are required outright, so this is the other four): such
    /// sets a Metal-backed driver keeps in Metal argument buffers and holds to its per-stage update-after-bind limits
    /// (500000 / 1000000, measured MoltenVK 1.4.2) instead of the Metal-backed plain ones (16 samplers, 31 buffers),
    /// which the 176-binding stage sets never fit (docs/43 R16)
    pub stage_uab: bool,
    /// VK_EXT_robustness2 robustBufferAccess2 is enabled for this device
    pub robust_buffer_access2: bool,
    /// VK_EXT_robustness2 robustImageAccess2 is enabled for this device
    pub robust_image_access2: bool,
    /// what a texel buffer view's offset must be a multiple of
    pub texel_align: TexelAlign,
}

/// The rule for a texel buffer view's offset (VkBufferViewCreateInfo, and the address of a texel buffer descriptor).
/// Without VK_EXT_texel_buffer_alignment's feature (`relaxed` false) it is `minTexelBufferOffsetAlignment`; with it,
/// that limit no longer applies and the offset is a multiple of `<uniform|storage>TexelBufferOffsetAlignmentBytes`,
/// or, where the device reports `...SingleTexelAlignment`, of the lesser of that and the size of one texel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TexelAlign {
    pub legacy: u64,
    pub relaxed: bool,
    pub uniform_bytes: u64,
    pub uniform_single: bool,
    pub storage_bytes: u64,
    pub storage_single: bool,
}

impl TexelAlign {
    /// The alignment a view's offset needs, for a storage (else uniform) texel buffer of `texel_bytes` a texel.
    pub fn offset_alignment(&self, storage: bool, texel_bytes: u64) -> u64 {
        if !self.relaxed {
            return self.legacy.max(1);
        }
        let (bytes, single) = if storage {
            (self.storage_bytes, self.storage_single)
        } else {
            (self.uniform_bytes, self.uniform_single)
        };
        let a = if single && texel_bytes > 0 {
            bytes.min(texel_bytes)
        } else {
            bytes
        };
        a.max(1)
    }
}

pub struct Device {
    pub entry: ash::Entry,
    pub instance: ash::Instance,
    pub debug: Option<(debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    pub pdev: vk::PhysicalDevice,
    pub dev: ash::Device,
    pub qfam: u32,
    pub queue: vk::Queue,
    pub props: vk::PhysicalDeviceProperties,
    pub mem_props: vk::PhysicalDeviceMemoryProperties,
    pub caps: Caps,
    pub name: String,
    pub surface_i: ash::khr::surface::Instance,
    pub win32_i: ash::khr::win32_surface::Instance,
    pub swapchain: ash::khr::swapchain::Device,
    pub eds3: ash::ext::extended_dynamic_state3::Device,
    pub eds2: ash::ext::extended_dynamic_state2::Device,
    pub vin: ash::ext::vertex_input_dynamic_state::Device,
    pub emh: ash::ext::external_memory_host::Device,
    pub mesh: ash::ext::mesh_shader::Device,
    pub accel: ash::khr::acceleration_structure::Device,
    pub ck: ash::nv::device_diagnostic_checkpoints::Device,
    pub fault: ash::ext::device_fault::Device,
    pub xfb: ash::ext::transform_feedback::Device,
    pub push_desc: ash::khr::push_descriptor::Device,
    pub db: ash::ext::descriptor_buffer::Device,
    /// VK_EXT_descriptor_buffer's descriptor sizes and alignment
    pub db_props: vk::PhysicalDeviceDescriptorBufferPropertiesEXT<'static>,
}

fn env_on(name: &str) -> Option<bool> {
    std::env::var(name).ok().map(|v| v != "0" && !v.is_empty())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Robustness {
    buffer_access: bool,
    image_access: bool,
    buffer_access2: bool,
    image_access2: bool,
}

/// Selects the robustness features without depending on Vulkan structs or process-global environment state.
fn robustness_policy(
    vendor_id: u32,
    robust: Option<bool>,
    robust2: Option<bool>,
    has_robustness2: bool,
    buffer_access: bool,
    image_access: bool,
    buffer_access2: bool,
    image_access2: bool,
) -> Robustness {
    let base_on = robust.unwrap_or(vendor_id == 0x10de);
    let buffer_access = base_on && buffer_access;
    let image_access = base_on && image_access;
    // Preserve the existing requirement that v1 buffer robustness is active before enabling robustness2.
    let r2_on = has_robustness2 && buffer_access && robust2.unwrap_or(true);
    Robustness {
        buffer_access,
        image_access,
        buffer_access2: r2_on && buffer_access2,
        image_access2: r2_on && image_access2,
    }
}

/// The Vulkan loader: `ash::Entry::load` (the system's search), then the well-known Homebrew paths.
/// A program the game itself starts (oe::ExecuteProgram's successor) can end up with a dyld search
/// that has neither — measured: the main game loaded the loader from /usr/local/lib while its spawned
/// successor's search listed only /usr/lib. `NXGFX_VULKAN_LIB` names it outright.
#[cfg(not(any(target_os = "emscripten", target_os = "ios")))]
pub(crate) fn vulkan_entry() -> Result<ash::Entry, String> {
    if let Ok(p) = std::env::var("NXGFX_VULKAN_LIB") {
        if !p.trim().is_empty() {
            // SAFETY: the loader is kept for the process's lifetime; every handle made is released before exit
            return unsafe { ash::Entry::load_from(p.trim()) }
                .map_err(|e| format!("Vulkan loader (NXGFX_VULKAN_LIB={p}): {e}"));
        }
    }
    if let Ok(entry) = unsafe { ash::Entry::load() } {
        return Ok(entry);
    }
    #[cfg(target_os = "macos")]
    for p in ["/usr/local/lib/libvulkan.dylib", "/opt/homebrew/lib/libvulkan.dylib"] {
        // SAFETY: as above
        if let Ok(entry) = unsafe { ash::Entry::load_from(std::path::Path::new(p)) } {
            return Ok(entry);
        }
    }
    unsafe { ash::Entry::load() }.map_err(|e| format!("Vulkan loader: {e}"))
}

/// iOS has no Vulkan loader and an app may load no library from outside its bundle: MoltenVK is linked into the
/// executable (the static archives of `third_party/moltenvk`, graphics/build.rs) and its `vkGetInstanceProcAddr` is
/// the entry (docs/47 P3).
#[cfg(target_os = "ios")]
pub(crate) fn vulkan_entry() -> Result<ash::Entry, String> {
    extern "system" {
        fn vkGetInstanceProcAddr(
            instance: vk::Instance,
            name: *const std::ffi::c_char,
        ) -> vk::PFN_vkVoidFunction;
    }
    // SAFETY: MoltenVK's own entry point, linked statically and valid for the process's lifetime
    Ok(unsafe {
        ash::Entry::from_static_fn(ash::StaticFn {
            get_instance_proc_addr: vkGetInstanceProcAddr,
        })
    })
}

impl Device {
    pub fn new() -> Result<Device, String> {
        // before the driver is first called (MoltenVK reads its configuration from the environment then)
        super::framelog::before_instance();
        #[cfg(not(target_os = "emscripten"))]
        let entry = vulkan_entry()?;
        // the web build: the Vulkan device implemented on the page's WebGPU (crate::web)
        #[cfg(target_os = "emscripten")]
        let entry = crate::web::entry();
        let app = CString::new("RecompLauncherEngine").unwrap();
        let app_info = vk::ApplicationInfo::default()
            .application_name(&app)
            .engine_name(&app)
            .api_version(vk::API_VERSION_1_3);
        let layers_avail: Vec<String> = unsafe { entry.enumerate_instance_layer_properties() }
            .unwrap_or_default()
            .iter()
            .map(|l| {
                unsafe { CStr::from_ptr(l.layer_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let want_validation = env_on("NXGFX_VALIDATION").unwrap_or(false);
        let val_name = CString::new("VK_LAYER_KHRONOS_validation").unwrap();
        let mut layers = vec![];
        if want_validation {
            if layers_avail
                .iter()
                .any(|l| l == "VK_LAYER_KHRONOS_validation")
            {
                layers.push(val_name.as_ptr());
            } else {
                crate::log::red(
                    "NXGFX_VALIDATION is set but VK_LAYER_KHRONOS_validation is not installed",
                );
            }
        }
        let mut exts = vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::khr::get_surface_capabilities2::NAME.as_ptr(),
        ];
        // Windows: the Win32 surface; Linux: the window systems' surfaces; macOS: Metal (and the portability
        // enumeration, so a portability driver like MoltenVK or KosmicKrisp is not hidden by the loader). The list is
        // filtered below against what the driver actually has.
        #[cfg(windows)]
        exts.push(ash::khr::win32_surface::NAME.as_ptr());
        #[cfg(target_os = "linux")]
        exts.extend([
            ash::khr::xlib_surface::NAME.as_ptr(),
            ash::khr::xcb_surface::NAME.as_ptr(),
            ash::khr::wayland_surface::NAME.as_ptr(),
        ]);
        #[cfg(target_vendor = "apple")]
        exts.extend([
            ash::ext::metal_surface::NAME.as_ptr(),
            ash::khr::portability_enumeration::NAME.as_ptr(),
        ]);
        let inst_exts: Vec<String> = unsafe { entry.enumerate_instance_extension_properties(None) }
            .unwrap_or_default()
            .iter()
            .map(|e| {
                unsafe { CStr::from_ptr(e.extension_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let has_debug = inst_exts.iter().any(|e| e == "VK_EXT_debug_utils");
        if has_debug {
            exts.push(debug_utils::NAME.as_ptr());
        }
        exts.retain(|e| {
            let s = unsafe { CStr::from_ptr(*e) }.to_string_lossy().into_owned();
            inst_exts.contains(&s)
        });
        let mut dbg_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
            .message_severity(
                vk::DebugUtilsMessageSeverityFlagsEXT::ERROR
                    | vk::DebugUtilsMessageSeverityFlagsEXT::WARNING,
            )
            .message_type(
                vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                    | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                    | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
            )
            .pfn_user_callback(Some(debug_cb));
        let mut ci = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_layer_names(&layers)
            .enabled_extension_names(&exts);
        // a portability driver (MoltenVK / KosmicKrisp) is enumerated only when its extension was enabled and this
        // flag is set; the loader hides it otherwise.
        let ports = inst_exts
            .iter()
            .any(|e| e == ash::khr::portability_enumeration::NAME.to_str().unwrap_or_default());
        if ports && cfg!(target_vendor = "apple") {
            ci = ci.flags(vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR);
        }
        let addr_report = has_debug && super::lost::addr_report_wanted();
        if addr_report {
            dbg_info = dbg_info
                .message_type(
                    dbg_info.message_type
                        | vk::DebugUtilsMessageTypeFlagsEXT::DEVICE_ADDRESS_BINDING,
                )
                .message_severity(
                    dbg_info.message_severity | vk::DebugUtilsMessageSeverityFlagsEXT::INFO,
                );
        }
        if has_debug && (!layers.is_empty() || addr_report) {
            ci = ci.push_next(&mut dbg_info);
        }
        let instance = unsafe { entry.create_instance(&ci, None) }
            .map_err(|e| format!("vkCreateInstance: {e}"))?;
        let debug = if has_debug && (!layers.is_empty() || addr_report) {
            let du = debug_utils::Instance::new(&entry, &instance);
            let m = unsafe { du.create_debug_utils_messenger(&dbg_info, None) }
                .map_err(|e| format!("debug messenger: {e}"))?;
            Some((du, m))
        } else {
            None
        };

        // The device: NXGFX_GPU names one — its index in Vulkan's device list ("1"), needed when two GPUs share a
        // name, or a substring of its name — else the discrete GPU with the most local memory (the first on a tie).
        let pdevs = unsafe { instance.enumerate_physical_devices() }.map_err(|e| format!("{e}"))?;
        let want = std::env::var("NXGFX_GPU").ok();
        let want_index = want.as_deref().and_then(|w| w.trim().parse::<usize>().ok());
        let mut best: Option<(vk::PhysicalDevice, u64)> = None;
        for (i, &p) in pdevs.iter().enumerate() {
            let pr = unsafe { instance.get_physical_device_properties(p) };
            if pr.api_version < vk::API_VERSION_1_3 {
                continue;
            }
            let name = unsafe { CStr::from_ptr(pr.device_name.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            let mp = unsafe { instance.get_physical_device_memory_properties(p) };
            let local: u64 = mp.memory_heaps[..mp.memory_heap_count as usize]
                .iter()
                .filter(|h| h.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
                .map(|h| h.size)
                .sum();
            let mut score = local;
            if pr.device_type == vk::PhysicalDeviceType::DISCRETE_GPU {
                score += 1 << 50;
            }
            let named = match (want_index, &want) {
                (Some(n), _) => n == i,
                (None, Some(w)) => name.to_lowercase().contains(&w.to_lowercase()),
                (None, None) => false,
            };
            if named {
                score += 1 << 60;
            }
            if best.is_none_or(|b| score > b.1) {
                best = Some((p, score));
            }
        }
        let pdev = best.ok_or("no Vulkan 1.3 device")?.0;
        let pidx = pdevs.iter().position(|&p| p == pdev).unwrap_or(0);
        let props = unsafe { instance.get_physical_device_properties(pdev) };
        let mem_props = unsafe { instance.get_physical_device_memory_properties(pdev) };
        let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        let qfams = unsafe { instance.get_physical_device_queue_family_properties(pdev) };
        let qfam = qfams
            .iter()
            .position(|q| {
                q.queue_flags
                    .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
            })
            .ok_or("no graphics queue")? as u32;

        let dev_exts: Vec<String> = unsafe { instance.enumerate_device_extension_properties(pdev) }
            .unwrap_or_default()
            .iter()
            .map(|e| {
                unsafe { CStr::from_ptr(e.extension_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let has = |n: &CStr| dev_exts.iter().any(|e| e.as_str() == n.to_str().unwrap());
        // VK_KHR_portability_subset: a Metal-backed driver requires it when the device is created; a desktop driver
        // never advertises it, so it is enabled only when present (docs/43 R1).
        let required: [&CStr; 4] = [
            ash::khr::swapchain::NAME,
            ash::ext::extended_dynamic_state2::NAME,
            ash::ext::extended_dynamic_state3::NAME,
            ash::ext::depth_clip_control::NAME,
        ];
        for r in required {
            if !has(r) {
                return Err(format!("device {name} lacks {}", r.to_string_lossy()));
            }
        }
        let mut dexts: Vec<*const core::ffi::c_char> =
            required.iter().map(|n| n.as_ptr()).collect();
        let optional: [&CStr; 25] = [
            ash::ext::vertex_input_dynamic_state::NAME,
            ash::khr::portability_subset::NAME,
            ash::ext::texel_buffer_alignment::NAME,
            ash::ext::robustness2::NAME,
            ash::ext::device_address_binding_report::NAME,
            ash::nv::device_diagnostic_checkpoints::NAME,
            ash::ext::device_fault::NAME,
            ash::khr::acceleration_structure::NAME,
            ash::khr::ray_query::NAME,
            ash::khr::deferred_host_operations::NAME,
            ash::ext::memory_budget::NAME,
            ash::ext::descriptor_buffer::NAME,
            ash::khr::pipeline_library::NAME,
            ash::ext::graphics_pipeline_library::NAME,
            ash::khr::push_descriptor::NAME,
            ash::ext::external_memory_host::NAME,
            ash::ext::vertex_attribute_divisor::NAME,
            ash::ext::index_type_uint8::NAME,
            ash::ext::custom_border_color::NAME,
            ash::ext::fragment_shader_interlock::NAME,
            ash::ext::mesh_shader::NAME,
            ash::ext::transform_feedback::NAME,
            ash::nv::geometry_shader_passthrough::NAME,
            ash::nv::viewport_array2::NAME,
            ash::ext::conservative_rasterization::NAME,
        ];
        for o in optional {
            if has(o) {
                dexts.push(o.as_ptr());
            }
        }

        // Features: query what the extensions offer, enable what the replay uses.
        let mut f_eds2 = vk::PhysicalDeviceExtendedDynamicState2FeaturesEXT::default();
        let mut f_eds3 = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default();
        let mut f_vin = vk::PhysicalDeviceVertexInputDynamicStateFeaturesEXT::default();
        let mut f_dcc = vk::PhysicalDeviceDepthClipControlFeaturesEXT::default();
        let mut f_div = vk::PhysicalDeviceVertexAttributeDivisorFeaturesEXT::default();
        let mut f_u8 = vk::PhysicalDeviceIndexTypeUint8FeaturesEXT::default();
        let mut f_cb = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default();
        let mut f_il = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default();
        let mut f_ms = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
        let mut f_xfb = vk::PhysicalDeviceTransformFeedbackFeaturesEXT::default();
        let mut f_gpl = vk::PhysicalDeviceGraphicsPipelineLibraryFeaturesEXT::default();
        let mut f_db = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default();
        let mut f_as = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
        let mut f_rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
        let mut f_fault = vk::PhysicalDeviceFaultFeaturesEXT::default();
        let mut f_abr = vk::PhysicalDeviceAddressBindingReportFeaturesEXT::default();
        let mut f_r2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
        let mut f_tba = vk::PhysicalDeviceTexelBufferAlignmentFeaturesEXT::default();
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut f11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut f2 = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut f11)
            .push_next(&mut f12)
            .push_next(&mut f13)
            .push_next(&mut f_eds2)
            .push_next(&mut f_eds3)
            .push_next(&mut f_vin)
            .push_next(&mut f_dcc)
            .push_next(&mut f_div)
            .push_next(&mut f_u8)
            .push_next(&mut f_cb)
            .push_next(&mut f_il)
            .push_next(&mut f_ms)
            .push_next(&mut f_xfb)
            .push_next(&mut f_gpl)
            .push_next(&mut f_db)
            .push_next(&mut f_as)
            .push_next(&mut f_rq)
            .push_next(&mut f_fault)
            .push_next(&mut f_abr)
            .push_next(&mut f_r2)
            .push_next(&mut f_tba);
        unsafe { instance.get_physical_device_features2(pdev, &mut f2) };
        let base = f2.features;
        let abr = addr_report
            && has(ash::ext::device_address_binding_report::NAME)
            && f_abr.report_address_binding != 0;
        let need = |ok: u32, what: &str| -> Result<(), String> {
            if ok != 0 {
                Ok(())
            } else {
                Err(format!("device {name} lacks {what}"))
            }
        };
        need(f13.dynamic_rendering, "dynamicRendering")?;
        need(f13.synchronization2, "synchronization2")?;
        super::spvfix::DEMOTE.store(
            f13.shader_demote_to_helper_invocation != 0,
            std::sync::atomic::Ordering::Relaxed,
        );
        super::spvfix::ZERO_WG.store(
            f13.shader_zero_initialize_workgroup_memory != 0,
            std::sync::atomic::Ordering::Relaxed,
        );
        need(f12.timeline_semaphore, "timelineSemaphore")?;
        need(
            f12.descriptor_binding_partially_bound,
            "descriptorBindingPartiallyBound",
        )?;
        need(
            f12.descriptor_binding_sampled_image_update_after_bind,
            "descriptorBindingSampledImageUpdateAfterBind",
        )?;
        need(
            f12.descriptor_binding_storage_image_update_after_bind,
            "descriptorBindingStorageImageUpdateAfterBind",
        )?;
        need(f12.runtime_descriptor_array, "runtimeDescriptorArray")?;
        need(f_dcc.depth_clip_control, "depthClipControl")?;
        // the blend trio of VK_EXT_extended_dynamic_state3 (enable, equation, write mask): MoltenVK supports the
        // extension but not these three, so the blend state falls back into the pipeline (the static-vin pattern,
        // docs/43 R1) — `caps.blend_dyn` is the dynamic form's switch
        let blend_dyn = has(ash::ext::extended_dynamic_state3::NAME)
            && f_eds3.extended_dynamic_state3_color_blend_enable != 0
            && f_eds3.extended_dynamic_state3_color_blend_equation != 0
            && f_eds3.extended_dynamic_state3_color_write_mask != 0;

        let caps_eds3 = f_eds3;
        let robustness = robustness_policy(
            props.vendor_id,
            env_on("NXGFX_ROBUST"),
            env_on("NXGFX_ROBUST2"),
            has(ash::ext::robustness2::NAME),
            base.robust_buffer_access != 0,
            f13.robust_image_access != 0,
            f_r2.robust_buffer_access2 != 0,
            f_r2.robust_image_access2 != 0,
        );
        let mut caps = Caps {
            divisor: has(ash::ext::vertex_attribute_divisor::NAME)
                && f_div.vertex_attribute_instance_rate_divisor != 0,
            vin: has(ash::ext::vertex_input_dynamic_state::NAME)
                && f_vin.vertex_input_dynamic_state != 0,
            blend_dyn,
            index_u8: has(ash::ext::index_type_uint8::NAME) && f_u8.index_type_uint8 != 0,
            custom_border: has(ash::ext::custom_border_color::NAME)
                && f_cb.custom_border_colors != 0,
            eds3_samples: caps_eds3.extended_dynamic_state3_rasterization_samples != 0,
            eds3_clip_neg: caps_eds3.extended_dynamic_state3_depth_clip_negative_one_to_one != 0,
            eds3_clamp: caps_eds3.extended_dynamic_state3_depth_clamp_enable != 0
                && base.depth_clamp != 0,
            eds3_poly: caps_eds3.extended_dynamic_state3_polygon_mode != 0
                && base.fill_mode_non_solid != 0,
            eds3_a2c: caps_eds3.extended_dynamic_state3_alpha_to_coverage_enable != 0,
            eds3_logic_en: caps_eds3.extended_dynamic_state3_logic_op_enable != 0
                && base.logic_op != 0,
            eds3_sample_mask: caps_eds3.extended_dynamic_state3_sample_mask != 0,
            eds3_cons_raster: has(ash::ext::conservative_rasterization::NAME)
                && caps_eds3.extended_dynamic_state3_conservative_rasterization_mode != 0,
            logic_op_dyn: f_eds2.extended_dynamic_state2_logic_op != 0 && base.logic_op != 0,
            patch_dyn: f_eds2.extended_dynamic_state2_patch_control_points != 0
                && base.tessellation_shader != 0,
            timestamp_period: {
                super::shader::CLIP_CULL_LIMIT.store(
                    props.limits.max_combined_clip_and_cull_distances,
                    std::sync::atomic::Ordering::Relaxed,
                );
                props.limits.timestamp_period
            },
            uniform_align: props.limits.min_uniform_buffer_offset_alignment,
            storage_align: props.limits.min_storage_buffer_offset_alignment,
            occlusion_precise: base.occlusion_query_precise != 0,
            depth_bounds: base.depth_bounds != 0,
            dual_src: base.dual_src_blend != 0,
            rt: has(ash::khr::acceleration_structure::NAME)
                && has(ash::khr::ray_query::NAME)
                && has(ash::khr::deferred_host_operations::NAME)
                && f_as.acceleration_structure != 0
                && f_rq.ray_query != 0
                && f12.buffer_device_address != 0
                && env_on("NXGFX_RT").unwrap_or(true),
            checkpoints: has(ash::nv::device_diagnostic_checkpoints::NAME)
                && super::lost::level() > 0,
            device_fault: has(ash::ext::device_fault::NAME) && f_fault.device_fault != 0,
            mem_budget: has(ash::ext::memory_budget::NAME),
            mesh: has(ash::ext::mesh_shader::NAME)
                && f_ms.mesh_shader != 0
                && f_ms.task_shader != 0
                && env_on("NXGFX_MESH").unwrap_or(true),
            xfb: has(ash::ext::transform_feedback::NAME) && f_xfb.transform_feedback != 0,
            push_desc: has(ash::khr::push_descriptor::NAME),
            bda: f12.buffer_device_address != 0,
            stage_uab: f12.descriptor_binding_uniform_buffer_update_after_bind != 0
                && f12.descriptor_binding_storage_buffer_update_after_bind != 0
                && f12.descriptor_binding_uniform_texel_buffer_update_after_bind != 0
                && f12.descriptor_binding_storage_texel_buffer_update_after_bind != 0,
            descbuf: has(ash::ext::descriptor_buffer::NAME)
                && f_db.descriptor_buffer != 0
                && f12.buffer_device_address != 0
                && env_on("NXGFX_DESCBUF").unwrap_or(true),
            robust_buffer_access2: robustness.buffer_access2,
            robust_image_access2: robustness.image_access2,
            gpl: has(ash::ext::graphics_pipeline_library::NAME)
                && has(ash::khr::pipeline_library::NAME)
                && f_gpl.graphics_pipeline_library != 0
                && {
                    let mut gp = vk::PhysicalDeviceGraphicsPipelineLibraryPropertiesEXT::default();
                    let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut gp);
                    unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
                    gp.graphics_pipeline_library_fast_linking != 0
                }
                && env_on("NXGFX_GPL").unwrap_or(true),
            sparse: base.sparse_binding != 0
                && base.sparse_residency_image2_d != 0
                && base.sparse_residency_aliased != 0
                && qfams[qfam as usize]
                    .queue_flags
                    .contains(vk::QueueFlags::SPARSE_BINDING),
            sparse_buffer: base.sparse_binding != 0
                && base.sparse_residency_buffer != 0
                && qfams[qfam as usize]
                    .queue_flags
                    .contains(vk::QueueFlags::SPARSE_BINDING),
            texel_align: {
                let mut a = TexelAlign {
                    legacy: props.limits.min_texel_buffer_offset_alignment,
                    ..Default::default()
                };
                if has(ash::ext::texel_buffer_alignment::NAME) && f_tba.texel_buffer_alignment != 0
                {
                    let mut tp = vk::PhysicalDeviceTexelBufferAlignmentProperties::default();
                    let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut tp);
                    unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
                    a.relaxed = true;
                    a.uniform_bytes = tp.uniform_texel_buffer_offset_alignment_bytes;
                    a.uniform_single = tp.uniform_texel_buffer_offset_single_texel_alignment != 0;
                    a.storage_bytes = tp.storage_texel_buffer_offset_alignment_bytes;
                    a.storage_single = tp.storage_texel_buffer_offset_single_texel_alignment != 0;
                }
                a
            },
            ..Default::default()
        };
        if has(ash::ext::external_memory_host::NAME) {
            let mut emp = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
            let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut emp);
            unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
            caps.host_import = true;
            caps.import_align = emp.min_imported_host_pointer_alignment;
        }

        // Enable: exactly the queried support for the parts we use.
        // with robustBufferAccess on, buffer descriptors in descriptor buffers are written at the robust sizes (`desc_size`)
        ROBUST_BUFFERS.store(
            robustness.buffer_access,
            std::sync::atomic::Ordering::Relaxed,
        );
        let en_base = vk::PhysicalDeviceFeatures {
            // reads past a bound buffer's range return in-range data or zero instead of faulting the GPU: on by default on
            // NVIDIA (as Ryujinx). Mario Kart World's GPU resets were a task shader's read of 0xca19c6000 (a device
            // fault report of lane K's run 20261120-040222-K-mkw13-demote). NXGFX_ROBUST=0 off, =1 on other GPUs too
            robust_buffer_access: if robustness.buffer_access {
                vk::TRUE
            } else {
                vk::FALSE
            },
            independent_blend: base.independent_blend,
            geometry_shader: base.geometry_shader,
            tessellation_shader: base.tessellation_shader,
            dual_src_blend: base.dual_src_blend,
            logic_op: base.logic_op,
            multi_draw_indirect: base.multi_draw_indirect,
            depth_clamp: base.depth_clamp,
            depth_bias_clamp: base.depth_bias_clamp,
            depth_bounds: base.depth_bounds,
            fill_mode_non_solid: base.fill_mode_non_solid,
            wide_lines: base.wide_lines,
            large_points: base.large_points,
            sampler_anisotropy: base.sampler_anisotropy,
            texture_compression_bc: base.texture_compression_bc,
            occlusion_query_precise: base.occlusion_query_precise,
            vertex_pipeline_stores_and_atomics: base.vertex_pipeline_stores_and_atomics,
            fragment_stores_and_atomics: base.fragment_stores_and_atomics,
            sparse_binding: base.sparse_binding,
            sparse_residency_image2_d: base.sparse_residency_image2_d,
            sparse_residency_buffer: base.sparse_residency_buffer,
            sparse_residency_aliased: base.sparse_residency_aliased,
            shader_image_gather_extended: base.shader_image_gather_extended,
            shader_storage_image_extended_formats: base.shader_storage_image_extended_formats,
            shader_storage_image_read_without_format: base.shader_storage_image_read_without_format,
            shader_storage_image_write_without_format: base
                .shader_storage_image_write_without_format,
            shader_clip_distance: base.shader_clip_distance,
            shader_cull_distance: base.shader_cull_distance,
            shader_float64: base.shader_float64,
            shader_int64: base.shader_int64,
            shader_int16: base.shader_int16,
            image_cube_array: base.image_cube_array,
            sample_rate_shading: base.sample_rate_shading,
            ..Default::default()
        };
        let mut e11 = vk::PhysicalDeviceVulkan11Features::default()
            .shader_draw_parameters(f11.shader_draw_parameters != 0);
        let mut e12 = vk::PhysicalDeviceVulkan12Features::default()
            .timeline_semaphore(true)
            // the umbrella bit only where the device reports it: it says the whole VK_EXT_descriptor_indexing set is
            // there, which a device with the four features this engine needs (checked above) may still not have
            // (MoltenVK on the iOS simulator's GPU: vkCreateDevice refused "the 10th flag", docs/waves/IOS-IPA.md)
            .descriptor_indexing(f12.descriptor_indexing != 0)
            .descriptor_binding_partially_bound(true)
            .descriptor_binding_sampled_image_update_after_bind(true)
            .descriptor_binding_storage_image_update_after_bind(true)
            .descriptor_binding_uniform_buffer_update_after_bind(
                f12.descriptor_binding_uniform_buffer_update_after_bind != 0,
            )
            .descriptor_binding_storage_buffer_update_after_bind(
                f12.descriptor_binding_storage_buffer_update_after_bind != 0,
            )
            .descriptor_binding_uniform_texel_buffer_update_after_bind(
                f12.descriptor_binding_uniform_texel_buffer_update_after_bind != 0,
            )
            .descriptor_binding_storage_texel_buffer_update_after_bind(
                f12.descriptor_binding_storage_texel_buffer_update_after_bind != 0,
            )
            .descriptor_binding_update_unused_while_pending(
                f12.descriptor_binding_update_unused_while_pending != 0,
            )
            .runtime_descriptor_array(true)
            .shader_sampled_image_array_non_uniform_indexing(
                f12.shader_sampled_image_array_non_uniform_indexing != 0,
            )
            .shader_storage_image_array_non_uniform_indexing(
                f12.shader_storage_image_array_non_uniform_indexing != 0,
            )
            .scalar_block_layout(f12.scalar_block_layout != 0)
            .shader_float16(f12.shader_float16 != 0)
            .shader_int8(f12.shader_int8 != 0)
            .storage_buffer8_bit_access(f12.storage_buffer8_bit_access != 0)
            .uniform_and_storage_buffer8_bit_access(f12.uniform_and_storage_buffer8_bit_access != 0)
            .host_query_reset(f12.host_query_reset != 0)
            .draw_indirect_count(f12.draw_indirect_count != 0)
            .buffer_device_address(f12.buffer_device_address != 0)
            .sampler_filter_minmax(f12.sampler_filter_minmax != 0)
            .sampler_mirror_clamp_to_edge(f12.sampler_mirror_clamp_to_edge != 0);
        let mut e13 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true)
            .maintenance4(f13.maintenance4 != 0)
            .shader_demote_to_helper_invocation(f13.shader_demote_to_helper_invocation != 0)
            .shader_zero_initialize_workgroup_memory(
                f13.shader_zero_initialize_workgroup_memory != 0,
            )
            // image stores past an image's size are discarded, as the console's surface stores ignore them: MKW 1.8.0's
            // cube-map mip pass (881a4d611e825d6c) runs the same 2x2x6 groups for every level, down to 2x2, and lost the
            // device with an invalid write (lane K); mkw-recomp enables every feature the driver offers
            .robust_image_access(robustness.image_access);
        let mut e_eds2 = vk::PhysicalDeviceExtendedDynamicState2FeaturesEXT::default()
            .extended_dynamic_state2(true)
            .extended_dynamic_state2_logic_op(caps.logic_op_dyn)
            .extended_dynamic_state2_patch_control_points(caps.patch_dyn);
        let mut e_eds3 = vk::PhysicalDeviceExtendedDynamicState3FeaturesEXT::default()
            .extended_dynamic_state3_color_blend_enable(caps.blend_dyn)
            .extended_dynamic_state3_color_blend_equation(caps.blend_dyn)
            .extended_dynamic_state3_color_write_mask(caps.blend_dyn)
            .extended_dynamic_state3_rasterization_samples(caps.eds3_samples)
            .extended_dynamic_state3_sample_mask(caps.eds3_sample_mask)
            .extended_dynamic_state3_depth_clip_negative_one_to_one(caps.eds3_clip_neg)
            .extended_dynamic_state3_depth_clamp_enable(caps.eds3_clamp)
            .extended_dynamic_state3_polygon_mode(caps.eds3_poly)
            .extended_dynamic_state3_alpha_to_coverage_enable(caps.eds3_a2c)
            .extended_dynamic_state3_logic_op_enable(caps.eds3_logic_en);
        e_eds3.extended_dynamic_state3_conservative_rasterization_mode =
            caps.eds3_cons_raster as vk::Bool32;
        let mut e_vin = vk::PhysicalDeviceVertexInputDynamicStateFeaturesEXT::default()
            .vertex_input_dynamic_state(caps.vin);
        let mut e_dcc =
            vk::PhysicalDeviceDepthClipControlFeaturesEXT::default().depth_clip_control(true);
        let mut e_div = vk::PhysicalDeviceVertexAttributeDivisorFeaturesEXT::default()
            .vertex_attribute_instance_rate_divisor(caps.divisor)
            .vertex_attribute_instance_rate_zero_divisor(
                caps.divisor && f_div.vertex_attribute_instance_rate_zero_divisor != 0,
            );
        let mut e_u8 =
            vk::PhysicalDeviceIndexTypeUint8FeaturesEXT::default().index_type_uint8(caps.index_u8);
        let mut e_cb = vk::PhysicalDeviceCustomBorderColorFeaturesEXT::default()
            .custom_border_colors(caps.custom_border)
            .custom_border_color_without_format(
                caps.custom_border && f_cb.custom_border_color_without_format != 0,
            );
        // the translator's fragment shaders order their framebuffer reads with pixel interlock
        let mut e_il = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default()
            .fragment_shader_pixel_interlock(f_il.fragment_shader_pixel_interlock != 0)
            .fragment_shader_sample_interlock(f_il.fragment_shader_sample_interlock != 0);
        if !caps.mesh {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::mesh_shader::NAME);
        }
        if !caps.xfb {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::transform_feedback::NAME);
        }
        // task and mesh shaders alone (multiview, shading rate and queries would need features not enabled here)
        let mut e_ms = vk::PhysicalDeviceMeshShaderFeaturesEXT::default()
            .mesh_shader(caps.mesh)
            .task_shader(caps.mesh);
        let mut e_gpl = vk::PhysicalDeviceGraphicsPipelineLibraryFeaturesEXT::default()
            .graphics_pipeline_library(caps.gpl);
        let mut e_db = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default()
            .descriptor_buffer(caps.descbuf);
        if !caps.descbuf {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::descriptor_buffer::NAME);
        }
        let mut db_props = vk::PhysicalDeviceDescriptorBufferPropertiesEXT::default();
        if caps.descbuf {
            let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut db_props);
            unsafe { instance.get_physical_device_properties2(pdev, &mut p2) };
            db_props.p_next = core::ptr::null_mut();
        }
        if !caps.gpl {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::graphics_pipeline_library::NAME && unsafe { CStr::from_ptr(n) } != ash::khr::pipeline_library::NAME);
        }
        let mut e_fault = vk::PhysicalDeviceFaultFeaturesEXT::default().device_fault(true);
        if !caps.checkpoints {
            dexts.retain(
                |&n| unsafe { CStr::from_ptr(n) } != ash::nv::device_diagnostic_checkpoints::NAME,
            );
        }
        if !caps.device_fault {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::device_fault::NAME);
        }
        let mut e_abr = vk::PhysicalDeviceAddressBindingReportFeaturesEXT::default()
            .report_address_binding(true);
        // VK_EXT_robustness2 (with robust access on, NVIDIA by default; NXGFX_ROBUST2=0 off): every buffer access held to
        // its descriptor's range (reads past it give zero, writes are dropped), images likewise. robustBufferAccess (v1)
        // only holds an access to the memory bound to the buffer: MKW's task shaders index a game-sized ring of 48-byte
        // records in a storage buffer with counts from the game's constants, and their device losses were reads ~5.3 MB
        // past a binding into a freed range (lane K3)
        let mut e_r2 = vk::PhysicalDeviceRobustness2FeaturesEXT::default()
            .robust_buffer_access2(caps.robust_buffer_access2)
            .robust_image_access2(caps.robust_image_access2);
        if !(caps.robust_buffer_access2 || caps.robust_image_access2) {
            dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != ash::ext::robustness2::NAME);
        }
        crate::vklog!(
            "robustness: buffer access {} (v2 {}), image access {} (v2 {})",
            robustness.buffer_access,
            caps.robust_buffer_access2,
            robustness.image_access,
            caps.robust_image_access2
        );
        if !abr {
            dexts.retain(
                |&n| unsafe { CStr::from_ptr(n) } != ash::ext::device_address_binding_report::NAME,
            );
        }
        let mut e_tba = vk::PhysicalDeviceTexelBufferAlignmentFeaturesEXT::default()
            .texel_buffer_alignment(true);
        if !caps.texel_align.relaxed {
            dexts.retain(
                |&n| unsafe { CStr::from_ptr(n) } != ash::ext::texel_buffer_alignment::NAME,
            );
        }
        crate::vklog!("texel buffer offsets: {:?}", caps.texel_align);
        let mut e_as = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default()
            .acceleration_structure(true);
        let mut e_rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
        if !caps.rt {
            for x in [
                ash::khr::acceleration_structure::NAME,
                ash::khr::ray_query::NAME,
                ash::khr::deferred_host_operations::NAME,
            ] {
                dexts.retain(|&n| unsafe { CStr::from_ptr(n) } != x);
            }
        }
        let mut e_xfb = vk::PhysicalDeviceTransformFeedbackFeaturesEXT::default()
            .transform_feedback(caps.xfb)
            .geometry_streams(caps.xfb && f_xfb.geometry_streams != 0);
        let prio = [1.0f32];
        let qci = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(qfam)
            .queue_priorities(&prio)];
        let mut dci = vk::DeviceCreateInfo::default()
            .queue_create_infos(&qci)
            .enabled_extension_names(&dexts)
            .enabled_features(&en_base)
            .push_next(&mut e11)
            .push_next(&mut e12)
            .push_next(&mut e13)
            .push_next(&mut e_eds2)
            .push_next(&mut e_eds3)
            .push_next(&mut e_dcc);
        if caps.vin {
            dci = dci.push_next(&mut e_vin);
        }
        if has(ash::ext::vertex_attribute_divisor::NAME) {
            dci = dci.push_next(&mut e_div);
        }
        if has(ash::ext::index_type_uint8::NAME) {
            dci = dci.push_next(&mut e_u8);
        }
        if has(ash::ext::custom_border_color::NAME) {
            dci = dci.push_next(&mut e_cb);
        }
        if has(ash::ext::fragment_shader_interlock::NAME) {
            dci = dci.push_next(&mut e_il);
        }
        if caps.mesh {
            dci = dci.push_next(&mut e_ms);
        }
        if caps.gpl {
            dci = dci.push_next(&mut e_gpl);
        }
        if caps.descbuf {
            dci = dci.push_next(&mut e_db);
        }
        if caps.xfb {
            dci = dci.push_next(&mut e_xfb);
        }
        if caps.texel_align.relaxed {
            dci = dci.push_next(&mut e_tba);
        }
        if caps.rt {
            dci = dci.push_next(&mut e_as).push_next(&mut e_rq);
        }
        if caps.device_fault {
            dci = dci.push_next(&mut e_fault);
        }
        if caps.robust_buffer_access2 || caps.robust_image_access2 {
            dci = dci.push_next(&mut e_r2);
        }
        if abr {
            dci = dci.push_next(&mut e_abr);
            crate::vklog!("device address binding report on (the memory a faulting address belonged to is named on a device loss)");
        }
        let dev = unsafe { instance.create_device(pdev, &dci, None) }
            .map_err(|e| format!("vkCreateDevice: {e}"))?;
        let queue = unsafe { dev.get_device_queue(qfam, 0) };
        // deferred recording: the device and its loaders through the shims (vk/defer.rs)
        let shadow =
            super::defer::wanted().then(|| super::defer::shadow_instance(&instance, dev.handle()));
        let dev = match &shadow {
            Some(s) => unsafe { ash::Device::load(s.fp_v1_0(), dev.handle()) },
            None => dev,
        };
        let li = shadow.as_ref().unwrap_or(&instance);
        crate::vklog!(
            "device {pidx} {name} (Vulkan {}.{}.{}), validation {}, host import {} (align {:#x}), divisor {}, index u8 {}, mesh shaders {}, transform feedback {}, pipeline libraries {}, descriptor buffers {}",
            vk::api_version_major(props.api_version),
            vk::api_version_minor(props.api_version),
            vk::api_version_patch(props.api_version),
            if debug.is_some() { "on" } else { "off" },
            caps.host_import,
            caps.import_align,
            caps.divisor,
            caps.index_u8,
            caps.mesh,
            caps.xfb,
            caps.gpl,
            caps.descbuf
        );
        Ok(Device {
            surface_i: ash::khr::surface::Instance::new(&entry, &instance),
            win32_i: ash::khr::win32_surface::Instance::new(&entry, &instance),
            swapchain: ash::khr::swapchain::Device::new(li, &dev),
            eds3: ash::ext::extended_dynamic_state3::Device::new(li, &dev),
            eds2: ash::ext::extended_dynamic_state2::Device::new(li, &dev),
            vin: ash::ext::vertex_input_dynamic_state::Device::new(li, &dev),
            emh: ash::ext::external_memory_host::Device::new(li, &dev),
            mesh: ash::ext::mesh_shader::Device::new(li, &dev),
            accel: ash::khr::acceleration_structure::Device::new(li, &dev),
            ck: ash::nv::device_diagnostic_checkpoints::Device::new(li, &dev),
            fault: ash::ext::device_fault::Device::new(li, &dev),
            xfb: ash::ext::transform_feedback::Device::new(li, &dev),
            push_desc: ash::khr::push_descriptor::Device::new(li, &dev),
            db: ash::ext::descriptor_buffer::Device::new(li, &dev),
            db_props,
            entry,
            instance,
            debug,
            pdev,
            dev,
            qfam,
            queue,
            props,
            mem_props,
            caps,
            name,
        })
    }

    pub fn format_features(&self, f: vk::Format) -> vk::FormatFeatureFlags {
        unsafe {
            self.instance
                .get_physical_device_format_properties(self.pdev, f)
        }
        .optimal_tiling_features
    }

    pub fn mem_type(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem_props.memory_type_count).find(|&i| {
            bits & (1 << i) != 0
                && self.mem_props.memory_types[i as usize]
                    .property_flags
                    .contains(want)
        })
    }
}

/// robustBufferAccess is enabled: descriptor-buffer writes of buffer and texel-buffer descriptors take the robust sizes
/// (VK_EXT_descriptor_buffer requires them then; the plain ones may be shorter and truncate the descriptor).
pub static ROBUST_BUFFERS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The size a buffer or texel-buffer descriptor of type `ty` takes in a descriptor buffer (robust when robustness is on).
pub fn desc_size(
    p: &vk::PhysicalDeviceDescriptorBufferPropertiesEXT,
    ty: vk::DescriptorType,
) -> usize {
    let r = ROBUST_BUFFERS.load(std::sync::atomic::Ordering::Relaxed);
    match ty {
        vk::DescriptorType::UNIFORM_BUFFER => {
            if r {
                p.robust_uniform_buffer_descriptor_size
            } else {
                p.uniform_buffer_descriptor_size
            }
        }
        vk::DescriptorType::STORAGE_BUFFER => {
            if r {
                p.robust_storage_buffer_descriptor_size
            } else {
                p.storage_buffer_descriptor_size
            }
        }
        vk::DescriptorType::UNIFORM_TEXEL_BUFFER => {
            if r {
                p.robust_uniform_texel_buffer_descriptor_size
            } else {
                p.uniform_texel_buffer_descriptor_size
            }
        }
        vk::DescriptorType::STORAGE_TEXEL_BUFFER => {
            if r {
                p.robust_storage_texel_buffer_descriptor_size
            } else {
                p.storage_texel_buffer_descriptor_size
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{robustness_policy, Robustness, TexelAlign};

    /// Yoshi and the Mysterious Book's buffer textures start 8 bytes past a 16-byte boundary (0x2098d8): legal with
    /// the extension's single-texel rule for 4- and 8-byte texels, never under the legacy 16-byte limit.
    #[test]
    fn texel_offsets_follow_the_texel_buffer_alignment_rule() {
        let legacy = TexelAlign {
            legacy: 16,
            ..Default::default()
        };
        assert_eq!(legacy.offset_alignment(false, 8), 16);
        assert_ne!(0x2098d8 % legacy.offset_alignment(false, 8), 0);
        let nv = TexelAlign {
            legacy: 16,
            relaxed: true,
            uniform_bytes: 16,
            uniform_single: true,
            storage_bytes: 16,
            storage_single: true,
        };
        assert_eq!(nv.offset_alignment(false, 8), 8);
        assert_eq!(nv.offset_alignment(true, 4), 4);
        assert_eq!(nv.offset_alignment(false, 16), 16);
        assert_eq!(0x2098d8 % nv.offset_alignment(false, 8), 0);
        let no_single = TexelAlign {
            uniform_single: false,
            storage_single: false,
            uniform_bytes: 64,
            storage_bytes: 32,
            ..nv
        };
        assert_eq!(no_single.offset_alignment(false, 4), 64);
        assert_eq!(no_single.offset_alignment(true, 4), 32);
    }

    const NVIDIA: u32 = 0x10de;
    const OTHER: u32 = 0x1002;

    fn policy(
        vendor: u32,
        robust: Option<bool>,
        robust2: Option<bool>,
        extension: bool,
        features: [bool; 4],
    ) -> Robustness {
        robustness_policy(
            vendor,
            robust,
            robust2,
            extension,
            features[0],
            features[1],
            features[2],
            features[3],
        )
    }

    #[test]
    fn robustness_defaults_follow_vendor_and_support() {
        assert_eq!(
            policy(NVIDIA, None, None, true, [true; 4]),
            Robustness {
                buffer_access: true,
                image_access: true,
                buffer_access2: true,
                image_access2: true
            }
        );
        assert_eq!(
            policy(OTHER, None, None, true, [true; 4]),
            Robustness::default()
        );
        assert_eq!(
            policy(NVIDIA, None, None, true, [true, false, false, true]),
            Robustness {
                buffer_access: true,
                image_access: false,
                buffer_access2: false,
                image_access2: true
            }
        );
    }

    #[test]
    fn robustness_environment_overrides_defaults() {
        assert_eq!(
            policy(NVIDIA, Some(false), None, true, [true; 4]),
            Robustness::default()
        );
        assert_eq!(
            policy(OTHER, Some(true), None, true, [true; 4]),
            Robustness {
                buffer_access: true,
                image_access: true,
                buffer_access2: true,
                image_access2: true
            }
        );
        assert_eq!(
            policy(NVIDIA, None, Some(false), true, [true; 4]),
            Robustness {
                buffer_access: true,
                image_access: true,
                buffer_access2: false,
                image_access2: false
            }
        );
    }

    #[test]
    fn robustness2_requires_extension_base_and_individual_features() {
        for (extension, base, features, expected) in [
            (false, true, [true, true], [false, false]),
            (true, false, [true, true], [false, false]),
            (true, true, [true, false], [true, false]),
            (true, true, [false, true], [false, true]),
        ] {
            let got = policy(
                NVIDIA,
                None,
                None,
                extension,
                [base, true, features[0], features[1]],
            );
            assert_eq!([got.buffer_access2, got.image_access2], expected);
        }
    }
}
