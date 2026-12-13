//! The pipeline cache on disk, saved incrementally: a cache written only at exit is never written when the process
//! is killed. A saver thread writes it a few seconds after new pipelines stop arriving (`NXGFX_PCACHE_QUIET_MS`,
//! 2000), through a temporary file and an atomic replace, so a crash or a kill at any moment leaves either the
//! previous file or the new one. A file is used only when its header names this device and driver
//! (`pipelineCacheUUID`); it is merged into the live cache when the game's data folder is known.
//!
//! A save and the frame (MKW-2). The driver holds the cache while it writes it out, and every pipeline made with
//! the cache waits for that: Mario Kart World's cache is 500 MB, a save of it took 0.7 s on an idle disk and 4-9 s
//! on a busy one, and a pipeline first used meanwhile held its draw (and the frame) that long, the game's 1-5 s
//! freezes at new places. In an open world new pipelines never stop arriving for long, so the quiet stretch came
//! round every ~10 s: 17 saves, 8.6 GB written, in a three-minute Free Roam run. Two rules:
//!
//! * a pipeline made while a save reads the cache is made without the cache (`shared`: the gate a creation holds
//!   shared and a save holds alone; a creation that cannot have it at once does not wait). It is as valid, only not
//!   in this session's cache: the key file has it, and the next run makes it ahead;
//! * a save waits, after the last one, sixty times what that one took, at least 15 s and at most 120 s
//!   (`min_interval`; `NXGFX_PCACHE_MIN_S` fixes it, 0: no wait, as before): saving is at most a sixtieth of the time
//!   (Mario Kart World: a save every ~47 s instead of every ~10 s).

use super::Gpu;
use ash::vk;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const FILE: &str = "pipeline-cache.bin";

static CREATED: AtomicU64 = AtomicU64::new(0);
static SAVED_AT: AtomicU64 = AtomicU64::new(0);
static LAST_NS: AtomicU64 = AtomicU64::new(0);
static SAVES: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static SAVE_NS: AtomicU64 = AtomicU64::new(0);
static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static LOCK: Mutex<()> = Mutex::new(());
/// When the last save ended (`now_ns`; 0: none yet) and what it took.
static SAVE_END_NS: AtomicU64 = AtomicU64::new(0);
static SAVE_TOOK_NS: AtomicU64 = AtomicU64::new(0);
/// Pipelines made without the cache because a save was reading it.
static UNCACHED: AtomicU64 = AtomicU64::new(0);

/// Held shared by a pipeline's creation with the live cache, alone by a save while the driver reads the cache.
static GATE: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Whether the driver's pipeline cache is used at all (`NXGFX_PCACHE=0` / `=1`; default: everywhere but iOS).
///
/// On iOS it is not. MoltenVK's cache is the generated Metal source of every shader of every pipeline, in memory
/// for as long as the cache lives and again in the file: NSMBU's was 247 MB after one run on an A14 iPad and
/// 419 MB after the second, all of it loaded at the next start into a process whose whole limit is 2.8 GB, which
/// then ran out of memory (the device refused every new 256 MiB block: render targets, pools and textures were
/// not made). And it bought nothing: with the file loaded, that run still spent 26.5 s making 197 pipelines,
/// because the time is Metal's own compile, which Metal caches itself. So no file, and pipelines made without a
/// cache object.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| kept(std::env::var("NXGFX_PCACHE").ok().as_deref(), cfg!(target_os = "ios")))
}

/// `on` from the switch's value and the target.
fn kept(switch: Option<&str>, ios: bool) -> bool {
    match switch.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => !ios,
    }
}

/// For a pipeline's creation: the hold under which it uses the live cache, or None while a save reads the cache (or
/// waits to): the pipeline is then made without the cache instead of waiting for the save. None too where the
/// cache is not used (`on`).
pub fn shared() -> Option<std::sync::RwLockReadGuard<'static, ()>> {
    if !on() {
        return None;
    }
    let hold = GATE.try_read().ok();
    if hold.is_none() {
        UNCACHED.fetch_add(1, Ordering::Relaxed);
    }
    hold
}

/// The least time from one save's end to the next one's start, after a save that took `took`: sixty times that,
/// 15 s to 120 s. `fixed` (`NXGFX_PCACHE_MIN_S`): that many seconds whatever the save took.
fn min_interval(took: std::time::Duration, fixed: Option<u64>) -> std::time::Duration {
    use std::time::Duration;
    match fixed {
        Some(s) => Duration::from_secs(s),
        None => (took * 60).clamp(Duration::from_secs(15), Duration::from_secs(120)),
    }
}

