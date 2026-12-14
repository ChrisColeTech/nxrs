//! Opt-in timing of one host call from interpreted code: the round trip through
//! the run loop with a host function that does nothing. Run alone:
//! `cargo test --release -p runtime --lib a32_host_call_timing -- --ignored --nocapture`

use super::*;
use crate::a32::regions::{CODE_BASE, STACK_BASE};
use crate::a32::{host_of, portable_space, Module32};

#[test]
#[ignore = "timing; run alone"]
fn a32_host_call_timing() {
    let _space = portable_space().unwrap();
    let data = [(STACK_BASE, 65536)];
    let readable = [data[0], (CODE_BASE, 4096)];
    for &(base, size) in &readable {
        assert!(crate::mem::commit(base, size));
    }
    // Call the host slot r0 times.
    let words: [u32; 9] = [
        0xe92d_4010, // push {r4, lr}
        0xe1a0_4000, // mov r4, r0
        0xe59f_c010, // loop: ldr ip, slot
        0xe12f_ff3c, // blx ip
        0xe254_4001, // subs r4, r4, #1
        0x1aff_fffb, // bne loop
        0xe8bd_8010, // pop {r4, pc}
        0xe1a0_0000,
        host_slot(0), // slot
    ];
    // SAFETY: the just-committed code page; no guest thread is running.
    unsafe { (host_of(CODE_BASE) as *mut [u32; 9]).write(words) };
    let code = CodeMap::portable(&[Module32 {
        name: "timing".into(),
        base: CODE_BASE as u32,
        size: 4096,
        image: crate::loader::Image {
            text: (0, 36),
            rodata: (0, 0),
            data: (0, 0),
            bss: 0,
            bytes: vec![],
            build_id: [0; 32],
        },
        dynamic: Default::default(),
    }]);
    let host = HostEntry { name: "nothing".into(), address: host_slot(0), call: Box::new(|_| {}) };
    assert!(install(code, &readable, &data, Boot::default(), vec![host]).is_empty());
    let p = process();
    let mut t = Thread32::new(p.read_pages.as_ptr(), p.write_pages.as_ptr(), 0);
    t.s.ctx.r[13] = (STACK_BASE + 65536) as u32;
    CURRENT.set(&mut *t);
    const CALLS: u32 = 2_000_000;
    let mut best = f64::MAX;
    for _ in 0..5 {
        let start = std::time::Instant::now();
        assert!(call_current(CODE_BASE as u32, &[CALLS]).is_some(), "{:?}", t.stop);
        best = best.min(start.elapsed().as_nanos() as f64 / f64::from(CALLS));
    }
    CURRENT.set(std::ptr::null_mut());
    assert_eq!(host_calls(), [("nothing".to_string(), 5 * u64::from(CALLS))]);
    eprintln!("host call    {best:6.2} ns (with 4 guest instructions)");
}
