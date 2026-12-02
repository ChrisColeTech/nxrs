//! A copied handle names the same kernel object (3dbrew `SVC` DuplicateHandle; an IPC reply's
//! copy descriptor, Azahar `PushCopyObjects`): a thread waiting through a copy of an event wakes
//! when the event is signaled through another handle to it (a service signals its own handle;
//! the title waits on the copy the service handed it).

use runtime3ds::context::{self, Context, Entry, EXIT_NONE};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::svc::R_OK;
use runtime3ds::{BootOptions, Process3ds};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAIN_ENTRY: u32 = 0x2000_0000;
const WAITER_ENTRY: u32 = 0x2000_0100;
const STACKS: u32 = 0x0FF0_0000;

static COPY: AtomicU32 = AtomicU32::new(0);
/// (result, elapsed ms) of the waiter's wait on the copy
static ANSWER: Mutex<Option<(u32, u128)>> = Mutex::new(None);

fn svc(ctx: *mut Context, number: u32) {
    // safe: ctx is the live context the run loop handed the entry
    unsafe {
        ((*(*ctx).host).svc)(ctx, number);
        (*ctx).exit = EXIT_NONE;
    }
}

unsafe extern "C" fn main_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    // CreateEvent, one-shot
    context.r[1] = 0;
    svc(ctx, 0x17);
    let event = context.r[1];
    // DuplicateHandle
    context.r[1] = event;
    svc(ctx, 0x27);
    COPY.store(context.r[1], Ordering::SeqCst);
    // the waiter, at a higher priority, waits on the copy
    context.r[0] = 0x20;
    context.r[1] = WAITER_ENTRY;
    context.r[2] = 0;
    context.r[3] = STACKS + 0x2000;
    context.r[4] = 0xFFFF_FFFE;
    svc(ctx, 0x08);
    // sleep 50 ms, then SignalEvent through the original handle
    context.r[0] = 50_000_000;
    context.r[1] = 0;
    svc(ctx, 0x0A);
    context.r[0] = event;
    svc(ctx, 0x18);
    context.r[0] = 200_000_000;
    context.r[1] = 0;
    svc(ctx, 0x0A);
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn waiter_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    let began = Instant::now();
    let ns: u64 = 2_000_000_000;
    context.r[0] = COPY.load(Ordering::SeqCst);
    context.r[2] = ns as u32;
    context.r[3] = (ns >> 32) as u32;
    svc(ctx, 0x24);
    *ANSWER.lock().unwrap() = Some((context.r[0], began.elapsed().as_millis()));
    svc(ctx, 0x09);
    0
}

#[test]
fn a_wait_through_a_copy_wakes_on_a_signal_through_the_original() {
    let memory = Arc::new(Memory::new().unwrap());
    memory
        .map(STACKS, 0x0010_0000, Perm::Rw, State::Private, Kind::Stack)
        .unwrap();
    let entries = [
        Entry {
            address: MAIN_ENTRY,
            code: main_entry,
        },
        Entry {
            address: WAITER_ENTRY,
            code: waiter_entry,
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
    let (result, ms) = ANSWER.lock().unwrap().expect("the waiter never answered");
    assert_eq!(result, R_OK, "woken by the signal, not timed out");
    assert!(
        ms < 1000,
        "woken at the signal (~50 ms), not at the 2 s timeout ({ms} ms)"
    );
}
