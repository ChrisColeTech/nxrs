//! The A32 run loop and the host the Switch32 code calls back (recomp.h `Host`, switch32.h `Switch32Host`).
//!
//! * A guest thread is a runtime kernel thread; `run_thread` (the kernel's guest runner) gives it a `Thread32`: the
//!   `Switch32` context, its VFP bank (64 words) and FPSCR, TPIDRURO = its TLS page.
//! * `call(addr, args)` runs guest code until it returns to the sentinel in the host window: r15's function is
//!   looked up and run; a stop (`RECOMP_STOPPED`) for the budget or an unwind (the C stack check) goes on from r15.
//! * The host window holds the sentinel and nn::init::Start's two callbacks (A: rtld is done; B: each module's
//!   `DT_INIT`), which the code reaches through `lookup` like any other address.
//! * Memory is identity: a page of a region points at itself in both tables (none in the write table for read-only
//!   segments); any other access is a guest fault, logged, and the thread stops at its next return to the host.
//! * Exclusives are switch32.h's compare-and-swap on those pages: no core lock. The counter is `rt_ticks`.
//! * Every SVC goes through `svc::dispatch` to the runtime's `rt_svc` path (os's handlers when installed) and is
//!   written to the trace; an SVC with no row stops the thread as unknown.

use super::abi::*;
use super::code::{AddrMap, CodeMap};
use super::regions::{HOSTFN_BASE, HOSTFN_END};
use crate::cpu::Cpu;
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

/// Where a host call returns: `call`'s link register.
pub const SENTINEL: u32 = HOSTFN_BASE as u32;
/// nn::init::Start's first callback (rtld initialised) and second (run each module's DT_INIT).
pub const CALLBACK_A: u32 = SENTINEL + 0x10;
pub const CALLBACK_B: u32 = SENTINEL + 0x20;
/// The main thread's entry: the boot (`Boot`), run by the host.
pub const BOOT: u32 = SENTINEL + 0x30;
/// Host calls the guest reaches by address (imports no module defines): `host_slot(i)`, 16 bytes apart.
pub const HOST_SLOTS: u32 = SENTINEL + 0x1000;
/// Where 32-bit tokens for host values start (above the slots; never mapped, never code).
pub const TOKENS: u32 = 0x7F00_0000;

/// The address of host slot `i`.
pub fn host_slot(i: usize) -> u32 {
    let a = HOST_SLOTS as u64 + 16 * i as u64;
    if a >= TOKENS as u64 {
        crate::rt::fatal("a32: the host slots are full");
    }
    a as u32
}

/// A host call's view of the calling thread: its registers and VFP bank (AAPCS32 arguments in, results out) and its
/// kernel state (the 64-bit host function's `Cpu`). Raw, because the host function may call guest code on the same
/// thread (`call_current`), which runs on these registers meanwhile.
pub struct Frame32 {
    t: *mut Thread32,
}

impl Frame32 {
    /// r0-r15.
    ///
    /// # Safety
    /// Not held across a guest call.
    pub unsafe fn r(&mut self) -> &mut [u32; 16] {
        &mut (*self.t).s.ctx.r
    }
    /// The VFP bank: s0-s31 (d0-d15 as pairs), then d16-d31.
    ///
    /// # Safety
    /// Not held across a guest call.
    pub unsafe fn vfp(&mut self) -> &mut [u32; 64] {
        &mut (*self.t).vfp
    }
    /// The thread's kernel state, for the 64-bit host function.
    pub fn cpu(&mut self) -> *mut Cpu {
        // SAFETY: the frame's thread is alive for the call
        unsafe { (*self.t).cpu }
    }
    /// Whether a guest call the host function made stopped or ended the thread (the host function must return).
    pub fn ended(&self) -> bool {
        // SAFETY: as above
        unsafe { (*self.t).stop.is_some() || (*self.t).exited }
    }
    /// Stops the thread (a host call that met a guest fault), at its return to the loop.
    pub fn stop(&mut self, why: String) {
        // SAFETY: as above
        unsafe { (*self.t).stop_with(why) }
    }
}

/// Whether guest code may read (`write` false) or write [a, a+n) (the identity pages).
pub fn mapped(a: u32, n: u32, write: bool) -> bool {
    let Some(p) = PROCESS.get() else { return false };
    let pages = if write { &p.write_pages } else { &p.read_pages };
    if n == 0 {
        return true;
    }
    let Some(last) = a.checked_add(n - 1) else { return false };
    (a >> 12..=last >> 12).all(|pg| pages[pg as usize] != 0)
        && p.code.portable.as_ref().is_none_or(|m| m.allowed(a as u64, n as u64, write))
}

/// A host function the guest reaches: a taken-over function's start or a host slot.
pub type HostCall = Box<dyn Fn(&mut Frame32) + Send + Sync>;

/// A host call by name at a guest address.
pub struct HostEntry {
    pub name: String,
    pub address: u32,
    pub call: HostCall,
}

thread_local! {
    /// The 32-bit thread running on this host thread, for host code that calls guest code (`call_current`).
    static CURRENT: core::cell::Cell<*mut Thread32> = const { core::cell::Cell::new(core::ptr::null_mut()) };
}

/// Whether this host thread runs a 32-bit guest thread.
pub fn on_a32_thread() -> bool {
    !CURRENT.get().is_null()
}

/// Calls guest code at `addr` on the calling 32-bit thread from a host function (r0-r3 = args, the rest on the
/// stack). Returns (r0, r1), or None when the call stopped or ended the thread (the host function must then
/// return at once) or this is not a 32-bit thread.
pub fn call_current(addr: u32, args: &[u32]) -> Option<(u32, u32)> {
    let t = CURRENT.get();
    if t.is_null() {
        return None;
    }
    crate::boundary::in_guest(crate::kernel::sched(), || call_on_thread(t, addr, args))
}

