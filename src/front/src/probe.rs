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
    layout64();
}

/// The lines the 64-bit device layout is chosen from (docs/47 §B2, option 1: a compact window at a base fixed at
/// build time): where this start put the executable and the system's shared library cache (both move from start to
/// start), every base from 4 to 64 GiB at which a 5 GiB window can be reserved now, and how much address space can
/// be held at once. A base is usable only if it is free at every start: run the probe several times and compare.
fn layout64() {
    const GIB: u64 = 1 << 30;
    #[cfg(target_vendor = "apple")]
    {
        extern "C" {
            fn _dyld_get_shared_cache_range(length: *mut usize) -> *const core::ffi::c_void;
        }
        // SAFETY: plain queries of the loader; image 0 is the executable
        let (image, slide, cache, cache_len) = unsafe {
            let mut n = 0usize;
            let c = _dyld_get_shared_cache_range(&mut n) as u64;
            (libc::_dyld_get_image_header(0) as u64, libc::_dyld_get_image_vmaddr_slide(0) as u64, c, n as u64)
        };
        crate::flog!(
            "probe: layout: the executable at {image:#x} (slide {slide:#x}); the shared library cache {cache:#x} to {:#x} ({:.2} GiB)",
            cache + cache_len,
            cache_len as f64 / GIB as f64
        );
    }
    let free: Vec<u64> = (4..=64u64)
        .filter(|g| {
            let ok = nxrt::sys::reserve(g * GIB, 5 * GIB, false);
            if ok {
                nxrt::sys::release(g * GIB);
            }
            ok
        })
        .collect();
    crate::flog!(
        "probe: layout: a 5 GiB window can be reserved at these bases (GiB) of 4 to 64: {}",
        free_words(&free)
    );
    // how much can be held at once, in pieces of 1 GiB wherever the system puts them (at most 256)
    let mut held = Vec::new();
    while held.len() < 256 {
        match nxrt::sys::reserve_anywhere(GIB, false) {
            Some(at) => held.push(at),
            None => break,
        }
    }
    let (lo, hi) = (held.iter().min().copied().unwrap_or(0), held.iter().max().copied().unwrap_or(0));
    crate::flog!(
        "probe: layout: {} GiB held at once in 1 GiB pieces{} (the lowest at {lo:#x}, the highest at {hi:#x})",
        held.len(),
        if held.len() == 256 { ", the most asked for" } else { ", then refused" }
    );
    for at in held {
        nxrt::sys::release(at);
    }
}

