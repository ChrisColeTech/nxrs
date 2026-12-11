//! The NVN entry points as host functions of the runtime's bridge: each `nvn*` function also gets a wrapper
//! `unsafe fn(*mut Cpu)` that reads its AAPCS64 arguments (integer class from x0-x7 then the stack, floats from
//! v0-v7), calls it and writes the result to x0 / v0. `procs()` lists them all by name.

use nxrt::cpu::Cpu;
use std::sync::OnceLock;

pub type HostFn = unsafe fn(*mut Cpu);

#[derive(Clone, Copy)]
pub struct Entry {
    pub name: &'static str,
    pub f: HostFn,
}

/// An argument of an entry point, taken from the guest registers in AAPCS64 order.
pub trait Arg: Sized {
    /// # Safety
    /// Stack arguments are read from the guest stack.
    unsafe fn take(c: &Cpu, xi: &mut usize, vi: &mut usize) -> Self;
}
macro_rules! int_arg {
    ($($t:ty),*) => {$(
        impl Arg for $t {
            unsafe fn take(c: &Cpu, xi: &mut usize, _vi: &mut usize) -> Self {
                let v = c.arg_x(*xi);
                *xi += 1;
                v as $t
            }
        }
    )*};
}
int_arg!(u8, i8, u16, i16, u32, i32, u64, i64, usize, isize);
impl<T> Arg for *const T {
    unsafe fn take(c: &Cpu, xi: &mut usize, _vi: &mut usize) -> Self {
        let v = c.arg_x(*xi);
        *xi += 1;
        v as *const T
    }
}
impl<T> Arg for *mut T {
    unsafe fn take(c: &Cpu, xi: &mut usize, _vi: &mut usize) -> Self {
        let v = c.arg_x(*xi);
        *xi += 1;
        v as *mut T
    }
}
impl Arg for f32 {
    /// Past v7 a float goes to the next 8-byte stack slot, after the integer arguments that went to the stack before it
    /// (nvnWindowSetHdrDisplayMetadata's 9th and 10th floats).
    unsafe fn take(c: &Cpu, xi: &mut usize, vi: &mut usize) -> Self {
        let v = if *vi < 8 {
            c.arg_s(*vi)
        } else {
            let slot = (*xi).saturating_sub(8) + (*vi - 8);
            f32::from_bits(core::ptr::read_unaligned(
                (c.sp + 8 * slot as u64) as *const u32,
            ))
        };
        *vi += 1;
        v
    }
}
impl Arg for super::types::NVNseparateTextureHandle {
    unsafe fn take(c: &Cpu, xi: &mut usize, vi: &mut usize) -> Self {
        Self {
            value: u64::take(c, xi, vi),
        }
    }
}
impl Arg for super::types::NVNseparateSamplerHandle {
    unsafe fn take(c: &Cpu, xi: &mut usize, vi: &mut usize) -> Self {
        Self {
            value: u64::take(c, xi, vi),
        }
    }
}

/// A result written back to the guest.
pub trait Ret {
    fn put(self, c: &mut Cpu);
}
impl Ret for () {
    fn put(self, _c: &mut Cpu) {}
}
macro_rules! int_ret {
    ($($t:ty),*) => {$(
        impl Ret for $t {
            fn put(self, c: &mut Cpu) { c.ret_x(self as u64); }
        }
    )*};
}
int_ret!(u8, u16, u32, u64, usize);
macro_rules! sint_ret {
    ($($t:ty => $u:ty),*) => {$(
        impl Ret for $t {
            fn put(self, c: &mut Cpu) { c.ret_x(self as $u as u64); }
        }
    )*};
}
sint_ret!(i8 => u8, i16 => u16, i32 => u32, i64 => u64, isize => usize);
impl<T> Ret for *const T {
    fn put(self, c: &mut Cpu) {
        c.ret_x(self as u64);
    }
}
impl<T> Ret for *mut T {
    fn put(self, c: &mut Cpu) {
        c.ret_x(self as u64);
    }
}
impl Ret for f32 {
    fn put(self, c: &mut Cpu) {
        c.ret_s(self);
    }
}
impl Ret for super::types::NVNseparateTextureHandle {
    fn put(self, c: &mut Cpu) {
        c.ret_x(self.value);
    }
}
impl Ret for super::types::NVNseparateSamplerHandle {
    fn put(self, c: &mut Cpu) {
        c.ret_x(self.value);
    }
}

