//! The guest's memory in files (docs/47 A3 and P11, after nxnative's `DM_GUEST_FILE`, `dm/host/hle_svc.c`).
//!
//! iOS ends an app whose footprint passes its limit, and the footprint charges every anonymous page the game has
//! touched, in memory or compressed. Pages of a file mapped shared are not in it: they take the same memory while
//! they stay in it, and the kernel can write them to the file when it needs the room, which it cannot do with an
//! iPhone app's anonymous pages. So the 32-bit guest window (`a32::space`) can be sparse files, unlinked at once,
//! mapped shared over the reservation at the same addresses. A page never written reads 0; protection changes,
//! the fault handler and the GPU's no-copy buffers work on them as on anonymous pages.
//!
//! The cost is disk: the files take up to what the game has touched and the kernel writes them back as it does any
//! file. So a game that fits stays anonymous: on iOS the files are on when the guest's memory and what the engine
//! needs beside it do not fit the room to the memory limit at start (`wanted`); on macOS, which can swap, only when
//! asked. Switches (a device: `Documents/env.txt`):
//!
//! - `NXRS_GUEST_FILE=1` forces them on, `0` off.
//! - `NXRS_GUEST_FILE_CHUNK=<size>` each file's size (default 1G, at least 64M, raised to keep to `MAX_FILES`):
//!   the stall at the system's periodic flush grows with a file's size (nxnative's measurements).
//! - `NXRS_GUEST_FILE_MIN_FREE=<size>` the free space on the files' disk under which the game is stopped (default
//!   2G; 0 never): a full disk leaves the kernel no room to write the guest's pages out, and every other write of
//!   the app fails.
//! - `NXRS_GUEST_FILE_PUNCH=0` keeps the disk blocks of what the game gives back (only no access, as anonymous).
//! - `NXRS_GUEST_FILE_DIR=<folder>` where the files are made (default: the user's temporary folder, an app's `tmp`).
//!
//! Any failure leaves the guest anonymous, with a red line: a file that cannot be made, unlinked, given protection
//! class C on iOS (in a class that closes when the device locks, its pages could not be read or written out while
//! it is locked), sized or mapped, or a disk with less free space than the minimum. A file is unlinked before it
//! is sized, so one left behind holds nothing.
//!
//! What the game gives back (`decommit`) goes no-access and its blocks are punched out of the files, so it reads 0
//! when it is committed again. A page the GPU still holds wired keeps its bytes through a punch, so a punched page
//! is checked at its next commit and zeroed if it does not read 0 (`committed`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// The most files one guest window is cut into.
pub const MAX_FILES: u64 = 1024;
/// A file's size unless `NXRS_GUEST_FILE_CHUNK` says another.
pub const CHUNK: u64 = 1 << 30;
/// The smallest chunk.
pub const CHUNK_MIN: u64 = 64 << 20;
/// The free space on the files' disk under which the game is stopped, unless `NXRS_GUEST_FILE_MIN_FREE` says another.
pub const MIN_FREE: u64 = 2 << 30;
/// What the engine needs of the footprint beside the guest's memory: the GPU's textures and buffers and the
/// engine's own heap. Measured for New Super Mario Bros. U Deluxe in a course with a device's configuration on a
/// Mac (docs/waves/IOS-IPA.md §8j): about 1.2 GB of graphics memory and 0.5 GB of heap.
pub const ENGINE_OWN: u64 = 3 << 29;
/// The exit code of a game stopped because its files' disk is nearly full.
pub const EXIT_DISK: i32 = 87;
/// The host page the files are punched and counted in.
const HOST_PAGE: u64 = 0x4000;

/// Whether the guest goes in files: the switch when it is set; otherwise when the guest's memory (`pool`) and the
/// engine's own do not fit the room to the memory limit. `room` 0: no limit is known (macOS), so only when asked.
///
/// nxnative's rule is `pool > room`: its host draws with Metal directly and keeps little beside the guest. This
/// engine's own share is larger (`ENGINE_OWN`), so it is counted too.
pub fn wanted(switch: Option<&str>, pool: u64, room: u64) -> bool {
    match switch.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.parse::<i64>().is_ok_and(|v| v > 0),
        None => room != 0 && pool.saturating_add(ENGINE_OWN) > room,
    }
}

