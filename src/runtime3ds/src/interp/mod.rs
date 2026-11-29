//! the ARM11 interpreter: single-instruction steps for the recompiler's `interpret` callback and
//! block mode for code no entry covers (plan §4: new code, the ARM64 interpreter does not
//! transfer). The instruction semantics follow recomp.h's own helpers where the generated code
//! uses them (shifts, saturates, VFP apply/flush/vectors), so the two sides of the differential
//! share one definition of every operation; the decoders follow the ARMv6-K architecture.

mod arm;
mod thumb;
mod vfp;

use crate::context::Context;
use crate::mem::Memory;

/// what one instruction did
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// execution goes on at r15 (already advanced)
    Next,
    /// control moved: r15 says where, the caller takes over
    Taken,
    /// an svc ran; the number, the host handles it (the interpreter never answers in place)
    Svc(u32),
    /// something this host does not run (an unimplemented coprocessor, an exception return);
    /// the guest stopped where it was and the reason is in the miss log
    Unsupported,
}

/// who the interpreter asks when the guest runs an svc
pub type SvcSink<'a> = &'a mut dyn FnMut(&mut Context, u32);

/// where misses get counted (the hot-set recorder and the logs)
pub trait MissLog {
    fn miss(&mut self, address: u32, opcode: u32, why: &str);
}

/// the no-op log (golden tests use it)
pub struct NoLog;
impl MissLog for NoLog {
    fn miss(&mut self, _address: u32, _opcode: u32, _why: &str) {}
}

pub struct Flags {
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
}

/// condition codes (recomp.h's C_* macros)
pub fn cond_holds(ctx: &Context, cond: u32) -> bool {
    match cond {
        0x0 => ctx.z != 0,
        0x1 => ctx.z == 0,
        0x2 => ctx.c != 0,
        0x3 => ctx.c == 0,
        0x4 => ctx.n != 0,
        0x5 => ctx.n == 0,
        0x6 => ctx.v != 0,
        0x7 => ctx.v == 0,
        0x8 => ctx.c != 0 && ctx.z == 0,
        0x9 => ctx.c == 0 || ctx.z != 0,
        0xA => (ctx.n != 0) == (ctx.v != 0),
        0xB => (ctx.n != 0) != (ctx.v != 0),
        0xC => ctx.z == 0 && (ctx.n != 0) == (ctx.v != 0),
        0xD => ctx.z != 0 || (ctx.n != 0) != (ctx.v != 0),
        _ => true,
    }
}

/// how an operand is shifted
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftKind {
    Lsl,
    Lsr,
    Asr,
    Ror,
    /// RRX: rotate right one through the carry
    Rrx,
}

/// a shift: the amount is immediate, or read from a register's bottom byte at run time
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    pub kind: ShiftKind,
    pub amount: u32,
    pub by_register: bool,
}

/// applies a shift to a value, carry out included (recomp.h's shift_* helpers)
pub fn shift_value(value: u32, shift: &Shift, carry_in: bool, amount: u32) -> (u32, bool) {
    match shift.kind {
        ShiftKind::Lsl => match amount {
            0 => (value, carry_in),
            n @ 1..32 => (value << n, (value >> (32 - n)) & 1 != 0),
            32 => (0, value & 1 != 0),
            _ => (0, false),
        },
        ShiftKind::Lsr => match amount {
            0 => (value, carry_in),
            n @ 1..32 => (value >> n, (value >> (n - 1)) & 1 != 0),
            32 => (0, value >> 31 != 0),
            _ => (0, false),
        },
        ShiftKind::Asr => match amount {
            0 => (value, carry_in),
            n @ 1..32 => (((value as i32) >> n) as u32, ((value as i32) >> (n - 1)) & 1 != 0),
            _ => ((value as i32 >> 31) as u32, value >> 31 != 0),
        },
        ShiftKind::Ror => match amount & 31 {
            0 if amount == 0 => (value, carry_in),
            0 => (value, value >> 31 != 0),
            n => (value.rotate_right(n), (value >> (n - 1)) & 1 != 0),
        },
        ShiftKind::Rrx => (((value >> 1) | ((carry_in as u32) << 31)), value & 1 != 0),
    }
}

