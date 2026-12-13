//! NVN entries a 32-bit (AArch32) caller needs its own wrapper for (A32-W8, AARCH32-PLAN §2.6): the C type is not
//! what the Rust signature says (a function or `void *` pointer kept as u64: 4 bytes in one register here), or the
//! entry reads a guest struct that holds pointers, which are 4 bytes in a 32-bit SDK's layout:
//!
//! - `NVNshaderData` {u64 code address; const void *control}: the control pointer at +8 in a 16-byte record, its upper
//!   word padding;
//! - the render targets' and the window builder's texture (and view) pointer arrays: 4-byte elements;
//! - a virtual-map request {NVNmemoryPool *; i64; i64; u64; i32}: the same 0x28 bytes and offsets, the pool pointer's
//!   upper word padding;
//! - the subroutine linkage map pointers: 4-byte elements;
//! - `ptrdiff_t *` outputs: 4 bytes.
//!
//! Each converts to the 64-bit form on the host's stack and calls the entry itself, so the record layer stays one.

use super::entry::{Args32, Entry32};
use super::types::*;

/// A guest array of `n` 4-byte pointers as host pointers (null array: none). The array itself and each element are
/// guest memory: read through the backing (`nxrt::a32::host_of`, docs/43 R19).
unsafe fn widen<T>(p: u32, n: usize) -> Vec<*const T> {
    if p == 0 {
        return vec![];
    }
    let at = nxrt::a32::host_of(p as u64) as *const u32;
    (0..n)
        .map(|i| {
            nxrt::a32::host_of(at.add(i).read_unaligned() as u64) as usize as *const T
        })
        .collect()
}

/// The pointer to a widened array (null when the guest passed null).
fn at<T>(v: &[*const T], guest: u32) -> *const *const T {
    if guest == 0 {
        core::ptr::null()
    } else {
        v.as_ptr()
    }
}

/// `NVNshaderData` records of a 32-bit SDK.
unsafe fn shader_data(p: u32, n: usize) -> Vec<NVNshaderData> {
    (0..n)
        .map(|i| {
            let a = nxrt::a32::host_of(p as u64) + 16 * i as u64;
            NVNshaderData {
                // the record's code address is the guest's own (kept; the engine reads the code through its
                // tables), the control pointer a guest pointer (translated, docs/43 R19)
                data: (a as *const u64).read_unaligned(),
                control: nxrt::a32::host_of(((a + 8) as *const u32).read_unaligned() as u64)
                    as usize as *const u8,
            }
        })
        .collect()
}

macro_rules! entries32 {
    ($( fn $name:ident($r:ident, $v:ident, $a:ident) $body:block )*) => {
        $(
            #[allow(non_snake_case)]
            unsafe fn $name($r: *mut [u32; 16], $v: *mut [u32; 64]) {
                let mut $a = Args32::new($r, $v, false);
                $body
            }
        )*
        /// The entries with their own 32-bit wrapper.
        pub fn entries() -> Vec<Entry32> {
            vec![$( Entry32 { name: stringify!($name), f: $name } ),*]
        }
    };
}

