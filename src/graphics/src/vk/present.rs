//! Present to the host window and the pacing log.
//!
//! The front end gives the window (`set_window`); every NVN window presents into it. A present is a blit of the
//! game's texture into the acquired swap chain image, letterboxed to its aspect and flipped for NVN's lower-left
//! origin, in the queue's order after the work submitted before it. With no window, presents are counted only.
//! Pacing is the acquire's (`nvn::window`): the swap chain runs MAILBOX when offered so the display does not add a
//! second clock.
//!
//! The pacing line is the engine's log contract (the launcher and the harness parse it):
//! `[  t.tt] [vk] pacing: F FPS | p95 a p99 b max c ms | >16.67 n >33/50/100 x/y/z (last N intervals)`.

use super::queue::Sub;
use super::Gpu;
use crate::nvn::obj::tex_t;
use ash::vk;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

pub struct PendingPresent {
    pub acquired: vk::Semaphore,
    pub rendered: vk::Semaphore,
    pub index: u32,
    pub swapchain: vk::SwapchainKHR,
}

#[derive(Default)]
pub struct Presenter {
    hwnd: isize,
    hinstance: isize,
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    extent: vk::Extent2D,
    format: vk::Format,
    srgb: bool,
    acquire_sems: Vec<(vk::Semaphore, u64)>,
    rendered_sems: Vec<vk::Semaphore>,
    next_sem: usize,
    stale: bool,
    /// the swap chain waits for the display's refresh (forced_vsync)
    vsync: bool,
    /// made with room for frame generation's extra images
    framegen: bool,
    /// Linux: which window system `hwnd` (the window) and `hinstance` (the display) belong to
    #[cfg(target_os = "linux")]
    ws: WsKind,
}

/// The window systems a Linux window can come from (`hwnd` holds the window, `hinstance` the display connection).
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WsKind {
    #[default]
    None,
    Xlib,
    Xcb,
    Wayland,
}

/// The host window on Linux: an X11 (Xlib or XCB) window or a Wayland surface, with its display connection.
#[cfg(target_os = "linux")]
pub fn set_window_unix(kind: WsKind, display: usize, window: u64) {
    let Ok(g) = Gpu::get() else { return };
    let mut p = g.present.lock().unwrap();
    p.hwnd = window as isize;
    p.hinstance = display as isize;
    p.ws = kind;
    p.stale = true;
}

/// The host window from its raw handles (any platform raw-window-handle names: Win32, Xlib, XCB, Wayland).
pub fn set_window_raw(
    display: raw_window_handle::RawDisplayHandle,
    window: raw_window_handle::RawWindowHandle,
) -> Result<(), String> {
    #[allow(unused_imports)]
    use raw_window_handle::{RawDisplayHandle as D, RawWindowHandle as W};
    match (display, window) {
        (_, W::Win32(h)) => {
            set_window(h.hwnd.get(), h.hinstance.map(|v| v.get()).unwrap_or(0));
            Ok(())
        }
        #[cfg(target_os = "linux")]
        (D::Xlib(d), W::Xlib(w)) => {
            set_window_unix(
                WsKind::Xlib,
                d.display.map_or(0, |p| p.as_ptr() as usize),
                w.window as u64,
            );
            Ok(())
        }
        #[cfg(target_os = "linux")]
        (D::Xcb(d), W::Xcb(w)) => {
            set_window_unix(
                WsKind::Xcb,
                d.connection.map_or(0, |p| p.as_ptr() as usize),
                w.window.get() as u64,
            );
            Ok(())
        }
        #[cfg(target_os = "linux")]
        (D::Wayland(d), W::Wayland(w)) => {
            set_window_unix(
                WsKind::Wayland,
                d.display.as_ptr() as usize,
                w.surface.as_ptr() as u64,
            );
            Ok(())
        }
        (d, w) => Err(format!("no Vulkan surface for this window ({d:?}, {w:?})")),
    }
}

/// The web: the surface is the page's canvas, which the GPU worker draws into (docs/35 W4, `crate::web`).
#[cfg(target_os = "emscripten")]
fn create_surface(_g: &Gpu, _p: &Presenter) -> Result<vk::SurfaceKHR, String> {
    Ok(crate::web::surface())
}

/// The web: the page's canvas is the window from the start (no front end hands one over).
#[cfg(target_os = "emscripten")]
pub(crate) fn web_canvas(p: &mut Presenter) {
    p.hwnd = 1;
    p.stale = true;
}

/// The Vulkan surface of the host window (macOS: `VK_EXT_metal_surface` over the `CAMetalLayer` the front hands
/// over in `hwnd`).
#[cfg(target_vendor = "apple")]
fn create_surface(g: &Gpu, p: &Presenter) -> Result<vk::SurfaceKHR, String> {
    let ci = vk::MetalSurfaceCreateInfoEXT::default().layer(p.hwnd as *const _);
    unsafe {
        ash::ext::metal_surface::Instance::new(&g.d.entry, &g.d.instance)
            .create_metal_surface(&ci, None)
    }
    .map_err(|e| format!("surface (metal): {e}"))
}

/// The Vulkan surface of the host window.
#[cfg(windows)]
fn create_surface(g: &Gpu, p: &Presenter) -> Result<vk::SurfaceKHR, String> {
    let ci = vk::Win32SurfaceCreateInfoKHR::default()
        .hwnd(p.hwnd)
        .hinstance(p.hinstance);
    unsafe { g.d.win32_i.create_win32_surface(&ci, None) }.map_err(|e| format!("surface: {e}"))
}