/// the shift's run-time amount: the immediate, or the register's bottom byte
fn shift_amount(shift: &Shift, register_value: u32) -> u32 {
    if shift.by_register {
        register_value & 0xFF
    } else {
        shift.amount
    }
}

/// the add carry and overflow, cin folded in (overflow: both operands share a sign the sum lost)
fn add_flags(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    let (s1, c1) = a.overflowing_add(b);
    let (sum, c2) = s1.overflowing_add(carry_in as u32);
    let overflow = ((a ^ sum) & (b ^ sum)) >> 31 != 0;
    (sum, c1 || c2, overflow)
}

/// the sub carry (not borrow: a - b - borrow >= 0) and overflow
fn sub_flags(a: u32, b: u32, borrow_in: bool) -> (u32, bool, bool) {
    let borrow = borrow_in as u32;
    let (d1, borrow1) = a.overflowing_sub(b);
    let (diff, borrow2) = d1.overflowing_sub(borrow);
    let carry = !(borrow1 || borrow2);
    let overflow = ((a ^ b) & (a ^ diff)) >> 31 != 0;
    (diff, carry, overflow)
}

/// a data-processing result into n and z
#[allow(dead_code)]
fn set_nz(ctx: &mut Context, value: u32) {
    ctx.n = (value >> 31 != 0) as u8;
    ctx.z = (value == 0) as u8;
}

/// the value of register i where an instruction reads it: r15 holds the next instruction's
/// address, an operand read sees the current one plus 8 in ARM and plus 4 in Thumb
fn reg_read(ctx: &Context, index: usize, address: u32, thumb: bool) -> u32 {
    if index == 15 {
        address + if thumb { 4 } else { 8 }
    } else {
        ctx.r[index]
    }
}

/// writes r15 for a jump in ARM state (word aligned, state unchanged) or anywhere else
fn reg_write(ctx: &mut Context, index: usize, value: u32) {
    if index == 15 {
        ctx.r[15] = value & !3;
    } else {
        ctx.r[index] = value;
    }
}

/// an ARM jump: pc to the target, state per the low bit
fn jump_arm(ctx: &mut Context, target: u32) {
    ctx.thumb = (target & 1) as u8;
    ctx.r[15] = target & if target & 1 != 0 { !1 } else { !3 };
}

/// a Thumb jump: stays Thumb unless the target says otherwise (BX)
#[allow(dead_code)]
fn jump_thumb(ctx: &mut Context, target: u32, switch: bool) {
    if switch {
        jump_arm(ctx, target);
    } else {
        ctx.r[15] = target & !1;
    }
}

/// one instruction, at address, in the state ctx already carries (thumb in ctx.thumb)
/// the budget is the caller's: block mode charges per instruction, single steps are already
/// counted in the block the recompiled code charged
pub fn step(ctx: &mut Context, mem: &Memory, address: u32, log: &mut dyn MissLog, svc: SvcSink) -> Step {
    if ctx.thumb != 0 {
        thumb::step(ctx, mem, address, log, svc)
    } else {
        arm::step(ctx, mem, address, log, svc)
    }
}

/// block mode: runs from address until the budget runs out, an svc needs the host, an
/// unsupported instruction shows up, or the code runs into an entry (the caller's lookup says so)
/// returns how many instructions it ran
pub fn run_block(
    ctx: &mut Context,
    mem: &Memory,
    lookup: &dyn Fn(u32) -> Option<crate::context::Code>,
    log: &mut dyn MissLog,
    svc: SvcSink,
    cap: u32,
) -> u32 {
    let mut ran = 0;
    while ctx.budget > 0 && ran < cap {
        let address = ctx.r[15];
        let thumb = ctx.thumb != 0;
        let covered = if thumb { lookup(address & !1 | 1) } else { lookup(address & !3) };
        if covered.is_some() {
            break;
        }
        trace(ctx, address);
        let stepped = step(ctx, mem, address, log, svc);
        ran += 1;
        ctx.budget -= 1;
        if !matches!(stepped, Step::Next) {
            break;
        }
    }
    ran
}

/// 3DS-MOON4 diagnostics: RUNTIME3DS_RING=1 keeps each thread's last interpreted instructions
/// (pc, r0-r4, sp, lr), which the run loop prints at a jump below the exe (`ring_lines`)
const RING_SIZE: usize = 96;