entries32! {
    fn nvnCommandBufferSetMemoryCallback(r, v, a) {
        let (c, f) = (a.word(), a.word());
        // the command buffer is guest memory (its host address, docs/43 R19); the callback stays the guest's own
        // code address (the engine reaches it through the guest)
        super::cmd::nvnCommandBufferSetMemoryCallback(nxrt::a32::host_of(c as u64) as usize as _, f as u64);
    }
    fn nvnCommandBufferSetMemoryCallbackData(r, v, a) {
        let (c, d) = (a.word(), a.word());
        super::cmd::nvnCommandBufferSetMemoryCallbackData(nxrt::a32::host_of(c as u64) as usize as _, nxrt::a32::host_of(d as u64));
    }
    fn nvnDeviceInstallDebugCallback(r, v, a) {
        let (d, cb, data, enable) = (a.word(), a.word(), a.word(), a.word());
        super::device::nvnDeviceInstallDebugCallback(nxrt::a32::host_of(d as u64) as usize as _, cb as u64, nxrt::a32::host_of(data as u64), enable);
    }
    fn nvnDeviceWalkDebugDatabase(r, v, a) {
        let (d, kind, cb, data) = (a.word(), a.word(), a.word(), a.word());
        super::query::nvnDeviceWalkDebugDatabase(nxrt::a32::host_of(d as u64) as usize as _, kind as i32, cb as u64, nxrt::a32::host_of(data as u64));
    }
    fn nvnWindowBuilderSetNativeWindow(r, v, a) {
        let (b, w) = (a.word(), a.word());
        // the builder is guest memory (its host address, docs/43 R19). The native window is the front end's: the
        // os layer hands it over as an hle32 token when it does not fit 32 bits, so this entry's untangling joins
        // the window path's bring-up (the value reaches here only once a game opens its window).
        super::window::nvnWindowBuilderSetNativeWindow(nxrt::a32::host_of(b as u64) as usize as _, w as u64);
    }
    fn nvnCommandBufferSetRenderTargets(r, v, a) {
        let (c, n, ct, cv, dt, dv) = (a.word(), a.word() as i32, a.word(), a.word(), a.word(), a.word());
        let k = n.clamp(0, 8) as usize;
        let (t, tv) = (widen::<NVNtexture>(ct, k), widen::<NVNtextureView>(cv, k));
        super::cmd::nvnCommandBufferSetRenderTargets(
            nxrt::a32::host_of(c as u64) as usize as _,
            n,
            at(&t, ct),
            at(&tv, cv),
            // the depth texture and its view are single guest pointers like the array's elements (they were once
            // passed raw: the record layer dereferenced the guest's address and the fault handler "committed" it
            // for ever, docs/43 R19)
            nxrt::a32::host_of(dt as u64) as usize as _,
            nxrt::a32::host_of(dv as u64) as usize as _,
        );
    }
    fn nvnWindowBuilderSetTextures(r, v, a) {
        let (b, n, t) = (a.word(), a.word() as i32, a.word());
        let w = widen::<NVNtexture>(t, n.clamp(0, 4) as usize);
        super::window::nvnWindowBuilderSetTextures(nxrt::a32::host_of(b as u64) as usize as _, n, at(&w, t) as *const *mut NVNtexture);
    }
    fn nvnProgramSetShaders(r, v, a) {
        let (p, n, sd) = (a.word(), a.word() as i32, a.word());
        let d = if sd == 0 { vec![] } else { shader_data(sd, n.clamp(0, 6) as usize) };
        let ptr = if sd == 0 { core::ptr::null() } else { d.as_ptr() };
        (*r)[0] = super::prog::nvnProgramSetShaders(nxrt::a32::host_of(p as u64) as usize as _, n, ptr) as u32;
    }
    fn nvnProgramSetSubroutineLinkage(r, v, a) {
        let (p, n, maps) = (a.word(), a.word() as i32, a.word());
        let m: Vec<u64> = widen::<u8>(maps, n.clamp(0, 64) as usize).iter().map(|&q| q as u64).collect();
        let ptr = if maps == 0 { core::ptr::null() } else { m.as_ptr() };
        (*r)[0] = super::prog2::nvnProgramSetSubroutineLinkage(nxrt::a32::host_of(p as u64) as usize as _, n, ptr) as u32;
    }
    fn nvnMemoryPoolMapVirtual(r, v, a) {
        let (p, n, rq) = (a.word(), a.word() as i32, a.word());
        let k = if rq == 0 { 0 } else { n.max(0) as usize };
        let mut reqs: Vec<super::vpool::MapReq> = (0..k)
            .map(|i| {
                ((nxrt::a32::host_of(rq as u64) + 0x28 * i as u64) as *const super::vpool::MapReq)
                    .read_unaligned()
            })
            .collect();
        for q in &mut reqs {
            // the request's pool pointer is the guest's (4 bytes in the 32-bit record): its host
            // address in the backing — map_sparse dereferences the object (docs/43 R19)
            q.phys = nxrt::a32::host_of(q.phys as u64) as usize as _;
        }
        let ptr = if rq == 0 { core::ptr::null() } else { reqs.as_ptr() as *const u8 };
        (*r)[0] = super::pool::nvnMemoryPoolMapVirtual(nxrt::a32::host_of(p as u64) as usize as _, n, ptr) as u32;
    }
    fn nvnVertexAttribStateGetFormat(r, v, a) {
        let (s, f, off) = (a.word(), a.word(), a.word());
        let mut wide = 0isize;
        super::state::nvnVertexAttribStateGetFormat(nxrt::a32::host_of(s as u64) as usize as _, nxrt::a32::host_of(f as u64) as usize as _, &mut wide);
        if off != 0 {
            (nxrt::a32::host_of(off as u64) as *mut i32).write_unaligned(wide as i32);
        }
    }
}