/// The Vulkan surface of the host window: VK_KHR_xlib_surface, VK_KHR_xcb_surface or VK_KHR_wayland_surface.
#[cfg(target_os = "linux")]
fn create_surface(g: &Gpu, p: &Presenter) -> Result<vk::SurfaceKHR, String> {
    let (e, i) = (&g.d.entry, &g.d.instance);
    let r = match p.ws {
        WsKind::Xlib => {
            let ci = vk::XlibSurfaceCreateInfoKHR::default()
                .dpy(p.hinstance as *mut _)
                .window(p.hwnd as vk::Window);
            unsafe { ash::khr::xlib_surface::Instance::new(e, i).create_xlib_surface(&ci, None) }
        }
        WsKind::Xcb => {
            let ci = vk::XcbSurfaceCreateInfoKHR::default()
                .connection(p.hinstance as *mut _)
                .window(p.hwnd as vk::xcb_window_t);
            unsafe { ash::khr::xcb_surface::Instance::new(e, i).create_xcb_surface(&ci, None) }
        }
        WsKind::Wayland => {
            let ci = vk::WaylandSurfaceCreateInfoKHR::default()
                .display(p.hinstance as *mut _)
                .surface(p.hwnd as *mut _);
            unsafe {
                ash::khr::wayland_surface::Instance::new(e, i).create_wayland_surface(&ci, None)
            }
        }
        WsKind::None => return Err("no window".into()),
    };
    r.map_err(|e| format!("surface ({:?}): {e}", p.ws))
}

/// The host window every NVN window presents into (Win32 HWND and HINSTANCE). 0 = headless.
pub fn set_window(hwnd: isize, hinstance: isize) {
    let Ok(g) = Gpu::get() else { return };
    let mut p = g.present.lock().unwrap();
    p.hwnd = hwnd;
    p.hinstance = hinstance;
    p.stale = true;
}

/// The options the display follows (nxconfig, applied live): `fps_limit` (0 unlimited, 30, 60..240; F4 switches
/// 60 / unlimited) and `forced_vsync`. A display cap set while the game runs (the Frame Rate menu, control `fps`:
/// 30 or 60, `nxconfig::set_fps_cap_live`) stands in for `fps_limit` while it is set; without one this is
/// `fps_limit_hz()` itself.
fn fps_limit() -> u32 {
    nxconfig::fps_cap_hz()
}

/// The game's frame pacing for a present interval: one display slot (1/60 s) per interval unit; with `fps_limit` 0
/// no wait at all, and with a limit above 60 Hz the slot is that short. At `fps_limit=30` the game keeps its 60 Hz
/// steps and every other image is not shown (`show`).
pub fn pace_period(interval: i32) -> u64 {
    if interval <= 0 {
        return 0;
    }
    let slot = match fps_limit() {
        0 => return 0,
        hz if hz > 60 => 1_000_000_000 / hz as u64,
        _ => crate::nvn::window::VSYNC_NS,
    };
    slot * interval as u64
}

/// Whether this present is shown (fps_limit=30: at most 30 images a second reach the window).
fn show(now: Instant) -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let skip = nxconfig::frame_skip();
    if skip > 0 {
        // fps_target 30 / 20: the frames whose draws were skipped are not shown
        return frames() % (skip as u64 + 1) == 1 % (skip as u64 + 1);
    }
    let hz = fps_limit();
    if hz != 30 {
        return true;
    }
    if nxconfig::fps_cap_live() == 30 {
        // the Frame Rate toggle's `30 fps`: 30 a second also when the game's frames come unevenly
        static DUE: Mutex<Option<Instant>> = Mutex::new(None);
        return due_30(&mut DUE.lock().unwrap(), now);
    }
    let mut l = LAST.lock().unwrap();
    match *l {
        Some(t) if now.duration_since(t).as_secs_f64() < 1.0 / 30.0 - 0.002 => false,
        _ => {
            *l = Some(now);
            true
        }
    }
}

/// The live 30 cap's rule (the Frame Rate toggle's `30 fps`): a present is shown when its slot of a steady 1/30 s
/// clock has come (2 ms early counts), and the clock keeps its phase, so a game whose frames come unevenly (10 ms,
/// 10 ms, 33 ms: the same 60 a second) still shows 30 a second, never more. A present two slots late or more
/// restarts the clock at itself (a stall is not made up for with a burst). `fps_limit=30`'s own rule (at least 1/30 s − 2 ms since the last shown image)
/// shows the same on evenly spaced frames and fewer on uneven ones (20 a second measured on NSMBU's course while
/// its pipelines compiled, wave FPS-MENU); it is left as it was.
fn due_30(due: &mut Option<Instant>, now: Instant) -> bool {
    const SLOT: std::time::Duration = std::time::Duration::from_nanos(1_000_000_000 / 30);
    const EARLY: std::time::Duration = std::time::Duration::from_millis(2);
    match *due {
        Some(d) if now + EARLY < d => false,
        Some(d) if now < d + 2 * SLOT => {
            *due = Some(d + SLOT);
            true
        }
        _ => {
            *due = Some(now + SLOT);
            true
        }
    }
}

/// Whether the front end gave a window already.
pub fn has_window() -> bool {
    Gpu::try_get().is_some_and(|g| g.present.lock().unwrap().hwnd != 0)
}

/// The window's size changed: the next present rebuilds the swap chain.
pub fn window_resized() {
    if let Some(g) = Gpu::try_get() {
        g.present.lock().unwrap().stale = true;
    }
}

/// Destroys the swap chain and surface (before the window goes).
pub fn close_window() {
    let Some(g) = Gpu::try_get() else { return };
    super::queue::finish();
    drain_presents();
    unsafe { g.dev().device_wait_idle() }.ok();
    let mut p = g.present.lock().unwrap();
    destroy_swapchain(g, &mut p);
    if p.surface != vk::SurfaceKHR::null() {
        unsafe { g.d.surface_i.destroy_surface(p.surface, None) };
        p.surface = vk::SurfaceKHR::null();
    }
    p.hwnd = 0;
    super::screen::restore();
}

