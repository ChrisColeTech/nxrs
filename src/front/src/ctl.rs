//! The control pipe: `\\.\pipe\nxrs_ctl_<process id>`, one command line per connection, the reply text back
//! (scripts/play.py is the client). Commands come from the engine-wide registry (`nxconfig::ctl`): the input layer's `press`, `P2`..`P8` and
//! `pads`, graphics' own, and the front end's below.

//!
//! Linux: a Unix domain socket `$XDG_RUNTIME_DIR/nxrs_ctl_<process id>` (/tmp without
//! XDG_RUNTIME_DIR), the same protocol: one command line per connection, the reply, then the socket closes. The
//! socket files go when the run ends (and a stale one of a dead process is replaced).

#[cfg(windows)]
use crate::WideZ;
use std::io::{Read, Write};
use std::sync::atomic::Ordering;
#[cfg(windows)]
use windows_sys::Win32::Foundation::*;
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::*;
#[cfg(windows)]
use windows_sys::Win32::System::Pipes::*;

/// The socket path of a control channel name on Linux and macOS.
#[cfg(unix)]
pub fn socket_path(name: &str) -> std::path::PathBuf {
    // XDG_RUNTIME_DIR when it exists (a session without systemd's user manager may name one that does not)
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| "/tmp".into());
    // an iOS device's sandbox has no /tmp (`Operation not permitted`, the first iPad run): the app's own
    // temporary folder. The simulator keeps /tmp: its container path is longer than a socket address holds, and
    // /tmp there is the Mac's, where the harness looks.
    #[cfg(all(target_os = "ios", not(target_abi = "sim")))]
    let dir = std::env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or(dir);
    dir.join(name)
}

/// One command per connection: the line read, the reply written, the connection closed.
fn handle<P: Read + Write>(mut p: P) -> P {
    let mut line = Vec::new();
    let mut b = [0u8; 4096];
    while !line.contains(&b'\n') && line.len() < 65536 {
        match p.read(&mut b) {
            Ok(0) | Err(_) => break,
            Ok(n) => line.extend_from_slice(&b[..n]),
        }
    }
    let text = String::from_utf8_lossy(&line);
    let cmd = text.lines().next().unwrap_or("").trim().to_string();
    crate::flog!("ctl: {cmd}");
    let reply = nxconfig::ctl::run(&cmd);
    let _ = p.write_all(reply.as_bytes());
    let _ = p.flush();
    p
}

