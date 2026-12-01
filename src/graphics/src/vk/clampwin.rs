//! Indirect draw records held to the device's limits, kept for the draws that follow (MKW-2; `NXGFX_CLAMP_WINDOW=0`:
//! off).
//!
//! A plain indirect draw's record is held to `exec::draw_limits` before the draw reads it (a count from garbage made
//! the GPU work for ever): a copy into staging and a compute dispatch, which may not be inside a render pass. Made
//! once per draw, that ended the pass at every indirect draw and began it again: Mario Kart World draws its world
//! with 400-950 indirect indexed draws a frame in Free Roam, so a frame was 630-1,130 passes, each with its end, its
//! barriers, a dispatch and its begin (a Grand Prix frame: ~200).
//!
//! Here a submission (`queue::Sub::clamp`) remembers the staged copies it made. A record already held is drawn from
//! its copy with the pass left open. A record not held ends the pass as before, and when it lies one step after a
//! record just missed (the game walks an array of records), the records after it are held with it, up to `WINDOW`
//! and to its pool's end, in the one copy and dispatch.
//!
//! A copy is the record as the GPU held it when the copy was made, so it stands only while the GPU does not write
//! the record: `mem::note_gpu_write` (every write the GPU makes to guest memory in a recording: storage buffers a
//! draw or dispatch writes, buffer copies, clears, uniform updates, append counters) drops the windows it touches,
//! and the draw kinds and dispatches recorded elsewhere drop them all (`exec`). The CPU's writes reach the GPU only
//! between recordings, and a window lives in its recording alone. A parallel segment has its own recording: its
//! windows are made in its own command buffer, after every earlier segment's work.

use ash::vk;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The most records one window holds.
pub const WINDOW: u32 = 256;
/// The most windows a recording keeps (the oldest go first).
const MAX_WINDOWS: usize = 32;
/// The largest step between two records that makes them one array.
const MAX_STRIDE: u64 = 256;

/// The step last seen between two records of 16 bytes and of 20 (0: none yet), by any recording (`plan`).
static LEARNED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Indirect draws that found their record held, that did not (the pass ended), and the records held at those.
pub static HITS: AtomicU64 = AtomicU64::new(0);
pub static MISSES: AtomicU64 = AtomicU64::new(0);
pub static HELD: AtomicU64 = AtomicU64::new(0);

/// `NXGFX_CLAMP_WINDOW` (default on; `0`: every indirect draw's record is held on its own, ending its pass).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NXGFX_CLAMP_WINDOW").as_deref() != Ok("0"))
}

#[derive(Clone, Copy, Debug)]
struct Win {
    /// the first record's address as the game names it, and as the pools hold it (a sparse virtual pool's physical
    /// address; the same otherwise)
    at: [u64; 2],
    stride: u32,
    n: u32,
    /// a record's bytes (16: a draw's, 20: an indexed draw's)
    rec: u32,
    buf: vk::Buffer,
    off: u64,
}

impl Win {
    fn bytes(&self) -> u64 {
        (self.n as u64 - 1) * self.stride as u64 + self.rec as u64
    }
}

/// A recording's held records.
#[derive(Default)]
pub struct ClampWindows {
    /// the recording they belong to (`Sub::serial`): another one starts empty
    serial: u64,
    wins: Vec<Win>,
    /// the records missed last: (address, bytes)
    recent: [(u64, u32); 4],
    next: usize,
}

impl ClampWindows {
    fn of(&mut self, serial: u64) {
        if self.serial != serial {
            self.serial = serial;
            self.wins.clear();
            self.recent = [(0, 0); 4];
        }
    }

    /// Where the `rec`-byte record at `at` is held, if it is.
    pub fn find(&mut self, serial: u64, at: u64, rec: u32) -> Option<(vk::Buffer, u64)> {
        self.of(serial);
        self.wins.iter().rev().find_map(|w| {
            let d = at.checked_sub(w.at[0])?;
            (w.rec == rec && d % w.stride as u64 == 0 && d / (w.stride as u64) < w.n as u64)
                .then_some((w.buf, w.off + d))
        })
    }