// ---- 32-bit callers (A32-W8): the same entries on AAPCS32 with the VFP variant (AAPCS-VFP)

/// A 32-bit caller's state: r0-r15 and the VFP bank (s0-s31, then d16-d31), as raw pointers because an entry may
/// run guest code on the same thread meanwhile (a command memory callback): its arguments are read before the call,
/// its result written after it.
pub type HostFn32 = unsafe fn(r: *mut [u32; 16], vfp: *mut [u32; 64]);

#[derive(Clone, Copy)]
pub struct Entry32 {
    pub name: &'static str,
    pub f: HostFn32,
}

/// Reads AAPCS32 arguments in order: 4-byte values from r0-r3 then the stack; an 8-byte value from an even register
/// pair, else an 8-aligned stack slot (never split: the registers left are given up); floats from s0-s15, a single
/// back-filling a hole, and once one goes to the stack every later float does (AAPCS-VFP); one stack in 4-byte steps
/// for both kinds. An aggregate result over 4 bytes takes r0 as its hidden pointer.
pub struct Args32 {
    r: [u32; 4],
    s: [u32; 16],
    ncrn: usize,
    nsaa: u32,
    s_used: u16,
    vfp_stack: bool,
    /// the hidden result pointer (r0 when the result is returned in memory)
    pub hidden: u32,
}

impl Args32 {
    /// # Safety
    /// `r` and `vfp` are the calling thread's registers; sp (r13) is its stack at the call.
    pub unsafe fn new(r: *const [u32; 16], vfp: *const [u32; 64], hidden: bool) -> Self {
        let (r, v) = (&*r, &*vfp);
        let mut a = Args32 {
            r: [r[0], r[1], r[2], r[3]],
            s: [0; 16],
            ncrn: 0,
            nsaa: r[13],
            s_used: 0,
            vfp_stack: false,
            hidden: 0,
        };
        a.s.copy_from_slice(&v[..16]);
        if hidden {
            a.hidden = a.r[0];
            a.ncrn = 1;
        }
        a
    }
    unsafe fn stack32(&mut self) -> u32 {
        // the guest stack: its backing bytes where the map is backed (docs/43 R19)
        let v = (nxrt::a32::host_of(self.nsaa as u64) as *const u32).read_unaligned();
        self.nsaa += 4;
        v
    }
    /// A 4-byte argument (an integer up to 32 bits, a pointer, `size_t`, `ptrdiff_t`).
    /// # Safety
    /// Stack arguments are read from the guest stack.
    pub unsafe fn word(&mut self) -> u32 {
        if self.ncrn < 4 {
            self.ncrn += 1;
            self.r[self.ncrn - 1]
        } else {
            self.stack32()
        }
    }
    /// An 8-byte argument (u64 / i64, an 8-byte handle).
    /// # Safety
    /// Stack arguments are read from the guest stack.
    pub unsafe fn dword(&mut self) -> u64 {
        self.ncrn = (self.ncrn + 1) & !1;
        if self.ncrn <= 2 {
            let v = self.r[self.ncrn] as u64 | (self.r[self.ncrn + 1] as u64) << 32;
            self.ncrn += 2;
            return v;
        }
        self.ncrn = 4;
        self.nsaa = (self.nsaa + 7) & !7;
        let lo = self.stack32() as u64;
        lo | (self.stack32() as u64) << 32
    }
    /// A float argument.
    /// # Safety
    /// Stack arguments are read from the guest stack.
    pub unsafe fn single(&mut self) -> f32 {
        if !self.vfp_stack {
            if let Some(i) = (0..16).find(|i| self.s_used & 1 << i == 0) {
                self.s_used |= 1 << i;
                return f32::from_bits(self.s[i]);
            }
            self.vfp_stack = true;
        }
        f32::from_bits(self.stack32())
    }
}