#[cfg(unix)]
fn serve(name: String) {
    use std::os::unix::net::UnixListener;
    let path = socket_path(&name);
    let _ = std::fs::remove_file(&path);
    if let Some(dir) = path.parent() {
        let gone = sweep_stale(dir, process_alive);
        if !gone.is_empty() {
            crate::flog!(
                "control socket: {} left by ended runs removed ({})",
                gone.len(),
                gone.join(" ")
            );
        }
    }
    let l = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            crate::flog!("[RED] control socket {}: {e}", path.display());
            return;
        }
    };
    SOCKETS.lock().unwrap().push(path);
    for s in l.incoming() {
        match s {
            Ok(s) => {
                std::thread::spawn(move || {
                    let s = handle(s);
                    let _ = s.shutdown(std::net::Shutdown::Both);
                });
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

/// The socket files this run made (removed at exit).
#[cfg(unix)]
static SOCKETS: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Removes the control sockets: on every way out the process takes itself (the graceful exit, `end_process` and its
/// watchdog, and through the runtime's exit hook guest ExitProcess, ExecuteProgram and relaunch, fatal errors and
/// crash reports). Never waits for the lock (a crash may come while another thread holds it); idempotent.
pub fn cleanup() {
    #[cfg(unix)]
    if let Ok(mut s) = SOCKETS.try_lock() {
        for p in s.drain(..) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A run killed outright (SIGKILL, a power loss) cannot remove its socket: the next run removes the sockets in `dir`
/// whose process is gone (`nxrs_ctl_<pid>` with no such process). Returns the names removed.
#[cfg(unix)]
fn sweep_stale(dir: &std::path::Path, alive: impl Fn(i32) -> bool) -> Vec<String> {
    let mut gone = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return gone;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(pid) = name
            .strip_prefix("nxrs_ctl_")
            .and_then(|p| p.parse::<i32>().ok())
        else {
            continue;
        };
        if pid > 0 && !alive(pid) && std::fs::remove_file(e.path()).is_ok() {
            gone.push(name);
        }
    }
    gone
}

/// Whether process `pid` exists (signal 0 asks without sending; EPERM: it exists, another user's).
#[cfg(unix)]
fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing
    let sent = unsafe { libc::kill(pid, 0) } == 0;
    sent || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
struct Pipe(HANDLE);
#[cfg(windows)]
unsafe impl Send for Pipe {}
#[cfg(windows)]
impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        if unsafe {
            ReadFile(
                self.0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }
}
#[cfg(windows)]
impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        if unsafe {
            WriteFile(
                self.0,
                buf.as_ptr(),
                buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        unsafe { FlushFileBuffers(self.0) };
        Ok(())
    }
}

#[cfg(windows)]
fn serve(name: String) {
    let wname = name.as_str().encode_wide_z();
    loop {
        let h = unsafe {
            CreateNamedPipeW(
                wname.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                std::ptr::null(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            crate::flog!(
                "[RED] control pipe {name}: CreateNamedPipe failed ({})",
                unsafe { GetLastError() }
            );
            return;
        }
        let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !ok {
            unsafe { CloseHandle(h) };
            continue;
        }
        let p = Pipe(h);
        std::thread::spawn(move || {
            let p = handle(p);
            unsafe {
                DisconnectNamedPipe(p.0);
                CloseHandle(p.0);
            }
        });
    }
}

fn register() {
    use nxconfig::ctl::register;
    register(
        "status",
        ": frames presented, seconds, FPS limit, recording, window, the frame-rate target and display cap in force, images shown",
        |_| {
            format!(
            "frame {}\nseconds {:.1}\nfps_limit {}\nrecording {}\nfullscreen {}\nfocused {}\nlsfg {}\nfps_target {}\nfps_cap {}\nshown {}\n",
            nxos::nvn::presents(),
            nxos::log::secs(),
            nxconfig::fps_limit_hz(),
            crate::rec::recording() as u8,
            crate::window::fullscreen() as u8,
            crate::window::focused() as u8,
            crate::lsfg::state(),
            nxos::fps::effective(),
            nxconfig::fps_cap_hz(),
            nxgfx::vk::present::presented()
        )
        },
    );
    // the frame-rate target while the game runs (a Switch title's: the 3DS lane has none of the machinery)
    if !crate::NO_SWITCH_GRAPHICS.load(Ordering::Acquire) {
        nxos::fps::register_controls();
        #[cfg(target_os = "macos")]
        register(
            "menu",
            "[click <0|native|30|60|120> | hold <seconds>]: the menu bar and the Frame Rate rows as AppKit holds them; click: that row chosen as a click does; hold: the menu opened that long",
            crate::menu_macos::command,
        );
    }
    #[cfg(target_os = "ios")]
    register("fpscounter", "0 | 1: the FPS counter over the game, as the gear menu's row", |a| {
        match a.first().copied() {
            Some("1") => crate::window::show_fps_counter(true),
            Some("0") => crate::window::show_fps_counter(false),
            _ => return "fpscounter 0 | 1".into(),
        }
        "ok".into()
    });
    register("shot", "[path]: the window as shown, now (PNG); a bare file name goes into the captures folder", |a| {
        let p = match a.first() {
            // a name alone (a scripted route on a device, which knows no folder): beside the other captures
            Some(p) if std::path::Path::new(p).components().count() == 1 => {
                let dir = crate::capture::captures_dir();
                let _ = std::fs::create_dir_all(&dir);
                dir.join(p)
            }
            Some(p) => std::path::PathBuf::from(p),
            None => {
                crate::capture::captures_dir().join(format!("ctl_{}.png", nxos::nvn::presents()))
            }
        };
        if !crate::capture::screenshot_to(&p) {
            return "failed".into();
        }
        // a 3DS title in split: the bottom screen's window beside it, `<name>-screen.png`
        #[cfg(windows)]
        if crate::ds::screens::split() {
            let screen = p.with_file_name(format!(
                "{}-screen.png",
                p.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()
            ));
            match crate::capture::grab_print_of(crate::screen_window::hwnd())
                .map(|f| crate::capture::write_png(&screen, &f).map(|_| (f.w, f.h)))
            {
                Some(Ok((w, h))) => {
                    crate::flog!("screenshot: {} ({w}x{h}, the screen window)", screen.display());
                    return format!("{}\n{}", p.display(), screen.display());
                }
                _ => crate::flog!("[RED] screenshot: the screen window could not be captured"),
            }
        }
        format!("{}", p.display())
    });
    register(
        "fullres",
        "[path]: the game's picture at its own resolution at the next present (graphics)",
        |a| {
            nxgfx::vk::shot::request(a.first().copied().unwrap_or(""));
            "the next present".into()
        },
    );
    register("get", "<key>: an ini value", |a| match a.first() {
        Some(k) => format!("{k} = {}", nxconfig::string(k)),
        None => "get <key>".into(),
    });
    register(
        "set",
        "<key> <value>: an ini value, kept in the file",
        |a| match (a.first(), a.get(1)) {
            (Some(k), Some(v)) => {
                nxconfig::set(k, v);
                format!("{k} = {}", nxconfig::string(k))
            }
            _ => "set <key> <value>".into(),
        },
    );
    register(
        "run",
        "<key> <value>: an ini value for this run only",
        |a| match (a.first(), a.get(1)) {
            (Some(k), Some(v)) => {
                nxconfig::apply_arg(&format!("{k}={v}"));
                format!("{k} = {}", nxconfig::string(k))
            }
            _ => "run <key> <value>".into(),
        },
    );
    register("record", "start | stop: F7", |a| {
        let want = a.first().copied().unwrap_or("");
        if (want == "start") != crate::rec::recording() {
            crate::rec::toggle();
        }
        format!("recording {}", (want == "start") as u8)
    });
    register("fullscreen", "0 | 1", |a| {
        let on = a.first().is_some_and(|v| *v == "1");
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                crate::window::hwnd(),
                crate::window::WM_APP_FULLSCREEN,
                on as usize,
                0,
            )
        };
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        crate::window::set_fullscreen(on);
        format!("fullscreen {}", on as u8)
    });
    register(
        "touch",
        "<x> <y> [seconds]: a press on the touch screen (1280x720) held that long (0.1)",
        |a| {
            let (Some(x), Some(y)) = (
                a.first().and_then(|v| v.parse::<u32>().ok()),
                a.get(1).and_then(|v| v.parse::<u32>().ok()),
            ) else {
                return "usage: touch <x> <y> [seconds]\n".into();
            };
            let secs = a
                .get(2)
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.1)
                .clamp(0.0, 30.0);
            nxos::input::set_touch(true, x, y);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs_f64(secs));
                nxos::input::set_touch(false, x, y);
            });
            format!("touched {x} {y} for {secs} s\n")
        },
    );
    register("counters", ": every engine counter", |_| {
        nxconfig::metrics::snapshot()
            .iter()
            .map(|(k, v)| format!("{k} {v}\n"))
            .collect()
    });
    register("quit", ": ends the game", |_| {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            crate::quit("the control pipe's quit");
        });
        "quitting".into()
    });
}

