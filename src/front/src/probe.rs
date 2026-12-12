//! The probe app (docs/47 P2, M0): the front end without a game. It opens the window as a game's entry does, brings
//! the Vulkan device up, presents a moving test picture through the engine's own present, and writes what a port to
//! this machine needs to know into the log: the page size, how much address space one reservation can have, which
//! of the engine's fixed regions can be reserved, the memory the system will let the app use.
//!
//! `nxrs-build ios-probe` links it into an app for a device or the simulator; the log is the app's
//! `Documents/run.log`. It is the first thing run on a new device: a title's address-space layout is decided from
//! its lines.

use std::sync::atomic::Ordering;

/// The picture: eight colour bars, a grid line every 40 pixels, and a white block that crosses once every two
/// seconds (so a screenshot shows the present is live, and two of them differ).
fn picture(w: u32, h: u32, frame: u32) -> Vec<u8> {
    const BARS: [[u8; 3]; 8] = [
        [235, 235, 235],
        [235, 235, 16],
        [16, 235, 235],
        [16, 235, 16],
        [235, 16, 235],
        [235, 16, 16],
        [16, 16, 235],
        [16, 16, 16],
    ];
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    let bx = (frame * w / 120) % w;
    for y in 0..h {
        for x in 0..w {
            let mut c = BARS[(x * 8 / w) as usize];
            if x % 40 == 0 || y % 40 == 0 {
                c = [64, 64, 64];
            }
            if x.abs_diff(bx) < 16 && y.abs_diff(h / 2) < 16 {
                c = [255, 255, 255];
            }
            v.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    v
}

/// The address-space lines: one reservation of each size wherever the system puts it, then each fixed region of the
/// engine's 64-bit layout (`nxrt::mem`), reserved and given back.
fn address_space() {
    const GIB: u64 = 1 << 30;
    crate::flog!(
        "probe: host page {} bytes",
        // SAFETY: a plain query
        unsafe { libc::sysconf(libc::_SC_PAGESIZE) }
    );
    let mut most = 0;
    for gib in [1u64, 2, 3, 4, 5, 6, 7, 8, 12, 16, 32, 64, 76] {
        match nxrt::sys::reserve_anywhere(gib * GIB, false) {
            Some(at) => {
                most = gib;
                crate::flog!("probe: {gib} GiB anywhere: reserved at {at:#x}");
                nxrt::sys::release(at);
            }
            None => crate::flog!("probe: {gib} GiB anywhere: REFUSED"),
        }
    }
    crate::flog!("probe: the largest single reservation tried that succeeded: {most} GiB");
    for (what, at, size) in [
        ("the module window's first base", 0x70_0000_0000u64, GIB),
        (
            "the kernel region",
            nxrt::mem::KERNEL_BASE,
            nxrt::mem::KERNEL_SIZE,
        ),
        (
            "the host-function window",
            nxrt::hostfn::HOSTFN_BASE,
            nxrt::hostfn::HOSTFN_SIZE,
        ),
        (
            "the stack and heap block at 16 TiB",
            0x1000_0000_0000,
            12 * GIB,
        ),
        ("the alias region after it", 0x1004_0000_0000, 64 * GIB),
        ("a compact window at 8 GiB", 0x2_0000_0000, 5 * GIB),
        ("a compact window at 16 GiB", 0x4_0000_0000, 5 * GIB),
        ("a compact window at 32 GiB", 0x8_0000_0000, 5 * GIB),
    ] {
        if nxrt::sys::reserve(at, size, false) {
            crate::flog!(
                "probe: fixed {what} {at:#x} + {:.2} GiB: reserved",
                size as f64 / GIB as f64
            );
            nxrt::sys::release(at);
        } else {
            crate::flog!(
                "probe: fixed {what} {at:#x} + {:.2} GiB: REFUSED",
                size as f64 / GIB as f64
            );
        }
    }
}

/// Resident memory, the machine's memory, and on iOS the room left before the system ends the app
/// (`os_proc_available_memory`, the figure jetsam acts on).
///
/// A game on iOS writes the same line every 10 s (`front_loop`): an app the system ends for memory leaves no line
/// of its own and no crash report, so the last of these is what says how close it was (docs/47 C2.3, C2.5).
pub fn memory_line(when: &str) {
    let (rss, _) = nxrt::sys::process_memory();
    #[cfg(target_os = "ios")]
    let room = {
        extern "C" {
            fn os_proc_available_memory() -> usize;
        }
        // SAFETY: a plain query of this process's own limit
        format!(
            ", room to the app's memory limit {} MB",
            unsafe { os_proc_available_memory() } >> 20
        )
    };
    #[cfg(not(target_os = "ios"))]
    let room = String::new();
    crate::flog!(
        "memory {when}: resident {} MB of {} MB in the machine{room}{}",
        rss >> 20,
        nxrt::sys::total_memory() >> 20,
        nxrt::sys::footprint().map(footprint_words).unwrap_or_default()
    );
}

/// The footprint's parts for the memory line: the figure the system ends an app at and what the kernel says it is
/// made of. "other" is what the kernel names no part for (page tables, memory the GPU's driver maps for us).
pub fn footprint_words(f: nxrt::sys::Footprint) -> String {
    let mb = |v: u64| v >> 20;
    let named = f.internal + f.compressed + f.purgeable;
    format!(
        "; footprint {} MB (peak {}): anonymous in memory {}, compressed {}, purgeable not volatile {} (graphics \
         tagged {}), other {}; outside the footprint: file pages {} MB, reusable {} MB",
        mb(f.footprint),
        mb(f.peak),
        mb(f.internal),
        mb(f.compressed),
        mb(f.purgeable),
        mb(f.graphics),
        mb(f.footprint.saturating_sub(named)),
        mb(f.external),
        mb(f.reusable)
    )
}

/// The worker: the report, the device, then the picture at about 30 frames a second until the app ends.
fn run() {
    crate::flog!(
        "probe: nxrs front end without a game ({}, {})",
        std::env::consts::OS,
        if cfg!(target_abi = "sim") {
            "simulator"
        } else {
            "device or desktop"
        }
    );
    address_space();
    memory_line("before the device");
    match nxgfx::vk::Gpu::get() {
        Ok(_) => crate::flog!("probe: the Vulkan device is up"),
        Err(e) => {
            // the engine's renderer cannot run on this GPU, and a game could not draw. What is below the renderer
            // is still shown: the linked Vulkan driver, the surface on the view, a swapchain, a present
            crate::flog!("[RED] probe: the engine's Vulkan device did not come up: {e}");
            crate::flog!("probe: a present of its own instead (no part of the renderer; says nothing about a game)");
            let log = |m: &str| {
                crate::flog!("probe: {m}");
            };
            if let Err(e) = nxgfx::vk::bare::run(crate::window::metal_layer(), &log) {
                crate::flog!("[RED] probe: no picture at all: {e}");
            }
            return;
        }
    }
    memory_line("with the device");
    let (w, h) = (640u32, 360u32);
    let mut frame = 0u32;
    let mut shown = 0u64;
    loop {
        let fence = nxgfx::vk::present::present_rgba(w, h, &picture(w, h, frame));
        if fence != 0 {
            shown += 1;
        }
        if frame == 0 || frame % 300 == 299 {
            crate::flog!(
                "probe: frame {frame}: {shown} presented (fence {fence}; 0 = nothing shown)"
            );
            memory_line("presenting");
        }
        frame += 1;
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
}

/// `int nxfront_probe_main(int argc, char **argv)`: the probe's entry, shaped as a game's (`nxfront_main`): the
/// window's event loop on the main thread, the work on a worker that starts once the window exists.
#[no_mangle]
pub unsafe extern "C" fn nxfront_probe_main(
    argc: i32,
    argv: *const *const core::ffi::c_char,
) -> i32 {
    let args: Vec<String> = (0..argc as usize)
        .map(|i| {
            std::ffi::CStr::from_ptr(*argv.add(i))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    crate::setup(&args);
    // NXRS_IOS_PROBE=fault: five seconds in, a write to an address nothing maps, so that the way a crash reaches the
    // owner is known to work before a game depends on it: the engine's fault report in the log (docs/47 C2.3)
    if std::env::var("NXRS_IOS_PROBE").as_deref() == Ok("fault") {
        nxrt::fault::install();
        let _ = std::thread::Builder::new()
            .name("probe fault".into())
            .spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(5));
                crate::flog!("probe: the deliberate fault now (a write to address 0x10; NXRS_IOS_PROBE=fault)");
                // SAFETY: none; the fault is the point
                unsafe { std::ptr::write_volatile(0x10 as *mut u32, 1) };
            });
    }
    nxos::nvn::FRONT_WINDOW.store(true, Ordering::Release);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let _worker = std::thread::Builder::new()
        .name("probe".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let _ = ready_rx.recv();
            run();
        });
    crate::window::run_main("nxrs probe".into(), ready_tx)
}
