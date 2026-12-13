//! Virtual cores: Horizon runs at most one thread per core, the best ready one, and games rely on it (a
//! higher-priority thread started on the caller's core runs before the caller goes on; per-core data is keyed by
//! the core number without locks). Guest threads run on free host threads, so each guest thread holds one of the
//! application's cores (three on Switch 1) while it runs guest code, as mkw-recomp's kernel does:
//!
//! * it takes a core when it starts and gives it back where Horizon switches threads: the blocking SVCs (waits,
//!   locks, condition variables, address waits, sleep), yields, ExitThread, and host functions that block
//!   (`without_core`). The runtime's kernel tells it through `nxrt::kernel::Scheduler` (thread start and exit,
//!   blocking enter and leave, priority and core mask changes, GetCurrentProcessorNumber; installed by `init`);
//! * a free core goes to the best waiting thread that may run there (priority, then first come); a thread prefers
//!   its ideal core and migrates within its affinity mask;
//! * preemption at checkpoints: after every SVC os answers (`svc.rs`), and at every pass of a marked spin-wait loop
//!   (the runtime's `rt_spin_gate`, `Scheduler::spin_pass`),
//!   a thread that holds a core a better thread waits for hands it over and queues again;
//! * a waiter that has waited 2 ms for a core held by a worse thread (20 ms for an equal or better one: a holder
//!   spinning in code with no checkpoint) takes the core; the holder gives up its claim at its next checkpoint;
//! * GetCurrentProcessorNumber answers the core the thread holds.
//!
//! `NXOS_FREE_CORES=1` turns the gate off (every thread runs whenever it is ready).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_CORES: usize = 8; // a Switch 2 program has 6 (its NPDM's cores 0-5)
const STEAL_WORSE: Duration = Duration::from_millis(2);
const STEAL_ANY: Duration = Duration::from_millis(20);

#[derive(Clone, Debug)]
struct Th {
    prio: i32,
    ideal: usize,
    mask: u64,
    /// The core it holds.
    core: Option<usize>,
    waiting: bool,
    wseq: u64,
    ready_since: Option<Instant>,
    /// Donor thread ID and deadline for a cooperative starvation handoff.
    borrowed: Option<(u64, Instant)>,
    /// A waiter took its core: it gives up the claim at its next checkpoint.
    displaced: bool,
    /// The kernel's thread ID (unique in the run): what the kernel names the thread by. The handle is for logs only
    /// (a closed handle names the next object made while its thread may still run).
    id: u64,
    handle: u32,
    /// Created or running; a dead entry's slot is reused by the next thread (`new_thread`).
    alive: bool,
    /// Host functions it is inside (`host_enter` depth): a holder there runs no guest code, so taking its core
    /// lets no two threads run guest code on one core.
    host: std::sync::Arc<AtomicU64>,
    /// Mirror of `displaced` for `host_leave` (no lock on the hot path).
    disp: std::sync::Arc<AtomicBool>,
}

struct State {
    threads: Vec<Th>,
    owner: [Option<usize>; MAX_CORES],
    ncores: usize,
    seq: u64,
}

static ST: Mutex<State> = Mutex::new(State {
    threads: Vec::new(),
    owner: [None; MAX_CORES],
    ncores: 3,
    seq: 0,
});
static CV: Condvar = Condvar::new();
static OFF: OnceLock<bool> = OnceLock::new();
pub static HANDOFFS: AtomicU64 = AtomicU64::new(0);
pub static STEALS: AtomicU64 = AtomicU64::new(0);
/// Steals from an equal or better holder (no Horizon equivalent: such a holder keeps its core until it blocks).
pub static STEALS_ANY: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static ME: Cell<Option<usize>> = const { Cell::new(None) };
    static ME_HOST: std::cell::RefCell<Option<(std::sync::Arc<AtomicU64>, std::sync::Arc<AtomicBool>)>> = const { std::cell::RefCell::new(None) };
}

/// A holder running guest code keeps its core this long against any waiter (Horizon would pause it; here it would run
/// on beside the taker): past it the waiter takes the core anyway (a holder spinning with no checkpoint). 200 ms broke
/// Donkey Kong Bananza: its loaders run longer than that between SVCs.
const STEAL_GUEST: Duration = Duration::from_millis(5000);
pub static STEALS_GUEST: AtomicU64 = AtomicU64::new(0);

