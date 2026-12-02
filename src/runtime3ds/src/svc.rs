//! svc dispatch: the handler registry and the gap fallback (nxrt's svc.rs discipline, over the
//! `Host::svc` callback), plus the kernel table this wave implements. Named services answer
//! through `SendSyncRequest` (0x32) and `ConnectToPort` (0x2D): both gap-refuse here with the
//! kernel's stubbed-svc result and one logged line per site — os3ds's service lanes (W3) take
//! over from the same registry.

use crate::context::{self, Context};
use crate::hostfast;
use crate::mem::{self, Kind, Perm, State};
use crate::thread::{ThreadState, Waiting};
use crate::Process3ds;
use std::sync::atomic::{AtomicUsize, Ordering};

/// what the real kernel returns for the stubbed svcs (3dbrew `SVC`, "stubbed")
pub const R_STUB: u32 = 0xF8C0_07F4;
/// the kernel's timeout result (3dbrew `SVC` §Kernel error-codes)
pub const R_TIMEOUT: u32 = 0x0940_1BFE;
/// invalid combination (3dbrew, BindInterrupt notes) — the generic argument refusal
pub const R_INVALID: u32 = 0xD8E0_07EE;
/// the success result
pub const R_OK: u32 = 0;
/// 3dbrew: the handle does not name an object of the expected kind
pub const R_INVALID_HANDLE: u32 = 0xD8E0_07F7;
/// Result(OutOfRange 1021, Kernel 1, InvalidArgument 7, Permanent 27): Azahar's
/// `ResultOutOfRangeKernel`, SetTimer's answer to a negative delay
pub const R_OUT_OF_RANGE: u32 = 0xD8E0_07FD;
/// the id GetProcessId answers for the one process this host runs
pub const PROCESS_ID: u32 = 1;

/// a handler an os layer installs ahead of the kernel table (os3ds, W3)
pub type SvcHandler = fn(&Process3ds, &mut Context, u32) -> bool;

static HANDLERS: [AtomicUsize; 256] = [const { AtomicUsize::new(0) }; 256];
static FALLBACK: AtomicUsize = AtomicUsize::new(0);

/// bounded evidence dump for the memory-service calls (RUNTIME3DS_PROBE=1)
static PROBE_LINES: AtomicUsize = AtomicUsize::new(0);
/// the multi-object wait answers logged so far (bounded)
static WAIT_ANSWERS: AtomicUsize = AtomicUsize::new(0);
static ARBITER_LINES: AtomicUsize = AtomicUsize::new(0);

fn probe_svc() -> bool {
    std::env::var_os("RUNTIME3DS_PROBE").is_some()
}

/// the ticks a SIGNAL that woke no thread costs a low-priority caller: the official kernel's
/// 1614, charged from priority 49 as Azahar does (`AddressArbiter::ArbitrateAddress`: "Prevents
/// lag from low priority threads that spam svcArbitrateAddress and wake no threads"; the kernel's
/// threshold is 50, Azahar's 49 because the FMV threads it is for run at 49). The budget counts
/// ticks 1:1 (hostfast), so the spinning thread's slice ends sooner and a higher-priority thread
/// waiting for the core gets it at the slice boundary.
pub const NO_WAKE_SIGNAL_TICKS: i32 = 1614;
pub const NO_WAKE_SIGNAL_PRIORITY: i32 = 49;

pub fn no_wake_signal_cost(woken: usize, priority: i32) -> i32 {
    if woken == 0 && priority >= NO_WAKE_SIGNAL_PRIORITY {
        NO_WAKE_SIGNAL_TICKS
    } else {
        0
    }
}

/// RUNTIME3DS_TRACE_THREAD=<index>: every svc of that thread for its first 400, then one in
/// 20,000 (the boot log; a diagnostic, read once)
fn traced_thread() -> Option<usize> {
    static THREAD: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *THREAD.get_or_init(|| std::env::var("RUNTIME3DS_TRACE_THREAD").ok().and_then(|v| v.parse().ok()))
}

fn probe_line(process: &Process3ds, line: String) {
    if PROBE_LINES.fetch_add(1, Ordering::Relaxed) < 24 {
        process.say(line);
    }
}

/// routes svc `number` to `f` before the kernel table; a later call replaces it
pub fn set_handler(number: u8, f: SvcHandler) {
    HANDLERS[number as usize].store(f as usize, Ordering::Release);
}

/// runs for every svc neither a handler nor the kernel table answers
pub fn set_fallback(f: SvcHandler) {
    FALLBACK.store(f as usize, Ordering::Release);
}

fn handler_of(slot: &AtomicUsize) -> Option<SvcHandler> {
    match slot.load(Ordering::Acquire) {
        0 => None,
        // safe: only set_handler / set_fallback store here, always an SvcHandler
        p => Some(unsafe { core::mem::transmute::<usize, SvcHandler>(p) }),
    }
}

/// the Host::svc callback the generated code and the interpreter both reach
pub(crate) unsafe extern "C" fn svc_callback(ctx: *mut Context, number: u32) {
    let state = unsafe { ThreadState::of(ctx) };
    let process_ptr = state.process;
    // safe: the process outlives the boot, the pointer is a copy
    let process: &Process3ds = unsafe { &*process_ptr };
    process.svc_exec(state, number);
}

/// the tick window a slice opens lives in run.rs; the claim itself is the process's