/// A size switch: bytes (decimal or 0x hex), or whole K / M / G. At least `min`, in whole units of `align`.
pub fn parse_size(name: &str, s: &str, min: u64, align: u64) -> Result<u64, String> {
    let bad = || {
        format!(
            "{name}={s}: at least {} MB, in whole {} KB units (bytes, or whole K / M / G)",
            min >> 20,
            align >> 10
        )
    };
    let t = s.trim();
    let (digits, shift) = match t.chars().last() {
        Some('G' | 'g') => (&t[..t.len() - 1], 30),
        Some('M' | 'm') => (&t[..t.len() - 1], 20),
        Some('K' | 'k') => (&t[..t.len() - 1], 10),
        _ => (t, 0),
    };
    let v = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16),
        None => digits.parse::<u64>(),
    }
    .map_err(|_| bad())?;
    let v = v.checked_shl(shift).filter(|b| b >> shift == v).ok_or_else(bad)?;
    if v < min || (align != 0 && v % align != 0) {
        return Err(bad());
    }
    Ok(v)
}

/// The files a window of `size` bytes is cut into: each file's size and how many (the last holds the rest). A
/// chunk that would make more than `MAX_FILES` is raised to a whole megabyte that does not.
pub fn chunks(size: u64, chunk: u64) -> (u64, u64) {
    let mut chunk = chunk.max(1 << 20);
    if size.div_ceil(chunk) > MAX_FILES {
        chunk = (size.div_ceil(MAX_FILES) + 0xfffff) & !0xfffff;
    }
    (chunk, size.div_ceil(chunk).max(1))
}

/// The pieces of the window's [off, off+len) by file: (file, offset in it, length).
pub fn pieces(off: u64, len: u64, chunk: u64) -> Vec<(usize, u64, u64)> {
    let (mut at, end, mut v) = (off, off + len, Vec::new());
    while at < end {
        let (k, inside) = (at / chunk, at % chunk);
        let n = (end - at).min(chunk - inside);
        v.push((k as usize, inside, n));
        at += n;
    }
    v
}

/// The whole host pages inside [a, a+n): what a punch may take (a page shared with a neighbour keeps its bytes).
pub fn whole_pages(a: u64, n: u64) -> Option<(u64, u64)> {
    let (lo, hi) = ((a + HOST_PAGE - 1) & !(HOST_PAGE - 1), (a + n) & !(HOST_PAGE - 1));
    (hi > lo).then_some((lo, hi))
}

/// The window in files.
struct Files {
    base: u64,
    size: u64,
    chunk: u64,
    fds: Vec<i32>,
    punch: bool,
    min_free: u64,
    dir: String,
    /// Bytes given back as holes.
    punched: AtomicU64,
    /// One bit per host page: punched since its last commit.
    marks: Vec<AtomicU64>,
}

static FILES: OnceLock<Files> = OnceLock::new();

/// Whether the guest window is in files.
pub fn on() -> bool {
    FILES.get().is_some()
}

/// File-backed A64 pages have no A32 offset to distinguish them from anonymous memory.
pub fn contains(addr: u64, n: u64) -> bool {
    FILES.get().is_some_and(|f| addr >= f.base && addr.saturating_add(n) <= f.base + f.size)
}

#[repr(C)]
struct PunchHole {
    flags: u32,
    reserved: u32,
    offset: i64,
    length: i64,
}

const F_PUNCHHOLE: i32 = 99;
#[cfg(target_os = "ios")]
const F_GETPROTECTIONCLASS: i32 = 63;
#[cfg(target_os = "ios")]
const F_SETPROTECTIONCLASS: i32 = 64;
const CS_DARWIN_USER_TEMP_DIR: i32 = 65537;
const MINCORE_MODIFIED: u8 = 0x4;
const RUSAGE_INFO_V4: i32 = 4;

extern "C" {
    fn confstr(name: i32, buf: *mut libc::c_char, len: usize) -> usize;
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    #[cfg(target_os = "ios")]
    fn open_dprotected_np(path: *const libc::c_char, flags: i32, class: i32, dpflags: i32, ...) -> i32;
    fn os_proc_available_memory() -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFURLVolumeAvailableCapacityForImportantUsageKey: *const core::ffi::c_void;
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: *const core::ffi::c_void,
        buf: *const u8,
        len: isize,
        is_dir: u8,
    ) -> *const core::ffi::c_void;
    fn CFURLCopyResourcePropertyForKey(
        url: *const core::ffi::c_void,
        key: *const core::ffi::c_void,
        value: *mut *const core::ffi::c_void,
        error: *mut *const core::ffi::c_void,
    ) -> u8;
    fn CFGetTypeID(v: *const core::ffi::c_void) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(n: *const core::ffi::c_void, kind: isize, out: *mut i64) -> u8;
    fn CFRelease(v: *const core::ffi::c_void);
}

