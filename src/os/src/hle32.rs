//! The os layer's host functions called from 32-bit code (A32-W7, AARCH32-PLAN §2.5 and §W7).
//!
//! The 64-bit host functions read AAPCS64 arguments (`guest::Args`) and write 64-bit outputs. A 32-bit name reaches
//! one through an **adapter** made from both mangled names:
//!
//! * **Names.** The 32-bit SDK spells `size_t` `j` and `int64_t` `x` where the 64-bit one has `m` and `l`; a 32-bit
//!   name finds its implementation through the canonical form (`mangle::canonical`) when every differing code is a
//!   legal width change (`legal`). The exact name wins.
//! * **Arguments (AAPCS32, hard float).** A hidden r0 for an aggregate result (`RET_AGG`: the 32-bit ABI returns a
//!   struct over 4 bytes in memory), r0-r3 then 4-byte stack slots; a 64-bit integer or 8-aligned 8-byte aggregate
//!   in an even register pair or an 8-aligned slot (never split); other aggregates may split between r3 and the
//!   stack; floats and doubles in s0-s15 / d0-d7 with back-filling, apart from the integer registers. Each value
//!   goes where AAPCS64 puts it (x0-x7, v0-v7, then 8-byte stack slots), integers extended by their 32-bit sign.
//! * **Outputs.** A pointer or reference whose target is 4 bytes here and 8 there (`size_t*`, `void**`, a handle
//!   struct) gets an 8-byte host slot holding the guest's value; 4 bytes are written back after the call (a
//!   pointer over 32 bits becomes a token, an integer that does not fit is logged).
//! * **Results.** r0:r1 = x0, s0/d0 = v0 (x0 inside the 64-bit host-function window becomes a token: a host
//!   function's address handed out as a function pointer); an aggregate result goes to the hidden pointer.
//! * **Tokens.** A host value that does not fit 32 bits is given to the guest as a token (`token`); a token the guest
//!   passes back where a pointer or handle goes becomes the host value again. Guest pointers are host pointers.
//!
//! A name `mangle` refuses, and C names, get the plain adapter: r0-r3 and four stack words as x0-x7, s0-s7 as v0-v7.

use crate::hle::{Kind, Registry};
use crate::mangle::{self, Ty};
use nxrt::cpu::Cpu;
use nxrt::hostfn::HostFn;
use std::collections::HashMap;
use std::sync::Mutex;

// ---- classes and the AAPCS32 layout

/// How a value travels in AAPCS32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Class {
    /// 4 bytes in a core register or stack slot, extended by `signed` into its x register.
    Word { signed: bool },
    /// A 64-bit integer: an even register pair or an 8-aligned slot, never split.
    Dword,
    /// An aggregate of `words` words (8-aligned when `align8`): may split between r3 and the stack.
    Agg { words: u8, align8: bool },
    /// A handle of `words` pointers (4 bytes each here, 8 there): laid out as a 4-aligned aggregate, each word its
    /// own 64-bit word there (AudioRendererHandle {impl, context}).
    Ptrs { words: u8 },
    Float,
    Double,
}

/// Aggregates passed by value whose size the name does not say: (qualified name or prefix, bytes here, bytes in the
/// 64-bit SDK, a handle holding a pointer). Any other class or enum by value is a 4-byte enum.
const STRUCTS: &[(&str, u32, u32, bool)] = &[
    ("nn::fs::FileHandle", 4, 8, true),
    ("nn::fs::DirectoryHandle", 4, 8, true),
    // two pointers (the 64-bit audren reads 16 bytes; the 32-bit SDK writes 8: A32-W8)
    ("nn::audio::AudioRendererHandle", 8, 16, true),
    ("nn::ncm::SystemDataId", 8, 8, false),
    ("nn::ncm::ApplicationId", 8, 8, false),
    ("nn::ncm::ProgramId", 8, 8, false),
    ("nn::ncm::DataId", 8, 8, false),
    ("nn::ApplicationId", 8, 8, false),
    ("nn::TimeSpan", 8, 8, false),
    ("nn::TimeSpanType", 8, 8, false),
    ("nn::os::Tick", 8, 8, false),
    ("nn::time::PosixTime", 8, 8, false),
    ("nn::applet::AppletResourceUserId", 8, 8, false),
    ("nn::account::Uid", 16, 16, false),
    ("nn::settings::LanguageCode", 8, 8, false),
    ("nn::util::BitFlagSet<64,", 8, 8, false),
    ("nn::util::BitFlagSet<128,", 16, 16, false),
];

fn known(name: &str) -> Option<(u32, u32, bool)> {
    STRUCTS
        .iter()
        .find(|s| if s.0.ends_with(',') { name.starts_with(s.0) } else { name == s.0 })
        .map(|s| (s.1, s.2, s.3))
}

/// Functions whose result is an aggregate over 4 bytes (returned through a hidden r0 here, in x0:x1 or through x8
/// there): (qualified name, bytes).
const RET_AGG: &[(&str, u32)] = &[
    ("nn::oe::GetDesiredLanguage", 8),
    ("nn::settings::LanguageCode::Make", 8),
    ("nn::applet::GetAppletResourceUserId", 8),
    ("nn::os::GetSystemTick", 8),
    ("nn::os::ConvertToTimeSpan", 8),
    ("nn::os::ConvertToTick", 8),
    ("nn::time::ToCalendarTimeInUtc", 8),
    ("nn::time::ToPosixTimeFromUtc", 8),
    ("nn::time::CalculateStandardUserSystemClockDifferenceByUser", 8),
];

/// The AAPCS32 class of a parameter type.
pub fn class(t: &Ty) -> Result<Class, String> {
    let signed = |c: &str| matches!(c, "a" | "s" | "i" | "l");
    Ok(match t.bare() {
        Ty::Builtin(c) => match c.as_str() {
            "x" | "y" => Class::Dword,
            "f" => Class::Float,
            "d" | "e" => Class::Double,
            "n" | "o" | "g" | "z" => return Err(format!("parameter type {c}")),
            c => Class::Word { signed: signed(c) },
        },
        Ty::Named(n) => match known(n) {
            Some((4, _, _)) | None => Class::Word { signed: false },
            Some((s32, s64, true)) if s64 == 2 * s32 => Class::Ptrs { words: (s32 / 4) as u8 },
            Some((8, _, _)) if n != "nn::settings::LanguageCode" => Class::Dword,
            Some((size, _, _)) => Class::Agg { words: (size / 4) as u8, align8: size >= 16 },
        },
        Ty::Func | Ty::Array(_) => return Err("a parameter of function or array type".into()),
        _ => Class::Word { signed: false },
    })
}

/// Where a word of an argument comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Src {
    R(u8),
    /// bytes above the caller's sp
    Stack(u32),
    /// a VFP single register (s n)
    S(u8),
}

