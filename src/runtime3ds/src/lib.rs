//! runtime3ds: the guest CPU host for 3DS titles. The generated C (translator3ds) is written
//! against recomp.h v8; this crate is a host implementing that interface: the run loop over the
//! Entry tables, page-table memory, one host thread per guest thread, the kernel svc table, an
//! ARM11/Thumb-1/VFP interpreter for what the recompiler left, and the hot-set/miss recorder.
//! docs/waves/3DS-W2.md holds the pinned svc/clock/memory facts; the donor's docs/interface.md
//! is the ABI's prose.

pub mod context;
pub mod dispatch;
pub mod hostfast;
pub mod interp;
pub mod mem;
pub mod prof;
pub mod run;
pub mod svc;
pub mod thread;

use context::Context;
use dispatch::Library;
use mem::Memory;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use thread::{GuestThread, ThreadRun, ThreadState, Waiting};

/// how the boot is limited: the wall clock cap decides a clean stop before any instruction
/// budget could
#[derive(Clone)]
pub struct BootOptions {
    /// instructions per slice (the guest tick window follows it)
    pub slice: i32,
    /// wall clock before the boot stops cleanly
    pub time_cap: std::time::Duration,
    /// total instructions before the boot stops cleanly
    pub tick_cap: u64,
    /// the main thread's priority (retail applications start theirs at 0x30)
    pub main_priority: i32,
    /// log every slice's threads (off: only the svc and gap lines)
    pub trace_slices: bool,
}

impl Default for BootOptions {
    fn default() -> BootOptions {
        BootOptions {
            slice: 200_000,
            time_cap: std::time::Duration::from_secs(120),
            tick_cap: 200_000_000,
            main_priority: 0x30,
            trace_slices: false,
        }
    }
}

/// the counters the boot report reads
#[derive(Default)]
pub struct Stats3ds {
    pub svcs: AtomicU64,
    pub interpreted: AtomicU64,
    pub recompiled: AtomicU64,
    pub ticks_answered_in_place: AtomicU64,
    pub gaps: AtomicU64,
}

/// the kernel's objects behind handles
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Object {
    Thread(usize),
    Mutex(usize),
    Semaphore(usize),
    Event(usize),
    Arbiter(usize),
    MemBlock(usize),
    Timer(usize),
    /// the process itself (the `0xFFFF8001` pseudo handle, duplicated)
    Process,
}

struct Mutex3ds {
    /// the thread that holds it, with its count
    locked_by: Option<usize>,
    count: u32,
}

struct Event3ds {
    signaled: bool,
    /// 0 oneshot, 1 sticky, 2 pulse (3dbrew ResetType)
    reset: u32,
    /// a timer's arming: SetTimer and CancelTimer bump it, and a firing thread armed under an
    /// older value leaves without signaling (events keep 0)
    generation: u64,
}

struct Semaphore3ds {
    count: i32,
    max: i32,
}

struct Arbiter3ds {
    /// the waiting thread slots, keyed by the address they arbitrate
    waiters: BTreeMap<u32, Vec<usize>>,
}

struct Kernel {
    threads: Vec<Option<Arc<GuestThread>>>,
    mutexes: Vec<Mutex3ds>,
    events: Vec<Event3ds>,
    semaphores: Vec<Semaphore3ds>,
    arbiters: Vec<Arbiter3ds>,
    blocks: Vec<(u32, u32)>,
    handles: BTreeMap<u32, Object>,
    next_handle: u32,
    next_thread_id: u32,
    /// the TLS slots (0x200 each from `TLS_BASE`) held by live threads; a thread's slot is freed
    /// when it exits and handed to the next new thread, as the kernel's per-process TLS pages do
    tls_used: Vec<bool>,
}

/// the TLS region: 64 pages of eight 0x200-byte slots (slot 0 unused, as before)
pub const TLS_BASE: u32 = 0x1FF8_2000;
pub const TLS_SLOT_SIZE: u32 = 0x200;
pub const TLS_SLOTS: usize = 0x1000 * 64 / TLS_SLOT_SIZE as usize;

/// the lowest free TLS slot (from 1), marked used; `None` when every slot is held
fn take_tls_slot(used: &mut Vec<bool>) -> Option<usize> {
    used.resize(TLS_SLOTS, false);
    let slot = (1..TLS_SLOTS).find(|&s| !used[s])?;
    used[slot] = true;
    Some(slot)
}

/// frees the slot of a thread's TLS address
fn free_tls_slot(used: &mut [bool], tls: u32) {
    let slot = (tls.wrapping_sub(TLS_BASE) / TLS_SLOT_SIZE) as usize;
    if let Some(held) = used.get_mut(slot) {
        *held = false;
    }
}

#[cfg(test)]
mod tls_tests {
    use super::*;

    /// C-44: an exited thread's slot goes to the next thread; 600 threads that come and go
    /// (Moon's local-wireless retries) never run past the region
    #[test]
    fn tls_slots_are_reused_after_a_thread_exits() {
        let mut used = Vec::new();
        assert_eq!(take_tls_slot(&mut used), Some(1), "the main thread");
        assert_eq!(take_tls_slot(&mut used), Some(2));
        for _ in 0..600 {
            let slot = take_tls_slot(&mut used).unwrap();
            assert_eq!(slot, 3, "the freed slot again");
            free_tls_slot(&mut used, TLS_BASE + slot as u32 * TLS_SLOT_SIZE);
        }
        free_tls_slot(&mut used, TLS_BASE + TLS_SLOT_SIZE);
        assert_eq!(take_tls_slot(&mut used), Some(1), "the lowest free slot");
        let mut full = vec![true; TLS_SLOTS];
        assert_eq!(take_tls_slot(&mut full), None, "every slot held");
    }
}

/// a 3DS title's guest process: the code, the memory, the threads, the kernel objects, the
/// svc/gap log. One per boot; `start` runs it headless.
pub struct Process3ds {
    pub library: Mutex<Library>,
    pub memory: Arc<Memory>,
    kernel: Mutex<Kernel>,
    pub stats: Stats3ds,
    cache_ops: AtomicU64,
    tick_counter: AtomicU64,
    /// how far the guest tick runs ahead of the instruction count to keep up with wall time
    tick_offset: AtomicU64,
    /// the bump offset inside the LINEAR window (`Memory::linear_base`), for addr0 = 0 requests
    linear_next: AtomicU64,
    /// the hot-set / miss recorder
    pub recorder: Arc<prof::Recorder>,
    gaps: Mutex<Vec<(String, u64)>>,
    /// every svc run, by number and result, with counts (the boot's svc ledger)
    svc_log: Mutex<Vec<(u32, u32, u64)>>,
    /// interpreter block starts, with counts (where the recompiled code had no entry)
    interp_starts: Mutex<Vec<(u32, u64)>>,
    log: Mutex<Vec<String>>,
    stop: Mutex<Option<String>>,
    options: BootOptions,
    scheduler: &'static dyn thread::Scheduler,
    /// the one application core the guest threads take turns on (3DS-W5, `thread::Core`)
    pub core: thread::Core,
    /// the boot's start, for the wall clock cap
    began: std::time::Instant,
    /// host threads that have returned (the boot waits for them before it reports)
    finished: AtomicU64,
    /// armed timers' firing threads still running (the boot waits for them too)
    timer_threads: AtomicU64,
    /// rung when a timer is set again or cancelled, so its old firing thread leaves at once
    timer_bell: (Mutex<()>, std::sync::Condvar),
}

