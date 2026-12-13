//! nxfront: the front end and the game's entry. It owns the one game window (graphics presents into it), the settings
//! file `<name>.ini`, the hotkeys, the keyboard and mouse as player 1's controller, screenshots, video recording, frame
//! generation (LSFG through the player's own Lossless.dll), the control pipe, the metrics files and the log file.
//! See README.md.
//!
//! The game executable's code DLL calls `nxfront_main(argc, argv, mods, count)` (the runtime's `nxrt_main` contract)
//! instead of `nxos_main`: it opens the ini, applies `--key=value` arguments for this run, opens the window, starts
//! the controllers and the 60 Hz front-end loop, then boots the game through the os layer.

#![allow(clippy::missing_safety_doc)]

pub mod capture;
pub mod ctl;
pub mod ds;
pub mod help;
// the engine started inside another program's process (the mobile launcher, docs/48 §4.3); its path rules are
// plain functions, tested on every host
#[cfg(any(target_os = "ios", test))]
pub mod hosted;
// the linked build's own UUID in a device's run log
#[cfg(any(target_os = "ios", all(test, target_vendor = "apple")))]
mod identity;
pub mod keys;
pub mod lsfg;
// the Frame Rate rows and their setter: the menu bar's on macOS, the on-screen pad's gear on iOS
#[cfg(target_vendor = "apple")]
pub mod menu_macos;
pub mod metrics;
#[cfg(any(target_os = "ios", test))]
mod test_route;
// the front end without a game (docs/47 M0): built where the window owns the main thread
#[cfg(target_vendor = "apple")]
pub mod probe;
pub mod rec;
#[cfg(windows)]
pub mod screen_window;
#[cfg(windows)]
pub mod window;
#[cfg(target_os = "linux")]
#[path = "window_linux.rs"]
pub mod window;
// macOS (AppKit) and iOS (UIKit): the same winit window, the platform's own pieces inside it
#[cfg(target_vendor = "apple")]
#[path = "window_macos.rs"]
pub mod window;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

pub struct Game {
    pub exe_dir: PathBuf,
    pub name: String,
    pub title: String,
    pub data: PathBuf,
}

static GAME: OnceLock<Game> = OnceLock::new();
pub fn game() -> &'static Game {
    GAME.get().expect("front: not started")
}

static QUIT: AtomicBool = AtomicBool::new(false);
pub static FRAME_SKIP: AtomicU32 = AtomicU32::new(0);
/// A front end whose game draws through another GPU path (the 3DS engine: gpu3ds, its own device, a GDI
/// present) sets this before `start`: the window then never hands itself to the Switch graphics, which would
/// bring up that device (on `NXGFX_GPU`) only to sit idle (3DS-RUN's gap). Switch games never set it.
pub static NO_SWITCH_GRAPHICS: AtomicBool = AtomicBool::new(false);

/// `[front t] ...` on stderr (the run's log).
pub fn line(msg: &str) {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr().lock(),
        "[front {:8.3}] {msg}",
        nxos::log::secs()
    );
}
#[macro_export]
macro_rules! flog {
    ($($a:tt)*) => { $crate::line(&format!($($a)*)) };
}

/// The game's display title: control.nacp's first non-empty name, else the executable's name.
fn title_of(data: &Path, name: &str) -> String {
    if let Ok(n) = std::fs::read(data.join("control.nacp")) {
        for i in 0..16 {
            let o = i * 0x300;
            if let Some(b) = n.get(o..o + 0x200) {
                let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
                if end > 0 {
                    return String::from_utf8_lossy(&b[..end]).into_owned();
                }
            }
        }
    }
    name.to_string()
}

/// A GUI-subsystem process started without redirected output has no stdout / stderr: the log goes to
/// `<name>.log` beside the executable, so a player's run always leaves one.
#[cfg(unix)]
fn log_to_file_when_detached(dir: &Path, name: &str) {
    // Linux/macOS: started from a desktop entry or a file manager, stderr is /dev/null (or closed): the log goes to
    // the file then. A terminal, a pipe or a file keeps it.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        let open = libc::fstat(2, &mut st) == 0;
        let devnull = open && (st.st_mode & libc::S_IFMT) == libc::S_IFCHR && libc::isatty(2) == 0;
        if open && !devnull {
            return;
        }
        let p = std::ffi::CString::new(
            dir.join(format!("{name}.log"))
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap_or_default();
        let fd = libc::open(
            p.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
            0o644,
        );
        if fd >= 0 {
            libc::dup2(fd, 1);
            libc::dup2(fd, 2);
            libc::close(fd);
        }
    }
}