fn destroy_swapchain(g: &Gpu, p: &mut Presenter) {
    if p.swapchain != vk::SwapchainKHR::null() {
        unsafe { g.d.swapchain.destroy_swapchain(p.swapchain, None) };
        p.swapchain = vk::SwapchainKHR::null();
    }
    for (s, _) in p.acquire_sems.drain(..) {
        unsafe { g.dev().destroy_semaphore(s, None) };
    }
    for s in p.rendered_sems.drain(..) {
        unsafe { g.dev().destroy_semaphore(s, None) };
    }
    p.images.clear();
}

fn create_swapchain(g: &Gpu, p: &mut Presenter, srgb: bool) -> Result<(), String> {
    if p.surface == vk::SurfaceKHR::null() {
        p.surface = create_surface(g, p)?;
        let ok = unsafe {
            g.d.surface_i
                .get_physical_device_surface_support(g.d.pdev, g.d.qfam, p.surface)
        }
        .unwrap_or(false);
        if !ok {
            return Err("the queue cannot present to this window".into());
        }
    }
    let caps = unsafe {
        g.d.surface_i
            .get_physical_device_surface_capabilities(g.d.pdev, p.surface)
    }
    .map_err(|e| e.to_string())?;
    if caps.current_extent.width == 0 || caps.current_extent.height == 0 {
        return Err("window minimized".into());
    }
    let formats = unsafe {
        g.d.surface_i
            .get_physical_device_surface_formats(g.d.pdev, p.surface)
    }
    .map_err(|e| e.to_string())?;
    let want = if srgb {
        vk::Format::B8G8R8A8_SRGB
    } else {
        vk::Format::B8G8R8A8_UNORM
    };
    let fmt = formats
        .iter()
        .find(|f| f.format == want)
        .or_else(|| formats.first())
        .ok_or("no surface format")?;
    let modes = unsafe {
        g.d.surface_i
            .get_physical_device_surface_present_modes(g.d.pdev, p.surface)
    }
    .map_err(|e| e.to_string())?;
    let vsync = nxconfig::flag("forced_vsync");
    p.vsync = vsync;
    let mode = match std::env::var("NXGFX_PRESENT").as_deref() {
        Ok("fifo") => vk::PresentModeKHR::FIFO,
        _ if vsync => vk::PresentModeKHR::FIFO,
        Ok("immediate") if modes.contains(&vk::PresentModeKHR::IMMEDIATE) => {
            vk::PresentModeKHR::IMMEDIATE
        }
        _ if modes.contains(&vk::PresentModeKHR::MAILBOX) => vk::PresentModeKHR::MAILBOX,
        _ => vk::PresentModeKHR::FIFO,
    };
    // frame generation acquires up to four images for one game frame
    p.framegen = super::framegen::wanted();
    let n =
        (caps.min_image_count + if p.framegen { 4 } else { 1 }).min(if caps.max_image_count == 0 {
            u32::MAX
        } else {
            caps.max_image_count
        });
    if p.swapchain != vk::SwapchainKHR::null() {
        // the old chain's semaphores and images may still be in use: let everything submitted finish first, and
        // every present handed to the present thread be made (it names this chain)
        drain_presents();
        super::queue::wait_fence(g.q.last_fence(), u64::MAX);
        destroy_swapchain(g, p);
    }
    let ci = vk::SwapchainCreateInfoKHR::default()
        .surface(p.surface)
        .min_image_count(n)
        .image_format(fmt.format)
        .image_color_space(fmt.color_space)
        .image_extent(caps.current_extent)
        .image_array_layers(1)
        .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
        .pre_transform(caps.current_transform)
        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
        .present_mode(mode)
        .clipped(true);
    let sc = unsafe { g.d.swapchain.create_swapchain(&ci, None) }
        .map_err(|e| format!("swapchain: {e}"))?;
    p.swapchain = sc;
    p.images = unsafe { g.d.swapchain.get_swapchain_images(sc) }.map_err(|e| e.to_string())?;
    p.extent = caps.current_extent;
    p.format = fmt.format;
    p.srgb = srgb;
    let sem = || {
        unsafe {
            g.dev()
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
        }
        .unwrap()
    };
    p.acquire_sems = (0..p.images.len() + 2).map(|_| (sem(), 0)).collect();
    p.rendered_sems = (0..p.images.len()).map(|_| sem()).collect();
    p.next_sem = 0;
    p.stale = false;
    crate::vklog!(
        "swapchain {}x{}, {} images, {:?}, {:?}",
        p.extent.width,
        p.extent.height,
        p.images.len(),
        fmt.format,
        mode
    );
    Ok(())
}