/// `NXOS_STEAL_ANY_MS=<ms>` (debugging): how long a waiter waits before it takes a core from an equal or better holder
/// (default 20; 0 = never, as Horizon, where an equal priority holder keeps its core until it blocks or yields).
fn steal_any() -> Option<Duration> {
    static V: OnceLock<Option<Duration>> = OnceLock::new();
    *V.get_or_init(|| {
        match std::env::var("NXOS_STEAL_ANY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms)),
            None => Some(STEAL_ANY),
        }
    })
}

/// `NXOS_STEAL_WORSE_MS=<ms>` (debugging): how long a waiter waits before it takes a core from a worse holder (default
/// 2; 0 = never: with `NXOS_CORES=1` and `NXOS_STEAL_ANY_MS=0` no two guest threads ever run at once).
fn steal_worse() -> Option<Duration> {
    static V: OnceLock<Option<Duration>> = OnceLock::new();
    *V.get_or_init(|| {
        match std::env::var("NXOS_STEAL_WORSE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            Some(0) => None,
            Some(ms) => Some(Duration::from_millis(ms)),
            None => Some(STEAL_WORSE),
        }
    })
}

fn off() -> bool {
    *OFF.get_or_init(|| std::env::var("NXOS_FREE_CORES").is_ok_and(|v| v == "1"))
}

/// Configures the core count from the process core mask and installs the scheduler (before any thread starts).
pub fn init(core_mask: u64) {
    // Resolve environment-backed policy before taking the scheduler lock.
    let _ = (steal_any(), steal_worse());
    // `NXOS_CORES=<n>` (debugging): fewer virtual cores than the process mask gives (1 = every guest thread in turn)
    let want = std::env::var("NXOS_CORES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1);
    let n = want
        .unwrap_or(core_mask.count_ones() as usize)
        .clamp(1, MAX_CORES);
    ST.lock().unwrap().ncores = n;
    STARTED.store(true, Ordering::Relaxed);
    nxrt::kernel::set_scheduler(&Cores);
    crate::log!(
        "scheduler: {n} virtual cores{}",
        if off() {
            " are OFF (NXOS_FREE_CORES=1): threads run freely"
        } else {
            ", the best ready thread on each; checkpoints at SVCs and spin waits"
        }
    );
}

/// A thread's entry: a dead one's slot when there is one (the table grew by one entry per thread ever created), else a
/// new one. A dead entry is referred to by nothing: its thread gave its core back and took its index out of `ME`
/// before `finish` marked it, and a thread that never started never held either.
fn new_thread(st: &mut State, prio: i32, ideal: i32, mask: u64, id: u64, handle: u32) -> usize {
    let all = (1u64 << st.ncores) - 1;
    let ideal = if ideal < 0 || ideal as usize >= st.ncores {
        0
    } else {
        ideal as usize
    };
    let mask = if mask & all == 0 {
        1 << ideal
    } else {
        mask & all
    };
    let t = Th {
        prio,
        ideal,
        mask,
        core: None,
        waiting: false,
        wseq: 0,
        ready_since: None,
        borrowed: None,
        displaced: false,
        id,
        handle,
        alive: true,
        host: Default::default(),
        disp: Default::default(),
    };
    match st.threads.iter().position(|t| !t.alive) {
        Some(i) => {
            st.threads[i] = t;
            i
        }
        None => {
            st.threads.push(t);
            st.threads.len() - 1
        }
    }
}

/// Whether thread `i` is the best waiter for core `c`.
fn best_waiter(st: &State, c: usize) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (k, t) in st.threads.iter().enumerate() {
        if !t.waiting || t.mask >> c & 1 == 0 {
            continue;
        }
        best = match best {
            None => Some(k),
            Some(b) => {
                let bt = &st.threads[b];
                if t.prio < bt.prio || (t.prio == bt.prio && t.wseq < bt.wseq) {
                    Some(k)
                } else {
                    Some(b)
                }
            }
        };
    }
    best
}

fn try_take(st: &mut State, i: usize) -> bool {
    let (ideal, mask) = (st.threads[i].ideal, st.threads[i].mask);
    let order = std::iter::once(ideal).chain((0..st.ncores).filter(move |&c| c != ideal));
    for c in order {
        if mask >> c & 1 == 0 || st.owner[c].is_some() {
            continue;
        }
        if best_waiter(st, c) == Some(i) {
            st.owner[c] = Some(i);
            let t = &mut st.threads[i];
            t.core = Some(c);
            t.waiting = false;
            t.displaced = false;
            t.disp.store(false, Ordering::SeqCst);
            return true;
        }
    }
    false
}

