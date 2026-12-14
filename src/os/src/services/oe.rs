//! nn::oe (and the bits of nn::applet / am an application reaches through it): the operation mode, focus, the
//! notification queue, performance configuration, language, launch parameter and the switches the system keeps.
//! The host runs one application in the foreground. The operation mode is the `docked` setting (TV
//! mode by default, so games draw for a television; `NXOS_OPMODE` overrides), changed live with the console's
//! operation-mode notification; the language is the `language` setting (`NXOS_LANG` overrides).

use crate::guest::{w32, w64, Args};
use crate::hle::{Registry, RES_OK};
use nxrt::cpu::Cpu;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

pub const MSG_FOCUS: u32 = 15;
pub const MSG_OPMODE: u32 = 30;
pub const MSG_PERFMODE: u32 = 31;

static OPMODE: AtomicI32 = AtomicI32::new(-1);

pub fn opmode() -> i32 {
    let m = OPMODE.load(Ordering::Relaxed);
    if m >= 0 {
        return m;
    }
    // the profile's op_mode handheld (nxnative hle_oe.c DM_GAME_OPMODE: a game that reads the touch screen, which
    // reaches it only in handheld mode) starts handheld; `docked` changed while it runs still applies
    let handheld = crate::options::game("op_mode", "console").trim() == "handheld";
    let v = std::env::var("NXOS_OPMODE").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| if handheld || crate::options::get("docked").trim() == "0" { 0 } else { 1 });
    OPMODE.store(v, Ordering::Relaxed);
    crate::log!("oe: {} ({}), language {}", if v == 1 { "docked, TV mode" } else { "handheld mode" }, if handheld { "the profile's op_mode handheld" } else { "the docked setting" }, language());
    v
}

/// The console docked (1) or taken out (0) while the game runs: the game gets the operation-mode and
/// performance-mode notifications, as on the console.
pub fn set_opmode(m: i32) {
    if opmode() == m {
        return;
    }
    OPMODE.store(m, Ordering::Relaxed);
    crate::log!("oe: operation mode {} (the docked setting changed)", if m == 1 { "docked" } else { "handheld" });
    push(MSG_OPMODE);
    push(MSG_PERFMODE);
}

pub fn language() -> String {
    std::env::var("NXOS_LANG").unwrap_or_else(|_| crate::options::language_code(&crate::options::get("language")))
}

/// The language code as nn::settings::LanguageCode holds it (8 bytes, NUL padded).
pub fn language_code() -> u64 {
    let mut b = [0u8; 8];
    let l = language();
    let n = l.len().min(7);
    b[..n].copy_from_slice(&l.as_bytes()[..n]);
    u64::from_le_bytes(b)
}

static QUEUE: Mutex<VecDeque<u32>> = Mutex::new(VecDeque::new());
static QUEUE_CV: Condvar = Condvar::new();
/// The guest SystemEventType of the notification event (0 until the game asks for it).
static MSG_EVENT: AtomicU64 = AtomicU64::new(0);
static FOCUS: AtomicI32 = AtomicI32::new(1);
static FOCUS_MODE: AtomicI32 = AtomicI32::new(-1);
static INACTIVITY: AtomicI32 = AtomicI32::new(0);

fn event_sync() {
    let ev = MSG_EVENT.load(Ordering::Relaxed);
    if ev == 0 {
        return;
    }
    if QUEUE.lock().unwrap().is_empty() {
        crate::services::os::clear_system_event(ev);
    } else {
        crate::services::os::signal_bound(ev);
    }
}

/// Queues a notification for the game (focus and mode messages are not queued twice).
pub fn push(m: u32) {
    {
        let mut q = QUEUE.lock().unwrap();
        if (m == MSG_FOCUS || m == MSG_OPMODE || m == MSG_PERFMODE) && q.contains(&m) {
            return;
        }
        q.push_back(m);
        QUEUE_CV.notify_all();
    }
    event_sync();
}

// Focus (FocusState 1 in focus, 2 out of focus, 3 background). The front end reports its window; a library applet
// the host shows (keyboard box, controller applet, Mii editor stand-in) takes the focus while it is open, as am does
// on a console. The game sees the window's state, or 2 while an applet is open over a window in focus; each change
// of what it sees is one message 15, when its focus handling mode asks for them (no mode set, 1 or 2; under 0 and 3
// the system would suspend it instead and it hears nothing).
static FRONT_FOCUS: AtomicI32 = AtomicI32::new(1);
static APPLETS: Mutex<i32> = Mutex::new(0);

fn focus_notifies() -> bool {
    let m = FOCUS_MODE.load(Ordering::Relaxed);
    m != 0 && m != 3
}

/// `pause_on_focus_loss` (the player's setting, default 0): a PC app keeps running behind other windows, so the game
/// is always in focus; at 1 it is told it lost the focus when the window is behind another or minimised, or a host
/// prompt is open over it (it may pause, as a console game would). `NXRS_KEEP_FOCUS=1` (the harness) forces in focus.
fn pause_on_focus_loss() -> bool {
    !crate::input::env_flag("NXRS_KEEP_FOCUS") && nxconfig::flag("pause_on_focus_loss")
}