fn fixed_interval() -> Option<u64> {
    static V: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("NXGFX_PCACHE_MIN_S").ok().and_then(|v| v.trim().parse().ok()))
}

/// Whether the saver may save now: no save yet, or the last one ended at least its `min_interval` ago.
fn interval_passed(now_ns: u64, end_ns: u64, took_ns: u64, fixed: Option<u64>) -> bool {
    end_ns == 0
        || now_ns.saturating_sub(end_ns) as u128
            >= min_interval(std::time::Duration::from_nanos(took_ns), fixed).as_nanos()
}

/// Whether `data` is a pipeline cache this device and driver made.
pub fn header_ok(data: &[u8], props: &vk::PhysicalDeviceProperties) -> bool {
    if data.len() < 32 {
        return false;
    }
    let u = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    u(4) == vk::PipelineCacheHeaderVersion::ONE.as_raw() as u32
        && u(8) == props.vendor_id
        && u(12) == props.device_id
        && data[16..32] == props.pipeline_cache_uuid
}

/// The file in `dir` merged into the live cache, and the saver started for it.
pub fn attach(g: &'static Gpu, dir: &Path) {
    let path = dir.join(FILE);
    if !on() {
        // a file an earlier build left is only weight in the caches folder now
        let old = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("bin.tmp"));
        crate::vklog!(
            "pipeline cache: not used and not kept on disk here (NXGFX_PCACHE=1: as elsewhere); pipelines are made without one{}",
            if old > 0 { format!("; the {} MB file of an earlier run is removed", old >> 20) } else { String::new() }
        );
        return;
    }
    let first = PATH.lock().unwrap().replace(path.clone()).is_none();
    let data = std::fs::read(&path).unwrap_or_default();
    let mut loaded = 0;
    if !data.is_empty() {
        if header_ok(&data, &g.d.props) {
            let ci = vk::PipelineCacheCreateInfo::default().initial_data(&data);
            if let Ok(c) = unsafe { g.dev().create_pipeline_cache(&ci, None) } {
                if unsafe { g.dev().merge_pipeline_caches(g.pipes.cache, &[c]) }.is_ok() {
                    loaded = data.len();
                }
                unsafe { g.dev().destroy_pipeline_cache(c, None) };
            }
        } else {
            crate::vklog!(
                "pipeline cache file {} is from another device or driver: started empty",
                path.display()
            );
        }
    }
    let quiet = quiet_ms();
    crate::vklog!("pipeline cache {}: {loaded} bytes loaded; saved incrementally ({quiet} ms after the last new pipeline)", path.display());
    if first {
        std::thread::Builder::new()
            .name("vk pipeline cache".into())
            .spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                let c = CREATED.load(Ordering::Relaxed);
                if c == SAVED_AT.load(Ordering::Relaxed) {
                    continue;
                }
                let now = crate::nvn::device::now_ns();
                if now.saturating_sub(LAST_NS.load(Ordering::Relaxed)) < quiet * 1_000_000 {
                    continue;
                }
                if !interval_passed(
                    now,
                    SAVE_END_NS.load(Ordering::Relaxed),
                    SAVE_TOOK_NS.load(Ordering::Relaxed),
                    fixed_interval(),
                ) {
                    continue;
                }
                save_now(g);
            })
            .ok();
    }
}

