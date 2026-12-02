//! A thread is a wait object that becomes signaled when it ends (Azahar `Thread::Stop` ->
//! `WakeupAllWaitingThreads`): a thread already waiting on another thread's handle wakes when
//! that thread exits. Senran Kagura 2's main thread waited on its movie thread's handle forever
//! after the movie thread ended (the wait was only answered when it began after the exit).

use runtime3ds::context::{self, Context, Entry, EXIT_NONE};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::svc::R_OK;
use runtime3ds::{BootOptions, Process3ds};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAIN_ENTRY: u32 = 0x2000_0000;
const WORKER_ENTRY: u32 = 0x2000_0100;
const STACKS: u32 = 0x0FF0_0000;

/// (result, elapsed ms) of the main thread's wait on the worker
static ANSWER: Mutex<Option<(u32, u128)>> = Mutex::new(None);

fn svc(ctx: *mut Context, number: u32) {
    // safe: ctx is the live context the run loop handed the entry
    unsafe {
        ((*(*ctx).host).svc)(ctx, number);
        (*ctx).exit = EXIT_NONE;
    }
}

fn sleep_ms(ctx: *mut Context, ms: u64) {
    let context = unsafe { &mut *ctx };
    let ns = ms * 1_000_000;
    context.r[0] = ns as u32;
    context.r[1] = (ns >> 32) as u32;
    svc(ctx, 0x0A);
}

unsafe extern "C" fn main_entry(ctx: *mut Context) -> u32 {
    let context = unsafe { &mut *ctx };
    // CreateThread: the worker, at a lower priority than this one
    context.r[0] = 0x31;
    context.r[1] = WORKER_ENTRY;
    context.r[2] = 0;
    context.r[3] = STACKS + 0x2000;
    context.r[4] = 0xFFFF_FFFE;
    svc(ctx, 0x08);
    let worker = context.r[1];
    // WaitSynchronization1 on it, 2 s timeout; it is still alive (it sleeps 50 ms first)
    let began = Instant::now();
    let ns: u64 = 2_000_000_000;
    context.r[0] = worker;
    context.r[2] = ns as u32;
    context.r[3] = (ns >> 32) as u32;
    svc(ctx, 0x24);
    *ANSWER.lock().unwrap() = Some((context.r[0], began.elapsed().as_millis()));
    svc(ctx, 0x09);
    0
}

unsafe extern "C" fn worker_entry(ctx: *mut Context) -> u32 {
    sleep_ms(ctx, 50);
    svc(ctx, 0x09);
    0
}

#[test]
fn a_waiter_wakes_when_the_thread_it_waits_on_exits() {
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
            address: WORKER_ENTRY,
            code: worker_entry,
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
    let (result, ms) = ANSWER
        .lock()
        .unwrap()
        .expect("the main thread's wait never answered");
    assert_eq!(
        result, R_OK,
        "the wait is satisfied by the exit, not timed out"
    );
    assert!(
        ms < 1000,
        "it woke at the exit (~50 ms), not at the 2 s timeout ({ms} ms)"
    );
}
