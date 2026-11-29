//! The generated Switch32 C's side of the contract, in Rust: recomp.h's `Context`, `Host`, `Entry` and switch32.h's
//! `Switch32`, `Switch32Host` with their C layouts (`src/translator3ds/src/abi/recomp.h` ABI 8, `switch32.h`). The
//! offsets are pinned by the tests below against the C structs' sizes and field order.

use core::ffi::c_void;

/// `RECOMP_ABI`: the tables a code library exports carry it (`recomp_abi`).
pub const RECOMP_ABI: u32 = 8;
/// What code returns when it stopped for the host (`RECOMP_STOPPED`).
pub const RECOMP_STOPPED: u32 = 0xFFFF_FFFF;
pub const RECOMP_TRAIL: usize = 64;

/// Why the code handed control back (`ctx->exit`).
pub const EXIT_NONE: u32 = 0;
pub const EXIT_SVC: u32 = 1;
pub const EXIT_BUDGET: u32 = 2;
pub const EXIT_UNWIND: u32 = 3;

/// `uint32_t (*Code)(Context *)`
pub type Code = unsafe extern "C" fn(*mut Context) -> u32;

#[repr(C)]
pub struct Host {
    pub read8: unsafe extern "C" fn(*mut Context, u32) -> u8,
    pub read16: unsafe extern "C" fn(*mut Context, u32) -> u16,
    pub read32: unsafe extern "C" fn(*mut Context, u32) -> u32,
    pub write8: unsafe extern "C" fn(*mut Context, u32, u8),
    pub write16: unsafe extern "C" fn(*mut Context, u32, u16),
    pub write32: unsafe extern "C" fn(*mut Context, u32, u32),
    pub interpret: unsafe extern "C" fn(*mut Context, u32, u32),
    pub lookup: unsafe extern "C" fn(*mut Context, u32) -> Option<Code>,
    pub svc: unsafe extern "C" fn(*mut Context, u32),
}

/// recomp.h's `struct Context`, field for field.
#[repr(C)]
pub struct Context {
    pub r: [u32; 16],
    pub n: u8,
    pub z: u8,
    pub c: u8,
    pub v: u8,
    pub q: u8,
    pub thumb: u8,
    pub ge: u8,
    pub exclusive: u8,
    pub budget: i32,
    pub exit: u32,
    pub svc: u32,
    pub depth: u32,
    pub exclusive_address: u32,
    pub tls: u32,
    pub read_pages: *const *mut u8,
    pub write_pages: *const *mut u8,
    pub vfp: *mut u32,
    pub fpscr: *mut u32,
    pub host: *const Host,
    pub user: *mut c_void,
    pub stack_limit: usize,
    pub tick_end: u64,
    pub tick_last: u64,
    pub tick_floor: i32,
    pub tick_cost: i32,
    pub tick_at: u32,
    pub ticks: u32,
    pub wait_at: u32,
    pub release_at: u32,
    pub held: u32,
    pub holding: u32,
    pub held_floor: i32,
    pub done: u32,
    pub trail: [u32; RECOMP_TRAIL],
}

/// switch32.h's `Switch32Host`.
#[repr(C)]
pub struct Switch32Host {
    pub svc: unsafe extern "C" fn(*mut Context, u32),
    pub counter: unsafe extern "C" fn(*mut Context) -> u64,
    pub undefined: unsafe extern "C" fn(*mut Context, u32, u32),
}

/// switch32.h's `Switch32`: recomp.h's Context first, so the code's `ctx` is a `*mut Switch32` too.
#[repr(C)]
pub struct Switch32 {
    pub ctx: Context,
    pub tpidrurw: u32,
    pub reserved: u32,
    pub exclusive_value: u64,
    pub host: *const Switch32Host,
}

/// recomp.h's `Entry`: a label the code can be entered at (bit 0 for Thumb) and its function.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    pub address: u32,
    pub code: Code,
}

/// recomp.h's `Origin`: a function's runs of pieces and where it starts (an address for a module generated at its
/// place, as every 32-bit module is).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Origin {
    pub first: u32,
    pub count: u32,
    pub start: u32,
}

/// recomp.h's `Origins`: per function its origin, its stale flag and the start it compares r15 with on the way in
/// (`NO_START` and the flag set: entering it hands the host its address instead of running it).
#[repr(C)]
pub struct Origins {
    pub count: u32,
    pub piece_count: u32,
    pub pieces: *const c_void,
    pub functions: *const Origin,
    pub runs: *const c_void,
    pub owners: *const u32,
    pub stale: *mut u8,
    pub starts: *mut u32,
}

pub const NO_START: u32 = 0xFFFF_FFFF;

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    /// The layouts the C compilers give recomp.h's and switch32.h's structs on a 64-bit host (x86-64 and AArch64
    /// agree: natural alignment, no packing).
    #[test]
    fn layouts_match_the_c_headers() {
        assert_eq!(offset_of!(Context, n), 64);
        assert_eq!(offset_of!(Context, exclusive), 71);
        assert_eq!(offset_of!(Context, budget), 72);
        assert_eq!(offset_of!(Context, tls), 92);
        assert_eq!(offset_of!(Context, read_pages), 96);
        assert_eq!(offset_of!(Context, host), 128);
        assert_eq!(offset_of!(Context, stack_limit), 144);
        assert_eq!(offset_of!(Context, tick_end), 152);
        assert_eq!(offset_of!(Context, held_floor), 200);
        assert_eq!(offset_of!(Context, trail), 208);
        assert_eq!(size_of::<Context>(), 464);
        assert_eq!(offset_of!(Switch32, tpidrurw), 464);
        assert_eq!(offset_of!(Switch32, exclusive_value), 472);
        assert_eq!(offset_of!(Switch32, host), 480);
        assert_eq!(size_of::<Switch32>(), 488);
        assert_eq!(size_of::<Host>(), 72);
        assert_eq!(size_of::<Entry>(), 16);
        assert_eq!(size_of::<Origin>(), 12);
        assert_eq!(offset_of!(Origins, stale), 40);
        assert_eq!(size_of::<Origins>(), 56);
    }
}
