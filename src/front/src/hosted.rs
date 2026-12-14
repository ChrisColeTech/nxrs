//! The hosted start (docs/48 §4.3 and 48A): the engine inside a host application.
//! A standalone player links nxfront_hosted_start directly (kind 33), points
//! code_dir at program/ and reads original NSOs from data/exefs.
//!
//! A game folder for the mobile launcher carries its engine as `code/engine.dylib`. The launcher (a SwiftUI app)
//! loads it and calls three functions, all on the main thread: `nxrs_mobile_interface`, `nxrs_mobile_start` with a
//! `nxrs_mobile_host` (a view to draw in, the folders of this run, the switches, and `ended`), and
//! `nxrs_mobile_stop`. Nothing of winit runs here: winit's event loop is `UIApplicationMain`, which refuses a
//! process whose application already runs. What winit gave the window module on iOS comes from the host's view
//! and from the application's own notices instead (`window::hosted_window`, `adapter/ios_view.m`, `ios_app.m`).
//!
//! `nxrs_mobile_start` is exported by the entry file of the engine library (`nxrs-build`'s `ios_folder`), which
//! says what the library holds (a 32-bit title's engine, or the probe) and calls `nxfront_hosted_start`.
//!
//! The folders reach the rest of the engine the way an iOS app's `main` hands them over (`ios.rs` `STUB_C`): as
//! the process's environment, set here from the structure before anything reads it. One game per process life:
//! the engine cannot be started twice or unloaded, and when the game has ended the host ends the process.

use std::path::{Path, PathBuf};

/// The interface this engine speaks (`NXRS_MOBILE_INTERFACE` of `nxrs_mobile.h`).
pub const INTERFACE: u32 = 1;

/// What the entry file says the library holds.
pub const KIND_PROBE: i32 = 0;
pub const KIND_A32: i32 = 32;
pub const KIND_PORTABLE: i32 = 33;

fn execution(kind: i32) -> Option<nxos::boot32::Execution> {
    match kind {
        KIND_A32 => Some(nxos::boot32::Execution::Native),
        KIND_PORTABLE => Some(nxos::boot32::Execution::Portable),
        _ => None,
    }
}

/// Why a start was refused: `nxrs_mobile_start`'s answer (0 is "started").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// no structure, or one shorter than interface 1's
    Structure = 1,
    /// the caller speaks another interface
    Interface = 2,
    /// a second start in one process
    Twice = 3,
    /// a field interface 1 needs is missing (the view, a folder, `ended`)
    Field = 4,
    /// not called on the main thread
    Thread = 5,
    /// the game could not be given its address space, or the view no picture
    Engine = 6,
}

/// The folders and switches of a run, copied out of the host's structure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paths {
    pub data: PathBuf,
    pub code: PathBuf,
    pub home: PathBuf,
    pub settings: PathBuf,
    pub log: PathBuf,
    pub cache: PathBuf,
    pub files: PathBuf,
    pub env: Vec<String>,
}

/// The size of interface 1's structure on a 64-bit host: what a caller must at least hand over.
pub const HOST_SIZE_V1: u32 = 104;

/// Whether a caller's structure can be read: its own size (a newer caller's longer structure is read up to what
/// this engine knows, docs/48 §4.1) and its interface number.
pub fn check(size: u32, interface: u32) -> Result<(), Refusal> {
    if size < HOST_SIZE_V1 {
        return Err(Refusal::Structure);
    }
    if interface != INTERFACE {
        return Err(Refusal::Interface);
    }
    Ok(())
}

/// The game's name for its files: the settings file's stem (`<name>.ini`).
pub fn name_of(settings: &Path) -> String {
    settings
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "game".into())
}

/// Where the previous run's log is kept: `<log's stem>.prev.log` beside it.
pub fn prev_log(log: &Path) -> PathBuf {
    let stem = log
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "run".into());
    log.with_file_name(format!("{stem}.prev.log"))
}

/// One `KEY=VALUE` switch of the host's list; None for a line that is not one (no `=`, an empty key).
pub fn switch(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.trim().split_once('=')?;
    let k = k.trim();
    (!k.is_empty() && !k.starts_with('#')).then_some((k, v))
}

