use super::Memory;
use crate::a32::{host_of, regions, run, Module32};
use crate::mem::Space;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::SeqCst};

pub(crate) struct Mapped {
    space: &'static Space,
    text: Vec<std::ops::Range<u64>>,
}

impl Mapped {
    pub(crate) fn new(space: &'static Space, modules: &[Module32]) -> Self {
        let text = modules.iter().map(|m| {
            let (off, len) = m.image.text;
            let start = m.base as u64 + off;
            start..start + len
        }).collect();
        Self { space, text }
    }

    pub(crate) fn executable(&self, pc: u32) -> bool {
        let a = pc as u64;
        pc & 3 == 0 && self.text.iter().any(|r| r.start <= a && a + 4 <= r.end)
    }

    pub(crate) fn fetch(&self, pc: u32) -> Option<u32> {
        if !self.executable(pc) { return None; }
        // SAFETY: the loader committed this aligned word in immutable NSO text.
        Some(unsafe { (host_of(pc as u64) as *const u32).read().to_le() })
    }

    fn span(&self, addr: u32, n: usize, write: bool) -> Option<usize> {
        if !run::mapped(addr, u32::try_from(n).ok()?, write) { return None; }
        let a = addr as u64;
        // The standard A32 tables cover the entire reservation. Restrict dynamic
        // regions to active mappings; the heap commits on demand via lazy_fault.
        if a >= regions::HEAP_BASE {
            if a + n as u64 > self.space.heap_limit() { return None; }
        } else if a >= regions::STACK_BASE && !crate::mem::readable(a, n as u64) {
            return None;
        }
        Some(host_of(a) as usize)
    }
}

impl Memory for &Mapped {
    fn read<const N: usize>(&self, a: u32) -> Option<[u8; N]> {
        let p = self.span(a, N, false)?;
        // SAFETY: span checked every page; the backing is contiguous even at page boundaries.
        Some(unsafe { (p as *const [u8; N]).read_unaligned() })
    }

    fn write<const N: usize>(&mut self, a: u32, bytes: [u8; N]) -> Option<()> {
        let p = self.span(a, N, true)?;
        // SAFETY: as above, with write access.
        unsafe { (p as *mut [u8; N]).write_unaligned(bytes) };
        Some(())
    }

    fn exchange<const N: usize>(&mut self, a: u32, old: [u8; N], new: [u8; N]) -> Option<bool> {
        let p = self.span(a, N, true)?;
        if !p.is_multiple_of(N) { return None; }
        macro_rules! cas {
            ($atomic:ty, $int:ty) => {{
                // SAFETY: checked alignment, size and write permission above.
                let cell = unsafe { <$atomic>::from_ptr(p as *mut $int) };
                cell.compare_exchange(<$int>::from_le_bytes(old.as_slice().try_into().ok()?),
                                      <$int>::from_le_bytes(new.as_slice().try_into().ok()?), SeqCst, SeqCst).is_ok()
            }};
        }
        Some(match N {
            1 => cas!(AtomicU8, u8),
            2 => cas!(AtomicU16, u16),
            4 => cas!(AtomicU32, u32),
            8 => cas!(AtomicU64, u64),
            _ => return None,
        })
    }
}