/// The room to the app's memory limit in bytes (`os_proc_available_memory`); 0 on macOS, which has none.
pub fn room() -> u64 {
    if cfg!(target_os = "ios") {
        // SAFETY: a plain query of this process's own limit
        unsafe { os_proc_available_memory() as u64 }
    } else {
        0
    }
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// The free space on the disk of `dir` with what the system can purge on demand (caches, offloadable data): the
/// figure an app is meant to check before writing what the user asked for. `f_bavail` leaves that space out.
fn free_important(dir: &str) -> Option<u64> {
    // SAFETY: CoreFoundation calls on values made here and released here; a new URL each time (one caches the
    // values it gave)
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(core::ptr::null(), dir.as_ptr(), dir.len() as isize, 1);
        if url.is_null() {
            return None;
        }
        let mut v: *const core::ffi::c_void = core::ptr::null();
        let mut out = None;
        if CFURLCopyResourcePropertyForKey(
            url,
            kCFURLVolumeAvailableCapacityForImportantUsageKey,
            &mut v,
            core::ptr::null_mut(),
        ) != 0
            && !v.is_null()
        {
            let mut x = 0i64;
            // kCFNumberSInt64Type = 4
            if CFGetTypeID(v) == CFNumberGetTypeID() && CFNumberGetValue(v, 4, &mut x) != 0 && x >= 0 {
                out = Some(x as u64);
            }
            CFRelease(v);
        }
        CFRelease(url);
        out
    }
}

/// The free space `statfs` gives for an open file's disk, and the file system's name.
fn free_of(fd: i32) -> Option<(u64, String, bool)> {
    // SAFETY: fstatfs fills `fs`
    unsafe {
        let mut fs: libc::statfs = core::mem::zeroed();
        if libc::fstatfs(fd, &mut fs) != 0 {
            return None;
        }
        let name = std::ffi::CStr::from_ptr(fs.f_fstypename.as_ptr())
            .to_string_lossy()
            .into_owned();
        Some((
            fs.f_bavail as u64 * fs.f_bsize as u64,
            name,
            fs.f_flags & libc::MNT_LOCAL as u32 != 0,
        ))
    }
}

/// A new file of this process's own, never a link's target: one a dead process with the same number left is replaced.
fn open_new(path: &std::ffi::CStr) -> i32 {
    let fl = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    for again in [false, true] {
        // SAFETY: a plain open of a path of ours
        let fd = unsafe {
            // Protection class C, whose key stays from the first unlock until the device restarts; also the class
            // an app's files get by default, hence the plain open after it
            #[cfg(target_os = "ios")]
            let fd = {
                let fd = open_dprotected_np(path.as_ptr(), fl, 3, 0, 0o600 as libc::c_uint);
                if fd < 0 && errno() != libc::EEXIST {
                    libc::open(path.as_ptr(), fl, 0o600 as libc::c_uint)
                } else {
                    fd
                }
            };
            #[cfg(not(target_os = "ios"))]
            let fd = libc::open(path.as_ptr(), fl, 0o600 as libc::c_uint);
            fd
        };
        if fd >= 0 || errno() != libc::EEXIST || again {
            return fd;
        }
        // SAFETY: the stale file of a dead process with our number
        unsafe { libc::unlink(path.as_ptr()) };
    }
    -1
}

/// Class C or D, setting C while the file is empty when it has another one.
#[cfg(target_os = "ios")]
fn class_ok(fd: i32) -> Result<(), String> {
    // SAFETY: fcntl on a file of ours
    unsafe {
        let was = libc::fcntl(fd, F_GETPROTECTIONCLASS);
        let (mut cls, mut err) = (was, 0);
        if cls != 3 && cls != 4 {
            err = if libc::fcntl(fd, F_SETPROTECTIONCLASS, 3) != 0 { errno() } else { 0 };
            cls = libc::fcntl(fd, F_GETPROTECTIONCLASS);
        }
        if cls == 3 || cls == 4 {
            Ok(())
        } else {
            Err(format!("protection class {was}, not C (3) or D (4), and {cls} after setting C (errno {err})"))
        }
    }
}
#[cfg(not(target_os = "ios"))]
fn class_ok(_fd: i32) -> Result<(), String> {
    Ok(())
}