#[cfg(test)]
// The AArch32 lane is out of the macOS port's scope (docs/43 D-M1); its tests allocate in the low 4 GiB, which
// macOS reserves (`MAP_32BIT` has no Darwin form), so they run on Windows/Linux only.
#[cfg(not(target_vendor = "apple"))]
mod tests {
    use super::super::entry::{find32, Args32};
    use super::*;

    /// `n` zeroed bytes below 4 GiB, where a 32-bit register can name them (the guest's identity memory).
    #[cfg(windows)]
    fn low(n: usize) -> *mut u8 {
        use windows_sys::Win32::System::Memory::{VirtualAlloc, MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE};
        for base in (0x1000_0000u64..0xF000_0000).step_by(0x0100_0000) {
            // SAFETY: a fresh private allocation at a free address, or null
            let p = unsafe { VirtualAlloc(base as *const _, n, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            if !p.is_null() {
                return p as *mut u8;
            }
        }
        panic!("no free address below 4 GiB");
    }
    #[cfg(not(windows))]
    fn low(n: usize) -> *mut u8 {
        // SAFETY: an anonymous private mapping in the low 4 GiB
        let p = unsafe {
            libc::mmap(core::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_32BIT, -1, 0)
        };
        assert!(p != libc::MAP_FAILED);
        p as *mut u8
    }
    fn put(p: *mut u8, words: &[u32]) -> u32 {
        // SAFETY: `low` memory of at least that size
        unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), p as *mut u32, words.len()) };
        p as u64 as u32
    }

    /// AAPCS32 with the VFP variant: words in r0-r3 then the stack; a u64 in an even pair (r1 skipped), or 8-aligned
    /// on the stack once the pairs are gone, never split; floats back-fill s registers independently of r.
    #[test]
    fn aapcs32_reads_words_pairs_stack_and_floats() {
        let mut r = [0u32; 16];
        r[..4].copy_from_slice(&[1, 2, 3, 4]);
        r[13] = put(low(0x1000), &[0x55, 0xdead, 0x1111_2222, 0x3333_4444, 0x66, 0x77]);
        let mut vfp = [0u32; 64];
        vfp[0] = 1.5f32.to_bits();
        vfp[1] = 2.5f32.to_bits();
        let mut a = unsafe { Args32::new(&r, &vfp, false) };
        unsafe {
            assert_eq!(a.word(), 1);
            assert_eq!(a.dword(), 3 | 4 << 32, "r1 skipped: the pair is r2:r3");
            assert_eq!(a.single(), 1.5);
            assert_eq!(a.word(), 0x55, "r0-r3 used: the stack");
            assert_eq!(a.dword(), 0x3333_4444_1111_2222, "8-aligned on the stack");
            assert_eq!(a.single(), 2.5, "floats are independent of the core registers");
        }
    }

    /// A hidden result pointer takes r0; a pair after it is r2:r3.
    #[test]
    fn hidden_result_takes_r0() {
        let mut r = [0u32; 16];
        r[..4].copy_from_slice(&[0x1000, 7, 8, 9]);
        let vfp = [0u32; 64];
        let mut a = unsafe { Args32::new(&r, &vfp, true) };
        assert_eq!(a.hidden, 0x1000);
        assert_eq!(unsafe { a.word() }, 7);
        assert_eq!(unsafe { a.dword() }, 8 | 9 << 32);
    }

    /// A macro wrapper on 32-bit registers: nvnSamplerBuilderSetLodClamp(b, float, float) reads b from r0 and the
    /// floats from s0 / s1; a getter writes 4-byte outputs.
    #[test]
    fn macro_wrapper_reads_r_and_s() {
        let b = low(0x1000);
        let mut r = [0u32; 16];
        r[0] = b as u64 as u32;
        let mut vfp = [0u32; 64];
        vfp[0] = 0.5f32.to_bits();
        vfp[1] = 3.25f32.to_bits();
        unsafe { find32("nvnSamplerBuilderSetLodClamp").unwrap()(&mut r, &mut vfp) };
        let (mut lo, mut hi) = (0f32, 0f32);
        unsafe { crate::nvn::tex::nvnSamplerBuilderGetLodClamp(b as *const NVNsamplerBuilder, &mut lo, &mut hi) };
        assert_eq!((lo, hi), (0.5, 3.25));
        // a 4-byte ptrdiff_t output (the wrapper narrows it), the format through its int*
        let st = low(0x1000);
        unsafe { crate::nvn::state::nvnVertexAttribStateSetDefaults(st as *mut NVNvertexAttribState) };
        unsafe { crate::nvn::state::nvnVertexAttribStateSetFormat(st as *mut NVNvertexAttribState, 0x2a, 0x30) };
        let out = low(0x1000);
        put(out, &[0xffff_ffff, 0xffff_ffff, 0x1234_5678]);
        r[..3].copy_from_slice(&[st as u64 as u32, out as u64 as u32, out as u64 as u32 + 4]);
        unsafe { find32("nvnVertexAttribStateGetFormat").unwrap()(&mut r, &mut vfp) };
        let o = out as *const u32;
        assert_eq!(unsafe { [*o, *o.add(1), *o.add(2)] }, [0x2a, 0x30, 0x1234_5678], "4 bytes written, not 8");
    }

    /// The 32-bit records: NVNshaderData's control pointer at +8 without its padding word, pointer arrays widened.
    #[test]
    fn shader_data_and_pointer_arrays_of_a_32bit_sdk() {
        let p = put(low(0x1000), &[0x1000, 0x2, 0x4000, 0xffff_ffff, 0x2000, 0, 0x5000, 0xabcd]);
        let d = unsafe { shader_data(p, 2) };
        assert_eq!(d[0].data, 0x2_0000_1000);
        assert_eq!(d[0].control as u64, 0x4000, "the padding word is not part of the pointer");
        assert_eq!((d[1].data, d[1].control as u64), (0x2000, 0x5000));
        let arr = put(low(0x1000), &[0x10, 0x20, 0x30]);
        let w = unsafe { widen::<NVNtexture>(arr, 3) };
        assert_eq!(w.iter().map(|&x| x as u64).collect::<Vec<_>>(), [0x10, 0x20, 0x30]);
    }

    /// Every entry has a 32-bit wrapper, and the overrides replace the macro's.
    #[test]
    fn the_32bit_table_covers_the_64bit_one() {
        let (p64, p32) = (crate::nvn::procs(), crate::nvn::procs32());
        assert_eq!(p64.len(), p32.len());
        for e in p64 {
            assert!(find32(e.name).is_some(), "{} has no 32-bit wrapper", e.name);
        }
        for o in entries() {
            let e = p32.iter().find(|e| e.name == o.name).unwrap();
            assert_eq!(e.f as usize, o.f as usize, "{}: the override is the one listed", o.name);
        }
    }
}