fn acquire(i: usize) {
    let mut st = ST.lock().unwrap();
    st.seq += 1;
    let s = st.seq;
    {
        let t = &mut st.threads[i];
        if t.core.is_some() && !t.displaced {
            return;
        }
        t.core = None;
        t.borrowed = None;
        t.waiting = true;
        t.wseq = s;
    }
    // the profiler's samples count this as a wait for a core (back to the state before on any return)
    struct Mark(u32);
    impl Drop for Mark {
        fn drop(&mut self) {
            nxrt::profile::mark(self.0);
        }
    }
    let _mark = Mark(nxrt::profile::mark(nxrt::profile::W_CORE));
    let t0 = Instant::now();
    st.threads[i].ready_since = Some(t0);
    // wait accounting: the time until a core is taken (any return below)
    struct Acct(Instant);
    impl Drop for Acct {
        fn drop(&mut self) {
            if nxrt::waitacct::on() {
                nxrt::waitacct::add(
                    nxrt::waitacct::K_CORE,
                    0,
                    self.0.elapsed().as_nanos() as u64,
                    nxrt::waitacct::BY_NONE,
                );
            }
        }
    }
    let acct = Acct(t0);
    loop {
        // A yielding interpreter can transfer ownership while we sleep.
        // A steal before we woke invalidates the grant; rejoin the queue.
        if st.threads[i].core.is_some() {
            if !st.threads[i].displaced {
                drop(st);
                return;
            }
            let t = &mut st.threads[i];
            t.core = None;
            t.borrowed = None;
            t.waiting = true;
        }
        if try_take(&mut st, i) {
            drop(st);
            return;
        }
        let waited = t0.elapsed();
        if steal_worse().is_some_and(|d| waited >= d) || steal_any().is_some_and(|d| waited >= d) {
            // a core the waiter may use, held by a thread worse than it (or any holder after STEAL_ANY)
            let me = st.threads[i].clone();
            let pick = (0..st.ncores)
                .filter(|&c| me.mask >> c & 1 != 0)
                .find(|&c| {
                    st.owner[c].is_some_and(|o| {
                        let t = &st.threads[o];
                        let in_host = t.host.load(Ordering::Relaxed) > 0 || waited >= STEAL_GUEST;
                        in_host
                            && ((t.prio > me.prio && steal_worse().is_some_and(|d| waited >= d))
                                || steal_any().is_some_and(|d| waited >= d))
                    }) && best_waiter(&st, c) == Some(i)
                });
            // the holder may be leaving its host function right now: it reads `disp` after it drops `host` (SeqCst on
            // both sides), so either it sees the flag and waits for a core, or this sees it back in guest code and
            // leaves it the core (before STEAL_GUEST)
            let pick = pick.filter(|&c| {
                let o = st.owner[c].unwrap();
                st.threads[o].disp.store(true, Ordering::SeqCst);
                let ok = st.threads[o].host.load(Ordering::SeqCst) > 0 || waited >= STEAL_GUEST;
                if !ok {
                    st.threads[o]
                        .disp
                        .store(st.threads[o].displaced, Ordering::SeqCst);
                }
                ok
            });
            if let Some(c) = pick {
                let o = st.owner[c].unwrap(); // validated under this same guard
                let old = &mut st.threads[o];
                old.displaced = true;
                old.disp.store(true, Ordering::SeqCst);
                let (handle, prio) = (old.handle, old.prio);
                let log_guest = old.host.load(Ordering::Relaxed) == 0
                    && STEALS_GUEST.fetch_add(1, Ordering::Relaxed) < 16;
                let log_any = prio <= me.prio && STEALS_ANY.fetch_add(1, Ordering::Relaxed) < 16;
                st.owner[c] = Some(i);
                let t = &mut st.threads[i];
                t.core = Some(c);
                t.waiting = false;
                t.displaced = false;
                t.disp.store(false, Ordering::SeqCst);
                STEALS.fetch_add(1, Ordering::Relaxed);
                drop(st);
                drop(acct);
                if log_guest {
                    crate::log!(
                        "scheduler: thread {:#x} took core {c} from thread {handle:#x}, which ran guest code with no checkpoint for {:.0} ms",
                        me.handle, waited.as_secs_f64() * 1e3
                    );
                }
                if log_any {
                    crate::log!(
                        "scheduler: thread {:#x} (priority {}) took core {c} from thread {handle:#x} (priority {prio}) after {:.1} ms: the holder runs on until its next checkpoint",
                        me.handle, me.prio, waited.as_secs_f64() * 1e3
                    );
                }
                return;
            }
        }
        st = CV.wait_timeout(st, Duration::from_micros(500)).unwrap().0;
    }
}