/// The window in files of `chunk` bytes: the open files, mapped. On an error every file is closed and the whole
/// window is anonymous and no-access again, as reserved.
pub(crate) fn map_files(base: u64, size: u64, dir: &str, chunk: u64, n: u64, min_free: u64) -> Result<Vec<i32>, String> {
    let mut fds: Vec<i32> = Vec::new();
    let made = (|| {
        let sep = if dir.ends_with('/') { "" } else { "/" };
        for k in 0..n {
            let path = format!("{dir}{sep}guest-{}-{k}.mem", std::process::id());
            let c = std::ffi::CString::new(path.clone()).map_err(|_| format!("a bad path {path}"))?;
            let fd = open_new(&c);
            if fd < 0 {
                return Err(format!("cannot create {path}, errno {}", errno()));
            }
            fds.push(fd);
            // SAFETY: the file made above
            if unsafe { libc::unlink(c.as_ptr()) } != 0 {
                return Err(format!("cannot unlink {path}, errno {}", errno()));
            }
            class_ok(fd)?;
        }
        let (avail, _, _) =
            free_of(fds[0]).ok_or_else(|| format!("cannot read their disk's free space, errno {}", errno()))?;
        // under the minimum the watch would stop the game at once; macOS, which can swap instead, asks for 8 GB more
        let want = min_free + if cfg!(target_os = "ios") { 0 } else { 8 << 30 };
        if min_free != 0 && avail < want {
            let imp = free_important(dir).unwrap_or(0);
            if imp < want || avail < min_free / 2 {
                return Err(format!(
                    "{:.1} GB free on their disk ({:.1} with what the system can purge), under {:.1}",
                    gb(avail),
                    gb(imp),
                    gb(want)
                ));
            }
        }
        for (k, &fd) in fds.iter().enumerate() {
            let k = k as u64;
            let sz = if k == n - 1 { size - k * chunk } else { chunk };
            let at = base + k * chunk;
            // SAFETY: a file of ours, sized and mapped over our own reservation at the same address
            unsafe {
                if libc::ftruncate(fd, sz as i64) != 0 {
                    return Err(format!("cannot size file {k} to {:.2} GB, errno {}", gb(sz), errno()));
                }
                let p = libc::mmap(
                    at as *mut _,
                    sz as usize,
                    libc::PROT_NONE,
                    libc::MAP_SHARED | libc::MAP_FIXED,
                    fd,
                    0,
                );
                if p as u64 != at {
                    return Err(format!("cannot map file {k}, errno {}", errno()));
                }
            }
        }
        Ok(())
    })();
    match made {
        Ok(()) => Ok(fds),
        Err(e) => {
            // SAFETY: the files made above; then the reservation again over whatever the maps left there
            unsafe {
                for fd in fds {
                    libc::close(fd);
                }
                let p = libc::mmap(
                    base as *mut _,
                    size as usize,
                    libc::PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED,
                    -1,
                    0,
                );
                if p as u64 != base {
                    crate::rt::fatal(&format!(
                        "guest memory: the window could not be reserved again after {e} (errno {})",
                        errno()
                    ));
                }
            }
            Err(e)
        }
    }
}

fn gb(v: u64) -> f64 {
    v as f64 / (1u64 << 30) as f64
}

