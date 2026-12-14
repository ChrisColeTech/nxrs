//! Immutable NSO text and takeover addresses are shared by all guest threads.
//! Allocate only the directory branches and decode pages reached by execution.
use super::{execute_at, lower, Error, Flow, Memory, Op, State};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;

type Table<T> = Box<[OnceLock<T>; 1024]>;
/// One decoded op per text word, or zero. The op is all of the published data
/// (it points at nothing), so relaxed loads and stores are enough, and a
/// slot's one load both tests and fetches it. Only `Op::pack` words are stored.
type Page = Box<[AtomicU64; 1024]>;

pub(super) struct Cache(Table<Table<Page>>);

fn empty<T>() -> Table<T> {
    Box::new(std::array::from_fn(|_| OnceLock::new()))
}

fn blank() -> Page {
    Box::new(std::array::from_fn(|_| AtomicU64::new(0)))
}

impl Default for Cache {
    fn default() -> Self {
        Self(empty())
    }
}

impl Cache {
    pub(super) fn dispatch(
        &self,
        s: &mut State,
        mem: &mut impl Memory,
        fetch: impl FnMut(u32) -> Option<u32>,
        special: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, Error> {
        self.slice(s, mem, fetch, special, || crate::kernel::sched().guest_quantum(), |_, _, _| {})
    }

    pub(super) fn slice(
        &self,
        s: &mut State,
        mem: &mut impl Memory,
        mut fetch: impl FnMut(u32) -> Option<u32>,
        special: impl Fn(u32) -> bool,
        checkpoint: impl FnOnce(),
        mut observe: impl FnMut(&State, u32, &Op),
    ) -> Result<Option<u32>, Error> {
        const BUDGET: usize = 16384;
        let mut left = BUDGET;
        let mut pc = s.r[15];
        loop {
            if pc & 3 != 0 {
                if left != BUDGET && special(pc) {
                    return Ok(None);
                }
                // A misaligned target cannot reuse the preceding word.
                let _ = fetch(pc);
                return Err(Error::Target(pc));
            }
            let base = pc & !4095;
            let directory = self.0[(pc >> 22) as usize].get_or_init(empty);
            let page = directory[(pc >> 12 & 1023) as usize].get_or_init(blank);
            // Chain branches in this page. Include the alignment bits in the guard
            // so a BX to the middle of a cached instruction goes back to fetch.
            while pc & !0xffc == base {
                let slots = &page[(pc >> 2 & 1023) as usize..];
                let count = slots.len().min(left);
                for slot in &slots[..count] {
                    // SAFETY: the page holds zeros and `pack` words only.
                    let op = match unsafe { Op::unpack(slot.load(Relaxed)) } {
                        Some(op) => op,
                        None => {
                            s.r[15] = pc;
                            let host = special(pc);
                            if host && left != BUDGET {
                                return Ok(None);
                            }
                            let word = fetch(pc).ok_or(Error::Target(pc))?;
                            let op = lower(pc, word);
                            // Explicit call of a taken-over original. Never publish it.
                            if !host {
                                slot.store(op.pack(), Relaxed);
                            }
                            op
                        }
                    };
                    left -= 1;
                    observe(s, pc, &op);
                    match execute_at(s, mem, &op, pc, |_| Ok(())) {
                        Ok(Flow::Next) => pc = pc.wrapping_add(4),
                        Ok(Flow::Branch) => {
                            pc = s.r[15];
                            break;
                        }
                        Ok(Flow::Svc(id)) => return Ok(Some(id)),
                        Err(e) => {
                            s.r[15] = pc;
                            return Err(e);
                        }
                    }
                }
                if left == 0 {
                    s.r[15] = pc;
                    checkpoint();
                    return Ok(None);
                }
            }
        }
    }
}

#[test]
fn only_a_complete_quantum_offers_the_core() {
    let cache = Cache::default();
    let mut s = State::default();
    let mut mem = super::Window::new(0x1000, &mut []).unwrap();
    let mut offers = 0;
    // ADD then B back to the ADD. Warm and cold resumes have the same budget.
    let fetch = |pc| Some(if pc == 0 { 0xe280_0001 } else { 0xeaff_fffd });
    for _ in 0..2 {
        cache.slice(&mut s, &mut mem, fetch, |_| false, || offers += 1, |_, _, _| {}).unwrap();
    }
    assert_eq!((s.r[0], s.r[15], offers), (16384, 0, 2));
    let cache = Cache::default();
    cache.slice(&mut s, &mut mem, fetch, |pc| pc == 4, || offers += 1, |_, _, _| {}).unwrap();
    assert_eq!((s.r[0], s.r[15], offers), (16385, 4, 2));
    assert_eq!(cache.slice(&mut s, &mut mem, |_| Some(0xef00_0007), |_| false, || offers += 1, |_, _, _| {}), Ok(Some(7)));
    assert_eq!(offers, 2);
}
