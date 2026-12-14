//! Exercise the hosted interpreter with real backed Apple pages, including
//! changes to live permissions after warming up the instruction cache.
use super::*;
use crate::a32::portable::{Error, Memory, State};
use crate::a32::regions::{CODE_BASE, HEAP_BASE, STACK_BASE};
use crate::a32::{host_of, portable_space, Module32};
use crate::kernel::Scheduler;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

struct Ownership;
static HOST: AtomicU32 = AtomicU32::new(0);
static QUANTA: AtomicU32 = AtomicU32::new(0);

impl Scheduler for Ownership {
    fn host_enter(&self) {
        assert_eq!(HOST.fetch_add(1, SeqCst), 0);
    }
    fn host_leave(&self) {
        assert_eq!(HOST.fetch_sub(1, SeqCst), 1);
    }
    fn host_suspend(&self) -> bool {
        HOST.swap(0, SeqCst) == 1
    }
    fn guest_quantum(&self) {
        assert_eq!(HOST.load(SeqCst), 0);
        QUANTA.fetch_add(1, SeqCst);
    }
}

// Same entry ABI as a native module. Tail-call the host wrapper for an
// interpreted original with the depth seen by native code in r1.
const ORIGINAL: u32 = CODE_BASE as u32 + 32;
const NATIVE: u32 = CODE_BASE as u32 + 64;
unsafe extern "C" fn native_entry(ctx: *mut Context) -> u32 {
    // SAFETY: the test's live thread context, before returning to dispatch.
    unsafe { (*ctx).r[1] = HOST.load(SeqCst) };
    ORIGINAL
}