pub fn start() {
    register();
    nxrt::process::set_exit_hook(cleanup);
    let pid = std::process::id();
    #[cfg(windows)]
    {
        let name = format!(r"\\.\pipe\nxrs_ctl_{pid}");
        std::thread::Builder::new()
            .name("control pipe".into())
            .spawn(move || serve(name))
            .ok();
        crate::flog!("control pipe: \\\\.\\pipe\\nxrs_ctl_{pid}");
    }
    #[cfg(unix)]
    {
        let name = format!("nxrs_ctl_{pid}");
        crate::flog!("control socket: {}", socket_path(&name).display());
        std::thread::Builder::new()
            .name("control pipe".into())
            .spawn(move || serve(name))
            .ok();
    }
    let _ = Ordering::Relaxed;
}

#[cfg(test)]
mod tests {
    /// `shot` stays the window capture after graphics registers its controls (it is registered later, at NVN's
    /// start): a `shot` of graphics' replaced it, so every harness `shot window` was the game's picture read back.
    #[test]
    fn shot_is_the_window_capture_after_graphics_registers() {
        super::register();
        nxgfx::register_controls();
        let help = nxconfig::ctl::help();
        let shot: Vec<&str> = help.lines().filter(|l| l.starts_with("shot ")).collect();
        assert_eq!(
            shot,
            ["shot [path]: the window as shown, now (PNG); a bare file name goes into the captures folder"]
        );
        assert!(help.lines().any(|l| l.starts_with("fullres ")));
    }

    /// The sockets of runs that ended without removing theirs (kill -9) go at the next start; a live run's stays, and
    /// so does anything else in the folder.
    #[cfg(unix)]
    #[test]
    fn sockets_of_ended_runs_are_swept() {
        let dir = std::env::temp_dir().join(format!("nxrs_ctl_sweep_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["nxrs_ctl_100", "nxrs_ctl_200", "nxrs_ctl_x", "other_300"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let gone = super::sweep_stale(&dir, |pid| pid == 100);
        assert_eq!(gone, ["nxrs_ctl_200"]);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["nxrs_ctl_100", "nxrs_ctl_x", "other_300"]);
        assert!(super::process_alive(std::process::id() as i32));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