/// Presents skipped because the window was minimised.
pub static MINIMISED_SKIPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether window `hwnd` is minimised (Windows: IsIconic; elsewhere the front end says, `set_minimised`).
#[cfg(windows)]
pub fn minimised(hwnd: isize) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn IsIconic(h: isize) -> i32;
    }
    FORCE_MIN.load(std::sync::atomic::Ordering::Relaxed) || unsafe { IsIconic(hwnd) } != 0
}
#[cfg(not(windows))]
pub fn minimised(_hwnd: isize) -> bool {
    FORCE_MIN.load(std::sync::atomic::Ordering::Relaxed)
}
static FORCE_MIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The front end's minimised state where the window system is not asked here (Linux), and tests.
pub fn set_minimised(on: bool) {
    FORCE_MIN.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Records a present of `t` into `sub` (acquire, blit, layout for present); the queue presents after submitting.
pub fn record_present(g: &Gpu, sub: &mut Sub, t: &tex_t, origin_ll: bool, crop: Option<[i32; 4]>) {
    let hwnd = g.present.lock().unwrap().hwnd;
    if !t.valid() || hwnd == 0 || !show(Instant::now()) {
        return;
    }
    // nothing shown while the window is minimised (the game goes on; whether it is told is `pause_on_focus_loss`'s):
    // no acquire, blit or present, no GPU time for a picture nobody sees (DECISIONS.md 8)
    if minimised(hwnd) {
        MINIMISED_SKIPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    // the screen's refresh rate matched to the game's in fullscreen (screen.rs)
    super::screen::tick(hwnd);
    // the source first: once an image is acquired this submission must wait for it
    let Some(src) = ({
        let mut imgs = g.images.lock().unwrap();
        if g.ensure_image(&mut imgs, t) {
            g.prepare_image(&mut imgs, t.serial, sub);
            let im = &imgs.by_serial[&t.serial];
            {
                static SEEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());
                let mut seen = SEEN.lock().unwrap();
                if seen.len() < 16 && !seen.contains(&t.serial) {
                    seen.push(t.serial);
                    crate::vklog!(
                        "present: texture ser{} {}x{} format {:#x} ({:?}) at {:#x}{}",
                        t.serial,
                        t.d.width,
                        t.d.height,
                        t.d.format,
                        im.format,
                        t.mem as u64,
                        im.alias_of
                            .map(|o| format!(", the image of ser{o}"))
                            .unwrap_or_default()
                    );
                }
            }
            Some((im.image, im.extent, im.scale, im.format))
        } else {
            None
        }
    }) else {
        return;
    };
    let (src, sext, sscale, sfmt) = (src.0, src.1, src.2, src.3);
    let srgb = crate::tex::format::tex_format(t.d.format)
        .map(|f| f.srgb)
        .unwrap_or(false);
    // source region (crop); NVN's lower-left origin: row 0 is the bottom of the picture
    let (cx, cy, cw, ch) = match crop {
        // the crop in the game's pixels, the image at its resolution scale
        Some([x, y, w, h]) if sscale != 1.0 => {
            let c = |v: i32| super::scale::coord(v, sscale);
            (c(x), c(y), c(x + w) - c(x), c(y + h) - c(y))
        }
        Some([x, y, w, h]) => (x, y, w, h),
        None => (0, 0, sext.width as i32, sext.height as i32),
    };
    let (sy0, sy1) = if origin_ll {
        (cy + ch, cy)
    } else {
        (cy, cy + ch)
    };
    // the window fits itself to the game's picture in game pixels (the resolution scale is nxrs's, not the game's)
    note_picture(
        hwnd,
        (cw as f32 / sscale).round() as u32,
        (ch as f32 / sscale).round() as u32,
    );
    // frame generation: the generated frames first, then the game's frame (from the history, upright)
    if let Some(out) = super::framegen::process(g, sub, src, cx, sy0, cx + cw, sy1) {
        for gi in out.gens {
            if !present_image(
                g,
                sub,
                gi,
                vk::Format::UNDEFINED,
                srgb,
                [0, 0, out.w as i32, out.h as i32],
            ) {
                return;
            }
        }
        present_image(
            g,
            sub,
            out.real,
            vk::Format::UNDEFINED,
            srgb,
            [0, 0, out.w as i32, out.h as i32],
        );
        return;
    }
    present_image(g, sub, src, sfmt, srgb, [cx, sy0, cx + cw, sy1]);
}

/// How far above a whole multiple `k` of the picture a window may be (as a fraction of `k`) and still show the picture
/// at exactly `k` times its size. Resampling by a scale `s` just above `k` slides the source's pixel grid against the
/// window's by `s - k` source pixels per pixel: detail at the source's pixel pitch (OoT's hair, grass) comes in and
/// out of step every `k * s / (s - k)` window pixels, a lattice over the whole picture (O3: the default 2637x1483
/// window over OoT's 2560x1440, a 34.7 px grid). Below 1/8 that lattice is 9 or more window pixels per `k`; above it
/// the alias is a fine even texture, and the window's extra size is worth more than a whole multiple's border.
const WHOLE_SNAP: f64 = 0.125;

/// Where an `sw` x `sh` picture goes in an `ew` x `eh` window: `[x, y, w, h]`, centred and letterboxed to the
/// picture's aspect. A window just above a whole multiple of the picture (`WHOLE_SNAP`) shows it at exactly that
/// multiple, so every source pixel covers the same whole block of window pixels; a window smaller than the picture
/// (scale below 1) is fitted as before.
pub(crate) fn destination(sw: u32, sh: u32, ew: u32, eh: u32) -> [i32; 4] {
    let (sw, sh) = (sw.max(1) as f64, sh.max(1) as f64);
    let fit = (ew as f64 / sw).min(eh as f64 / sh);
    let whole = fit.floor();
    let scale = if whole >= 1.0 && fit < whole * (1.0 + WHOLE_SNAP) {
        whole
    } else {
        fit
    };
    let (dw, dh) = ((sw * scale) as i32, (sh * scale) as i32);
    [(ew as i32 - dw) / 2, (eh as i32 - dh) / 2, dw, dh]
}

/// The game's picture size last shown (`w << 32 | h`), and the window message that tells the front end of a new one
/// (`wparam` w, `lparam` h): a window still at the size nxrs chose is fitted to a whole multiple of it.
static PICTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub const WM_APP_PICTURE: u32 = 0x8000 + 3;

/// Tells the window the game's picture size when it changes (Windows: a posted `WM_APP_PICTURE`).
fn note_picture(hwnd: isize, w: u32, h: u32) {
    let v = (w as u64) << 32 | h as u64;
    if w == 0 || h == 0 || PICTURE.swap(v, std::sync::atomic::Ordering::Relaxed) == v {
        return;
    }
    crate::vklog!("present: the game's picture is {w}x{h}");
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn PostMessageW(h: isize, msg: u32, w: usize, l: isize) -> i32;
        }
        unsafe { PostMessageW(hwnd, WM_APP_PICTURE, w as usize, h as isize) };
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

/// Acquires a swap chain image and records the blit of `src`'s region [x0, y0, x1, y1] (y0 > y1: turned over) into it,
/// letterboxed; the present goes to `sub.present`. False when no image could be acquired.
/// `fmt`: the source's format (UNDEFINED: not known, no sharp upscale).
fn present_image(
    g: &Gpu,
    sub: &mut Sub,
    src: vk::Image,
    fmt: vk::Format,
    srgb: bool,
    r: [i32; 4],
) -> bool {
    let mut p = g.present.lock().unwrap();
    let done = g.q.completed();
    let fg = super::framegen::wanted();
    if STALE_AT_PRESENT.swap(false, Ordering::AcqRel) {
        p.stale = true;
    }
    if p.swapchain == vk::SwapchainKHR::null()
        || p.stale
        || p.srgb != srgb
        || p.vsync != nxconfig::flag("forced_vsync")
        || p.framegen != fg
    {
        if let Err(e) = create_swapchain(g, &mut p, srgb) {
            crate::log::red_once(&format!("present: {e}"));
            return false;
        }
    }
    // an acquire semaphore whose last waiting submission has completed
    let k = p.next_sem;
    p.next_sem = (k + 1) % p.acquire_sems.len();
    let (asem, f) = p.acquire_sems[k];
    if f > done {
        drop(p);
        super::queue::wait_fence(f, u64::MAX);
        p = g.present.lock().unwrap();
    }
    let idx = match unsafe {
        g.d.swapchain
            .acquire_next_image(p.swapchain, u64::MAX, asem, vk::Fence::null())
    } {
        Ok((i, sub_opt)) => {
            if sub_opt {
                p.stale = true;
            }
            i
        }
        Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
            p.stale = true;
            return false;
        }
        Err(e) => {
            super::lost::check(g, e, "vkAcquireNextImageKHR");
            crate::log::red_once(&format!("vkAcquireNextImageKHR: {e}"));
            return false;
        }
    };
    p.acquire_sems[k].1 = g.q.last_fence() + 1;
    let dst = p.images[idx as usize];
    let ext = p.extent;
    let (sc, rsem) = (p.swapchain, p.rendered_sems[idx as usize]);
    drop(p);
    let dev = g.dev();
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let to_dst = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
        .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
        .image(dst)
        .subresource_range(range)];
    // the letterboxed destination
    let [x0, y0, x1, y1] = r;
    let [dx, dy, dw, dh] = destination(
        (x1 - x0).unsigned_abs(),
        (y1 - y0).unsigned_abs(),
        ext.width,
        ext.height,
    );
    // a window larger than the picture: upscaled sharp into an image of the letterboxed size, copied 1:1
    let up = if fmt != vk::Format::UNDEFINED {
        super::upscale::record(g, sub, src, fmt, r, dw.max(1) as u32, dh.max(1) as u32)
    } else {
        None
    };
    let (src, [x0, y0, x1, y1]) = match up {
        Some(t) => (t, [0, 0, dw, dh]),
        None => (src, [x0, y0, x1, y1]),
    };
    let blit = vk::ImageBlit {
        src_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        src_offsets: [
            vk::Offset3D { x: x0, y: y0, z: 0 },
            vk::Offset3D { x: x1, y: y1, z: 1 },
        ],
        dst_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        dst_offsets: [
            vk::Offset3D { x: dx, y: dy, z: 0 },
            vk::Offset3D {
                x: dx + dw,
                y: dy + dh,
                z: 1,
            },
        ],
    };
    let to_present = [vk::ImageMemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
        .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
        .image(dst)
        .subresource_range(range)];
    unsafe {
        dev.cmd_pipeline_barrier2(
            sub.main,
            &vk::DependencyInfo::default().image_memory_barriers(&to_dst),
        );
        dev.cmd_clear_color_image(
            sub.main,
            dst,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &vk::ClearColorValue {
                float32: [0.0, 0.0, 0.0, 1.0],
            },
            &[range],
        );
        let mb = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
        dev.cmd_pipeline_barrier2(
            sub.main,
            &vk::DependencyInfo::default().memory_barriers(&mb),
        );
        dev.cmd_blit_image(
            sub.main,
            src,
            vk::ImageLayout::GENERAL,
            dst,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[blit],
            vk::Filter::LINEAR,
        );
        dev.cmd_pipeline_barrier2(
            sub.main,
            &vk::DependencyInfo::default().image_memory_barriers(&to_present),
        );
    }
    sub.present.push(PendingPresent {
        acquired: asem,
        rendered: rsem,
        index: idx,
        swapchain: sc,
    });
    true
}