    /// The records to hold at a miss of the `rec`-byte record at `at`, `room` bytes before its pool's end: (the step
    /// between them, how many of them lie before `at`, how many in all). One (`(rec, 0, 1)`) while no step is known.
    /// The step is the distance from a record missed lately that lies `rec` to `MAX_STRIDE` bytes (a multiple of 4)
    /// before this one, or else the step learned last for this record size by any recording (`LEARNED`: the game's
    /// arrays keep their layout from frame to frame, and a recording's first indirect draw would otherwise always be
    /// held alone). With a step, half a window is asked for before `at` and half from it on, up to the room (Mario
    /// Kart World draws the same 229 records 763 times a frame over 17 recordings, each walking the arrays several
    /// times: a window from the missed record on found 3 of 4 draws; the caller drops the half before `at` if it does
    /// not resolve).
    pub fn plan(&mut self, serial: u64, at: u64, rec: u32, room: u64) -> (u32, u32, u32) {
        self.plan_with(serial, at, rec, room, &LEARNED[(rec == 20) as usize])
    }

    /// `plan`, with the step learned across recordings kept in `learned`.
    fn plan_with(&mut self, serial: u64, at: u64, rec: u32, room: u64, learned: &AtomicU64) -> (u32, u32, u32) {
        self.of(serial);
        let seen = self
            .recent
            .iter()
            .filter(|r| r.1 == rec && r.0 != 0 && at > r.0)
            .map(|r| at - r.0)
            .filter(|d| *d >= rec as u64 && *d <= MAX_STRIDE && d % 4 == 0)
            .min();
        self.recent[self.next] = (at, rec);
        self.next = (self.next + 1) % self.recent.len();
        let stride = match seen {
            Some(s) => {
                learned.store(s, Relaxed);
                s
            }
            None => learned.load(Relaxed),
        };
        if stride < rec as u64 || room < rec as u64 {
            return (rec, 0, 1);
        }
        let half = WINDOW as u64 / 2;
        let after = ((room - rec as u64) / stride + 1).min(half);
        let before = (at / stride).min(half);
        (stride as u32, before as u32, (before + after) as u32)
    }

    /// `n` records of `rec` bytes, `stride` apart from `at` (as the game names it, as the pools hold it), are held at
    /// (`buf`, `off`).
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, serial: u64, at: [u64; 2], stride: u32, n: u32, rec: u32, buf: vk::Buffer, off: u64) {
        self.of(serial);
        if n == 0 || stride < rec || stride % 4 != 0 {
            return;
        }
        if self.wins.len() >= MAX_WINDOWS {
            self.wins.remove(0);
        }
        self.wins.push(Win { at, stride, n, rec, buf, off });
        HELD.fetch_add(n as u64, Relaxed);
    }

    /// The GPU writes [a, a + n) in this recording: the windows over any of it no longer hold what a draw would read.
    pub fn written(&mut self, a: u64, n: u64) {
        if self.wins.is_empty() {
            return;
        }
        self.wins
            .retain(|w| !w.at.iter().any(|&b| a < b + w.bytes() && b < a.saturating_add(n)));
    }

    /// Work that may write records without saying where (transform feedback, the other draw kinds, dispatches).
    pub fn clear(&mut self) {
        self.wins.clear();
    }
}

