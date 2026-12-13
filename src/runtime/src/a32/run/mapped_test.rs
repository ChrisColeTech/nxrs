//! Exercise the hosted interpreter with real backed Apple pages, including
//! changes to live permissions after warming up the instruction cache.
use super::*;
use crate::a32::portable::{Error, Memory, State};
use crate::a32::regions::{CODE_BASE, HEAP_BASE, STACK_BASE};
use crate::a32::{host_of, portable_space, Module32};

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
    let words: [u32; 8] = [
        0xe590_1000, // ldr r1,[r0]
        0xe281_1001, // add r1,r1,#1
        0xe580_1000, // str r1,[r0]
        0xe5d0_2001, // ldrb r2,[r0,#1]
        0xe084_4002, // add r4,r4,r2
        0xe5c0_4004, // strb r4,[r0,#4]
        0xe590_3004, // ldr r3,[r0,#4]
        0xeaff_fff7, // b start
    ];
    // SAFETY: this child owns the just-committed aligned code page. No other
    // guest thread exists and the page is immutable after installation.
    unsafe { (host_of(CODE_BASE) as *mut [u32; 8]).write(words) };
    let module = Module32 {
        name: "fixture".into(),
        base: CODE_BASE as u32,
        size: 4096,
        image: crate::loader::Image {
            text: (0, 32),
            rodata: (0, 0),
            data: (0, 0),
            bss: 0,
            bytes: vec![],
            build_id: [0; 32],
        },
        dynamic: Default::default(),
    };
    install(
        CodeMap::portable(&[module]),
        &readable,
        &data,
        Boot::default(),
        vec![],
    );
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
        portable_permission(base, 4096, Some(3), false);
        portable_permission(base + 4096, 4096, None, true);
        assert_eq!(mem.write(a + 4094, [1; 4]), None);
        assert_eq!(mem.read::<4>(a + 4094), None);
        assert_eq!(mem.read::<2>(a + 4094), Some([0; 2]));
    }
    portable_heap(0);
    assert_eq!(mem.read::<1>(HEAP_BASE as u32), None);
    assert_eq!(mem.write(CODE_BASE as u32, [1]), None);
}