fn quiet_ms() -> u64 {
    std::env::var("NXGFX_PCACHE_QUIET_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000)
}

/// `n` new pipelines went into the cache.
pub fn note_created(n: u64) {
    CREATED.fetch_add(n, Ordering::Relaxed);
    LAST_NS.store(crate::nvn::device::now_ns(), Ordering::Relaxed);
}

/// Writes the cache now (temporary file, then an atomic replace). True on success.
pub fn save_now(g: &Gpu) -> bool {
    let t0 = std::time::Instant::now();
    let ok = save_in(g);
    SAVE_TOOK_NS.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    SAVE_END_NS.store(crate::nvn::device::now_ns().max(1), Ordering::Relaxed);
    ok
}

fn save_in(g: &Gpu) -> bool {
    let Some(path) = PATH.lock().unwrap().clone() else {
        return false;
    };
    let t0 = std::time::Instant::now();
    let _l = LOCK.lock().unwrap();
    let c = CREATED.load(Ordering::Relaxed);
    let tmp = path.with_extension("bin.tmp");
    if mapped_on() {
        let f = g.dev().fp_v1_0().get_pipeline_cache_data;
        let (dev, cache) = (g.dev().handle(), g.pipes.cache);
        let r = (|| -> std::io::Result<Option<usize>> {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            // (the gate held alone only while the driver reads the cache: pipelines made meanwhile go without it)
            let n = write_mapped(&tmp, |p, n| {
                let _alone = GATE.write();
                unsafe { f(dev, cache, n, p.cast()) }
            })?;
            if n.is_some() {
                std::fs::rename(&tmp, &path)?;
            }
            Ok(n)
        })();
        match r {
            Ok(Some(n)) => {
                SAVED_AT.store(c, Ordering::Relaxed);
                SAVES.fetch_add(1, Ordering::Relaxed);
                MAPPED_SAVES.fetch_add(1, Ordering::Relaxed);
                BYTES.store(n as u64, Ordering::Relaxed);
                SAVE_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
                crate::vklog!(
                    "pipeline cache saved through a mapped file: {} MB in {:.0} ms (mapped save {}); {} pipelines made without the cache during saves so far; the next save no sooner than {:.0} s from now (NXGFX_PCACHE_MIN_S)",
                    n >> 20,
                    t0.elapsed().as_secs_f64() * 1e3,
                    mapped_saves(),
                    UNCACHED.load(Ordering::Relaxed),
                    min_interval(t0.elapsed(), fixed_interval()).as_secs_f64()
                );
                return true;
            }
            Ok(None) => {
                // the driver gave no data: the next try waits for another quiet stretch
                LAST_NS.store(crate::nvn::device::now_ns(), Ordering::Relaxed);
                return false;
            }
            Err(e) => crate::log::red_once(&format!(
                "pipeline cache {}: the mapped save failed ({e}); saving through a buffer",
                path.display()
            )),
        }
    }
    let Some(data) = cache_data(g) else {
        // the next try waits for another quiet stretch
        LAST_NS.store(crate::nvn::device::now_ns(), Ordering::Relaxed);
        return false;
    };
    let ok = (|| -> std::io::Result<()> {
        use std::io::Write;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &path)
    })()
    .is_ok();
    if ok {
        SAVED_AT.store(c, Ordering::Relaxed);
        SAVES.fetch_add(1, Ordering::Relaxed);
        BYTES.store(data.len() as u64, Ordering::Relaxed);
    } else {
        crate::log::red_once(&format!(
            "pipeline cache {} could not be written",
            path.display()
        ));
    }
    SAVE_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    ok
}

/// The live cache's bytes in a buffer allocated fallibly: the cache is one block of hundreds of MB (Ocarina of Time's
/// 391 MB), and ash's `get_pipeline_cache_data` allocates it with `Vec::with_capacity`, which aborts the process when
/// the allocation fails under memory pressure (OOT-OCC v5: "memory allocation of 391528417 bytes failed"). A save
/// that cannot get its buffer is skipped (the file on disk stays the previous one) and tried again later.
/// `NXGFX_PCACHE_TRY_ALLOC=0`: ash's allocation, as before.
fn cache_data(g: &Gpu) -> Option<Vec<u8>> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // (the gate held alone while the driver reads the cache, as in the mapped save)
    let _alone = GATE.write();
    if !*ON.get_or_init(|| std::env::var("NXGFX_PCACHE_TRY_ALLOC").as_deref() != Ok("0")) {
        return unsafe { g.dev().get_pipeline_cache_data(g.pipes.cache) }.ok();
    }
    let f = g.dev().fp_v1_0().get_pipeline_cache_data;
    let dev = g.dev().handle();
    for _ in 0..4 {
        let mut n = 0usize;
        if unsafe { f(dev, g.pipes.cache, &mut n, std::ptr::null_mut()) } != vk::Result::SUCCESS {
            return None;
        }
        let mut data: Vec<u8> = Vec::new();
        if let Err(e) = try_buffer(&mut data, n) {
            crate::log::red_once(&format!(
                "pipeline cache save skipped: its {n} bytes could not be allocated ({e}); the file keeps the last save"
            ));
            return None;
        }
        let r = unsafe { f(dev, g.pipes.cache, &mut n, data.as_mut_ptr().cast()) };
        match r {
            vk::Result::SUCCESS => {
                // SAFETY: the driver wrote the first `n` bytes (n is at most the capacity it was given)
                unsafe { data.set_len(n.min(data.capacity())) };
                return Some(data);
            }
            vk::Result::INCOMPLETE => continue, // the cache grew between the calls
            _ => return None,
        }
    }
    None
}