fn call_on_thread(t: *mut Thread32, addr: u32, args: &[u32]) -> Option<(u32, u32)> {
    // SAFETY: the thread's own state; the host function that calls holds no reference into it (Frame32)
    let t = unsafe { &mut *t };
    let p = process();
    let a = addr & !1;
    let ended = if p.hosts.contains_key(&addr) && !(HOSTFN_BASE..HOSTFN_END).contains(&(a as u64)) {
        // a host function calling the guest's own definition of a name it takes over (os's audren wraps the SDK's
        // renderer calls): the original runs, as a 64-bit guest call of the symbol does
        original(p, a, true);
        t.original = addr;
        let e = t.call(addr, args);
        t.original = 0;
        original(p, a, false);
        e
    } else {
        t.call(addr, args)
    };
    match ended {
        Ended::Returned => Some((t.s.ctx.r[0], t.s.ctx.r[1])),
        Ended::Stopped(why) if p.code.portable.is_some() => {
            // Stack validation can fail before the nested run loop starts.
            t.stop_with(why);
            None
        }
        _ => None,
    }
}

/// Lets the taken-over function at `a` run its own code while any host call needs it (counted per address); other
/// threads' direct calls into it run the original meanwhile too (the generated code's flag is per function).
fn original(p: &Process32, a: u32, on: bool) {
    static RUNNING: Mutex<Option<HashMap<u32, u32>>> = Mutex::new(None);
    let mut g = RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let n = g.get_or_insert_with(HashMap::new).entry(a).or_insert(0);
    if on {
        *n += 1;
        if *n == 1 {
            p.code.set_original(a, true);
        }
    } else {
        *n = n.saturating_sub(1);
        if *n == 0 {
            p.code.set_original(a, false);
        }
    }
}

/// Instructions a slice of guest code may run before it comes back to the loop (it then goes on at once).
const BUDGET_SLICE: i32 = 1 << 30;

/// What the boot runs on the main thread.
#[derive(Clone, Debug, Default)]
pub struct Boot {
    /// nn::init::Start(main thread handle, 0, A, B)
    pub start: u32,
    /// each module's DT_INIT, in load order, for callback B
    pub inits: Vec<(String, u32)>,
    /// addresses whose first entry is logged (nninitStartup, nnMain)
    pub watch: Vec<(String, u32)>,
    /// functions the host takes over that return at once (the os layer's argument-less init takeovers: the services
    /// they would connect to are the host's own)
    pub returns: Vec<(String, u32)>,
    /// the modules' global symbols, for naming addresses in the trace
    pub symbols: Vec<(u32, String)>,
    /// host calls whose first call is a milestone (RomFS mount, save mount, hid, vi, nvnBootstrapLoader)
    pub milestones: Vec<String>,
}

impl Boot {
    /// `symbol+offset` of the nearest global symbol at or below `a` (within 64 KiB), else the address alone.
    pub fn name_of(&self, a: u32) -> String {
        let i = self.symbols.partition_point(|s| s.0 <= a);
        match i.checked_sub(1).map(|i| &self.symbols[i]) {
            Some((s, n)) if a - s < 0x1_0000 => format!("{a:#010x} {n}+{:#x}", a - s),
            _ => format!("{a:#010x}"),
        }
    }
}

/// An address with its symbol, for the trace.
fn named(a: u32) -> String {
    PROCESS.get().map_or_else(|| format!("{a:#010x}"), |p| p.boot.name_of(a))
}

/// The process: the code, the page tables, the boot, the trace.
pub struct Process32 {
    pub code: CodeMap,
    read_pages: Box<[usize]>,
    write_pages: Box<[usize]>,
    boot: Boot,
    watch: AddrMap<String>,
    returns: AddrMap<String>,
    hosts: AddrMap<Bound>,
    /// every address `watch`, `returns` or `hosts` holds: the run loop asks this one table at each entry into
    /// generated code, and the three only where it answers yes
    special: AddrMap<()>,
}

/// An installed host entry and its calls so far (the first is traced). A game makes tens of thousands of host
/// calls a frame, so the count takes no lock and no second lookup.
struct Bound {
    entry: HostEntry,
    calls: AtomicU64,
}

static PROCESS: OnceLock<Process32> = OnceLock::new();

/// Mirror the OS memory table while its writer holds the map lock. A guest
/// load need not enter the kernel or lock against another core's loads.
pub fn portable_heap(size: u64) {
    if let Some(m) = PROCESS.get().and_then(|p| p.code.portable.as_ref()) {
        m.resize(size);
    }
}

pub fn portable_permission(a: u64, n: u64, perm: Option<u32>, lent: bool) {
    if let Some(m) = PROCESS.get().and_then(|p| p.code.portable.as_ref()) {
        m.mark(a, n, perm, lent);
    }
}

fn process() -> &'static Process32 {
    PROCESS.get().unwrap_or_else(|| crate::rt::fatal("a32: the process is not installed"))
}

/// The page tables over the readable and writable ranges (base, size, page granular, guest addresses): each entry
/// the host pointer the page's bytes live at — the guest address itself where the map is identity (Windows, Linux),
/// its byte in the backing window where the map is backed (macOS, `BACKING`, docs/43 R19). The generated code
/// reaches memory only through these tables (`recomp.h`'s `mem_span_in`), so this is where the rebasing lands.
pub fn page_tables(readable: &[(u64, u64)], writable: &[(u64, u64)]) -> (Box<[usize]>, Box<[usize]>) {
    let off = super::BACKING.load(std::sync::atomic::Ordering::Relaxed);
    let mut r = vec![0usize; 1 << 20].into_boxed_slice();
    let mut w = vec![0usize; 1 << 20].into_boxed_slice();
    for (table, ranges) in [(&mut r, readable), (&mut w, writable)] {
        for &(base, size) in ranges {
            let (first, end) = (base >> 12, (base + size).div_ceil(0x1000).min(1 << 20));
            for p in first..end {
                table[p as usize] = (p << 12) as usize + off as usize;
            }
        }
    }
    (r, w)
}

