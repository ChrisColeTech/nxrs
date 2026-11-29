//! The pipeline cache on disk, saved incrementally: a cache written only at exit is never written when the process
//! is killed. A saver thread writes it a few seconds after new pipelines stop arriving (`NXGFX_PCACHE_QUIET_MS`,
//! 2000), through a temporary file and an atomic replace, so a crash or a kill at any moment leaves either the
//! previous file or the new one. A file is used only when its header names this device and driver
//! (`pipelineCacheUUID`); it is merged into the live cache when the game's data folder is known.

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
                if crate::nvn::device::now_ns().saturating_sub(LAST_NS.load(Ordering::Relaxed))
                    < quiet * 1_000_000
                {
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
            let n = write_mapped(&tmp, |p, n| unsafe { f(dev, cache, n, p.cast()) })?;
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
                    "pipeline cache saved through a mapped file: {} MB in {:.0} ms (mapped save {})",
                    n >> 20,
                    t0.elapsed().as_secs_f64() * 1e3,
                    mapped_saves()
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