/// Saves through a mapped file (docs/38 H-09; `NXGFX_PCACHE_MAPPED=0`: through a buffer as before): the driver writes
/// the cache straight into a view of the pre-sized temporary file, so no cache-sized buffer is charged to the process
/// (OoT's 391 MB raised private bytes at every save, OOT-MEM). Windows only.
fn mapped_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(windows) && *ON.get_or_init(|| std::env::var("NXGFX_PCACHE_MAPPED").as_deref() != Ok("0"))
}

static MAPPED_SAVES: AtomicU64 = AtomicU64::new(0);

/// `get` (vkGetPipelineCacheData's form: a null pointer asks the size into `n`; else it writes up to `n` bytes and
/// sets `n` to what it wrote) written into `tmp` through a mapped view of the file sized first. The file is cut to the
/// bytes written and flushed. `None` when there is nothing to write; a cache that grew between the calls is tried
/// again.
#[cfg(windows)]
fn write_mapped(
    tmp: &Path,
    mut get: impl FnMut(*mut u8, &mut usize) -> vk::Result,
) -> std::io::Result<Option<usize>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FlushViewOfFile, MapViewOfFile, UnmapViewOfFile, FILE_MAP_WRITE,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };
    let err = |m: &str| std::io::Error::other(m.to_string());
    for _ in 0..4 {
        let mut n = 0usize;
        if get(core::ptr::null_mut(), &mut n) != vk::Result::SUCCESS {
            return Err(err("the cache's size could not be read"));
        }
        if n == 0 {
            return Ok(None);
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(tmp)?;
        f.set_len(n as u64)?;
        // SAFETY: a mapping of the file just sized, viewed whole, unmapped before the file is touched again
        let (r, wrote) = unsafe {
            let h = CreateFileMappingW(
                f.as_raw_handle() as _,
                core::ptr::null(),
                PAGE_READWRITE,
                (n as u64 >> 32) as u32,
                n as u32,
                core::ptr::null(),
            );
            if h.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, n);
            windows_sys::Win32::Foundation::CloseHandle(h);
            if v.Value.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let mut w = n;
            let r = get(v.Value.cast(), &mut w);
            if r == vk::Result::SUCCESS {
                FlushViewOfFile(v.Value, 0);
            }
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: v.Value });
            (r, w.min(n))
        };
        match r {
            vk::Result::SUCCESS => {
                f.set_len(wrote as u64)?;
                f.sync_all()?;
                return Ok(Some(wrote));
            }
            vk::Result::INCOMPLETE => continue,
            _ => return Err(err("the driver could not write the cache")),
        }
    }
    Err(err("the cache kept growing during the save"))
}

#[cfg(not(windows))]
fn write_mapped(
    _tmp: &Path,
    _get: impl FnMut(*mut u8, &mut usize) -> vk::Result,
) -> std::io::Result<Option<usize>> {
    Err(std::io::Error::other("no mapped save here"))
}

/// Saves made through the mapped file.
pub fn mapped_saves() -> u64 {
    MAPPED_SAVES.load(Ordering::Relaxed)
}

/// Room for `n` bytes in `v`, or the allocation's error (never an abort).
fn try_buffer(v: &mut Vec<u8>, n: usize) -> Result<(), std::collections::TryReserveError> {
    v.try_reserve_exact(n)
}

/// (pipelines created, saves, bytes of the last save, save time ns).
pub fn stats() -> (u64, u64, u64, u64) {
    (
        CREATED.load(Ordering::Relaxed),
        SAVES.load(Ordering::Relaxed),
        BYTES.load(Ordering::Relaxed),
        SAVE_NS.load(Ordering::Relaxed),
    )
}

