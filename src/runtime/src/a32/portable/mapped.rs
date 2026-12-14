use super::Memory;
use crate::a32::{host_of, regions, run, Module32};
use std::sync::atomic::{
    AtomicU16, AtomicU32, AtomicU64, AtomicU8,
    Ordering::{Acquire, Relaxed, Release, SeqCst},
};

// Each access needs both the immutable process mapping and live permission.
// Low two bits: SetMemoryPermission, bit 2: MapMemory loan, bits 3/4: tables.
const READ: u8 = 1 | (1 << 3);
const WRITE: u8 = 2 | (1 << 4);
const LENT: u8 = 4;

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

    pub(crate) fn sampled(
        &self,
        s: &mut super::State,
        special: impl Fn(u32) -> bool,
        sampler: &mut super::Sampler,
    ) -> Result<Option<u32>, super::Error> {
        if !sampler.select() {
            return self.run(s, special);
        }
        let result = self.decoded.slice(
            s, &mut &*self, |pc| self.fetch(pc), special,
            || crate::kernel::sched().guest_quantum(),
            |state, pc, op| sampler.visit(state, pc, op),
        );
        sampler.report();
        result
    }

    pub(crate) fn resize(&self, size: u64) {
        self.heap_end.store(regions::HEAP_BASE + size, Release);
    }

    /// Fold immutable page coverage into the same byte as the live checks
    /// before publishing this process. Unbound pages cannot pass either mask.
    pub(crate) fn bind_pages(&mut self, read: &[usize], write: &[usize]) {
        for (i, perm) in self.permissions.iter_mut().enumerate() {
            let flags = perm.get_mut();
            *flags =
                (*flags & 7) | (u8::from(read[i] != 0) << 3) | (u8::from(write[i] != 0) << 4);
        }
    }

    pub(crate) fn mark(&self, a: u64, n: u64, perm: Option<u32>, lent: bool) {
        let end = a.saturating_add(n).min(1 << 32);
        for page in (a >> 12)..end.div_ceil(4096) {
            let p = &self.permissions[page as usize];
            let old = p.load(Relaxed);
            let new = match perm {
                Some(v) => (old & !3) | (v as u8 & 3),
                None => (old & !LENT) | ((lent as u8) << 2),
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

    /// Host address and whether an aligned scalar read must be atomic. Keep
    /// cross-page accesses on the full range check, including overflow.
    #[inline(always)]
    fn span(&self, addr: u32, n: usize, write: bool) -> Option<(usize, bool)> {
        let a = addr as u64;
        let shared = if n <= 4096 - (addr as usize & 4095) {
            let flags = self.permissions[(addr >> 12) as usize].load(Acquire);
            let need = if write { WRITE } else { READ };
            if flags & (need | LENT) != need || !self.active(a, n as u64, write) {
                return None;
            }
            a >= regions::STACK_BASE || flags & WRITE == WRITE
        } else {
            let len = u32::try_from(n).ok()?;
            if !run::mapped(addr, len, write) {
                return None;
            }
            write || a >= regions::STACK_BASE || run::mapped(addr, len, true)
        };
        Some((host_of(a) as usize, shared))
    }

    pub(crate) fn allowed(&self, a: u64, n: u64, write: bool) -> bool {
        for i in (a >> 12)..(a + n).div_ceil(4096) {
            let perm = self.permissions[i as usize].load(Acquire);
            if perm & LENT != 0 || perm & (1 << write as u8) == 0 {
                return false;
            }
        }
        self.active(a, n, write)
    }

    #[inline(always)]
    fn active(&self, a: u64, n: u64, write: bool) -> bool {
        // The standard A32 tables cover the entire reservation. Restrict dynamic
        // regions to active mappings; the heap commits on demand via lazy_fault.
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
    fn fast_span_requires_static_and_live_permissions_after_every_transition() {
        let base = regions::CODE_BASE;
        let mut m = Mapped::new(&[]);
        assert!(m.span(base as u32, 4, false).is_none());
        let (r, w) = run::page_tables(
            &[(base + 4096, 4096), (base + 12288, 4096)],
            &[(base + 8192, 8192)],
        );
        m.bind_pages(&r, &w);
        for coverage in 0..4 {
            let a = base + coverage * 4096;
            for lent in [true, false] {
                m.mark(a, 4096, None, lent);
                for live in [0, 1, 2, 3] {
                    m.mark(a, 4096, Some(live), false);
                    let effective = if lent { 0 } else { coverage as u32 & live };
                    let read = m.span(a as u32 + 4092, 4, false);
                    assert_eq!(read.is_some(), effective & 1 != 0);
                    if let Some((_, shared)) = read {
                        assert_eq!(shared, effective == 3);
                    }
                    assert_eq!(m.span(a as u32, 1, true).is_some(), effective & 2 != 0);
                }
            }
        }
    }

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
    #[inline(always)]
    fn read<const N: usize>(&self, a: u32) -> Option<[u8; N]> {
        let (p, shared) = self.span(a, N, false)?;
        // Aligned scalar accesses can share a location with an exclusive
        // store. Acquire/release instructions add fences in the decoder.
        if p.is_multiple_of(N) && shared {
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

    #[inline(always)]
    fn write<const N: usize>(&mut self, a: u32, bytes: [u8; N]) -> Option<()> {
        let (p, _) = self.span(a, N, true)?;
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

    fn read_words(&self, a: u32, out: &mut [u32]) -> Option<()> {
        if a % 4 != 0 {
            return None;
        }
        let (p, _) = self.span(a, out.len() * 4, false)?;
        for (i, word) in out.iter_mut().enumerate() {
            // SAFETY: span checked every page of the aligned range. Relaxed
            // word loads, as `read` uses for a shared word.
            let cell = unsafe { AtomicU32::from_ptr((p as *mut u32).add(i)) };
            *word = u32::from_le(cell.load(Relaxed));
        }
        Some(())
    }

    fn write_words(&mut self, a: u32, words: &[u32]) -> Option<()> {
        if a % 4 != 0 {
            return None;
        }
        let (p, _) = self.span(a, words.len() * 4, true)?;
        for (i, word) in words.iter().enumerate() {
            // SAFETY: as `read_words`, with write access.
            let cell = unsafe { AtomicU32::from_ptr((p as *mut u32).add(i)) };
            cell.store(word.to_le(), Relaxed);
        }
        Some(())
    }

    fn exchange<const N: usize>(&mut self, a: u32, old: [u8; N], new: [u8; N]) -> Option<bool> {
        let (p, _) = self.span(a, N, true)?;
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
