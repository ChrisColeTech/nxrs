//! A present of its own for the probe app (docs/47 M0): a Vulkan instance, a device and a swapchain on the window's
//! `CAMetalLayer`, a test picture drawn with clears. Nothing of the engine's renderer is used.
//!
//! It exists for a GPU the engine's own device cannot come up on, so that the probe still says whether the chain
//! below the renderer works there: the linked MoltenVK, the Metal surface on the view, a swapchain, a present. The
//! iOS simulator's GPU is such a device: its descriptor limits (16 samplers and 31 images a stage) are far under the
//! shared pipeline layout's, so `Gpu::get` refuses it by name (`layout.rs`), while this path shows a picture there.
//! A frame from here says nothing about a game's rendering.

use ash::vk;

/// Presents the picture (eight colour bars and a white block that crosses every two seconds) on `layer` until the
/// process ends; `log` gets a line at the start and every 300 frames. Returns only with the reason it could not
/// start or go on.
pub fn run(layer: usize, log: &dyn Fn(&str)) -> Result<(), String> {
    let e = |what: &str, r: vk::Result| format!("{what}: {r}");
    let entry = super::device::vulkan_entry()?;
    // SAFETY: plain Vulkan calls on objects made here and kept for the process's lifetime
    unsafe {
        let inst_exts: Vec<String> = entry
            .enumerate_instance_extension_properties(None)
            .map_err(|r| e("instance extensions", r))?
            .iter()
            .map(|p| {
                p.extension_name_as_c_str()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let ports = inst_exts.iter().any(|x| {
            x == ash::khr::portability_enumeration::NAME
                .to_str()
                .unwrap_or_default()
        });
        let mut exts = vec![
            ash::khr::surface::NAME.as_ptr(),
            ash::ext::metal_surface::NAME.as_ptr(),
        ];
        let mut flags = vk::InstanceCreateFlags::empty();
        if ports {
            exts.push(ash::khr::portability_enumeration::NAME.as_ptr());
            flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
        }
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let instance = entry
            .create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_extension_names(&exts)
                    .flags(flags),
                None,
            )
            .map_err(|r| e("vkCreateInstance", r))?;
        let surface = ash::ext::metal_surface::Instance::new(&entry, &instance)
            .create_metal_surface(
                &vk::MetalSurfaceCreateInfoEXT::default().layer(layer as *const _),
                None,
            )
            .map_err(|r| e("vkCreateMetalSurfaceEXT", r))?;
        let surf = ash::khr::surface::Instance::new(&entry, &instance);
        let pdev = *instance
            .enumerate_physical_devices()
            .map_err(|r| e("physical devices", r))?
            .first()
            .ok_or("no physical device")?;
        let props = instance.get_physical_device_properties(pdev);
        let family = instance
            .get_physical_device_queue_family_properties(pdev)
            .iter()
            .enumerate()
            .position(|(i, q)| {
                q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                    && surf
                        .get_physical_device_surface_support(pdev, i as u32, surface)
                        .unwrap_or(false)
            })
            .ok_or("no queue family that draws and presents")? as u32;
        let dev_exts: Vec<String> = instance
            .enumerate_device_extension_properties(pdev)
            .map_err(|r| e("device extensions", r))?
            .iter()
            .map(|p| {
                p.extension_name_as_c_str()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let mut dexts = vec![ash::khr::swapchain::NAME.as_ptr()];
        if dev_exts.iter().any(|x| x == "VK_KHR_portability_subset") {
            dexts.push(c"VK_KHR_portability_subset".as_ptr());
        }
        let prio = [1.0f32];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&prio)];
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
        let device = instance
            .create_device(
                pdev,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&dexts)
                    .push_next(&mut f13),
                None,
            )
            .map_err(|r| e("vkCreateDevice", r))?;
        let queue = device.get_device_queue(family, 0);
        let caps = surf
            .get_physical_device_surface_capabilities(pdev, surface)
            .map_err(|r| e("surface capabilities", r))?;
        let format = *surf
            .get_physical_device_surface_formats(pdev, surface)
            .map_err(|r| e("surface formats", r))?
            .first()
            .ok_or("no surface format")?;
        let extent = if caps.current_extent.width == u32::MAX {
            vk::Extent2D {
                width: 1280,
                height: 720,
            }
        } else {
            caps.current_extent
        };
        let alpha = [
            vk::CompositeAlphaFlagsKHR::OPAQUE,
            vk::CompositeAlphaFlagsKHR::INHERIT,
            vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
        ]
        .into_iter()
        .find(|a| caps.supported_composite_alpha.contains(*a))
        .unwrap_or(vk::CompositeAlphaFlagsKHR::OPAQUE);
        let sc = ash::khr::swapchain::Device::new(&instance, &device);
        let swapchain = sc
            .create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(surface)
                    .min_image_count(caps.min_image_count.max(2))
                    .image_format(format.format)
                    .image_color_space(format.color_space)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .pre_transform(caps.current_transform)
                    .composite_alpha(alpha)
                    .present_mode(vk::PresentModeKHR::FIFO)
                    .clipped(true),
                None,
            )
            .map_err(|r| e("vkCreateSwapchainKHR", r))?;
        let images = sc
            .get_swapchain_images(swapchain)
            .map_err(|r| e("swapchain images", r))?;
        let range = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let mut views = Vec::new();
        for &im in &images {
            views.push(
                device
                    .create_image_view(
                        &vk::ImageViewCreateInfo::default()
                            .image(im)
                            .view_type(vk::ImageViewType::TYPE_2D)
                            .format(format.format)
                            .subresource_range(range),
                        None,
                    )
                    .map_err(|r| e("image view", r))?,
            );
        }
        let pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
            .map_err(|r| e("command pool", r))?;
        let cb = device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(1),
            )
            .map_err(|r| e("command buffer", r))?[0];
        let sem = |d: &ash::Device| {
            d.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                .map_err(|r| e("semaphore", r))
        };
        let (acquired, drawn) = (sem(&device)?, sem(&device)?);
        let fence = device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .map_err(|r| e("fence", r))?;
        log(&format!(
            "a present of its own on {}: {} swapchain images of {}x{}, {:?}",
            props
                .device_name_as_c_str()
                .unwrap_or_default()
                .to_string_lossy(),
            images.len(),
            extent.width,
            extent.height,
            format.format
        ));
        const BARS: [[f32; 3]; 8] = [
            [0.92, 0.92, 0.92],
            [0.92, 0.92, 0.06],
            [0.06, 0.92, 0.92],
            [0.06, 0.92, 0.06],
            [0.92, 0.06, 0.92],
            [0.92, 0.06, 0.06],
            [0.06, 0.06, 0.92],
            [0.06, 0.06, 0.06],
        ];
        let (w, h) = (extent.width, extent.height);
        let mut frame = 0u32;
        loop {
            let (i, _) = sc
                .acquire_next_image(swapchain, u64::MAX, acquired, vk::Fence::null())
                .map_err(|r| e("vkAcquireNextImageKHR", r))?;
            let image = images[i as usize];
            device
                .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())
                .map_err(|r| e("begin", r))?;
            let to_draw = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(range);
            device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_draw],
            );
            let whole = vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent,
            };
            let colour = |c: [f32; 3]| vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [c[0], c[1], c[2], 1.0],
                },
            };
            let atts = [vk::RenderingAttachmentInfo::default()
                .image_view(views[i as usize])
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(colour([0.25, 0.25, 0.25]))];
            device.cmd_begin_rendering(
                cb,
                &vk::RenderingInfo::default()
                    .render_area(whole)
                    .layer_count(1)
                    .color_attachments(&atts),
            );
            let mut fill = |x: u32, y: u32, rw: u32, rh: u32, c: [f32; 3]| {
                let rw = rw.min(w.saturating_sub(x));
                let rh = rh.min(h.saturating_sub(y));
                if rw == 0 || rh == 0 {
                    return;
                }
                device.cmd_clear_attachments(
                    cb,
                    &[vk::ClearAttachment {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        color_attachment: 0,
                        clear_value: colour(c),
                    }],
                    &[vk::ClearRect {
                        rect: vk::Rect2D {
                            offset: vk::Offset2D {
                                x: x as i32,
                                y: y as i32,
                            },
                            extent: vk::Extent2D {
                                width: rw,
                                height: rh,
                            },
                        },
                        base_array_layer: 0,
                        layer_count: 1,
                    }],
                );
            };
            // the bars with a margin (the clear colour shows as a frame around them), then the block
            let (mx, my) = (w / 16, h / 8);
            let bw = (w - 2 * mx) / 8;
            for (k, c) in BARS.iter().enumerate() {
                fill(mx + k as u32 * bw, my, bw, h - 2 * my, *c);
            }
            let side = h / 10;
            fill(
                (frame * w / 120) % w,
                h / 2 - side / 2,
                side,
                side,
                [1.0, 1.0, 1.0],
            );
            device.cmd_end_rendering(cb);
            let to_show = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(range);
            device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_show],
            );
            device.end_command_buffer(cb).map_err(|r| e("end", r))?;
            let (waits, stages, cbs, signals) = (
                [acquired],
                [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT],
                [cb],
                [drawn],
            );
            device
                .queue_submit(
                    queue,
                    &[vk::SubmitInfo::default()
                        .wait_semaphores(&waits)
                        .wait_dst_stage_mask(&stages)
                        .command_buffers(&cbs)
                        .signal_semaphores(&signals)],
                    fence,
                )
                .map_err(|r| e("vkQueueSubmit", r))?;
            let (scs, idx) = ([swapchain], [i]);
            sc.queue_present(
                queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&signals)
                    .swapchains(&scs)
                    .image_indices(&idx),
            )
            .map_err(|r| e("vkQueuePresentKHR", r))?;
            device
                .wait_for_fences(&[fence], true, u64::MAX)
                .map_err(|r| e("fence wait", r))?;
            device
                .reset_fences(&[fence])
                .map_err(|r| e("fence reset", r))?;
            if frame == 0 || frame % 300 == 299 {
                log(&format!("a present of its own: frame {frame} presented"));
            }
            frame += 1;
            // the simulator's swapchain does not wait for the display: about 60 pictures a second is enough
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
    }
}