/// The environment a run is given, in the order it is set: the host's switches first (they win over nothing: the
/// folders below are the structure's and are set after them), then the folders under the names the engine reads.
pub fn environment(p: &Paths) -> Vec<(String, String)> {
    let s = |p: &Path| p.display().to_string();
    let mut v: Vec<(String, String)> = p
        .env
        .iter()
        .filter_map(|l| switch(l))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    v.extend([
        ("NXRS_NAME".to_string(), name_of(&p.settings)),
        // the per-user root of the save: <home>/games/<program id>/save (nxos::savehome)
        ("NXRS_DATA_DIR".to_string(), s(&p.home)),
        ("NXRS_INI".to_string(), s(&p.settings)),
        ("NXRS_DATA".to_string(), s(&p.data)),
        ("NXRT_EXEFS".to_string(), s(&p.data.join("exefs"))),
        // the 32-bit module table and the libraries it names (`table_path`)
        ("NXRS_CODE_DIR".to_string(), s(&p.code)),
        // what a desktop build writes beside the game: captures/, threads.txt, the 32-bit trace (`files_dir`)
        ("NXRS_FILES_DIR".to_string(), s(&p.files)),
        // rebuildable files of this title (nxos::nvn: the pipeline keys, the shader recipes, the ASTC pack)
        ("NXRS_CACHE_DIR".to_string(), s(&p.cache)),
    ]);
    v
}

/// The 32-bit module table: `<code folder>/a32.tsv` where the code has a folder of its own (a game folder's
/// `code/`, brought into the app's storage by the launcher), else `<data>/a32.tsv` (every other build).
pub fn table_path(data: &Path, code_dir: Option<&str>) -> PathBuf {
    match code_dir.filter(|c| !c.is_empty()) {
        Some(c) => Path::new(c).join("a32.tsv"),
        None => data.join("a32.tsv"),
    }
}

/// On iOS, the folder for what a desktop build writes beside the game: `NXRS_FILES_DIR` (the hosted start), else
/// the app's `Documents` (a game app), else `fallback`.
pub fn files_dir(files: Option<&str>, home: Option<&str>, fallback: &Path) -> PathBuf {
    match (
        files.filter(|f| !f.is_empty()),
        home.filter(|h| !h.is_empty()),
    ) {
        (Some(f), _) => PathBuf::from(f),
        (None, Some(h)) => Path::new(h).join("Documents"),
        (None, None) => fallback.to_path_buf(),
    }
}

#[cfg(target_os = "ios")]
mod entry {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    /// `nxrs_mobile_host` (nxrs_mobile.h, docs/48 §4.3).
    #[repr(C)]
    pub struct Host {
        size: u32,
        interface: u32,
        view: *mut c_void,
        data_dir: *const c_char,
        code_dir: *const c_char,
        home_dir: *const c_char,
        settings_file: *const c_char,
        log_file: *const c_char,
        cache_dir: *const c_char,
        files_dir: *const c_char,
        env: *const *const c_char,
        env_count: u32,
        ended: Option<unsafe extern "C" fn(*mut c_void, i32, *const c_char)>,
        context: *mut c_void,
    }
    const _: () = assert!(std::mem::size_of::<Host>() == HOST_SIZE_V1 as usize);

    extern "C" {
        /// adapter/ios_app.m: `f(context)` on the main queue.
        fn nxrs_ios_main_async(f: extern "C" fn(*mut c_void), context: *mut c_void);
        /// adapter/ios_app.m: the main thread's run loop, for good.
        fn nxrs_ios_run_forever() -> !;
    }

    static STARTED: AtomicBool = AtomicBool::new(false);
    static ENDED: AtomicBool = AtomicBool::new(false);
    static ENDED_FN: AtomicUsize = AtomicUsize::new(0);
    static CONTEXT: AtomicUsize = AtomicUsize::new(0);
    static WHY: Mutex<String> = Mutex::new(String::new());

    /// Whether this process's game was started by a host (and so ends through `ended`, not by itself).
    pub fn active() -> bool {
        ENDED_FN.load(Ordering::Acquire) != 0
    }

    /// The reason the next `ended` gives, when the end's last step has none of its own (`crate::quit`'s).
    pub fn set_reason(why: &str) {
        *WHY.lock().unwrap_or_else(|e| e.into_inner()) = why.to_string();
    }

    struct End {
        code: i32,
        reason: CString,
    }