/// Installs the process and the kernel's guest runner (once, before the main thread is created). `hosts` are the
/// host calls: one at a host slot is reached by address, one at a module's function takes that function over.
/// Returns the takeovers no generated function starts at (they cannot apply).
pub fn install(
    mut code: CodeMap,
    readable: &[(u64, u64)],
    writable: &[(u64, u64)],
    boot: Boot,
    hosts: Vec<HostEntry>,
) -> Vec<String> {
    let (read_pages, write_pages) = page_tables(readable, writable);
    if let Some(mem) = &mut code.portable {
        mem.bind_pages(&read_pages, &write_pages);
    }
    let watch: AddrMap<String> = boot.watch.iter().map(|(n, a)| (*a, n.clone())).collect();
    let mut missed = vec![];
    let mut returns = AddrMap::default();
    for (name, a) in &boot.returns {
        if code.take_over(*a) {
            returns.insert(*a, name.clone());
        } else {
            missed.push(name.clone());
        }
    }
    let mut by_address = AddrMap::default();
    for h in hosts {
        let in_window = (HOSTFN_BASE..HOSTFN_END).contains(&(h.address as u64));
        if in_window || code.take_over(h.address) {
            by_address.insert(h.address, Bound { entry: h, calls: AtomicU64::new(0) });
        } else {
            missed.push(h.name);
        }
    }
    let special = watch.keys().chain(returns.keys()).chain(by_address.keys()).map(|a| (*a, ())).collect();
    let process = Process32 {
        special,
        code,
        read_pages,
        write_pages,
        boot,
        watch,
        returns,
        hosts: by_address,
    };
    if PROCESS.set(process).is_err() {
        crate::rt::fatal("a32: the process is installed twice");
    }
    crate::kernel::set_guest_runner(run_thread);
    missed
}

// ---- the trace

struct Trace {
    file: Option<std::fs::File>,
    lines: u64,
    counts: std::collections::BTreeMap<u32, u64>,
    reached: Vec<String>,
    stops: Vec<String>,
}

static TRACE: Mutex<Trace> = Mutex::new(Trace {
    file: None,
    lines: 0,
    counts: std::collections::BTreeMap::new(),
    reached: vec![],
    stops: vec![],
});
/// Lines written in full before only the counts go on (a game's steady state repeats a few SVCs).
const TRACE_LINES: u64 = 20_000;

fn trace() -> std::sync::MutexGuard<'static, Trace> {
    TRACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes the trace to `path` as it happens (a crash keeps what came before it).
pub fn set_trace_file(path: &std::path::Path) -> std::io::Result<()> {
    trace().file = Some(std::fs::File::create(path)?);
    Ok(())
}