/// The focus the game sees from the window's state and the host prompts open.
fn seen_focus(window: i32, applets: i32, pause: bool) -> i32 {
    if !pause {
        1
    } else if window == 1 && applets > 0 {
        2
    } else {
        window
    }
}

fn focus_sync(applets: i32, why: &str) {
    let mut g = APPLETS.lock().unwrap();
    *g = (*g + applets).max(0);
    let w = FRONT_FOCUS.load(Ordering::Relaxed);
    let seen = seen_focus(w, *g, pause_on_focus_loss());
    let changed = FOCUS.swap(seen, Ordering::Relaxed) != seen;
    drop(g);
    if changed {
        crate::log!("oe: focus state {seen} ({why}){}", if focus_notifies() { "" } else { ", not notified: the game's focus handling mode" });
        if focus_notifies() {
            push(MSG_FOCUS);
        }
    }
}

/// The front end: its window's focus (1 in front, 2 behind another window, 3 minimised), at every poll; what the game
/// sees follows `pause_on_focus_loss`, the sound `mute_on_focus_loss` (both read live).
pub fn set_focus(state: i32) {
    if !(1..=3).contains(&state) {
        return;
    }
    crate::media::sink::set_muted(state != 1 && nxconfig::flag("mute_on_focus_loss"));
    static PAUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let pause = pause_on_focus_loss();
    let setting_changed = PAUSE.swap(pause, Ordering::Relaxed) != pause;
    if FRONT_FOCUS.swap(state, Ordering::Relaxed) != state || setting_changed {
        focus_sync(0, if setting_changed { "pause_on_focus_loss changed" } else { "the window" });
    }
}

/// A library applet the host shows over the game opens / closes (the focus goes to it and comes back).
pub fn applet_enter(name: &str) {
    focus_sync(1, &format!("library applet {name} open"));
}
pub fn applet_leave() {
    focus_sync(-1, "library applet closed");
}

/// What the game sees as its focus state.
pub fn focus() -> i32 {
    FOCUS.load(Ordering::Relaxed)
}

fn try_pop() -> Option<u32> {
    let m = QUEUE.lock().unwrap().pop_front();
    if let Some(m) = m {
        crate::log!("oe: notification {m} popped by the game");
    }
    event_sync();
    m
}

macro_rules! oefn {
    ($name:ident, |$a:ident| $body:block) => {
        #[allow(unused_mut, unused_variables)]
        unsafe fn $name(c: *mut Cpu) {
            let mut $a = Args(&mut *c);
            #[allow(clippy::redundant_closure_call)]
            let r: u64 = (|| -> u64 { $body })();
            (*c).x[0] = r;
        }
    };
}

oefn!(nothing, |a| { 0 });
oefn!(get_opmode, |a| { opmode() as u64 });
// GetPerformanceMode: the operation mode's (Boost docked, Normal handheld); the profile's perf_mode boost: Boost
// always (nxnative hle_oe.c h_oe_GetPerfMode)
oefn!(get_perfmode, |a| { if crate::options::game("perf_mode", "follow").trim() == "boost" { 1 } else { opmode() as u64 } });
oefn!(get_focus, |a| { FOCUS.load(Ordering::Relaxed) as u64 });
oefn!(set_focus_mode, |a| {
    FOCUS_MODE.store(a.i(0), Ordering::Relaxed);
    crate::log!("oe::SetFocusHandlingMode {}", a.i(0));
    0
});
oefn!(try_pop_msg, |a| {
    match try_pop() {
        Some(m) => {
            w32(a.x(0), m);
            1
        }
        None => 0,
    }
});
oefn!(pop_msg, |a| {
    loop {
        crate::sched::without_core(|| {
            let mut q = QUEUE.lock().unwrap();
            while q.is_empty() {
                q = QUEUE_CV.wait(q).unwrap();
            }
        });
        if let Some(m) = try_pop() {
            return m as u64;
        }
    }
});
unsafe fn get_msg_event(c: *mut Cpu) {
    let mut ev = MSG_EVENT.load(Ordering::Relaxed);
    if ev == 0 {
        ev = nxrt::kernel::get().space.kernel_alloc(0x80, 16);
        crate::services::os::bind_system_event(c, ev, true);
        MSG_EVENT.store(ev, Ordering::Relaxed);
        event_sync();
    }
    (*c).x[0] = ev;
}
oefn!(get_lang, |a| { language_code() });
/// The console's region (nn::settings RegionCode: 0 Japan, 1 USA, 2 Europe, 4 China / Korea) for the language.
pub fn region_code() -> u32 {
    let l = language();
    if l.starts_with("ja") {
        0
    } else if l.starts_with("ko") || l.starts_with("zh") {
        4
    } else if ["en-US", "fr-CA", "es-419", "pt-BR"].contains(&l.as_str()) {
        1
    } else {
        2
    }
}
oefn!(region, |a| { region_code() as u64 });
oefn!(device_id, |a| {
    crate::guest::write_bytes(a.x(0), &[0x78, 0x62, 0x6c, 0x00, 0x53, 0x57, 0x4e, 0x41, 0x54, 0x49, 0x56, 0x45, 0x31, 0x30, 0x30, 0x31]);
    0
});
// TryPopLaunchParameter(size_t* out, void* buffer, size_t size) -> bool: the parameter the program that started
// this one passed to ExecuteProgram (`NXRS_LAUNCH_PARAM`, a file), once
oefn!(launch_param, |a| {
    static POPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let file = launch_param_file();
    // else the profile's launch_param (nxnative hle_oe.c): a program of a multi-program application run by itself
    // (Super Mario 3D All-Stars' games quit without the launcher's language and two volumes)
    let spec = crate::options::game("launch_param", "");
    let from_profile = file.is_none() && !spec.trim().is_empty();
    let data = file.or_else(|| {
        from_profile.then(|| {
            let (b, bad) = crate::options::launch_param_bytes(&spec, language_code());
            for f in bad {
                crate::log!("[RED] launch_param: field {f} not understood");
            }
            b
        })
    });
    match data {
        Some(d) if !POPPED.swap(true, Ordering::Relaxed) => {
            let n = d.len().min(a.x(2) as usize);
            crate::guest::write_bytes(a.x(1), &d[..n]);
            crate::guest::out(a.x(0), n as u64);
            if from_profile {
                crate::log!("oe::TryPopLaunchParameter: {n} bytes from the profile ({spec})");
            } else {
                crate::log!("oe: launch parameter of {} bytes from program {}: {}", d.len(), previous_program(), d.escape_ascii());
            }
            1
        }
        _ => {
            crate::guest::out(a.x(0), 0u64);
            0
        }
    }
});
oefn!(prev_program, |a| { previous_program() as i64 as u64 });

