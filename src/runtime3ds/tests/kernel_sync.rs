//! 3DS-W5b: the kernel's wake rules (Azahar `Event::Signal` / `WakeupAllWaitingThreads`,
//! `AddressArbiter`; 3dbrew `Multi-threading` §ArbitrateAddress): a one-shot event wakes only the
//! highest-priority waiter; DECREMENT_AND_WAIT_IF_LESS_THAN leaves a word that is not below the
//! value alone; a timed-out arbiter wait answers the timeout result and leaves the address's list,
//! so a later SIGNAL there never wakes the thread out of an unrelated wait. The guest code is
//! Rust `Code` functions (no compiler).

use runtime3ds::context::{self, Context, Entry, EXIT_NONE};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::svc::{R_OK, R_TIMEOUT};
use runtime3ds::{BootOptions, Process3ds};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const MAIN_ENTRY: u32 = 0x2000_0000;
const WAITER_ENTRY: u32 = 0x2000_0100;
const SIGNALER_ENTRY: u32 = 0x2000_0200;
const STACKS: u32 = 0x0FF0_0000;
/// the handle arrays and the arbitrated words
const HANDLES: u32 = 0x0FF8_0000;
const WORD: u32 = 0x0FF8_1000;
/// what the waiter threads read: the event they wait on
const SHARED: u32 = 0x0FF8_2000;

static ANSWERS: Mutex<Vec<(String, u32, u32, u128)>> = Mutex::new(Vec::new());
static MEMORY: OnceLock<Arc<Memory>> = OnceLock::new();
static BEGAN: OnceLock<Instant> = OnceLock::new();

fn memory() -> &'static Memory {
    MEMORY.get().unwrap()
}

fn svc(ctx: *mut Context, number: u32) {
    // safe: ctx is the live context the run loop handed the entry
    unsafe {
        ((*(*ctx).host).svc)(ctx, number);
        (*ctx).exit = EXIT_NONE;
    }
}

fn record(case: String, ctx: &Context, ms: u128) {
    ANSWERS.lock().unwrap().push((case, ctx.r[0], ctx.r[1], ms));
}

fn wait_n(ctx: *mut Context, handles: &[u32], ns: u64) {
    let context = unsafe { &mut *ctx };
    // each thread its own handle array, picked by its stack (the entries never move sp)
    let at = HANDLES + 0x100 * ((context.r[13].wrapping_sub(STACKS) >> 12) & 7);
    for (i, handle) in handles.iter().enumerate() {
        memory().write32(at + 4 * i as u32, *handle);
    }
    context.r[0] = ns as u32;
    context.r[1] = at;
    context.r[2] = handles.len() as u32;
    context.r[3] = 0;
    context.r[4] = (ns >> 32) as u32;
    svc(ctx, 0x25);
}

fn sleep_ms(ctx: *mut Context, ms: u64) {
    let context = unsafe { &mut *ctx };
    let ns = ms * 1_000_000;
    context.r[0] = ns as u32;
    context.r[1] = (ns >> 32) as u32;
    svc(ctx, 0x0A);
}

fn spawn(ctx: *mut Context, entry: u32, arg: u32, stack: u32, priority: u32) {
    let context = unsafe { &mut *ctx };
    context.r[0] = priority;
    context.r[1] = entry;
    context.r[2] = arg;
    context.r[3] = stack;
    context.r[4] = 0xFFFF_FFFE;
    svc(ctx, 0x08);
}

fn arbitrate(ctx: *mut Context, arbiter: u32, kind: u32, value: u32, ns: u64) {
    let context = unsafe { &mut *ctx };
    context.r[0] = arbiter;
    context.r[1] = WORD;
    context.r[2] = kind;
    context.r[3] = value;
    context.r[4] = ns as u32;
    context.r[5] = (ns >> 32) as u32;
    svc(ctx, 0x22);
}

fn ms() -> u128 {
    BEGAN.get().unwrap().elapsed().as_millis()
}