/// Decides whether the guest window [base, base+size), reserved and still untouched, goes in files, and puts it
/// there. `pool`: the most the guest may touch. Says what it did in one line; true when the window is in files.
pub fn init(base: u64, size: u64, pool: u64) -> bool {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let switch = env("NXRS_GUEST_FILE");
    let room = room();
    let want = wanted(switch.as_deref(), pool, room);
    if cfg!(target_os = "ios") || switch.is_some() {
        eprintln!(
            "[mem] guest memory: the guest may touch {:.2} GB, the engine's own is counted as {:.2} GB, room to the \
             memory limit {:.2} GB, NXRS_GUEST_FILE {}: {}",
            gb(pool),
            gb(ENGINE_OWN),
            gb(room),
            switch.as_deref().unwrap_or("unset"),
            if want { "in files" } else { "anonymous" }
        );
    }
    if !want {
        return false;
    }
    let anonymous = |why: String| {
        eprintln!("[RED] [mem] guest memory: anonymous (NXRS_GUEST_FILE: {why})");
        false
    };
    let size_of = |k: &str, default: u64, min: u64| match env(k) {
        Some(v) => parse_size(k, &v, min, 1 << 20),
        None => Ok(default),
    };
    let min_free = match size_of("NXRS_GUEST_FILE_MIN_FREE", MIN_FREE, 0) {
        Ok(v) => v,
        Err(e) => return anonymous(e),
    };
    let chunk = match size_of("NXRS_GUEST_FILE_CHUNK", CHUNK, CHUNK_MIN) {
        Ok(v) => v,
        Err(e) => return anonymous(e),
    };
    let (chunk, n) = chunks(size, chunk);
    let dir = match env("NXRS_GUEST_FILE_DIR") {
        Some(d) => d,
        None => {
            let mut buf = [0 as libc::c_char; 1024];
            // SAFETY: confstr writes at most the buffer's length, with its NUL
            let got = unsafe { confstr(CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len()) };
            if got == 0 || got > buf.len() {
                return anonymous(format!("no temporary folder, errno {}", errno()));
            }
            // SAFETY: NUL-terminated by confstr
            unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        }
    };
    let fds = match map_files(base, size, &dir, chunk, n, min_free) {
        Ok(f) => f,
        Err(e) => return anonymous(e),
    };
    let punch = env("NXRS_GUEST_FILE_PUNCH").is_none_or(|v| v.trim().parse::<i64>().is_ok_and(|v| v > 0));
    let (avail, fsname, local) = free_of(fds[0]).unwrap_or((0, String::new(), false));
    let imp = free_important(&dir).unwrap_or(0);
    eprintln!(
        "[mem] guest memory: {n} files of {:.2} GB in {dir} (unlinked, sparse, shared), {:.2} GB in all, on the \
         {fsname} volume, {:.1} GB free on it ({:.1} with what the system can purge); holes punched where the game \
         gives memory back: {}",
        gb(chunk),
        gb(size),
        gb(avail),
        gb(imp),
        if punch { "on" } else { "off (NXRS_GUEST_FILE_PUNCH=0)" }
    );
    // the files take up to what the game touches, at most about its pool while what it gives back is punched out
    if min_free != 0 && avail.max(imp) < pool + min_free {
        eprintln!(
            "[RED] [mem] guest file: the files may take up to {:.1} GB, and {:.1} GB is free: the game is stopped if \
             under {:.1} GB is left",
            gb(pool),
            gb(avail.max(imp)),
            gb(min_free)
        );
    }
    if fsname != "apfs" || !local {
        eprintln!("[RED] [mem] guest file: not on a local APFS volume, where it may not be sparse, or be slow");
    }
    let words = (size / HOST_PAGE).div_ceil(64) as usize;
    let files = Files {
        base,
        size,
        chunk,
        fds,
        punch,
        min_free,
        dir,
        punched: AtomicU64::new(0),
        marks: (0..words).map(|_| AtomicU64::new(0)).collect(),
    };
    if FILES.set(files).is_err() {
        return true;
    }
    if let Err(e) = std::thread::Builder::new().name("guest file".into()).spawn(watch) {
        eprintln!(
            "[RED] [mem] guest file: no thread to watch it ({e}): no 10-s line, and nothing stops the game when its \
             disk fills"
        );
    }
    true
}

/// Told after host range [addr, addr+n) of the guest went no-access (`decommit`): the files' blocks under its
/// whole host pages go back to the disk. Over a mapped range `F_PUNCHHOLE` also drops the pages, written out or
/// still dirty, and they read 0 again.
pub fn decommitted(addr: u64, n: u64) {
    let Some(f) = FILES.get() else { return };
    if addr < f.base || addr + n > f.base + f.size {
        return;
    }
    let Some((lo, hi)) = whole_pages(addr, n) else { return };
    // An A64 page must also read zero on reuse when disk reclamation is disabled.
    if !f.punch {
        if crate::a32::BACKING.load(Ordering::Relaxed) == 0 {
            mark_released(f, lo, hi);
        }
        return;
    }
    for (k, inside, len) in pieces(lo - f.base, hi - lo, f.chunk) {
        let ph = PunchHole { flags: 0, reserved: 0, offset: inside as i64, length: len as i64 };
        // SAFETY: fcntl on a file of ours with its argument structure
        if unsafe { libc::fcntl(f.fds[k], F_PUNCHHOLE, &ph) } == 0 {
            f.punched.fetch_add(len, Ordering::Relaxed);
        } else {
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Ordering::Relaxed) < 4 {
                crate::rt::log(&format!(
                    "[RED] [mem] guest file: F_PUNCHHOLE file {k} +{inside:#x}+{len:#x} failed (errno {}): the range \
                     keeps its disk blocks",
                    errno()
                ));
            }
        }
    }
    mark_released(f, lo, hi);
}