fn release(i: usize) {
    let mut st = ST.lock().unwrap();
    let t = &mut st.threads[i];
    let core = t.core.take();
    let displaced = std::mem::replace(&mut t.displaced, false);
    t.disp.store(false, Ordering::SeqCst);
    if let Some(c) = core {
        if !displaced && st.owner[c] == Some(i) {
            st.owner[c] = None;
        }
    }
    drop(st);
    CV.notify_all();
}

/// The calling thread's scheduler id, if it is a guest thread the scheduler knows.
pub fn me() -> Option<usize> {
    ME.get()
}

/// Gives the core up around `f` (a host function that blocks, as a guest thread blocked in the kernel would).
pub fn without_core<R>(f: impl FnOnce() -> R) -> R {
    // wait accounting: the host function the thread blocks in (its guest state names it)
    let t0 = nxrt::waitacct::on().then(Instant::now);
    let r = match ME.get().filter(|_| !off()) {
        Some(i) => {
            release(i);
            let r = f();
            host_wait_done(t0);
            acquire(i);
            return r;
        }
        None => f(),
    };
    host_wait_done(t0);
    r
}

/// `waitacct`: a blocking host function's wait (since `t0`) ended, keyed by the host function's address.
fn host_wait_done(t0: Option<Instant>) {
    let Some(t0) = t0 else { return };
    // SAFETY: the calling thread's own guest state
    let pc = nxrt::kernel::current_cpu().map_or(0, |c| unsafe { (*c).pc });
    nxrt::waitacct::add(
        nxrt::waitacct::K_HOST,
        pc,
        t0.elapsed().as_nanos() as u64,
        nxrt::waitacct::BY_NONE,
    );
}

/// A checkpoint: hand the core to a better waiter (or anyone, with `to_any`), or take a core back after a steal.
pub fn checkpoint(to_any: bool) {
    offer_core(to_any, false);
}

fn offer_core(to_any: bool, quantum: bool) {
    let Some(i) = ME.get() else { return };
    if off() {
        return;
    }
    // Drop ST before either release or the potentially blocking acquire.
    let (yield_now, donated) = {
        let mut st = ST.lock().unwrap();
        let offer = should_yield(&st, i, to_any, quantum);
        let donated = !offer && quantum && donate(&mut st, i, steal_any());
        (offer, donated)
    };
    if donated {
        CV.notify_all();
        HANDOFFS.fetch_add(1, Ordering::Relaxed);
        acquire(i);
        return;
    }
    if yield_now {
        HANDOFFS.fetch_add(1, Ordering::Relaxed);
        release(i);
        acquire(i);
    }
}

// A busy guest that misses vsync may never block long enough for background
// I/O. At the existing any-holder timeout give the best waiter the core
// directly instead of racing our own higher-priority requeue. Unlike a
// timeout steal, the old owner has already stopped executing guest code.
fn donate(st: &mut State, i: usize, threshold: Option<Duration>) -> bool {
    let Some(limit) = threshold else { return false };
    let owner = &st.threads[i];
    let Some(c) = owner.core else { return false };
    let Some(w) = best_waiter(st, c) else { return false };
    let peer = &st.threads[w];
    if owner.displaced || st.owner[c] != Some(i) || peer.prio <= owner.prio
        || !peer.ready_since.is_some_and(|start| start.elapsed() >= limit)
    {
        return false;
    }
    let id = owner.id;
    st.threads[i].core = None;
    st.owner[c] = Some(w);
    let t = &mut st.threads[w];
    t.core = Some(c);
    t.waiting = false;
    t.displaced = false;
    t.disp.store(false, Ordering::SeqCst);
    t.borrowed = Some((id, Instant::now() + STEAL_WORSE));
    true
}

fn should_yield(st: &State, i: usize, to_any: bool, quantum: bool) -> bool {
    let t = &st.threads[i];
    match t.core {
        _ if t.displaced => true,
        None => true,
        Some(c) => best_waiter(st, c).is_some_and(|w| {
            let waiter = &st.threads[w];
            if quantum && t.borrowed.is_some_and(|(id, end)| id == waiter.id && Instant::now() < end) {
                return false;
            }
            // A busy interpreted main loop can otherwise make progress
            // indefinitely while its equal-priority loader cannot. Rotate
            // by FIFO at bounded interpreter safe points, not every SVC or host exit.
            to_any || waiter.prio < t.prio || (quantum && waiter.prio == t.prio
                && waiter.ready_since.is_some_and(|since| since.elapsed() >= Duration::from_millis(2)))
        }),
    }
}