/// Presents handed to the display so far (`queue_present`), counted without the presenter's lock: a present made on
/// the present thread must not wait for that lock, which `present_image` holds while it acquires the next image.
static PRESENTED: AtomicU64 = AtomicU64::new(0);
/// A present found the swap chain out of date or suboptimal: `present_image` makes it again (read and cleared there).
static STALE_AT_PRESENT: AtomicBool = AtomicBool::new(false);

/// After the present's submission: hands the image to the display (queue lock held by the caller).
pub fn queue_present(g: &Gpu, p: PendingPresent) {
    let sems = [p.rendered];
    let scs = [p.swapchain];
    let idx = [p.index];
    let pi = vk::PresentInfoKHR::default()
        .wait_semaphores(&sems)
        .swapchains(&scs)
        .image_indices(&idx);
    let t = std::time::Instant::now();
    let r = unsafe { g.d.swapchain.queue_present(g.d.queue, &pi) };
    PRESENT_CALL_NS.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
    if present_outcome(r) {
        STALE_AT_PRESENT.store(true, Ordering::Release);
    }
    if let Err(e) = r {
        if e != vk::Result::ERROR_OUT_OF_DATE_KHR {
            super::lost::check(g, e, "vkQueuePresentKHR");
            crate::log::red_once(&format!("vkQueuePresentKHR: {e}"))
        }
    }
    PRESENTED.fetch_add(1, Ordering::Release);
}

/// Time inside `vkQueuePresentKHR`, on whichever thread presents (the pipelining line reads it: `take_present_call_ms`).
static PRESENT_CALL_NS: AtomicU64 = AtomicU64::new(0);