/// An argument of an entry point, read from a 32-bit caller (`Args32`).
pub trait Arg32: Sized {
    /// # Safety
    /// Stack arguments are read from the guest stack.
    unsafe fn take32(a: &mut Args32) -> Self;
}
macro_rules! word_arg {
    ($($t:ty => $via:ty),*) => {$(
        impl Arg32 for $t {
            unsafe fn take32(a: &mut Args32) -> Self { a.word() as $via as $t }
        }
    )*};
}
// sign-extended from the 32-bit value for the signed ones (ptrdiff_t is 32 bits here)
word_arg!(u8 => u32, i8 => i32, u16 => u32, i16 => i32, u32 => u32, i32 => i32, usize => u32, isize => i32);
impl Arg32 for u64 {
    unsafe fn take32(a: &mut Args32) -> Self {
        a.dword()
    }
}
impl Arg32 for i64 {
    unsafe fn take32(a: &mut Args32) -> Self {
        a.dword() as i64
    }
}
impl<T> Arg32 for *const T {
    unsafe fn take32(a: &mut Args32) -> Self {
        // a guest pointer: its host address where the 32-bit map is backed (docs/43 R19)
        nxrt::a32::host_of(a.word() as u64) as usize as *const T
    }
}
impl<T> Arg32 for *mut T {
    unsafe fn take32(a: &mut Args32) -> Self {
        nxrt::a32::host_of(a.word() as u64) as usize as *mut T
    }
}
impl Arg32 for f32 {
    unsafe fn take32(a: &mut Args32) -> Self {
        a.single()
    }
}
impl Arg32 for super::types::NVNseparateTextureHandle {
    unsafe fn take32(a: &mut Args32) -> Self {
        Self { value: a.dword() }
    }
}
impl Arg32 for super::types::NVNseparateSamplerHandle {
    unsafe fn take32(a: &mut Args32) -> Self {
        Self { value: a.dword() }
    }
}

/// A result written back to a 32-bit caller: r0, r0:r1, s0, or through the hidden pointer (`HIDDEN`).
pub trait Ret32 {
    /// Returned in memory: the caller passed its address in r0.
    const HIDDEN: bool = false;
    /// # Safety
    /// `r` / `vfp` are the caller's registers; `hidden` the result's address when `HIDDEN`.
    unsafe fn put32(self, r: *mut [u32; 16], vfp: *mut [u32; 64], hidden: u32);
}
impl Ret32 for () {
    unsafe fn put32(self, _r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) {}
}
macro_rules! word_ret {
    ($($t:ty => $via:ty),*) => {$(
        impl Ret32 for $t {
            unsafe fn put32(self, r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) { (*r)[0] = self as $via as u32; }
        }
    )*};
}
word_ret!(u8 => u8, i8 => i32, u16 => u16, i16 => i32, u32 => u32, i32 => i32, isize => i32);
/// A value that must fit the guest's 32 bits (a size, an address): one that does not is said, not cut silently.
fn narrow(v: u64, what: &str) -> u32 {
    if v >> 32 != 0 {
        crate::log::red_once(&format!(
            "NVN on a 32-bit caller: a {what} result {v:#x} does not fit 32 bits"
        ));
    }
    v as u32
}
impl Ret32 for usize {
    unsafe fn put32(self, r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) {
        (*r)[0] = narrow(self as u64, "size");
    }
}
impl Ret32 for u64 {
    unsafe fn put32(self, r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) {
        (*r)[0] = self as u32;
        (*r)[1] = (self >> 32) as u32;
    }
}
impl Ret32 for i64 {
    unsafe fn put32(self, r: *mut [u32; 16], v: *mut [u32; 64], h: u32) {
        (self as u64).put32(r, v, h)
    }
}
impl<T> Ret32 for *const T {
    unsafe fn put32(self, r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) {
        // a pointer into the game's memory comes back as its guest value (the backed 32-bit map's backing is
        // behind it, docs/43 R19); a foreign pointer still refuses by name
        (*r)[0] = narrow(nxrt::a32::guest_of(self as u64), "pointer");
    }
}
impl<T> Ret32 for *mut T {
    unsafe fn put32(self, r: *mut [u32; 16], _v: *mut [u32; 64], _h: u32) {
        (*r)[0] = narrow(nxrt::a32::guest_of(self as u64), "pointer");
    }
}
impl Ret32 for f32 {
    unsafe fn put32(self, _r: *mut [u32; 16], v: *mut [u32; 64], _h: u32) {
        (*v)[0] = self.to_bits();
    }
}
impl Ret32 for super::types::NVNseparateTextureHandle {
    const HIDDEN: bool = true;
    unsafe fn put32(self, _r: *mut [u32; 16], _v: *mut [u32; 64], h: u32) {
        // the caller's result slot is guest memory (its backing byte, docs/43 R19)
        (nxrt::a32::host_of(h as u64) as *mut u64).write_unaligned(self.value);
    }
}
impl Ret32 for super::types::NVNseparateSamplerHandle {
    const HIDDEN: bool = true;
    unsafe fn put32(self, _r: *mut [u32; 16], _v: *mut [u32; 64], h: u32) {
        (nxrt::a32::host_of(h as u64) as *mut u64).write_unaligned(self.value);
    }
}