#[cfg(windows)]
fn log_to_file_when_detached(dir: &Path, name: &str) {
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Console::*;
    unsafe {
        let e = GetStdHandle(STD_ERROR_HANDLE);
        if !e.is_null() && e != INVALID_HANDLE_VALUE && GetFileType(e) != FILE_TYPE_UNKNOWN {
            return;
        }
        let p: Vec<u16> = dir.join(format!("{name}.log")).as_os_str().encode_wide_z();
        let h = CreateFileW(
            p.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if h != INVALID_HANDLE_VALUE {
            SetStdHandle(STD_OUTPUT_HANDLE, h);
            SetStdHandle(STD_ERROR_HANDLE, h);
        }
    }
}

pub trait WideZ {
    fn encode_wide_z(&self) -> Vec<u16>;
}
impl WideZ for std::ffi::OsStr {
    #[cfg(windows)]
    fn encode_wide_z(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0)).collect()
    }
    #[cfg(not(windows))]
    fn encode_wide_z(&self) -> Vec<u16> {
        self.to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    }
}
impl WideZ for str {
    fn encode_wide_z(&self) -> Vec<u16> {
        self.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

/// The graceful exit's time limits (nxnative hle_lifecycle.c): graphics' drain is waited for at most `DRAIN`, and the
/// whole exit at most `DEADLINE`; past it the process ends all the same.
pub const EXIT_DRAIN: std::time::Duration = std::time::Duration::from_millis(1500);
pub const EXIT_DEADLINE: std::time::Duration = std::time::Duration::from_millis(4000);

/// The graceful exit's steps, in nxnative's order (hle_lifecycle.c): the writers of state stopped (controllers quiet,
/// recording finished), the sound paused, graphics drained beside the rest (waited for at most `drain_for`: a draw
/// compiling its pipeline can take seconds), then what the run keeps written (the pipeline cache, the settings).
/// Returns whether the drain finished in time.
pub fn graceful_exit(
    stop_writers: &dyn Fn(),
    pause_audio: &dyn Fn(),
    drain: Box<dyn FnOnce() + Send>,
    keep: &dyn Fn(),
    drain_for: std::time::Duration,
) -> bool {
    stop_writers();
    pause_audio();
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("exit drain".into())
        .spawn(move || {
            drain();
            let _ = tx.send(());
        });
    let drained = rx.recv_timeout(drain_for).is_ok();
    keep();
    drained
}

/// Ends the run: controllers quiet, recording finished, the sound paused, graphics drained, settings and caches
/// written, then the process ends without joining the guest threads (TerminateProcess); a watchdog ends it
/// all the same if the exit is stuck.
pub fn quit(why: &str) -> ! {
    if !QUIT.swap(true, Ordering::AcqRel) {
        let t0 = std::time::Instant::now();
        flog!("exit: {why}");
        // hosted (docs/48 §4.3): the reason `ended` gives the host
        #[cfg(target_os = "ios")]
        hosted::set_reason(why);
        // Before the watchdog can terminate us: detached pipeline compiles are not crashes on normal quit.
        // This only closes their disk journal; it never waits for a driver compile or a GPU fence.
        nxgfx::vk::pipe::begin_clean_shutdown();
        // a screenshot read back just before the quit is still with its writer thread: on disk first (a 2560x1440
        // one takes ~0.1 s)
        if !nxgfx::vk::shot::wait_written(std::time::Duration::from_secs(2)) {
            flog!("exit: a screenshot was still being written after 2 s and is left");
        }
        let _ = std::thread::Builder::new()
            .name("exit deadline".into())
            .spawn(|| {
                std::thread::sleep(EXIT_DEADLINE);
                flog!(
                    "[RED] graceful exit not done in {:.1} s, exiting at once",
                    EXIT_DEADLINE.as_secs_f64()
                );
                end_process();
            });
        let drained = graceful_exit(
            &|| {
                nxos::input::shutdown();
                rec::stop();
            },
            &nxos::media::sink::pause_for_exit,
            Box::new(nxgfx::vk::queue::finish),
            &|| {
                metrics::tick();
                nxgfx::save_caches();
                nxconfig::flush();
                nxos::nvn::report();
                for line in nxos::services::audio::report() {
                    nxos::log::line(&line);
                }
                if let Some(_k) = nxrt::kernel::try_get() {
                    nxos::log::line("guest threads at exit:");
                    for line in nxrt::kernel::dump_threads().lines() {
                        nxos::log::line(&format!("  {line}"));
                    }
                }
                nxos::log::report_gaps("exit");
                // a 32-bit program: what its boot reached, its threads' stops, SVC and host-call counts
                if !nxrt::a32::run::host_calls().is_empty() {
                    let s =
                        nxos::boot32::summary("32-bit program at exit", None, nxos::log::secs());
                    for l in s.lines() {
                        nxos::log::line(l);
                    }
                }
                ctl::cleanup();
            },
            EXIT_DRAIN,
        );
        if !drained {
            flog!("[RED] graceful exit: graphics not drained in {:.1} s (a draw under way); the pipeline cache is written all the same", EXIT_DRAIN.as_secs_f64());
        }
        flog!("Exit. ({:.3} s)", t0.elapsed().as_secs_f64());
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        end_process()
    }
    // another path is ending the process (the first quit, or its deadline): wait for it
    loop {
        std::thread::park();
    }
}

/// The console's Ctrl+C, Ctrl+Break and close (Windows), SIGINT and SIGTERM (Linux): the graceful exit, as the
/// window's close does (nxnative hle_lifecycle.c's SIGTERM).
pub fn install_exit_handlers() {
    #[cfg(windows)]
    unsafe {
        unsafe extern "system" fn on_ctrl(kind: u32) -> windows_sys::core::BOOL {
            let why = match kind {
                0 => "Ctrl+C in the console",
                1 => "Ctrl+Break in the console",
                2 => "the console closed",
                5 => "the user logged off",
                6 => "the system shut down",
                _ => return 0,
            };
            quit(why)
        }
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(on_ctrl), 1);
    }
    #[cfg(unix)]
    unsafe {
        static SIG: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
        extern "C" fn on_sig(s: libc::c_int) {
            SIG.store(s, Ordering::Release);
        }
        libc::signal(libc::SIGTERM, on_sig as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_sig as *const () as libc::sighandler_t);
        // the exit runs on an ordinary thread, not in the handler
        let _ = std::thread::Builder::new()
            .name("exit signals".into())
            .spawn(|| loop {
                match SIG.load(Ordering::Acquire) {
                    0 => std::thread::sleep(std::time::Duration::from_millis(20)),
                    s => quit(if s == libc::SIGTERM {
                        "SIGTERM"
                    } else {
                        "SIGINT"
                    }),
                }
            });
    }
}

fn end_process() -> ! {
    // the control socket, also when the watchdog ends a stuck exit before the graceful exit's own cleanup
    ctl::cleanup();
    // hosted (docs/48 §4.3): the process is the host's; it is told the game ended and ends the process itself
    #[cfg(target_os = "ios")]
    if hosted::active() {
        hosted::ended(0, "");
    }
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Threading::TerminateProcess(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            0,
        );
    }
    // Linux/macOS: _exit ends the process at once, without joining the guest threads or running exit handlers (the
    // drivers' atexit work under a live device can hang)
    #[cfg(unix)]
    unsafe {
        libc::_exit(0);
    }
    #[allow(unreachable_code)]
    std::process::exit(0)
}