/// A line of the trace (also to stderr for the milestones).
pub fn note(line: &str) {
    let mut t = trace();
    t.lines += 1;
    if t.lines <= TRACE_LINES {
        if let Some(f) = t.file.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn milestone(line: String) {
    eprintln!("[a32] {line}");
    note(&format!("=== {line}"));
    trace().reached.push(line);
}

/// What the trace saw: SVC counts by number, the milestones reached, the threads' stops.
pub fn summary() -> (Vec<(u32, u64)>, Vec<String>, Vec<String>) {
    let t = trace();
    let counts: Vec<(u32, u64)> = t.counts.iter().map(|(k, v)| (*k, *v)).collect();
    (counts, t.reached.clone(), t.stops.clone())
}

// ---- the boot's end

static DONE: Mutex<Option<String>> = Mutex::new(None);
static DONE_CV: Condvar = Condvar::new();

fn finish(why: String) {
    let mut d = DONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if d.is_none() {
        *d = Some(why);
        DONE_CV.notify_all();
    }
}

/// Waits until the main thread ends (its reason) or `timeout` passes (None).
pub fn wait_done(timeout: std::time::Duration) -> Option<String> {
    let d = DONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (d, _) = DONE_CV
        .wait_timeout_while(d, timeout, |d| d.is_none())
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    d.clone()
}

// ---- a thread

/// A guest thread's 32-bit state: the context the code gets (first, so `*mut Context` is `*mut Thread32`).
#[repr(C)]
pub struct Thread32 {
    pub s: Switch32,
    pub vfp: [u32; 64],
    pub fpscr: u32,
    /// the kernel's state of this thread (the SVC handlers read and write its x registers)
    cpu: *mut Cpu,
    handle: u32,
    /// why the thread stops (the first fault, an unknown SVC, an INTERPRET or Undefined instruction)
    stop: Option<String>,
    exited: bool,
    /// a taken-over function whose original the next entry runs (`call_current` from its host function)
    original: u32,
    /// wall-ms of the thread's last event that left guest code (an SVC answered, a host call): a guest-only stretch
    /// past the stall limit is named in the trace (a spin the preemption checkpoints never see leave guest code)
    last_event: u64,
    /// wall-ms the stall was last dumped at (one line a second at most)
    stall_dump: u64,
    /// an SVC or a host call ran since the stall watch last read the clock: `last_event` is that reading
    eventful: bool,
    /// entries into generated code since the stall watch last read the clock (`STALL_EVERY`)
    entries: u32,
    portable_entries: u8,
    reservation: Option<(u32, usize, u64)>,
    sampler: Option<Box<super::portable::Sampler>>,
}

/// The stall watch reads the clock once in this many entries into generated code: the read at every entry was a
/// fifth of the main guest thread's CPU time (docs/waves/IOS-IPA.md §8j), and the watch counts seconds.
const STALL_EVERY: u32 = 64;

/// Wall-ms since the process started (the stall watch's clock).
fn guest_ms() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// A guest-only stretch past this (an SVC or a host call would have moved `last_event`) names the spin in the trace.
const STALL_MS: u64 = 3000;

/// How a `call` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Returned,
    Exited,
    Stopped(String),
}

static HOST: Host = Host {
    read8: host_read8,
    read16: host_read16,
    read32: host_read32,
    write8: host_write8,
    write16: host_write16,
    write32: host_write32,
    interpret: host_interpret,
    lookup: host_lookup,
    svc: host_svc_recomp,
};

static HOST32: Switch32Host = Switch32Host { svc: host_svc, counter: host_counter, undefined: host_undefined };

/// Names a thread's guest-only stretch in the trace (the spin's pc and lr, once a second at most).
fn stall_watch(t: &mut Thread32) {
    t.entries += 1;
    if t.entries < STALL_EVERY {
        return;
    }
    t.entries = 0;
    let now = guest_ms();
    if t.eventful {
        t.eventful = false;
        t.last_event = now;
    }
    if now.saturating_sub(t.last_event) > STALL_MS && now.saturating_sub(t.stall_dump) > 1000 {
        t.stall_dump = now;
        let (pc, lr, sp) = (t.s.ctx.r[15] & !1, t.s.ctx.r[14], t.s.ctx.r[13]);
        note(&format!(
            "[t{:x}] guest-only {:.1} s: pc {} lr {} sp {:#010x}",
            t.handle,
            now.saturating_sub(t.last_event) as f64 / 1000.0,
            named(pc),
            named(lr),
            sp
        ));
    }
}

impl Thread32 {
    /// A context over the given page tables: everything zero, VFP state default (FPSCR 0: round to nearest, no
    /// flush), the budget and the code's self-answered SVCs off.
    pub fn new(read_pages: *const usize, write_pages: *const usize, stack_limit: usize) -> Box<Thread32> {
        let mut t = Box::new(Thread32 {
            // SAFETY: Switch32 holds only integers and raw pointers, for which zero is valid; the pointers are set
            // below before the code sees the context.
            s: unsafe { core::mem::zeroed() },
            vfp: [0; 64],
            fpscr: 0,
            cpu: core::ptr::null_mut(),
            handle: 0,
            stop: None,
            exited: false,
            original: 0,
            last_event: 0,
            stall_dump: 0,
            eventful: true,
            entries: 0,
            portable_entries: 0,
            reservation: None,
            sampler: None,
        });
        let ctx = &mut t.s.ctx;
        ctx.read_pages = read_pages as *const *mut u8;
        ctx.write_pages = write_pages as *const *mut u8;
        ctx.host = &HOST;
        ctx.stack_limit = stack_limit;
        ctx.held_floor = i32::MAX;
        ctx.tick_floor = i32::MAX;
        t.s.host = &HOST32;
        t.s.ctx.vfp = t.vfp.as_mut_ptr();
        t.s.ctx.fpscr = &mut t.fpscr;
        t
    }

    fn of<'a>(ctx: *mut Context) -> &'a mut Thread32 {
        // SAFETY: every Context the host hands the code is the first field of a Thread32.
        unsafe { &mut *(ctx as *mut Thread32) }
    }

    fn stop_with(&mut self, why: String) {
        if self.stop.is_none() {
            // in the run's log too (the trace keeps only its first lines)
            eprintln!("[a32] [RED] thread {:#x} stops: {why}", self.handle);
            note(&format!("[t{:x}] STOP {why}", self.handle));
            trace().stops.push(format!("thread {:#x}: {why}", self.handle));
            self.stop = Some(why);
        }
        self.s.ctx.exit = EXIT_UNWIND;
    }

    /// Runs guest code at `addr` (bit 0 Thumb) with r0-r3 = args (the rest pushed on the stack) until it returns to
    /// the sentinel; the registers and flags are as before the call afterwards, apart from r0 and r1 (the result).
    pub fn call(&mut self, addr: u32, args: &[u32]) -> Ended {
        let ctx = &mut self.s.ctx;
        let (saved, flags) = (ctx.r, [ctx.n, ctx.z, ctx.c, ctx.v, ctx.q, ctx.thumb, ctx.ge]);
        let mut sp = ctx.r[13];
        if args.len() > 4 {
            let Some(bytes) = u32::try_from(args.len() - 4).ok().and_then(|n| n.checked_mul(4)) else {
                return Ended::Stopped("callback argument span overflow".into());
            };
            let Some(base) = sp.checked_sub(bytes) else {
                return Ended::Stopped("callback stack underflow".into());
            };
            sp = base & !7;
            if !mapped(sp, bytes, true) || !crate::mem::readable(sp as u64, bytes as u64) {
                return Ended::Stopped(format!("unmapped callback stack {sp:#x}"));
            }
            for (i, a) in args[4..].iter().enumerate() {
                // SAFETY: the thread's own stack, mapped in the write table (the host address via `host_of`, R19).
                unsafe { (super::host_of((sp + 4 * i as u32) as u64) as *mut u32).write_unaligned(*a) };
            }
        }
        for (i, a) in args.iter().take(4).enumerate() {
            ctx.r[i] = *a;
        }
        ctx.r[13] = sp;
        ctx.r[14] = SENTINEL;
        ctx.thumb = (addr & 1) as u8;
        ctx.r[15] = addr & !1;
        let ended = self.run();
        let ctx = &mut self.s.ctx;
        let (r0, r1) = (ctx.r[0], ctx.r[1]);
        ctx.r = saved;
        ctx.r[0] = r0;
        ctx.r[1] = r1;
        [ctx.n, ctx.z, ctx.c, ctx.v, ctx.q, ctx.thumb, ctx.ge] = flags;
        ended
    }

    fn run(&mut self) -> Ended {
        let p = process();
        loop {
            if self.exited {
                return Ended::Exited;
            }
            if let Some(why) = &self.stop {
                return Ended::Stopped(why.clone());
            }
            let ctx = &mut self.s.ctx;
            let pc = ctx.r[15] | ctx.thumb as u32;
            if pc == SENTINEL {
                return Ended::Returned;
            }
            let own = pc == self.original && self.original != 0;
            if own {
                // the host's call of the original: its code, once (a later entry is the host's again)
                self.original = 0;
            }
            // the three tables of addresses that are not plain code, asked only where one of them holds this one
            let special = p.special.contains_key(&pc);
            if special && !own {
                if let Some(name) = p.returns.get(&pc) {
                    // a function the host took over: it unwound to here at its start, with lr its caller's
                    note(&format!("[t{:x}] takeover {name} ({pc:#010x}): returns at once", self.handle));
                    return_to_lr(ctx);
                    continue;
                }
                if let Some(h) = p.hosts.get(&pc) {
                    self.host_call(p, h);
                    continue;
                }
            }
            if let Some(at) = host64_at(pc) {
                self.host64(at);
                continue;
            }
            let code = lookup(p, pc);
            if let Some(mem) = &p.code.portable {
                if code.is_none() {
                    // Short calls and SVCs each end a slice early. Bound
                    // the number of consecutive entries between offers
                    // even when no single call exhausts its op budget.
                    self.portable_entries = self.portable_entries.wrapping_add(1);
                    if self.portable_entries == 0 {
                        crate::kernel::sched().guest_quantum();
                    }
                    self.portable_slice(p, mem, pc);
                    stall_watch(self);
                    continue;
                }
            }
            let Some(code) = code else {
                let lr = ctx.r[14];
                self.stop_with(format!("no code at {} (lr {})", named(pc), named(lr)));
                continue;
            };
            ctx.exit = EXIT_NONE;
            ctx.budget = BUDGET_SLICE;
            // SAFETY: generated code with the context it was written for.
            let ret = unsafe { code(ctx) };
            if ret != RECOMP_STOPPED {
                ctx.thumb = (ret & 1) as u8;
                ctx.r[15] = ret & if ret & 1 != 0 { !1 } else { !3 };
            }
            stall_watch(self);
            // a stop for the budget or the stack check, or after the host's own work: on from r15
        }
    }
}

impl Thread32 {
    fn portable_slice(&mut self, p: &Process32, mem: &super::portable::Mapped, pc: u32) {
        use super::portable::State;
        let c = &self.s.ctx;
        let mut state = State {
            r: c.r,
            n: c.n != 0,
            z: c.z != 0,
            c: c.c != 0,
            v: c.v != 0,
            saturated: c.q != 0,
            q: std::array::from_fn(|i| std::array::from_fn(|j| self.vfp[4 * i + j])),
            tls: c.tls,
            tpidrurw: self.s.tpidrurw,
            fpscr: self.fpscr,
            exclusive: self.reservation,
        };
        state.r[15] = pc;
        let special = |at| at >= HOSTFN_BASE as u32 || p.special.contains_key(&at);
        let stop = if super::portable::Sampler::enabled() {
            let sampler = self.sampler.get_or_insert_with(|| super::portable::Sampler::new(self.handle));
            mem.sampled(&mut state, special, sampler)
        } else {
            mem.run(&mut state, special)
        };
        let c = &mut self.s.ctx;
        c.r = state.r;
        c.q = state.saturated as u8;
        [c.n, c.z, c.c, c.v] = [state.n as u8, state.z as u8, state.c as u8, state.v as u8];
        self.vfp.copy_from_slice(state.q.as_flattened());
        self.s.tpidrurw = state.tpidrurw;
        self.fpscr = state.fpscr;
        self.reservation = state.exclusive;
        match stop {
            Ok(None) => {}
            // SAFETY: this is the same live Thread32 context as the native SVC callback.
            Ok(Some(id)) => unsafe { host_svc(c, id) },
            Err(e) => {
                let at = state.r[15];
                self.stop_with(format!("portable {e:?} at {} word {:08x?} lr {} regs {:08x?}",
                    named(at), mem.fetch(at), named(state.r[14]), state.r));
            }
        }
    }

    /// Runs a host call where the guest entered it (lr = its caller), as `nxrt_host_invoke` runs a 64-bit host
    /// function (panic guard, the scheduler's host section), then returns to lr unless a guest call it made ended
    /// the thread.
    fn host_call(&mut self, p: &Process32, host: &Bound) {
        let h = &host.entry;
        let pc = h.address;
        let lr = self.s.ctx.r[14];
        self.eventful = true;
        if host.calls.fetch_add(1, Ordering::Relaxed) == 0 {
            note(&format!("[t{:x}] host {} ({pc:#010x}) first call, lr {}", self.handle, h.name, named(lr)));
            if p.boot.milestones.contains(&h.name) {
                milestone(format!("host {} (first call, lr {})", h.name, named(lr)));
            }
        }
        let mut frame = Frame32 { t: self };
        let sc = crate::kernel::sched();
        crate::boundary::guard(&h.name, || {
            sc.host_enter();
            (h.call)(&mut frame);
            sc.host_leave();
        });
        if self.stop.is_some() || self.exited {
            return;
        }
        self.s.ctx.r[14] = lr;
        return_to_lr(&mut self.s.ctx);
    }
}

/// The os layer's map from a 32-bit token to the host value it stands for (`hle32::untoken`).
static TOKEN_HOST: OnceLock<fn(u32) -> Option<u64>> = OnceLock::new();

/// Sets the token map: a token that stands for a 64-bit host function's address (`hostfn`) is entered as that
/// function (a thread entry or callback the os layer handed the guest: audren's render thread).
pub fn set_token_resolver(f: fn(u32) -> Option<u64>) {
    let _ = TOKEN_HOST.set(f);
}

/// The 64-bit host function a token at `pc` stands for.
fn host64_at(pc: u32) -> Option<u64> {
    if pc < TOKENS {
        return None;
    }
    TOKEN_HOST.get().and_then(|f| f(pc)).filter(|&a| crate::hostfn::lookup(a).is_some())
}

impl Thread32 {
    /// Runs the 64-bit host function at `at` where the guest entered its token: r0-r3 and four stack words as
    /// x0-x7, x0 back as r0:r1, then returns to lr (as `host_call`).
    fn host64(&mut self, at: u64) {
        let Some(f) = crate::hostfn::lookup(at) else { return };
        let (lr, sp) = (self.s.ctx.r[14], self.s.ctx.r[13]);
        let r = self.s.ctx.r;
        // SAFETY: this thread's own kernel state; the stack words only when mapped
        let c = unsafe { &mut *self.cpu };
        let saved = (c.x, c.pc);
        for i in 0..8 {
            c.x[i] = if i < 4 {
                r[i] as u64
            } else if let Some(a) = sp.checked_add(4 * (i as u32 - 4)).filter(|&a| mapped(a, 4, false)) {
                // SAFETY: a mapped page of the read table (the host address via its entry, R19)
                unsafe {
                    ((process().read_pages[(a >> 12) as usize] + (a & 0xFFF) as usize)
                        as *const u32)
                        .read_unaligned() as u64
                }
            } else {
                0
            };
        }
        c.x[30] = lr as u64;
        c.pc = at;
        let name = crate::hostfn::name_of(at).unwrap_or_default();
        let sc = crate::kernel::sched();
        let cp = c as *mut Cpu;
        crate::boundary::guard(&name, || {
            sc.host_enter();
            // SAFETY: a host function on its thread's own state
            unsafe { f(cp) };
            sc.host_leave();
        });
        let x0 = c.x[0];
        c.x = saved.0;
        c.pc = saved.1;
        if self.stop.is_some() || self.exited {
            return;
        }
        self.s.ctx.r[0] = x0 as u32;
        self.s.ctx.r[1] = (x0 >> 32) as u32;
        self.s.ctx.r[14] = lr;
        return_to_lr(&mut self.s.ctx);
    }
}

/// The host calls the guest made: (name, calls), by name.
pub fn host_calls() -> Vec<(String, u64)> {
    let Some(p) = PROCESS.get() else { return vec![] };
    let mut v: Vec<(String, u64)> = p
        .hosts
        .values()
        .map(|h| (h.entry.name.clone(), h.calls.load(Ordering::Relaxed)))
        .filter(|&(_, n)| n != 0)
        .collect();
    v.sort();
    v
}

/// The function at `pc`: a host stub in the host window, else the code's; the watched addresses are noted.
fn lookup(p: &Process32, pc: u32) -> Option<Code> {
    if let Some(name) = p.watch.get(&pc) {
        static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        let mut s = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !s.contains(&pc) {
            s.push(pc);
            drop(s);
            milestone(format!("reached {name} ({pc:#010x})"));
        }
    }
    if (HOSTFN_BASE..HOSTFN_END).contains(&(pc as u64)) {
        return match pc {
            SENTINEL => Some(stub_sentinel),
            CALLBACK_A => Some(stub_callback_a),
            CALLBACK_B => Some(stub_callback_b),
            _ => None,
        };
    }
    p.code.get(pc)
}

/// Returns to the caller's lr, as `bx lr` does.
fn return_to_lr(ctx: &mut Context) -> u32 {
    let lr = ctx.r[14];
    ctx.thumb = (lr & 1) as u8;
    ctx.r[15] = lr & if lr & 1 != 0 { !1 } else { !3 };
    lr
}

unsafe extern "C" fn stub_sentinel(ctx: *mut Context) -> u32 {
    (*ctx).r[15] = SENTINEL;
    (*ctx).thumb = 0;
    SENTINEL
}

unsafe extern "C" fn stub_callback_a(ctx: *mut Context) -> u32 {
    milestone("nn::init::Start: callback A (rtld initialised)".into());
    return_to_lr(&mut *ctx)
}

unsafe extern "C" fn stub_callback_b(ctx: *mut Context) -> u32 {
    let t = Thread32::of(ctx);
    milestone("nn::init::Start: callback B (the modules' DT_INIT)".into());
    for (name, init) in &process().boot.inits {
        milestone(format!("{name}: DT_INIT {init:#010x}"));
        match t.call(*init, &[]) {
            Ended::Returned => milestone(format!("{name}: DT_INIT returned")),
            e => {
                t.stop_with(format!("{name}: DT_INIT ended {e:?}"));
                return RECOMP_STOPPED;
            }
        }
    }
    return_to_lr(&mut t.s.ctx)
}

/// The kernel's guest runner: a thread of the 32-bit process from its start to its end.
pub fn run_thread(cpu: &mut Cpu, entry: u64, main: bool) {
    let p = process();
    let here = 0u8;
    let sp_now = &here as *const u8 as usize;
    // the host stack is the kernel's (HOST_STACK); keep 8 MiB of it for the host's own calls below the code
    let limit = sp_now.saturating_sub(crate::kernel::HOST_STACK - (8 << 20));
    let mut t = Thread32::new(p.read_pages.as_ptr(), p.write_pages.as_ptr(), limit);
    t.cpu = cpu;
    t.handle = crate::kernel::current_handle().unwrap_or(0);
    t.s.ctx.r[13] = cpu.sp as u32;
    t.s.ctx.tls = cpu.tpidrro as u32;
    CURRENT.set(&mut *t);
    let ended = if main && entry == BOOT as u64 {
        let handle = cpu.x[1] as u32;
        milestone(format!("main thread {handle:#x}: nn::init::Start({handle:#x}, 0, A, B) at {:#010x}", p.boot.start));
        t.call(p.boot.start, &[handle, 0, CALLBACK_A, CALLBACK_B])
    } else {
        note(&format!("[t{:x}] thread starts at {entry:#010x} arg {:#x} sp {:#x}", t.handle, cpu.x[0], cpu.sp));
        t.call(entry as u32, &[cpu.x[0] as u32])
    };
    let why = match &ended {
        Ended::Returned if main => format!("nn::init::Start returned r0 {:#x}", t.s.ctx.r[0]),
        Ended::Returned => "its entry returned (Horizon requires ExitThread)".into(),
        Ended::Exited => "ExitThread".into(),
        Ended::Stopped(why) => format!("stopped: {why}"),
    };
    note(&format!("[t{:x}] thread ends: {why}", t.handle));
    if !matches!(ended, Ended::Exited) {
        eprintln!("[a32] thread {:#x} ends: {why}", t.handle);
    }
    CURRENT.set(core::ptr::null_mut());
    if main || (p.code.portable.is_some() && matches!(ended, Ended::Stopped(_))) {
        finish(why);
    }
}

// ---- the host's callbacks

fn fault(ctx: *mut Context, what: &str, address: u32) {
    let t = Thread32::of(ctx);
    let (pc, lr) = (t.s.ctx.r[15], t.s.ctx.r[14]);
    t.stop_with(format!("guest fault: {what} at {address:#010x} (near pc {}, lr {})", named(pc), named(lr)));
}

unsafe extern "C" fn host_read8(ctx: *mut Context, a: u32) -> u8 {
    fault(ctx, "read8", a);
    0
}
unsafe extern "C" fn host_read16(ctx: *mut Context, a: u32) -> u16 {
    let p = &process().read_pages;
    if a & 0xFFF == 0xFFF && p[(a >> 12) as usize] != 0 && p[((a >> 12) + 1) as usize & 0xFFFFF] != 0 {
        // the two pages' host pointers (their entries, R19): one byte in each
        let b0 = *(p[(a >> 12) as usize] as *const u8).add(0xFFF);
        let b1 = *(p[((a >> 12) + 1) as usize & 0xFFFFF] as *const u8);
        return b0 as u16 | (b1 as u16) << 8;
    }
    fault(ctx, "read16", a);
    0
}
/// A byte of a cross-page access at `a + i`: its page-table index and its offset in that page. `(a + i)` carries
/// into the page index; the page and the offset are never added in one sum (the offset's carry is a page of indices,
/// docs/43 R19).
fn cross_page_byte(a: u32, i: u32) -> (usize, u32) {
    let at = a as u64 + i as u64;
    ((at >> 12) as usize & 0xFFFFF, (a + i) & 0xFFF)
}

unsafe extern "C" fn host_read32(ctx: *mut Context, a: u32) -> u32 {
    let p = &process().read_pages;
    if a & 0xFFF > 0xFFC && p[(a >> 12) as usize] != 0 && p[((a >> 12) + 1) as usize & 0xFFFFF] != 0 {
        let v = 0u32;
        let mut bytes = v.to_le_bytes();
        for (i, b) in bytes.iter_mut().enumerate() {
            let (pg, off) = cross_page_byte(a, i as u32);
            *b = *(p[pg] as *const u8).add(off as usize);
        }
        return u32::from_le_bytes(bytes);
    }
    fault(ctx, "read32", a);
    0
}
unsafe extern "C" fn host_write8(ctx: *mut Context, a: u32, _v: u8) {
    fault(ctx, "write8", a);
}
unsafe extern "C" fn host_write16(ctx: *mut Context, a: u32, v: u16) {
    let p = &process().write_pages;
    if a & 0xFFF == 0xFFF && p[(a >> 12) as usize] != 0 && p[((a >> 12) + 1) as usize & 0xFFFFF] != 0 {
        *(p[(a >> 12) as usize] as *mut u8).add(0xFFF) = v as u8;
        *(p[((a >> 12) + 1) as usize & 0xFFFFF] as *mut u8) = (v >> 8) as u8;
        return;
    }
    fault(ctx, "write16", a);
}
unsafe extern "C" fn host_write32(ctx: *mut Context, a: u32, v: u32) {
    let p = &process().write_pages;
    if a & 0xFFF > 0xFFC && p[(a >> 12) as usize] != 0 && p[((a >> 12) + 1) as usize & 0xFFFFF] != 0 {
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            let (pg, off) = cross_page_byte(a, i as u32);
            *(p[pg] as *mut u8).add(off as usize) = b;
        }
        return;
    }
    fault(ctx, "write32", a);
}