fn mark_released(f: &Files, lo: u64, hi: u64) {
    for p in (lo - f.base) / HOST_PAGE..(hi - f.base) / HOST_PAGE {
        f.marks[(p / 64) as usize].fetch_or(1 << (p % 64), Ordering::Relaxed);
    }
}

/// Told after host range [addr, addr+n) of the guest became read-write (`commit`): a page punched since its last
/// commit must read 0, and one the GPU held wired through the punch may not, so each is looked at and zeroed if
/// it does not. A page that reads 0 is left untouched (it takes no block).
pub fn committed(addr: u64, n: u64) {
    let Some(f) = FILES.get() else { return };
    if addr < f.base || addr + n > f.base + f.size {
        return;
    }
    let (lo, hi) = ((addr - f.base) / HOST_PAGE, (addr + n - f.base).div_ceil(HOST_PAGE));
    for p in lo..hi {
        let (w, bit) = ((p / 64) as usize, 1u64 << (p % 64));
        if f.marks[w].load(Ordering::Relaxed) & bit == 0 {
            continue;
        }
        f.marks[w].fetch_and(!bit, Ordering::Relaxed);
        let at = (f.base + p * HOST_PAGE) as *mut u64;
        // SAFETY: a whole host page of the window that the commit just made read-write
        unsafe {
            let words = core::slice::from_raw_parts_mut(at, (HOST_PAGE / 8) as usize);
            if words.iter().any(|w| *w != 0) {
                words.fill(0);
            }
        }
    }
}

/// What the files' dirty pages may still take on disk: the bytes of the window's pages in memory that are modified.
fn dirty(f: &Files, vec: &mut [u8]) -> Option<u64> {
    // SAFETY: mincore writes one byte per host page of the range into `vec`, which holds that many
    let r = unsafe { libc::mincore(f.base as *mut _, f.size as usize, vec.as_mut_ptr() as *mut _) };
    (r == 0).then(|| vec.iter().filter(|b| **b & MINCORE_MODIFIED != 0).count() as u64 * HOST_PAGE)
}

