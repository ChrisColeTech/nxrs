//! A SIGNAL that wakes no thread costs a priority-49+ caller 1614 ticks (Azahar
//! `AddressArbiter::ArbitrateAddress`, the official kernel's tick count): Senran Kagura 2's
//! movie thread (priority 49) made ~350,000 such calls a second and kept the main thread off the
//! core for whole slices. A higher-priority caller, or one that woke a thread, is not charged.

use runtime3ds::context::{self, Context, Entry, EXIT_NONE};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::svc::NO_WAKE_SIGNAL_TICKS;
use runtime3ds::{BootOptions, Process3ds};
use std::sync::{Arc, Mutex, OnceLock};

const MAIN_ENTRY: u32 = 0x2000_0000;
const LOW_ENTRY: u32 = 0x2000_0100;
const STACKS: u32 = 0x0FF0_0000;
const WORD: u32 = 0x0FF8_1000;
const SHARED: u32 = 0x0FF8_2000;

/// (case, budget spent by the svc)
static SPENT: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());
static MEMORY: OnceLock<Arc<Memory>> = OnceLock::new();

fn svc(ctx: *mut Context, number: u32) {
    // safe: ctx is the live context the run loop handed the entry
    unsafe {
        ((*(*ctx).host).svc)(ctx, number);
        (*ctx).exit = EXIT_NONE;
    }
}

fn signal(ctx: *mut Context, case: &str) {
    let context = unsafe { &mut *ctx };
    let arbiter = MEMORY.get().unwrap().read32(SHARED);
    context.r[0] = arbiter;
    context.r[1] = WORD;
    context.r[2] = 0;
    context.r[3] = 0xFFFF_FFFF;
    context.r[4] = 0;
    context.r[5] = 0;
    let before = context.budget;
    svc(ctx, 0x22);
    SPENT
        .lock()
        .unwrap()
        .push((case.into(), before - context.budget));
}

unsafe extern "C" fn main_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    svc(ctx, 0x21);
    MEMORY.get().unwrap().write32(SHARED, context.r[1]);
    signal(ctx, "priority 0x30");
    // CreateThread at priority 49 (0x31)
    context.r[0] = 0x31;
    context.r[1] = LOW_ENTRY;
    context.r[2] = 0;
    context.r[3] = STACKS + 0x2000;
    context.r[4] = 0xFFFF_FFFE;
    svc(ctx, 0x08);
    // sleep 100 ms while it runs
    context.r[0] = 100_000_000;
    context.r[1] = 0;
    svc(ctx, 0x0A);
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn low_entry(ctx: *mut Context) -> u32 {
    signal(ctx, "priority 0x31");
    svc(ctx, 0x09);
    0
}

#[test]
fn a_no_wake_signal_costs_a_low_priority_thread_its_ticks() {
    let memory = Arc::new(Memory::new().unwrap());
    memory
        .map(STACKS, 0x0010_0000, Perm::Rw, State::Private, Kind::Stack)
        .unwrap();
    MEMORY.set(memory.clone()).ok();
    let entries = [
        Entry {
            address: MAIN_ENTRY,
            code: main_entry,
        },
        Entry {
            address: LOW_ENTRY,
            code: low_entry,
        },
    ];
    // safe: the Rust entries above stand in for generated code
    let library = unsafe {
        Library::linked(
            context::ABI,
            entries.as_ptr(),
            entries.len(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
        )
    };
    let process = Process3ds::new(library, memory, BootOptions::default());
    runtime3ds::start(&process, 0, MAIN_ENTRY, STACKS + 0x1000, 0x1000).unwrap();
    let spent = SPENT.lock().unwrap().clone();
    let of = |case: &str| {
        spent
            .iter()
            .find(|(c, _)| c == case)
            .map(|(_, s)| *s)
            .unwrap_or_else(|| panic!("{case}: {spent:?}"))
    };
    assert_eq!(
        of("priority 0x30"),
        0,
        "a priority-48 caller is not charged"
    );
    assert_eq!(
        of("priority 0x31"),
        NO_WAKE_SIGNAL_TICKS,
        "a priority-49 caller that woke no one is"
    );
}

#[test]
fn the_cost_needs_both_no_wake_and_low_priority() {
    use runtime3ds::svc::no_wake_signal_cost;
    assert_eq!(no_wake_signal_cost(0, 49), 1614);
    assert_eq!(no_wake_signal_cost(0, 63), 1614);
    assert_eq!(no_wake_signal_cost(1, 49), 0);
    assert_eq!(no_wake_signal_cost(0, 48), 0);
}