unsafe extern "C" fn host_interpret(ctx: *mut Context, address: u32, opcode: u32) {
    let lr = (*ctx).r[14];
    Thread32::of(ctx).stop_with(format!(
        "INTERPRET at {} opcode {opcode:#010x}, lr {} (no A32 interpreter; NEON sites lower in A32-W4)",
        named(address),
        named(lr)
    ));
}

unsafe extern "C" fn host_undefined(ctx: *mut Context, address: u32, opcode: u32) {
    let lr = (*ctx).r[14];
    Thread32::of(ctx).stop_with(format!("Undefined instruction at {} opcode {opcode:#010x}, lr {}", named(address), named(lr)));
}

unsafe extern "C" fn host_counter(_ctx: *mut Context) -> u64 {
    crate::rt::rt_ticks()
}

unsafe extern "C" fn host_lookup(_ctx: *mut Context, address: u32) -> Option<Code> {
    lookup(process(), address)
}

unsafe extern "C" fn host_svc_recomp(ctx: *mut Context, number: u32) {
    Thread32::of(ctx).stop_with(format!("a 3DS-ABI svc {number:#x} from Switch32 code"));
}

/// A Horizon SVC from the code: r15 is the address after it.
unsafe extern "C" fn host_svc(ctx: *mut Context, number: u32) {
    let t = Thread32::of(ctx);
    let pc = t.s.ctx.r[15].wrapping_sub(if t.s.ctx.thumb != 0 { 2 } else { 4 });
    let before = t.s.ctx.r;
    if number == 0x27 && process().code.portable.is_some()
        && (before[0] == 0 || !mapped(before[0], before[1], false))
    {
        t.stop_with(format!("invalid OutputDebugString span {:#x}+{:#x} at {}", before[0], before[1], named(pc)));
        return;
    }
    // The cap is monotonic. Count every call, but once full don't format
    // registers or take the trace lock again. Never hold it across the SVC.
    let room = {
        let mut t = trace();
        *t.counts.entry(number).or_insert(0) += 1;
        t.lines < TRACE_LINES
    };
    let args = || format!("r0 {:#x} r1 {:#x} r2 {:#x} r3 {:#x} r4 {:#x}", before[0], before[1], before[2], before[3], before[4]);
    match number {
        0x0A => {
            note(&format!("[t{:x}] svc 0x0a ExitThread at {pc:#010x}", t.handle));
            crate::kernel::get().exit_current();
            t.exited = true;
            t.s.ctx.exit = EXIT_UNWIND;
            return;
        }
        0x07 => {
            note(&format!("[t{:x}] svc 0x07 ExitProcess at {pc:#010x}", t.handle));
            t.stop_with("ExitProcess".into());
            finish("ExitProcess".into());
            return;
        }
        0x26 if before[0] & 0x8000_0000 == 0 => {
            // Break: the SDK's abort (the result it passes, when it gave a buffer)
            let res = if before[1] != 0 && before[2] >= 4 && crate::mem::readable(before[1] as u64, 4) {
                (super::host_of(before[1] as u64) as *const u32).read_unaligned()
            } else {
                0
            };
            note(&format!("[t{:x}] svc 0x26 Break at {pc:#010x} {} (result {res:#x})", t.handle, args()));
            t.stop_with(format!("svcBreak reason {:#x} result {res:#x} at {} (lr {})", before[0], named(pc), named(before[14])));
            return;
        }
        _ => {}
    }
    let cpu = t.cpu;
    // the TLS for the 64-bit handlers (the IPC layer reads the command buffer through it): its host address where
    // the map is backed (docs/43 R19); the context's own TLS stays the guest value (TPIDRURO)
    let tls = super::host_of(t.s.ctx.tls as u64);
    t.eventful = true;
    let row = super::svc::dispatch(number, &mut t.s.ctx.r, &mut |x| {
        // SAFETY: this thread's own kernel state, only it uses it
        let c = &mut *cpu;
        c.x[..8].copy_from_slice(x);
        c.tpidrro = tls;
        c.pc = pc as u64;
        crate::svc::nxrt_svc_impl(c, number, pc as u64);
        x.copy_from_slice(&c.x[..8]);
    });
    let Some(row) = row else {
        note(&format!("[t{:x}] svc {number:#04x} UNKNOWN at {pc:#010x} {}", t.handle, args()));
        t.stop_with(format!("unknown svc {number:#x} at {pc:#010x}"));
        return;
    };
    if !room {
        return;
    }
    if number != 0x27 {
        let name = row.name;
        let args = args();
        let r = &t.s.ctx.r;
        note(&format!(
            "[t{:x}] svc {number:#04x} {name} at {pc:#010x} ({args}) -> r0 {:#x} r1 {:#x} r2 {:#x} r3 {:#x}",
            t.handle, r[0], r[1], r[2], r[3]
        ));
    } else {
        let s = std::slice::from_raw_parts(super::host_of(before[0] as u64) as *const u8, before[1].min(4096) as usize);
        note(&format!("[t{:x}] svc 0x27 OutputDebugString: {}", t.handle, String::from_utf8_lossy(s).trim_end()));
    };
}

