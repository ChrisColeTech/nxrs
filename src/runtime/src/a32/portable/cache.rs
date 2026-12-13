//! Immutable NSO text and takeover addresses are shared by all guest threads.
//! Allocate only the directory branches and decode pages reached by execution.
use super::{execute_at, lower, Error, Flow, Memory, Op, State};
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
            let page = directory[(pc >> 12 & 1023) as usize].get_or_init(empty);
            // Chain branches in this page. Include the alignment bits in the guard
            // so a BX to the middle of a cached instruction goes back to fetch.
            while pc & !0xffc == base {
                let slots = &page[(pc >> 2 & 1023) as usize..];
                let count = slots.len().min(left);
                for slot in &slots[..count] {
                    let original;
                    let op = match slot.get() {
                        Some(op) => op,
                        None => {
                            s.r[15] = pc;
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
                    left -= 1;
                    match execute_at(s, mem, op, pc, |_| Ok(())) {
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
                    return Ok(None);
                }
            }
        }
    }
}