// safe: the process is shared with the guest threads through the ThreadStates; everything
// mutable sits behind locks
unsafe impl Send for Process3ds {}
unsafe impl Sync for Process3ds {}

/// how the boot ended
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// the guest called ExitProcess
    ExitProcess,
    /// the guest hit svcBreak (an assert), the log carries it
    Break(String),
    /// the wall clock cap
    Time,
    /// the instruction cap
    Ticks,
    /// every thread ended and none can run again
    Idle,
}

/// what a boot reports
#[derive(Debug, Clone)]
pub struct BootReport {
    pub program_id: u64,
    pub describe: String,
    pub stop: Stop,
    /// the guest ticks run
    pub ticks: u64,
    /// instructions the recompiled C ran, and the interpreter's (the coverage window)
    pub recompiled: u64,
    pub interpreted: u64,
    /// misses the interpreter logged, and how many sites
    pub misses: u64,
    pub miss_sites: usize,
    pub svcs: u64,
    /// the gap lines, deduped, with counts
    pub gaps: Vec<(String, u64)>,
    /// the svcs run, by number and r0 result, with counts
    pub svcs_seen: Vec<(u32, u32, u64)>,
    /// interpreter block starts, with counts
    pub interp_starts: Vec<(u32, u64)>,
    /// the boot log (entry, threads, svc Breaks, OutputDebugString)
    pub log: Vec<String>,
    /// threads that were created and ran at least one slice
    pub threads_ran: usize,
    /// the ticks the code answered itself (the fast path working)
    pub ticks_answered_in_place: u64,
    pub faults: u64,
    /// the last address that faulted (the first suspect when faults are high)
    pub last_fault: u32,
    pub mmio_reads: u64,
    pub mmio_writes: u64,
    pub watched_writes: u64,
    pub cache_ops: u64,
}

impl Process3ds {
    /// builds a process over the loaded code and the mapped memory; the boot options set the
    /// slice and the caps
    pub fn new(library: Library, memory: Arc<Memory>, options: BootOptions) -> Process3ds {
        Process3ds {
            library: Mutex::new(library),
            memory,
            kernel: Mutex::new(Kernel {
                threads: Vec::new(),
                mutexes: Vec::new(),
                events: Vec::new(),
                semaphores: Vec::new(),
                arbiters: Vec::new(),
                blocks: Vec::new(),
                handles: BTreeMap::new(),
                next_handle: 0x1000,
                next_thread_id: 1,
                tls_used: Vec::new(),
            }),
            stats: Stats3ds::default(),
            cache_ops: AtomicU64::new(0),
            tick_counter: AtomicU64::new(0),
            tick_offset: AtomicU64::new(0),
            linear_next: AtomicU64::new(0),
            recorder: Arc::new(prof::Recorder::new()),
            gaps: Mutex::new(Vec::new()),
            svc_log: Mutex::new(Vec::new()),
            interp_starts: Mutex::new(Vec::new()),
            log: Mutex::new(Vec::new()),
            stop: Mutex::new(None),
            options,
            scheduler: &thread::NoScheduler,
            core: thread::Core::default(),
            began: std::time::Instant::now(),
            finished: AtomicU64::new(0),
            timer_threads: AtomicU64::new(0),
            timer_bell: (Mutex::new(()), std::sync::Condvar::new()),
        }
    }

    /// installs the scheduler hooks (before the threads start)
    pub fn set_scheduler(&mut self, scheduler: &'static dyn thread::Scheduler) {
        self.scheduler = scheduler;
    }

    /// the guest tick clock: one tick per instruction, claimed in slice windows, never behind
    /// the 3DS system clock. 3DS-W5b: GetSystemTick is the 268,111,856 Hz hardware counter
    /// (3dbrew `SVC` 0x28, Azahar `Timing::GetTicks`), wall time; counting instructions only, a
    /// host running fewer than 268M guest instructions a second made every tick-paced wait (the
    /// title's frame limiter at 0x436968, its logo timer) run slower than real time. A slice's
    /// window starts at the later of the two and runs on with the instructions inside it.
    pub fn tick_claim(&self, slice: u64) -> u64 {
        let counted = self.tick_counter.fetch_add(slice, Ordering::Relaxed);
        let wall = system_ticks(self.began.elapsed());
        let offset = self.tick_offset.fetch_max(wall.saturating_sub(counted), Ordering::Relaxed);
        counted + offset.max(wall.saturating_sub(counted))
    }

    /// svcControlMemory LINEAR with addr0 = 0: bump inside the LINEAR window (0x14000000 or
    /// 0x30000000 by the title's kernel version, `Memory::linear_base`; already mapped Rw as one
    /// region; the kernel picks the address and the title uses it)
    pub fn alloc_linear(&self, size: u32) -> Option<u32> {
        let size = size.next_multiple_of(0x1000) as u64;
        let base = self.memory.linear_base() as u64;
        loop {
            let offset = self.linear_next.load(Ordering::Relaxed);
            let current = base + offset;
            let next = offset.checked_add(size)?;
            if next > mem::LINEAR_SIZE as u64 {
                return None;
            }
            if self
                .linear_next
                .compare_exchange(offset, next, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                // the pages are committed and the tables filled now: the generated code hits
                // them directly instead of faulting through the callbacks page by page
                self.memory.populate(current as u32, size as u32);
                return Some(current as u32);
            }
        }
    }

    /// has the boot stopped, and why
    pub fn stopped(&self) -> bool {        self.stop.lock().unwrap().is_some()
    }

    fn stop_reason(&self) -> Option<String> {
        self.stop.lock().unwrap().clone()
    }

    /// ends the boot cleanly, waking every parked thread
    pub fn stop_boot(&self, reason: String) {
        let mut stop = self.stop.lock().unwrap();
        if stop.is_some() {
            return;
        }
        *stop = Some(reason.clone());
        self.say(reason);
        let kernel = self.kernel.lock().unwrap();
        for thread in kernel.threads.iter().flatten() {
            thread.signal(u32::MAX);
        }
    }