pub fn quitting() -> bool {
    QUIT.load(Ordering::Acquire)
}

/// The window title's state for the Frame Rate toggle's display cap (slot 0, F4's): while a cap is in force, how
/// many of the game's frames a second are shown; once it is gone, what F4 would say of the ini's limit (nothing
/// at the usual 60).
fn cap_state(cap: u32, limit: u32) -> String {
    match (cap, limit) {
        (0, 0) => "FPS limit: unlimited".into(),
        (0, _) => String::new(),
        (c, _) => format!("showing {c} fps"),
    }
}

/// Whether the front loop writes the memory line every 10 s: always on iOS (docs/47 C2.5), on macOS when asked.
#[cfg(target_vendor = "apple")]
fn memory_line_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| cfg!(target_os = "ios") || std::env::var("NXRS_MEMORY_LINE").as_deref() == Ok("1"))
}

/// The 60 Hz front-end loop: input focus, the mouse stick, the ini (once a second), recordings, metrics, timed exits.
fn front_loop() {
    #[cfg(target_os = "ios")]
    let mut route = test_route::runner();
    let period = std::time::Duration::from_nanos(16_666_667);
    let mut next = std::time::Instant::now();
    let mut tick: u64 = 0;
    let mut fps_at = std::time::Instant::now();
    let mut fps_presents = nxos::nvn::presents();
    let mut cap_said = 0u32;
    let seconds = std::env::var("NXRS_SECONDS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .or_else(|| nxconfig::string("seconds").parse().ok())
        .filter(|s| *s > 0.0);
    let t0 = std::time::Instant::now();
    // Apple: where the game's threads spend their time, in the log (`NXRS_SAMPLE`)
    #[cfg(target_vendor = "apple")]
    nxrt::hostsample::start();
    loop {
        window::poll_input();
        #[cfg(target_os = "ios")]
        route();
        rec::tick();
        // iOS: the memory line every 10 s (what is left when the system ends the app for memory, docs/47 C2.5)
        // macOS: the same line under `NXRS_MEMORY_LINE=1` (the footprint's parts of a device's configuration, seen here)
        #[cfg(target_vendor = "apple")]
        if tick % 600 == 0 && memory_line_wanted() {
            probe::memory_line("while the game runs");
        }
        // and the thread account every 5 s: which threads used the CPU, on which kind of core
        #[cfg(target_vendor = "apple")]
        if tick % 300 == 0 && memory_line_wanted() {
            probe::thread_line();
        }
        // iOS: `NXRS_SHOTS=10,30,60` (Documents/env.txt): the presented picture into Documents/captures at those
        // seconds (`shot-<seconds>.png`). Nothing outside a device's app can ask it for a picture, and whoever runs
        // it may not see its screen: the files come back through the Files app or the container's download
        #[cfg(target_os = "ios")]
        if tick % 60 == 0 {
            static TAKEN: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
            let now = t0.elapsed().as_secs();
            let due: Vec<u64> = std::env::var("NXRS_SHOTS")
                .unwrap_or_default()
                .split(',')
                .filter_map(|s| s.trim().parse().ok())
                .filter(|s| *s <= now && !TAKEN.lock().unwrap().contains(s))
                .collect();
            for s in due {
                TAKEN.lock().unwrap().push(s);
                let dir = capture::captures_dir();
                let _ = std::fs::create_dir_all(&dir);
                capture::screenshot_to(&dir.join(format!("shot-{s:04}.png")));
            }
        }
        if tick % 60 == 0 {
            let now_presents = nxos::nvn::presents();
            let elapsed = fps_at.elapsed().as_secs_f64();
            if elapsed > 0.0 {
                window::set_fps(now_presents.saturating_sub(fps_presents) as f64 / elapsed);
            }
            fps_at = std::time::Instant::now();
            fps_presents = now_presents;
            // the Frame Rate toggle's display cap beside the FPS (which stays the game's own frames a second)
            let cap = nxconfig::fps_cap_live();
            if cap != cap_said {
                cap_said = cap;
                window::set_state(0, &cap_state(cap, nxconfig::fps_limit_hz()));
            }
            if nxconfig::poll() {
                flog!(
                    "settings: {} reloaded",
                    nxconfig::path()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                );
            }
            metrics::tick();
        }
        // the stuck-mutex healer, each frame
        if let Some(k) = nxrt::kernel::try_get() {
            k.heal_mutexes();
        }
        // every 15 s, `threads.txt` beside the game: every guest thread's state, for a hang
        if tick % 900 == 0 && tick > 0 {
            if let Some(_k) = nxrt::kernel::try_get() {
                let s = format!(
                    "second {}, frames {}\n{}",
                    tick / 60,
                    nxos::nvn::presents(),
                    nxrt::kernel::dump_threads()
                );
                let _ = std::fs::write(game().exe_dir.join("threads.txt"), s);
            }
        }
        // diag=1: the diagnostic dump (F5) by itself at 20 s and 40 s
        if (tick == 60 * 20 || tick == 60 * 40) && nxconfig::flag("diag") {
            window::diag_dump();
        }
        if let Some(s) = seconds {
            if t0.elapsed().as_secs_f64() >= s {
                let shot = nxconfig::string("shot");
                if !shot.is_empty() {
                    capture::screenshot_to(Path::new(&shot));
                }
                flog!("frames={} after {s} s (seconds=)", nxos::nvn::presents());
                quit("the timed exit (seconds=)");
            }
        }
        tick += 1;
        next += period;
        let now = std::time::Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else if now - next > std::time::Duration::from_millis(100) {
            next = now;
        }
    }
}

fn settings_log() {
    let (on, mult, target) = nxconfig::lsfg();
    flog!(
        "settings: docked={} language={} fullscreen={} resolution={} dynamic_resolution={} (min {}) game_dynamic_resolution={} shadows={} fps_target={} (frame skip {}) fps_limit={} ({} Hz) forced_vsync={} memory_gb={} driver_exclusive={} shader_thread={} low_priority_shader_compiler={} lsfg={} x{} target {} button_layout={} mouse_right_stick={} log={} diag={} profile={} metrics={} null_trap={}",
        nxconfig::int("docked"),
        nxconfig::int("language"),
        nxconfig::int("fullscreen"),
        nxconfig::f32("resolution"),
        nxconfig::int("dynamic_resolution"),
        nxconfig::f32("dynamic_resolution_min"),
        nxconfig::string("game_dynamic_resolution"),
        nxconfig::int("shadows"),
        nxconfig::int("fps_target"),
        nxconfig::frame_skip(),
        nxconfig::string("fps_limit"),
        nxconfig::fps_limit_hz(),
        nxconfig::int("forced_vsync"),
        nxconfig::int("memory_gb"),
        nxconfig::string("driver_exclusive"),
        nxconfig::int("shader_thread"),
        nxconfig::int("low_priority_shader_compiler"),
        on as u8,
        mult,
        target,
        nxconfig::string("button_layout"),
        nxconfig::int("mouse_right_stick"),
        nxconfig::int("log"),
        nxconfig::int("diag"),
        nxconfig::int("profile"),
        nxconfig::int("metrics"),
        nxconfig::int("null_trap"),
    );
}

/// Sets up the front end for `exe` (its folder holds `<name>.ini`, `<name>_data`). Returns the arguments left for
/// the os layer (the `--key=value` ones applied and removed). Usable without booting a game (tests, nxfront-dev).
pub fn setup(args: &[String]) -> Vec<String> {
    let exe = std::env::current_exe()
        .unwrap_or_else(|_| PathBuf::from(args.first().cloned().unwrap_or_default()));
    let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = std::env::var("NXRS_NAME").unwrap_or_else(|_| {
        exe.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "game".into())
    });
    let mut rest = vec![args.first().cloned().unwrap_or_default()];
    let mut data: Option<PathBuf> = None;
    for a in args.iter().skip(1) {
        if a.starts_with("--") && a.contains('=') {
            continue; // applied after the ini is read
        }
        if data.is_none() && !a.starts_with('-') {
            data = Some(PathBuf::from(a));
        }
        rest.push(a.clone());
    }
    let data = data
        .or_else(|| std::env::var("NXOS_DATA").ok().map(PathBuf::from))
        .or_else(|| std::env::var("NXRS_DATA").ok().map(PathBuf::from))
        .unwrap_or_else(|| exe_dir.join(format!("{name}_data")));
    let paths = nxos::savehome::program_paths(&data).unwrap_or_else(|e| {
        eprintln!("Cannot open program {}: {e}", data.display());
        nxrt::process::exit(2)
    });
    let exe_dir = if let Some(p) = &paths {
        if let Err(e) = std::fs::create_dir_all(&p.state)
            .and_then(|_| std::fs::create_dir_all(&p.cache))
        {
            eprintln!("Cannot open writable program home {}: {e}", p.state.display());
            nxrt::process::exit(2);
        }
        p.state.clone()
    } else {
        exe_dir
    };
    log_to_file_when_detached(&exe_dir, &name);
    if rest.len() == 1 {
        rest.push(data.display().to_string());
    }
    let title = title_of(&data, &name);
    let ini = std::env::var("NXRS_INI")
        .map(PathBuf::from)
        .unwrap_or_else(|_| exe_dir.join(format!("{name}.ini")));
    if let Err(e) = nxconfig::open(&ini, &title) {
        flog!("[RED] settings: cannot write {}: {e}", ini.display());
    }
    for a in args.iter().skip(1) {
        if a.starts_with("--") && a.contains('=') && nxconfig::apply_arg(a) {
            flog!("settings: {a} for this run");
        }
        // -v: everything logged for this run, as log=2
        if a == "-v" && nxconfig::apply_arg("log=2") {
            flog!("settings: -v: log=2 for this run");
        }
    }
    // `NXRS_OPTIONS="key=value key=value"`: the same for a run that has no command line (a device's app: a line of
    // `Documents/env.txt`); the file is not written with them
    if let Ok(list) = std::env::var("NXRS_OPTIONS") {
        for a in list.split_whitespace() {
            if a.contains('=') && nxconfig::apply_arg(a) {
                flog!("settings: {a} for this run (NXRS_OPTIONS)");
            }
        }
    }
    hidden_keys_log();
    // iOS: an app's bundle is read-only (and signed), so what the front end writes "beside the game" (captures,
    // threads.txt, the 32-bit trace) goes to the app's Documents folder, where the Files app shows it (docs/47 P7)
    // (the hosted start names the folder itself: `NXRS_FILES_DIR`, docs/48 §4.3)
    #[cfg(target_os = "ios")]
    let exe_dir = if paths.is_some() { exe_dir } else { hosted::files_dir(
        std::env::var("NXRS_FILES_DIR").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
        &exe_dir,
    ) };
    let _ = GAME.set(Game {
        exe_dir,
        name,
        title,
        data,
    });
    flog!(
        "{} - nxrs front end; settings {}",
        game().title,
        ini.display()
    );
    settings_log();
    rest
}