    extern "C" fn call_ended(p: *mut c_void) {
        // SAFETY: the box `ended` leaked for this one call
        let end = unsafe { Box::from_raw(p as *mut End) };
        let f = ENDED_FN.load(Ordering::Acquire);
        if f != 0 {
            // SAFETY: the host's function and context as it gave them, on the main thread, once
            unsafe {
                let f: unsafe extern "C" fn(*mut c_void, i32, *const c_char) =
                    std::mem::transmute(f);
                f(
                    CONTEXT.load(Ordering::Acquire) as *mut c_void,
                    end.code,
                    end.reason.as_ptr(),
                );
            }
        }
    }

    /// The game has ended: the host is told once, on the main thread, and ends the process. Never returns; a
    /// second caller (another path ending the same run) waits with the first.
    pub fn ended(code: i32, why: &str) -> ! {
        if !ENDED.swap(true, Ordering::AcqRel) {
            let said = WHY.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let why = if why.is_empty() { said.as_str() } else { why };
            crate::flog!("hosted: the game ended ({why}; code {code}); the host is told and ends the process");
            use std::io::Write;
            let _ = std::io::stderr().flush();
            let end = Box::into_raw(Box::new(End {
                code,
                reason: CString::new(why.replace('\0', " ")).unwrap_or_default(),
            }));
            // SAFETY: plain calls; the box is taken back by `call_ended`
            unsafe {
                if libc::pthread_main_np() == 1 {
                    call_ended(end as *mut c_void);
                    // the host may end the process a moment later (its own bookkeeping): its run loop goes on
                    nxrs_ios_run_forever();
                }
                nxrs_ios_main_async(call_ended, end as *mut c_void);
            }
        }
        loop {
            std::thread::park();
        }
    }

    fn ender(code: i32, why: &str) -> ! {
        ended(code, why)
    }

