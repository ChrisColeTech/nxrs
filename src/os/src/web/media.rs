//! Requests to the page's media worker (`src/front/web/page/media-worker.js`, WEB-W10d): the browser's WebCodecs
//! decoders, through a table of slots in linear memory (the I/O worker's design, `io.rs`).
//!
//! Table (32-bit words): header 16 words — `[0]` doorbell, `[1]` slot count, `[2]` protocol version, `[3]` slots
//! freed. Then [`SLOTS`] slots of 16 words: `[0]` state (0 idle, 4 claimed, 1 requested, 3 taken by the worker,
//! 2 done), `[1]` op, `[2]` decoder id, `[3..5)` address, `[5]` length (decode) or capacity (take), `[6..8)` time
//! in µs, `[8]` flags (bit 0: key chunk), `[9]` result (negative: failed). A taken picture adds `[10]` width,
//! `[11]` height, `[12..14)` its time, `[14]` colour (bit 0 matrix declared, bit 1 BT.709, bit 2 full range);
//! `[15]` the bytes a picture needs when the capacity was too small (result -2).
//!
//! Pictures are tight NV12: luma rows of `stride` (the width rounded up to even) bytes, then (height + 1) / 2
//! chroma rows of `stride` bytes (U, V interleaved).

use std::sync::atomic::{AtomicU32, Ordering::*};
use std::sync::OnceLock;
use std::time::Instant;

const HEADER: usize = 16;
const SLOT: usize = 16;
const SLOTS: usize = 16;
const VERSION: u32 = 1;
pub const OP_OPEN_H264: u32 = 1;
pub const OP_DECODE: u32 = 2;
pub const OP_TAKE: u32 = 3;
pub const OP_DRAIN: u32 = 4;
pub const OP_RESET: u32 = 5;
pub const OP_CLOSE: u32 = 6;
const IDLE: u32 = 0;
const REQUESTED: u32 = 1;
const DONE: u32 = 2;
const CLAIMED: u32 = 4;

fn table() -> &'static [AtomicU32] {
    static T: OnceLock<&'static [AtomicU32]> = OnceLock::new();
    T.get_or_init(|| {
        let t = super::block(HEADER + SLOT * SLOTS);
        t[1].store(SLOTS as u32, Relaxed);
        t[2].store(VERSION, Release);
        // SAFETY: the table lives for the process; the page posts its address to the media worker
        unsafe { super::nxweb_media_start(t.as_ptr() as *const u32) };
        crate::log!(
            "web: media worker table at {:#x} ({SLOTS} slots)",
            t.as_ptr() as usize
        );
        t
    })
}

/// A request's input words (`[1..9)` of the slot, from op).
#[derive(Default, Clone, Copy)]
pub struct Req {
    pub op: u32,
    pub id: u32,
    pub addr: u64,
    pub len: u32,
    pub pts: i64,
    pub flags: u32,
}

/// The slot's words `[9..16)` after the worker answered.
#[derive(Default, Clone, Copy, Debug)]
pub struct Ans {
    pub result: i32,
    pub w: u32,
    pub h: u32,
    pub pts: i64,
    pub colour: u32,
    pub need: u32,
}

/// One request; None when `limit_ms` passed first (the slot is then left to the worker and never reused: what it
/// points at must stay alive).
pub fn request(r: Req, limit_ms: f64) -> Option<Ans> {
    let t = table();
    let i = loop {
        if let Some(i) = (0..SLOTS).find(|&i| {
            t[HEADER + i * SLOT]
                .compare_exchange(IDLE, CLAIMED, AcqRel, Relaxed)
                .is_ok()
        }) {
            break i;
        }
        let freed = t[3].load(Acquire);
        super::wait(&t[3], freed, 5.0);
    };
    let s = &t[HEADER + i * SLOT..HEADER + (i + 1) * SLOT];
    for (w, v) in [
        (1, r.op),
        (2, r.id),
        (3, r.addr as u32),
        (4, (r.addr >> 32) as u32),
        (5, r.len),
        (6, r.pts as u32),
        (7, (r.pts >> 32) as u32),
        (8, r.flags),
        (9, 0),
    ] {
        s[w].store(v, Relaxed);
    }
    s[0].store(REQUESTED, Release);
    t[0].fetch_add(1, AcqRel);
    super::wake(&t[0]);
    let t0 = Instant::now();
    let mut said = false;
    loop {
        let st = s[0].load(Acquire);
        if st == DONE {
            break;
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        if ms >= limit_ms {
            crate::log!(
                "[RED] web: a media request (op {}, decoder {}) had no answer from the page's media worker in {limit_ms:.0} ms",
                r.op,
                r.id
            );
            return None;
        }
        if !said && ms >= 5_000.0 {
            said = true;
            crate::log!(
                "[RED] web: a media request (op {}, decoder {}) has waited 5 s for the media worker",
                r.op,
                r.id
            );
        }
        super::wait(&s[0], st, 100.0);
    }
    let w = |k: usize| s[k].load(Acquire);
    let a = Ans {
        result: w(9) as i32,
        w: w(10),
        h: w(11),
        pts: (w(12) as u64 | ((w(13) as u64) << 32)) as i64,
        colour: w(14),
        need: w(15),
    };
    s[0].store(IDLE, Release);
    t[3].fetch_add(1, AcqRel);
    super::wake(&t[3]);
    Some(a)
}
