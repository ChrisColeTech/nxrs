//! Sample whole interpreter dispatches, including short calls. Frequencies
//! are instruction counts, not wall or CPU time. Never run an op twice.
use super::{Kind, Op, State};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Default)]
pub(crate) struct Sampler {
    handle: u32,
    rng: u32,
    slices: u64,
    selected: u64,
    ops: u64,
    skipped: u64,
    branches: u64,
    extended: u64,
    omitted: u64,
    next_pc: u32,
    run: u64,
    runs: u64,
    decoded: u64,
    four: u64,
    eight: u64,
    sites: HashMap<(u32, u32), u32>,
}

impl Sampler {
    pub(crate) fn enabled() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("NXRS_A32_SAMPLE").as_deref() == Ok("1"))
    }

    pub(crate) fn new(handle: u32) -> Box<Self> {
        Box::new(Self {
            handle,
            rng: (handle ^ 0x5392_841a).max(1),
            ..Self::default()
        })
    }

    pub(super) fn select(&mut self) -> bool {
        self.slices += 1;
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        let sample = self.rng & 127 == 0;
        self.selected += sample as u64;
        sample
    }

    fn end_run(&mut self) {
        if self.run == 0 {
            return;
        }
        self.runs += 1;
        self.decoded += self.run;
        if self.run >= 4 {
            self.four += self.run;
        }
        if self.run >= 8 {
            self.eight += self.run;
        }
        self.run = 0;
    }

    pub(super) fn visit(&mut self, state: &State, pc: u32, op: &Op) {
        self.ops += 1;
        // Count possible straight-line spans, not just taken branches.
        let branch = matches!(op.kind, Kind::Branch | Kind::Bx | Kind::LoadPcPre)
            // A cached LDM with PC in its list, or LDR into PC.
            || op.kind == Kind::Block && op.arg & 0x10_8000 == 0x10_8000
            || op.kind == Kind::Single && op.arg & 0x10_f000 == 0x10_f000;
        let barrier = branch || matches!(op.kind, Kind::Extended | Kind::Svc);
        if barrier || pc != self.next_pc || pc & 4095 == 0 {
            self.end_run();
        }
        if !barrier {
            self.run += 1;
            self.next_pc = pc.wrapping_add(4);
        }
        let raw = op.kind == Kind::Extended;
        let cond = if raw { (op.arg >> 28) as u8 } else { op.cond };
        if cond < 14 && !state.holds(cond) {
            self.skipped += 1;
        } else if raw {
            self.extended += 1;
            let key = (pc, op.arg);
            if let Some(n) = self.sites.get_mut(&key) {
                *n += 1;
            } else if self.sites.len() < 4096 {
                self.sites.insert(key, 1);
            } else {
                self.omitted += 1;
            }
        } else if branch {
            self.branches += 1;
        }
    }

    pub(super) fn report(&mut self) {
        self.end_run();
        if self.ops < 1_000_000 {
            return;
        }
        let mut sites: Vec<_> = self.sites.drain().collect();
        sites.sort_unstable_by_key(|&(_, n)| std::cmp::Reverse(n));
        let top = sites.iter().take(12).map(|((pc, word), n)| format!("{pc:08x}:{word:08x}={n}"))
            .collect::<Vec<_>>().join(" ");
        let (words, tail) = ranked_words(&mut sites);
        crate::rt::log(&format!(
            "A32 extended t{:x}: {tail} other counted, {} omitted; word=count {words}",
            self.handle, self.omitted
        ));
        crate::rt::log(&format!(
            "A32 spans t{:x}: {} runs, {} decoded slots, {} in runs >=4, {} in runs >=8 of {} ops",
            self.handle, self.runs, self.decoded, self.four, self.eight, self.ops
        ));
        crate::rt::log(&format!(
            "A32 mix t{:x}: {}/{} slices, {} ops, {} skipped, {} decoded branches, {} extended ({} site counts omitted); pc:word=count {top}",
            self.handle, self.selected, self.slices, self.ops, self.skipped,
            self.branches, self.extended, self.omitted
        ));
        *self = Self {
            rng: self.rng,
            handle: self.handle,
            sites: std::mem::take(&mut self.sites),
            ..Self::default()
        };
    }
}

// Reuse the bounded site scratch after formatting the per-PC report.
// Keep the complete encoding, including condition and register fields.
fn ranked_words(sites: &mut Vec<((u32, u32), u32)>) -> (String, u64) {
    sites.sort_unstable_by_key(|&((_, word), _)| word);
    sites.dedup_by(|a, b| {
        if a.0.1 != b.0.1 {
            return false;
        }
        b.1 += a.1;
        true
    });
    sites.sort_unstable_by_key(|&((_, word), n)| (std::cmp::Reverse(n), word));
    let tail = sites.iter().skip(12).map(|&(_, n)| u64::from(n)).sum();
    let top = sites.iter().take(12).map(|((_, word), n)| format!("{word:08x}={n}"))
        .collect::<Vec<_>>().join(" ");
    (top, tail)
}

#[test]
fn extended_words_include_sites_below_the_per_pc_cutoff() {
    let mut sites: Vec<_> = (0..14).map(|i| ((4 * i, i), 5)).collect();
    sites.extend([((60, 99), 3), ((64, 99), 4), ((68, 99), 2)]);
    let (top, tail) = ranked_words(&mut sites);
    assert!(top.starts_with("00000063=9 00000000=5 "));
    assert_eq!((top.split_whitespace().count(), tail), (12, 15));
}

#[test]
fn spans_stop_at_pages_branches_and_dispatch_returns() {
    let mut sampler = Sampler::new(1);
    let state = State::default();
    let add = super::lower(0, 0xe280_0002);
    let branch = super::lower(0, 0x0aff_fffe); // untaken EQ still ends a span
    for pc in (0xff8..0x1010).step_by(4) {
        sampler.visit(&state, pc, &add);
    }
    sampler.visit(&state, 0x1010, &branch);
    for pc in (0x1014..0x1034).step_by(4) {
        sampler.visit(&state, pc, &add);
    }
    sampler.report();
    sampler.visit(&state, 0x1034, &add);
    sampler.report();
    assert_eq!((sampler.runs, sampler.decoded, sampler.four, sampler.eight), (4, 15, 12, 8));
    sampler.visit(&state, 0x1038, &super::lower(0x1038, 0xe5bc_fbc8));
    assert_eq!((sampler.branches, sampler.decoded, sampler.extended), (1, 15, 0));
}

#[test]
fn sampled_slice_preserves_predication_registers_and_svc() {
    let mut sampler = Sampler::new(0x1001);
    let mut s = State::default();
    let mut mem = super::Window::new(0x1000, &mut []).unwrap();
    let code = [0x0280_0001, 0xe280_0002, 0xef00_0007];
    let result = super::Cache::default().slice(
        &mut s, &mut mem, |pc| code.get(pc as usize / 4).copied(),
        |_| false, || panic!("unexpected quantum"),
        |state, pc, op| sampler.visit(state, pc, op),
    );
    assert_eq!(result, Ok(Some(7)));
    assert_eq!((s.r[0], s.r[15], sampler.ops, sampler.skipped), (2, 12, 3, 1));
}