    /// a line in the boot log
    pub fn say(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    /// a gap line: deduped, counted (the gap ledger shape os's watch.rs keeps)
    pub fn gap(&self, line: &str) {
        self.stats.gaps.fetch_add(1, Ordering::Relaxed);
        let mut gaps = self.gaps.lock().unwrap();
        for (known, count) in gaps.iter_mut() {
            if known == line {
                *count += 1;
                return;
            }
        }
        gaps.push((line.to_owned(), 1));
    }

    /// the gap ledger so far (a running game's anomaly feed reads it once a second, 3DS-RUN)
    pub fn gaps(&self) -> Vec<(String, u64)> {
        self.gaps.lock().unwrap().clone()
    }

    /// the boot log's lines from index `from` on, and the index after the last
    pub fn log_since(&self, from: usize) -> (Vec<String>, usize) {
        let log = self.log.lock().unwrap();
        (log.get(from..).map(<[String]>::to_vec).unwrap_or_default(), log.len())
    }

    /// how many guest threads were created (the control pipe's `threads` walks them)
    pub fn thread_count(&self) -> usize {
        self.kernel.lock().unwrap().threads.len()
    }

    /// a fresh per-thread miss-log handle
    pub fn miss_log(&self) -> prof::Handle {
        prof::Handle::new(&self.recorder)
    }

    /// one line in the svc ledger (number, r0 result after the handler)
    pub fn note_svc(&self, number: u32, result: u32) {
        let mut log = self.svc_log.lock().unwrap();
        for (known_number, known_result, count) in log.iter_mut() {
            if *known_number == number && *known_result == result {
                *count += 1;
                return;
            }
        }
        log.push((number, result, 1));
    }

    /// notes an interpreter block start; says whether it was the first time
    pub fn note_interp(&self, address: u32) -> bool {
        // D27: only a start in the exe's code is a hint for the next build
        if prof::is_hint(&self.memory, address) {
            self.recorder.hint(address);
        }
        let mut log = self.interp_starts.lock().unwrap();
        for (known, count) in log.iter_mut() {
            if *known == address {
                *count += 1;
                return false;
            }
        }
        log.push((address, 1));
        true
    }

    /// how many interpreter blocks have started (all sites, all times)
    pub fn interp_total(&self) -> u64 {
        self.interp_starts.lock().unwrap().iter().map(|&(_, count)| count).sum()
    }

    /// has this guest thread ended (ExitThread or its entry returned)
    pub fn thread_exited(&self, index: usize) -> bool {
        let kernel = self.kernel.lock().unwrap();
        kernel
            .threads
            .get(index)
            .and_then(|t| t.as_ref())
            .is_some_and(|t| t.state.lock().unwrap().exited)
    }

    /// the wait a thread's kernel record names, if any (a running thread is not waiting)
    pub fn waiting_of(&self, thread: usize) -> Option<Waiting> {
        let kernel = self.kernel.lock().unwrap();
        let thread = kernel.threads.get(thread).and_then(|t| t.as_ref())?;
        let run = thread.state.lock().unwrap();
        if run.exited || run.waiting == Waiting::None {
            return None;
        }
        Some(run.waiting)
    }

    /// a thread's pc, budget and state, for the boot log (None while it has not started)
    pub fn thread_pc(&self, index: usize) -> Option<(u32, i32, u8)> {
        let kernel = self.kernel.lock().unwrap();
        let thread = kernel.threads.get(index).and_then(|t| t.as_ref())?;
        let run = thread.state.lock().unwrap();
        let state = run.state?;
        // safe: the state stays at its heap address for the thread's whole life
        let state = unsafe { &*state };
        Some((state.ctx.r[15], state.ctx.budget, state.ctx.thumb))
    }

    /// a thread's svc trace for the control pipe: (last svc, its call site, its IPC header,
    /// inside it now, svcs made in all); None while it has not started
    pub fn thread_svc(&self, index: usize) -> Option<(u32, u32, u32, bool, u64)> {
        let kernel = self.kernel.lock().unwrap();
        let thread = kernel.threads.get(index).and_then(|t| t.as_ref())?;
        let run = thread.state.lock().unwrap();
        let state = run.state?;
        // safe: the state stays at its heap address for the thread's whole life
        let trace = unsafe { &(*state).svc_trace };
        Some((
            trace.number.load(Ordering::Relaxed),
            trace.site.load(Ordering::Relaxed),
            trace.header.load(Ordering::Relaxed),
            trace.inside.load(Ordering::Relaxed),
            trace.count.load(Ordering::Relaxed),
        ))
    }

    /// the svcs the code answered itself, added up from the settles
    pub fn apply_settled(&self, state: &mut ThreadState, settled: hostfast::Settled) {
        self.stats.ticks_answered_in_place.fetch_add(settled.ticks_answered as u64, Ordering::Relaxed);
        if settled.releases_to_apply > 0 {
            // the code dropped the lent mutex `holding` times; the kernel takes them back
            self.apply_releases(state.thread, settled.releases_to_apply);
        }
        let _ = settled.trail_entries;
    }

    fn apply_releases(&self, thread: usize, mut count: u32) {
        let targets: Vec<usize> = {
            let kernel = self.kernel.lock().unwrap();
            kernel
                .mutexes
                .iter()
                .enumerate()
                .filter(|(_, mutex)| mutex.locked_by == Some(thread))
                .map(|(index, _)| index)
                .collect()
        };
        for index in targets {
            if count == 0 {
                return;
            }
            let (handle, freed) = {
                let mut kernel = self.kernel.lock().unwrap();
                let mutex = &mut kernel.mutexes[index];
                let taken = count.min(mutex.count);
                mutex.count -= taken;
                count -= taken;
                let freed = mutex.count == 0;
                if freed {
                    mutex.locked_by = None;
                }
                let handle = kernel
                    .handles
                    .iter()
                    .find(|(_, object)| **object == Object::Mutex(index))
                    .map(|(&handle, _)| handle)
                    .unwrap_or(0);
                (handle, freed)
            };
            if freed {
                self.wake_mutex_waiters(handle);
            }
        }
    }

    /// the svc entry the Host callback reaches
    pub fn svc_exec(&self, state: &mut ThreadState, number: u32) {
        svc::dispatch(self, state, number);
    }

    /// the bytes mapped in the application region (the GetSystemInfo answer the heap sizing uses)
    pub fn used_application_bytes(&self) -> u32 {
        self.memory.regions().iter().map(|&(_, size, ..)| size).sum()
    }

    // ---------- threads ----------

    /// the main guest thread at entry, then every guest thread: one host thread each
    pub fn boot(&self, entry: u32, stack_top: u32, stack_size: u32) -> Result<(), String> {
        self.memory
            .map(
                TLS_BASE,
                0x1000 * 64,
                mem::Perm::Rw,
                mem::State::Private,
                mem::Kind::Tls,
            )
            .map_err(|e| format!("the TLS region did not map, {e}"))?;
        let index = self.create_thread(entry, 0, stack_top, self.options.main_priority)
            .ok_or("the main thread did not start")?;
        self.say(format!("main thread at {entry:#x}, stack {stack_top:#x}-{:#x}, priority {:#x}", stack_top - stack_size, self.options.main_priority));
        let _ = index;
        Ok(())
    }

    /// registers a thread and starts its host thread; returns the handle
    fn create_thread(&self, entry: u32, arg: u32, stack_top: u32, priority: i32) -> Option<u32> {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.threads.len();
        let id = kernel.next_thread_id;
        // 3DS-MOON5 (C-44): a slot per thread index ran past the region after 511 threads (Moon's
        // local-wireless retries in the field start one a try), and the next threads' TLS read
        // zeros: every IPC from them was command 0 on session 0. Slots are reused once freed,
        // zeroed for the new thread (Azahar zeroes a thread's TLS entry when it creates one)
        let Some(slot) = take_tls_slot(&mut kernel.tls_used) else {
            drop(kernel);
            self.gap(&format!("CreateThread at {entry:#x}: every TLS slot ({TLS_SLOTS}) is held by a live thread"));
            return None;
        };
        kernel.next_thread_id += 1;
        let tls = TLS_BASE + slot as u32 * TLS_SLOT_SIZE;
        self.memory.write_bytes(tls, &[0u8; TLS_SLOT_SIZE as usize]);
        let thread = Arc::new(GuestThread {
            handle: kernel.next_handle,
            id,
            priority: std::sync::atomic::AtomicI32::new(priority),
            entry,
            arg,
            stack_top,
            tls,
            state: Mutex::new(ThreadRun {
                started: false,
                exited: false,
                waiting: Waiting::None,
                woke_by: None,
                state: None,
            }),
            wake: std::sync::Condvar::new(),
        });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Thread(index));
        kernel.threads.push(Some(thread));
        drop(kernel);
        let process: *const Process3ds = self;
        // safe: the process outlives the boot, which waits on every thread before returning
        let mut state = ThreadState::new(process, index, tls);
        let ctx = &mut state.ctx;
        ctx.r[0] = arg;
        ctx.r[13] = stack_top;
        ctx.r[14] = 0xFFFF_FFFF;
        ctx.r[15] = entry;
        ctx.thumb = (entry & 1) as u8;
        let run_state = ThreadRun {
            started: false,
            exited: false,
            waiting: Waiting::None,
            woke_by: None,
            state: Some(Box::into_raw(state)),
        };
        {
            let kernel = self.kernel.lock().unwrap();
            let thread = kernel.threads[index].as_ref().unwrap();
            *thread.state.lock().unwrap() = run_state;
        }
        let process_ptr = self as *const Process3ds;
        let spawned = {
            let process_ptr = process_ptr as usize;
            std::thread::Builder::new()
                .name(format!("guest-{id}"))
                .stack_size(16 << 20)
                .spawn(move || thread_main(process_ptr, index))
                .is_ok()
        };
        spawned.then_some(handle)
    }