/// the svc entry: registry first, then the kernel table, then the gap line
pub fn dispatch(process: &Process3ds, state: &mut ThreadState, number: u32) {
    process.stats.svcs.fetch_add(1, Ordering::Relaxed);
    // an svc is an exception: the kernel's return clears the local monitor (CLREX), and a
    // blocking one lets other threads run, so a reservation never survives it
    state.ctx.exclusive = 0;
    let trace = &state.svc_trace;
    trace.number.store(number, Ordering::Relaxed);
    trace.site.store(state.ctx.r[15], Ordering::Relaxed);
    let header = if number == 0x32 { process.memory.read32(state.ctx.tls.wrapping_add(0x80)) } else { 0 };
    trace.header.store(header, Ordering::Relaxed);
    let nth = trace.count.fetch_add(1, Ordering::Relaxed);
    trace.inside.store(true, Ordering::Relaxed);
    if traced_thread() == Some(state.thread) && (nth < 400 || nth.is_multiple_of(20_000)) {
        let r = &state.ctx.r;
        process.say(format!(
            "svc trace thread {} #{nth}: svc {number:#04x} r0 {:#x} r1 {:#x} r2 {:#x} r3 {:#x} site {:#x} lr {:#x}",
            state.thread, r[0], r[1], r[2], r[3], r[15], r[14]
        ));
    }
    let slot = HANDLERS.get((number & 0xFF) as usize).map(handler_of).flatten();
    if let Some(f) = slot {
        if f(process, &mut state.ctx, number) {
            state.svc_trace.inside.store(false, Ordering::Relaxed);
            return;
        }
    }
    kernel(process, state, number);
    state.svc_trace.inside.store(false, Ordering::Relaxed);
    process.note_svc(number, state.ctx.r[0]);
}

