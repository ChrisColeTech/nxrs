//! `NXGFX_INDIRECT_LOG=<from>-<to>` (diagnosis, MKW-FLICK): between those seconds of the log's clock, every indirect
//! draw's and dispatch's arguments as the GPU reads them (after the limit clamp), and every direct dispatch's counts,
//! one line each into `NXGFX_INDIRECT_LOG_FILE` (default `indirect-log.txt`): the replayed frame, the order in the
//! frame, the kind, the program keys, the guest address of the records and the words read back once the submission
//! completed. Comparing two consecutive frames shows whether an object drawn in one of them came from a different
//! count (culling, its inputs or its lists) or from the same draws.

use super::queue::{Post, Sub};
use super::Gpu;
use ash::vk;
use gpu_allocator::MemoryLocation;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

fn span() -> Option<(f64, f64)> {
    static S: OnceLock<Option<(f64, f64)>> = OnceLock::new();
    *S.get_or_init(|| {
        let v = std::env::var("NXGFX_INDIRECT_LOG").ok()?;
        let (a, b) = v.split_once('-')?;
        let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        (a < b).then_some((a, b))
    })
}

/// Whether this moment is inside the span.
pub fn on() -> bool {
    span().is_some_and(|(a, b)| (a..b).contains(&crate::log::elapsed()))
}

/// `NXGFX_INDIRECT_LOG_WATCH=<key>[,<key>...]`: compute programs whose storage buffers' first words (as the GPU has
/// them before the dispatch) and banks (as guest memory holds them) are logged too, inside the span.
pub fn watched(key: &[u8; 8]) -> bool {
    static W: OnceLock<Vec<String>> = OnceLock::new();
    let w = W.get_or_init(|| {
        std::env::var("NXGFX_INDIRECT_LOG_WATCH")
            .map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).collect())
            .unwrap_or_default()
    });
    !w.is_empty() && on() && w.contains(&hex(Some(key)))
}

static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
/// (frame, order in it)
static ORDER: Mutex<(u64, u64)> = Mutex::new((0, 0));
pub static LINES: AtomicU64 = AtomicU64::new(0);

fn write(line: &str) {
    let mut f = FILE.lock().unwrap();
    if f.is_none() {
        let path =
            std::env::var("NXGFX_INDIRECT_LOG_FILE").unwrap_or_else(|_| "indirect-log.txt".into());
        *f = std::fs::File::create(path).ok();
    }
    if let Some(f) = f.as_mut() {
        let _ = writeln!(f, "{line}");
    }
    LINES.fetch_add(1, Ordering::Relaxed);
}

fn next_order(frame: u64) -> u64 {
    let mut o = ORDER.lock().unwrap();
    if o.0 != frame {
        *o = (frame, 0);
    }
    o.1 += 1;
    o.1
}

pub fn hex(k: Option<&[u8; 8]>) -> String {
    k.map_or("-".into(), |k| k.iter().map(|b| format!("{b:02x}")).collect())
}

/// A direct dispatch: its counts, logged now (nothing to read back).
pub fn direct(sub: &Sub, what: &str, keys: &str, counts: [u32; 3]) {
    let frame = super::present::frames() + 1;
    let n = next_order(frame);
    write(&format!(
        "{frame} {n} sub{} {what} {keys} direct {} {} {}",
        sub.serial, counts[0], counts[1], counts[2]
    ));
}

/// Records read by the GPU at (b, o), `words` u32 of them, plus (when given) a count word at (cb, co): copied into a
/// read-back buffer here (outside a render pass) and logged when the submission completes.
pub fn records(
    g: &Gpu,
    sub: &mut Sub,
    what: &str,
    keys: &str,
    guest: u64,
    src: (vk::Buffer, u64),
    words: u32,
    count: Option<(vk::Buffer, u64)>,
) {
    let frame = super::present::frames() + 1;
    let n = next_order(frame);
    let bytes = (words as u64 + 1) * 4;
    let Ok(buf) = g.buffer(
        bytes,
        vk::BufferUsageFlags::TRANSFER_DST,
        MemoryLocation::GpuToCpu,
        "indirect log",
    ) else {
        return;
    };
    let mut regions = vec![(src.0, vk::BufferCopy {
        src_offset: src.1,
        dst_offset: 0,
        size: words as u64 * 4,
    })];
    if let Some((cb, co)) = count {
        regions.push((cb, vk::BufferCopy {
            src_offset: co,
            dst_offset: words as u64 * 4,
            size: 4,
        }));
    }
    super::queue::full_barrier(g, sub.main);
    for (b, r) in regions {
        // SAFETY: both buffers live until the submission completes (the record's pool, the transient read-back)
        unsafe { g.dev().cmd_copy_buffer(sub.main, b, buf.buf, &[r]) };
    }
    super::queue::full_barrier(g, sub.main);
    let ptr = buf.ptr as usize;
    sub.transient.push(buf);
    let head = format!("{frame} {n} sub{} {what} {keys} @{guest:#x}", sub.serial);
    let has_count = count.is_some();
    sub.post.push(Post::Callback(Box::new(move |_g: &Gpu| {
        // SAFETY: the read-back buffer, kept until after this callback
        let w = unsafe { core::slice::from_raw_parts(ptr as *const u32, words as usize + 1) };
        let body: Vec<String> = w[..words as usize].iter().map(|x| x.to_string()).collect();
        let cnt = if has_count { format!(" count {}", w[words as usize]) } else { String::new() };
        write(&format!("{head} [{}]{cnt}", body.join(" ")));
    })));
}
