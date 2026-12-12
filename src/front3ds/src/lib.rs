//! nxfront3ds: a built 3DS game's entry. The game's code DLL (`<name>_code.dll`: the generated C
//! and this library) exports `nxrs_game_main`, which calls `nxfront3ds_main(argc, argv)`. It runs
//! the Switch front end's own setup (`nxfront`: the ini, the log file, the window, the keyboard
//! and pads, the control pipe, the metrics files, the graceful exit), then boots the title on the
//! 3DS engine: the exe image from the data folder, the code tables from this DLL, the OS
//! services (os3ds), the GPU (gpu3ds, on `NXGFX_GPU`) and the guest CPU host (runtime3ds).
//!
//! What the window shows is both LCDs read back from guest memory at each buffer swap, composed
//! in the `front::ds` layout and blitted with GDI (`present`); player 1 is the 3DS pad (`pad`);
//! the control pipe answers the Switch commands with 3DS handlers where the Switch ones read
//! graphics (`ctl`); the 3DS anomalies go to the log in the shapes the harness reads (`feed`).

#![allow(clippy::missing_safety_doc)]

pub mod ctl;
pub mod feed;
pub mod pad;
pub mod present;
pub mod romfs;

use nxfront::flog;
use romfs::romfs_image;
use os3ds::Host;
use runtime3ds::Process3ds;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// the running title, for the control pipe, the present loop and the anomaly feed
pub struct Running {
    pub host: Arc<Host>,
    pub process: &'static Process3ds,
    pub gpu: Arc<gpu3ds::Gpu>,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

pub fn running() -> Option<&'static Running> {
    RUNNING.get()
}

/// guest slices: the instructions a thread runs before the core goes round (3DS-W5b's value)
const SLICE: i32 = 200_000;

impl Running {
    /// both LCDs as upright RGBA (top 400x240, bottom 320x240), `None` before the title set one
    pub fn screens(&self) -> [Option<Vec<u8>>; 2] {
        // the scan-out reads guest memory; a GPU-resident target over a framebuffer lands first
        let guest = os3ds::services::gsp::Phys(&self.process.memory);
        self.gpu.read_screens(&guest).map(|i| i.map(|i| i.rgba))
    }
}

/// `int nxfront3ds_main(int argc, char **argv)`: the 3DS game's entry
#[cfg(not(target_os = "macos"))]
#[no_mangle]
pub unsafe extern "C" fn nxfront3ds_main(argc: i32, argv: *const *const core::ffi::c_char) -> i32 {
    let args: Vec<String> = (0..argc.max(0) as usize)
        .map(|i| std::ffi::CStr::from_ptr(*argv.add(i)).to_string_lossy().into_owned())
        .collect();
    nxfront::setup(&args);
    // the window is GDI-presented from gpu3ds' read-back: no Switch graphics device (3DS-W5d)
    nxfront::NO_SWITCH_GRAPHICS.store(true, std::sync::atomic::Ordering::Release);
    // the screen layout (ds_layout) from the ini, F9 and the F1 page's Screens (before the window opens: a
    // title kept in split opens with its screen window)
    nxfront::ds::screens::enable();
    // the harness's `shot` captures the 3DS present's composited canvas (docs/43 R19)
    nxfront::capture::set_3ds_shot_handler(std::sync::Arc::new(|path| {
        *crate::present::SHOT.lock().unwrap() = Some(path.to_path_buf());
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(2) {
            if path.is_file() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    }));
    nxfront::start();
    match boot() {
        Ok(stop) => nxfront::quit(&format!("the title stopped: {stop}")),
        Err(e) => {
            flog!("[RED] 3ds: the title could not start: {e}");
            nxfront::quit("the title could not start")
        }
    }
}

/// The 3DS entry on macOS: the AppKit event loop owns the process's main thread, so the boot runs on a
/// 16 MiB worker and the window's software present (`present.rs`) runs beside it (the 64-bit game's same
/// shape, `front/src/lib.rs`). A window close ends the boot (`stop_boot`), so the worker returns and the
/// process exits with the boot's stop.
#[cfg(target_os = "macos")]
#[no_mangle]
pub unsafe extern "C" fn nxfront3ds_main(argc: i32, argv: *const *const core::ffi::c_char) -> i32 {
    let args: Vec<String> = (0..argc.max(0) as usize)
        .map(|i| std::ffi::CStr::from_ptr(*argv.add(i)).to_string_lossy().into_owned())
        .collect();
    nxfront::setup(&args);
    // the window is software-presented from gpu3ds' read-back: no Switch graphics device (3DS-W5d)
    nxfront::NO_SWITCH_GRAPHICS.store(true, std::sync::atomic::Ordering::Release);
    nxfront::ds::screens::enable();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let handle = std::thread::Builder::new()
        .name("3ds boot".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let _ = ready_rx.recv();
            nxfront::start_workers();
            let code = match boot() {
                Ok(stop) => {
                    flog!("exit: the title stopped: {stop}");
                    0
                }
                Err(e) => {
                    flog!("[RED] 3ds: the title could not start: {e}");
                    1
                }
            };
            nxfront::window::quit_with(code);
        });
    let exit = nxfront::window::run_main(nxfront::game().title.clone(), ready_tx);
    // the window ended first (a player's close): the boot stops and wakes every guest thread, so the
    // worker's present loop and the CPU host return and the join below completes
    if let Some(r) = running() {
        if !r.process.stopped() {
            r.process.stop_boot("the window closed".into());
        }
    }
    if let Ok(h) = handle {
        let _ = h.join();
    }
    exit
}