/// The present call's ns since the last take (diagnosis: what the present costs the thread that makes it).
pub fn take_present_call_ns() -> u64 {
    PRESENT_CALL_NS.swap(0, Ordering::Relaxed)
}

/// Whether a present's result asks for the swap chain to be made again (suboptimal or out of date).
fn present_outcome(r: Result<bool, vk::Result>) -> bool {
    matches!(r, Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR))
}

// ---------- the present thread (docs/38 H-03) ----------
// `vkQueuePresentKHR` waits (for the display, in the driver) on the thread that calls it. Called by the replay thread
// inside `submit_sub`, that wait was the replay thread's, the thread every frame is bound by. The present thread makes
// the call instead, on the same queue under the same queue lock, in the order the presents were handed over; the
// replay thread goes on translating the next frame. `NXGFX_PRESENT_THREAD=0`: presented on the replay thread as before.

/// Presents handed to the present thread and not yet made.
static HANDED: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
static PRESENTER_TX: Mutex<Option<std::sync::mpsc::Sender<PendingPresent>>> = Mutex::new(None);

/// `NXGFX_PRESENT_THREAD` (default on; `0`: off).
pub fn present_thread_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var("NXGFX_PRESENT_THREAD").ok().as_deref()))
}

/// A switch that is on unless set to `0`.
fn switch_on(v: Option<&str>) -> bool {
    v.map(str::trim) != Some("0")
}

/// Hands a present to the present thread (started at the first one). The caller holds no queue lock.
pub fn hand_over(g: &'static Gpu, p: PendingPresent) {
    let mut tx = PRESENTER_TX.lock().unwrap();
    if tx.is_none() {
        let (s, r) = std::sync::mpsc::channel::<PendingPresent>();
        let started = std::thread::Builder::new()
            .name("vk present".into())
            .spawn(move || {
                while let Ok(pp) = r.recv() {
                    {
                        let _vq = g.q.vkq_lock();
                        queue_present(g, pp);
                    }
                    let (n, cv) = &HANDED;
                    *n.lock().unwrap() -= 1;
                    cv.notify_all();
                }
            });
        if started.is_err() {
            drop(tx);
            let _vq = g.q.vkq_lock();
            queue_present(g, p);
            return;
        }
        *tx = Some(s);
    }
    *HANDED.0.lock().unwrap() += 1;
    if let Err(e) = tx.as_ref().unwrap().send(p) {
        *HANDED.0.lock().unwrap() -= 1;
        drop(tx);
        let _vq = g.q.vkq_lock();
        queue_present(g, e.0);
    }
}

/// Waits until every present handed over has been made (before the swap chain they name goes).
pub fn drain_presents() {
    let (n, cv) = &HANDED;
    let mut left = n.lock().unwrap();
    while *left > 0 {
        left = cv.wait(left).unwrap();
    }
}

// ---------- a picture made on the CPU ----------

/// The host image `present_rgba` uploads into (made again when the size changes).
struct CpuImage {
    image: vk::Image,
    alloc: Option<gpu_allocator::vulkan::Allocation>,
    w: u32,
    h: u32,
}
static CPU_IMAGE: Mutex<Option<CpuImage>> = Mutex::new(None);

/// Shows a picture made on the CPU (RGBA8, `w` x `h`, rows packed, top row first) in the window, letterboxed like a
/// game's frame, in queue order after the work submitted before it: the present of a buffer a raw vi client queues
/// through IHOSBinderDriver (os `vi_ipc.rs`), whose pixels are guest memory written by the CPU, not an NVN texture.
/// Returns the submission's fence (0: no device or window, nothing shown).
pub fn present_rgba(w: u32, h: u32, rgba: &[u8]) -> u64 {
    use gpu_allocator::vulkan::{AllocationCreateDesc, AllocationScheme};
    let Some(g) = Gpu::try_get() else { return 0 };
    if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
        return 0;
    }
    let hwnd = g.present.lock().unwrap().hwnd;
    if hwnd == 0 || minimised(hwnd) {
        return 0;
    }
    let image = {
        let mut ci = CPU_IMAGE.lock().unwrap();
        if ci.as_ref().is_some_and(|c| c.w != w || c.h != h) {
            super::queue::wait_fence(g.q.last_fence(), u64::MAX);
            let mut old = ci.take().unwrap();
            unsafe { g.dev().destroy_image(old.image, None) };
            if let Some(a) = old.alloc.take() {
                let _ = g.alloc.lock().unwrap().free(a);
            }
        }
        if ci.is_none() {
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8G8B8A8_UNORM)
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
                    vk::ImageUsageFlags::TRANSFER_DST
                        | vk::ImageUsageFlags::TRANSFER_SRC
                        | vk::ImageUsageFlags::SAMPLED,
                )
                .initial_layout(vk::ImageLayout::UNDEFINED);
            let made = (|| -> Result<CpuImage, String> {
                let image =
                    unsafe { g.dev().create_image(&info, None) }.map_err(|e| e.to_string())?;
                let req = unsafe { g.dev().get_image_memory_requirements(image) };
                let a = g.alloc.lock().unwrap().allocate(&AllocationCreateDesc {
                    name: "cpu picture",
                    requirements: req,
                    location: gpu_allocator::MemoryLocation::GpuOnly,
                    linear: false,
                    allocation_scheme: AllocationScheme::GpuAllocatorManaged,
                });
                // a refusal gives back what was made (each present tries again)
                let a = match a {
                    Ok(a) => a,
                    Err(e) => {
                        unsafe { g.dev().destroy_image(image, None) };
                        return Err(e.to_string());
                    }
                };
                if let Err(e) = unsafe { g.dev().bind_image_memory(image, a.memory(), a.offset()) } {
                    unsafe { g.dev().destroy_image(image, None) };
                    let _ = g.alloc.lock().unwrap().free(a);
                    return Err(e.to_string());
                }
                Ok(CpuImage {
                    image,
                    alloc: Some(a),
                    w,
                    h,
                })
            })();
            match made {
                Ok(c) => {
                    crate::vklog!(
                        "present: pictures made on the CPU, {w}x{h} RGBA8 (vi's buffer queue)"
                    );
                    *ci = Some(c)
                }
                Err(e) => {
                    crate::log::red_once(&format!("present_rgba: {e}"));
                    return 0;
                }
            }
        }
        ci.as_ref().unwrap().image
    };
    note_present();
    let bytes = &rgba[..(w * h * 4) as usize];
    super::queue::oneoff(g, |g, sub, _| {
        let (buf, off) = sub.stage_bytes_fresh(g, bytes);
        let dev = g.dev();
        let range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let to_dst = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_READ)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .image(image)
            .subresource_range(range)];
        let to_general = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .image(image)
            .subresource_range(range)];
        let region = vk::BufferImageCopy {
            buffer_offset: off,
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
                width: w,
                height: h,
                depth: 1,
            },
        };
        unsafe {
            dev.cmd_pipeline_barrier2(
                sub.main,
                &vk::DependencyInfo::default().image_memory_barriers(&to_dst),
            );
            dev.cmd_copy_buffer_to_image(
                sub.main,
                buf,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
            dev.cmd_pipeline_barrier2(
                sub.main,
                &vk::DependencyInfo::default().image_memory_barriers(&to_general),
            );
        }
        present_image(
            g,
            sub,
            image,
            vk::Format::R8G8B8A8_UNORM,
            false,
            [0, 0, w as i32, h as i32],
        );
    })
}