/// The parameter file the program that started this one wrote (`NXRS_LAUNCH_PARAM`, in the temp folder), read once
/// and removed: nothing else reads it, and each ExecuteProgram of a run left one behind.
fn launch_param_file() -> Option<Vec<u8>> {
    static FILE: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        #[cfg(target_os = "macos")]
        if let Ok(fd) = std::env::var("NXRS_PARAM_FD") {
            let fd = fd.parse::<u32>().ok().filter(|&n| n >= 3)?;
            return std::fs::read(format!("/dev/fd/{fd}")).ok();
        }
        std::env::var_os("NXRS_LAUNCH_PARAM").and_then(|p| take_file(std::path::Path::new(&p)))
    })
        .clone()
}

/// A file's bytes, the file removed once read.
fn take_file(p: &std::path::Path) -> Option<Vec<u8>> {
    let b = std::fs::read(p).ok()?;
    let _ = std::fs::remove_file(p);
    Some(b)
}

/// The program that started this one with ExecuteProgram (`NXRS_PREV_PROGRAM`), else -1.
fn previous_program() -> i32 {
    std::env::var("NXRS_PREV_PROGRAM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(-1)
}

/// This build's program index and the executable of program `index`: program 0 is `<name>.exe`, program N
/// `<name>_p<N>.exe` in the same folder (`nxrs-build build --program N -o <name>_p<N>`); on Linux the same names
/// without the `.exe`.
fn program_exe(index: i32) -> Option<(i32, std::path::PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "macos")]
    if crate::boot::try_process().is_some_and(|p| p.apple.is_some()) {
        let data = std::path::PathBuf::from(std::env::var_os("NXRS_DATA")?);
        let (cur, target) = translator::package::apple::sibling(&data, index.try_into().ok()?).ok()?;
        let stem = target.file_name()?.to_str()?.strip_suffix("_data")?;
        let code = exe.with_file_name(format!("{stem}_code.dylib"));
        if !code.symlink_metadata().ok()?.is_file() {
            return None;
        }
        // Launch Services gives a sibling Mach-O a null bundle identifier.
        // Always exec CFBundleExecutable, including on reverse and relaunch.
        let (_, primary) = translator::package::apple::sibling(&data, 0).ok()?;
        let loader = exe.with_file_name(primary.file_name()?.to_str()?.strip_suffix("_data")?);
        return loader.symlink_metadata().ok()?.is_file().then_some((cur as i32, loader));
    }
    let stem = exe.file_stem()?.to_string_lossy().into_owned();
    let (base, cur) = match stem.rsplit_once("_p") {
        Some((b, n)) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => (b.to_string(), n.parse().unwrap_or(0)),
        _ => (stem.clone(), 0),
    };
    let name = if index == 0 { base } else { format!("{base}_p{index}") };
    let flat = exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    // macOS nests a program's loader in its .app (`<name>.app/Contents/MacOS/<name>`, docs/42): a successor built
    // beside this one is `<name>_p1.app`'s, and its own data and ini sit beside it there
    #[cfg(target_os = "macos")]
    if !flat.is_file() && index != 0 {
        let bundled = exe
            .with_file_name(format!("{name}.app"))
            .join("Contents")
            .join("MacOS")
            .join(&name);
        if bundled.is_file() {
            return Some((cur, bundled));
        }
    }
    Some((cur, flat))
}
oefn!(default_res, |a| {
    let docked = opmode() == 1;
    crate::guest::out(a.x(0), if docked { 1920u32 } else { 1280 });
    crate::guest::out(a.x(1), if docked { 1080u32 } else { 720 });
    0
});
unsafe fn default_res_event(c: *mut Cpu) {
    let ev = (*c).x[0];
    crate::services::os::bind_system_event(c, ev, false);
}
oefn!(perf_cfg, |a| { if a.i(0) == 1 { 0x0001_0001 } else { 0x0001_0000 } });
oefn!(set_perf_cfg, |a| {
    crate::log_once!("perfcfg", "oe::SetPerformanceConfiguration {:#x} {:#x} (the host does not scale clocks)", a.x(0), a.x(1));
    0
});
oefn!(inactivity_unsafe, |a| {
    INACTIVITY.store(if a.b(0) { 2 } else { 0 }, Ordering::Relaxed);
    0
});
oefn!(inactivity_safe, |a| {
    INACTIVITY.store(a.b(0) as i32, Ordering::Relaxed);
    0
});
oefn!(inactivity_mode, |a| { INACTIVITY.load(Ordering::Relaxed) as u64 });
oefn!(inactivity_q, |a| { (INACTIVITY.load(Ordering::Relaxed) != 0) as u64 });
oefn!(aruid, |a| { 0x80 });
oefn!(display_version, |a| {
    let v = crate::boot::try_process().map(|p| p.display_version.clone()).unwrap_or_else(|| "1.0.0".into());
    crate::guest::zero(a.x(0), 16);
    crate::guest::put_cstr(a.x(0), 16, &v);
    0
});
oefn!(volume_balance, |a| {
    crate::guest::out(a.x(0), 1.0f32);
    crate::guest::out(a.x(1), 1.0f32);
    0
});
oefn!(active_time, |a| { (crate::log::secs() * 1e9) as u64 });
// RequestToRelaunchApplication: the application starts again from its first program, with no launch parameter and
// no previous program (as from HOME; nxnative hle_oe.c oe_start with relaunch: Smash Ultimate after a language
// change, "the software will restart"); this program ends.
oefn!(relaunch, |a| {
    crate::log::report_gaps("relaunch requested");
    start_successor(0, None);
    nxrt::process::exit(0)
});
oefn!(ok, |a| { RES_OK });
oefn!(zero, |a| { 0 });

