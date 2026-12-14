//! macOS: processes by `proc_pidpath` (libproc), SIGTERM after the path check, process groups for
//! builds. There is no `/proc`; `proc_listpids` enumerates the pids and `proc_pidpath` gives each
//! executable's full path, so the same full-path rule as Windows and Linux applies.

use crate::model::game::Game;
use crate::model::path_text as paths;
use std::collections::BTreeMap;
use std::process::Command;

/// `PROC_ALL_PIDS` from `<libproc.h>`: libc exposes the calls, not this constant.
const PROC_ALL_PIDS: u32 = 1;

pub fn process_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buffer` is live and writable for exactly the length passed; `pid` is only an integer,
    // and libproc answers a negative result for a pid that is not ours to read.
    let read = unsafe {
        libc::proc_pidpath(
            pid as libc::c_int,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if read <= 0 {
        return String::new();
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(read as usize);
    paths::clean(&String::from_utf8_lossy(&buffer[..end]))
}

/// Every pid on the system, growing the buffer until `proc_listpids` stops filling it.
fn pids() -> Vec<u32> {
    let mut size = 4096usize;
    loop {
        let mut buffer = vec![0u8; size];
        // SAFETY: a writable buffer of `size` bytes; PROC_ALL_PIDS asks for every process.
        let read = unsafe {
            libc::proc_listpids(
                PROC_ALL_PIDS,
                0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as libc::c_int,
            )
        };
        if read <= 0 {
            return Vec::new();
        }
        let read = read as usize;
        if read >= size {
            size = size.saturating_mul(2);
            continue;
        }
        let width = std::mem::size_of::<libc::pid_t>();
        return buffer[..read]
            .chunks_exact(width)
            .map(|chunk| {
                let mut bytes = [0u8; std::mem::size_of::<libc::pid_t>()];
                bytes.copy_from_slice(chunk);
                libc::pid_t::from_ne_bytes(bytes) as u32
            })
            .filter(|pid| *pid != 0)
            .collect();
    }
}

fn successor(path: &str, primary: &str) -> bool {
    let dir = paths::parent(primary);
    let base = paths::file_name(primary);
    let name = paths::file_name(path);
    let Some(index) = name.strip_prefix(&format!("{base}_p")) else {
        return false;
    };
    if !index
        .parse::<u8>()
        .is_ok_and(|n| n > 0 && n.to_string() == index)
    {
        return false;
    }
    let nested = paths::join(&dir, &format!("{name}.app/Contents/MacOS/{name}"));
    paths::same_path(path, &nested)
        || (paths::same_path(path, &paths::join(&dir, &name))
            && paths::file_name(&dir) == crate::constants::engine::BUNDLE_MACOS_DIR)
}

pub fn find_running_games(games: &[Game]) -> BTreeMap<String, u32> {
    let mut result = BTreeMap::new();
    if games.is_empty() {
        return result;
    }
    let mut candidates = Vec::new();
    for pid in pids() {
        let path = process_path(pid);
        if path.is_empty() {
            continue;
        }
        for g in games {
            // the bundle loader, or the flat loader of a build made before the bundle layout
            let runs = paths::same_path(&path, &g.executable())
                || (g.nxrs() && successor(&path, &g.executable()))
                || paths::same_path(&path, &g.flat_executable());
            if runs {
                candidates.push((&g.id, pid, path.clone()));
            }
        }
    }
    // During fork/exec a helper can briefly report its parent's path. Keep
    // the other matches until the scan ends and the chosen PID still matches.
    for (id, pid, path) in candidates {
        if !result.contains_key(id) && paths::same_path(&path, &process_path(pid)) {
            result.insert(id.clone(), pid);
        }
    }
    result
}

pub fn request_close(pid: u32, executable: &str) -> bool {
    if pid == 0 {
        return false;
    }
    let path = process_path(pid);
    if path.is_empty() || !(paths::same_path(&path, executable) || successor(&path, executable)) {
        return false;
    }
    // SAFETY: `kill` on a pid whose executable was just re-checked; SIGTERM asks it to end.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) == 0 }
}

pub fn process_group(id: u32) -> Option<i32> {
    if id == 0 || id > i32::MAX as u32 {
        return None;
    }
    // SAFETY: getpgid takes only a numeric process identifier.
    let group = unsafe { libc::getpgid(id as i32) };
    (group > 0).then_some(group)
}

/// The primary and its ExecuteProgram child share a process group. Between
/// polls the leader may already be gone, or both may still be present. Never
/// signal the group: recheck each loader's full path immediately before Stop.
pub fn close_programs(pid: u32, executable: &str, group: i32) -> bool {
    if group <= 0 || process_group(pid).is_some_and(|current| current != group) {
        return false;
    }
    let mut asked = request_close(pid, executable);
    if !asked && !process_path(pid).is_empty() {
        return false;
    }
    for candidate in pids() {
        if candidate != pid && process_group(candidate) == Some(group) {
            asked |= request_close(candidate, executable);
        }
    }
    asked
}

pub fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

pub fn prepare_tree(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

pub struct Tree {
    pgid: i32,
}
impl Tree {
    pub fn adopt(child: &std::process::Child) -> Tree {
        Tree {
            pgid: child.id() as i32,
        }
    }
    pub fn terminate(&self, grace: std::time::Duration) {
        let pgid = self.pgid;
        if pgid <= 0 {
            return;
        }
        // SAFETY: a process group this launcher created; a negative pid signals the whole group.
        unsafe {
            libc::kill(-pgid, libc::SIGTERM);
        }
        std::thread::spawn(move || {
            std::thread::sleep(grace);
            // SAFETY: the same process group, given SIGKILL after the grace period.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        });
    }
}