#[cfg(test)]
mod tests {
    /// The mapped save writes what the driver writes, cut to its length, and tries again when the cache grew
    /// between the size query and the write.
    #[cfg(windows)]
    #[test]
    fn the_mapped_save_writes_the_cache_and_follows_its_growth() {
        use ash::vk;
        let dir = std::env::temp_dir().join(format!("nxrs-pcache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tmp = dir.join("pipeline-cache.bin.tmp");
        // a cache of 3 MB + 5 that grows by 4 KB after the first size query, and writes 7 bytes fewer than it said
        let mut size = (3 << 20) + 5;
        let mut queries = 0;
        let r = super::write_mapped(&tmp, |p, n| {
            if p.is_null() {
                queries += 1;
                *n = size;
                if queries == 1 {
                    size += 4096;
                }
                return vk::Result::SUCCESS;
            }
            if *n < size {
                return vk::Result::INCOMPLETE;
            }
            let w = size - 7;
            for i in 0..w {
                unsafe { *p.add(i) = (i % 251) as u8 };
            }
            *n = w;
            vk::Result::SUCCESS
        })
        .unwrap();
        assert_eq!(queries, 2);
        assert_eq!(r, Some(size - 7));
        let d = std::fs::read(&tmp).unwrap();
        assert_eq!(d.len(), size - 7);
        assert!(d.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
        // an empty cache writes nothing
        assert_eq!(super::write_mapped(&tmp, |_, n| { *n = 0; vk::Result::SUCCESS }).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// While a save holds the gate alone, a pipeline's creation gets no hold (it is made without the cache) and
    /// does not wait; before and after the save it gets one, and several creations hold it together.
    #[test]
    fn a_creation_never_waits_for_a_save() {
        let (a, b) = (super::shared(), super::shared());
        assert!(a.is_some() && b.is_some(), "creations share the gate");
        drop((a, b));
        let alone = super::GATE.write().unwrap();
        let t0 = std::time::Instant::now();
        assert!(super::shared().is_none());
        assert!(t0.elapsed() < std::time::Duration::from_millis(100), "it did not wait");
        drop(alone);
        assert!(super::shared().is_some());
    }

    /// The driver's cache is used everywhere but iOS (MoltenVK's was 419 MB of a 2.8 GB process there); the switch
    /// says otherwise either way.
    #[test]
    fn the_cache_is_not_used_on_ios_unless_asked_for() {
        use super::kept;
        assert!(kept(None, false));
        assert!(!kept(None, true));
        assert!(kept(Some("1"), true));
        assert!(!kept(Some("0"), false));
        assert!(!kept(Some(" 0 "), false));
        assert!(kept(Some("yes"), false), "any other value: the target's default");
        assert!(!kept(Some(""), true));
    }

    /// A save waits sixty times what the last one took, 15 s to 120 s, after that one's end; the first save and a
    /// fixed interval of 0 wait for nothing.
    #[test]
    fn saves_keep_their_distance() {
        use std::time::Duration;
        let s = Duration::from_secs;
        assert_eq!(super::min_interval(Duration::from_millis(10), None), s(15));
        assert_eq!(super::min_interval(Duration::from_millis(775), None), Duration::from_millis(46_500));
        assert_eq!(super::min_interval(s(9), None), s(120));
        assert_eq!(super::min_interval(s(9), Some(0)), s(0));
        assert_eq!(super::min_interval(Duration::from_millis(10), Some(40)), s(40));
        const NS: u64 = 1_000_000_000;
        assert!(super::interval_passed(5 * NS, 0, 0, None), "no save yet");
        // a 1 s save that ended at 100 s: the next no sooner than 160 s
        assert!(!super::interval_passed(159 * NS, 100 * NS, NS, None));
        assert!(super::interval_passed(160 * NS, 100 * NS, NS, None));
        assert!(super::interval_passed(101 * NS, 100 * NS, NS, Some(0)), "as before MKW-2");
    }

    /// A buffer too large to allocate is an error to skip the save on, not an abort.
    #[test]
    fn an_unallocatable_save_buffer_is_an_error() {
        let mut v = Vec::new();
        assert!(super::try_buffer(&mut v, usize::MAX / 2).is_err());
        assert!(super::try_buffer(&mut v, 4096).is_ok());
        assert!(v.capacity() >= 4096);
    }

    #[test]
    fn header_check() {
        let mut p = ash::vk::PhysicalDeviceProperties {
            vendor_id: 0x10de,
            device_id: 0x2b85,
            ..Default::default()
        };
        p.pipeline_cache_uuid = [7; 16];
        let mut d = vec![0u8; 64];
        d[0..4].copy_from_slice(&32u32.to_le_bytes());
        d[4..8].copy_from_slice(&1u32.to_le_bytes());
        d[8..12].copy_from_slice(&0x10deu32.to_le_bytes());
        d[12..16].copy_from_slice(&0x2b85u32.to_le_bytes());
        d[16..32].copy_from_slice(&[7; 16]);
        assert!(super::header_ok(&d, &p));
        d[20] = 0;
        assert!(!super::header_ok(&d, &p));
    }
}