/// Every second the room left on the files' disk: its free space less what the files' dirty pages may take when
/// the kernel writes them out. Under the minimum the game is stopped (`EXIT_DISK`), before a full disk leaves the
/// kernel no room to write the guest's pages out. The room counts `f_bavail` first; only when that is short does
/// it ask for the free space with what the system can purge (at most every 10 s), and goes on on that while
/// `f_bavail`'s own room stays above half the minimum. Every 10th second one line, red with under a gigabyte to
/// the minimum: what the disk cost so far and the footprint's parts.
fn watch() {
    let Some(f) = FILES.get() else { return };
    let mut vec = vec![0u8; (f.size / HOST_PAGE) as usize + 1];
    let (mut imp, mut imp_at, mut need, mut count_ms, mut purge_told) = (None, 0u64, 0u64, 0.0f64, false);
    for sec in 1u64.. {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if sec % 10 == 1 {
            let t0 = std::time::Instant::now();
            need = dirty(f, &mut vec).unwrap_or(0);
            count_ms = t0.elapsed().as_secs_f64() * 1e3;
        }
        let free = free_of(f.fds[0]).map(|(a, _, _)| a);
        if let Some(avail) = free {
            let room = avail.saturating_sub(need);
            if f.min_free != 0 && room < f.min_free {
                if imp.is_none() || sec - imp_at >= 10 {
                    imp = free_important(&f.dir);
                    imp_at = sec;
                }
                let with_purge = imp.unwrap_or(0);
                if room < f.min_free / 2 || with_purge.saturating_sub(need) < f.min_free {
                    crate::rt::log(&format!(
                        "[RED] [mem] guest file: {:.1} GB free on its disk ({:.1} with what the system can purge), \
                         {:.1} GB of it still to be taken by dirty pages: under {:.1} GB left, stopping the game",
                        gb(avail),
                        gb(with_purge),
                        gb(need),
                        gb(f.min_free)
                    ));
                    crate::process::exit(EXIT_DISK);
                }
                if !purge_told {
                    purge_told = true;
                    crate::rt::log(&format!(
                        "[mem] guest file: {:.1} GB free on its disk, less {:.1} GB for dirty pages, is under {:.1} \
                         GB, but {:.1} GB with what the system can purge: going on (stopping under {:.1} GB free)",
                        gb(avail),
                        gb(need),
                        gb(f.min_free),
                        gb(with_purge),
                        gb(f.min_free / 2)
                    ));
                }
            }
        }
        if sec % 10 != 0 {
            continue;
        }
        if sec - imp_at >= 10 {
            imp = free_important(&f.dir);
            imp_at = sec;
        }
        let held: u64 = f
            .fds
            .iter()
            .map(|&fd| {
                // SAFETY: fstat fills `st`
                unsafe {
                    let mut st: libc::stat = core::mem::zeroed();
                    if libc::fstat(fd, &mut st) == 0 {
                        st.st_blocks as u64 * 512
                    } else {
                        0
                    }
                }
            })
            .sum();
        // rusage_info_v4: a 16-byte id, then 64-bit counters: page-ins the 5th, bytes read the 17th, logical
        // writes the 28th
        let mut ru = [0u64; 40];
        // SAFETY: the buffer is larger than rusage_info_v4
        let ru_ok = unsafe { proc_pid_rusage(std::process::id() as i32, RUSAGE_INFO_V4, ru.as_mut_ptr()) } == 0;
        let fp = crate::sys::footprint().unwrap_or_default();
        let (avail, with_purge) = (free.unwrap_or(0), imp.unwrap_or(0));
        let red = f.min_free != 0
            && free.is_some()
            && avail.max(with_purge).saturating_sub(need) < f.min_free + (1 << 30);
        crate::rt::log(&format!(
            "{}[mem] guest file: {:.2} GB allocated on disk, {:.2} GB dirty in memory ({count_ms:.0} ms to count, \
             every 10 s), {:.2} GB given back as holes; process read {:.2} GB, {} page-ins, logical writes {:.2} GB; \
             footprint {:.2} GB (anonymous in memory {:.2}, compressed {:.2}, peak so far {:.2}), file pages mapped \
             {:.2} GB; {:.1} GB free on its disk ({:.1} with what the system can purge)",
            if red { "[RED] " } else { "" },
            gb(held),
            gb(need),
            gb(f.punched.load(Ordering::Relaxed)),
            if ru_ok { gb(ru[18]) } else { -1.0 },
            if ru_ok { ru[6] } else { 0 },
            if ru_ok { gb(ru[29]) } else { -1.0 },
            gb(fp.footprint),
            gb(fp.internal),
            gb(fp.compressed),
            gb(fp.peak),
            gb(fp.external),
            gb(avail),
            gb(with_purge)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_decides_and_without_it_the_room_does() {
        let g = 1u64 << 30;
        // the switch, whatever the room
        assert!(wanted(Some("1"), g, 0));
        assert!(wanted(Some("1"), g, 100 * g));
        assert!(!wanted(Some("0"), 3 * g, g));
        assert!(!wanted(Some("no"), 3 * g, g));
        // no limit known (macOS): only when asked
        assert!(!wanted(None, 3 * g, 0));
        assert!(!wanted(Some(" "), 3 * g, 0));
        // the iPad of the first runs: 2.06 GB of guest, 2.78 GB of room: the engine's own does not fit beside it
        assert!(wanted(None, 0x83e0_0000, 2844 << 20));
        // a device with room for both stays anonymous
        assert!(!wanted(None, 0x83e0_0000, 0x83e0_0000 + ENGINE_OWN));
        assert!(wanted(None, 0x83e0_0000, 0x83e0_0000 + ENGINE_OWN - 1));
    }

    #[test]
    fn sizes_are_bytes_or_whole_k_m_g_within_their_bounds() {
        let m = 1u64 << 20;
        assert_eq!(parse_size("X", "1G", 64 * m, m), Ok(1 << 30));
        assert_eq!(parse_size("X", "512m", 64 * m, m), Ok(512 * m));
        assert_eq!(parse_size("X", "0x4000000", 64 * m, m), Ok(64 * m));
        assert_eq!(parse_size("X", "65536K", 64 * m, m), Ok(64 * m));
        assert_eq!(parse_size("X", "0", 0, m), Ok(0));
        for bad in ["63M", "1.5G", "G", "", "12x", "99999999999999G", "67108865"] {
            let e = parse_size("NXRS_GUEST_FILE_CHUNK", bad, 64 * m, m).unwrap_err();
            assert!(e.starts_with(&format!("NXRS_GUEST_FILE_CHUNK={bad}: at least 64 MB")), "{e}");
        }
    }

    #[test]
    fn a_window_is_cut_into_files_and_a_range_into_their_pieces() {
        let g = 1u64 << 30;
        assert_eq!(chunks(4 * g, g), (g, 4));
        assert_eq!(chunks(4 * g + 1, g), (g, 5));
        assert_eq!(chunks(g, 4 * g), (4 * g, 1));
        // never more than MAX_FILES: the chunk is raised to a whole megabyte
        let (c, n) = chunks(4096 * g, g);
        assert!(n <= MAX_FILES && c % (1 << 20) == 0 && c * n >= 4096 * g, "{c} {n}");
        assert_eq!(pieces(0, g, g), vec![(0, 0, g)]);
        assert_eq!(pieces(g - 0x4000, 0x8000, g), vec![(0, g - 0x4000, 0x4000), (1, 0, 0x4000)]);
        assert_eq!(pieces(3 * g + 0x4000, 0x4000, g), vec![(3, 0x4000, 0x4000)]);
        assert_eq!(pieces(5, 0, g), vec![]);
    }

    #[test]
    fn a_punch_takes_only_whole_host_pages() {
        assert_eq!(whole_pages(0x4000, 0x8000), Some((0x4000, 0xc000)));
        assert_eq!(whole_pages(0x5000, 0x8000), Some((0x8000, 0xc000)));
        assert_eq!(whole_pages(0x5000, 0x6000), None);
        assert_eq!(whole_pages(0x1000, 0x1000), None);
        assert_eq!(whole_pages(0x3000, 0x5000), Some((0x4000, 0x8000)));
    }

    /// The real thing on this machine's disk: a reservation put in files; a written page survives a protection
    /// change; what is given back reads 0 at its next commit and its neighbours keep their bytes; a second
    /// window is refused (one guest), leaving it as reserved.
    #[test]
    fn a_window_in_files_reads_zero_keeps_what_is_written_and_gives_back_what_is_freed() {
        let size = 96u64 << 20;
        let base = crate::sys::reserve_anywhere(size, false).unwrap();
        let dir = std::env::temp_dir();
        let fds = map_files(base, size, dir.to_str().unwrap(), 64 << 20, 2, 0).unwrap();
        assert_eq!(fds.len(), 2);
        // SAFETY: the window mapped above
        unsafe {
            assert_eq!(libc::mprotect(base as *mut _, size as usize, libc::PROT_READ | libc::PROT_WRITE), 0);
            let bytes = core::slice::from_raw_parts_mut(base as *mut u8, size as usize);
            assert!(bytes[..0x10000].iter().all(|b| *b == 0), "a page never written reads 0");
            // across the two files' border and at both ends
            for at in [0usize, (64 << 20) - 1, 64 << 20, size as usize - 1, 0x8000, 0xc000] {
                bytes[at] = 0xa5;
            }
            assert_eq!(libc::mprotect(base as *mut _, size as usize, libc::PROT_NONE), 0);
            assert_eq!(libc::mprotect(base as *mut _, size as usize, libc::PROT_READ | libc::PROT_WRITE), 0);
            assert_eq!(bytes[(64 << 20) - 1], 0xa5);
            assert_eq!(bytes[64 << 20], 0xa5);
            // the page at 0x8000 is given back; its neighbours are not
            let ph = PunchHole { flags: 0, reserved: 0, offset: 0x8000, length: 0x4000 };
            assert_eq!(libc::fcntl(fds[0], F_PUNCHHOLE, &ph), 0, "errno {}", errno());
            assert_eq!(bytes[0x8000], 0, "a punched page reads 0");
            assert_eq!(bytes[0], 0xa5);
            assert_eq!(bytes[0xc000], 0xa5);
            // the files are unlinked: nothing of ours is left in the folder
            let left = std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name().to_string_lossy().starts_with(&format!("guest-{}-", std::process::id())));
            assert!(!left, "the files are unlinked at once");
            for fd in fds {
                libc::close(fd);
            }
        }
        crate::sys::release(base);
    }

    /// A folder that does not exist: the red path. The window is anonymous and usable afterwards.
    #[test]
    fn a_failure_leaves_the_window_anonymous_and_no_access() {
        let size = 64u64 << 20;
        let base = crate::sys::reserve_anywhere(size, false).unwrap();
        let e = map_files(base, size, "/nonexistent-nxrs-guest-file", 64 << 20, 1, 0).unwrap_err();
        assert!(e.starts_with("cannot create /nonexistent-nxrs-guest-file/guest-"), "{e}");
        assert!(!crate::sys::readable(base, 8));
        assert!(crate::sys::commit(base, 0x4000));
        // SAFETY: committed above
        unsafe {
            *(base as *mut u8) = 1;
            assert_eq!(*(base as *const u8), 1);
        }
        crate::sys::release(base);
    }
}