/// The buttons the ini's hidden `script` holds now (test input; `keys::script_buttons`), from the front end's
/// start.
pub fn script_now() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t0 = *T0.get_or_init(std::time::Instant::now);
    let s = nxconfig::string("script");
    if s.is_empty() {
        return 0;
    }
    keys::script_buttons(&s, t0.elapsed().as_millis() as u64)
}

/// The hidden ini keys (never written, read when present): `script` (test input), `heap_max_mb` (os), and three
/// of an older OpenGL renderer, which this Vulkan engine has no use for: said once when set.
fn hidden_keys_log() {
    let _ = script_now();
    if nxconfig::is_set("script") {
        flog!(
            "settings: script={} (test input: buttons held 300 ms at those times)",
            nxconfig::string("script")
        );
    }
    for (k, what) in [
        ("loop_limit", "the loop guard of an OpenGL shader translator"),
        ("show_game_rt", "an OpenGL render-target view"),
        ("shader_process", "an OpenGL helper process for driver crashes; pipelines are built on threads here (shader_thread)"),
    ] {
        if nxconfig::is_set(k) {
            flog!("settings: {k}={} has no effect: {what}, and this engine renders with Vulkan only", nxconfig::string(k));
        }
    }
}

/// Starts the controllers, the loop, the control pipe and the metrics (everything after the window is up).
pub fn start_workers() {
    nxos::input::start();
    install_exit_handlers();
    ctl::start();
    metrics::start();
    lsfg::start();
    nxgfx::vk::framegen::set_lsfg_state(lsfg::state);
    std::thread::Builder::new()
        .name("front".into())
        .spawn(front_loop)
        .expect("front thread");
}

