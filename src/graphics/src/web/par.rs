//! WEB-W10f: a submission's command buffers resolved in parallel (`submit::submit_one`), host-tested like `seg`.
//!
//! The race frame's chain trace (`docs/waves/WEB-W10f.md`) showed the game waiting for the frame it had just submitted,
//! behind one thread resolving that frame's 14 command buffers into packets (13.5-15 ms). Vulkan command buffers start
//! with no state, so each is resolved on its own (a part) by a small pool of threads and the parts are joined in order.
//! The one thing a part cannot know is where its per-draw uniforms land in the submission's uniform block: each part's
//! block starts at 0, the offsets it wrote are noted (`Part::uni_at`) and moved by the blocks before it at the join.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

/// One command buffer resolved: packets, the uniform block they index, and where in `body` they wrote uniform offsets
/// (u32 byte offsets into the block).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Part<U, R> {
    pub body: Vec<u8>,
    pub uniforms: Vec<u8>,
    pub uni_at: Vec<usize>,
    pub uploads: Vec<U>,
    pub readbacks: Vec<U>,
    pub retired: Vec<R>,
}

/// The parts in order as one: bodies end to end, uniform blocks end to end with each part's offsets moved by the
/// blocks before it (blocks are whole 256-byte units, so moved offsets keep WebGPU's dynamic offset alignment).
pub fn join<U, R>(parts: Vec<Part<U, R>>) -> Part<U, R> {
    let mut out = Part { body: Vec::new(), uniforms: Vec::new(), uni_at: Vec::new(), uploads: Vec::new(), readbacks: Vec::new(), retired: Vec::new() };
    for mut p in parts {
        let base = out.uniforms.len() as u32;
        let at0 = out.body.len();
        if base != 0 {
            for &a in &p.uni_at {
                let v = u32::from_le_bytes(p.body[a..a + 4].try_into().unwrap()) + base;
                p.body[a..a + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        out.uni_at.extend(p.uni_at.iter().map(|a| a + at0));
        out.body.append(&mut p.body);
        out.uniforms.append(&mut p.uniforms);
        out.uploads.append(&mut p.uploads);
        out.readbacks.append(&mut p.readbacks);
        out.retired.append(&mut p.retired);
    }
    out
}

/// Threads that help `map` (`NXGFX_WEB_XLATE_THREADS`, default 5; 0: every part on the calling thread).
pub fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("NXGFX_WEB_XLATE_THREADS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(5).min(16))
}

/// One `map` call's shared state; lives on the caller's stack until every helper that took it has left it.
struct Job<'a, T> {
    n: usize,
    next: AtomicUsize,
    f: &'a (dyn Fn(usize) -> T + Sync),
    out: Mutex<Vec<Option<T>>>,
    /// helpers inside `work` (the caller waits for 0)
    inside: Mutex<usize>,
    left: Condvar,
}

impl<T> Job<'_, T> {
    fn work(&self) {
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            if i >= self.n {
                return;
            }
            let v = (self.f)(i);
            self.out.lock().unwrap()[i] = Some(v);
        }
    }
}

/// A ticket: a type-erased pointer to a `Job` and the function that works on it.
#[derive(Clone, Copy)]
struct Ticket {
    job: usize,
    run: unsafe fn(usize),
}

struct Pool {
    q: Mutex<VecDeque<Ticket>>,
    cv: Condvar,
}

fn pool() -> &'static Pool {
    static P: OnceLock<&'static Pool> = OnceLock::new();
    P.get_or_init(|| {
        let p: &'static Pool = Box::leak(Box::new(Pool { q: Mutex::new(VecDeque::new()), cv: Condvar::new() }));
        for k in 0..threads() {
            std::thread::Builder::new()
                .name(format!("web xlate {k}"))
                .spawn(move || loop {
                    let t = {
                        let mut q = p.q.lock().unwrap();
                        loop {
                            if let Some(t) = q.pop_front() {
                                break t;
                            }
                            q = p.cv.wait(q).unwrap();
                        }
                    };
                    // SAFETY: the job outlives the ticket: `map` does not return while a helper is inside it, and a
                    // ticket still queued is taken back before it returns (see `map`)
                    unsafe { (t.run)(t.job) };
                })
                .expect("web xlate thread");
        }
        p
    })
}

