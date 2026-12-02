//! Kernel timers through the svc table (Azahar `timer.cpp`, `SVC::SetTimer`): a timer fires on
//! the guest's clock after its initial delay, again every interval when periodic, wakes its
//! waiters by its reset type (one-shot consumed by the wait, sticky stays until ClearTimer, pulse
//! never stays signaled), CancelTimer drops the armed firing, a negative delay is out of range,
//! and a timer still armed at the end does not hold the boot. Senran Kagura 2 sets one at boot
//! and threw the old stub's answer to err:f. The guest code is Rust `Code` functions.

use runtime3ds::context::{self, Context, Entry, EXIT_NONE};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::svc::{R_INVALID_HANDLE, R_OK, R_OUT_OF_RANGE, R_TIMEOUT};
use runtime3ds::{BootOptions, Process3ds};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const MAIN_ENTRY: u32 = 0x2000_0000;
const WAITER_ENTRY: u32 = 0x2000_0100;
const STACKS: u32 = 0x0FF0_0000;
const HANDLES: u32 = 0x0FF8_0000;
/// the pulse timer the waiter thread waits on
const SHARED: u32 = 0x0FF8_2000;
const MS: i64 = 1_000_000;
const FOREVER: u64 = u64::MAX;

static ANSWERS: Mutex<Vec<(String, u32, u32, u128)>> = Mutex::new(Vec::new());
static MEMORY: OnceLock<Arc<Memory>> = OnceLock::new();
static BEGAN: OnceLock<Instant> = OnceLock::new();

fn memory() -> &'static Memory {
    MEMORY.get().unwrap()
}

fn ms() -> u128 {
    BEGAN.get().unwrap().elapsed().as_millis()
}

fn svc(ctx: *mut Context, number: u32) {
    // safe: ctx is the live context the run loop handed the entry
    unsafe {
        ((*(*ctx).host).svc)(ctx, number);
        (*ctx).exit = EXIT_NONE;
    }
}

fn record(case: &str, ctx: *mut Context, elapsed: u128) {
    let context = unsafe { &*ctx };
    ANSWERS.lock().unwrap().push((case.to_owned(), context.r[0], context.r[1], elapsed));
}

fn create_timer(ctx: *mut Context, reset: u32) -> u32 {
    unsafe { (*ctx).r[1] = reset };
    svc(ctx, 0x1A);
    unsafe { (*ctx).r[1] }
}

fn set_timer(ctx: *mut Context, handle: u32, initial: i64, interval: i64) {
    let context = unsafe { &mut *ctx };
    context.r[0] = handle;
    context.r[2] = initial as u32;
    context.r[3] = (initial >> 32) as u32;
    context.r[1] = interval as u32;
    context.r[4] = (interval >> 32) as u32;
    svc(ctx, 0x1B);
}

fn on_handle(ctx: *mut Context, number: u32, handle: u32) {
    unsafe { (*ctx).r[0] = handle };
    svc(ctx, number);
}

