//! Textures decoded ahead (HOOKSHOT-EXEC, MKW decode-ahead; `NXGFX_TEX_AHEAD=0`: off).
//!
//! An ASTC texture registered lazily (`image` `reg_tex`: its image is made at its first bound use) used to pay its
//! upload's CPU part on that first use, on a translation lane under the images' lock: the storage read, the deswizzle
//! and the ASTC -> BC7 pack lookup. Mario Kart World registers the textures of the course ahead of the kart seconds
//! before it draws them; at 30-70 new ones in a frame that was 12-28 ms (MKW-HITCH). Here that CPU part runs on two
//! worker threads at registration (`image::ahead_decode`, with the storage's page hashes taken first), and the first
//! use takes the result only when the storage still hashes the same and the image is the shape decoded
//! (`Gpu::take_ahead`); otherwise the upload reads the storage as before. Nothing reaches the GPU from here.
//!
//! Bounded: at most `QUEUE` registrations wait (later ones are not decoded ahead), and the results kept are at most
//! `KEEP_BYTES` (the oldest go first). Most of MKW's ~38,800 registrations are never drawn in a race: those results
//! only age out.

use super::image::AheadDone;
use crate::nvn::obj::tex_t;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

const QUEUE: usize = 256;
const KEEP_BYTES: u64 = 256 << 20;
const WORKERS: usize = 2;

/// Registrations queued, decoded, taken by a first use, refused at the first use (storage written since, or another
/// shape), dropped (queue full, or aged out of the kept results).
pub static QUEUED: AtomicU64 = AtomicU64::new(0);
pub static DONE: AtomicU64 = AtomicU64::new(0);
pub static USED: AtomicU64 = AtomicU64::new(0);
pub static REFUSED: AtomicU64 = AtomicU64::new(0);
pub static DROPPED: AtomicU64 = AtomicU64::new(0);
/// The workers' time (ns).
pub static WORK_NS: AtomicU64 = AtomicU64::new(0);

/// A registration to decode: its serial, its description, and whether its image will be BC7 (`create_image`'s rule).
struct Job(u64, tex_t, bool);
// SAFETY: the texture's description is plain data; its storage pointer is read on the worker only through
// `mem::guest_bytes`, as any upload reads guest memory.
unsafe impl Send for Job {}

struct Kept {
    map: HashMap<u64, AheadDone>,
    order: VecDeque<u64>,
    bytes: u64,
}

static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static WAKE: Condvar = Condvar::new();
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
static STARTED: std::sync::Once = std::sync::Once::new();

/// `NXGFX_TEX_AHEAD` (default on; `0`: off).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_TEX_AHEAD").map(|v| v.trim() != "0").unwrap_or(true))
}

/// Queues texture `serial` (`t`) to be decoded ahead; `bc7`: its image will hold BC7.
pub fn queue(serial: u64, t: tex_t, bc7: bool) {
    if !on() {
        return;
    }
    STARTED.call_once(|| {
        for i in 0..WORKERS {
            let _ = std::thread::Builder::new()
                .name(format!("vk texture ahead {i}"))
                .spawn(work);
        }
    });
    let mut q = JOBS.lock().unwrap();
    if q.len() >= QUEUE {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    q.push_back(Job(serial, t, bc7));
    QUEUED.fetch_add(1, Ordering::Relaxed);
    WAKE.notify_one();
}

fn work() {
    loop {
        let Job(serial, t, bc7) = {
            let mut q = JOBS.lock().unwrap();
            loop {
                if let Some(j) = q.pop_front() {
                    break j;
                }
                q = WAKE.wait(q).unwrap();
            }
        };
        let t0 = std::time::Instant::now();
        let done = super::image::ahead_decode(&t, bc7);
        WORK_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        if let Some(d) = done {
            DONE.fetch_add(1, Ordering::Relaxed);
            keep(serial, d);
        }
    }
}

fn keep(serial: u64, d: AheadDone) {
    let mut g = KEPT.lock().unwrap();
    let k = g.get_or_insert_with(|| Kept { map: HashMap::new(), order: VecDeque::new(), bytes: 0 });
    k.bytes += d.bytes;
    if let Some(old) = k.map.insert(serial, d) {
        k.bytes -= old.bytes;
    } else {
        k.order.push_back(serial);
    }
    while k.bytes > KEEP_BYTES {
        let Some(s) = k.order.pop_front() else { break };
        if let Some(old) = k.map.remove(&s) {
            k.bytes -= old.bytes;
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Texture `serial`'s result, if one is kept (taken: a first use either uses it or reads the storage itself).
pub fn take(serial: u64) -> Option<AheadDone> {
    let mut g = KEPT.lock().unwrap();
    let k = g.as_mut()?;
    let d = k.map.remove(&serial)?;
    k.bytes -= d.bytes;
    if let Some(i) = k.order.iter().position(|&s| s == serial) {
        k.order.remove(i);
    }
    Some(d)
}

/// The line logged with the uploads: what was decoded ahead and what of it the first uses took.
pub fn summary() -> String {
    let t = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    format!(
        "textures decoded ahead (NXGFX_TEX_AHEAD): {} queued, {} decoded in {:.0} ms of the workers, {} taken by a first use, {} refused there (written since or another shape), {} dropped",
        t(&QUEUED),
        t(&DONE),
        t(&WORK_NS) as f64 / 1e6,
        t(&USED),
        t(&REFUSED),
        t(&DROPPED)
    )
}