unsafe fn run_ticket<T>(job: usize) {
    // SAFETY: (caller) `job` is a live `Job<T>`; `inside` was raised for this ticket when it was queued
    let j = &*(job as *const Job<'_, T>);
    j.work();
    let mut n = j.inside.lock().unwrap();
    *n -= 1;
    if *n == 0 {
        j.left.notify_all();
    }
}

/// `f(0..n)` in order of index, on the calling thread and up to `threads()` helpers.
pub fn map<T: Send>(n: usize, f: &(dyn Fn(usize) -> T + Sync)) -> Vec<T> {
    let helpers = threads().min(n.saturating_sub(1));
    if helpers == 0 {
        return (0..n).map(f).collect();
    }
    let job = Job { n, next: AtomicUsize::new(0), f, out: Mutex::new((0..n).map(|_| None).collect()), inside: Mutex::new(helpers), left: Condvar::new() };
    let p = pool();
    let addr = &job as *const Job<'_, T> as usize;
    {
        let mut q = p.q.lock().unwrap();
        for _ in 0..helpers {
            q.push_back(Ticket { job: addr, run: run_ticket::<T> });
        }
    }
    p.cv.notify_all();
    job.work();
    // tickets no helper took yet are taken back (the work is done; a late helper would only find nothing left)
    {
        let mut q = p.q.lock().unwrap();
        let before = q.len();
        q.retain(|t| t.job != addr);
        let back = before - q.len();
        if back > 0 {
            *job.inside.lock().unwrap() -= back;
        }
    }
    let mut inside = job.inside.lock().unwrap();
    while *inside > 0 {
        inside = job.left.wait(inside).unwrap();
    }
    drop(inside);
    job.out.into_inner().unwrap().into_iter().map(|v| v.expect("every part resolved")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_join_in_order_with_their_uniform_offsets_moved_by_the_blocks_before() {
        let a: Part<u8, u8> = Part { body: vec![1, 0, 0, 0, 0, 0, 0, 0], uniforms: vec![0; 512], uni_at: vec![4], uploads: vec![1], readbacks: vec![], retired: vec![7] };
        let mut b: Part<u8, u8> = Part { body: vec![2, 0, 0, 0], uniforms: vec![0; 256], uni_at: vec![], ..Default::default() };
        b.body.extend_from_slice(&256u32.to_le_bytes());
        b.uni_at = vec![4];
        b.uploads = vec![2];
        let j = join(vec![a, b]);
        assert_eq!(j.body.len(), 16);
        assert_eq!(u32::from_le_bytes(j.body[4..8].try_into().unwrap()), 0, "the first part's offsets stay");
        assert_eq!(u32::from_le_bytes(j.body[12..16].try_into().unwrap()), 512 + 256, "the second's move by the first block");
        assert_eq!(j.uni_at, vec![4, 12]);
        assert_eq!(j.uniforms.len(), 768);
        assert_eq!(j.uploads, vec![1, 2]);
        assert_eq!(j.retired, vec![7]);
    }

    #[test]
    fn map_returns_every_index_in_order_whatever_thread_ran_it() {
        for n in [0, 1, 2, 14, 100] {
            let v = map(n, &|i| {
                std::thread::sleep(std::time::Duration::from_micros((i % 3) as u64 * 50));
                i * 3
            });
            assert_eq!(v, (0..n).map(|i| i * 3).collect::<Vec<_>>());
        }
        // helpers really take part (at least one index ran off the calling thread)
        let me = std::thread::current().id();
        let others = map(64, &|_| {
            std::thread::sleep(std::time::Duration::from_micros(200));
            std::thread::current().id() != me
        });
        assert!(others.iter().any(|&x| x));
    }
}