// ---- the Switch 2's (and newer SDKs') am / apm / gs calls the host answers itself (nxnative hle_oe.c)

static NOSLEEP: AtomicI32 = AtomicI32::new(0);
static CPU_OC: AtomicI32 = AtomicI32::new(0);
oefn!(zero_fn, |a| { 0 });
oefn!(gfx_scale, |a| { std::env::var("NXOS_GFX_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(0) });
oefn!(nosleep_begin, |a| {
    NOSLEEP.fetch_add(1, Ordering::Relaxed);
    0
});
oefn!(nosleep_end, |a| {
    let _ = NOSLEEP.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some((v - 1).max(0)));
    0
});
oefn!(nosleep_q, |a| { (NOSLEEP.load(Ordering::Relaxed) > 0) as u64 });
oefn!(cpu_oc, |a| { CPU_OC.load(Ordering::Relaxed) as u64 });
oefn!(set_cpu_oc, |a| {
    CPU_OC.store(a.x(0) as u8 as i32, Ordering::Relaxed);
    0
});
oefn!(startup_logo_msg, |a| {
    push(MSG_STARTUP_LOGO);
    0
});
oefn!(frame_length, |a| {
    crate::log_once!("gs frame length", "gs::SetGraphicsFrameLengthMode {} (the host paces by the present interval)", a.x(0));
    0
});
oefn!(demo_exit, |a| {
    crate::log_once!("demo exit", "[RED] oe: ExitApplicationAndGoBackToInStoreDemoMenu: ignored (no in-store demo menu)");
    0
});
// ExecuteProgram(int index, const void* param, size_t size): this program ends and program `index` of the same
// application starts with the parameter (a successor process, `program_exe`; its log goes to the same output, and the
// harness follows it by the `exec:` line)
oefn!(execute_program, |a| {
    let (index, param, size) = (a.i(0), a.x(1), a.x(2));
    if size > 0x10000 && crate::boot::try_process().is_some_and(|p| p.apple.is_some()) {
        crate::log!("[RED] oversized ExecuteProgram parameter: {size}");
        nxrt::process::exit(2);
    }
    crate::log::report_gaps("ExecuteProgram");
    let bytes = if param != 0 && size != 0 { crate::guest::bytes(param, size).to_vec() } else { vec![] };
    start_successor(index, Some(bytes));
    nxrt::process::exit(0);
});

/// The process that takes this one's place: program `index` of the application (`program_exe`), with this run's
/// arguments, in its folder; ExecuteProgram passes its parameter (`NXRS_LAUNCH_PARAM`, a file) and this program's
/// index (`NXRS_PREV_PROGRAM`); a relaunch (`param` None) passes neither (`NXRS_RELAUNCH=1`).
fn successor(cur: i32, exe: &std::path::Path, param: Option<&std::path::Path>) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(successor_args(exe, std::env::args_os().skip(1))).env_remove("NXOS_DATA").env_remove("NXRS_DATA").env_remove("NXRT_EXEFS");
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    match param {
        Some(p) => {
            cmd.env("NXRS_LAUNCH_PARAM", p).env("NXRS_PREV_PROGRAM", cur.to_string()).env_remove("NXRS_RELAUNCH");
        }
        None => {
            cmd.env_remove("NXRS_LAUNCH_PARAM").env_remove("NXRS_PREV_PROGRAM").env("NXRS_RELAUNCH", "1");
        }
    }
    // the user channel goes to the program ExecuteProgram starts, never on from an earlier one
    match crate::services::account::pushed_users().filter(|_| param.is_some()) {
        Some(users) => cmd.env(crate::services::account::OPEN_USERS_ENV, users),
        None => cmd.env_remove(crate::services::account::OPEN_USERS_ENV),
    };
    cmd
}

/// The front end's first positional argument is this program's data folder. A different program must use the data
/// built beside its own executable, while run options are inherited unchanged.
fn successor_args(exe: &std::path::Path, args: impl IntoIterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    let data = exe.with_file_name(format!("{}_data", exe.file_stem().unwrap_or_default().to_string_lossy()));
    let mut replaced = false;
    args.into_iter()
        .map(|arg| {
            if !replaced && !arg.to_string_lossy().starts_with('-') {
                replaced = true;
                data.clone().into_os_string()
            } else {
                arg
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn managed_spawn(mut cmd: std::process::Command, param: Option<&[u8]>) -> std::io::Result<std::process::Child> {
    use std::io::{Seek, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::{fs::OpenOptionsExt, process::CommandExt};
    cmd.env("NXRS_HANDOFF_PID", std::process::id().to_string())
        .env_remove("NXRS_INI").env_remove("NXRS_PARAM_FD").env_remove("NXRS_LAUNCH_PARAM");
    let Some(bytes) = param else { return cmd.spawn() };
    // No named parameter survives an unsuccessful spawn or a child which never pops it.
    let path = std::env::temp_dir().join(format!("nxrs-param-{}", std::process::id()));
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&path)?;
    std::fs::remove_file(path)?;
    f.write_all(bytes)?;
    f.rewind()?;
    let fd = f.as_raw_fd();
    cmd.env("NXRS_PARAM_FD", fd.to_string());
    // SAFETY: f lives through spawn. Only the child changes its descriptor flag;
    // fcntl is async-signal-safe and no allocator or lock is used after fork.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
}

fn spawn_program(cur: i32, index: i32, exe: &std::path::Path, param: Option<&[u8]>) -> std::io::Result<std::process::Child> {
    let pfile = std::env::temp_dir().join(format!("nxrs_launch_{}_{index}.bin", std::process::id()));
    let mut cmd = successor(cur, exe, param.map(|_| pfile.as_path()));
    #[cfg(target_os = "macos")]
    if crate::boot::try_process().is_some_and(|p| p.apple.is_some()) {
        cmd.env("NXRS_HANDOFF_INDEX", index.to_string());
        return managed_spawn(cmd, param);
    }
    if let Some(b) = param {
        std::fs::write(&pfile, b)?;
    }
    cmd.spawn().inspect_err(|_| {
        if param.is_some() {
            let _ = std::fs::remove_file(pfile);
        }
    })
}

/// Starts the successor (`successor`) and says so with the `exec:` line the harness follows; the caller ends this run.
fn start_successor(index: i32, param: Option<Vec<u8>>) {
    let what = if param.is_some() { "oe::ExecuteProgram" } else { "oe::RequestToRelaunchApplication" };
    match program_exe(index) {
        Some((cur, exe)) if exe.is_file() => {
            match spawn_program(cur, index, &exe, param.as_deref()) {
                Ok(child) => {
                    let n = param.as_ref().map_or(0, |b| b.len());
                    crate::log!("exec: program {cur} -> program {index} ({n} bytes of parameters{}): {} started as process {}", if param.is_none() { ", a relaunch" } else { "" }, exe.display(), child.id());
                }
                Err(e) => crate::log!("[RED] {what} {index}: {} did not start: {e}", exe.display()),
            }
        }
        Some((_, exe)) => crate::log!("[RED] {what} {index}: {} is not built (nxrs-build build --program {index}); the run ends here", exe.display()),
        None => crate::log!("[RED] {what} {index}: no executable path; the run ends here"),
    }
}
pub const MSG_STARTUP_LOGO: u32 = 95;

pub fn register_switch2(r: &mut Registry) {
    const W: &str = "am / apm / gs (Switch 2 SDKs): answered by the host";
    for (n, f) in [
        ("_ZN2nn2oe23GetCurrentGraphicsScaleEv", gfx_scale as unsafe fn(*mut Cpu)),
        ("_ZN2nn2oe42SetGraphicsScaleChangedNotificationEnabledEb", zero_fn),
        ("_ZN2nn2gs3sdk26SetGraphicsFrameLengthModeENS1_23GraphicsFrameLengthModeE", frame_length),
        ("_ZN2nn2oe13MuteRecordingEv", zero_fn),
        ("_ZN2nn2oe15UnmuteRecordingEv", zero_fn),
        ("_ZN2nn2oe17SetCopyrightImageEPKvmiiiiNS0_16WindowOriginModeE", zero_fn),
        ("_ZN2nn2oe22SetCopyrightVisibilityEb", zero_fn),
        ("_ZN2nn2oe30InitializeCopyrightFrameBufferEPvm", zero_fn),
        ("_ZN2nn2oe32BeginPresentPhotographedContentsEv", zero_fn),
        ("_ZN2nn2oe30EndPresentPhotographedContentsEv", zero_fn),
        ("_ZN2nn2oe17FinishStartupLogoEv", zero_fn),
        ("_ZN2nn2oe35EnableStartupLogoDisappearedMessageEv", startup_logo_msg),
        ("_ZN2nn2oe29BeginAutoSleepDisabledSectionEv", nosleep_begin),
        ("_ZN2nn2oe27EndAutoSleepDisabledSectionEv", nosleep_end),
        ("_ZN2nn2oe19IsAutoSleepDisabledEv", nosleep_q),
        ("_ZN2nn2oe21IsCpuOverclockEnabledEv", cpu_oc),
        ("_ZN2nn2oe22SetCpuOverclockEnabledEb", set_cpu_oc),
        ("_ZN2nn2oe24IsInStoreDemoModeEnabledEv", zero_fn),
        ("_ZN2nn2oe40SendServerMaintenanceOverlayNotificationENS_4time9PosixTimeES2_", zero_fn),
        ("_ZN2nn2oe41ExitApplicationAndGoBackToInStoreDemoMenuEv", demo_exit),
        ("_ZN2nn2oe14ExecuteProgramEiPKvm", execute_program),
    ] {
        r.force(n, W, f);
    }
}

/// SDK 3's recording client dereferences am::GetApplicationFunctions, which is
/// absent when the host owns oe::Initialize. iOS has no Switch clip recorder:
/// report that capability, and never take ownership of a transfer buffer for
/// a void enable request (some games issue it without querying support).
#[cfg(any(target_os = "ios", test))]
pub(crate) fn ios_recording(r: &mut Registry) {
    const WHY: &str = "iOS has no system gameplay clip recorder";
    unsafe fn unavailable(_: *mut Cpu) {
        crate::log_once!("oe-recording", "oe: gameplay recording unavailable on iOS");
    }
    r.force("_ZN2nn2oe28IsGamePlayRecordingSupportedEv", WHY, zero_fn);
    r.force("_ZN2nn2oe23EnableGamePlayRecordingEPvm", WHY, unavailable);
    r.force("_ZN2nn2oe22PauseGamePlayRecordingEv", WHY, unavailable);
    r.force("_ZN2nn2oe24RestartGamePlayRecordingEv", WHY, unavailable);
}

pub fn register(r: &mut Registry) {
    register_switch2(r);
    // am tells an application it has the focus as it starts (FocusStateChanged pushed at boot; ChangeIntoForeground
    // is the SDK's own and never reaches nn::oe): a game that fades in once it is told
    // (focus handling mode 1 / 2) waits for it
    {
        let mut q = QUEUE.lock().unwrap();
        if q.is_empty() {
            q.push_back(MSG_FOCUS);
        }
    }
    const W: &str = "am/oe: the host runs one application in the foreground";
    for (n, f) in [
        ("_ZN2nn2oe20SwitchLcdBacklightOnEv", nothing as unsafe fn(*mut Cpu)),
        ("_ZN2nn2oe21SwitchLcdBacklightOffEv", nothing),
        ("_ZN2nn2oe17FinishStartupLogoEv", nothing),
        ("_ZN2nn2oe15EnableRecordingEv", nothing),
        ("_ZN2nn2oe16DisableRecordingEv", nothing),
        ("_ZN2nn2oe16EnableScreenShotEv", nothing),
        ("_ZN2nn2oe17DisableScreenShotEv", nothing),
        ("_ZN2nn2oe23BeginBlockingHomeButtonEv", nothing),
        ("_ZN2nn2oe21EndBlockingHomeButtonEv", nothing),
        ("_ZN2nn2oe29SetScreenShotImageOrientationENS_5album16ImageOrientationE", nothing),
        ("_ZN2nn2oe44SetUserInactivityDetectionTimeExtendedUnsafeEb", inactivity_unsafe),
        ("_ZN2nn2oe38SetUserInactivityDetectionTimeExtendedEb", inactivity_safe),
        ("_ZN2nn2oe43GetUserInactivityDetectionTimeExtensionModeEv", inactivity_mode),
        ("_ZN2nn2oe37IsUserInactivityDetectionTimeExtendedEv", inactivity_q),
        ("_ZN2nn6applet23GetAppletResourceUserIdEv", aruid),
        ("_ZN2nn2oe21TryPopLaunchParameterEPmPvm", launch_param),
        ("_ZN2nn2oe23GetPreviousProgramIndexEv", prev_program),
        ("_ZN2nn2oe28RequestToRelaunchApplicationEv", relaunch),
        ("_ZN2nn2oe16GetOperationModeEv", get_opmode),
        ("_ZN2nn2oe18GetPerformanceModeEv", get_perfmode),
        ("_ZN2nn2oe27GetDefaultDisplayResolutionEPiS1_", default_res),
        ("_ZN2nn2oe38GetDefaultDisplayResolutionChangeEventEPNS_2os11SystemEventE", default_res_event),
        ("_ZN2nn2oe27GetPerformanceConfigurationENS0_15PerformanceModeE", perf_cfg),
        ("_ZN2nn2oe27SetPerformanceConfigurationENS0_15PerformanceModeEi", set_perf_cfg),
        ("_ZN2nn2oe27SetPerformanceConfigurationEi", set_perf_cfg),
        ("_ZN2nn2oe15SetCpuBoostModeENS0_12CpuBoostModeE", nothing),
        ("_ZN2nn2oe20GetCurrentFocusStateEv", get_focus),
        ("_ZN2nn2oe20SetFocusHandlingModeENS0_17FocusHandlingModeE", set_focus_mode),
        ("_ZN2nn2oe25TryPopNotificationMessageEPj", try_pop_msg),
        ("_ZN2nn2oe22PopNotificationMessageEv", pop_msg),
        ("_ZN2nn2oe27GetNotificationMessageEventEv", get_msg_event),
        ("_ZN2nn2oe28SetResumeNotificationEnabledEb", nothing),
        ("_ZN2nn2oe42SetOperationModeChangedNotificationEnabledEb", nothing),
        ("_ZN2nn2oe44SetPerformanceModeChangedNotificationEnabledEb", nothing),
        ("_ZN2nn2oe18GetDesiredLanguageEv", get_lang),
        ("_ZN2nn2oe13GetRegionCodeEv", region),
        ("_ZN2nn2oe26IsLanguageSelectionLimitedEv", zero),
        ("_ZN2nn2oe17GetPseudoDeviceIdEPNS_4util4UuidE", device_id),
        ("_ZN2nn2oe17GetDisplayVersionEPNS0_14DisplayVersionE", display_version),
        ("_ZN2nn2oe24GetExpectedVolumeBalanceEPfS1_", volume_balance),
        ("_ZN2nn2oe24SetExpectedVolumeBalanceEff", nothing),
        ("_ZN2nn2oe25GetProgramTotalActiveTimeEv", active_time),
        ("_ZN2nn2oe31EnterExitRequestHandlingSectionEv", nothing),
        ("_ZN2nn2oe31LeaveExitRequestHandlingSectionEv", nothing),
        ("_ZN2nn2oe34DisableAlbumImageTakenNotificationEv", nothing),
        ("_ZN2nn2oe33EnableAlbumImageTakenNotificationEv", nothing),
        ("_ZN2nn2oe24IsInStoreDemoModeEnabledEv", zero),
        ("_ZN2nn2oe24SetAlbumImageOrientationENS_5album16ImageOrientationE", nothing),
        ("_ZN2nn2oe29BeginAutoSleepDisabledSectionEv", nothing),
        ("_ZN2nn2oe27EndAutoSleepDisabledSectionEv", nothing),
        ("_ZN2nn6applet24BeginUsingCameraResourceEv", ok),
        ("_ZN2nn6applet22EndUsingCameraResourceEv", ok),
    ] {
        r.force(n, W, f);
    }
    let _ = w64;
}

#[cfg(test)]
mod tests {
    #[test]
    fn ios_clip_recording_reports_unavailable_and_does_not_take_the_buffer() {
        let mut r = super::Registry::default();
        super::ios_recording(&mut r);
        let mut cpu = super::Cpu::new_boxed();
        let mut buffer = [42u8; 16];
        for (name, f, kind) in r.entries() {
            assert_eq!(kind, crate::hle::Kind::Force);
            cpu.x[0] = buffer.as_mut_ptr() as u64;
            cpu.x[1] = buffer.len() as u64;
            // SAFETY: a live CPU and buffer for the duration of the host call.
            unsafe { f(&mut *cpu) };
            if name.contains("Supported") {
                assert_eq!(cpu.x[0], 0);
            }
            assert_eq!(buffer, [42; 16]);
        }
    }

    use super::*;

    /// The launch parameter file is read once and removed (each ExecuteProgram left one in the temp folder).
    #[test]
    fn the_launch_parameter_file_goes_once_read() {
        let p = std::env::temp_dir().join(format!("nxrs_launch_test_{}.bin", std::process::id()));
        std::fs::write(&p, [1u8, 2, 3]).unwrap();
        assert_eq!(take_file(&p), Some(vec![1, 2, 3]));
        assert!(!p.exists(), "removed once read");
        assert_eq!(take_file(&p), None);
    }

    /// The focus the game sees and its message 15: the window's state, 2 while a host applet is open over it, one
    /// message per change, none under focus handling modes 0 / 3 (nxnative hle_oe.c).
    /// The notification queue is one for the process: its tests take turns.
    static QUEUE_TESTS: Mutex<()> = Mutex::new(());

    /// RequestToRelaunchApplication starts program 0 afresh as nxnative's oe_start(relaunch) does: no launch
    /// parameter, no previous program, NXRS_RELAUNCH=1, in the program's folder with this run's arguments; ExecuteProgram
    /// passes its parameter file and this program's index.
    #[test]
    fn relaunch_starts_program_0_afresh() {
        let envs = |c: &std::process::Command| -> Vec<(String, Option<String>)> {
            c.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect()
        };
        let exe = std::path::Path::new("C:/games/x/x.exe");
        let (_, p0) = program_exe(0).unwrap();
        assert_eq!(p0.file_stem(), std::env::current_exe().unwrap().file_stem(), "program 0 is this executable's base");
        let r = successor(2, exe, None);
        let e = envs(&r);
        assert!(e.contains(&("NXRS_RELAUNCH".into(), Some("1".into()))));
        assert!(e.contains(&("NXRS_LAUNCH_PARAM".into(), None)) && e.contains(&("NXRS_PREV_PROGRAM".into(), None)), "{e:?}");
        assert_eq!(r.get_current_dir(), Some(std::path::Path::new("C:/games/x")));
        let x = successor(2, exe, Some(std::path::Path::new("p.bin")));
        let e = envs(&x);
        assert!(e.contains(&("NXRS_LAUNCH_PARAM".into(), Some("p.bin".into()))) && e.contains(&("NXRS_PREV_PROGRAM".into(), Some("2".into()))));
        assert!(e.contains(&("NXRS_RELAUNCH".into(), None)));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn private_parameter_survives_exec_including_empty() {
        if std::env::var_os("NXRS_TEST_PARAMETER_CHILD").is_some() {
            let expected = std::env::var("NXRS_TEST_PARAMETER_CHILD").unwrap();
            assert_eq!(launch_param_file().unwrap(), expected.as_bytes());
            assert_eq!(previous_program(), 1);
            return;
        }
        for text in ["", "incoming"] {
            let exe = std::env::current_exe().unwrap();
            let mut cmd = std::process::Command::new(exe);
            cmd.args(["--exact", "services::oe::tests::private_parameter_survives_exec_including_empty"])
                .env("NXRS_PREV_PROGRAM", "1").env("NXRS_TEST_PARAMETER_CHILD", text);
            assert!(managed_spawn(cmd, Some(text.as_bytes())).unwrap().wait().unwrap().success());
        }
        assert!(managed_spawn(std::process::Command::new("/no-such-loader"), Some(b"x")).is_err());
    }

    #[test]
    fn successor_uses_its_own_data_folder() {
        let exe = std::path::Path::new(r"C:\games\Sonic_p1.exe");
        let args = successor_args(exe, [r"C:\games\Sonic_data".into(), "--fullscreen=0".into()]);
        assert_eq!(args, [r"C:\games\Sonic_p1_data", "--fullscreen=0"]);
    }

    #[test]
    fn focus_changes_notify_the_game() {
        let _g = QUEUE_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        while try_pop().is_some() {}
        assert!(nxconfig::apply_arg("--pause_on_focus_loss=1"));
        FOCUS_MODE.store(-1, Ordering::Relaxed);
        set_focus(1);
        assert_eq!(focus(), 1);
        set_focus(2);
        assert_eq!((focus(), try_pop()), (2, Some(MSG_FOCUS)));
        set_focus(1);
        applet_enter("swkbd");
        assert_eq!((focus(), try_pop(), try_pop()), (2, Some(MSG_FOCUS), None), "back in focus and into the applet: one queued 15");
        applet_leave();
        assert_eq!((focus(), try_pop()), (1, Some(MSG_FOCUS)));
        FOCUS_MODE.store(3, Ordering::Relaxed);
        set_focus(3);
        assert_eq!((focus(), try_pop()), (3, None), "mode 3: suspended, no message");
        set_focus(1);
        FOCUS_MODE.store(-1, Ordering::Relaxed);
        while try_pop().is_some() {}

        // pause_on_focus_loss=0 (the PC default): always in focus, whatever the window or a host prompt does
        assert!(nxconfig::apply_arg("--pause_on_focus_loss=0"));
        set_focus(2);
        assert_eq!(focus(), 1);
        applet_enter("swkbd");
        assert_eq!(focus(), 1);
        applet_leave();
        set_focus(3);
        assert_eq!((focus(), try_pop()), (1, None), "never told it lost the focus");
        // switched live to 1: the background window counts at the next poll
        assert!(nxconfig::apply_arg("--pause_on_focus_loss=1"));
        set_focus(3);
        assert_eq!((focus(), try_pop()), (3, Some(MSG_FOCUS)));
        assert!(nxconfig::apply_arg("--pause_on_focus_loss=0"));
        set_focus(1);
        while try_pop().is_some() {}
        assert_eq!(seen_focus(2, 1, false), 1);
        assert_eq!(seen_focus(1, 1, true), 2);
    }

    #[test]
    fn queue_dedups_focus() {
        let _g = QUEUE_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        while try_pop().is_some() {}
        push(MSG_FOCUS);
        push(MSG_FOCUS);
        push(99);
        assert_eq!(try_pop(), Some(MSG_FOCUS));
        assert_eq!(try_pop(), Some(99));
        assert_eq!(try_pop(), None);
        assert_eq!(language_code().to_le_bytes()[..5], *b"en-US");
    }
}