pub(crate) fn core_count() -> usize {
    ST.lock().unwrap().ncores
}

/// The core the calling thread holds (GetCurrentProcessorNumber).
pub fn current_core() -> Option<usize> {
    let i = ME.get()?;
    ST.lock().unwrap().threads[i].core
}

/// The live entry of the thread with kernel thread ID `id`.
fn by_id(st: &State, id: u64) -> Option<usize> {
    st.threads.iter().position(|t| t.id == id && t.alive)
}

/// The main thread's priority and ideal core (main.npdm), for its start.
static MAIN: OnceLock<(i32, i32)> = OnceLock::new();

pub fn set_main(prio: i32, core: i32) {
    let _ = MAIN.set((prio, core));
}

/// The scheduler is on and the calling thread is one of its guest threads.
pub fn active() -> bool {
    !off() && STARTED.load(Ordering::Relaxed) && ME.get().is_some()
}

/// CreateThread made thread `id` (handle `handle`, not started yet): the scheduler's copy of its priority and ideal
/// core.
pub fn created(handle: u32, id: u64, prio: i32, core: i32) {
    let mut st = ST.lock().unwrap();
    new_thread(&mut st, prio, core, 0, id, handle);
}

/// A guest thread starts on this host thread: it takes a core before its entry runs. A thread os did not see
/// created is the main thread (main.npdm's priority and core).
fn start(handle: u32, id: u64) {
    let i = {
        let mut st = ST.lock().unwrap();
        match by_id(&st, id) {
            Some(i) => i,
            None => {
                let (prio, core) = MAIN.get().copied().unwrap_or((44, 0));
                new_thread(&mut st, prio, core, 0, id, handle)
            }
        }
    };
    ME.set(Some(i));
    let h = {
        let st = ST.lock().unwrap();
        (st.threads[i].host.clone(), st.threads[i].disp.clone())
    };
    ME_HOST.with(|m| *m.borrow_mut() = Some(h));
    if !off() {
        acquire(i);
    }
}

fn finish(i: usize) {
    if !off() {
        release(i);
    }
    ST.lock().unwrap().threads[i].alive = false;
}

/// The runtime kernel's view of the virtual cores.
struct Cores;