    /// spawns a guest thread from svc CreateThread
    pub fn spawn_guest(&self, entry: u32, arg: u32, stack_top: u32, priority: i32) -> Option<u32> {
        let handle = self.create_thread(entry, arg, stack_top, priority);
        if let Some(handle) = handle {
            self.say(format!("thread {handle:#x} created at {entry:#x}, arg {arg:#x}, stack {stack_top:#x}, priority {priority}"));
            self.scheduler.thread_start(handle, priority);
        }
        handle
    }

    /// marks a thread exited (svc ExitThread)
    pub fn exit_thread(&self, index: usize, at: u32) {
        self.say(format!("thread {index} exited at {at:#x}"));
        self.scheduler.thread_exit(index as u32);
        let mut kernel = self.kernel.lock().unwrap();
        let tls = kernel.threads.get(index).and_then(|t| t.as_ref()).map(|thread| {
            let mut run = thread.state.lock().unwrap();
            run.exited = true;
            run.waiting = Waiting::None;
            thread.tls
        });
        if let Some(tls) = tls {
            free_tls_slot(&mut kernel.tls_used, tls);
        }
        // a thread is a wait object signaled once it is dead (Azahar `Thread::Stop` ->
        // `WakeupAllWaitingThreads`, `Thread::ShouldWait` = status != Dead): every thread
        // waiting on one of its handles wakes, and its wait takes it (`acquire_in`)
        let handles: Vec<u32> = kernel
            .handles
            .iter()
            .filter(|(_, object)| **object == Object::Thread(index))
            .map(|(handle, _)| *handle)
            .collect();
        drop(kernel);
        for handle in handles {
            self.wake_mutex_waiters(handle);
        }
    }

    fn thread_of(&self, index: usize) -> Option<Arc<GuestThread>> {
        self.kernel.lock().unwrap().threads.get(index).and_then(|t| t.as_ref()).cloned()
    }

    /// parks the calling thread (its own host thread) for the wait; wakes when it ends. The
    /// object that signaled the wake, or `None` for a timeout.
    pub fn park_thread(&self, index: usize, waiting: Waiting, ns: Option<u64>) -> Option<u32> {
        static PROBE_PARKS: AtomicU64 = AtomicU64::new(0);
        if std::env::var_os("RUNTIME3DS_PROBE").is_some()
            && PROBE_PARKS.fetch_add(1, Ordering::Relaxed) < 12
        {
            self.say(format!("probe park thread {index}: {waiting:?} timeout {ns:?}"));
        }
        let thread = self.thread_of(index)?;
        {
            let mut run = thread.state.lock().unwrap();
            run.waiting = waiting;
            run.woke_by = None;
        }
        self.park_set(&thread, ns)
    }

    /// parks a thread whose wait the caller already recorded (under the kernel lock, so no
    /// signal can fall between the check and the park); the object that woke it, or `None`
    fn park_set(&self, thread: &GuestThread, ns: Option<u64>) -> Option<u32> {
        self.scheduler.block_enter();
        // 3DS-W5b: the guest's nanoseconds are host nanoseconds (W2-W5 waited 1/100 of them,
        // capped at 2 s: a 16 ms frame wait timed out after 160 us)
        let timeout = ns.map(std::time::Duration::from_nanos);
        // parked inside a slice: the core goes to the other threads until the wait ends
        self.core.release();
        let woke = thread.park_until(timeout);
        self.core.acquire(thread.priority.load(Ordering::Relaxed));
        self.scheduler.block_leave();
        let mut run = thread.state.lock().unwrap();
        run.waiting = Waiting::None;
        run.woke_by = None;
        woke
    }

    /// the thread's kernel id (svc GetThreadId)
    pub fn thread_id_of(&self, handle: u32) -> Option<u32> {
        let kernel = self.kernel.lock().unwrap();
        match kernel.handles.get(&handle)? {
            Object::Thread(index) => Some(kernel.threads.get(*index).and_then(|t| t.as_ref()).map_or(0, |t| t.id)),
            _ => None,
        }
    }

    /// the current priority of the thread in slot `index` (0x30 for a slot without a thread)
    pub fn thread_of_index_priority(&self, index: usize) -> i32 {
        self.thread_of(index).map_or(0x30, |t| t.priority.load(Ordering::Relaxed))
    }

    pub fn priority_of(&self, handle: u32) -> Option<i32> {
        let kernel = self.kernel.lock().unwrap();
        match kernel.handles.get(&handle)? {
            Object::Thread(index) => {
                kernel.threads.get(*index).and_then(|t| t.as_ref()).map(|t| t.priority.load(Ordering::Relaxed))
            }
            _ => None,
        }
    }

    pub fn set_priority(&self, handle: u32, priority: i32) -> bool {
        let kernel = self.kernel.lock().unwrap();
        match kernel.handles.get(&handle) {
            Some(Object::Thread(index)) => {
                if let Some(thread) = kernel.threads.get(*index).and_then(|t| t.as_ref()) {
                    thread.priority.store(priority, Ordering::Relaxed);
                }
                self.scheduler.priority_changed(handle, priority);
                true
            }
            _ => false,
        }
    }

    // ---------- synchronization objects ----------