/// Lays the classes out as AAPCS32 does: their words' sources, in order. `hidden` takes r0 for the result.
pub fn layout32(classes: &[Class], hidden: bool) -> Vec<Vec<Src>> {
    let (mut ncrn, mut nsaa) = (hidden as u8, 0u32);
    let mut s_free = [true; 16];
    let mut vfp_done = false;
    let mut out = vec![];
    fn stack(n: u32, align: u32, nsaa: &mut u32) -> Vec<Src> {
        *nsaa = nsaa.div_ceil(align) * align;
        let v = (0..n).map(|i| Src::Stack(*nsaa + 4 * i)).collect();
        *nsaa += 4 * n;
        v
    }
    for c in classes {
        let c = *c;
        let w = match c {
            Class::Word { .. } => {
                if ncrn < 4 {
                    ncrn += 1;
                    vec![Src::R(ncrn - 1)]
                } else {
                    stack(1, 4, &mut nsaa)
                }
            }
            Class::Dword => {
                ncrn += ncrn & 1;
                if ncrn <= 2 {
                    ncrn += 2;
                    vec![Src::R(ncrn - 2), Src::R(ncrn - 1)]
                } else {
                    ncrn = 4;
                    stack(2, 8, &mut nsaa)
                }
            }
            Class::Agg { words, .. } | Class::Ptrs { words } => {
                let align8 = matches!(c, Class::Agg { align8: true, .. });
                if align8 {
                    ncrn += ncrn & 1;
                }
                let words = words as u32;
                if ncrn as u32 + words <= 4 {
                    let v = (0..words).map(|i| Src::R(ncrn + i as u8)).collect();
                    ncrn += words as u8;
                    v
                } else if ncrn < 4 && nsaa == 0 {
                    let in_regs = 4 - ncrn as u32;
                    let mut v: Vec<Src> = (0..in_regs).map(|i| Src::R(ncrn + i as u8)).collect();
                    v.extend(stack(words - in_regs, 4, &mut nsaa));
                    ncrn = 4;
                    v
                } else {
                    ncrn = 4;
                    stack(words, if align8 { 8 } else { 4 }, &mut nsaa)
                }
            }
            Class::Float => match (!vfp_done).then(|| s_free.iter().position(|f| *f)).flatten() {
                Some(s) => {
                    s_free[s] = false;
                    vec![Src::S(s as u8)]
                }
                None => {
                    vfp_done = true;
                    stack(1, 4, &mut nsaa)
                }
            },
            Class::Double => match (!vfp_done).then(|| (0..8).find(|d| s_free[2 * d] && s_free[2 * d + 1])).flatten() {
                Some(d) => {
                    s_free[2 * d] = false;
                    s_free[2 * d + 1] = false;
                    vec![Src::S(2 * d as u8), Src::S(2 * d as u8 + 1)]
                }
                None => {
                    vfp_done = true;
                    s_free = [false; 16];
                    stack(2, 8, &mut nsaa)
                }
            },
        };
        out.push(w);
    }
    out
}

/// Where AAPCS64 puts an argument: x registers (a 16-byte aggregate takes two), a v register, or stack slots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    X(u8, u8),
    V(u8),
    Stack(u8, u8),
}

/// Lays the classes out as AAPCS64 does.
pub fn layout64(classes: &[Class]) -> Vec<Place> {
    let (mut ngrn, mut nsrn, mut slot) = (0u8, 0u8, 0u8);
    classes
        .iter()
        .map(|c| {
            let regs = match c {
                Class::Agg { words, .. } if *words > 2 => 2,
                Class::Ptrs { words } => *words,
                _ => 1,
            };
            match c {
                Class::Float | Class::Double if nsrn < 8 => {
                    nsrn += 1;
                    Place::V(nsrn - 1)
                }
                Class::Float | Class::Double => {
                    slot += 1;
                    Place::Stack(slot - 1, 1)
                }
                _ if ngrn + regs <= 8 => {
                    ngrn += regs;
                    Place::X(ngrn - regs, regs)
                }
                _ => {
                    ngrn = 8;
                    slot += regs;
                    Place::Stack(slot - regs, regs)
                }
            }
        })
        .collect()
}

// ---- widths and the output rules

/// A pointee's size in this SDK (`wide` false) or the 64-bit one, where it is a scalar, pointer or handle.
fn width(t: &Ty, wide: bool) -> Option<u32> {
    Some(match t.bare() {
        Ty::Builtin(c) => match c.as_str() {
            "i" | "j" | "w" | "f" | "Di" => 4,
            "l" | "m" => {
                if wide {
                    8
                } else {
                    4
                }
            }
            "x" | "y" | "d" => 8,
            "s" | "t" | "Ds" => 2,
            "c" | "a" | "h" | "b" => 1,
            _ => return None,
        },
        Ty::Ptr(_) => {
            if wide {
                8
            } else {
                4
            }
        }
        Ty::Named(n) => match known(n) {
            Some((s32, s64, _)) => {
                if wide {
                    s64
                } else {
                    s32
                }
            }
            None => return None,
        },
        _ => return None,
    })
}

fn is_pointerish(t: &Ty) -> bool {
    match t.bare() {
        Ty::Ptr(_) | Ty::Ref(_) => true,
        Ty::Named(n) => known(n).is_some_and(|k| k.2),
        _ => false,
    }
}

/// What a parameter needs around the call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fix {
    None,
    /// an output 4 bytes here and 8 there: through an 8-byte host slot, written back as 4 (`pointer`: a token
    /// when it does not fit)
    Narrow { pointer: bool, signed: bool },
    /// a const reference to such a value: through the host slot, not written back
    NarrowIn { signed: bool },
}

/// The fix a parameter needs, from its type here and there.
pub fn fix(t32: &Ty, t64: &Ty) -> Fix {
    let (p32, p64, out) = match (t32, t64) {
        (Ty::Ptr(a), Ty::Ptr(b)) | (Ty::Ref(a), Ty::Ref(b)) => (a.as_ref(), b.as_ref(), !matches!(**a, Ty::Const(_))),
        _ => return Fix::None,
    };
    if width(p32, false) != Some(4) || width(p64, true) != Some(8) {
        return Fix::None;
    }
    let signed = matches!(p32.bare(), Ty::Builtin(c) if c == "i" || c == "l");
    if out {
        Fix::Narrow { pointer: is_pointerish(p32), signed }
    } else if matches!(t32, Ty::Ref(_)) {
        Fix::NarrowIn { signed }
    } else {
        Fix::None
    }
}

// ---- tokens

struct Tokens {
    values: Vec<u64>,
    by_value: HashMap<u64, u32>,
}

static TOKENS: Mutex<Option<Tokens>> = Mutex::new(None);
const TOKEN_BASE: u32 = nxrt::a32::run::TOKENS;
const TOKEN_END: u32 = nxrt::a32::regions::HOSTFN_END as u32;

/// The 32-bit token for a host value (the same value, the same token).
pub fn token(v: u64) -> u32 {
    let mut g = TOKENS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let t = g.get_or_insert_with(|| Tokens { values: vec![], by_value: HashMap::new() });
    if let Some(&k) = t.by_value.get(&v) {
        return k;
    }
    let k = TOKEN_BASE as u64 + 16 * t.values.len() as u64;
    if k >= TOKEN_END as u64 {
        nxrt::rt::fatal("hle32: the token table is full");
    }
    t.values.push(v);
    t.by_value.insert(v, k as u32);
    k as u32
}

/// The host value of a token.
pub fn untoken(k: u32) -> Option<u64> {
    if !(TOKEN_BASE..TOKEN_END).contains(&k) || (k - TOKEN_BASE) % 16 != 0 {
        return None;
    }
    let g = TOKENS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    g.as_ref()?.values.get(((k - TOKEN_BASE) / 16) as usize).copied()
}

/// A guest value for a host value written into 32 bits.
fn narrow_pointer(v: u64) -> u32 {
    if v > u32::MAX as u64 {
        token(v)
    } else {
        v as u32
    }
}

// ---- the adapter

/// Guest memory as the adapter reaches it (identity in the boot; a table in the tests).
pub trait Guest32 {
    fn r32(&self, a: u32) -> u32;
    fn w32(&self, a: u32, v: u32);
    fn write(&self, a: u32, b: &[u8]);
    /// Where the 8-byte output slots of a call go: guest memory below `sp` (identity: the host function may hand a
    /// slot's address back to guest code, A32-W8: audren's OpenAudioRenderer passes its handle out to the SDK's own),
    /// or None for host memory (a test's word map).
    fn slot_area(&self, _sp: u32, _bytes: u32) -> Option<u32> {
        None
    }
}

/// Static member functions among the names taken over (no `this`): names or, ending in `::` or a prefix of a name,
/// whole classes of them (the clocks are static, `std::chrono` style).
const STATIC_MEMBERS: &[&str] = &[
    "nn::settings::LanguageCode::Make",
    "nn::time::StandardUserSystemClock::",
    "nn::time::StandardSteadyClock::",
    "nn::time::StandardNetworkSystemClock::",
    "nn::time::AdjustableUserSystemClock::",
    "nn::time::AdjustableNetworkSystemClock::",
    "nn::time::ClockSnapshot::CreateWith",
    "nn::ssl::BuiltInManager::",
];