#[test]
fn backed_dispatch_observes_live_pages() {
    // The process and address space are installed once. Isolate them from the
    // other runtime tests (some of which install their own guest backing).
    const CHILD: &str = "NXRS_TEST_BACKED_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["backed_dispatch_observes_live_pages", "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let _space = portable_space().unwrap();
    let data = [
        (HEAP_BASE, 8192),
        (STACK_BASE, 8192),
        (CODE_BASE + 16384, 8192),
    ];
    let mut readable = data.to_vec();
    readable.push((CODE_BASE, 4096));
    for &(base, size) in &readable {
        assert!(crate::mem::commit(base, size));
    }
    let words: [u32; 12] = [
        0xe590_1000, // ldr r1,[r0]
        0xe281_1001, // add r1,r1,#1
        0xe580_1000, // str r1,[r0]
        0xe5d0_2001, // ldrb r2,[r0,#1]
        0xe084_4002, // add r4,r4,r2
        0xe5c0_4004, // strb r4,[r0,#4]
        0xe590_3004, // ldr r3,[r0,#4]
        0xeaff_fff7, // b start
        0xe1a0_0000, // original: mov r0,r0
        0xe250_0001, // loop: subs r0,r0,#1
        0x1aff_fffd, // bne loop
        0xe12f_ff1e, // bx lr
    ];
    // SAFETY: this child owns the just-committed aligned code page. No other
    // guest thread exists and the page is immutable after installation.
    unsafe { (host_of(CODE_BASE) as *mut [u32; 12]).write(words) };
    let module = Module32 {
        name: "fixture".into(),
        base: CODE_BASE as u32,
        size: 4096,
        image: crate::loader::Image {
            text: (0, 48),
            rodata: (0, 0),
            data: (0, 0),
            bss: 0,
            bytes: vec![],
            build_id: [0; 32],
        },
        dynamic: Default::default(),
    };
    let mut code = CodeMap::portable(&[module]);
    code.add("native fixture", &[Entry { address: NATIVE, code: native_entry }]);
    let wrapper = HostEntry {
        name: "test original".into(),
        address: ORIGINAL,
        call: Box::new(|frame| {
            assert_eq!(HOST.load(SeqCst), 1);
            // SAFETY: copy the result before reentering the guest.
            assert_eq!(unsafe { frame.r()[1] }, 0);
            assert_eq!(call_current(ORIGINAL, &[9000, 42]), Some((0, 42)));
            assert_eq!(HOST.load(SeqCst), 1);
        }),
    };
    assert!(install(code, &readable, &data, Boot::default(), vec![wrapper]).is_empty());
    portable_heap(8192);
    let p = process();
    let mut mem = p.code.portable.as_ref().unwrap();
    let slices = if std::env::var_os("NXRS_TEST_A32_TIMING").is_some() {
        1024
    } else {
        2
    };
    for (base, _) in data {
        let a = base as u32;
        let mut s = State::default();
        s.r[0] = a;
        s.r[15] = CODE_BASE as u32;
        let start = std::time::Instant::now();
        for _ in 0..slices {
            assert_eq!(mem.run(&mut s, |at| p.special.contains_key(&at)), Ok(None));
        }
        eprintln!("{a:#x}: {:?}, r4={}", start.elapsed(), s.r[4]);
        assert_eq!(s.r[15], CODE_BASE as u32);
        assert_eq!(s.r[1], 2048 * slices);
        assert_eq!(mem.read(a), Some(s.r[1].to_le_bytes()));
        assert_eq!(s.r[3], s.r[4] & 255);

        portable_permission(base, 4096, Some(1), false);
        assert_eq!(
            mem.run(&mut s, |_| false),
            Err(Error::Memory {
                address: a,
                write: true
            })
        );
        assert_eq!(s.r[15], CODE_BASE as u32 + 8);
        assert_eq!(mem.read(a), Some((2048 * slices).to_le_bytes()));
        // Bulk words see the same live permission: read-only refuses the copy.
        let mut words = [0u32; 2];
        assert_eq!(mem.read_words(a, &mut words), Some(()));
        assert_eq!(words[0], 2048 * slices);
        assert_eq!(mem.write_words(a, &[7, 7]), None);
        assert_eq!(mem.read(a), Some((2048 * slices).to_le_bytes()));
        assert_eq!(mem.read_words(a + 2, &mut words), None);
        portable_permission(base, 4096, Some(3), false);
        assert_eq!(mem.write_words(a + 4088, &[1, 2, 3, 4]), Some(()));
        assert_eq!(mem.read(a + 4096), Some(3u32.to_le_bytes()));
        assert_eq!(mem.write_words(a + 4088, &[0; 4]), Some(()));
        portable_permission(base + 4096, 4096, None, true);
        // A span into a lent page moves nothing.
        assert_eq!(mem.write_words(a + 4092, &[9, 9]), None);
        assert_eq!(mem.read(a + 4092), Some([0; 4]));
        assert_eq!(mem.read_words(a + 4092, &mut words), None);
        assert_eq!(mem.write_words(a + 4092, &[0]), Some(()));
        assert_eq!(mem.write(a + 4094, [1; 4]), None);
        assert_eq!(mem.read::<4>(a + 4094), None);
        assert_eq!(mem.read::<2>(a + 4094), Some([0; 2]));
    }
    portable_heap(0);
    assert_eq!(mem.read::<1>(HEAP_BASE as u32), None);
    assert_eq!(mem.write(CODE_BASE as u32, [1]), None);

    crate::kernel::set_scheduler(&Ownership);
    let mut t = Thread32::new(p.read_pages.as_ptr(), p.write_pages.as_ptr(), 0);
    CURRENT.set(&mut *t);
    Ownership.host_enter();
    assert_eq!(call_current(NATIVE, &[1, 99]), Some((0, 42)));
    assert_eq!(QUANTA.load(SeqCst), 1);
    assert_eq!(HOST.load(SeqCst), 1);
    // Many short callbacks, each returning before its own budget.
    for _ in 0..256 {
        assert_eq!(call_current(ORIGINAL, &[1, 42]), Some((0, 42)));
    }
    assert_eq!(QUANTA.load(SeqCst), 2);
    assert_eq!(HOST.load(SeqCst), 1);
    // SP is zero: the fifth argument cannot be pushed.
    assert_eq!(call_current(ORIGINAL, &[1; 5]), None);
    assert_eq!(t.stop.as_deref(), Some("callback stack underflow"));
    assert_eq!(t.original, 0);
    Ownership.host_leave();
    CURRENT.set(std::ptr::null_mut());
}