/// the kernel table (3dbrew SVC + Kernel ABI, the pinned forms in docs/waves/3DS-W2.md)
fn kernel(process: &Process3ds, state: &mut ThreadState, number: u32) {
    let ctx = &mut state.ctx;
    let me = state.thread;
    match number {
        // ControlMemory: r0 op, r1 addr0, r2 addr1, r3 size, r4 perms -> r0 result, r1 addr
        0x01 => {
            let (op, addr0, _addr1, size, _perms) = (ctx.r[0], ctx.r[1], ctx.r[2], ctx.r[3], ctx.r[4]);
            let (site, link) = (ctx.r[15], ctx.r[14]);
            let operation = op & 0xFF;
            match operation {
                // COMMIT / COMMIT|LINEAR
                3 if op & 0x10000 == 0 => {
                    ctx.r[1] = addr0;
                    ctx.r[0] = commit_result(process, addr0, size, State::Private, Kind::Heap);
                }
                3 => {
                    // LINEAR: the title's LINEAR window (0x14000000 or 0x30000000 by its
                    // kernel version); addr0 = 0 asks the kernel to pick one
                    if addr0 == 0 {
                        match process.alloc_linear(size) {
                            Some(base) => {
                                ctx.r[1] = base;
                                ctx.r[0] = R_OK;
                                process.say(format!("linear alloc {size:#x} at {base:#x}"));
                            }
                            None => {
                                ctx.r[1] = 0;
                                ctx.r[0] = R_INVALID;
                            }
                        }
                    } else {
                        ctx.r[1] = addr0;
                        ctx.r[0] = commit_result(process, addr0, size, State::Continuous, Kind::Linear);
                    }
                }
                // RESERVE: the pages are held by the process but not usable until committed
                2 => {
                    ctx.r[1] = addr0;
                    let state = if op & 0x10000 != 0 { State::Continuous } else { State::Reserved };
                    let kind = if op & 0x10000 != 0 { Kind::Linear } else { Kind::Heap };
                    ctx.r[0] = map_result(process, addr0, size, Perm::Rw, state, kind);
                }
                // FREE of nothing inside the heap or a linear window succeeds (Azahar
                // `Process::HeapFree`/`LinearFree`: `R_SUCCEED_IF(size == 0)` after the range
                // check). Sonic frees 0 bytes at the end of each heap before its first draw
                // (3DS-W5).
                1 if size == 0 => {
                    let in_range = (0x0800_0000..0x1000_0000).contains(&addr0)
                        || (0x1400_0000..=0x1C00_0000).contains(&addr0)
                        || (0x3000_0000..=0x3800_0000).contains(&addr0);
                    ctx.r[1] = addr0;
                    ctx.r[0] = if in_range { R_OK } else { R_INVALID };
                }
                1 => {
                    let freed = process.memory.unmap(addr0, size).is_ok();
                    ctx.r[1] = addr0;
                    ctx.r[0] = if freed { R_OK } else { R_INVALID };
                }
                _ => {
                    process.gap(&format!("svc {number:#04x} ControlMemory op {op:#x} at site {:#x}", ctx.r[15]));
                    ctx.r[0] = R_STUB;
                }
            }
            if ctx.r[0] != R_OK {
                process.gap(&format!(
                    "ControlMemory refused: op {op:#x} addr {addr0:#x} size {size:#x} -> {:#010x} at {:#x} (return {:#x})",
                    ctx.r[0],
                    ctx.r[15],
                    ctx.r[14]
                ));
            }
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc 01: op {op:#x} addr0 {addr0:#x} size {size:#x} perms {:#x} -> r0 {:#010x} r1 {:#x} site {site:#x} lr {link:#x}",
                    ctx.r[4], ctx.r[0], ctx.r[1]
                ));
            }
        }
        // QueryMemory: r2 addr -> r1 base, r2 size, r3 permission, r4 state, r5 page flags
        0x02 => {
            let info = process.memory.query(ctx.r[2]);
            ctx.r[1] = info.base;
            ctx.r[2] = info.size;
            ctx.r[3] = match info.perm {
                Perm::None => 0,
                Perm::R => 1,
                Perm::Rw => 3,
            };
            ctx.r[4] = state_of(info.state);
            ctx.r[5] = 0;
            ctx.r[0] = R_OK;
        }
        // ExitProcess: the boot stops cleanly
        0x03 => {
            process.stop_boot(format!("the guest called ExitProcess at {:#x}", ctx.r[15]));
            ctx.exit = context::EXIT_UNWIND;
        }
        // CreateThread: r0 priority, r1 entry, r2 arg, r3 stack_top, r4 processor -> r1 handle
        0x08 => {
            match process.spawn_guest(ctx.r[1], ctx.r[2], ctx.r[3], ctx.r[0] as i32) {
                Some(handle) => {
                    ctx.r[1] = handle;
                    ctx.r[0] = R_OK;
                }
                None => ctx.r[0] = R_STUB,
            }
        }
        // ExitThread
        0x09 => {
            process.exit_thread(me, ctx.r[15]);
            ctx.exit = context::EXIT_UNWIND;
        }
        // SleepThread: r0-r1 nanoseconds
        0x0A => {
            let ns = (ctx.r[0] as i64) | ((ctx.r[1] as i64) << 32);
            if ns < 0 {
                // a negative sleep waits until something signals the thread (yield forever)
                process.park_thread(me, Waiting::Sleep { until_signaled: true }, None);
            } else {
                process.park_thread(me, Waiting::Sleep { until_signaled: false }, Some(ns as u64));
            }
            ctx.exit = context::EXIT_UNWIND;
        }
        // GetThreadPriority: r1 handle -> r1 priority
        0x0B => {
            let handle = ctx.r[1];
            match process.priority_of(handle) {
                Some(p) => {
                    ctx.r[1] = p as u32;
                    ctx.r[0] = R_OK;
                }
                None => ctx.r[0] = R_STUB,
            }
        }
        // SetThreadPriority: r0 handle, r1 priority
        0x0C => {
            let (handle, priority) = (ctx.r[0], ctx.r[1] as i32);
            ctx.r[0] = if process.set_priority(handle, priority) { R_OK } else { R_STUB };
        }
        // Get/SetThreadIdealProcessor: answered with core 0
        0x0F => {
            ctx.r[1] = 0;
            ctx.r[0] = R_OK;
        }
        0x10 => ctx.r[0] = R_OK,
        // GetCurrentProcessorNumber
        0x11 => ctx.r[0] = 0,
        // CreateMutex: r0 Handle* out, r1 initialLocked -> r1 handle
        0x13 => {
            let initial = ctx.r[1] != 0;
            let handle = process.create_mutex(initial, me);
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        // ReleaseMutex: r0 handle -> r0 result (the donor's in-place release site)
        0x14 => {
            let handle = ctx.r[0];
            let released = process.release_mutex(handle, me);
            if !released {
                // the code answered it itself under the loan; the settle already applied holding
                let lent = ctx.held == handle && ctx.holding > 0;
                if lent {
                    ctx.r[0] = R_OK;
                } else {
                    ctx.r[0] = R_INVALID;
                }
            } else {
                ctx.r[0] = R_OK;
            }
            learn_release_site(ctx, handle);
        }
        // CreateSemaphore: r0 Handle*, r1 initial, r2 max -> r1 handle
        0x15 => {
            let handle = process.create_semaphore(ctx.r[1], ctx.r[2]);
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        // ReleaseSemaphore: r0 count*, r1 handle, r2 releaseCount -> r1 old count
        0x16 => {
            let (handle, count) = (ctx.r[1], ctx.r[2]);
            let old = process.release_semaphore(handle, count);
            if let Some(old) = old {
                ctx.r[1] = old;
                ctx.r[0] = R_OK;
            } else {
                ctx.r[0] = R_STUB;
            }
        }
        // CreateEvent: r0 Handle*, r1 resettype -> r1 handle
        0x17 => {
            let handle = process.create_event(ctx.r[1]);
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        // SignalEvent / ClearEvent: r0 handle
        0x18 => {
            ctx.r[0] = if process.signal_event(ctx.r[0]) { R_OK } else { R_STUB };
        }
        0x19 => {
            ctx.r[0] = if process.clear_event(ctx.r[0]) { R_OK } else { R_STUB };
        }
        // timers (Azahar `timer.cpp`): CreateTimer r1 = reset type -> r1 handle
        0x1A => {
            let handle = process.create_timer(ctx.r[1]);
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        // SetTimer: r0 handle, initial ns in r2:r3, interval ns in r1:r4 (the user-side wrapper
        // loads the stacked interval into r1 and r4, Senran Kagura 2's at 0x107854)
        0x1B => {
            let initial = (ctx.r[2] as u64 | (ctx.r[3] as u64) << 32) as i64;
            let interval = (ctx.r[1] as u64 | (ctx.r[4] as u64) << 32) as i64;
            ctx.r[0] = process.set_timer(ctx.r[0], initial, interval);
        }
        // CancelTimer / ClearTimer: r0 handle
        0x1C => ctx.r[0] = process.cancel_timer(ctx.r[0]),
        0x1D => ctx.r[0] = process.clear_timer(ctx.r[0]),
        // CreateMemoryBlock / MapMemoryBlock / UnmapMemoryBlock: shared memory blocks
        0x1E => {
            let handle = process.create_memory_block(ctx.r[1], ctx.r[2]);
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        0x1F | 0x20 => {
            process.gap(&format!("svc {number:#04x} MapMemoryBlock at {:#x}", ctx.r[15]));
            ctx.r[0] = R_STUB;
        }
        // CreateAddressArbiter: r0 Handle* -> r1 handle
        0x21 => {
            let handle = process.create_arbiter();
            ctx.r[1] = handle;
            ctx.r[0] = R_OK;
        }
        // ArbitrateAddress: r0 handle, r1 addr, r2 type, r3 value, r4-r5 ns
        0x22 => {
            let (handle, address, kind, value) = (ctx.r[0], ctx.r[1], ctx.r[2], ctx.r[3]);
            let ns = (ctx.r[4] as u64) | ((ctx.r[5] as u64) << 32);
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc 22: handle {handle:#x} addr {address:#x} kind {kind} value {value:#x} ns {ns} site {:#x} lr {:#x}",
                    ctx.r[15], ctx.r[14]
                ));
            }
            // 3DS-W5b diagnostics (RUNTIME3DS_ARBITER=1): every arbiter call, bounded
            if std::env::var_os("RUNTIME3DS_ARBITER").is_some() && ARBITER_LINES.fetch_add(1, Ordering::Relaxed) < 600 {
                process.say(format!(
                    "arbiter thread {me}: kind {kind} addr {address:#x} word {:#x} value {:#x} ns {ns:#x} lr {:#x}",
                    process.memory.read32(address), value, ctx.r[14]
                ));
            }
            match kind {
                // SIGNAL
                0 => {
                    let woken = process.arbitrate_signal(handle, address, value);
                    let priority = process.thread_of_index_priority(me);
                    ctx.budget -= no_wake_signal_cost(woken, priority);
                    ctx.r[0] = R_OK;
                }
                // WAIT_IF_LESS_THAN / DECREMENT_AND_WAIT_IF_LESS_THAN, with their timeout forms
                // (3dbrew Multi-threading §enum ArbitrationType: 1 wait, 2 decrement+wait,
                // 3 wait with timeout, 4 decrement+wait with timeout)
                1..=4 => {
                    let decrement = kind == 2 || kind == 4;
                    let timeout = (kind >= 3 && (ns as i64) >= 0).then_some(ns);
                    ctx.r[0] = process.park_arbiter(me, handle, address, value, decrement, timeout);
                    ctx.exit = context::EXIT_UNWIND;
                }
                _ => {
                    ctx.r[0] = R_INVALID;
                }
            }
        }
        // CloseHandle
        0x23 => {
            let handle = ctx.r[0];
            let closed = handle == RESOURCE_LIMIT_HANDLE || process.close_handle(handle);
            ctx.r[0] = if closed { R_OK } else { R_STUB };
        }
        // WaitSynchronization1: r0 handle, r2-r3 timeout
        0x24 => {
            let ns = (ctx.r[2] as u64) | ((ctx.r[3] as u64) << 32);
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc 24: handle {:#x} ns {ns} site {:#x} lr {:#x}",
                    ctx.r[0], ctx.r[15], ctx.r[14]
                ));
            }
            let parked = process.park_wait(me, &[ctx.r[0]], ctx, ns);
            if parked {
                ctx.exit = context::EXIT_UNWIND;
            }
        }
        // WaitSynchronizationN (3dbrew `SVC` 0x25): r0 timeout low, r1 handles*, r2 count,
        // r3 waitAll, r4 timeout high -> r0 result, r1 index. (W2-W5 read the timeout from
        // r4/r5: Sonic's infinite APT wait, r0 = r4 = 0xFFFFFFFF, became a 4.3 s one.)
        0x25 => {
            let (handles_at, count, _wait_all) = (ctx.r[1], ctx.r[2], ctx.r[3]);
            let ns = (ctx.r[0] as u64) | ((ctx.r[4] as u64) << 32);
            let mut handles = [0u32; 8];
            let take = count.min(8) as usize;
            for (i, handle) in handles.iter_mut().take(take).enumerate() {
                *handle = process.memory.read32(handles_at.wrapping_add(4 * i as u32));
            }
            // the lent mutex alone: the code answers it itself once the site is known
            if take == 1 && ctx.wait_at != 0 && ctx.held != 0 && handles[0] == ctx.held {
                ctx.holding += 1;
                ctx.r[0] = R_OK;
                ctx.r[1] = 0;
                return;
            }
            let parked = process.park_wait(me, &handles[..take], ctx, ns);
            if take > 1 && WAIT_ANSWERS.fetch_add(1, Ordering::Relaxed) < 400 {
                // 3DS-W5b: the answer of every multi-object wait (bounded), so a wake can be
                // matched with the signal that caused it
                process.say(format!(
                    "wait answer thread {me}: {:08x?} ns {ns:#x} -> r0 {:#x} index {}",
                    &handles[..take], ctx.r[0], ctx.r[1] as i32
                ));
            }
            if parked {
                ctx.exit = context::EXIT_UNWIND;
            }
        }
        // DuplicateHandle: r1 handle -> r1 copy
        0x27 => {
            let original = ctx.r[1];
            let copy = process.duplicate_handle(original, me);
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc 27: original {original:#x} -> {copy:?} site {:#x} lr {:#x}",
                    ctx.r[15], ctx.r[14]
                ));
            }
            if let Some(copy) = copy {
                ctx.r[1] = copy;
                ctx.r[0] = R_OK;
            } else {
                ctx.r[0] = R_STUB;
            }
        }
        // GetSystemTick: r0-r1 tick (the donor's in-place tick site)
        0x28 => {
            let tick = hostfast::tick_now(ctx);
            ctx.r[0] = tick as u32;
            ctx.r[1] = (tick >> 32) as u32;
            ctx.ticks += 1;
            hostfast::learn_tick_site(ctx, ctx.r[15], ctx.thumb != 0);
        }
        // GetSystemInfo: r1 type, r2 param -> r1-r2 value
        0x2A => {
            let (kind, param) = (ctx.r[1], ctx.r[2]);
            let value = match (kind, param) {
                // 0 param: used memory of the region (0: all, 1: application, ...)
                (0, 1) => process.used_application_bytes() as u64,
                (0, _) => 0,
                _ => {
                    process.gap(&format!("svc 0x2A GetSystemInfo type {kind} param {param}"));
                    ctx.r[0] = R_STUB;
                    return;
                }
            };
            ctx.r[1] = value as u32;
            ctx.r[2] = (value >> 32) as u32;
            ctx.r[0] = R_OK;
        }
        // GetProcessInfo: r1 process, r2 type -> r1-r2 (s64). Type 20 is the offset from the
        // LINEAR window to FCRAM's physical address, which the SDK adds to a LINEAR pointer to
        // give the GPU a physical one (Azahar `svc.cpp` LINEAR_BASE_ADDR_OFFSET: FCRAM_PADDR -
        // the linear heap's address, in u32). Pokémon Moon wrote its virtual addresses into the
        // texture registers while this answered 0 (3DS-MOON3). Types 0 and 2 are the memory in
        // use; the rest stay zeros, each kind named once in the gap ledger.
        0x2B => {
            let kind = ctx.r[2];
            let value: u64 = match kind {
                0 | 2 => process.used_application_bytes() as u64,
                20 => mem::FCRAM.wrapping_sub(process.memory.linear_base()) as u64,
                _ => {
                    process.gap(&format!("svc 0x2B GetProcessInfo type {kind} answered 0"));
                    0
                }
            };
            ctx.r[1] = value as u32;
            ctx.r[2] = (value >> 32) as u32;
            ctx.r[0] = R_OK;
        }
        // GetThreadInfo / GetHandleInfo: answered with zeros (r1-r2)
        0x29 | 0x2C => {
            ctx.r[1] = 0;
            ctx.r[2] = 0;
            ctx.r[0] = R_OK;
        }
        // ConnectToPort: named services are W3's
        0x2D => {
            let name_at = ctx.r[1];
            let mut name = [0u8; 12];
            for (i, byte) in name.iter_mut().enumerate() {
                *byte = process.memory.read8(name_at.wrapping_add(i as u32));
                if *byte == 0 {
                    break;
                }
            }
            let name = core::str::from_utf8(&name).unwrap_or("?").trim_end_matches('\0');
            process.gap(&format!("svc 0x2D ConnectToPort({name:?}) at {:#x}", ctx.r[15]));
            ctx.r[0] = R_STUB;
        }
        // SendSyncRequest: the named-service lane
        0x32 => {
            let session = ctx.r[0];
            process.gap(&format!("svc 0x32 SendSyncRequest(session {session:#x}) at {:#x}", ctx.r[15]));
            ctx.r[0] = R_STUB;
        }
        // GetThreadId: r1 handle -> r1 id
        0x37 => {
            let id = process.thread_id_of(ctx.r[1]).unwrap_or(0);
            ctx.r[1] = id;
            ctx.r[0] = R_OK;
        }
        // GetProcessId: r1 process handle -> r1 process id (the title's wrapper at 0x29FB28
        // reads r1); this host runs one process
        0x35 => {
            if process.is_process_handle(ctx.r[1]) {
                ctx.r[1] = PROCESS_ID;
                ctx.r[0] = R_OK;
            } else {
                ctx.r[0] = R_INVALID_HANDLE;
            }
        }
        // GetResourceLimit: r1 process handle -> r1 limit object handle
        0x38 => {
            let process_handle = ctx.r[1];
            let out = ctx.r[0];
            ctx.r[1] = RESOURCE_LIMIT_HANDLE;
            ctx.r[0] = R_OK;
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc 38: out {out:#x} process {process_handle:#x} -> r0 {:#010x} r1 {:#x} site {:#x} lr {:#x}",
                    ctx.r[0], ctx.r[1], ctx.r[15], ctx.r[14]
                ));
            }
        }
        // GetResourceLimitLimitValues / CurrentValues: r0 s64* values, r1 handle,
        // r2 LimitableResource* names, r3 count
        0x39 | 0x3A => {
            let (out, handle, names_at, count) = (ctx.r[0], ctx.r[1], ctx.r[2], ctx.r[3].min(16));
            let mut dump = String::new();
            for i in 0..count {
                let name = process.memory.read32(names_at.wrapping_add(4 * i));
                // the limits roughly match the exheader's application category; the current
                // values start at zero (nothing is held yet)
                // the commit limit is the memory mode's APPMEMALLOC (config page 0x1FF80040)
                let app_memory = process.memory.read32(0x1FF8_0040);
                let value: u64 = if number == 0x39 { resource_limit(name, app_memory) } else { 0 };
                process.memory.write32(out.wrapping_add(8 * i), value as u32);
                process.memory.write32(out.wrapping_add(8 * i + 4), (value >> 32) as u32);
                dump.push_str(&format!(" [{i}] name {name} -> {value:#x}"));
            }
            ctx.r[0] = R_OK;
            if probe_svc() {
                probe_line(process, format!(
                    "probe svc {number:#04x}: out {out:#x} handle {handle:#x} names {names_at:#x} count {count}{dump} site {:#x} lr {:#x}",
                    ctx.r[15], ctx.r[14]
                ));
            }
        }
        // Break: the guest's assert; the boot stops cleanly with the reason
        0x3C => {
            let reason = ctx.r[0];
            let (r1, r2) = (ctx.r[1], ctx.r[2]);
            process.stop_boot(format!(
                "svcBreak reason {reason} r1 {r1:#x} r2 {r2:#x} at {:#x}",
                ctx.r[15]
            ));
            ctx.exit = context::EXIT_UNWIND;
        }
        // OutputDebugString: the guest's print, into the boot log
        0x3D => {
            let (at, len) = (ctx.r[0], ctx.r[1].min(4096));
            let mut text = Vec::with_capacity(len as usize);
            for i in 0..len {
                text.push(process.memory.read8(at.wrapping_add(i)));
            }
            let line = String::from_utf8_lossy(&text).trim_end_matches('\0').to_owned();
            process.say(format!("guest: {line}"));
            ctx.r[0] = R_OK;
        }
        // the cache maintenance svcs: nothing diverges on this host yet
        0x52 | 0x53 | 0x54 => {
            process.cache_ops.fetch_add(1, Ordering::Relaxed);
            ctx.r[0] = R_OK;
        }
        // KernelSetState: no-op types succeed, the rest gap
        0x7C => {
            ctx.r[0] = R_OK;
        }
        _ => {
            // the registry's fallback first, then the gap line
            if let Some(f) = handler_of(&FALLBACK) {
                if f(process, ctx, number) {
                    return;
                }
            }
            gap_refuse(process, ctx, number);
        }
    }
}