/// the title from its data folder, booted; returns why it stopped
fn boot() -> Result<String, String> {
    let data = nxfront::game().data.clone();
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let code = read(&data.join("exefs").join("code"))?;
    let exheader = read(&data.join("exefs").join("exheader.bin"))?;
    if exheader.len() < 0x400 {
        return Err(format!("the exheader in {} is short ({} bytes)", data.display(), exheader.len()));
    }
    let header = translator3ds::rom::ExHeader::read(&exheader);
    let image = translator3ds::image::Image::from_code(&header, &code);
    let program_id = os3ds::launch::exheader_program_id(&exheader);
    // the generated code is in this same DLL: its recomp_* exports are found through our own image
    let mut library = runtime3ds::dispatch::Library::open_self(nxfront3ds_main as *const core::ffi::c_void)?;
    flog!(
        "3ds: program {program_id:016X} ({}), code {} (abi {}, generation {})",
        header.title,
        library.describe(),
        library.abi,
        library.generation
    );
    let memory = Arc::new(runtime3ds::mem::Memory::new().map_err(|e| e.to_string())?);
    os3ds::launch::map_image(&memory, &image, header.bss_size)?;
    os3ds::launch::map_regions(&memory, &exheader)?;
    let (mode, app_memory, _) = os3ds::launch::memory_mode(&exheader);
    flog!("3ds: memory mode {mode}, {} MiB of application memory", app_memory >> 20);
    let stale = library.check(0, 0, |address, out| {
        let offset = address.wrapping_sub(image.text.base) as usize;
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = code.get(offset + i).copied().unwrap_or(0);
        }
    });
    flog!("3ds: origins checked, {stale} functions stale");
    // the save: the harness's copy (NXOS_SAVE, as for Switch titles), else the data folder's
    let save = std::env::var_os("NXOS_SAVE").map(std::path::PathBuf::from).unwrap_or_else(|| data.join("save"));
    std::fs::create_dir_all(&save).map_err(|e| format!("{}: {e}", save.display()))?;
    let host = Host::new_with(data.join("romfs"), &save, data.join("sdmc"), Vec::new());
    flog!("3ds: romfs {}, save {}", data.join("romfs").display(), save.display());
    match os3ds::launch::staged_dump(&data).map(|dump| (romfs_image(&dump), dump)) {
        Some((Ok((reader, base, size, how)), dump)) => {
            flog!("3ds: RomFS image {} + {base:#x}, {size:#x} bytes ({how})", dump.display());
            host.set_romfs_image(reader, base, size);
        }
        Some((Err(why), dump)) => flog!(
            "[RED] 3ds: the RomFS image of {} cannot be read ({why}): the title's own RomFS reads will be refused",
            dump.display()
        ),
        None => flog!("[RED] 3ds: romfs.source names no dump: the title's own RomFS reads will be refused"),
    }
    let gpu = Arc::new(gpu3ds::Gpu::new(true));
    flog!("3ds: gpu {}", gpu.device);
    let _ = host.gpu.set(gpu.clone());
    let options = runtime3ds::BootOptions {
        slice: SLICE,
        // a game runs until it is closed: no wall clock or instruction cap
        time_cap: std::time::Duration::from_secs(10 * 365 * 24 * 3600),
        tick_cap: u64::MAX,
        ..Default::default()
    };
    let process: &'static Process3ds = Box::leak(Box::new(Process3ds::new(library, memory, options)));
    let _ = RUNNING.set(Running { host: host.clone(), process, gpu });
    let running = RUNNING.get().ok_or("the running title was not kept")?;
    ctl::register();
    present::start(running);
    feed_start(running);
    flog!("3ds: booting at {:#x}", image.entry);
    let report =
        os3ds::nxos3ds_main(host, process, program_id, image.entry, os3ds::launch::STACK_TOP, os3ds::launch::STACK_SIZE)?;
    feed_once(running, &mut FeedState::default());
    Ok(format!("{:?}", report.stop))
}