    pub fn create_mutex(&self, initial: bool, owner: usize) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.mutexes.len();
        kernel.mutexes.push(Mutex3ds { locked_by: initial.then_some(owner), count: initial as u32 });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Mutex(index));
        handle
    }

    /// releases one hold; says whether the kernel did it
    pub fn release_mutex(&self, handle: u32, thread: usize) -> bool {
        let index = {
            let kernel = self.kernel.lock().unwrap();
            match kernel.handles.get(&handle) {
                Some(Object::Mutex(index)) => *index,
                _ => return false,
            }
        };
        let mut kernel = self.kernel.lock().unwrap();
        let mutex = &mut kernel.mutexes[index];
        if mutex.locked_by != Some(thread) {
            return false;
        }
        mutex.count -= 1;
        let freed = mutex.count == 0;
        if freed {
            mutex.locked_by = None;
        }
        drop(kernel);
        if freed {
            self.wake_mutex_waiters(handle);
        }
        true
    }

    /// wakes threads parked on a mutex that just freed (or a semaphore that was released); each
    /// woken thread then tries to take it and parks again if another thread got there first
    fn wake_mutex_waiters(&self, handle: u32) {
        let kernel = self.kernel.lock().unwrap();
        for thread in kernel.threads.iter().flatten() {
            let mut run = thread.state.lock().unwrap();
            if let Waiting::Object { objects, count, .. } = run.waiting {
                if objects[..count].contains(&handle) {
                    run.woke_by = Some(handle);
                    run.waiting = Waiting::None;
                    drop(run);
                    thread.wake.notify_all();
                }
            }
        }
    }

    pub fn create_semaphore(&self, initial: u32, max: u32) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.semaphores.len();
        kernel.semaphores.push(Semaphore3ds { count: initial as i32, max: max as i32 });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Semaphore(index));
        handle
    }

    pub fn release_semaphore(&self, handle: u32, count: u32) -> Option<u32> {
        let mut kernel = self.kernel.lock().unwrap();
        let index = match kernel.handles.get(&handle)? {
            Object::Semaphore(index) => *index,
            _ => return None,
        };
        let semaphore = &mut kernel.semaphores[index];
        let old = semaphore.count as u32;
        semaphore.count = (semaphore.count + count as i32).min(semaphore.max);
        drop(kernel);
        // the waiters race for the new count; the losers park again (park_wait)
        self.wake_mutex_waiters(handle);
        Some(old)
    }

    pub fn create_event(&self, reset: u32) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.events.len();
        kernel.events.push(Event3ds { signaled: false, reset, generation: 0 });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Event(index));
        handle
    }

    /// svc SignalEvent (Azahar `Event::Signal` + `WakeupAllWaitingThreads`): a sticky event
    /// wakes every waiter and stays signaled; a pulse event wakes every waiter and resets; a
    /// one-shot event wakes the highest-priority waiter only and is consumed by it, or stays
    /// signaled for the next wait when nobody waits. Waits are recorded under the kernel lock
    /// (`park_wait`), so a signal cannot fall between a wait's check and its park.
    pub fn signal_event(&self, handle: u32) -> bool {
        let mut kernel = self.kernel.lock().unwrap();
        let index = match kernel.handles.get(&handle) {
            Some(Object::Event(index)) => *index,
            _ => return false,
        };
        Self::signal_in(&mut kernel, handle, index);
        true
    }

    /// signals the event or timer at `events[index]` (handle `handle`) by its reset type. A timer
    /// follows the same rules (Azahar `Timer::Signal` + `Timer::WakeupAllWaitingThreads`: every
    /// waiter is resumed while the object stays available, a one-shot timer is consumed by the
    /// wait it satisfies, a pulse timer never stays signaled)
    fn signal_in(kernel: &mut Kernel, handle: u32, index: usize) {
        let reset = kernel.events[index].reset;
        let waiters = Self::waiters_on(kernel, handle);
        let wake: Vec<(Arc<GuestThread>, u32)> = if reset == 0 {
            waiters.into_iter().take(1).collect()
        } else {
            waiters
        };
        for (thread, waited_on) in &wake {
            let mut run = thread.state.lock().unwrap();
            // the handle this waiter holds for the object (a copy a service handed out is
            // another handle to the same event)
            run.woke_by = Some(*waited_on);
            run.waiting = Waiting::None;
            drop(run);
            thread.wake.notify_all();
        }
        kernel.events[index].signaled = match reset {
            // one-shot: consumed by the waiter it woke
            0 => wake.is_empty(),
            // pulse: wakes the current waiters, never stays signaled
            2 => false,
            _ => true,
        };
    }

    /// the threads waiting on `handle` right now, highest priority (lowest number) first, then
    /// by thread order. A wait counts through any handle to the same kernel object (a handle
    /// copied by DuplicateHandle or by an IPC reply's copy descriptor names the same object);
    /// each waiter comes with the handle it waits through.
    fn waiters_on(kernel: &Kernel, handle: u32) -> Vec<(Arc<GuestThread>, u32)> {
        let object = kernel.handles.get(&handle).copied();
        let names = |h: u32| h == handle || (object.is_some() && kernel.handles.get(&h).copied() == object);
        let mut waiters: Vec<(Arc<GuestThread>, u32)> = kernel
            .threads
            .iter()
            .flatten()
            .filter_map(|thread| {
                let run = thread.state.lock().unwrap();
                if run.woke_by.is_some() {
                    return None;
                }
                let Waiting::Object { objects, count, .. } = run.waiting else { return None };
                let waited_on = objects[..count].iter().copied().find(|&h| names(h))?;
                Some((thread.clone(), waited_on))
            })
            .collect();
        waiters.sort_by_key(|(thread, _)| thread.priority.load(Ordering::Relaxed));
        waiters
    }

    pub fn clear_event(&self, handle: u32) -> bool {
        let mut kernel = self.kernel.lock().unwrap();
        let index = match kernel.handles.get(&handle) {
            Some(Object::Event(index)) => *index,
            _ => return false,
        };
        kernel.events[index].signaled = false;
        true
    }

    /// svc CreateTimer (r1 = reset type: 0 one-shot, 1 sticky, 2 pulse), unsignaled and unarmed
    pub fn create_timer(&self, reset: u32) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.events.len();
        kernel.events.push(Event3ds { signaled: false, reset, generation: 0 });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Timer(index));
        handle
    }

    /// bumps a timer's arming (cancelling any armed firing), and wakes its old firing thread so
    /// it leaves; the new generation, or `None` when `handle` is not a timer
    fn rearm_timer(&self, handle: u32) -> Option<u64> {
        let generation = {
            let mut kernel = self.kernel.lock().unwrap();
            let Some(Object::Timer(index)) = kernel.handles.get(&handle).copied() else { return None };
            kernel.events[index].generation += 1;
            kernel.events[index].generation
        };
        let _bell = self.timer_bell.0.lock().unwrap();
        self.timer_bell.1.notify_all();
        Some(generation)
    }

    /// signals the timer if it is still armed as `generation`; false once it was set again,
    /// cancelled or closed
    fn fire_timer(&self, handle: u32, generation: u64) -> bool {
        let mut kernel = self.kernel.lock().unwrap();
        let Some(Object::Timer(index)) = kernel.handles.get(&handle).copied() else { return false };
        if kernel.events[index].generation != generation {
            return false;
        }
        Self::signal_in(&mut kernel, handle, index);
        true
    }

    fn timer_armed(&self, handle: u32, generation: u64) -> bool {
        let kernel = self.kernel.lock().unwrap();
        matches!(kernel.handles.get(&handle), Some(Object::Timer(index)) if kernel.events[*index].generation == generation)
    }

    /// svc SetTimer (Azahar `SVC::SetTimer`, `Timer::Set`): a negative delay is out of range; a
    /// set cancels the previous arming; an initial delay of 0 signals at once, otherwise the timer
    /// signals after `initial` ns, then every `interval` ns when `interval` is not 0. Delays are
    /// on the guest's clock, whose nanoseconds are host nanoseconds (3DS-W5b, as the waits)
    pub fn set_timer(&self, handle: u32, initial: i64, interval: i64) -> u32 {
        if initial < 0 || interval < 0 {
            return svc::R_OUT_OF_RANGE;
        }
        let Some(generation) = self.rearm_timer(handle) else { return svc::R_INVALID_HANDLE };
        let first = if initial == 0 {
            self.fire_timer(handle, generation);
            if interval == 0 {
                return svc::R_OK;
            }
            interval as u64
        } else {
            initial as u64
        };
        self.timer_threads.fetch_add(1, Ordering::AcqRel);
        let process_ptr = self as *const Process3ds as usize;
        let spawned = std::thread::Builder::new()
            .name(format!("timer-{handle:#x}"))
            .spawn(move || timer_main(process_ptr, handle, generation, first, interval as u64))
            .is_ok();
        if !spawned {
            self.timer_threads.fetch_sub(1, Ordering::AcqRel);
            self.gap(&format!("timer {handle:#x}: no host thread could be started to fire it"));
            return svc::R_STUB;
        }
        svc::R_OK
    }

    /// signals event `handle` after `delay` on the guest clock, unless `still_wanted` says no by
    /// then (a service's completion interrupt, e.g. y2r's transfer end); the boot waits for it
    pub fn signal_event_after(&self, handle: u32, delay: std::time::Duration, still_wanted: Box<dyn Fn() -> bool + Send>) {
        self.timer_threads.fetch_add(1, Ordering::AcqRel);
        let process_ptr = self as *const Process3ds as usize;
        let spawned = std::thread::Builder::new()
            .name(format!("event-{handle:#x}"))
            .spawn(move || {
                // safe: start() waits for timer_threads to drain before the process goes away
                let process: &Process3ds = unsafe { &*(process_ptr as *const Process3ds) };
                std::thread::sleep(delay);
                if !process.stopped() && still_wanted() {
                    process.signal_event(handle);
                }
                process.timer_threads.fetch_sub(1, Ordering::AcqRel);
            })
            .is_ok();
        if !spawned {
            self.timer_threads.fetch_sub(1, Ordering::AcqRel);
            self.gap(&format!("event {handle:#x}: no host thread could be started to signal it"));
        }
    }

    /// svc CancelTimer: the armed firing is dropped; the signaled state stays as it is
    pub fn cancel_timer(&self, handle: u32) -> u32 {
        match self.rearm_timer(handle) {
            Some(_) => svc::R_OK,
            None => svc::R_INVALID_HANDLE,
        }
    }

    /// svc ClearTimer: unsignaled; the arming stays
    pub fn clear_timer(&self, handle: u32) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let Some(Object::Timer(index)) = kernel.handles.get(&handle).copied() else { return svc::R_INVALID_HANDLE };
        kernel.events[index].signaled = false;
        svc::R_OK
    }

    pub fn create_memory_block(&self, base: u32, size: u32) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        kernel.blocks.push((base, size));
        let index = kernel.blocks.len() - 1;
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::MemBlock(index));
        handle
    }

    /// the base address and size a memory block handle was created with (svc CreateMemoryBlock;
    /// base 0 for a block a service made)
    pub fn memory_block(&self, handle: u32) -> Option<(u32, u32)> {
        let kernel = self.kernel.lock().unwrap();
        match kernel.handles.get(&handle) {
            Some(Object::MemBlock(index)) => kernel.blocks.get(*index).copied(),
            _ => None,
        }
    }

    pub fn create_arbiter(&self) -> u32 {
        let mut kernel = self.kernel.lock().unwrap();
        let index = kernel.arbiters.len();
        kernel.arbiters.push(Arbiter3ds { waiters: BTreeMap::new() });
        let handle = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(handle, Object::Arbiter(index));
        handle
    }

    /// svc ArbitrateAddress SIGNAL (Azahar `AddressArbiter::ResumeAllThreads` /
    /// `ResumeHighestPriorityThread`): wakes up to `count` threads waiting at the address,
    /// highest priority first; a negative count wakes them all. Only threads still waiting there
    /// are in the list (a timed-out waiter takes itself out), so a stale entry never wakes a
    /// thread that is now waiting on something else. Answers how many threads it woke.
    pub fn arbitrate_signal(&self, handle: u32, address: u32, count: u32) -> usize {
        let mut kernel = self.kernel.lock().unwrap();
        let index = match kernel.handles.get(&handle) {
            Some(Object::Arbiter(index)) => *index,
            _ => return 0,
        };
        let Some(slots) = kernel.arbiters[index].waiters.get(&address).cloned() else { return 0 };
        let mut waiting: Vec<(i32, usize, Arc<GuestThread>)> = slots
            .iter()
            .filter_map(|&slot| {
                let thread = kernel.threads.get(slot).and_then(|t| t.as_ref())?.clone();
                let run = thread.state.lock().unwrap();
                let here = matches!(run.waiting, Waiting::Object { objects, count: 1, .. } if objects[0] == handle)
                    && run.woke_by.is_none();
                drop(run);
                here.then(|| (thread.priority.load(Ordering::Relaxed), slot, thread))
            })
            .collect();
        waiting.sort_by_key(|&(priority, slot, _)| (priority, slot));
        let take = if (count as i32) < 0 { waiting.len() } else { (count as usize).min(waiting.len()) };
        let woken: Vec<usize> = waiting[..take].iter().map(|(_, slot, _)| *slot).collect();
        for (_, _, thread) in &waiting[..take] {
            let mut run = thread.state.lock().unwrap();
            run.woke_by = Some(handle);
            run.waiting = Waiting::None;
            drop(run);
            thread.wake.notify_all();
        }
        let live: Vec<usize> = waiting.iter().map(|(_, slot, _)| *slot).collect();
        if let Some(list) = kernel.arbiters[index].waiters.get_mut(&address) {
            list.retain(|slot| live.contains(slot) && !woken.contains(slot));
        }
        woken.len()
    }

    /// svc ArbitrateAddress wait forms (3dbrew `Multi-threading` §ArbitrateAddress, Azahar
    /// `AddressArbiter::ArbitrateAddress`): WAIT_IF_LESS_THAN parks while the word is below
    /// `value`; DECREMENT_AND_WAIT_IF_LESS_THAN decrements the word and parks only when it was
    /// below `value` (the word is left alone otherwise). The check and the wait are one step under
    /// the kernel lock. Answers `R_OK` (no wait, or woken by a SIGNAL) or `R_TIMEOUT` (the timeout
    /// forms ran out; the thread leaves the address's list).
    pub fn park_arbiter(&self, thread: usize, handle: u32, address: u32, value: u32, decrement: bool, timeout: Option<u64>) -> u32 {
        let Some(guest) = self.thread_of(thread) else { return svc::R_OK };
        let arbiter = {
            let mut kernel = self.kernel.lock().unwrap();
            let Some(Object::Arbiter(index)) = kernel.handles.get(&handle).copied() else {
                return svc::R_INVALID_HANDLE;
            };
            let current = self.memory.read32(address);
            if (current as i32) >= (value as i32) {
                return svc::R_OK;
            }
            if decrement {
                self.memory.write32(address, current.wrapping_sub(1));
            }
            if timeout == Some(0) {
                return svc::R_TIMEOUT;
            }
            kernel.arbiters[index].waiters.entry(address).or_default().push(thread);
            let mut run = guest.state.lock().unwrap();
            run.waiting = Waiting::Object { objects: [handle, 0, 0, 0, 0, 0, 0, 0], count: 1, timeout };
            run.woke_by = None;
            index
        };
        let woke = self.park_set(&guest, timeout);
        if woke == Some(handle) {
            return svc::R_OK;
        }
        // a timeout (or the boot's stop): out of the address's list
        let mut kernel = self.kernel.lock().unwrap();
        if let Some(list) = kernel.arbiters[arbiter].waiters.get_mut(&address) {
            list.retain(|&slot| slot != thread);
        }
        svc::R_TIMEOUT
    }

    /// svc WaitSynchronization1/N (waitAll = 0), kernel ABI (3dbrew `SVC`, Citra's
    /// `WaitSynchronizationN`): the first object that is ready is *acquired* (a one-shot event
    /// resets, a mutex is taken, a semaphore decremented) and answers `r0 = 0`, `r1 = its index`;
    /// otherwise the thread parks, and a wake answers the same for the object that signaled it,
    /// a timeout answers `r0 = 0x09401BFE`, `r1 = -1`. Says whether the thread parked.
    pub fn park_wait(&self, thread: usize, handles: &[u32], ctx: &mut Context, ns: u64) -> bool {
        let take = handles.len().min(8);
        let mut parked = false;
        let Some(guest) = self.thread_of(thread) else {
            ctx.r[0] = svc::R_TIMEOUT;
            ctx.r[1] = u32::MAX;
            return false;
        };
        loop {
            // the check and the wait's record are one step under the kernel lock: a signal
            // either finds the object ready here or finds this thread waiting (W3 left a window
            // between them where a signal was lost)
            let timeout = ((ns as i64) >= 0).then_some(ns);
            {
                let mut kernel = self.kernel.lock().unwrap();
                if let Some(i) = handles[..take].iter().position(|&handle| acquire_in(&mut kernel, handle, thread)) {
                    ctx.r[0] = svc::R_OK;
                    ctx.r[1] = i as u32;
                    return parked;
                }
                if ns == 0 {
                    // a poll: nothing ready
                    ctx.r[0] = svc::R_TIMEOUT;
                    ctx.r[1] = u32::MAX;
                    return parked;
                }
                let mut objects = [0u32; 8];
                objects[..take].copy_from_slice(&handles[..take]);
                let mut run = guest.state.lock().unwrap();
                run.waiting = Waiting::Object { objects, count: take, timeout };
                run.woke_by = None;
            }
            parked = true;
            let woke = self.park_set(&guest, timeout);
            let Some(object) = woke else {
                ctx.r[0] = svc::R_TIMEOUT;
                ctx.r[1] = u32::MAX;
                return parked;
            };
            let Some(i) = handles[..take].iter().position(|&handle| handle == object) else {
                // woken by something it was not waiting on (the boot's stop): a timeout answer
                ctx.r[0] = svc::R_TIMEOUT;
                ctx.r[1] = u32::MAX;
                return parked;
            };
            // a signal_event wake already consumed a one-shot event for its waiters; a mutex or
            // semaphore is raced for and taken here, or the wait parks again
            if self.is_event(object) || self.try_acquire(object, thread) {
                ctx.r[0] = svc::R_OK;
                ctx.r[1] = i as u32;
                return parked;
            }
            if self.stopped() {
                ctx.r[0] = svc::R_TIMEOUT;
                ctx.r[1] = u32::MAX;
                return parked;
            }
        }
    }

    /// the current-process pseudo handle, or a duplicate of it
    pub fn is_process_handle(&self, handle: u32) -> bool {
        handle == 0xFFFF_8001
            || matches!(self.kernel.lock().unwrap().handles.get(&handle), Some(Object::Process))
    }

    fn is_event(&self, handle: u32) -> bool {
        matches!(self.kernel.lock().unwrap().handles.get(&handle), Some(Object::Event(_) | Object::Timer(_)))
    }

    /// takes the object if it is ready right now: a signaled event (a one-shot one resets), a
    /// free-or-own mutex (taken: owner + count), a semaphore with a count (decremented), an
    /// ended thread, a signaled timer
    pub fn try_acquire(&self, handle: u32, thread: usize) -> bool {
        acquire_in(&mut self.kernel.lock().unwrap(), handle, thread)
    }

    pub fn close_handle(&self, handle: u32) -> bool {
        self.kernel.lock().unwrap().handles.remove(&handle).is_some()
    }

    pub fn duplicate_handle(&self, handle: u32, thread: usize) -> Option<u32> {
        // 0xFFFF8000 / 0xFFFF8001 are the kernel's aliases for the calling thread and process
        let object = match handle {
            0xFFFF_8000 => Object::Thread(thread),
            0xFFFF_8001 => Object::Process,
            _ => *self.kernel.lock().unwrap().handles.get(&handle)?,
        };
        let mut kernel = self.kernel.lock().unwrap();
        let copy = kernel.next_handle;
        kernel.next_handle += 1;
        kernel.handles.insert(copy, object);
        Some(copy)
    }

    /// the report
    pub fn report(&self, program_id: u64, describe: String) -> BootReport {
        let stop_reason = self.stop_reason();
        let stop = match stop_reason {
            Some(reason) if reason.contains("ExitProcess") => Stop::ExitProcess,
            Some(reason) if reason.contains("svcBreak") => Stop::Break(reason),
            Some(reason) if reason.contains("instruction cap") => Stop::Ticks,
            Some(reason) if reason.contains("wall clock") => Stop::Time,
            Some(reason) if reason.contains("every guest thread ended") => Stop::Idle,
            Some(other) => Stop::Break(other),
            None => Stop::Idle,
        };
        let misses = self.recorder.addresses();
        let stats = self.memory.stats();
        BootReport {
            program_id,
            describe,
            stop,
            ticks: self.tick_counter.load(Ordering::Relaxed),
            recompiled: self.stats.recompiled.load(Ordering::Relaxed),
            interpreted: self.stats.interpreted.load(Ordering::Relaxed),
            misses: self.recorder.total(),
            miss_sites: misses.len(),
            svcs: self.stats.svcs.load(Ordering::Relaxed),
            gaps: self.gaps.lock().unwrap().clone(),
            svcs_seen: self.svc_log.lock().unwrap().clone(),
            interp_starts: self.interp_starts.lock().unwrap().clone(),
            log: self.log.lock().unwrap().clone(),
            threads_ran: self.threads_ran(),
            ticks_answered_in_place: self.stats.ticks_answered_in_place.load(Ordering::Relaxed),
            faults: stats.faults,
            last_fault: stats.last_fault,
            mmio_reads: stats.mmio_reads,
            mmio_writes: stats.mmio_writes,
            watched_writes: stats.watched_writes,
            cache_ops: self.cache_ops.load(Ordering::Relaxed),
        }
    }

    fn threads_ran(&self) -> usize {
        self.kernel.lock().unwrap().threads.iter().flatten().filter(|t| t.state.lock().unwrap().started).count()
    }

    /// marks a thread's first slice (the thread itself calls this)
    pub fn mark_started(&self, index: usize) {
        let kernel = self.kernel.lock().unwrap();
        if let Some(thread) = kernel.threads.get(index).and_then(|t| t.as_ref()) {
            let mut run = thread.state.lock().unwrap();
            run.started = true;
            run.waiting = Waiting::None;
        }
    }
}