/// the gap refusal: one logged line per site, the kernel's stubbed result in r0
fn gap_refuse(process: &Process3ds, ctx: &mut Context, number: u32) {
    process.gap(&format!(
        "UNIMPL: svc {number:#04x} ({}) at {:#x}",
        svc_name(number),
        ctx.r[15]
    ));
    ctx.r[0] = R_STUB;
}

/// the release site the code just answered in place (under the loan the settle will close)
fn learn_release_site(ctx: &mut Context, handle: u32) {
    if ctx.held == handle && ctx.holding > 0 {
        ctx.release_at = ctx.r[15] | ctx.thumb as u32;
    }
}

/// the MemoryState enum value for the query answer
fn state_of(state: State) -> u32 {
    match state {
        State::Free => 0,
        State::Reserved => 1,
        State::Io => 2,
        State::Static => 3,
        State::Code => 4,
        State::Private => 5,
        State::Shared => 6,
        State::Continuous => 7,
        State::Aliased => 8,
        State::Alias => 9,
        State::AliasCode => 10,
        State::Locked => 11,
    }
}

/// the handle GetResourceLimit hands out (no object behind it; the value svcs answer from the table)
const RESOURCE_LIMIT_HANDLE: u32 = 0x0000_2000;

/// a LimitableResource's limit for this title's category (APPLICATION, exheader `0x36F` = 0):
/// Azahar `ResourceLimitList` sets priority 0x18, commit APPMEMALLOC, thread/event/mutex 0x20,
/// semaphore/timer 0x8, shared memory 0x10, arbiter 0x2 and CPU time preemption disabled.
fn resource_limit(name: u32, app_memory: u32) -> u64 {
    match name {
        0 => 0x18,
        // APPMEMALLOC of the title's memory mode; 64 MiB (Prod) before the config page is set
        1 => u64::from(if app_memory == 0 { 0x0400_0000 } else { app_memory }),
        2..=4 => 0x20,
        5 | 6 => 0x8,
        7 => 0x10,
        8 => 0x2,
        _ => 0,
    }
}

