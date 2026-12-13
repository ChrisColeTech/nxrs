//! Immutable NSO text and takeover addresses are shared by all guest threads.
//! Allocate only the directory branches and decode pages reached by execution.
use super::{lower, step, Error, Memory, Op, State};
use std::sync::OnceLock;

type Table<T> = Box<[OnceLock<T>; 1024]>;
type Page = Table<Op>;

pub(super) struct Cache(Table<Table<Page>>);

fn empty<T>() -> Table<T> {
    Box::new(std::array::from_fn(|_| OnceLock::new()))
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
        mut fetch: impl FnMut(u32) -> Option<u32>,
        special: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, Error> {
        const BUDGET: usize = 16384;
        let mut left = BUDGET;
        loop {
            let pc = s.r[15];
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
            let page = directory[(pc >> 12 & 1023) as usize].get_or_init(empty);
            // Chain branches in this page. Include the alignment bits in the guard
            // so a BX to the middle of a cached instruction goes back to fetch.
            while s.r[15] & !0xffc == base {
                let mut pc = s.r[15];
                for slot in &page[(pc >> 2 & 1023) as usize..] {
                    let original;
                    let op = match slot.get() {
                        Some(op) => op,
                        None => {
                            let host = special(pc);
                            if host && left != BUDGET {
                                return Ok(None);
                            }
                            let word = fetch(pc).ok_or(Error::Target(pc))?;
                            if host {
                                // Explicit call of a taken-over original. Never publish it.
                                original = lower(pc, word);
                                &original
                            } else {
                                slot.get_or_init(|| lower(pc, word))
                            }
                        }
                    };
                    if let Some(id) = step(s, mem, op, |_| Ok(()))? {
                        return Ok(Some(id));
                    }
                    left -= 1;
                    if left == 0 {
                        return Ok(None);
                    }
                    pc = pc.wrapping_add(4);
                    if s.r[15] != pc {
                        break;
                    }
                }
            }
        }
    }
}
