//! Which guest memory ranges a GPU-resident colour target owns, and what the executor must do when
//! the guest touches them (3DS-W5d). A colour target stays a host image between passes and command
//! lists; its bytes reach guest memory only when something reads them there. The table is pure: the
//! executor (`vk.rs`) asks it what to do and does it (read back, upload, clear). Azahar's
//! `rasterizer_cache` is the model: surfaces are flushed on CPU/transfer reads of their range and
//! invalidated by writes into it.
//!
//! A target's state:
//! - `dirty`: the GPU holds bytes newer than guest memory (a pass drew, no read-back since).
//! - `stale`: guest memory holds bytes newer than the GPU copy (a transfer, copy, DMA or partial
//!   fill wrote the range, or another target drew over it): the next pass uploads first.
//! - `clear`: a fill covered the whole target: the next pass clears to this colour instead of
//!   uploading (guest memory holds the same pattern).
//! - `guest_hash`: the guest bytes' hash at the last sync; a pass that finds other bytes there
//!   (a CPU write no hook saw) uploads them (the guest's write wins).

use std::collections::HashMap;

/// a colour target's identity: (address, colour format, width, height)
pub type Key = (u32, u32, u32, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub start: u32,
    pub end: u32,
    pub dirty: bool,
    pub stale: bool,
    pub clear: Option<[f32; 4]>,
    pub guest_hash: Option<u64>,
    /// the command list the guest bytes were last checked against `guest_hash` in
    pub checked: u64,
}

/// what a pass into a target starts with
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// the host image is current: load it
    Keep,
    /// upload guest memory into the image first
    Upload,
    /// clear the image to this colour (a whole-target fill)
    Clear([f32; 4]),
}

#[derive(Default)]
pub struct Table {
    pub targets: HashMap<Key, State>,
}

fn overlaps(s: &State, start: u32, end: u32) -> bool {
    s.start < end && start < s.end
}

impl Table {
    /// the byte range a target covers
    pub fn range(key: Key, bpp: u32) -> (u32, u32) {
        (key.0, key.0.saturating_add(key.2 * key.3 * bpp))
    }

    /// the dirty targets other than `except` whose range overlaps [start, end): the executor reads
    /// them back (and calls `synced`) before the guest bytes there are read or partly overwritten
    pub fn dirty_in(&self, start: u32, end: u32, except: Option<Key>) -> Vec<Key> {
        let mut keys: Vec<Key> = self
            .targets
            .iter()
            .filter(|(k, s)| s.dirty && overlaps(s, start, end) && Some(**k) != except)
            .map(|(k, _)| *k)
            .collect();
        keys.sort();
        keys
    }

    /// a read-back wrote the target's bytes to guest memory (their hash `hash`)
    pub fn synced(&mut self, key: Key, hash: u64) {
        if let Some(s) = self.targets.get_mut(&key) {
            s.dirty = false;
            s.guest_hash = Some(hash);
        }
    }

    /// guest memory in [start, end) was written by something other than a pass (a transfer, a
    /// copy, a DMA, a partial fill): the targets there are stale. The caller read back the dirty
    /// ones first (`dirty_in`); one still dirty here loses its GPU bytes to the guest's write.
    pub fn written(&mut self, start: u32, end: u32) {
        for s in self.targets.values_mut() {
            if overlaps(s, start, end) {
                s.dirty = false;
                s.stale = true;
                s.clear = None;
            }
        }
    }

    /// a memory fill over [start, end): a target it covers whole is cleared to `color` (when the
    /// pattern is one colour of the target's format) at its next pass; a partly covered one is stale
    pub fn filled(&mut self, start: u32, end: u32, color: impl Fn(Key) -> Option<[f32; 4]>) {
        for (key, s) in self.targets.iter_mut() {
            if !overlaps(s, start, end) {
                continue;
            }
            let whole = start <= s.start && s.end <= end;
            match (whole, color(*key)) {
                (true, Some(c)) => {
                    s.dirty = false;
                    s.stale = false;
                    s.clear = Some(c);
                    // the guest now holds the fill: the next check takes its hash as the truth
                    s.guest_hash = None;
                }
                _ => {
                    s.dirty = false;
                    s.stale = true;
                    s.clear = None;
                }
            }
        }
    }

    /// a pass into `key` (range [start, end)) begins in command list `list`. `guest_hash` hashes
    /// the guest bytes now (asked at most once a list per target). Returns how the image starts;
    /// the target is dirty afterwards. Other targets overlapping it must have been read back by
    /// the caller (`dirty_in`); they become stale (this pass owns those bytes now).
    pub fn begin_pass(&mut self, key: Key, start: u32, end: u32, list: u64, guest_hash: impl FnOnce() -> u64) -> Start {
        for (k, s) in self.targets.iter_mut() {
            if *k != key && overlaps(s, start, end) {
                s.dirty = false;
                s.stale = true;
                s.clear = None;
            }
        }
        let s = self.targets.entry(key).or_insert(State { start, end, stale: true, ..Default::default() });
        let mut how = if let Some(c) = s.clear.take() {
            Start::Clear(c)
        } else if s.stale {
            Start::Upload
        } else {
            Start::Keep
        };
        // a CPU write no hook saw: the guest's bytes win (checked once a list)
        if how == Start::Keep && s.checked != list {
            let now = guest_hash();
            if s.guest_hash.is_some_and(|h| h != now) {
                how = Start::Upload;
            }
            s.guest_hash = Some(now);
        } else if how == Start::Upload {
            s.guest_hash = Some(guest_hash());
        }
        s.checked = list;
        s.stale = false;
        s.dirty = true;
        how
    }

    /// a target's host image went away (evicted): its bytes must be in guest memory first
    pub fn forget(&mut self, key: Key) {
        self.targets.remove(&key);
    }
}

/// a fast 64-bit hash of guest bytes (four independent lanes, 32 bytes a step)
pub fn fast_hash(bytes: &[u8]) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut lanes = [K, K.rotate_left(17), K.rotate_left(31), K.rotate_left(47)];
    let mut chunks = bytes.chunks_exact(32);
    for c in &mut chunks {
        for (i, lane) in lanes.iter_mut().enumerate() {
            let w = u64::from_le_bytes(c[i * 8..i * 8 + 8].try_into().unwrap());
            *lane = (*lane ^ w).wrapping_mul(K).rotate_left(29);
        }
    }
    let mut h = bytes.len() as u64;
    for lane in lanes {
        h = (h ^ lane).wrapping_mul(K).rotate_left(23);
    }
    for &b in chunks.remainder() {
        h = (h ^ b as u64).wrapping_mul(K);
    }
    h
}