thread_local! {
    static RING: std::cell::RefCell<([[u32; 8]; RING_SIZE], usize)> =
        const { std::cell::RefCell::new(([[0; 8]; RING_SIZE], 0)) };
}

fn ring_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RUNTIME3DS_RING").is_some())
}

/// this thread's ring, oldest first, one line each
pub fn ring_lines() -> Vec<String> {
    if !ring_on() {
        return Vec::new();
    }
    RING.with(|ring| {
        let ring = ring.borrow();
        let first = ring.1.saturating_sub(RING_SIZE);
        (first..ring.1)
            .map(|i| {
                let e = ring.0[i % RING_SIZE];
                format!(
                    "ring {:#x}: r0 {:x} r1 {:x} r2 {:x} r3 {:x} r4 {:x} sp {:x} lr {:x}",
                    e[0], e[1], e[2], e[3], e[4], e[5], e[6], e[7]
                )
            })
            .collect()
    })
}

/// 3DS-W5b diagnostics: RUNTIME3DS_TRACE=<hex lo>-<hex hi> prints (stderr, bounded) each
/// interpreted instruction in that range with r0-r8 and the flags
fn trace(ctx: &Context, address: u32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    if ring_on() {
        RING.with(|ring| {
            let mut ring = ring.borrow_mut();
            let r = &ctx.r;
            let at = ring.1 % RING_SIZE;
            ring.0[at] = [address, r[0], r[1], r[2], r[3], r[4], r[13], r[14]];
            ring.1 += 1;
        });
    }
    static RANGE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    static LINES: AtomicU32 = AtomicU32::new(0);
    let range = *RANGE.get_or_init(|| {
        let v = std::env::var("RUNTIME3DS_TRACE").ok()?;
        let (lo, hi) = v.split_once('-')?;
        Some((u32::from_str_radix(lo.trim_start_matches("0x"), 16).ok()?, u32::from_str_radix(hi.trim_start_matches("0x"), 16).ok()?))
    });
    let Some((lo, hi)) = range else { return };
    if (lo..hi).contains(&address) && LINES.fetch_add(1, Ordering::Relaxed) < 4000 {
        let r = &ctx.r;
        eprintln!(
            "trace {address:#x}: r0 {:x} r1 {:x} r2 {:x} r3 {:x} r4 {:x} r5 {:x} r6 {:x} r7 {:x} r8 {:x} sp {:x} lr {:x} nzcv {}{}{}{}",
            r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8], r[13], r[14], ctx.n, ctx.z, ctx.c, ctx.v
        );
    }
}