/// Whether a mangled function is a non-static member (A32-W8): a const or volatile member (`_ZNK`, `_ZNV`), a
/// constructor or destructor, or a function nested in a class, which the SDK names in CamelCase while its namespaces
/// are lower case (`nn::audio::server::AudioRenderSystem::Update`, not `nn::fs::MountRom`). The mangled name has no
/// mark for a member that is neither, so the SDK's naming decides; its static members are listed.
pub fn is_member(mangled: &str, qualified: &str) -> bool {
    if mangled.starts_with("_ZNK") || mangled.starts_with("_ZNV") {
        return true;
    }
    if !mangled.starts_with("_ZN") || STATIC_MEMBERS.iter().any(|s| qualified.starts_with(s)) {
        return false;
    }
    // the scope: everything before the last `::` outside template arguments
    let (mut depth, mut cut) = (0i32, None);
    let b = qualified.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'<' => depth += 1,
            b'>' => depth -= 1,
            b':' if depth == 0 && b.get(i + 1) == Some(&b':') => cut = Some(i),
            _ => {}
        }
    }
    let Some(cut) = cut else { return false };
    let last = &qualified[cut + 2..];
    if last.starts_with("{ctor}") || last.starts_with("{dtor}") {
        return true;
    }
    qualified[..cut]
        .split("::")
        .any(|part| part.as_bytes().first().is_some_and(|c| c.is_ascii_uppercase()))
}

/// The 8-byte output slots a call has room for (12).
pub const SLOT_BYTES: u32 = 8 * 12;

/// Guest memory at its own addresses: through the runtime's helpers, which translate where the 32-bit map is
/// backed (docs/43 R19).
pub struct Identity;

impl Guest32 for Identity {
    fn slot_area(&self, sp: u32, bytes: u32) -> Option<u32> {
        Some(sp.wrapping_sub(bytes + 16) & !15)
    }
    fn r32(&self, a: u32) -> u32 {
        crate::guest::r32(a as u64)
    }
    fn w32(&self, a: u32, v: u32) {
        crate::guest::w32(a as u64, v)
    }
    fn write(&self, a: u32, b: &[u8]) {
        crate::guest::write_bytes(a as u64, b)
    }
}

#[derive(Clone, Debug)]
struct Param {
    class: Class,
    srcs: Vec<Src>,
    place: Place,
    fix: Fix,
    pointer: bool,
}

/// One 32-bit name's call into a 64-bit host function.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub name32: String,
    pub name64: String,
    params: Vec<Param>,
    /// the aggregate result's size (hidden r0)
    ret_agg: Option<u32>,
    /// no signature: the plain adapter
    plain: bool,
}

impl Adapter {
    /// The adapter between a 32-bit name and the 64-bit name it binds to. A name `mangle` refuses (or a C name)
    /// gets the plain adapter; the reason is returned beside it.
    pub fn new(name32: &str, name64: &str) -> (Adapter, Option<String>) {
        let plain = |why: Option<String>| {
            (
                Adapter {
                    name32: name32.into(),
                    name64: name64.into(),
                    params: vec![],
                    ret_agg: None,
                    plain: true,
                },
                why,
            )
        };
        if !name32.starts_with("_Z") {
            return plain(None);
        }
        let (mut s32, mut s64) = match (mangle::parse(name32), mangle::parse(name64)) {
            (Ok(a), Ok(b)) if a.params.len() == b.params.len() => (a, b),
            (Err(e), _) | (_, Err(e)) => return plain(Some(format!("signature: {e}"))),
            _ => return plain(Some("the two names' parameter counts differ".into())),
        };
        // a member function's implicit `this` comes first (r0 here, x0 there); the mangled name does not list it
        if is_member(name32, &s32.name) {
            let this = || mangle::Ty::Ptr(Box::new(mangle::Ty::Builtin("v".into())));
            s32.params.insert(0, this());
            s64.params.insert(0, this());
        }
        let mut classes = vec![];
        for t in &s32.params {
            match class(t) {
                Ok(c) => classes.push(c),
                Err(e) => return plain(Some(e)),
            }
        }
        let ret_agg = RET_AGG.iter().find(|r| r.0 == s32.name).map(|r| r.1);
        let srcs = layout32(&classes, ret_agg.is_some());
        let places = layout64(&classes);
        let params = (0..classes.len())
            .map(|i| Param {
                class: classes[i],
                srcs: srcs[i].clone(),
                place: places[i],
                fix: fix(&s32.params[i], &s64.params[i]),
                pointer: is_pointerish(&s32.params[i]),
            })
            .collect();
        (Adapter { name32: name32.into(), name64: name64.into(), params, ret_agg, plain: false }, None)
    }

    /// The parameters that need an output or input fix (for the plan report).
    pub fn fixes(&self) -> usize {
        self.params.iter().filter(|p| p.fix != Fix::None).count()
    }