/// The line logged with the translate lines: what the windows did since the last call, per frame over `frames`.
pub fn line(frames: f64) -> String {
    let (h, m, k) = (HITS.swap(0, Relaxed), MISSES.swap(0, Relaxed), HELD.swap(0, Relaxed));
    format!(
        "indirect draw records held to the limits, a frame: {:.1} draws found theirs held (the pass kept), {:.1} did not (the pass ended; {:.1} records held at those) (NXGFX_CLAMP_WINDOW)",
        h as f64 / frames,
        m as f64 / frames,
        k as f64 / frames
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;

    fn buf(n: u64) -> vk::Buffer {
        vk::Buffer::from_raw(n)
    }

    /// A walk over an array of records: the first two miss (the second gives the step), the window made at the
    /// second holds the records around it, each found at its own offset; another recording's first miss takes the
    /// step learned.
    #[test]
    fn an_array_walk_is_held_from_its_second_record() {
        let learned = AtomicU64::new(0);
        let mut w = ClampWindows::default();
        let (base, room) = (0x1000_0000u64, 20 * 1000);
        assert!(w.find(7, base, 20).is_none());
        assert_eq!(w.plan_with(7, base, 20, room, &learned), (20, 0, 1), "no step known: this record alone");
        w.add(7, [base, base], 20, 1, 20, buf(1), 0x40);
        assert_eq!(w.find(7, base, 20), Some((buf(1), 0x40)), "the same record again is held");
        assert!(w.find(7, base + 20, 20).is_none());
        let (stride, before, n) = w.plan_with(7, base + 20, 20, room - 20, &learned);
        assert_eq!((stride, before, n), (20, WINDOW / 2, WINDOW));
        let first = base + 20 - 20 * before as u64;
        w.add(7, [first, first], stride, n, 20, buf(2), 0x100);
        for i in 0..WINDOW as u64 {
            assert_eq!(w.find(7, first + 20 * i, 20), Some((buf(2), 0x100 + 20 * i)));
        }
        // past the window's ends, off its step, and another record size: not held
        assert!(w.find(7, first + 20 * WINDOW as u64, 20).is_none());
        assert!(w.find(7, first - 20, 20).is_none());
        assert!(w.find(7, base + 24, 20).is_none());
        assert!(w.find(7, base + 40, 16).is_none());
        let mut other = ClampWindows::default();
        assert_eq!(
            other.plan_with(9, base + 4000, 20, 20 * 10, &learned),
            (20, WINDOW / 2, WINDOW / 2 + 10),
            "the step learned, and the room of 10 records after it"
        );
    }

    /// The window stops at its pool's end and at address 0, and a step that is no array's (backwards, too far, off
    /// 4 bytes, shorter than a record) holds one record.
    #[test]
    fn a_window_stays_inside_its_pool_and_needs_a_real_step() {
        let learned = AtomicU64::new(0);
        let mut w = ClampWindows::default();
        w.plan_with(1, 0x2000, 20, 1 << 20, &learned);
        // 3 records' room: 32-byte steps, 20-byte records -> at 0, 32, 64
        assert_eq!(w.plan_with(1, 0x2020, 20, 64 + 20, &learned), (32, WINDOW / 2, WINDOW / 2 + 3));
        assert_eq!(
            w.plan_with(1, 0x2020 + 32, 20, 19, &learned),
            (20, 0, 1),
            "no room for one record: the caller's resolve decides"
        );
        let mut low = ClampWindows::default();
        assert_eq!(low.plan_with(1, 64, 20, 1 << 20, &learned), (32, 2, 2 + WINDOW / 2), "two records fit before it");
        let learned = AtomicU64::new(0);
        let mut w = ClampWindows::default();
        w.plan_with(1, 0x9000, 20, 1 << 20, &learned);
        assert_eq!(w.plan_with(1, 0x8000, 20, 1 << 20, &learned), (20, 0, 1), "backwards");
        assert_eq!(w.plan_with(1, 0x8000 + 4096, 20, 1 << 20, &learned), (20, 0, 1), "too far");
        assert_eq!(w.plan_with(1, 0x9000 + 22, 20, 1 << 20, &learned), (20, 0, 1), "off 4 bytes");
        assert_eq!(w.plan_with(1, 0x9000 + 16, 20, 1 << 20, &learned), (20, 0, 1), "records would overlap");
        // two arrays walked in turn: each finds its own last record among the recent ones
        let mut w = ClampWindows::default();
        w.plan_with(1, 0x10000, 20, 1 << 20, &learned);
        w.plan_with(1, 0x50000, 20, 1 << 20, &learned);
        assert_eq!(w.plan_with(1, 0x10000 + 20, 20, 1 << 20, &learned), (20, WINDOW / 2, WINDOW));
        assert_eq!(w.plan_with(1, 0x50000 + 40, 20, 1 << 20, &learned), (40, WINDOW / 2, WINDOW));
    }

    /// A GPU write over any byte of a window drops it (by the game's address or the pools'); a write beside it does
    /// not; another recording starts with none.
    #[test]
    fn a_gpu_write_or_another_recording_drops_the_window() {
        let mut w = ClampWindows::default();
        // 4 records, 32 apart, 20 bytes: the game's 0x1000.., the pools' 0x9000..; bytes [0, 116)
        w.add(3, [0x1000, 0x9000], 32, 4, 20, buf(1), 0);
        w.add(3, [0x4000, 0x4000], 20, 1, 20, buf(2), 0);
        w.written(0x1000 + 116, 64);
        w.written(0x0f00, 0x100);
        assert!(w.find(3, 0x1000 + 96, 20).is_some(), "writes beside it");
        w.written(0x9000 + 115, 1);
        assert!(w.find(3, 0x1000, 20).is_none(), "the last byte, by the pools' address");
        assert!(w.find(3, 0x4000, 20).is_some(), "the other window stands");
        w.add(3, [0x1000, 0x9000], 32, 4, 20, buf(1), 0);
        w.written(0x1000, 4);
        assert!(w.find(3, 0x1000 + 32, 20).is_none(), "by the game's address");
        w.clear();
        assert!(w.find(3, 0x4000, 20).is_none());
        w.add(3, [0x4000, 0x4000], 20, 1, 20, buf(2), 0);
        assert!(w.find(4, 0x4000, 20).is_none(), "another recording");
        assert!(w.find(3, 0x4000, 20).is_none(), "and its windows are gone for good");
    }
}
