//! Hot mirrors: the GPU copies their CPU writes itself (OOT-FPS3).
//!
//! A mirrored pool's CPU-written pages reach its VRAM buffer through the pool sync: each page is hashed (the upload skip
//! leaves out pages whose bytes the GPU copy already holds), copied into a staging buffer and uploaded. Ocarina of Time
//! rewrites ~57 MB a frame of ~20 pools (1-15 MB each) on every frame, nearly all with the bytes they held, and that
//! hashing and copying is ~3 ms a frame of the replay thread. OOT-HOST imported those pools so the GPU read guest memory
//! itself: the CPU work went, but the draws' reads over PCIe doubled the GPU frame.
//!
//! Here such a pool keeps its VRAM buffer (every draw still reads it) and gets an import of its guest pages beside it
//! (`VK_EXT_external_memory_host`). Its CPU-written ranges are then recorded as copies from the import into the buffer
//! in the submission's upload commands, where the staged uploads went: the GPU reads each written range once, by DMA,
//! and the replay thread neither hashes nor copies it. Everything else about the pool stays: the write watch names the
//! ranges, write-backs in flight hold their ranges back, landings bring the GPU's writes into guest memory, pages held
//! on the device are not copied (`mem`'s sync sends a range touching one the staged way, as before).
//!
//! The rule (`Hot`): a pool written by the CPU (at least `MIN_BYTES` over a frame's syncs) on `HOT_FRAMES` frames in a
//! row, gaps of up to two frames allowed (double-buffered pools are written every other frame), and of `MIN_SIZE` or more (small per-draw
//! constant pools stay as they are). An import is tried once per pool. `NXGFX_HOT_COPY=0`: off.

use std::sync::atomic::{AtomicU64, Ordering};

/// Writes of at least this many bytes in one sync count a frame.
pub const MIN_BYTES: u64 = 64 << 10;
/// Pools from this size on (smaller ones cost little to hash and are often per-draw constants).
pub const MIN_SIZE: u64 = 1 << 20;
/// Frames written in a row (one-frame gaps allowed) before a pool's import is made.
pub const HOT_FRAMES: u32 = 60;

/// Per pool: how long the CPU has written it frame after frame, and whether its import was tried.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hot {
    /// the last frame counted, and how many counted frames in a row
    last: u64,
    run: u32,
    /// the frame `acc` adds up (a pool's writes may reach several syncs of a frame: pieces under a write-back in
    /// flight wait for a later sync)
    cur: u64,
    acc: u64,
    pub tried: bool,
}

impl Hot {
    /// A sync of frame `frame` found `bytes` CPU-written in the pool of `size`: true when the pool has just become hot
    /// (its import is to be made now; the caller sets `tried` whatever the import gives). A frame counts once its
    /// syncs found `MIN_BYTES` in all.
    pub fn note(&mut self, frame: u64, bytes: u64, size: u64) -> bool {
        if self.tried || size < MIN_SIZE {
            return false;
        }
        if frame != self.cur {
            self.cur = frame;
            self.acc = 0;
        }
        let before = self.acc;
        self.acc = self.acc.saturating_add(bytes);
        if before >= MIN_BYTES || self.acc < MIN_BYTES {
            return false;
        }
        self.run = if self.run > 0 && frame > self.last && frame - self.last <= 3 { self.run + 1 } else { 1 };
        self.last = frame;
        self.run >= HOT_FRAMES
    }
}

pub fn on() -> bool {
    if cfg!(test) {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // Apple hosts: off unless asked (`1`). It needs a write watch, so it was never reached there before the
    // page-protection watch, and it is not proven there: an import is a Metal buffer over the guest's own pages,
    // whose protection that watch changes all the time and which on iOS are a shared file mapping. With the watch
    // on, NSMBU on an M5 imported two pools (11 MB) and drew right; nothing was measured for or against it
    // (docs/waves/IOS-IPA.md §8l)
    *ON.get_or_init(|| match std::env::var("NXGFX_HOT_COPY").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg!(not(target_vendor = "apple")),
    })
}

/// Bytes the GPU copied from imports a frame; pools given an import, imports refused (since start).
pub static COPIED_B: AtomicU64 = AtomicU64::new(0);
pub static POOLS: AtomicU64 = AtomicU64::new(0);
pub static POOLS_B: AtomicU64 = AtomicU64::new(0);
pub static REFUSED: AtomicU64 = AtomicU64::new(0);
/// Bytes of hot pools sent the staged way because a page of the range was held on the device, a frame.
pub static STAGED_B: AtomicU64 = AtomicU64::new(0);

/// The pools line's part.
pub fn summary(frames: f64) -> String {
    if !on() {
        return String::new();
    }
    let mb = |a: &AtomicU64| a.swap(0, Ordering::Relaxed) as f64 / frames / 1048576.0;
    let (c, s) = (mb(&COPIED_B), mb(&STAGED_B));
    format!(
        "; hot copies (NXGFX_HOT_COPY): {} pools ({} MB) imported, {} refused; {c:.2} MB a frame copied by the GPU from them, {s:.2} MB staged (held pages)",
        POOLS.load(Ordering::Relaxed),
        POOLS_B.load(Ordering::Relaxed) >> 20,
        REFUSED.load(Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    /// A pool written every frame (or every other) becomes hot at its `HOT_FRAMES`th frame, once.
    #[test]
    fn written_on_every_frame_or_every_other_becomes_hot() {
        let mut h = Hot::default();
        for f in 1..HOT_FRAMES as u64 {
            assert!(!h.note(100 + f, MB, 8 * MB), "frame {f}");
            // a second sync of the same frame counts nothing
            assert!(!h.note(100 + f, MB, 8 * MB));
        }
        assert!(h.note(100 + HOT_FRAMES as u64, MB, 8 * MB));
        let mut h = Hot::default();
        let hot: Vec<u32> = (1..=HOT_FRAMES).filter(|&k| h.note(2 * k as u64, MB, 8 * MB)).collect();
        assert_eq!(hot, vec![HOT_FRAMES], "every other frame");
    }

    /// Gaps of more than one frame start again; small writes, small pools and a pool tried once never become hot.
    #[test]
    fn gaps_small_writes_small_pools_and_tried_pools_stay_as_they_are() {
        let mut h = Hot::default();
        for f in 1..HOT_FRAMES as u64 {
            assert!(!h.note(f, MB, 8 * MB));
        }
        assert!(!h.note(HOT_FRAMES as u64 + 3, MB, 8 * MB), "a gap of three frames starts the run again");
        let mut h = Hot::default();
        assert!(!(1..=200).any(|f| h.note(f, MIN_BYTES - 1, 8 * MB)), "small writes");
        // a frame's writes add up over its syncs
        let mut h = Hot::default();
        let hot: Vec<u64> = (1..=HOT_FRAMES as u64)
            .filter(|&f| h.note(f, MIN_BYTES / 2, 8 * MB) | h.note(f, MIN_BYTES / 2, 8 * MB))
            .collect();
        assert_eq!(hot, vec![HOT_FRAMES as u64], "two half syncs a frame");
        let mut h = Hot::default();
        assert!(!(1..=200).any(|f| h.note(f, MB, MIN_SIZE - 1)), "small pool");
        let mut h = Hot { tried: true, ..Hot::default() };
        assert!(!(1..=200).any(|f| h.note(f, MB, 8 * MB)), "tried once");
    }
}