    unsafe fn text(p: *const c_char) -> Option<PathBuf> {
        if p.is_null() {
            return None;
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        (!s.is_empty()).then(|| PathBuf::from(s))
    }

    /// The log: the previous one kept beside it, stderr and stdout into the new one, line by line. With
    /// `NXRS_IOS_STDERR` among the switches the process's own stderr is kept (a simulator run read from outside).
    fn open_log(p: &Paths) {
        if p.env
            .iter()
            .filter_map(|l| switch(l))
            .any(|(k, _)| k == "NXRS_IOS_STDERR")
        {
            return;
        }
        if let Some(dir) = p.log.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::rename(&p.log, prev_log(&p.log));
        let Ok(path) = CString::new(p.log.as_os_str().as_encoded_bytes()) else {
            return;
        };
        // SAFETY: a file of this run's own, opened over descriptors 1 and 2
        unsafe {
            let fd = libc::open(
                path.as_ptr(),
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

    /// `int32_t nxfront_hosted_start(const nxrs_mobile_host *h, int kind)`: what the engine library's exported
    /// `nxrs_mobile_start` calls, with what the library holds. 0: started; else a `Refusal`, its reason in the log
    /// file when the structure got that far.
    #[no_mangle]
    pub unsafe extern "C" fn nxfront_hosted_start(h: *const Host, kind: i32) -> i32 {
        if h.is_null() {
            return Refusal::Structure as i32;
        }
        // the two leading fields are read before the rest is trusted
        let (size, interface) = (*(h as *const u32), *(h as *const u32).add(1));
        if let Err(r) = check(size, interface) {
            return r as i32;
        }
        if libc::pthread_main_np() != 1 {
            return Refusal::Thread as i32;
        }
        let h = &*h;
        let (
            Some(data),
            Some(code),
            Some(home),
            Some(settings),
            Some(log),
            Some(cache),
            Some(files),
        ) = (
            text(h.data_dir),
            text(h.code_dir),
            text(h.home_dir),
            text(h.settings_file),
            text(h.log_file),
            text(h.cache_dir),
            text(h.files_dir),
        )
        else {
            return Refusal::Field as i32;
        };
        let Some(ended_fn) = h.ended else {
            return Refusal::Field as i32;
        };
        if h.view.is_null() {
            return Refusal::Field as i32;
        }
        if STARTED.swap(true, Ordering::AcqRel) {
            return Refusal::Twice as i32;
        }
        let env = (0..h.env_count as usize)
            .filter(|_| !h.env.is_null())
            .map(|i| *h.env.add(i))
            .filter(|p| !p.is_null())
            .map(|p| CStr::from_ptr(p).to_string_lossy().into_owned())
            .collect();
        let paths = Paths {
            data,
            code,
            home,
            settings,
            log,
            cache,
            files,
            env,
        };
        open_log(&paths);
        for dir in [&paths.home, &paths.cache, &paths.files] {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Some(dir) = paths.settings.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        for (k, v) in environment(&paths) {
            std::env::set_var(&k, &v);
            eprintln!("boot: {k}={v} (the host)");
        }
        if kind == KIND_PORTABLE {
            // The host owns the data and save roots. Desktop overrides cannot
            // redirect them or attach an on-disk pipeline cache.
            for key in ["NXOS_DATA", "NXOS_SAVE", "NXGFX_CACHE"] {
                std::env::remove_var(key);
            }
        }
        let _ = std::env::set_current_dir(&paths.files);
        CONTEXT.store(h.context as usize, Ordering::Release);
        ENDED_FN.store(ended_fn as usize, Ordering::Release);
        nxrt::process::set_ender(ender);
        let name = name_of(&paths.settings);
        let probe = kind == KIND_PROBE
            || (kind == KIND_A32 && std::env::var_os("NXRS_IOS_PROBE").is_some());
        // the 32-bit program's address space first, before the window and the GPU driver take any
        let space = if probe {
            None
        } else if let Some(mode) = execution(kind) {
            match mode.space() {
                Ok(s) => Some((s, mode)),
                Err(e) => {
                    eprintln!("[RED] hosted: the 32-bit program's address space: {e}");
                    return Refusal::Engine as i32;
                }
            }
        } else {
            eprintln!(
                "[RED] hosted: this engine library holds no program this start knows (kind {kind})"
            );
            return Refusal::Engine as i32;
        };
        crate::setup(&[name]);
        crate::flog!(
            "hosted: interface {INTERFACE}, the caller's structure {size} bytes; data {}, code {}",
            paths.data.display(),
            paths.code.display()
        );
        #[cfg(target_os = "ios")]
        crate::flog!(
            "hosted: engine image UUID {}",
            crate::identity::uuid().as_deref().unwrap_or("unknown")
        );
        nxos::nvn::FRONT_WINDOW.store(true, Ordering::Release);
        let title = crate::game().title.clone();
        if !crate::window::hosted_window(h.view, &title) {
            crate::flog!("[RED] hosted: the host's view could not be given a picture");
            return Refusal::Engine as i32;
        }
        let worker = std::thread::Builder::new()
            .name(if probe { "probe" } else { "a32 main" }.into())
            .stack_size(16 << 20)
            .spawn(move || match space {
                Some((space, mode)) => {
                    crate::test_route::prepare();
                    crate::start_workers();
                    crate::boot32_game(space, mode);
                }
                None => crate::probe::run_hosted(),
            });
        if let Err(e) = worker {
            crate::flog!("[RED] hosted: the game's first thread: {e}");
            return Refusal::Engine as i32;
        }
        0
    }

    /// `uint32_t nxrs_mobile_interface(void)`.
    #[no_mangle]
    pub extern "C" fn nxrs_mobile_interface() -> u32 {
        INTERFACE
    }

    /// `void nxrs_mobile_stop(void)`: the game ends as its menu's Quit ends it; `ended` follows.
    #[no_mangle]
    pub extern "C" fn nxrs_mobile_stop() {
        if STARTED.load(Ordering::Acquire) {
            std::thread::spawn(|| crate::quit("the host asked the game to end (nxrs_mobile_stop)"));
        }
    }
}

#[cfg(target_os = "ios")]
pub use entry::{active, ended, set_reason};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_33_uses_interface_one_and_only_the_portable_table() {
        assert_eq!(check(HOST_SIZE_V1, 1), Ok(()));
        assert!(matches!(
            execution(33),
            Some(nxos::boot32::Execution::Portable)
        ));
        assert!(matches!(
            execution(32),
            Some(nxos::boot32::Execution::Native)
        ));
        assert!(execution(34).is_none());
        assert_eq!(
            table_path(Path::new("/g/data"), Some("/g/program")),
            Path::new("/g/program/a32.tsv")
        );
    }

    fn paths() -> Paths {
        Paths {
            data: "/drive/G.nxrsgame/data".into(),
            code: "/app/tmp/code/0100".into(),
            home: "/app/Documents".into(),
            settings: "/app/Documents/games/0100/My Game.ini".into(),
            log: "/app/Documents/games/0100/run.log".into(),
            cache: "/app/Library/Caches/nxrs/0100".into(),
            files: "/app/Documents/games/0100".into(),
            env: vec![
                "NXRS_SHOTS=10,30".into(),
                "# a comment".into(),
                "bare".into(),
                "=x".into(),
            ],
        }
    }

    /// A caller's structure is read when it is at least interface 1's and says interface 1; a longer one (a newer
    /// caller within the interface) is read too.
    #[test]
    fn the_structure_is_read_by_its_own_size_and_interface() {
        assert_eq!(check(HOST_SIZE_V1, 1), Ok(()));
        assert_eq!(check(HOST_SIZE_V1 + 16, 1), Ok(()));
        assert_eq!(check(HOST_SIZE_V1 - 8, 1), Err(Refusal::Structure));
        assert_eq!(check(0, 1), Err(Refusal::Structure));
        assert_eq!(check(HOST_SIZE_V1, 2), Err(Refusal::Interface));
        assert_eq!(check(HOST_SIZE_V1, 0), Err(Refusal::Interface));
    }

    /// The folders reach the engine under the names it reads, after the host's switches, so a switch cannot
    /// replace a folder; lines that are no switch are left out.
    #[test]
    fn the_run_s_environment_is_the_switches_then_the_folders() {
        let e = environment(&paths());
        let get = |k: &str| {
            e.iter()
                .rev()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(e[0], ("NXRS_SHOTS".into(), "10,30".into()));
        assert_eq!(
            e.iter()
                .filter(|(k, _)| k == "bare" || k.is_empty() || k.starts_with('#'))
                .count(),
            0
        );
        assert_eq!(get("NXRS_NAME"), Some("My Game"));
        assert_eq!(get("NXRS_DATA_DIR"), Some("/app/Documents"));
        assert_eq!(
            get("NXRS_INI"),
            Some("/app/Documents/games/0100/My Game.ini")
        );
        assert_eq!(get("NXRS_DATA"), Some("/drive/G.nxrsgame/data"));
        // joined with the host's separator
        let exefs = Path::new("/drive/G.nxrsgame/data").join("exefs");
        assert_eq!(get("NXRT_EXEFS"), exefs.to_str());
        assert_eq!(get("NXRS_CODE_DIR"), Some("/app/tmp/code/0100"));
        assert_eq!(get("NXRS_FILES_DIR"), Some("/app/Documents/games/0100"));
        assert_eq!(get("NXRS_CACHE_DIR"), Some("/app/Library/Caches/nxrs/0100"));
        let mut p = paths();
        p.env.push("NXRS_DATA=/elsewhere".into());
        let e = environment(&p);
        let last = e.iter().rev().find(|(n, _)| n == "NXRS_DATA").unwrap();
        assert_eq!(
            last.1, "/drive/G.nxrsgame/data",
            "set last, the structure's folder wins"
        );
    }

    #[test]
    fn the_name_and_the_previous_log_come_from_the_file_names() {
        assert_eq!(name_of(Path::new("/d/My Game.ini")), "My Game");
        assert_eq!(name_of(Path::new("")), "game");
        assert_eq!(
            prev_log(Path::new("/d/run.log")),
            PathBuf::from("/d/run.prev.log")
        );
        assert_eq!(
            prev_log(Path::new("/d/My Game.log")),
            PathBuf::from("/d/My Game.prev.log")
        );
    }

    /// The module table is in the code folder when the run has one, else in the data folder as in every other
    /// build; what a game writes "beside itself" goes to the host's folder, else to an app's Documents.
    #[test]
    fn the_table_and_the_files_folder_follow_the_host_when_there_is_one() {
        let data = Path::new("/g/data");
        assert_eq!(table_path(data, None), PathBuf::from("/g/data/a32.tsv"));
        assert_eq!(table_path(data, Some("")), PathBuf::from("/g/data/a32.tsv"));
        assert_eq!(table_path(data, Some("/c")), PathBuf::from("/c/a32.tsv"));
        let fb = Path::new("/exe");
        assert_eq!(files_dir(Some("/f"), Some("/h"), fb), PathBuf::from("/f"));
        assert_eq!(
            files_dir(None, Some("/h"), fb),
            PathBuf::from("/h/Documents")
        );
        assert_eq!(files_dir(Some(""), None, fb), PathBuf::from("/exe"));
    }
}