    /// Runs the 64-bit host function `f` (at host address `at`) for a call that entered with `r` and `vfp`, on the
    /// thread's `cpu`; the results land in `r` and `vfp`.
    ///
    /// # Safety
    /// `f` is a host function and `cpu` the calling thread's kernel state; pointer arguments are the guest's.
    pub unsafe fn call(&self, f: HostFn, at: u64, r: &mut [u32; 16], vfp: &mut [u32; 64], cpu: &mut Cpu, g: &dyn Guest32) {
        let sp = r[13];
        let word = |s: Src| match s {
            Src::R(n) => r[n as usize],
            Src::Stack(o) => g.r32(sp.wrapping_add(o)),
            Src::S(n) => vfp[n as usize],
        };
        let saved_sp = cpu.sp;
        cpu.x = [0; 32];
        cpu.v = [0; 32];
        let mut stack = [0u64; 16];
        let mut host_slots = [0u64; SLOT_BYTES as usize / 8];
        let nslots = host_slots.len();
        // the slots below the guest's sp (`host_call` moves the thread's sp below them for the call, so a guest call
        // the host function makes keeps off them), else on the host; the slot's guest address is turned into a host
        // pointer (`nxrt::a32::host_of`, docs/43 R19)
        let area = g.slot_area(sp, SLOT_BYTES);
        let slot = |k: usize, hs: &mut [u64; 12]| -> *mut u64 {
            match area {
                Some(b) => (nxrt::a32::host_of(b as u64) + 8 * k as u64) as *mut u64,
                None => &mut hs[k] as *mut u64,
            }
        };
        // each output's guest address, read before the call (a guest call inside it returns in r0/r1)
        let mut outs: Vec<(usize, u32)> = vec![];
        let mut used_stack = false;
        if self.plain {
            for i in 0..8 {
                cpu.x[i] = if i < 4 { r[i] as u64 } else { g.r32(sp.wrapping_add(4 * (i as u32 - 4))) as u64 };
                cpu.v[i] = vfp[i] as u128;
            }
        }
        let dest = self.ret_agg.map(|_| r[0]);
        for (k, p) in self.params.iter().enumerate() {
            let w: Vec<u32> = p.srcs.iter().map(|s| word(*s)).collect();
            let mut vals = match p.class {
                Class::Word { signed: true } => vec![w[0] as i32 as i64 as u64],
                Class::Word { signed: false } | Class::Float => vec![w[0] as u64],
                Class::Dword | Class::Double => vec![w[0] as u64 | (w[1] as u64) << 32],
                Class::Agg { .. } => w.chunks(2).map(|c| c[0] as u64 | (*c.get(1).unwrap_or(&0) as u64) << 32).collect(),
                // each pointer its own word there (a token's host value when it is one)
                Class::Ptrs { .. } => w.iter().map(|&x| untoken(x).unwrap_or(x as u64)).collect(),
            };
            if p.pointer {
                if let Some(h) = untoken(vals[0] as u32) {
                    vals[0] = h;
                }
            }
            let narrow = match p.fix {
                Fix::Narrow { pointer, signed } => Some((pointer, signed)),
                Fix::NarrowIn { signed } => Some((false, signed)),
                Fix::None => None,
            };
            match narrow {
                Some((pointer, signed)) if vals[0] != 0 && k < nslots => {
                    let cur = g.r32(vals[0] as u32);
                    if matches!(p.fix, Fix::Narrow { .. }) && untoken(w[0]).is_none() {
                        outs.push((k, w[0]));
                    }
                    let s = slot(k, &mut host_slots);
                    s.write_unaligned(match (pointer, signed) {
                        (true, _) => untoken(cur).unwrap_or(cur as u64),
                        (false, true) => cur as i32 as i64 as u64,
                        (false, false) => cur as u64,
                    });
                    vals[0] = s as u64;
                }
                _ => {}
            }
            match p.place {
                Place::X(n, c) => {
                    for i in 0..c as usize {
                        cpu.x[n as usize + i] = *vals.get(i).unwrap_or(&0);
                    }
                }
                Place::V(n) => cpu.v[n as usize] = vals[0] as u128,
                Place::Stack(s, c) => {
                    used_stack = true;
                    for i in 0..c as usize {
                        if let Some(slot) = stack.get_mut(s as usize + i) {
                            *slot = *vals.get(i).unwrap_or(&0);
                        }
                    }
                }
            }
        }
        if used_stack {
            cpu.sp = stack.as_mut_ptr() as u64;
        }
        // a result over 16 bytes: AAPCS64 passes its address in x8
        let mut agg = [0u8; 64];
        if self.ret_agg.is_some_and(|s| s > 16) {
            cpu.x[8] = agg.as_mut_ptr() as u64;
        }
        cpu.x[30] = r[14] as u64;
        cpu.pc = at;
        f(cpu);
        cpu.sp = saved_sp;
        // the outputs, back into the guest's 4-byte slots
        for &(k, at) in &outs {
            let Fix::Narrow { pointer, signed } = self.params[k].fix else { continue };
            if at == 0 {
                continue;
            }
            let v = slot(k, &mut host_slots).read_unaligned();
            let fits = if signed { v as i64 == v as i32 as i64 } else { v <= u32::MAX as u64 };
            if pointer {
                g.w32(at, narrow_pointer(v));
            } else {
                if !fits {
                    crate::log_once!(
                        format!("hle32 overflow {}", self.name32),
                        "[RED] hle32: {}: an output of {v:#x} does not fit the 32-bit slot",
                        self.name32
                    );
                }
                g.w32(at, v as u32);
            }
        }
        match (self.ret_agg, dest) {
            (Some(size), Some(dest)) => {
                if size <= 16 {
                    agg[..8].copy_from_slice(&cpu.x[0].to_le_bytes());
                    agg[8..16].copy_from_slice(&cpu.x[1].to_le_bytes());
                }
                g.write(dest, &agg[..size.min(64) as usize]);
                r[0] = dest;
            }
            _ => {
                let x0 = cpu.x[0];
                let host_fn = (nxrt::hostfn::HOSTFN_BASE..nxrt::hostfn::HOSTFN_BASE + nxrt::hostfn::HOSTFN_SIZE).contains(&x0);
                let x0 = if host_fn { token(x0) as u64 } else { x0 };
                r[0] = x0 as u32;
                r[1] = (x0 >> 32) as u32;
            }
        }
        let v0 = cpu.v[0] as u64;
        vfp[0] = v0 as u32;
        vfp[1] = (v0 >> 32) as u32;
    }
}

// ---- names

/// Whether a builtin integer code here (`a`) may stand for `b` in the 64-bit SDK.
pub fn legal(a: u8, b: u8) -> bool {
    a == b
        || matches!(
            (a, b),
            (b'j', b'm') | (b'i', b'l') | (b'x', b'l') | (b'y', b'm') | (b'l', b'i') | (b'x', b'x') | (b'y', b'y')
        )
}

/// The registry's names by canonical form.
pub struct Index {
    entries: Vec<(String, HostFn, Kind)>,
    exact: HashMap<String, usize>,
    by_canon: HashMap<String, Vec<usize>>,
}

impl Index {
    pub fn new(reg: &Registry) -> Index {
        let entries: Vec<(String, HostFn, Kind)> = reg.entries().map(|(n, f, k)| (n.to_string(), f, k)).collect();
        let (mut exact, mut by_canon) = (HashMap::new(), HashMap::<String, Vec<usize>>::new());
        for (i, (n, _, _)) in entries.iter().enumerate() {
            // a later registration of a name replaces an earlier one, as `hostfn::add_override` does
            exact.insert(n.clone(), i);
            if let Some(c) = mangle::canonical(n) {
                by_canon.entry(c).or_default().push(i);
            }
        }
        Index { entries, exact, by_canon }
    }

    /// The distinct forced names.
    pub fn forced_names(&self) -> usize {
        self.exact.values().filter(|&&i| self.entries[i].2 == Kind::Force).count()
    }

    pub fn entry(&self, i: usize) -> (&str, HostFn, Kind) {
        let e = &self.entries[i];
        (&e.0, e.1, e.2)
    }

    /// The registry entry a 32-bit name binds to, and whether it took aliasing (the names differ).
    pub fn find(&self, name32: &str) -> Option<(usize, bool)> {
        if let Some(&i) = self.exact.get(name32) {
            return Some((i, false));
        }
        let ints = mangle::parse(name32).ok()?.ints;
        let c = mangle::canonical(name32)?;
        let a = name32.as_bytes();
        self.by_canon
            .get(&c)?
            .iter()
            .filter_map(|&i| {
                let b = self.entries[i].0.as_bytes();
                (b.len() == a.len() && ints.iter().all(|&p| legal(a[p], b[p])))
                    .then(|| (ints.iter().filter(|&&p| a[p] != b[p]).count(), i))
            })
            .min()
            .map(|(_, i)| (i, true))
    }
}

/// How a bound name is reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// a module defines it: its function is taken over
    TakeOver,
    /// only imported: a host slot
    Slot,
}

/// A 32-bit name bound to a registry entry.
#[derive(Clone, Debug)]
pub struct Bind {
    pub name32: String,
    pub entry: usize,
    pub aliased: bool,
    pub how: How,
}

/// What the modules' names bind to: forced entries take over a definition or bind an import, HLE entries bind
/// imports nothing defines; the unbound strong imports are the UNIMPL list.
pub fn plan(index: &Index, defined: &[String], imports: &[(String, bool)]) -> (Vec<Bind>, Vec<String>) {
    let def: std::collections::HashSet<&str> = defined.iter().map(|s| s.as_str()).collect();
    let mut binds = vec![];
    let mut seen = std::collections::HashSet::new();
    for n in defined {
        if !seen.insert(n.clone()) {
            continue;
        }
        if let Some((i, aliased)) = index.find(n) {
            if index.entries[i].2 == Kind::Force {
                binds.push(Bind { name32: n.clone(), entry: i, aliased, how: How::TakeOver });
            }
        }
    }
    let mut unimpl = vec![];
    for (n, weak) in imports {
        if def.contains(n.as_str()) || !seen.insert(n.clone()) {
            continue;
        }
        match index.find(n) {
            Some((i, aliased)) => binds.push(Bind { name32: n.clone(), entry: i, aliased, how: How::Slot }),
            None if !weak && !n.starts_with("__rel") => unimpl.push(n.clone()),
            None => {}
        }
    }
    unimpl.sort();
    (binds, unimpl)
}

// ---- the host calls the run loop makes

use nxrt::a32::run::{Frame32, HostCall};

/// The host call for a bound name: its adapter around the 64-bit host function, on the calling thread's registers
/// (copied in and out, since the host function may run guest code on them meanwhile).
pub fn host_call(adapter: Adapter, f: HostFn) -> HostCall {
    let at = nxrt::hostfn::register(&adapter.name64, f);
    Box::new(move |fr: &mut Frame32| {
        // SAFETY: the frame's own thread; the registers are copies while the host function runs
        unsafe {
            let (mut r, mut vfp) = (*fr.r(), *fr.vfp());
            let cpu = &mut *fr.cpu();
            nxrt::hostfn::count_call(at);
            // the thread's own sp below the call's output slots (`Identity::slot_area`) while the host function
            // runs: a guest call it makes pushes below them
            let sp = r[13];
            if let Some(b) = Identity.slot_area(sp, SLOT_BYTES) {
                fr.r()[13] = b;
            }
            adapter.call(f, at, &mut r, &mut vfp, cpu, &Identity);
            if fr.ended() {
                return;
            }
            fr.r()[13] = sp;
            fr.r()[..2].copy_from_slice(&r[..2]);
            fr.vfp()[..2].copy_from_slice(&vfp[..2]);
        }
    })
}