fn map_result(process: &Process3ds, base: u32, size: u32, perm: Perm, state: State, kind: Kind) -> u32 {
    match process.memory.map(base, size, perm, state, kind) {
        Ok(()) => R_OK,
        Err(_) => R_INVALID,
    }
}

/// ControlMemory COMMIT: succeeds inside an existing mapping or as a new one
fn commit_result(process: &Process3ds, base: u32, size: u32, state: State, kind: Kind) -> u32 {
    match process.memory.commit(base, size, Perm::Rw, state, kind) {
        Ok(()) => R_OK,
        Err(_) => R_INVALID,
    }
}

/// the svc's name for the gap lines
pub fn svc_name(number: u32) -> &'static str {
    match number {
        0x01 => "ControlMemory",
        0x02 => "QueryMemory",
        0x03 => "ExitProcess",
        0x04 => "GetProcessAffinityMask",
        0x05 => "SetProcessAffinityMask",
        0x06 => "GetProcessIdealProcessor",
        0x07 => "SetProcessIdealProcessor",
        0x08 => "CreateThread",
        0x09 => "ExitThread",
        0x0A => "SleepThread",
        0x0B => "GetThreadPriority",
        0x0C => "SetThreadPriority",
        0x0D => "GetThreadAffinityMask",
        0x0E => "SetThreadAffinityMask",
        0x0F => "GetThreadIdealProcessor",
        0x10 => "SetThreadIdealProcessor",
        0x11 => "GetCurrentProcessorNumber",
        0x12 => "Run",
        0x13 => "CreateMutex",
        0x14 => "ReleaseMutex",
        0x15 => "CreateSemaphore",
        0x16 => "ReleaseSemaphore",
        0x17 => "CreateEvent",
        0x18 => "SignalEvent",
        0x19 => "ClearEvent",
        0x1A => "CreateTimer",
        0x1B => "SetTimer",
        0x1C => "CancelTimer",
        0x1D => "ClearTimer",
        0x1E => "CreateMemoryBlock",
        0x1F => "MapMemoryBlock",
        0x20 => "UnmapMemoryBlock",
        0x21 => "CreateAddressArbiter",
        0x22 => "ArbitrateAddress",
        0x23 => "CloseHandle",
        0x24 => "WaitSynchronization1",
        0x25 => "WaitSynchronizationN",
        0x26 => "SignalAndWait",
        0x27 => "DuplicateHandle",
        0x28 => "GetSystemTick",
        0x29 => "GetHandleInfo",
        0x2A => "GetSystemInfo",
        0x2B => "GetProcessInfo",
        0x2C => "GetThreadInfo",
        0x2D => "ConnectToPort",
        0x32 => "SendSyncRequest",
        0x35 => "GetProcessId",
        0x37 => "GetThreadId",
        0x38 => "GetResourceLimit",
        0x39 => "GetResourceLimitLimitValues",
        0x3A => "GetResourceLimitCurrentValues",
        0x3C => "Break",
        0x3D => "OutputDebugString",
        0x4F => "ReplyAndReceive",
        0x52 => "InvalidateProcessDataCache",
        0x53 => "StoreProcessDataCache",
        0x54 => "FlushProcessDataCache",
        0x70 => "ControlProcessMemory",
        0x7C => "KernelSetState",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context;
    use crate::dispatch::Library;
    use crate::mem::{Kind, Memory, Perm, State};
    use crate::thread::ThreadState;
    use crate::BootOptions;
    use std::sync::Arc;

    /// the gap refusal answers the kernel's stubbed result and logs once per site
    #[test]
    fn names_and_results_line_up() {
        // the three in-place numbers are the donor's, verbatim
        assert_eq!(svc_name(0x28), "GetSystemTick");
        assert_eq!(svc_name(0x25), "WaitSynchronizationN");
        assert_eq!(svc_name(0x14), "ReleaseMutex");
        assert_eq!(R_STUB, 0xF8C0_07F4, "3dbrew's stubbed-svc result");
        assert_eq!(R_TIMEOUT, 0x0940_1BFE, "3dbrew's WaitSynchronization timeout");
    }

    /// the APPLICATION resource limits Azahar's `ResourceLimitList` installs
    #[test]
    fn resource_limits_match_the_application_category() {
        let expected = [0x18, 0x0400_0000, 0x20, 0x20, 0x20, 0x8, 0x8, 0x10, 0x2, 0];
        for (name, value) in expected.into_iter().enumerate() {
            assert_eq!(resource_limit(name as u32, 0x0400_0000), value, "LimitableResource {name}");
        }
        assert_eq!(resource_limit(1, 0x0500_0000), 0x0500_0000, "commit follows an 80 MiB mode");
        assert_eq!(resource_limit(1, 0), 0x0400_0000, "no config page yet: Prod");
    }

    fn process_and_state() -> (Arc<Memory>, Box<Process3ds>, Box<ThreadState>) {
        let memory = Arc::new(Memory::new().unwrap());
        memory
            .map(0x0800_0000, 0x1000_0000, Perm::Rw, State::Private, Kind::Heap)
            .unwrap();
        let library = unsafe {
            Library::linked(context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0)
        };
        let process = Box::new(Process3ds::new(library, memory.clone(), BootOptions::default()));
        let state = ThreadState::new(&*process as *const Process3ds, 0, 0);
        (memory, process, state)
    }

    /// ControlMemory COMMIT|LINEAR with addr0 = 0 picks addresses inside the title's LINEAR
    /// window: 0x30000000 for a kernel 2.44+ title (Pokémon Moon), whose SDK converts only that
    /// window to the physical addresses the GPU reads (3DS-MOON3)
    #[test]
    fn linear_allocations_land_in_the_titles_linear_window() {
        let memory = Arc::new(Memory::new().unwrap());
        memory.set_linear_base(crate::mem::LINEAR_NEW);
        memory
            .map(crate::mem::LINEAR_NEW, crate::mem::LINEAR_SIZE, Perm::Rw, State::Continuous, Kind::Linear)
            .unwrap();
        let library = unsafe {
            Library::linked(context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0)
        };
        let process = Box::new(Process3ds::new(library, memory.clone(), BootOptions::default()));
        let mut state = ThreadState::new(&*process as *const Process3ds, 0, 0);
        let mut alloc = |size: u32| {
            state.ctx.r[..5].copy_from_slice(&[0x10003, 0, 0, size, 3]);
            dispatch(&process, &mut state, 0x01);
            (state.ctx.r[0], state.ctx.r[1])
        };
        assert_eq!(alloc(0x4_2DC000), (R_OK, 0x3000_0000));
        assert_eq!(alloc(0x1000), (R_OK, 0x342D_C000));
        memory.write32(0x342D_C000, 7);
        assert_eq!(memory.read32(0x342D_C000), 7);
        assert_ne!(alloc(LINEAR_TOO_BIG).0, R_OK, "the window ends at 128 MiB");

        // GetProcessInfo 20: the pointer plus the offset is the physical address the GPU reads
        state.ctx.r[1] = 0xFFFF_8001;
        state.ctx.r[2] = 20;
        dispatch(&process, &mut state, 0x2B);
        assert_eq!(state.ctx.r[0], R_OK);
        assert_eq!(state.ctx.r[2], 0, "u32 arithmetic, as Azahar's");
        assert_eq!(0x3020_D780u32.wrapping_add(state.ctx.r[1]), 0x2020_D780);
        memory.set_linear_base(crate::mem::LINEAR_OLD);
        state.ctx.r[2] = 20;
        dispatch(&process, &mut state, 0x2B);
        assert_eq!(0x14EE_5E80u32.wrapping_add(state.ctx.r[1]), 0x20EE_5E80);
    }
    const LINEAR_TOO_BIG: u32 = 0x0800_0000;

    /// kernel ABI: object-creating svcs answer the handle in r1, never by writing through r0
    #[test]
    fn create_address_arbiter_answers_the_handle_in_r1() {
        let (memory, process, mut state) = process_and_state();
        state.ctx.r[0] = 0x0800_0000; // the wrapper's out pointer; the kernel must not write it
        state.ctx.r[1] = 0;
        dispatch(&process, &mut state, 0x21);
        assert_eq!(state.ctx.r[0], R_OK);
        assert_ne!(state.ctx.r[1], 0, "the arbiter handle is the r1 output");
        assert_eq!(memory.read32(0x0800_0000), 0, "r0's pointer is untouched");

        // the handle works in ArbitrateAddress: a SIGNAL wakes no one but succeeds
        let handle = state.ctx.r[1];
        state.ctx.r[0] = handle;
        state.ctx.r[1] = 0x0800_0010;
        state.ctx.r[2] = 0; // SIGNAL
        state.ctx.r[3] = 0;
        dispatch(&process, &mut state, 0x22);
        assert_eq!(state.ctx.r[0], R_OK);
    }

    /// kernel ABI: GetResourceLimit's handle is r1, and CloseHandle accepts it
    #[test]
    fn get_resource_limit_answers_the_handle_in_r1() {
        let (_memory, process, mut state) = process_and_state();
        state.ctx.r[0] = 0x0800_0000;
        state.ctx.r[1] = 0xFFFF_8001; // CUR_PROCESS_HANDLE
        dispatch(&process, &mut state, 0x38);
        assert_eq!(state.ctx.r[0], R_OK);
        assert_eq!(state.ctx.r[1], RESOURCE_LIMIT_HANDLE);
        state.ctx.r[0] = RESOURCE_LIMIT_HANDLE;
        dispatch(&process, &mut state, 0x23);
        assert_eq!(state.ctx.r[0], R_OK, "the limit handle is a valid handle to close");
    }

    /// GetProcessId answers the id in r1 for the current-process handle and its duplicates
    #[test]
    fn get_process_id_answers_in_r1() {
        let (_memory, process, mut state) = process_and_state();
        state.ctx.r[1] = 0xFFFF_8001;
        dispatch(&process, &mut state, 0x35);
        assert_eq!((state.ctx.r[0], state.ctx.r[1]), (R_OK, PROCESS_ID));
        let copy = process.duplicate_handle(0xFFFF_8001, 0).unwrap();
        state.ctx.r[1] = copy;
        dispatch(&process, &mut state, 0x35);
        assert_eq!((state.ctx.r[0], state.ctx.r[1]), (R_OK, PROCESS_ID));
        state.ctx.r[1] = 0x1234;
        dispatch(&process, &mut state, 0x35);
        assert_eq!(state.ctx.r[0], R_INVALID_HANDLE);
    }

    /// kernel ABI: query and info svcs answer in registers, not through the wrapper's pointers
    #[test]
    fn info_svcs_answer_in_registers() {
        let (memory, process, mut state) = process_and_state();
        // QueryMemory(addr 0x0800_1000): base 0x0800_0000, size 0x1000_0000, RW, PRIVATE
        state.ctx.r[2] = 0x0800_1000;
        dispatch(&process, &mut state, 0x02);
        assert_eq!(state.ctx.r[0], R_OK);
        assert_eq!(state.ctx.r[1], 0x0800_0000);
        assert_eq!(state.ctx.r[2], 0x1000_0000);
        assert_eq!(state.ctx.r[3], 3);
        assert_eq!(state.ctx.r[4], state_of(State::Private));
        assert_eq!(state.ctx.r[5], 0);
        assert_eq!(memory.read32(0x0800_0000), 0, "no struct written through a pointer");
    }

    /// the resource-limit value svcs write the table libctru's `__system_allocateHeaps` reads
    #[test]
    fn resource_limit_values_are_written_to_the_out_array() {
        let (memory, process, mut state) = process_and_state();
        let names = 0x0800_0100;
        let values = 0x0800_0200;
        for name in 0..10u32 {
            memory.write32(names + name * 4, name);
        }
        state.ctx.r[0] = values;
        state.ctx.r[1] = RESOURCE_LIMIT_HANDLE;
        state.ctx.r[2] = names;
        state.ctx.r[3] = 10;
        dispatch(&process, &mut state, 0x39);
        assert_eq!(state.ctx.r[0], R_OK);
        let expected = [0x18, 0x0400_0000, 0x20, 0x20, 0x20, 0x8, 0x8, 0x10, 0x2, 0];
        for (name, value) in expected.into_iter().enumerate() {
            assert_eq!(memory.read32(values + name as u32 * 8), value);
            assert_eq!(memory.read32(values + name as u32 * 8 + 4), 0);
        }
    }
}