/// Bases as runs: "8-23, 40, 42-64"; "none" when empty.
fn free_words(free: &[u64]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < free.len() {
        let mut j = i;
        while j + 1 < free.len() && free[j + 1] == free[j] + 1 {
            j += 1;
        }
        out.push(if j > i { format!("{}-{}", free[i], free[j]) } else { free[i].to_string() });
        i = j + 1;
    }
    if out.is_empty() {
        "none".into()
    } else {
        out.join(", ")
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

/// The thread account's words: each thread's CPU time between two readings `secs` apart, the busiest first, as
/// milliseconds of CPU a second, the share of it on performance cores, and its priority (now / base). Threads
/// under 1 ms a second are left out; `most` threads at most.
pub fn thread_words(before: &[nxrt::sys::ThreadUse], after: &[nxrt::sys::ThreadUse], secs: f64, most: usize) -> String {
    let secs = secs.max(1e-3);
    let mut rows: Vec<(f64, String)> = after
        .iter()
        .filter_map(|a| {
            let b = before.iter().find(|b| b.tid == a.tid);
            let cpu = a.cpu_ns.saturating_sub(b.map_or(0, |b| b.cpu_ns)) as f64 / 1e6 / secs;
            if cpu < 1.0 {
                return None;
            }
            let cores = match (a.cores, b.and_then(|b| b.cores)) {
                (Some((p1, e1)), was) => {
                    let (p0, e0) = was.unwrap_or((0, 0));
                    let (p, e) = (p1.saturating_sub(p0) as f64, e1.saturating_sub(e0) as f64);
                    if p + e > 0.0 {
                        format!("{:.0}% on performance cores", 100.0 * p / (p + e))
                    } else {
                        "core type not counted".into()
                    }
                }
                _ => "core type unknown".into(),
            };
            let name = if a.name.is_empty() { format!("thread {}", a.tid) } else { a.name.clone() };
            Some((cpu, format!("{name} {cpu:.0} ms/s ({cores}, priority {}/{})", a.priority.0, a.priority.1)))
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let all = rows.iter().fold(0.0f64, |s, r| s + r.0);
    let shown: Vec<String> = rows.iter().take(most).map(|r| r.1.clone()).collect();
    format!("{all:.0} ms of CPU a second in {} threads: {}", rows.len(), shown.join("; "))
}

/// The thread account, every 5 s from the front loop: which threads used the CPU since the last line, on which
/// kind of core and at what priority (iOS puts a thread of low priority on the efficiency cores).
pub fn thread_line() {
    static LAST: std::sync::Mutex<Option<(std::time::Instant, Vec<nxrt::sys::ThreadUse>)>> =
        std::sync::Mutex::new(None);
    let now = (std::time::Instant::now(), nxrt::sys::threads());
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((t, before)) = last.as_ref() {
        crate::flog!(
            "threads: {}",
            thread_words(before, &now.1, now.0.duration_since(*t).as_secs_f64(), 14)
        );
    }
    *last = Some(now);
}

/// The footprint's parts for the memory line: the figure the system ends an app at and what the kernel says it is
/// made of. "other" is what the kernel names no part for (page tables, memory the GPU's driver maps for us).
pub fn footprint_words(f: nxrt::sys::Footprint) -> String {
    let mb = |v: u64| v >> 20;
    let named = f.internal + f.compressed;
    format!(
        "; footprint {} MB (peak {}): anonymous in memory {}, compressed {}, the rest {} (what the GPU's driver \
         holds unmapped, page tables); the kernel's tags: graphics {}, purgeable not volatile {}; outside the \
         footprint: file pages {} MB, reusable {} MB",
        mb(f.footprint),
        mb(f.peak),
        mb(f.internal),
        mb(f.compressed),
        mb(f.footprint.saturating_sub(named)),
        mb(f.graphics),
        mb(f.purgeable),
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

/// The probe under the hosted start (docs/48 §4.3): the same worker, in a view the host gave (`hosted.rs`).
#[cfg(target_os = "ios")]
pub fn run_hosted() {
    run();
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

#[cfg(test)]
mod tests {
    use nxrt::sys::{Footprint, ThreadUse};

    fn t(tid: u64, name: &str, cpu_ms: u64, cores: Option<(u64, u64)>, pri: i32) -> ThreadUse {
        ThreadUse {
            tid,
            name: name.into(),
            cpu_ns: cpu_ms * 1_000_000,
            cores: cores.map(|(p, e)| (p * 1_000_000, e * 1_000_000)),
            priority: (pri, pri),
        }
    }

    /// The free bases are said as runs.
    #[test]
    fn free_bases_are_said_as_runs() {
        use super::free_words;
        assert_eq!(free_words(&[]), "none");
        assert_eq!(free_words(&[8]), "8");
        assert_eq!(free_words(&[8, 9, 10, 23, 40, 41]), "8-10, 23, 40-41");
    }

    #[test]
    fn the_thread_account_is_the_difference_of_two_readings_busiest_first() {
        let before = [t(1, "guest 0x1", 1000, Some((900, 100)), 31), t(2, "replay", 500, Some((0, 500)), 20)];
        let after = [
            t(1, "guest 0x1", 3000, Some((1400, 1600)), 31),
            t(2, "replay", 4500, Some((0, 4500)), 20),
            t(3, "", 1002, None, 4),
            t(4, "new", 50, Some((50, 0)), 47),
        ];
        let s = super::thread_words(&before, &after, 5.0, 14);
        // 2000 + 4000 + 50 ms over 5 s; thread 3 used 200 ms/s but had no reading before, so all of it counts
        assert_eq!(
            s,
            "1410 ms of CPU a second in 4 threads: replay 800 ms/s (0% on performance cores, priority 20/20); guest \
             0x1 400 ms/s (25% on performance cores, priority 31/31); thread 3 200 ms/s (core type unknown, priority \
             4/4); new 10 ms/s (100% on performance cores, priority 47/47)"
        );
        // only the busiest are shown, the sum is of all; a thread under 1 ms a second is not counted
        let s = super::thread_words(&before, &after, 5.0, 1);
        assert!(s.starts_with("1410 ms of CPU a second in 4 threads: replay 800 ms/s") && !s.contains("guest"), "{s}");
        assert_eq!(super::thread_words(&after, &after, 5.0, 14), "0 ms of CPU a second in 0 threads: ");
    }

    #[test]
    fn the_footprint_words_name_each_part_and_what_is_left() {
        let m = 1u64 << 20;
        let s = super::footprint_words(Footprint {
            footprint: 2400 * m,
            peak: 2500 * m,
            internal: 300 * m,
            compressed: 900 * m,
            external: 40 * m,
            graphics: 800 * m,
            purgeable: 1000 * m,
            reusable: 7 * m,
        });
        assert_eq!(
            s,
            "; footprint 2400 MB (peak 2500): anonymous in memory 300, compressed 900, the rest 1200 (what the GPU's \
             driver holds unmapped, page tables); the kernel's tags: graphics 800, purgeable not volatile 1000; \
             outside the footprint: file pages 40 MB, reusable 7 MB"
        );
    }

    /// The kernel's own answers on this machine: this thread is there with CPU time, and the footprint is not 0.
    #[test]
    fn this_process_has_threads_and_a_footprint() {
        let mut x = 0u64;
        for i in 0..20_000_000u64 {
            x = x.wrapping_mul(31).wrapping_add(i);
        }
        std::hint::black_box(x);
        let all = nxrt::sys::threads();
        assert!(all.iter().any(|t| t.cpu_ns > 0), "{all:?}");
        assert!(all.iter().all(|t| t.priority.1 > 0), "{all:?}");
        let f = nxrt::sys::footprint().unwrap();
        assert!(f.footprint > 1 << 20 && f.internal > 0, "{f:?}");
    }
}