/// Opens the window and starts the controllers, the loop, the control pipe and the metrics; returns once the window
/// is up. macOS has no `window::open`: its `run_main` owns the main thread, so `nxfront_main` uses `start_workers`
/// on the guest worker instead (docs/43 §7).
#[cfg(not(target_vendor = "apple"))]
pub fn start() {
    nxos::nvn::FRONT_WINDOW.store(true, Ordering::Release);
    window::open(&game().title);
    start_workers();
}

/// `int nxfront_main(int argc, char **argv, const RtModule *mods, int count)`: the game's entry.
#[cfg(not(target_vendor = "apple"))]
#[no_mangle]
pub unsafe extern "C" fn nxfront_main(
    argc: i32,
    argv: *const *const core::ffi::c_char,
    mods: *const nxrt::dispatch::RtModule,
    count: i32,
) -> i32 {
    // the guest map's fixed regions first, before the window and the GPU driver take address space
    nxrt::process::claim_fixed_regions(mods, count);
    let args: Vec<String> = (0..argc as usize)
        .map(|i| {
            std::ffi::CStr::from_ptr(*argv.add(i))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let rest = setup(&args);
    start();
    let cs: Vec<std::ffi::CString> = rest
        .iter()
        .map(|s| std::ffi::CString::new(s.as_str()).unwrap_or_default())
        .collect();
    let ptrs: Vec<*const core::ffi::c_char> = cs.iter().map(|c| c.as_ptr()).collect();
    nxos::boot::nxos_main_with(ptrs.len() as i32, ptrs.as_ptr(), mods, count, None)
}

/// `int nxfront_main(...)` on macOS: the main thread owns the AppKit event loop; the guest's main runs on a worker
/// with a 16 MiB stack and blocks until the window exists (docs/43 §7).
#[cfg(target_vendor = "apple")]
#[no_mangle]
pub unsafe extern "C" fn nxfront_main(
    argc: i32,
    argv: *const *const core::ffi::c_char,
    mods: *const nxrt::dispatch::RtModule,
    count: i32,
) -> i32 {
    // the guest map's fixed regions first, before the window and the GPU driver take address space
    nxrt::process::claim_fixed_regions(mods, count);
    let args: Vec<String> = (0..argc as usize)
        .map(|i| {
            std::ffi::CStr::from_ptr(*argv.add(i))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let rest = setup(&args);
    nxos::nvn::FRONT_WINDOW.store(true, Ordering::Release);
    let cs: Vec<std::ffi::CString> = rest
        .iter()
        .map(|s| std::ffi::CString::new(s.as_str()).unwrap_or_default())
        .collect();
    let ptrs: Vec<*const core::ffi::c_char> = cs.iter().map(|c| c.as_ptr()).collect();
    // the loader's raw pointers are borrowed by the guest worker for the whole run: the loader owns the argument
    // block and the module table until `nxfront_main` returns, which is after the worker finished. They cross as plain
    // addresses (their pointees already outlive the run), because `*const` is not `Send` and the edition-2021 move
    // closure captures each field separately.
    let args = (
        ptrs.len() as i32,
        ptrs.as_ptr() as usize,
        mods as usize,
        count,
    );
    // the guest main on a 16 MiB worker (docs/43 §7): it blocks until the window is up, then boots the game
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let handle = std::thread::Builder::new()
        .name("guest main".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let _ = ready_rx.recv();
            start_workers();
            let (argc, argv, mods_addr, count) = args;
            let code = nxos::boot::nxos_main_with(
                argc,
                argv as *const *const core::ffi::c_char,
                mods_addr as *const nxrt::dispatch::RtModule,
                count,
                None,
            );
            window::quit_with(code);
            code
        });
    let exit = window::run_main(game().title.clone(), ready_tx);
    if let Ok(h) = handle {
        let _ = h.join();
    }
    exit
}

/// `int nxfront32_main(int argc, char **argv)`: a 32-bit (AArch32) game's entry (A32-W8). The low 4 GiB the
/// program lives in are reserved first, before the window and the GPU driver take address space there; then the
/// front end as for a 64-bit game (ini, window, input, control pipe, metrics, log), then the os layer's 32-bit boot
/// (`nxos::boot32`) from the data folder: `a32.tsv` and the modules' code libraries, `exefs/`, the RomFS. On macOS
/// the reservation fails by name: the kernel maps nothing in the low 4 GiB of an arm64 process (measured:
/// `mach_vm_map`/`mach_vm_allocate`/`mmap` fixed at 0x200000…0x100000000 all refuse), so the guest=host identity
/// the Switch32 lane needs cannot exist there and a 32-bit title stops at once with that message.
#[no_mangle]
pub unsafe extern "C" fn nxfront32_main(argc: i32, argv: *const *const core::ffi::c_char) -> i32 {
    let args: Vec<String> = (0..argc as usize)
        .map(|i| {
            std::ffi::CStr::from_ptr(*argv.add(i))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    start32(args, nxos::boot32::Execution::Native)
}

/// Developer entry for play.py. The harness supplies an isolated save per run.
pub fn portable_game(root: &Path, mut args: Vec<String>) -> i32 {
    if std::env::var_os("NXOS_SAVE").is_none_or(|s| s.is_empty()) {
        eprintln!("portable game requires NXOS_SAVE for a scratch save");
        return 2;
    }
    args.insert(1, root.join("data").display().to_string());
    let mode = if root.join("program").exists() {
        std::env::set_var("NXRS_CODE_DIR", root.join("program"));
        nxos::boot32::Execution::Portable
    } else {
        std::env::set_var("NXRS_CODE_DIR", root.join("code"));
        nxos::boot32::Execution::PortableLegacyTable
    };
    std::env::remove_var("NXGFX_CACHE");
    start32(args, mode)
}

fn start32(args: Vec<String>, mode: nxos::boot32::Execution) -> i32 {
    #[cfg(target_os = "ios")]
    test_route::prepare();
    let space = match mode.space() {
        Ok(s) => s,
        Err(e) => nxrt::rt::fatal(&format!("the 32-bit program's address space: {e}")),
    };
    setup(&args);
    // macOS runs the boot on a worker beside the AppKit event loop, as the 64-bit `nxfront_main` does: `run_main`
    // owns the main thread and signals the worker once the window is up (docs/43 §7); the guest map is backed there
    // (`a32::space` above — the low 4 GiB itself is not reservable, docs/43 R19)
    #[cfg(target_vendor = "apple")]
    {
        nxos::nvn::FRONT_WINDOW.store(true, Ordering::Release);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
        let handle = std::thread::Builder::new()
            .name("a32 main".into())
            .stack_size(16 << 20)
            .spawn(move || {
                let _ = ready_rx.recv();
                start_workers();
                boot32_game(space, mode);
                std::thread::park();
            })
            .expect("the a32 boot worker");
        let _ = window::run_main(game().title.clone(), ready_tx);
        let _ = handle.join();
        0
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        start();
        boot32_game(space, mode);
        0
    }
}

/// The 32-bit boot from the game's data folder (nxos::boot32), and the watcher that reports the main thread's end.
fn boot32_game(space: nxrt::mem::Space, mode: nxos::boot32::Execution) {
    let data = game().data.clone();
    let portable = mode != nxos::boot32::Execution::Native;
    // the module table: in the data folder; a game folder's hosted start names the code's own folder (docs/48 §4.2)
    #[cfg(target_os = "ios")]
    let table = hosted::table_path(&data, std::env::var("NXRS_CODE_DIR").ok().as_deref());
    #[cfg(not(target_os = "ios"))]
    let table = if portable {
        PathBuf::from(std::env::var_os("NXRS_CODE_DIR").unwrap_or_default()).join("a32.tsv")
    } else {
        data.join("a32.tsv")
    };
    #[cfg(target_os = "ios")]
    let test_save = test_route::save();
    #[cfg(not(target_os = "ios"))]
    let test_save = None;
    let save = if let Some(path) = test_save {
        path
    } else if portable {
        std::env::var_os("NXOS_SAVE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                let root = PathBuf::from(std::env::var_os("NXRS_DATA_DIR")?);
                Some(nxos::savehome::home_save(
                    &root,
                    nxos::savehome::program_id(&data)?,
                ))
            })
            .unwrap_or_else(|| {
                nxrt::rt::fatal("portable boot needs a local save root and program id")
            })
    } else {
        nxos::savehome::resolve(&data)
    };
    let layout = nxos::boot32::Layout {
        table,
        exefs: data.join("exefs"),
        // NXOS_SAVE, else <data>/save; on macOS the per-user save folder (nxos::savehome), as the 64-bit boot
        save,
        // (beside the data on a desktop; an iOS app's data is in its read-only bundle)
        trace: if portable || cfg!(target_os = "ios") {
            game().exe_dir.join("trace32.log")
        } else {
            data.join("trace32.log")
        },
        data,
        graphics: true,
    };
    if let Err(e) = nxos::boot32::start(space, &layout, mode) {
        nxrt::rt::fatal(&format!("the 32-bit boot: {e}"));
    }
    // A portable worker fault must also end the run, or the main thread may wait forever.
    let _ = std::thread::Builder::new()
        .name("a32 main".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let why = loop {
                if let Some(w) = nxrt::a32::run::wait_done(std::time::Duration::from_secs(3600)) {
                    break w;
                }
            };
            if portable {
                quit(&format!("portable thread ended: {why}"));
            }
            flog!("[RED] the 32-bit main thread ended: {why}");
            let s = nxos::boot32::summary("32-bit boot", Some(&why), t0.elapsed().as_secs_f64());
            for l in s.lines() {
                nxos::log::line(l);
            }
        });
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod exit_tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// The title's state for the toggle's display cap: the cap while one is in force; after it, F4's words for an
    /// unlimited ini and nothing for the usual limit.
    #[test]
    fn the_titles_state_for_the_display_cap() {
        assert_eq!(super::cap_state(30, 60), "showing 30 fps");
        assert_eq!(super::cap_state(60, 0), "showing 60 fps");
        assert_eq!(super::cap_state(0, 0), "FPS limit: unlimited");
        assert_eq!(super::cap_state(0, 60), "");
        assert_eq!(super::cap_state(0, 144), "");
    }

    /// nxnative hle_lifecycle.c's order: writers stopped, sound paused, graphics drained, then what the run keeps
    /// written; a drain that hangs is waited for only its time limit and the rest still runs.
    #[test]
    fn graceful_exit_order_and_drain_limit() {
        let log = Arc::new(Mutex::new(Vec::<&str>::new()));
        let (l1, l2, l3, l4) = (log.clone(), log.clone(), log.clone(), log.clone());
        let ok = super::graceful_exit(
            &move || l1.lock().unwrap().push("writers"),
            &move || l2.lock().unwrap().push("audio"),
            Box::new(move || l3.lock().unwrap().push("drain")),
            &move || l4.lock().unwrap().push("keep"),
            Duration::from_secs(5),
        );
        assert!(ok);
        assert_eq!(*log.lock().unwrap(), ["writers", "audio", "drain", "keep"]);
        let t = Instant::now();
        let kept = Arc::new(Mutex::new(false));
        let k = kept.clone();
        let ok = super::graceful_exit(
            &|| {},
            &|| {},
            Box::new(|| std::thread::sleep(Duration::from_secs(3))),
            &move || *k.lock().unwrap() = true,
            Duration::from_millis(100),
        );
        assert!(
            !ok && *kept.lock().unwrap(),
            "a stuck drain: the cache is written all the same"
        );
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