/// the 3DS system tick rate (3dbrew: the ARM11's 268,111,856 Hz)
pub const SYSTEM_TICK_HZ: u64 = 268_111_856;

/// wall time as 3DS system ticks
pub fn system_ticks(elapsed: std::time::Duration) -> u64 {
    (elapsed.as_nanos() * SYSTEM_TICK_HZ as u128 / 1_000_000_000) as u64
}

/// `Process3ds::try_acquire` under a kernel lock the caller holds
fn acquire_in(kernel: &mut Kernel, handle: u32, thread: usize) -> bool {
    let Some(object) = kernel.handles.get(&handle).copied() else { return false };
    match object {
        Object::Event(index) | Object::Timer(index) => {
            let event = &mut kernel.events[index];
            if !event.signaled {
                return false;
            }
            if event.reset != 1 {
                // one-shot and pulse events and timers are consumed by the wait they satisfy
                event.signaled = false;
            }
            true
        }
        Object::Mutex(index) => {
            let mutex = &mut kernel.mutexes[index];
            if mutex.locked_by.is_some_and(|owner| owner != thread) {
                return false;
            }
            mutex.locked_by = Some(thread);
            mutex.count += 1;
            true
        }
        Object::Semaphore(index) => {
            let semaphore = &mut kernel.semaphores[index];
            if semaphore.count <= 0 {
                return false;
            }
            semaphore.count -= 1;
            true
        }
        Object::Thread(index) => {
            kernel.threads.get(index).and_then(|t| t.as_ref()).is_none_or(|t| t.state.lock().unwrap().exited)
        }
        _ => false,
    }
}