/// what the feed has said so far
#[derive(Default)]
struct FeedState {
    seen: std::collections::HashSet<String>,
    /// (service, command, result) already logged once
    ipc_seen: std::collections::HashSet<String>,
    host_log: usize,
    cpu_log: usize,
    gpu_notes: usize,
    faults: u64,
    /// the interpreter count the hints file was last written at
    hinted: u64,
    /// the file was merged once this run (D27: so an earlier file's garbage starts go even when
    /// this run interprets nothing)
    hints_merged: bool,
}

/// `<data>\discovered.tsv`: this run's interpreter starts and the file's earlier lines, one set
fn write_hints(running: &Running, data: &Path) -> Result<usize, String> {
    let (path, run) = (data.join("discovered.tsv"), data.join("discovered.run.tsv"));
    running.process.recorder.write_hints(&run).map_err(|e| e.to_string())?;
    let text = runtime3ds::prof::merge_hints(
        &std::fs::read_to_string(&path).unwrap_or_default(),
        &std::fs::read_to_string(&run).unwrap_or_default(),
        |address| runtime3ds::prof::is_hint(&running.process.memory, address),
    );
    let _ = std::fs::remove_file(&run);
    std::fs::write(&path, &text).map_err(|e| e.to_string())?;
    Ok(text.lines().count())
}

/// the anomaly feed: once a second (see `feed`)
fn feed_start(running: &'static Running) {
    let _ = std::thread::Builder::new().name("3ds feed".into()).spawn(move || {
        let mut state = FeedState::default();
        while !nxfront::quitting() && !running.process.stopped() {
            feed_once(running, &mut state);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

fn feed_once(running: &Running, state: &mut FeedState) {
    let (lines, next) = running.host.log_since(state.host_log);
    state.host_log = next;
    for line in &lines {
        if feed::keep_line(line) {
            flog!("3ds os: {line}");
        } else if let Some(first) = feed::first_ipc(&mut state.ipc_seen, line) {
            flog!("3ds os: {first}");
        }
    }
    let (lines, next) = running.process.log_since(state.cpu_log);
    state.cpu_log = next;
    for line in &lines {
        flog!("3ds cpu: {line}");
    }
    // gpu3ds' notes: each new draw shape and geometry set-up (3DS-W5c)
    let (lines, next) = running.gpu.notes_since(state.gpu_notes);
    state.gpu_notes = next;
    for line in &lines {
        flog!("3ds gpu: {line}");
    }
    // 3DS-W5d: where the GPU's second went (lists, passes, uploads, read-backs and why, waits)
    flog!("3ds gpu profile: {}", running.gpu.profile_since_last());
    let (host_gaps, cpu_gaps, gpu_gaps) = (running.host.gaps(), running.process.gaps(), running.gpu.gaps());
    for ledger in [&host_gaps, &cpu_gaps, &gpu_gaps] {
        for line in feed::new_gaps(&mut state.seen, ledger) {
            flog!("{line}");
            *present::FAULT_REQUEST.lock().unwrap() = Some(line.clone());
        }
    }
    // the code the interpreter had to run starts functions in the next build (nxrs-build reads
    // `<data>\discovered.tsv`), as the developer harness wrote it; earlier runs' hints are kept
    let interpreted = running.process.interp_total();
    if interpreted != state.hinted || !state.hints_merged {
        state.hinted = interpreted;
        state.hints_merged = true;
        match write_hints(running, &nxfront::game().data) {
            Ok(n) => flog!("3ds: {n} interpreted code starts kept in discovered.tsv for the next build"),
            Err(e) => flog!("[RED] 3ds: discovered.tsv: {e}"),
        }
    }
    let stats = running.process.memory.stats();
    if stats.faults > state.faults {
        flog!(
            "3ds guest fault: {} new, {} in all (last at {:#x})",
            stats.faults - state.faults,
            stats.faults,
            stats.last_fault
        );
        *present::FAULT_REQUEST.lock().unwrap() = Some(format!("a guest fault at {:#x}", stats.last_fault));
        state.faults = stats.faults;
    }
    let sum = |ledger: &[(String, u64)], pick: bool| -> u64 {
        ledger.iter().filter(|(l, _)| feed::is_missing_stage(l) == pick).map(|(_, n)| n).sum()
    };
    let totals = feed::Totals {
        frame: nxos::nvn::presents(),
        gap_answers: sum(&host_gaps, false) + sum(&cpu_gaps, false) + sum(&gpu_gaps, false),
        interpreted: running.process.interp_total(),
        faults: stats.faults,
        missing_stage: sum(&gpu_gaps, true),
    };
    flog!("{}", feed::totals_line(&totals));
    for (name, value) in [
        ("ds_gap_answers", totals.gap_answers),
        ("ds_interpreted_blocks", totals.interpreted),
        ("ds_guest_faults", totals.faults),
        ("ds_draws_missing_stage", totals.missing_stage),
    ] {
        nxconfig::metrics::counter(name).store(value, std::sync::atomic::Ordering::Relaxed);
    }
}