fn wait(ctx: *mut Context, handle: u32, ns: u64) {
    let context = unsafe { &mut *ctx };
    let at = HANDLES + 0x100 * ((context.r[13].wrapping_sub(STACKS) >> 12) & 7);
    memory().write32(at, handle);
    context.r[0] = ns as u32;
    context.r[1] = at;
    context.r[2] = 1;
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

unsafe extern "C" fn main_entry(ctx: *mut Context) -> u32 {
    // one-shot, 50 ms: an endless wait ends when it fires, and the firing is consumed
    let one_shot = create_timer(ctx, 0);
    let before = ms();
    set_timer(ctx, one_shot, 50 * MS, 0);
    record("set one-shot", ctx, 0);
    wait(ctx, one_shot, FOREVER);
    record("one-shot fired", ctx, ms() - before);
    wait(ctx, one_shot, 0);
    record("one-shot consumed", ctx, 0);

    // periodic, 20 ms then every 20 ms: three endless waits, then a cancel stops it
    let periodic = create_timer(ctx, 0);
    let before = ms();
    set_timer(ctx, periodic, 20 * MS, 20 * MS);
    for _ in 0..3 {
        wait(ctx, periodic, FOREVER);
        record("periodic tick", ctx, ms() - before);
    }
    on_handle(ctx, 0x1C, periodic);
    record("cancel", ctx, 0);
    let before = ms();
    wait(ctx, periodic, 80 * MS as u64);
    record("after cancel", ctx, ms() - before);

    // sticky, initial 0: signaled at once and stays until ClearTimer
    let sticky = create_timer(ctx, 1);
    set_timer(ctx, sticky, 0, 0);
    wait(ctx, sticky, 0);
    record("sticky first", ctx, 0);
    wait(ctx, sticky, 0);
    record("sticky again", ctx, 0);
    on_handle(ctx, 0x1D, sticky);
    record("clear", ctx, 0);
    wait(ctx, sticky, 0);
    record("sticky cleared", ctx, 0);

    // cancelled before it is due: never fires
    let cancelled = create_timer(ctx, 0);
    set_timer(ctx, cancelled, 40 * MS, 0);
    on_handle(ctx, 0x1C, cancelled);
    let before = ms();
    wait(ctx, cancelled, 120 * MS as u64);
    record("cancelled before due", ctx, ms() - before);

    // the refusals
    set_timer(ctx, cancelled, -1, 0);
    record("negative initial", ctx, 0);
    set_timer(ctx, 0x7777, 10 * MS, 0);
    record("not a timer", ctx, 0);

    // pulse, 30 ms: wakes the waiting thread and does not stay signaled
    let pulse = create_timer(ctx, 2);
    memory().write32(SHARED, pulse);
    let context = unsafe { &mut *ctx };
    context.r[0] = 0x20;
    context.r[1] = WAITER_ENTRY;
    context.r[2] = 0;
    context.r[3] = STACKS + 0x3000;
    context.r[4] = 0xFFFF_FFFE;
    svc(ctx, 0x08);
    sleep_ms(ctx, 10);
    set_timer(ctx, pulse, 30 * MS, 0);
    sleep_ms(ctx, 100);
    wait(ctx, pulse, 0);
    record("pulse after", ctx, 0);

    // a periodic timer left armed must not hold the boot open
    let left = create_timer(ctx, 1);
    set_timer(ctx, left, 10 * MS, 10 * MS);
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn waiter_entry(ctx: *mut Context) -> u32 {
    let pulse = memory().read32(SHARED);
    let before = ms();
    wait(ctx, pulse, FOREVER);
    record("pulse woke the waiter", ctx, ms() - before);
    svc(ctx, 0x09);
    0
}

#[test]
fn timers_fire_on_time_wake_their_waiters_and_follow_the_reset_type() {
    BEGAN.set(Instant::now()).ok();
    let memory = Arc::new(Memory::new().unwrap());
    memory.map(STACKS, 0x0010_0000, Perm::Rw, State::Private, Kind::Stack).unwrap();
    MEMORY.set(memory.clone()).ok();
    let entries = [Entry { address: MAIN_ENTRY, code: main_entry }, Entry { address: WAITER_ENTRY, code: waiter_entry }];
    // safe: the Rust entries above stand in for generated code
    let library = unsafe {
        Library::linked(context::ABI, entries.as_ptr(), entries.len(), std::ptr::null(), 0, std::ptr::null(), 0)
    };
    // a timer that never fires leaves the endless waits hanging: the cap turns that into a failure
    let options = BootOptions { time_cap: std::time::Duration::from_secs(5), ..BootOptions::default() };
    let process = Process3ds::new(library, memory, options);
    let began = Instant::now();
    runtime3ds::start(&process, 0, MAIN_ENTRY, STACKS + 0x1000, 0x1000).unwrap();
    assert!(began.elapsed().as_secs() < 4, "the waits hung or the armed timer held the boot open");
    let answers = ANSWERS.lock().unwrap().clone();
    let answer = |case: &str| {
        answers
            .iter()
            .find(|(c, ..)| c == case)
            .map(|(_, r0, r1, ms)| (*r0, *r1, *ms))
            .unwrap_or_else(|| panic!("{case} not reached: {answers:?}"))
    };
    assert_eq!(answer("set one-shot").0, R_OK, "SetTimer is no stub");
    let fired = answer("one-shot fired");
    assert_eq!((fired.0, fired.1), (R_OK, 0), "an endless wait ends when the timer fires");
    assert!((45..1000).contains(&fired.2), "after its 50 ms ({} ms)", fired.2);
    assert_eq!(answer("one-shot consumed").0, R_TIMEOUT, "a one-shot timer is consumed by the wait");
    let ticks: Vec<_> = answers.iter().filter(|(c, ..)| c == "periodic tick").collect();
    assert_eq!(ticks.len(), 3);
    assert!(ticks.iter().all(|(_, r0, ..)| *r0 == R_OK), "{ticks:?}");
    assert!(ticks[2].3 >= 55, "three 20 ms periods ({} ms)", ticks[2].3);
    assert_eq!(answer("cancel").0, R_OK);
    let after_cancel = answer("after cancel");
    assert_eq!(after_cancel.0, R_TIMEOUT, "a cancelled periodic timer stops firing");
    assert!(after_cancel.2 >= 70, "{} ms", after_cancel.2);
    assert_eq!(answer("sticky first").0, R_OK, "an initial delay of 0 signals at once");
    assert_eq!(answer("sticky again").0, R_OK, "a sticky timer stays signaled");
    assert_eq!(answer("clear").0, R_OK);
    assert_eq!(answer("sticky cleared").0, R_TIMEOUT, "until ClearTimer");
    assert_eq!(answer("cancelled before due").0, R_TIMEOUT, "a timer cancelled before it is due never fires");
    assert_eq!(answer("negative initial").0, R_OUT_OF_RANGE);
    assert_eq!(answer("not a timer").0, R_INVALID_HANDLE);
    let woke = answer("pulse woke the waiter");
    assert_eq!((woke.0, woke.1), (R_OK, 0), "a pulse timer wakes its waiter");
    assert!(woke.2 >= 25, "when it fires ({} ms)", woke.2);
    assert_eq!(answer("pulse after").0, R_TIMEOUT, "and does not stay signaled");
}