impl nxrt::kernel::Scheduler for Cores {
    fn thread_start(&self, handle: u32, id: u64, _core: i32) {
        start(handle, id);
    }
    fn thread_exit(&self, id: u64) {
        if let Some(i) = ME.take() {
            ME_HOST.with(|m| *m.borrow_mut() = None);
            finish(i);
        } else {
            // a thread that never started (its handle closed first): its entry from CreateThread goes
            let mut st = ST.lock().unwrap();
            if let Some(i) = by_id(&st, id) {
                st.threads[i].alive = false;
            }
        }
    }
    fn block_enter(&self) {
        if active() {
            release(ME.get().unwrap());
        }
    }
    fn block_leave(&self) {
        if active() {
            acquire(ME.get().unwrap());
        }
    }
    fn priority_changed(&self, id: u64, prio: i32) {
        note_priority(id, prio);
    }
    fn affinity_changed(&self, id: u64, core: i32, mask: u64) {
        note_core_mask(id, core, mask);
    }
    fn current_processor(&self) -> Option<u32> {
        current_core().map(|c| c as u32)
    }
    /// A pass of a marked spin-wait loop: give the core to anyone waiting for it (the runtime then lets the host
    /// run others).
    fn spin_pass(&self) {
        checkpoint(true);
    }
    fn guest_quantum(&self) {
        offer_core(false, true);
    }
    fn host_enter(&self) {
        ME_HOST.with(|m| {
            if let Some((h, _)) = m.borrow().as_ref() {
                h.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    /// Back to guest code: a thread whose core was taken while it was in the host function waits for a core
    /// first (Horizon: it was preempted), so two threads never run guest code on one core.
    fn host_leave(&self) {
        let back = ME_HOST.with(|m| match m.borrow().as_ref() {
            Some((h, d)) => h.fetch_sub(1, Ordering::SeqCst) == 1 && d.load(Ordering::SeqCst),
            None => false,
        });
        if back && !off() {
            checkpoint(false);
        }
    }
    fn host_suspend(&self) -> bool {
        let inside = ME_HOST.with(|m| {
            m.borrow()
                .as_ref()
                .is_some_and(|(h, _)| h.load(Ordering::SeqCst) > 0)
        });
        if inside {
            self.host_leave();
        }
        inside
    }
}

/// SetThreadPriority / SetThreadCoreMask applied by the kernel: the scheduler's copy follows the kernel's.
pub fn note_priority(id: u64, prio: i32) {
    let mut st = ST.lock().unwrap();
    if let Some(i) = by_id(&st, id) {
        st.threads[i].prio = prio;
        drop(st);
        CV.notify_all();
    }
}

pub fn note_core_mask(id: u64, ideal: i32, mask: u64) {
    let mut st = ST.lock().unwrap();
    let Some(i) = by_id(&st, id) else { return };
    let all = (1u64 << st.ncores) - 1;
    let t = &mut st.threads[i];
    if ideal == -2 {
        t.ideal = 0;
        t.mask = 1;
    } else {
        if mask & all != 0 {
            t.mask = mask & all;
        }
        if ideal >= 0 && (ideal as usize) < MAX_CORES {
            t.ideal = ideal as usize;
        }
        if t.mask >> t.ideal & 1 == 0 {
            t.ideal = t.mask.trailing_zeros() as usize;
        }
    }
    drop(st);
    CV.notify_all();
}

pub fn stats() -> String {
    let st = ST.lock().unwrap();
    let held: Vec<String> = st.owner[..st.ncores]
        .iter()
        .map(|o| o.map_or("-".into(), |i| format!("{:#x}", st.threads[i].handle)))
        .collect();
    let waiting = st.threads.iter().filter(|t| t.waiting).count();
    format!(
        "cores [{}], {waiting} waiting, {} handoffs, {} steals ({} from an equal or better holder, {} from a holder in guest code)",
        held.join(" "),
        HANDOFFS.load(Ordering::Relaxed),
        STEALS.load(Ordering::Relaxed),
        STEALS_ANY.load(Ordering::Relaxed),
        STEALS_GUEST.load(Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_acquire_observes_rotation_and_background_grant() {
        use nxrt::kernel::Scheduler;
        // Exercise the real process-global core table without racing
        // other tests that install their own scheduler or create threads.
        const CHILD: &str = "NXRS_TEST_HANDOFF_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["blocked_acquire_observes_rotation_and_background_grant", "--nocapture"])
                .env(CHILD, "1")
                .env_remove("NXOS_FREE_CORES")
                .env_remove("NXOS_STEAL_ANY_MS")
                .env_remove("NXOS_CORES")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        init(1);
        created(1, 1, 44, 0);
        start(1, 1);
        let (tx, rx) = std::sync::mpsc::channel();
        let workers = [(2, 50), (3, 44)].map(|(id, priority)| {
            created(id as u32, id, priority, 0);
            let tx = tx.clone();
            std::thread::spawn(move || {
                start(id as u32, id);
                {
                    let st = ST.lock().unwrap();
                    assert_eq!(st.owner[0], me());
                    assert_eq!(st.threads.iter().filter(|t| t.core == Some(0)).count(), 1);
                }
                tx.send(id).unwrap();
                Cores.thread_exit(id);
            })
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let mut st = ST.lock().unwrap();
            if st.threads.iter().filter(|t| t.waiting).count() == 2 {
                for t in st.threads.iter_mut().filter(|t| t.waiting) {
                    t.ready_since = Some(Instant::now() - STEAL_ANY);
                }
                break;
            }
            drop(st);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        for expected in [3, 2] {
            Cores.guest_quantum();
            assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), expected);
            assert_eq!(ST.lock().unwrap().owner[0], me());
        }
        Cores.thread_exit(1);
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(STEALS_GUEST.load(Ordering::Relaxed), 0);
        assert_eq!(ST.lock().unwrap().owner[0], None);
    }

    #[test]
    fn a64_callback_reclaims_displaced_core_before_guest_entry() {
        use nxrt::boundary::{call_guest, GuestCall};
        use nxrt::cpu::Cpu;
        use nxrt::dispatch::{Module, Table};
        use nxrt::kernel::Scheduler;
        const CHILD: &str = "NXRS_TEST_A64_CORE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["a64_callback_reclaims_displaced_core_before_guest_entry", "--nocapture"])
                .env(CHILD, "1")
                .env_remove("NXRS_INTERP_ONLY")
                .env_remove("NXOS_FREE_CORES")
                .env_remove("NXOS_CORES")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        const ENTRY: u64 = 0x7A00_0000_0200;
        fn owns_core(depth: u64) -> bool {
            let i = me().unwrap();
            let st = ST.lock().unwrap();
            let t = &st.threads[i];
            st.owner[0] == Some(i) && !t.displaced && t.host.load(Ordering::SeqCst) == depth
        }
        unsafe extern "C" fn guest(c: *mut Cpu) {
            (*c).x[0] = u64::from(owns_core(0));
        }
        unsafe fn host(c: *mut Cpu) {
            assert!(owns_core(1));
            {
                // A peer took the core while we were in HLE and has released it.
                let i = me().unwrap();
                let mut st = ST.lock().unwrap();
                st.threads[i].disp.store(true, Ordering::SeqCst);
                st.threads[i].displaced = true;
                st.owner[0] = None;
            }
            assert_eq!(call_guest(c, ENTRY), GuestCall::Returned);
            assert!(owns_core(1));
        }
        init(1);
        created(1, 1, 44, 0);
        start(1, 1);
        nxrt::dispatch::install(Table::build(vec![Module {
            name: "callback".into(),
            base: ENTRY,
            size: 0x1000,
            addrs: &[ENTRY],
            fns: &[guest],
        }]).unwrap()).unwrap();
        let entry = nxrt::hostfn::register("displaced_callback", host);
        let mut c = Cpu::new_boxed();
        for _ in 0..128 {
            c.x[0] = 0;
            assert_eq!(unsafe { call_guest(&mut *c, entry) }, GuestCall::Returned);
            assert_eq!(c.x[0], 1);
            assert!(c.sj.is_null() && owns_core(0));
        }
        Cores.thread_exit(1);
    }

    #[test]
    fn displaced_host_reacquires_before_reentrant_guest_code() {
        use nxrt::kernel::Scheduler;
        if off() {
            return;
        }
        // Exercise the real TLS/atomics and blocking acquire, without
        // depending on a platform timer to win a racing steal.
        std::thread::spawn(|| {
            let id = u64::MAX - 1;
            created(0xfffe, id, 44, 0);
            start(0xfffe, id);
            let i = me().unwrap();
            Cores.host_enter();
            {
                let mut st = ST.lock().unwrap();
                let core = st.threads[i].core.unwrap();
                assert_eq!(st.owner[core], Some(i));
                st.threads[i].disp.store(true, Ordering::SeqCst);
                st.threads[i].displaced = true;
                // The taker has since released it.
                st.owner[core] = None;
            }
            assert!(Cores.host_suspend());
            {
                let st = ST.lock().unwrap();
                let t = &st.threads[i];
                assert_eq!(t.host.load(Ordering::SeqCst), 0);
                assert!(!t.displaced && !t.disp.load(Ordering::SeqCst));
                assert_eq!(st.owner[t.core.unwrap()], Some(i));
            }
            assert!(!Cores.host_suspend());
            Cores.host_enter();
            Cores.host_leave();
            Cores.thread_exit(id);
            assert!(me().is_none());
        }).join().unwrap();
    }

    #[test]
    fn quantum_preempts_better_and_rotates_only_waiting_equals() {
        let mut st = empty();
        let main = new_thread(&mut st, 44, 0, 1, 1, 1);
        st.threads[main].waiting = true;
        assert!(try_take(&mut st, main));
        let equal = new_thread(&mut st, 44, 0, 1, 2, 2);
        let higher = new_thread(&mut st, 37, 1, 2, 3, 3);
        st.threads[equal].waiting = true;
        st.threads[higher].waiting = true;
        assert!(!should_yield(&st, main, false, true));
        assert!(should_yield(&st, main, true, false));
        st.threads[equal].ready_since = Some(Instant::now() - Duration::from_millis(3));
        assert!(should_yield(&st, main, false, true));
        assert!(!should_yield(&st, main, false, false));
        // After the owner requeues, its earlier table slot must not let
        // it reclaim the core ahead of the peer it just yielded to.
        st.owner[0] = None;
        st.threads[main].core = None;
        st.threads[main].waiting = true;
        st.threads[main].wseq = 2;
        st.threads[equal].wseq = 1;
        assert!(!try_take(&mut st, main));
        assert_eq!(best_waiter(&st, 0), Some(equal));
        st.threads[equal].prio = 45;
        assert!(try_take(&mut st, main));
        assert!(!should_yield(&st, main, false, true));
        st.threads[higher].mask = 1;
        assert!(should_yield(&st, main, false, true));
        st.threads[higher].waiting = false;
        st.threads[main].displaced = true;
        assert!(should_yield(&st, main, false, true));
    }

    #[test]
    fn overdue_background_peer_owns_one_core_before_donor_requeues() {
        let mut st = empty();
        let main = new_thread(&mut st, 44, 0, 1, 1, 1);
        let io = new_thread(&mut st, 50, 0, 1, 2, 2);
        let audio = new_thread(&mut st, 37, 1, 2, 3, 3);
        st.threads[main].waiting = true;
        assert!(try_take(&mut st, main));
        st.threads[io].waiting = true;
        st.threads[audio].waiting = true;
        assert!(!donate(&mut st, main, Some(STEAL_ANY)));
        st.threads[io].ready_since = Some(Instant::now() - STEAL_ANY);
        assert!(!donate(&mut st, main, None));
        assert!(donate(&mut st, main, Some(STEAL_ANY)));
        assert_eq!(st.owner[0], Some(io));
        assert_eq!(st.threads[main].core, None);
        assert!(!st.threads[io].waiting);
        st.threads[main].waiting = true;
        assert!(!try_take(&mut st, main));
        let (id, _) = st.threads[io].borrowed.unwrap();
        st.threads[io].borrowed = Some((id, Instant::now() + Duration::from_secs(10)));
        assert!(!should_yield(&st, io, false, true));
        assert!(should_yield(&st, io, false, false));
        st.threads[audio].mask = 1;
        assert!(should_yield(&st, io, false, true));
        st.threads[audio].waiting = false;
        st.threads[io].borrowed = Some((id, Instant::now()));
        assert!(should_yield(&st, io, false, true));
    }

    #[test]
    fn best_waiter_and_take() {
        let mut st = State {
            threads: vec![],
            owner: [None; MAX_CORES],
            ncores: 3,
            seq: 0,
        };
        let a = new_thread(&mut st, 44, 0, 0, 0x51, 1);
        let b = new_thread(&mut st, 30, 0, 0, 0x52, 2);
        let m = new_thread(&mut st, 40, 1, 0b111, 0x53, 3);
        for (k, s) in [(a, 1), (b, 2), (m, 3)] {
            st.threads[k].waiting = true;
            st.threads[k].wseq = s;
        }
        assert_eq!(best_waiter(&st, 0), Some(b), "priority 30 first");
        assert!(!try_take(&mut st, a), "a better waiter wants core 0");
        assert!(try_take(&mut st, b));
        assert_eq!(st.owner[0], Some(b));
        assert!(try_take(&mut st, m), "core 1 is m's ideal");
        assert_eq!(st.threads[m].core, Some(1));
        assert!(
            !try_take(&mut st, a),
            "core 0 is held and a may run nowhere else"
        );
    }

    fn empty() -> State {
        State {
            threads: vec![],
            owner: [None; MAX_CORES],
            ncores: 3,
            seq: 0,
        }
    }

    /// A finished thread's slot goes to the next thread created: the table no longer grows by one entry per thread
    /// ever created.
    #[test]
    fn a_dead_slot_is_reused() {
        let mut st = empty();
        let a = new_thread(&mut st, 44, 0, 0, 0x51, 0xd000);
        let b = new_thread(&mut st, 44, 0, 0, 0x52, 0xd001);
        st.threads[a].alive = false;
        let c = new_thread(&mut st, 30, 1, 0, 0x53, 0xd002);
        assert_eq!(c, a, "the dead slot");
        assert_eq!(st.threads.len(), 2);
        assert_eq!((st.threads[c].id, st.threads[c].prio, st.threads[c].ideal), (0x53, 30, 1));
        assert_eq!(by_id(&st, 0x52), Some(b));
        assert_eq!(by_id(&st, 0x51), None, "the dead thread is not found");
    }

    /// A handle the guest closed while its thread runs is given to the next thread: that thread's start finds its own
    /// entry (by thread ID), not the running one's, which the lookup by handle found first.
    #[test]
    fn a_reused_handle_finds_the_new_thread() {
        let mut st = empty();
        let old = new_thread(&mut st, 44, 0, 0, 0x51, 0xd000);
        let new = new_thread(&mut st, 30, 0, 0, 0x60, 0xd000);
        assert_ne!(old, new);
        assert_eq!(by_id(&st, 0x60), Some(new));
        assert_eq!(by_id(&st, 0x51), Some(old));
    }
}