/// the tick a host running one instruction per tick would report (the differential's svc answer)
pub fn tick_of(budget: i32, end: u64) -> u64 {
    end.wrapping_sub(budget as i64 as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the shift helpers match recomp.h's, carry included
    #[test]
    fn shifts_match_the_headers_helpers() {
        let imm = |kind: ShiftKind, amount: u32| Shift { kind, amount, by_register: false };
        let (value, carry) = shift_value(0x8000_0001, &imm(ShiftKind::Lsl, 1), false, 1);
        assert_eq!((value, carry), (0x2, true));
        let (value, carry) = shift_value(0x8000_0001, &imm(ShiftKind::Lsr, 1), false, 1);
        assert_eq!((value, carry), (0x4000_0000, true));
        let (value, carry) = shift_value(0x8000_0000, &imm(ShiftKind::Asr, 31), false, 31);
        assert_eq!((value, carry), (0xFFFF_FFFF, false), "the carry is the last bit shifted out");
        let (value, carry) = shift_value(0x8000_0001, &imm(ShiftKind::Ror, 1), false, 1);
        assert_eq!((value, carry), (0xC000_0000, true));
        let (value, carry) = shift_value(0x8000_0000, &imm(ShiftKind::Rrx, 0), true, 0);
        assert_eq!((value, carry), (0xC000_0000, false), "the carry out is the value's bit 0");
        // by-register amounts read the bottom byte, 32 and 0 differ
        assert_eq!(shift_value(5, &imm(ShiftKind::Lsl, 32), false, 32).0, 0);
        assert_eq!(shift_value(5, &imm(ShiftKind::Lsl, 0), false, 0).0, 5);
        assert_eq!(shift_value(0x8000_0000, &imm(ShiftKind::Lsr, 32), false, 32), (0, true));
        assert_eq!(shift_value(1, &imm(ShiftKind::Asr, 32), false, 32), (0, false));
        assert_eq!(shift_value(0xFFFF_FFFF, &imm(ShiftKind::Asr, 40), false, 40), (0xFFFF_FFFF, true));
        // ror by 32 leaves the value, carry from the top
        assert_eq!(shift_value(0x8000_0000, &imm(ShiftKind::Ror, 32), false, 32), (0x8000_0000, true));
        // a register-controlled shift's amount is the run-time one
        let by_reg = Shift { kind: ShiftKind::Lsl, amount: 7, by_register: true };
        assert_eq!(shift_value(3, &by_reg, false, 2), (12, false));
    }

    /// the add and sub flags, carries folded in
    #[test]
    fn add_and_sub_flags_carry_in() {
        let (sum, carry, overflow) = add_flags(0xFFFF_FFFF, 1, false);
        assert_eq!((sum, carry, overflow), (0, true, false));
        let (sum, carry, overflow) = add_flags(0x7FFF_FFFF, 1, false);
        assert_eq!((sum, carry, overflow), (0x8000_0000, false, true));
        let (_, carry, _) = add_flags(0xFFFF_FFFF, 0, true);
        assert!(carry, "the carry-in alone can carry out");
        let (diff, carry, overflow) = sub_flags(0, 1, false);
        assert_eq!((diff, carry, overflow), (0xFFFF_FFFF, false, false));
        let (_, carry, _) = sub_flags(0, 0, true);
        assert!(!carry, "borrowing from zero");
        let (_, _, overflow) = sub_flags(0x8000_0000, 1, false);
        assert!(overflow);
    }

    /// the condition codes, exactly recomp.h's C_* macros
    #[test]
    fn conditions_match_the_macros() {
        let mut ctx = boxed_context();
        ctx.n = 0;
        ctx.z = 1;
        ctx.c = 0;
        ctx.v = 0;
        assert!(cond_holds(&ctx, 0x0)); // EQ
        assert!(!cond_holds(&ctx, 0x1)); // NE
        assert!(!cond_holds(&ctx, 0x2)); // CS
        assert!(cond_holds(&ctx, 0x3)); // CC
        assert!(!cond_holds(&ctx, 0x8)); // HI
        assert!(cond_holds(&ctx, 0x9)); // LS
        assert!(cond_holds(&ctx, 0xA)); // GE
        assert!(cond_holds(&ctx, 0xD)); // LE (z is set)
        ctx.n = 1;
        ctx.v = 1;
        assert!(cond_holds(&ctx, 0xA)); // GE
        assert!(!cond_holds(&ctx, 0xB)); // LT needs the signs to differ
        ctx.z = 0;
        assert!(cond_holds(&ctx, 0xC)); // GT
        assert!(cond_holds(&ctx, 0xE)); // AL
        assert!(cond_holds(&ctx, 0xF)); // the never cond never reaches the check
    }

    /// a store-multiple advances pc: the 3DS-W2b boot's clear loop repeats the same store forever
    /// when it does not (interp::Step::Next means r15 is already at the next instruction)
    #[test]
    fn a_store_multiple_advances_pc() {
        let mem = crate::mem::Memory::new().unwrap();
        mem.map(0x0010_0000, 0x1000, crate::mem::Perm::R, crate::mem::State::Code, crate::mem::Kind::Exe)
            .unwrap();
        mem.map(0x0020_0000, 0x1000, crate::mem::Perm::Rw, crate::mem::State::Private, crate::mem::Kind::Heap)
            .unwrap();
        // 28A0500C: stmhs r0!, {r2, r3, r12, lr}
        mem.load_bytes(0x0010_0000, &0x28A0_500Cu32.to_le_bytes());
        let mut ctx = boxed_context();
        ctx.r[15] = 0x0010_0000;
        ctx.r[0] = 0x0020_0000;
        ctx.r[2] = 0x1111_1111;
        ctx.r[3] = 0x2222_2222;
        ctx.r[12] = 0x3333_3333;
        ctx.r[14] = 0x4444_4444;
        ctx.c = 1;
        let mut log = NoLog;
        let mut sink = |_: &mut Context, _: u32| {};
        let stepped = step(&mut ctx, &mem, 0x0010_0000, &mut log, &mut sink);
        assert_eq!(stepped, Step::Next);
        assert_eq!(ctx.r[15], 0x0010_0004, "the next instruction, not the same one");
        assert_eq!(ctx.r[0], 0x0020_0010, "the writeback still moved the base");
        assert_eq!(mem.read32(0x0020_0000), 0x1111_1111);
        assert_eq!(mem.read32(0x0020_0004), 0x2222_2222);
        assert_eq!(mem.read32(0x0020_0008), 0x3333_3333);
        assert_eq!(mem.read32(0x0020_000C), 0x4444_4444);

        // the same for a load multiple without pc in the list
        mem.load_bytes(0x0010_0000, &0xE8B0_000Eu32.to_le_bytes());
        let mut ctx = boxed_context();
        ctx.r[15] = 0x0010_0000;
        ctx.r[0] = 0x0020_0000;
        let stepped = step(&mut ctx, &mem, 0x0010_0000, &mut log, &mut sink);
        assert_eq!(stepped, Step::Next);
        assert_eq!(ctx.r[15], 0x0010_0004);
        assert_eq!((ctx.r[1], ctx.r[2], ctx.r[3]), (0x1111_1111, 0x2222_2222, 0x3333_3333));
        assert_eq!(ctx.r[0], 0x0020_000C);
    }

    /// BLX (register) calls: Moon's SeqEditor `blx r3` (E12FFF33) at 0x6b2454 ran as nothing in
    /// the interpreter (3DS-MOON4): no link, no jump. BX (E12FFF1E) and a not-taken BLX stay right
    #[test]
    fn blx_register_links_and_jumps() {
        let mem = crate::mem::Memory::new().unwrap();
        mem.map(0x0010_0000, 0x1000, crate::mem::Perm::R, crate::mem::State::Code, crate::mem::Kind::Exe)
            .unwrap();
        let mut log = NoLog;
        let mut sink = |_: &mut Context, _: u32| {};
        let mut run = |opcode: u32, r3: u32, z: u8| {
            mem.load_bytes(0x0010_0454, &opcode.to_le_bytes());
            let mut ctx = boxed_context();
            ctx.r[3] = r3;
            ctx.r[14] = 0x0010_0438;
            ctx.z = z;
            let stepped = step(&mut ctx, &mem, 0x0010_0454, &mut log, &mut sink);
            (stepped, ctx.r[15], ctx.r[14], ctx.thumb)
        };
        // blx r3 to ARM code and to Thumb code
        assert_eq!(run(0xE12F_FF33, 0x006C_F3EC, 0), (Step::Taken, 0x006C_F3EC, 0x0010_0458, 0));
        assert_eq!(run(0xE12F_FF33, 0x0030_0001, 0), (Step::Taken, 0x0030_0000, 0x0010_0458, 1));
        // bx lr does not link
        assert_eq!(run(0xE12F_FF1E, 0, 0), (Step::Taken, 0x0010_0438, 0x0010_0438, 0));
        // blxne r3 with Z set: the next instruction, lr untouched
        assert_eq!(run(0x112F_FF33, 0x006C_F3EC, 1), (Step::Next, 0x0010_0458, 0x0010_0438, 0));
    }

    pub(crate) fn boxed_context() -> Box<Context> {
        Box::new(Context {
            r: [0; 16],
            n: 0,
            z: 0,
            c: 0,
            v: 0,
            q: 0,
            thumb: 0,
            ge: 0,
            exclusive: 0,
            budget: 0,
            exit: 0,
            svc: 0,
            depth: 0,
            exclusive_address: 0,
            tls: 0,
            read_pages: std::ptr::null(),
            write_pages: std::ptr::null(),
            vfp: std::ptr::null_mut(),
            fpscr: std::ptr::null_mut(),
            host: std::ptr::null(),
            user: std::ptr::null_mut(),
            stack_limit: 0,
            tick_end: 0,
            tick_last: 0,
            tick_floor: 0,
            tick_cost: 0,
            tick_at: 0,
            ticks: 0,
            wait_at: 0,
            release_at: 0,
            held: 0,
            holding: 0,
            held_floor: 0,
            done: 0,
            trail: [0; crate::context::TRAIL],
        })
    }
}
