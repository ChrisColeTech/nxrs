use super::Memory;
use crate::a32::{host_of, regions, run, Module32};
use std::sync::atomic::{
    AtomicU16, AtomicU32, AtomicU64, AtomicU8,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};

pub(crate) struct Mapped {
    decoded: super::Cache,
    heap_end: AtomicU64,
    permissions: Box<[AtomicU8]>,
    text: Vec<std::ops::Range<u64>>,
}

impl Mapped {
    pub(crate) fn new(modules: &[Module32]) -> Self {
        let text = modules
            .iter()
            .map(|m| {
                let (off, len) = m.image.text;
                let start = m.base as u64 + off;
                start..start + len
            })
            .collect();
        Self {
            decoded: Default::default(),
            heap_end: AtomicU64::new(regions::HEAP_BASE),
            text,
            permissions: (0..1 << 20).map(|_| AtomicU8::new(3)).collect(),
        }
    }

    pub(crate) fn run(
        &self,
        s: &mut super::State,
        special: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, super::Error> {
        let mut data = self;
        self.decoded
            .dispatch(s, &mut data, |pc| self.fetch(pc), special)
    }

    pub(crate) fn resize(&self, size: u64) {
        self.heap_end.store(regions::HEAP_BASE + size, Release);
    }

    /// Low bits: SetMemoryPermission. Bit 2: lent by MapMemory.
    pub(crate) fn mark(&self, a: u64, n: u64, perm: Option<u32>, lent: bool) {
        let end = a.saturating_add(n).min(1 << 32);
        for page in (a >> 12)..end.div_ceil(4096) {
            let p = &self.permissions[page as usize];
            let old = p.load(Relaxed);
            let new = match perm {
                Some(v) => (old & 4) | (v as u8 & 3),
                None => (old & 3) | ((lent as u8) << 2),
            };
            p.store(new, Release);
        }
    }

    pub(crate) fn executable(&self, pc: u32) -> bool {
        let a = pc as u64;
        pc & 3 == 0 && self.text.iter().any(|r| r.start <= a && a + 4 <= r.end)
    }

    pub(crate) fn fetch(&self, pc: u32) -> Option<u32> {
        if !self.executable(pc) {
            return None;
        }
        // SAFETY: the loader committed this aligned word in immutable NSO text.
        Some(unsafe { (host_of(pc as u64) as *const u32).read().to_le() })
    }

    fn span(&self, addr: u32, n: usize, write: bool) -> Option<usize> {
        if !run::mapped(addr, u32::try_from(n).ok()?, write) {
            return None;
        }
        let a = addr as u64;
        Some(host_of(a) as usize)
    }

    pub(crate) fn allowed(&self, a: u64, n: u64, write: bool) -> bool {
        // The standard A32 tables cover the entire reservation. Restrict dynamic
        // regions to active mappings; the heap commits on demand via lazy_fault.
        for i in (a >> 12)..(a + n).div_ceil(4096) {
            let perm = self.permissions[i as usize].load(Acquire);
            if perm & 4 != 0 || perm & (1 << write as u8) == 0 {
                return false;
            }
        }
        if a >= regions::HEAP_BASE {
            if a + n > self.heap_end.load(Acquire) {
                return false;
            }
        } else if a >= regions::STACK_BASE {
            #[cfg(target_vendor = "apple")]
            let valid = crate::macos::guest_pages(a, n, write);
            #[cfg(not(target_vendor = "apple"))]
            let valid = crate::mem::readable(a, n);
            if !valid {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn executable_words_must_fit_entirely_inside_one_text_segment() {
        let mut m = Mapped::new(&[]);
        m.text = vec![0x200000..0x20000a, 0x210000..0x211000];
        assert!(m.executable(0x200004));
        assert!(m.executable(0x210ffc));
        for pc in [
            0x1ffffc,
            0x200001,
            0x200002,
            0x200008,
            0x211000,
            u32::MAX - 3,
        ] {
            assert!(!m.executable(pc));
        }
    }

    #[test]
    fn heap_lending_and_permission_changes_cover_the_whole_span() {
        let m = Mapped::new(&[]);
        let a = regions::HEAP_BASE;
        assert!(!m.allowed(a, 1, false));
        m.resize(8192);
        assert!(m.allowed(a, 8192, true));
        assert!(!m.allowed(a + 8191, 2, false));
        m.mark(a + 4096, 4096, Some(1), false);
        assert!(!m.allowed(a + 4095, 2, true));
        assert!(m.allowed(a + 4095, 2, false));
        m.mark(a + 4096, 4096, None, true);
        assert!(!m.allowed(a + 4095, 2, false));
        m.mark(a + 4096, 4096, None, false);
        assert!(!m.allowed(a + 4096, 1, true));
        assert!(m.allowed(a + 4096, 1, false));
        m.resize(0);
        assert!(!m.allowed(a, 1, false));
    }
}

impl Memory for &Mapped {
    fn read<const N: usize>(&self, a: u32) -> Option<[u8; N]> {
        let p = self.span(a, N, false)?;
        // Aligned scalar accesses can share a location with an exclusive
        // store. Acquire/release instructions add fences in the decoder.
        if p.is_multiple_of(N) && (a as u64 >= regions::STACK_BASE || run::mapped(a, N as u32, true)) {
            macro_rules! read {
                ($atomic:ty) => {{
                    // SAFETY: span checked access, N is the aligned atomic's size.
                    let cell = unsafe { <$atomic>::from_ptr(p as *mut _) };
                    return cell.load(Relaxed).to_le_bytes().as_slice().try_into().ok();
                }};
            }
            match N {
                1 => read!(AtomicU8),
                2 => read!(AtomicU16),
                4 => read!(AtomicU32),
                8 => read!(AtomicU64),
                _ => {}
            }
        }
        // SAFETY: span checked every page; the backing is contiguous even at page boundaries.
        Some(unsafe { (p as *const [u8; N]).read_unaligned() })
    }

    fn write<const N: usize>(&mut self, a: u32, bytes: [u8; N]) -> Option<()> {
        let p = self.span(a, N, true)?;
        if p.is_multiple_of(N) {
            macro_rules! write {
                ($atomic:ty, $int:ty) => {{
                    // SAFETY: checked span and alignment as in read.
                    let cell = unsafe { <$atomic>::from_ptr(p as *mut $int) };
                    cell.store(<$int>::from_le_bytes(bytes.as_slice().try_into().ok()?), Relaxed);
                    return Some(());
                }};
            }
            match N {
                1 => write!(AtomicU8, u8),
                2 => write!(AtomicU16, u16),
                4 => write!(AtomicU32, u32),
                8 => write!(AtomicU64, u64),
                _ => {}
            }
        }
        // SAFETY: as above, with write access.
        unsafe { (p as *mut [u8; N]).write_unaligned(bytes) };
        Some(())
    }

    fn exchange<const N: usize>(&mut self, a: u32, old: [u8; N], new: [u8; N]) -> Option<bool> {
        let p = self.span(a, N, true)?;
        if !p.is_multiple_of(N) {
            return None;
        }
        macro_rules! cas {
            ($atomic:ty, $int:ty) => {{
                // SAFETY: checked alignment, size and write permission above.
                let cell = unsafe { <$atomic>::from_ptr(p as *mut $int) };
                cell.compare_exchange(
                    <$int>::from_le_bytes(old.as_slice().try_into().ok()?),
                    <$int>::from_le_bytes(new.as_slice().try_into().ok()?),
                    SeqCst,
                    SeqCst,
                )
                .is_ok()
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