unsafe extern "C" fn main_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    // an LDREX reservation does not survive an svc (the exception return clears the monitor)
    context.exclusive = 1;
    context.exclusive_address = WORD;
    context.r[1] = 0xFFFF_8000;
    svc(ctx, 0x37);
    record(format!("monitor after svc {}", context.exclusive), context, 0);
    // a one-shot event and two waiters: priority 0x20 (higher) and 0x30
    context.r[1] = 0;
    svc(ctx, 0x17);
    let event = context.r[1];
    memory().write32(SHARED, event);
    spawn(ctx, WAITER_ENTRY, 0x30, STACKS + 0x2000, 0x30);
    spawn(ctx, WAITER_ENTRY, 0x20, STACKS + 0x3000, 0x20);
    sleep_ms(ctx, 60);
    context.r[0] = event;
    svc(ctx, 0x18);
    sleep_ms(ctx, 300);
    // DECREMENT_AND_WAIT_IF_LESS_THAN (4, with a timeout) on a word not below the value: no
    // wait, the word unchanged
    svc(ctx, 0x21);
    let arbiter = context.r[1];
    memory().write32(WORD, 5);
    arbitrate(ctx, arbiter, 4, 3, 1_000_000);
    record("decrement not below".into(), context, 0);
    record(format!("word {}", memory().read32(WORD)), context, 0);
    // below the value: decremented, waits, times out
    memory().write32(WORD, 1);
    arbitrate(ctx, arbiter, 4, 3, 20_000_000);
    record("decrement below".into(), context, 0);
    record(format!("word {}", memory().read32(WORD)), context, 0);
    // a SIGNAL at that address 50 ms into an unrelated 250 ms wait must not wake it
    spawn(ctx, SIGNALER_ENTRY, arbiter, STACKS + 0x4000, 0x30);
    context.r[1] = 0;
    svc(ctx, 0x17);
    let quiet = context.r[1];
    let before = ms();
    wait_n(ctx, &[quiet], 250_000_000);
    record("unrelated wait".into(), context, ms() - before);
    sleep_ms(ctx, 50);
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn waiter_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    let priority = context.r[0];
    let event = memory().read32(SHARED);
    wait_n(ctx, &[event], 200_000_000);
    record(format!("waiter {priority:#x}"), context, ms());
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn signaler_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    let arbiter = context.r[0];
    sleep_ms(ctx, 50);
    arbitrate(ctx, arbiter, 0, 0xFFFF_FFFF, 0);
    svc(ctx, 0x09);
    0
}

/// 3DS-W5b: the guest tick never falls behind the 3DS system clock (wall time at 268,111,856
/// Hz) however few instructions ran, and never goes backwards
#[test]
fn the_tick_keeps_up_with_wall_time() {
    let memory = Arc::new(Memory::new().unwrap());
    // safe: no entries, the process only answers tick claims
    let library = unsafe { Library::linked(context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0) };
    let process = Process3ds::new(library, memory, BootOptions::default());
    let first = process.tick_claim(1000);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let second = process.tick_claim(1000);
    assert!(second >= first + 1000, "monotonic: {first} then {second}");
    let thirty_ms = runtime3ds::system_ticks(std::time::Duration::from_millis(30));
    assert!(second >= thirty_ms, "{second} ticks after 30 ms of wall time ({thirty_ms} expected at least)");
    let third = process.tick_claim(1000);
    assert!(third >= second + 1000);
}

#[test]
fn the_kernel_wakes_the_right_thread() {
    BEGAN.set(Instant::now()).ok();
    let memory = Arc::new(Memory::new().unwrap());
    memory.map(STACKS, 0x0010_0000, Perm::Rw, State::Private, Kind::Stack).unwrap();
    MEMORY.set(memory.clone()).ok();
    let entries = [
        Entry { address: MAIN_ENTRY, code: main_entry },
        Entry { address: WAITER_ENTRY, code: waiter_entry },
        Entry { address: SIGNALER_ENTRY, code: signaler_entry },
    ];
    // safe: the Rust entries above stand in for generated code
    let library = unsafe {
        Library::linked(context::ABI, entries.as_ptr(), entries.len(), std::ptr::null(), 0, std::ptr::null(), 0)
    };
    let process = Process3ds::new(library, memory, BootOptions::default());
    runtime3ds::start(&process, 0, MAIN_ENTRY, STACKS + 0x1000, 0x1000).unwrap();
    let answers = ANSWERS.lock().unwrap().clone();
    let answer = |case: &str| {
        answers
            .iter()
            .find(|(c, ..)| c == case)
            .map(|(_, r0, r1, ms)| (*r0, *r1, *ms))
            .unwrap_or_else(|| panic!("{case} not reached: {answers:?}"))
    };
    answer("monitor after svc 0");
    let high = answer("waiter 0x20");
    let low = answer("waiter 0x30");
    assert_eq!((high.0, high.1), (R_OK, 0), "the one-shot signal went to the higher priority");
    assert_eq!((low.0, low.1), (R_TIMEOUT, u32::MAX), "and only to it: {answers:?}");
    assert!(low.2 >= 150, "the lower one waited out its timeout ({} ms)", low.2);
    assert_eq!(answer("decrement not below").0, R_OK);
    assert!(answers.iter().any(|(c, ..)| c == "word 5"), "a word not below the value is left alone: {answers:?}");
    assert_eq!(answer("decrement below").0, R_TIMEOUT, "the timeout form answers the timeout");
    assert!(answers.iter().any(|(c, ..)| c == "word 0"), "a word below the value is decremented: {answers:?}");
    let unrelated = answer("unrelated wait");
    assert_eq!((unrelated.0, unrelated.1), (R_TIMEOUT, u32::MAX));
    assert!(unrelated.2 >= 200, "the stale arbiter entry did not cut the wait short ({} ms)", unrelated.2);
}