// ---------- pacing log ----------
struct Pace {
    last: Option<Instant>,
    t0: Option<Instant>,
    iv: Vec<f64>,
    frames: u64,
}
static PACE: Mutex<Pace> = Mutex::new(Pace {
    last: None,
    t0: None,
    iv: Vec::new(),
    frames: 0,
});

fn pace_window() -> usize {
    std::env::var("NXGFX_PACE_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300)
}

static PRESENT_NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Presents so far (the replay's frame number).
pub fn frames() -> u64 {
    PRESENT_NO.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every present call: its interval joins the window; a full window (or 5 s of a slow game) prints the pacing line.
/// Returns the present's number (from 1).
pub fn note_present() -> u64 {
    let no = PRESENT_NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    pace_note();
    no
}

fn pace_note() {
    let now = Instant::now();
    let mut p = PACE.lock().unwrap();
    p.frames += 1;
    if let Some(l) = p.last {
        if p.iv.is_empty() {
            p.t0 = Some(l);
        }
        let ms = now.duration_since(l).as_secs_f64() * 1000.0;
        p.iv.push(ms);
    }
    p.last = Some(now);
    let n = p.iv.len();
    let secs =
        p.t0.map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
    if n == 0 || (n < pace_window() && secs < 5.0) {
        return;
    }
    let mut v = std::mem::take(&mut p.iv);
    let frames = p.frames;
    p.frames = 0;
    drop(p);
    let line = pacing_line(&mut v, secs);
    crate::vklog!("{line}");
    if let Some(g) = Gpu::try_get() {
        crate::vklog!("{}", super::mem::summary(g, frames));
    }
}

/// The pacing line's text after `[vk] `, for a window of present intervals (ms) spanning `secs`.
pub fn pacing_line(v: &mut [f64], secs: f64) -> String {
    let n = v.len();
    let (mut miss, mut s33, mut s50, mut s100) = (0, 0, 0, 0);
    for &x in v.iter() {
        miss += (x > 1000.0 / 60.0) as u32;
        s33 += (x > 33.0) as u32;
        s50 += (x > 50.0) as u32;
        s100 += (x > 100.0) as u32;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    format!(
        "pacing: {:.2} FPS | p95 {:.2} p99 {:.2} max {:.2} ms | >16.67 {miss} >33/50/100 {s33}/{s50}/{s100} (last {n} intervals)",
        n as f64 / secs.max(1e-9),
        v[n * 95 / 100],
        v[n * 99 / 100],
        v[n - 1]
    )
}

/// Sleeps about `ns` on a high-resolution waitable timer.
pub fn precise_sleep(ns: u64) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
        };
        thread_local! {
            static TIMER: isize = unsafe { CreateWaitableTimerExW(core::ptr::null(), core::ptr::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x1F0003) as isize };
        }
        let h = TIMER.with(|t| *t);
        if h != 0 {
            let due: i64 = -((ns / 100) as i64).max(1);
            if SetWaitableTimer(h as _, &due, 0, None, core::ptr::null(), 0) != 0 {
                WaitForSingleObject(h as _, INFINITE);
                return;
            }
        }
        let _ = CloseHandle;
    }
    // Linux: clock_nanosleep on the monotonic clock to an absolute deadline (hrtimer precision, no drift from EINTR)
    #[cfg(target_os = "linux")]
    unsafe {
        let mut ts: libc::timespec = core::mem::zeroed();
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
        let t = ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64 + ns;
        let dl = libc::timespec {
            tv_sec: (t / 1_000_000_000) as _,
            tv_nsec: (t % 1_000_000_000) as _,
        };
        while libc::clock_nanosleep(
            libc::CLOCK_MONOTONIC,
            libc::TIMER_ABSTIME,
            &dl,
            core::ptr::null_mut(),
        ) == libc::EINTR
        {}
        return;
    }
    #[allow(unreachable_code)]
    std::thread::sleep(std::time::Duration::from_nanos(ns));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_present_thread_is_on_unless_set_to_zero() {
        assert!(super::switch_on(None));
        assert!(super::switch_on(Some("1")));
        assert!(super::switch_on(Some("")));
        assert!(!super::switch_on(Some("0")));
        assert!(!super::switch_on(Some(" 0 ")));
    }

    #[test]
    fn a_suboptimal_or_out_of_date_present_remakes_the_chain() {
        use ash::vk::Result as R;
        assert!(!super::present_outcome(Ok(false)));
        assert!(super::present_outcome(Ok(true)));
        assert!(super::present_outcome(Err(R::ERROR_OUT_OF_DATE_KHR)));
        assert!(!super::present_outcome(Err(R::ERROR_DEVICE_LOST)));
    }

    #[test]
    fn drain_returns_once_every_handed_present_is_made() {
        // the bookkeeping the present thread keeps: a drain waits while a present is handed over and not yet made
        let (n, cv) = &super::HANDED;
        *n.lock().unwrap() += 1;
        let t = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let (n, cv) = &super::HANDED;
            *n.lock().unwrap() -= 1;
            cv.notify_all();
        });
        let t0 = std::time::Instant::now();
        super::drain_presents();
        assert!(
            t0.elapsed() >= std::time::Duration::from_millis(25),
            "returned before the present was made"
        );
        assert_eq!(*n.lock().unwrap(), 0);
        let _ = cv;
        t.join().unwrap();
    }

    #[test]
    fn pacing_line_matches_the_parser() {
        let mut v: Vec<f64> = (0..60).map(|i| if i == 10 { 40.0 } else { 16.6 }).collect();
        let l = super::pacing_line(&mut v, 1.0);
        assert_eq!(l, "pacing: 60.00 FPS | p95 16.60 p99 40.00 max 40.00 ms | >16.67 1 >33/50/100 1/0/0 (last 60 intervals)");
    }

    use super::{destination, due_30};

    #[test]
    fn a_window_just_above_the_picture_shows_it_one_to_one() {
        // O3: the default window on this machine over OoT's picture; the fitted 1.030 scale made a 34.7 px lattice
        assert_eq!(destination(2560, 1440, 2637, 1483), [38, 21, 2560, 1440]);
        assert_eq!(destination(2560, 1440, 2560, 1440), [0, 0, 2560, 1440]);
        assert_eq!(destination(1920, 1080, 2150, 1210), [115, 65, 1920, 1080]);
    }

    #[test]
    fn a_window_just_above_twice_the_picture_shows_it_at_exactly_twice() {
        assert_eq!(destination(1280, 720, 2637, 1483), [38, 21, 2560, 1440]);
        assert_eq!(destination(1280, 720, 3840, 2160), [0, 0, 3840, 2160]);
    }

    #[test]
    fn a_window_well_above_a_whole_multiple_is_fitted() {
        // 1.5x: the sharp upscale's size, as before
        assert_eq!(destination(2560, 1440, 3840, 2160), [0, 0, 3840, 2160]);
        // 1.2x
        assert_eq!(destination(1280, 720, 1536, 864), [0, 0, 1536, 864]);
    }

    #[test]
    fn other_aspects_are_letterboxed_and_small_windows_fitted() {
        // a wide window, 1.0x by height: one to one, centred
        assert_eq!(destination(2560, 1440, 3000, 1450), [220, 5, 2560, 1440]);
        // a tall window, 1.5x by width
        assert_eq!(destination(1280, 720, 1920, 1600), [0, 260, 1920, 1080]);
        // smaller than the picture: scaled down to fit, as before
        assert_eq!(destination(2560, 1440, 1280, 800), [0, 40, 1280, 720]);
        assert_eq!(destination(2560, 1440, 933, 524), [1, 0, 931, 524]);
    }

    /// The live 30 cap: presents every 1/60 s show every second one; presents that come unevenly at the same 60 a
    /// second (10, 10, 10, 36.7 ms) still show 30 a second, where the 1/30 s − 2 ms spacing rule shows fewer; a
    /// game at 30 shows every frame; after a stall the clock restarts and no burst follows.
    #[test]
    fn the_live_30_cap_shows_30_a_second_on_uneven_frames() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let run = |gaps_us: &[u64], secs: u64| -> (u32, u32) {
            let (mut due, mut last) = (None, None::<Instant>);
            let (mut shown, mut spaced) = (0u32, 0u32);
            let (mut t, mut i) = (t0, 0usize);
            while t < t0 + Duration::from_secs(secs) {
                if due_30(&mut due, t) {
                    shown += 1;
                }
                // fps_limit=30's own rule, for the comparison
                if !last.is_some_and(|l| t.duration_since(l).as_secs_f64() < 1.0 / 30.0 - 0.002) {
                    last = Some(t);
                    spaced += 1;
                }
                t += Duration::from_micros(gaps_us[i % gaps_us.len()]);
                i += 1;
            }
            (shown, spaced)
        };
        let (even, even_spaced) = run(&[16_667], 10);
        assert!((299..=301).contains(&even), "{even}");
        assert!((299..=301).contains(&even_spaced), "{even_spaced}");
        let (uneven, uneven_spaced) = run(&[10_000, 10_000, 10_000, 36_667], 10);
        assert!((295..=301).contains(&uneven), "{uneven}");
        assert!(
            uneven_spaced < 250,
            "the spacing rule shows fewer: {uneven_spaced}"
        );
        let (thirty, _) = run(&[33_333], 10);
        assert!((299..=301).contains(&thirty), "{thirty}");
        let (slow, _) = run(&[50_000], 10);
        assert_eq!(slow, 200, "a game below 30 shows every frame");
        // a second's stall, then 60 a second again: 30 in the second after it, not a burst
        let mut due = None;
        assert!(due_30(&mut due, t0));
        let mut n = 0;
        for k in 0..60u64 {
            n += due_30(
                &mut due,
                t0 + Duration::from_millis(1000) + Duration::from_micros(16_667 * k),
            ) as u32;
        }
        assert!((30..=31).contains(&n), "{n}");
    }
}

/// Presents handed to the display so far.
pub fn presented() -> u64 {
    PRESENTED.load(Ordering::Acquire)
}