/// The result type of an `nvn_fns!` entry (`()` when it has none).
macro_rules! nvn_ret_ty {
    () => { () };
    ($t:ty) => { $t };
}
pub(crate) use nvn_ret_ty;

/// Defines entry points: each `fn nvnX(args) -> R { body }` becomes `pub unsafe fn nvnX` plus a bridge wrapper listed
/// by the module's `entries()`, and a 32-bit caller's wrapper listed by `entries32()`.
macro_rules! nvn_fns {
    ($( $(#[$m:meta])* fn $name:ident ( $($a:ident : $t:ty),* $(,)? ) $(-> $r:ty)? $body:block )*) => {
        $(
            $(#[$m])*
            #[allow(non_snake_case, clippy::missing_safety_doc, unused_unsafe)]
            pub unsafe fn $name($($a: $t),*) $(-> $r)? { unsafe { $body } }
        )*
        #[allow(unused_variables, unused_mut, non_snake_case)]
        pub(crate) fn entries(v: &mut Vec<$crate::nvn::entry::Entry>) {
            $(
                {
                    #[allow(non_snake_case, unused_mut, unused_variables)]
                    unsafe fn w(c: *mut nxrt::cpu::Cpu) {
                        let c = &mut *c;
                        let mut xi = 0usize;
                        let mut vi = 0usize;
                        $( let $a = <$t as $crate::nvn::entry::Arg>::take(c, &mut xi, &mut vi); )*
                        let r = $name($($a),*);
                        $crate::nvn::entry::Ret::put(r, c);
                    }
                    v.push($crate::nvn::entry::Entry { name: stringify!($name), f: w });
                }
            )*
        }
        #[allow(unused_variables, unused_mut, non_snake_case)]
        pub(crate) fn entries32(v: &mut Vec<$crate::nvn::entry::Entry32>) {
            $(
                {
                    #[allow(non_snake_case, unused_mut, unused_variables)]
                    unsafe fn w(r: *mut [u32; 16], vfp: *mut [u32; 64]) {
                        type R = $crate::nvn::entry::nvn_ret_ty!($($r)?);
                        let mut a = $crate::nvn::entry::Args32::new(r, vfp, <R as $crate::nvn::entry::Ret32>::HIDDEN);
                        $( let $a = <$t as $crate::nvn::entry::Arg32>::take32(&mut a); )*
                        let hidden = a.hidden;
                        let res: R = $name($($a),*);
                        $crate::nvn::entry::Ret32::put32(res, r, vfp, hidden);
                    }
                    v.push($crate::nvn::entry::Entry32 { name: stringify!($name), f: w });
                }
            )*
        }
    };
}
pub(crate) use nvn_fns;

/// Every implemented NVN entry point, by name. Lane A binds each to a guest address (`hostfn::register`) and gives the
/// addresses back through `set_proc_resolver`, which nvnBootstrapLoader / nvnDeviceGetProcAddress answer from.
pub fn procs() -> &'static [Entry] {
    static P: OnceLock<Vec<Entry>> = OnceLock::new();
    P.get_or_init(|| {
        let mut v = Vec::new();
        super::device::entries(&mut v);
        super::pool::entries(&mut v);
        super::tex::entries(&mut v);
        super::prog::entries(&mut v);
        super::sync::entries(&mut v);
        super::queue::entries(&mut v);
        super::cmd::entries(&mut v);
        super::cmd2::entries(&mut v);
        super::cmd2::hints::entries(&mut v);
        super::state::entries(&mut v);
        super::window::entries(&mut v);
        super::nops::entries(&mut v);
        super::query::entries(&mut v);
        super::prog2::entries(&mut v);
        super::dlss::entries(&mut v);
        super::devbuf::entries(&mut v);
        v.sort_by_key(|e| e.name);
        for w in v.windows(2) {
            assert!(
                w[0].name != w[1].name,
                "NVN entry point {} defined twice",
                w[0].name
            );
        }
        v
    })
}

/// The same entry points for a 32-bit (AArch32) caller, by name: the macro's AAPCS32 wrappers, with `abi32`'s own for
/// the entries whose C types the Rust signature does not say (pointer-bearing structs, pointers kept as u64).
pub fn procs32() -> &'static [Entry32] {
    static P: OnceLock<Vec<Entry32>> = OnceLock::new();
    P.get_or_init(|| {
        let mut v = Vec::new();
        super::device::entries32(&mut v);
        super::pool::entries32(&mut v);
        super::tex::entries32(&mut v);
        super::prog::entries32(&mut v);
        super::sync::entries32(&mut v);
        super::queue::entries32(&mut v);
        super::cmd::entries32(&mut v);
        super::cmd2::entries32(&mut v);
        super::cmd2::hints::entries32(&mut v);
        super::state::entries32(&mut v);
        super::window::entries32(&mut v);
        super::nops::entries32(&mut v);
        super::query::entries32(&mut v);
        super::prog2::entries32(&mut v);
        super::dlss::entries32(&mut v);
        super::devbuf::entries32(&mut v);
        let own = super::abi32::entries();
        v.retain(|e| !own.iter().any(|o| o.name == e.name));
        v.extend(own);
        v.sort_by_key(|e| e.name);
        v
    })
}

pub fn find32(name: &str) -> Option<HostFn32> {
    let p = procs32();
    p.binary_search_by_key(&name, |e| e.name)
        .ok()
        .map(|i| p[i].f)
}

pub fn find(name: &str) -> Option<HostFn> {
    let p = procs();
    p.binary_search_by_key(&name, |e| e.name)
        .ok()
        .map(|i| p[i].f)
}

type Resolver = fn(&str) -> u64;
static RESOLVER: OnceLock<Resolver> = OnceLock::new();

/// Lane A's map from an NVN name to the guest address its host function is bound at (0 = none).
pub fn set_proc_resolver(f: fn(&str) -> u64) {
    let _ = RESOLVER.set(f);
}

/// nvnBootstrapLoader / nvnDeviceGetProcAddress: the guest address of `name`, or 0 with a red line.
pub fn resolve(name: &str) -> u64 {
    match RESOLVER.get() {
        Some(f) => {
            let a = f(name);
            if a == 0 {
                crate::log::red_once(&format!(
                    "NVN address lookup of a name with no implementation: {name}"
                ));
            }
            a
        }
        None => {
            crate::log::red_once("NVN address lookup before the bridge set a resolver (graphics::nvn::set_proc_resolver)");
            0
        }
    }
}

/// `nvnBootstrapLoader(const char *name)`: the host function lane A overrides the game's import with.
/// # Safety
/// Guest calling convention.
pub unsafe fn nvn_bootstrap_loader(c: *mut Cpu) {
    let c = &mut *c;
    let name = super::cstr(c.arg_x(0) as *const u8);
    c.ret_x(resolve(&name));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_is_unique_and_wrappers_read_registers() {
        let p = procs();
        assert!(p.len() > 250, "{} entry points", p.len());
        // nvnSamplerBuilderSetLodClamp(b, float lo, float hi): pointer in x0, floats in v0 / v1.
        let mut b = crate::nvn::types::NVNsamplerBuilder::boxed();
        let mut c = Cpu::new_boxed();
        c.x[0] = b.0.as_mut_ptr() as u64;
        c.v[0] = 1.5f32.to_bits() as u128;
        c.v[1] = 7.25f32.to_bits() as u128;
        unsafe { find("nvnSamplerBuilderSetLodClamp").unwrap()(&mut *c) };
        let (mut lo, mut hi) = (0f32, 0f32);
        unsafe { crate::nvn::tex::nvnSamplerBuilderGetLodClamp(&*b, &mut lo, &mut hi) };
        assert_eq!((lo, hi), (1.5, 7.25));
        // a boolean result in w0
        c.x[0] = 0;
        let mut v = crate::nvn::types::NVNtextureView::boxed();
        c.x[0] = v.0.as_mut_ptr() as u64;
        let mut min = 0i32;
        let mut n = 0i32;
        c.x[1] = &mut min as *mut i32 as u64;
        c.x[2] = &mut n as *mut i32 as u64;
        unsafe { find("nvnTextureViewGetLayers").unwrap()(&mut *c) };
        assert_eq!(c.x[0], 0);
    }
}