/// an armed timer's firing thread: waits for the due time on the host clock (the guest's
/// nanoseconds), signals, and repeats every `interval` ns for a periodic timer. It leaves when
/// the timer is set again, cancelled or closed, or when the boot stops; the boot waits for it
/// (`timer_threads`), so the process outlives it
fn timer_main(process_ptr: usize, handle: u32, generation: u64, first: u64, interval: u64) {
    // safe: start() waits for timer_threads to drain before the process goes away
    let process: &Process3ds = unsafe { &*(process_ptr as *const Process3ds) };
    let mut due = std::time::Instant::now().checked_add(std::time::Duration::from_nanos(first));
    loop {
        let mut bell = process.timer_bell.0.lock().unwrap();
        let ready = loop {
            if process.stopped() || !process.timer_armed(handle, generation) {
                break false;
            }
            let now = std::time::Instant::now();
            // a delay past the clock's range never comes due: wait for a cancel or the stop
            let wait = match due {
                Some(due) if now >= due => break true,
                Some(due) => (due - now).min(std::time::Duration::from_millis(10)),
                None => std::time::Duration::from_millis(10),
            };
            bell = process.timer_bell.1.wait_timeout(bell, wait).unwrap().0;
        };
        drop(bell);
        if !ready || !process.fire_timer(handle, generation) || interval == 0 {
            break;
        }
        // the next period counts from when this one was due (Azahar subtracts the lateness)
        due = due.and_then(|due| due.checked_add(std::time::Duration::from_nanos(interval)));
    }
    process.timer_threads.fetch_sub(1, Ordering::AcqRel);
}