/// An import no module and no host function provides: an `UNIMPL Import` gap, answered 0 (as the 64-bit stub).
pub fn unimpl(name: &str) -> HostCall {
    let name = name.to_string();
    Box::new(move |fr: &mut Frame32| {
        // SAFETY: the frame's own thread
        let r = unsafe { fr.r() };
        crate::log::gap(
            crate::log::Gap::Import,
            &name,
            &format!("r0={:#x} r1={:#x} r2={:#x} (32-bit), answered 0", r[0], r[1], r[2]),
        );
        r[0] = 0;
        r[1] = 0;
    })
}

/// The memcpy family (AARCH32-PLAN §2.5), done on the host where the range is mapped: (name, kind). The `__aeabi_`
/// forms take (dest, n, c) for memset and return nothing.
pub const NATIVES: &[(&str, Native)] = &[
    ("memcpy", Native::Copy),
    ("memmove", Native::Copy),
    ("memset", Native::Set),
    ("__aeabi_memcpy", Native::Copy),
    ("__aeabi_memcpy4", Native::Copy),
    ("__aeabi_memcpy8", Native::Copy),
    ("__aeabi_memmove", Native::Copy),
    ("__aeabi_memmove4", Native::Copy),
    ("__aeabi_memmove8", Native::Copy),
    ("__aeabi_memset", Native::AeabiSet),
    ("__aeabi_memset4", Native::AeabiSet),
    ("__aeabi_memset8", Native::AeabiSet),
    ("__aeabi_memclr", Native::Clear),
    ("__aeabi_memclr4", Native::Clear),
    ("__aeabi_memclr8", Native::Clear),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Native {
    /// (dest, src, n); memmove's overlap rule for all (memcpy's ranges do not overlap)
    Copy,
    /// (dest, c, n)
    Set,
    /// (dest, n, c)
    AeabiSet,
    /// (dest, n)
    Clear,
}

/// What a native does to (r0, r1, r2): (dest, src or None, fill, n).
pub fn native_args(kind: Native, r: [u32; 3]) -> (u32, Option<u32>, u8, u32) {
    match kind {
        Native::Copy => (r[0], Some(r[1]), 0, r[2]),
        Native::Set => (r[0], None, r[1] as u8, r[2]),
        Native::AeabiSet => (r[0], None, r[2] as u8, r[1]),
        Native::Clear => (r[0], None, 0, r[1]),
    }
}

/// The host call for a native: the work on the identity pages, or a guest fault when the range is not mapped.
pub fn native(name: &str, kind: Native) -> HostCall {
    let name = name.to_string();
    Box::new(move |fr: &mut Frame32| {
        // SAFETY: the frame's own thread; the ranges are checked against the guest's page tables first
        unsafe {
            let r = fr.r();
            let (d, s, fill, n) = native_args(kind, [r[0], r[1], r[2]]);
            let ok = nxrt::a32::run::mapped(d, n, true) && s.is_none_or(|s| nxrt::a32::run::mapped(s, n, false));
            if !ok {
                let why = format!("guest fault: {name}({d:#x}, {s:?}, {n:#x}) outside the guest's pages");
                fr.stop(why);
                return;
            }
            match s {
                // the guest addresses are translated to their backing bytes where the map is backed
                // (nxrt::a32::host_of, docs/43 R19)
                Some(s) => core::ptr::copy(
                    nxrt::a32::host_of(s as u64) as *const u8,
                    nxrt::a32::host_of(d as u64) as *mut u8,
                    n as usize,
                ),
                None => core::ptr::write_bytes(nxrt::a32::host_of(d as u64) as *mut u8, fill, n as usize),
            }
            // memcpy, memmove and memset return dest (r0 already)
        }
    })
}

/// The run-time ABI's integer division helpers (compiler-rt / RTABI), done on the host: (name, kind). The SDK's
/// own `__udivsi3` jumps into its unrolled body by computed offset (a jump the translator's discovery does not
/// follow), and these are pure functions of their registers.
pub const DIVISIONS: &[(&str, Div)] = &[
    ("__aeabi_uidiv", Div::U32),
    ("__udivsi3", Div::U32),
    ("__aeabi_uidivmod", Div::U32Mod),
    ("__umodsi3", Div::U32Rem),
    ("__aeabi_idiv", Div::S32),
    ("__divsi3", Div::S32),
    ("__aeabi_idivmod", Div::S32Mod),
    ("__modsi3", Div::S32Rem),
    ("__aeabi_uldivmod", Div::U64Mod),
    ("__aeabi_ldivmod", Div::S64Mod),
    ("__udivdi3", Div::U64),
    ("__divdi3", Div::S64),
    ("__umoddi3", Div::U64Rem),
    ("__moddi3", Div::S64Rem),
    ("__udivmoddi4", Div::U64Out),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Div {
    /// r0 = r0 / r1
    U32,
    S32,
    /// r0 = quotient, r1 = remainder
    U32Mod,
    S32Mod,
    /// r0 = r0 % r1
    U32Rem,
    S32Rem,
    /// r0:r1 = (r0:r1) / (r2:r3)
    U64,
    S64,
    /// r0:r1 = (r0:r1) % (r2:r3)
    U64Rem,
    S64Rem,
    /// r0:r1 = quotient, r2:r3 = remainder (`__aeabi_[u]ldivmod`)
    U64Mod,
    S64Mod,
    /// r0:r1 = quotient; the remainder through the u64* in the first stack word, when not null
    U64Out,
}

/// A division on r0-r3; a zero divisor gives a zero quotient and the dividend as remainder (the SDK's
/// `__aeabi_idiv0` returns). Returns the remainder `U64Out` writes.
pub fn divide(kind: Div, r: &mut [u32; 4]) -> Option<u64> {
    let (a32, b32) = (r[0], r[1]);
    let (a64, b64) = (r[0] as u64 | (r[1] as u64) << 32, r[2] as u64 | (r[3] as u64) << 32);
    let set64 = |r: &mut [u32; 4], i: usize, v: u64| {
        r[i] = v as u32;
        r[i + 1] = (v >> 32) as u32;
    };
    let (uq32, ur32) = if b32 == 0 { (0, a32) } else { (a32 / b32, a32 % b32) };
    let (sq32, sr32) = if b32 == 0 {
        (0, a32 as i32)
    } else {
        ((a32 as i32).wrapping_div(b32 as i32), (a32 as i32).wrapping_rem(b32 as i32))
    };
    let (uq64, ur64) = if b64 == 0 { (0, a64) } else { (a64 / b64, a64 % b64) };
    let (sq64, sr64) = if b64 == 0 {
        (0, a64 as i64)
    } else {
        ((a64 as i64).wrapping_div(b64 as i64), (a64 as i64).wrapping_rem(b64 as i64))
    };
    match kind {
        Div::U32 => r[0] = uq32,
        Div::S32 => r[0] = sq32 as u32,
        Div::U32Mod => (r[0], r[1]) = (uq32, ur32),
        Div::S32Mod => (r[0], r[1]) = (sq32 as u32, sr32 as u32),
        Div::U32Rem => r[0] = ur32,
        Div::S32Rem => r[0] = sr32 as u32,
        Div::U64 => set64(r, 0, uq64),
        Div::S64 => set64(r, 0, sq64 as u64),
        Div::U64Rem => set64(r, 0, ur64),
        Div::S64Rem => set64(r, 0, sr64 as u64),
        Div::U64Mod => {
            set64(r, 0, uq64);
            set64(r, 2, ur64);
        }
        Div::S64Mod => {
            set64(r, 0, sq64 as u64);
            set64(r, 2, sr64 as u64);
        }
        Div::U64Out => {
            set64(r, 0, uq64);
            return Some(ur64);
        }
    }
    None
}

/// The host call for a division helper.
pub fn division(name: &str, kind: Div) -> HostCall {
    let name = name.to_string();
    Box::new(move |fr: &mut Frame32| {
        // SAFETY: the frame's own thread; the remainder pointer is the guest's, checked against its pages
        unsafe {
            let r = fr.r();
            let mut regs = [r[0], r[1], r[2], r[3]];
            let rem = divide(kind, &mut regs);
            let sp = r[13];
            r[..4].copy_from_slice(&regs);
            if let Some(rem) = rem {
                let out = if nxrt::a32::run::mapped(sp, 4, false) { Identity.r32(sp) } else { 0 };
                if out != 0 {
                    if !nxrt::a32::run::mapped(out, 8, true) {
                        fr.stop(format!("guest fault: {name}: remainder pointer {out:#x} outside the guest's pages"));
                        return;
                    }
                    Identity.write(out, &rem.to_le_bytes());
                }
            }
        }
    })
}

/// A run-time helper done on the host: the memcpy family or a division.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Helper {
    Mem(Native),
    Div(Div),
}

/// Every run-time helper the host does, by name.
pub fn helpers() -> Vec<(&'static str, Helper)> {
    NATIVES
        .iter()
        .map(|(n, k)| (*n, Helper::Mem(*k)))
        .chain(DIVISIONS.iter().map(|(n, k)| (*n, Helper::Div(*k))))
        .collect()
}

/// The host call for a helper.
pub fn helper_call(name: &str, h: Helper) -> HostCall {
    match h {
        Helper::Mem(k) => native(name, k),
        Helper::Div(k) => division(name, k),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn divisions() {
        let run = |k: Div, r: [u32; 4]| {
            let mut r = r;
            let rem = divide(k, &mut r);
            (r, rem)
        };
        assert_eq!(run(Div::U32, [100, 7, 0, 0]).0[0], 14);
        assert_eq!(run(Div::U32Mod, [100, 7, 0, 0]).0[..2], [14, 2]);
        assert_eq!(run(Div::S32Mod, [-100i32 as u32, 7, 0, 0]).0[..2], [-14i32 as u32, -2i32 as u32]);
        assert_eq!(run(Div::S32, [i32::MIN as u32, -1i32 as u32, 0, 0]).0[0], i32::MIN as u32, "wraps");
        assert_eq!(run(Div::U32, [5, 0, 0, 0]).0[0], 0, "divide by zero gives 0");
        let n = 0x1_0000_0005u64;
        let (r, _) = run(Div::U64Mod, [n as u32, (n >> 32) as u32, 2, 0]);
        assert_eq!(r, [0x8000_0002, 0, 1, 0]);
        let (r, rem) = run(Div::U64Out, [n as u32, (n >> 32) as u32, 3, 0]);
        assert_eq!((r[0] as u64 | (r[1] as u64) << 32, rem), (n / 3, Some(n % 3)));
        let m = (-10i64) as u64;
        let (r, _) = run(Div::S64Rem, [m as u32, (m >> 32) as u32, 3, 0]);
        assert_eq!(r[0] as u64 | (r[1] as u64) << 32, (-1i64) as u64);
    }

    #[test]
    fn native_argument_orders() {
        assert_eq!(native_args(Native::Copy, [1, 2, 3]), (1, Some(2), 0, 3));
        assert_eq!(native_args(Native::Set, [1, 0x1AB, 3]), (1, None, 0xAB, 3));
        assert_eq!(native_args(Native::AeabiSet, [1, 3, 0x7F]), (1, None, 0x7F, 3), "__aeabi_memset(dest, n, c)");
        assert_eq!(native_args(Native::Clear, [1, 3, 9]), (1, None, 0, 3));
    }

    const W: Class = Class::Word { signed: false };

    #[test]
    fn aapcs32_integers_pairs_and_the_stack() {
        // ReadFile(size_t* out, FileHandle, int64 offset, void*, size_t): r0, r1, r2:r3, stack 0, stack 4
        let l = layout32(&[W, W, Class::Dword, W, W], false);
        assert_eq!(l[2], vec![Src::R(2), Src::R(3)]);
        assert_eq!(l[3], vec![Src::Stack(0)]);
        assert_eq!(l[4], vec![Src::Stack(4)]);
        // a u64 after one word skips r1 (even pair); one after three words goes to an 8-aligned slot, never split
        assert_eq!(layout32(&[W, Class::Dword], false)[1], vec![Src::R(2), Src::R(3)]);
        let l = layout32(&[W, W, W, Class::Dword, W], false);
        assert_eq!(l[3], vec![Src::Stack(0), Src::Stack(4)]);
        assert_eq!(l[4], vec![Src::Stack(8)], "r3 stays unused");
        let l = layout32(&[W, W, W, W, W, Class::Dword], false);
        assert_eq!(l[5], vec![Src::Stack(8), Src::Stack(12)], "8-aligned slot");
        // a hidden result pointer takes r0
        assert_eq!(layout32(&[W], true)[0], vec![Src::R(1)]);
        assert_eq!(layout32(&[Class::Dword], true)[0], vec![Src::R(2), Src::R(3)]);
    }

    #[test]
    fn aapcs32_aggregates_split() {
        // a 16-byte Uid after one word: r2, r3 and two stack words (8-aligned start in registers)
        let uid = Class::Agg { words: 4, align8: true };
        assert_eq!(layout32(&[W, uid], false)[1], vec![Src::R(2), Src::R(3), Src::Stack(0), Src::Stack(4)]);
        let code = Class::Agg { words: 2, align8: false };
        assert_eq!(layout32(&[W, code], false)[1], vec![Src::R(1), Src::R(2)]);
    }

    #[test]
    fn aapcs_vfp_floats_back_fill_apart_from_integers() {
        let (f, d) = (Class::Float, Class::Double);
        let l = layout32(&[f, W, d, f, W], false);
        assert_eq!(l[0], vec![Src::S(0)]);
        assert_eq!(l[1], vec![Src::R(0)]);
        assert_eq!(l[2], vec![Src::S(2), Src::S(3)], "d1");
        assert_eq!(l[3], vec![Src::S(1)], "back-fills s1");
        assert_eq!(l[4], vec![Src::R(1)]);
        // seventeen floats: the last goes to the stack
        let many = vec![f; 17];
        assert_eq!(layout32(&many, false)[16], vec![Src::Stack(0)]);
    }

    #[test]
    fn aapcs64_places() {
        let uid = Class::Agg { words: 4, align8: true };
        let p = layout64(&[W, Class::Float, uid, Class::Dword, Class::Double]);
        assert_eq!(p, vec![Place::X(0, 1), Place::V(0), Place::X(1, 2), Place::X(3, 1), Place::V(1)]);
        let p = layout64(&[W; 10]);
        assert_eq!((p[7], p[8], p[9]), (Place::X(7, 1), Place::Stack(0, 1), Place::Stack(1, 1)));
    }

    #[test]
    fn classes_from_types() {
        let p = mangle::parse("_ZN2nn2fs8ReadFileEPjNS0_10FileHandleExPvj").unwrap().params;
        let c: Vec<Class> = p.iter().map(|t| class(t).unwrap()).collect();
        assert_eq!(c, vec![W, W, Class::Dword, W, W]);
        let p = mangle::parse("_ZN2nn2oe24SetExpectedVolumeBalanceEff").unwrap().params;
        assert_eq!(class(&p[0]).unwrap(), Class::Float);
        let p = mangle::parse("_ZN2nn2fs15MountSystemDataEPKcNS_3ncm12SystemDataIdEPvj").unwrap().params;
        assert_eq!(class(&p[1]).unwrap(), Class::Dword, "SystemDataId is a u64 by value");
        let p = mangle::parse("_ZNK2nn3mii8Database8GetCountEi").unwrap().params;
        assert_eq!(class(&p[0]).unwrap(), Class::Word { signed: true });
    }

    #[test]
    fn output_fixes() {
        let fixes = |a: &str, b: &str| {
            let (p, q) = (mangle::parse(a).unwrap().params, mangle::parse(b).unwrap().params);
            p.iter().zip(&q).map(|(x, y)| fix(x, y)).collect::<Vec<_>>()
        };
        let f = fixes("_ZN2nn2fs22QueryMountRomCacheSizeEPj", "_ZN2nn2fs22QueryMountRomCacheSizeEPm");
        assert_eq!(f, vec![Fix::Narrow { pointer: false, signed: false }], "size_t*");
        let f = fixes("_ZN2nn2vi18OpenDefaultDisplayEPPNS0_7DisplayE", "_ZN2nn2vi18OpenDefaultDisplayEPPNS0_7DisplayE");
        assert_eq!(f, vec![Fix::Narrow { pointer: true, signed: false }], "Display**");
        let f = fixes("_ZN2nn2fs8OpenFileEPNS0_10FileHandleEPKci", "_ZN2nn2fs8OpenFileEPNS0_10FileHandleEPKci");
        assert_eq!(f[0], Fix::Narrow { pointer: true, signed: false }, "FileHandle*");
        assert_eq!(f[1], Fix::None, "const char*");
        let f = fixes("_ZN2nn2fs11GetFileSizeEPxNS0_10FileHandleE", "_ZN2nn2fs11GetFileSizeEPlNS0_10FileHandleE");
        assert_eq!(f, vec![Fix::None, Fix::None], "int64* is 8 bytes on both");
        let f = fixes("_ZN2nn3hid15GetNpadStyleSetERKj", "_ZN2nn3hid15GetNpadStyleSetERKj");
        assert_eq!(f, vec![Fix::None], "const u32& is 4 bytes on both");
        let f = fixes("_ZN2nn2os3FooERKj", "_ZN2nn2os3FooERKm");
        assert_eq!(f, vec![Fix::NarrowIn { signed: false }]);
    }

    #[test]
    fn tokens_round_trip() {
        let host = 0x7F_1000_0040u64;
        let t = token(host);
        assert!((TOKEN_BASE..TOKEN_END).contains(&t));
        assert_eq!(token(host), t, "stable");
        assert_eq!(untoken(t), Some(host));
        assert_eq!(untoken(0x8000_0000), None, "a guest address is not a token");
        assert_eq!(narrow_pointer(0x1234), 0x1234, "a value that fits is the value");
    }

    /// Guest memory for the tests: a table of words.
    struct Mem(RefCell<HashMap<u32, u32>>);
    impl Guest32 for Mem {
        fn r32(&self, a: u32) -> u32 {
            *self.0.borrow().get(&a).unwrap_or(&0)
        }
        fn w32(&self, a: u32, v: u32) {
            self.0.borrow_mut().insert(a, v);
        }
        fn write(&self, a: u32, b: &[u8]) {
            for (i, c) in b.chunks(4).enumerate() {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                self.w32(a + 4 * i as u32, u32::from_le_bytes(w));
            }
        }
    }

    static SEEN: Mutex<Vec<u64>> = Mutex::new(Vec::new());

    /// A 64-bit ReadFile(size_t* out, FileHandle h, int64 off, void* buf, size_t n): records what it got, writes
    /// 8 bytes of output, returns 0.
    unsafe fn read_file(c: *mut Cpu) {
        let c = &mut *c;
        SEEN.lock().unwrap().extend([c.x[1], c.x[2], c.x[3], c.x[4]]);
        core::ptr::write_unaligned(c.x[0] as *mut u64, 0x1_0000_0010);
        c.x[0] = 0;
    }

    #[test]
    fn a_call_through_the_adapter() {
        let (a, why) = Adapter::new(
            "_ZN2nn2fs8ReadFileEPjNS0_10FileHandleExPvj",
            "_ZN2nn2fs8ReadFileEPmNS0_10FileHandleElPvm",
        );
        assert!(why.is_none());
        assert_eq!(a.fixes(), 1);
        let mem = Mem(RefCell::new(HashMap::new()));
        let mut r = [0u32; 16];
        r[0] = 0x8000_1000; // size_t* out
        r[1] = 0x30; // the FileHandle
        r[2] = 0x2000_0000; // offset low
        r[3] = 0x1; // offset high
        r[13] = 0x4000_0000;
        mem.w32(0x4000_0000, 0x8000_2000); // buf
        mem.w32(0x4000_0004, 0x100); // n
        mem.w32(0x8000_1004, 0xAAAA_AAAA); // the word after out: must stay
        let mut vfp = [0u32; 64];
        let mut cpu = Cpu::new_boxed();
        unsafe { a.call(read_file, 0, &mut r, &mut vfp, &mut cpu, &mem) };
        assert_eq!(*SEEN.lock().unwrap(), vec![0x30, 0x1_2000_0000, 0x8000_2000, 0x100]);
        assert_eq!(mem.r32(0x8000_1000), 0x10, "4 bytes written back");
        assert_eq!(mem.r32(0x8000_1004), 0xAAAA_AAAA, "not 8");
        assert_eq!((r[0], r[1]), (0, 0));
    }

    static SEVEN: Mutex<[u64; 8]> = Mutex::new([0; 8]);
    unsafe fn seven(c: *mut Cpu) {
        let c = &*c;
        SEVEN.lock().unwrap().copy_from_slice(&c.x[..8]);
    }

    /// A member function's implicit `this` (A32-W8): AudioRenderSystem::Update(this, out, n, perf, n, in, n) takes
    /// r0-r3 and three stack words (before, the last was lost: the SDK answered InvalidUpdateInfo); a free function,
    /// a static clock, and LanguageCode::Make have none.
    #[test]
    fn members_take_this_first() {
        let name = "_ZN2nn5audio6server17AudioRenderSystem6UpdateEPvjS3_jPKvj";
        let q = |n: &str| mangle::parse(n).unwrap().name;
        assert!(is_member(name, &q(name)));
        assert!(is_member("_ZNK2nn3mii8Database8GetCountEi", &q("_ZNK2nn3mii8Database8GetCountEi")));
        for free in ["_ZN2nn2fs8MountRomEPKcPvj", "_ZN2nn4time23StandardUserSystemClock14GetCurrentTimeEPNS0_9PosixTimeE"] {
            assert!(!is_member(free, &q(free)), "{free}");
        }
        assert!(!is_member("_ZN2nn8settings12LanguageCode4MakeENS0_8LanguageE", "nn::settings::LanguageCode::Make"));
        let (a, _) = Adapter::new(name, "_ZN2nn5audio6server17AudioRenderSystem6UpdateEPvmS3_mPKvm");
        let mem = Mem(RefCell::new(HashMap::new()));
        let mut r = [0u32; 16];
        r[..4].copy_from_slice(&[0x10, 0x20, 0x30, 0x40]);
        r[13] = 0x4000_0000;
        for (i, v) in [0x50u32, 0x60, 0x70].iter().enumerate() {
            mem.w32(0x4000_0000 + 4 * i as u32, *v);
        }
        let mut vfp = [0u32; 64];
        let mut cpu = Cpu::new_boxed();
        unsafe { a.call(seven, 0, &mut r, &mut vfp, &mut cpu, &mem) };
        assert_eq!(*SEVEN.lock().unwrap(), [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0]);
    }

    static PAIR: Mutex<(u64, u64, u64)> = Mutex::new((0, 0, 0));
    unsafe fn close_renderer(c: *mut Cpu) {
        *PAIR.lock().unwrap() = ((*c).x[0], (*c).x[1], (*c).x[2]);
    }

    /// AudioRendererHandle {impl, context} by value (A32-W8): 8 bytes here in r0:r1, each pointer its own x register
    /// there (the 64-bit audren reads 16 bytes); an output pointer to one needs no slot (the same pointers, the SDK's
    /// own layout).
    #[test]
    fn audio_renderer_handles_are_pointer_pairs() {
        let name = "_ZN2nn5audio18CloseAudioRendererENS0_19AudioRendererHandleE";
        let (a, why) = Adapter::new(name, name);
        assert!(why.is_none());
        let mem = Mem(RefCell::new(HashMap::new()));
        let mut r = [0u32; 16];
        r[0] = 0x8100_0000;
        r[1] = 0x8200_0000;
        let mut vfp = [0u32; 64];
        let mut cpu = Cpu::new_boxed();
        unsafe { a.call(close_renderer, 0, &mut r, &mut vfp, &mut cpu, &mem) };
        assert_eq!(*PAIR.lock().unwrap(), (0x8100_0000, 0x8200_0000, 0));
        let open = "_ZN2nn5audio17OpenAudioRendererEPNS0_19AudioRendererHandleERKNS0_22AudioRendererParameterEPvj";
        let open64 = "_ZN2nn5audio17OpenAudioRendererEPNS0_19AudioRendererHandleERKNS0_22AudioRendererParameterEPvm";
        assert_eq!(Adapter::new(open, open64).0.fixes(), 0, "the handle's pointer goes as it is");
    }

    /// Guest memory the host function can address (below 4 GiB, as the a32 space's identity memory).
    #[cfg(windows)]
    struct Low(u32);
    #[cfg(windows)]
    impl Low {
        fn new() -> Low {
            use windows_sys::Win32::System::Memory::{VirtualAlloc, MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE};
            for base in (0x1000_0000u64..0xF000_0000).step_by(0x0100_0000) {
                // SAFETY: a fresh private allocation at a free address, or null
                let p = unsafe { VirtualAlloc(base as *const _, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
                if !p.is_null() {
                    return Low(p as u64 as u32);
                }
            }
            panic!("no free address below 4 GiB");
        }
    }
    #[cfg(windows)]
    impl Guest32 for Low {
        fn r32(&self, a: u32) -> u32 {
            crate::guest::r32(a as u64)
        }
        fn w32(&self, a: u32, v: u32) {
            crate::guest::w32(a as u64, v)
        }
        fn write(&self, a: u32, b: &[u8]) {
            crate::guest::write_bytes(a as u64, b)
        }
        fn slot_area(&self, sp: u32, bytes: u32) -> Option<u32> {
            Identity.slot_area(sp, bytes)
        }
    }
    static SLOT_SEEN: Mutex<u64> = Mutex::new(0);
    unsafe fn query_size(c: *mut Cpu) {
        *SLOT_SEEN.lock().unwrap() = (*c).x[0];
        core::ptr::write_unaligned((*c).x[0] as *mut u64, 0x4321);
        (*c).x[0] = 0;
    }

    /// An output slot lies in guest memory below sp (A32-W8): a host function may hand its address to guest code
    /// (audren passes OpenAudioRenderer's handle to the SDK's own), which must be able to name it in 32 bits.
    #[cfg(windows)]
    #[test]
    fn output_slots_are_guest_memory_below_sp() {
        let (a, _) = Adapter::new("_ZN2nn2fs22QueryMountRomCacheSizeEPj", "_ZN2nn2fs22QueryMountRomCacheSizeEPm");
        let m = Low::new();
        let mut r = [0u32; 16];
        r[0] = m.0 + 0x100; // size_t* out
        r[13] = m.0 + 0x8000;
        m.w32(m.0 + 0x104, 0xAAAA_AAAA);
        let mut vfp = [0u32; 64];
        let mut cpu = Cpu::new_boxed();
        unsafe { a.call(query_size, 0, &mut r, &mut vfp, &mut cpu, &m) };
        let seen = *SLOT_SEEN.lock().unwrap();
        let area = Identity.slot_area(m.0 + 0x8000, SLOT_BYTES).unwrap() as u64;
        assert!((area..area + SLOT_BYTES as u64).contains(&seen), "slot {seen:#x} in the guest area below sp");
        assert!(area + (SLOT_BYTES as u64) < (m.0 + 0x8000) as u64);
        assert_eq!((m.r32(m.0 + 0x100), m.r32(m.0 + 0x104)), (0x4321, 0xAAAA_AAAA), "4 bytes written back");
    }

    unsafe fn lang(c: *mut Cpu) {
        (*c).x[0] = u64::from_le_bytes(*b"en-US\0\0\0");
    }
    /// f(int a, float b, long c) = a + c, and b / 2 in v0.
    unsafe fn half(c: *mut Cpu) {
        let x = f32::from_bits((*c).v[0] as u32);
        (*c).x[0] = (*c).x[0].wrapping_add((*c).x[1]);
        (*c).v[0] = (x / 2.0).to_bits() as u128;
    }

    #[test]
    fn hidden_results_floats_and_signs() {
        let (a, _) = Adapter::new("_ZN2nn2oe18GetDesiredLanguageEv", "_ZN2nn2oe18GetDesiredLanguageEv");
        let mem = Mem(RefCell::new(HashMap::new()));
        let mut r = [0u32; 16];
        r[0] = 0x8000_0100;
        let mut vfp = [0u32; 64];
        let mut cpu = Cpu::new_boxed();
        unsafe { a.call(lang, 0, &mut r, &mut vfp, &mut cpu, &mem) };
        assert_eq!(mem.r32(0x8000_0100).to_le_bytes(), *b"en-U");
        assert_eq!(mem.r32(0x8000_0104).to_le_bytes(), *b"S\0\0\0");
        // f(int, float, long): the int in r0 (sign-extended into x0), the float in s0 (v0), the long in r1 (x1)
        let (a, _) = Adapter::new("_ZN2nn2os4TestEifl", "_ZN2nn2os4TestEifl");
        r[0] = -5i32 as u32;
        r[1] = 7;
        vfp[0] = 3.0f32.to_bits();
        unsafe { a.call(half, 0, &mut r, &mut vfp, &mut cpu, &mem) };
        assert_eq!(cpu.x[0], 2, "-5 + 7, -5 sign-extended to 64 bits");
        assert_eq!((r[0], r[1]), (2, 0));
        assert_eq!(f32::from_bits(vfp[0]), 1.5, "the float result in s0");
    }

    #[test]
    fn names_find_their_64_bit_implementations() {
        unsafe fn nop(_: *mut Cpu) {}
        let mut reg = Registry::default();
        reg.force("_ZN2nn2fs8MountRomEPKcPvm", "", nop);
        reg.force("_ZN2nn2fs8ReadFileEPmNS0_10FileHandleElPvm", "", nop);
        reg.force("_ZN2nn2oe10InitializeEv", "", nop);
        reg.hle("strlen", nop);
        let ix = Index::new(&reg);
        assert_eq!(ix.find("_ZN2nn2fs8MountRomEPKcPvj"), Some((0, true)));
        assert_eq!(ix.find("_ZN2nn2fs8ReadFileEPjNS0_10FileHandleExPvj"), Some((1, true)));
        assert_eq!(ix.find("_ZN2nn2oe10InitializeEv"), Some((2, false)));
        // y (u64) may not become l (int64)
        assert_eq!(ix.find("_ZN2nn2fs8ReadFileEPjNS0_10FileHandleEyPvj"), None);
        let defined = vec!["_ZN2nn2oe10InitializeEv".to_string(), "strlen".to_string()];
        let imports = vec![
            ("_ZN2nn2fs8MountRomEPKcPvj".to_string(), false),
            ("strlen".to_string(), false),
            ("nnMissing".to_string(), false),
            ("nnWeak".to_string(), true),
        ];
        let (binds, unimpl) = plan(&ix, &defined, &imports);
        let got: Vec<(&str, How)> = binds.iter().map(|b| (b.name32.as_str(), b.how)).collect();
        assert_eq!(got, vec![("_ZN2nn2oe10InitializeEv", How::TakeOver), ("_ZN2nn2fs8MountRomEPKcPvj", How::Slot)]);
        assert_eq!(unimpl, vec!["nnMissing".to_string()], "strlen is defined: the HLE entry does not apply");
    }
}