#[cfg(all(test, target_os = "macos"))]
mod mapped_test;
#[cfg(all(test, target_os = "macos"))]
mod timing_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_svc_trace_keeps_abi_results_and_counts() {
        const CHILD: &str = "NXRS_TEST_TRACE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["capped_svc_trace_keeps_abi_results_and_counts", "--nocapture"])
                .env(CHILD, "1")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        // Isolate the trace and handler globals. Measure the ABI and trace,
        // not a kernel operation, guest execution, or a device deadline.
        crate::svc::set_handler(0x5f, |c, _| {
            assert_eq!(&c.x[..3], &[0xffff8001, 0x1_80001000, 0x2_00000780]);
            c.x[0] = 0xd401;
            true
        });
        let mut cpu = Cpu::new_boxed();
        let mut t = Thread32::new(std::ptr::null(), std::ptr::null(), 0);
        t.cpu = &mut *cpu;
        t.s.ctx.r[15] = 0x1004;
        let path = std::env::temp_dir().join(format!("nxrt-svc-{}.log", std::process::id()));
        set_trace_file(&path).unwrap();
        trace().lines = TRACE_LINES - 1;
        let mut call = || {
            t.s.ctx.r[..5].copy_from_slice(&[0xffff8001, 0x780, 0x80001000, 1, 2]);
            // SAFETY: this context belongs to t, cpu stays live, and this
            // register-only handler never accesses guest memory.
            unsafe { host_svc(&mut t.s.ctx, 0x5f) };
            assert_eq!(&t.s.ctx.r[..5], &[0xd401, 0x780, 0x80001000, 1, 2]);
        };
        call();
        let start = std::time::Instant::now();
        for _ in 0..100_000 {
            call();
        }
        eprintln!("100000 capped A32 SVC dispatches: {:?}", start.elapsed());
        trace().file.take();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("FlushProcessDataCache at 0x00001000"));
        assert!(text.contains("r3 0x1 r4 0x2) -> r0 0xd401"));
        assert_eq!(summary().0, [(0x5f, 100_001)]);
    }

    // the two page-tables tests below set and restore the process-wide `BACKING`: they take the runtime's test lock
    // so they never run against each other
    fn backing_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::SPACE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn page_tables_are_identity_over_the_ranges_only() {
        let _l = backing_lock();
        let (r, w) = page_tables(&[(0x20_0000, 0x3000), (0x8000_0000, 0x1000)], &[(0x20_2000, 0x1000)]);
        assert_eq!(r[0x200], 0x20_0000);
        assert_eq!(r[0x202], 0x20_2000);
        assert_eq!(r[0x203], 0);
        assert_eq!(r[0x8_0000], 0x8000_0000);
        assert_eq!(r[0x1FF], 0, "below the code region");
        assert_eq!(w[0x200], 0, "read-only");
        assert_eq!(w[0x202], 0x20_2000);
    }

    /// A backed map (macOS, docs/43 R19): every entry is the page's byte in the backing window, `guest + BACKING`.
    #[test]
    fn page_tables_translate_over_the_backing() {
        let _l = backing_lock();
        use std::sync::atomic::Ordering;
        let saved = super::super::BACKING.load(Ordering::Relaxed);
        super::super::BACKING.store(0x4000_0000_0000, Ordering::Relaxed);
        let (r, w) = page_tables(&[(0x20_0000, 0x3000)], &[(0x20_2000, 0x1000)]);
        super::super::BACKING.store(saved, Ordering::Relaxed);
        assert_eq!(r[0x200], 0x4000_0000_0000 + 0x20_0000);
        assert_eq!(r[0x202], 0x4000_0000_0000 + 0x20_2000);
        assert_eq!(r[0x203], 0);
        assert_eq!(w[0x200], 0, "read-only");
        assert_eq!(w[0x202], 0x4000_0000_0000 + 0x20_2000);
    }

    /// A cross-page access's bytes: the page index carries from the byte offset (Mario's 0xfff: a heap store at
    /// 0x8db93ffd once read its page as 0x8e — the offset added to the page index in one sum — and its byte landed
    /// at the null region, docs/43 R19).
    #[test]
    fn cross_page_bytes_carry_into_the_page_index() {
        for (a, pg, off) in [
            (0x8db93_ffd, 0x8db94, 0xffd),
            (0x8db93_ffe, 0x8db94, 0xffe),
            (0x8db93_fff, 0x8db94, 0xfff),
            (0x8db94_000, 0x8db94, 0x0),
            (0x0000_fff, 0x1, 0xfff),
        ] {
            for i in 0..4u32 {
                let want_pg = ((a as u64 + i as u64) >> 12) as usize;
                let (got_pg, got_off) = cross_page_byte(a, i);
                assert_eq!((got_pg, got_off), (want_pg, (a + i) & 0xFFF), "a {a:#x} byte {i}");
            }
            let _ = (pg, off);
        }
    }
}