/// the host thread's loop for one guest thread: slices, parks, exits; the boot waits on the
/// finished count before it reports, so the process outlives every running thread
fn thread_main(process_ptr: usize, index: usize) {
    thread_loop(process_ptr, index);
    // safe: the process outlives the boot (start waits on this count)
    let process: &Process3ds = unsafe { &*(process_ptr as *const Process3ds) };
    process.finished.fetch_add(1, Ordering::Release);
}

fn thread_loop(process_ptr: usize, index: usize) {
    // safe: the process outlives the boot (start waits on it), the ThreadState stays put
    let process: &Process3ds = unsafe { &*(process_ptr as *const Process3ds) };
    let state_ptr = {
        let kernel = process.kernel.lock().unwrap();
        let thread = kernel.threads[index].as_ref().unwrap();
        let run = thread.state.lock().unwrap();
        let state = run.state.unwrap();
        drop(run);
        state
    };
    let state: &'static mut ThreadState = unsafe { Box::leak(Box::from_raw(state_ptr)) };
    state.ctx.read_pages = process.memory.read_table();
    state.ctx.write_pages = process.memory.write_table();
    state.ctx.host = &run::HOST;
    process.mark_started(index);
    process.say(format!("thread {index} entered at {:#x}", state.ctx.r[15]));
    let thread = process.thread_of(index);
    let priority = || thread.as_ref().map_or(0x30, |t| t.priority.load(Ordering::Relaxed));
    // the thread holds the core while it runs (an svc that parks gives it up inside the svc) and
    // keeps it between slices until a thread of its priority or a higher one is ready
    process.core.acquire(priority());
    loop {
        if process.stopped() {
            process.core.release();
            return;
        }
        let outcome = run::run_slice(process, state, process.options.slice);
        match outcome {
            run::SliceOutcome::Continue => {
                if process.tick_counter.load(Ordering::Relaxed) > process.options.tick_cap {
                    process.core.release();
                    process.stop_boot("instruction cap reached".to_owned());
                    return;
                }
                if process.began.elapsed() > process.options.time_cap {
                    process.core.release();
                    process.stop_boot("wall clock cap reached".to_owned());
                    return;
                }
                if process.core.contended(priority()) {
                    process.core.release();
                    process.core.acquire(priority());
                }
            }
            run::SliceOutcome::Parked => {
                // the thread's kernel record says why; park here (off the core) until it ends
                let waiting = process.waiting_of(index);
                let Some(thread) = thread.as_ref() else {
                    process.core.release();
                    return;
                };
                match waiting {
                    Some(Waiting::Sleep { until_signaled }) => {
                        process.core.release();
                        thread.park_until(if until_signaled { None } else { Some(std::time::Duration::from_millis(1)) });
                        process.core.acquire(priority());
                    }
                    Some(Waiting::Object { timeout, .. }) => {
                        process.core.release();
                        thread.park_until(timeout.map(std::time::Duration::from_nanos));
                        process.core.acquire(priority());
                    }
                    Some(Waiting::Exit) | Some(Waiting::None) | None => {
                        // exited or the boot stopped
                        process.core.release();
                        return;
                    }
                }
            }
            run::SliceOutcome::Stopped => {
                process.core.release();
                return;
            }
        }
        if process.waiting_of(index).is_none() && process.stopped() {
            process.core.release();
            return;
        }
    }
}

/// boots a process headless: the main thread, then every guest thread, until the caps or the
/// guest's own exit; waits for the boot to end and reports
pub fn start(process: &Process3ds, program_id: u64, entry: u32, stack_top: u32, stack_size: u32) -> Result<BootReport, String> {
    process.boot(entry, stack_top, stack_size)?;
    let deadline = std::time::Instant::now() + process.options.time_cap;
    loop {
        if process.stopped() {
            break;
        }
        let alive = process
            .kernel
            .lock()
            .unwrap()
            .threads
            .iter()
            .flatten()
            .any(|t| !t.state.lock().unwrap().exited);
        if !alive {
            process.stop_boot("every guest thread ended".to_owned());
            break;
        }
        if std::time::Instant::now() > deadline {
            process.stop_boot("wall clock cap reached".to_owned());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // wait for the guest threads to notice the stop and leave their slice; the process (its
    // Library included) must outlive them, so the report comes after the join
    let wait = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut last_report = std::time::Instant::now();
    loop {
        let total = process.kernel.lock().unwrap().threads.len() as u64;
        if process.finished.load(Ordering::Acquire) >= total && process.timer_threads.load(Ordering::Acquire) == 0 {
            break;
        }
        if last_report.elapsed() >= std::time::Duration::from_secs(1) {
            last_report = std::time::Instant::now();
            for index in 0..total as usize {
                if let Some((pc, budget, thumb)) = process.thread_pc(index) {
                    process.say(format!("thread {index} still at {pc:#x} (thumb {thumb}, budget {budget})"));
                }
            }
        }
        if std::time::Instant::now() > wait {
            process.say("some guest threads were still running at the report".to_owned());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    Ok(process.report(program_id, format!("{}", process.library.lock().unwrap().describe())))
}
