//! lowers what ARMv8-A AArch32 (a 32-bit Switch program, `Target::Switch32`) adds to the 3DS's ARMv6K or reads
//! differently (A32-W2): MOVW/MOVT, the bitfield ops, MLS, SDIV/UDIV, CRC32, the acquire/release and atomic
//! exclusive family, barriers as fences, Horizon svcs, CP15 TPIDRURW/TPIDRURO/CNTFRQ, the MRRC counter, VMOV of a
//! d16-d31 scalar, and everything the Switch has no coprocessor for as Undefined
//! `body` and `unconditional` take the encodings they own and leave the rest (None) to arm.rs's shared lowering
//! NEON (W4) goes to the interpreter, never dropped; the census counts it apart

use std::fmt::Write;

use super::arm::{interpret, reg, unconditional as shared_unconditional};
use super::{Scope, vfp, vfp8};

macro_rules! emit {
    ($out:expr, $($arg:tt)*) => {
        writeln!($out, $($arg)*).unwrap()
    };
}

/// an instr that is Undefined on the Switch: the host hears of it and the code stops (switch32.h's UNDEFINED32)
/// UNPREDICTABLE forms get the same, which CONSTRAINED UNPREDICTABLE allows; no code means them
pub(super) fn undefined(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    emit!(out, "    UNDEFINED32({}, 0x{op:08X}u);", scope.at(a));
    false
}

/// a NEON instr, the interpreter's until W4 lowers them (never dropped)
fn neon(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    interpret(out, scope, a, op)
}

/// the conditional space, what Switch32 lowers itself, None for the shared lowering
pub(super) fn body(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    match (op >> 25) & 7 {
        0b000 => register_space(out, scope, a, op),
        // movw and movt are where an msr w/ an immediate would be w/o bit 21
        0b001 if op & 0x0FB0_0000 == 0x0300_0000 => Some(move_wide(out, scope, a, op)),
        0b011 if op & 0x10 != 0 => media(out, scope, a, op),
        0b110 => coprocessor_transfer(out, scope, a, op),
        0b111 if op & (1 << 24) != 0 => {
            // Horizon's svc numbers, the host runs every one (no 3DS fast paths)
            emit!(out, "    SVC32({}, 0x{:X}u);", scope.at(a + 4), op & 0x00FF_FFFF);
            Some(true)
        }
        0b111 => coprocessor(out, scope, a, op),
        _ => None,
    }
}

/// the multiply and extra load/store holes: the exclusive and acquire/release family, mls, crc32; swp/swpb
/// (gone in ARMv8) and the misc instrs EL0 can't run (eret, bkpt, hvc, smc) are Undefined
fn register_space(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    if op & 0x0F80_00F0 == 0x0180_0090 {
        return Some(synchronization(out, scope, a, op));
    }
    if op & 0x0FB0_0FF0 == 0x0100_0090 || (op & 0x0F90_0080 == 0x0100_0000 && matches!((op >> 4) & 0xF, 0b0110 | 0b0111)) {
        return Some(undefined(out, scope, a, op));
    }
    if op & 0x0FF0_00F0 == 0x0060_0090 {
        // mls rd, rn, rm, ra
        let (rd, ra, rm, rn) = ((op >> 16) & 0xF, (op >> 12) & 0xF, (op >> 8) & 0xF, op & 0xF);
        if rd == 15 {
            return Some(undefined(out, scope, a, op));
        }
        let (n, m, acc) = (reg(scope, rn, a + 8), reg(scope, rm, a + 8), reg(scope, ra, a + 8));
        emit!(out, "    ctx->r[{rd}] = {acc} - {n} * {m};");
        return Some(true);
    }
    if op & 0x0F90_0DF0 == 0x0100_0040 {
        return Some(crc32(out, scope, a, op));
    }
    None
}

/// ldrex/strex, ldaex/stlex and lda/stl in every size (bits 9:8 tell them apart, 11 10 and 00)
/// exclusives are a compare and swap against what the load exclusive read, so host threads can share memory
fn synchronization(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let kind = (op >> 8) & 3;
    let size = (op >> 21) & 3;
    let load = op & (1 << 20) != 0;
    if (op >> 10) & 3 != 3 || kind == 0b01 || (kind == 0b00 && size == 0b01) {
        return undefined(out, scope, a, op);
    }
    let bytes = [4u32, 8, 1, 2][size as usize];
    let rt = if load { (op >> 12) & 0xF } else { op & 0xF };
    let status = (op >> 12) & 0xF;
    let pair = bytes == 8;
    if rt == 15 || (pair && (rt & 1 != 0 || rt == 14)) || (!load && kind != 0 && status == 15) {
        return undefined(out, scope, a, op);
    }
    let address = reg(scope, (op >> 16) & 0xF, a + 8);
    let bits = bytes * 8;
    match (kind, load) {
        (0b00, true) => emit!(out, "    ctx->r[{rt}] = s32_load_acquire{bits}(ctx, {address});"),
        (0b00, false) => emit!(out, "    s32_store_release{bits}(ctx, {address}, (uint{bits}_t)ctx->r[{rt}]);"),
        (_, true) => {
            let acquire = (kind == 0b10) as u8;
            if pair {
                emit!(
                    out,
                    "    {{ uint64_t v = s32_load_exclusive(ctx, {address}, 8, {acquire}); ctx->r[{rt}] = (uint32_t)v; ctx->r[{}] = (uint32_t)(v >> 32); }}",
                    rt + 1
                );
            } else {
                emit!(out, "    ctx->r[{rt}] = (uint32_t)s32_load_exclusive(ctx, {address}, {bytes}, {acquire});");
            }
        }
        (_, false) => {
            let value =
                if pair { format!("(uint64_t)ctx->r[{}] << 32 | ctx->r[{rt}]", rt + 1) } else { format!("ctx->r[{rt}]") };
            emit!(out, "    ctx->r[{status}] = s32_store_exclusive(ctx, {address}, {bytes}, {value});");
        }
    }
    true
}

/// crc32{b,h,w} and crc32c{b,h,w} rd, rn, rm
fn crc32(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let size = (op >> 21) & 3;
    let rd = (op >> 12) & 0xF;
    if size == 3 {
        return undefined(out, scope, a, op);
    }
    if rd == 15 {
        return undefined(out, scope, a, op);
    }
    let poly =if op & (1 << 9) != 0 { "0x82F63B78u" } else { "0xEDB88320u" };
    let (n, m) = (reg(scope, (op >> 16) & 0xF, a + 8), reg(scope, op & 0xF, a + 8));
    emit!(out, "    ctx->r[{rd}] = s32_crc32({n}, {m}, {}, {poly});", 1 << size);
    true
}

/// movw and movt
fn move_wide(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let rd = (op >> 12) & 0xF;
    if rd == 15 {
        return undefined(out, scope, a, op);
    }
    let immediate =((op >> 4) & 0xF000) | (op & 0xFFF);
    if op & (1 << 22) != 0 {
        emit!(out, "    ctx->r[{rd}] = (ctx->r[{rd}] & 0xFFFFu) | 0x{:08X}u;", immediate << 16);
    } else {
        emit!(out, "    ctx->r[{rd}] = 0x{immediate:X}u;");
    }
    true
}

/// the media space's ARMv7 additions: udf, bfc/bfi, ubfx/sbfx, sdiv/udiv
fn media(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    let rd = (op >> 12) & 0xF;
    if op & 0x0FF0_00F0 == 0x07F0_00F0 {
        return Some(undefined(out, scope, a, op));
    }
    if op & 0x0FE0_0070 == 0x07C0_0010 {
        // bfc (rn 15) and bfi, bits lsb to msb of rd
        let (msb, lsb, rn) = ((op >> 16) & 0x1F, (op >> 7) & 0x1F, op & 0xF);
        if msb < lsb || rd == 15 {
            return Some(undefined(out, scope, a, op));
        }
        let mask = (u32::MAX >> (31 - msb)) & (u32::MAX << lsb);
        if rn == 15 {
            emit!(out, "    ctx->r[{rd}] = ctx->r[{rd}] & 0x{:08X}u;", !mask);
        } else {
            emit!(out, "    ctx->r[{rd}] = (ctx->r[{rd}] & 0x{:08X}u) | ((ctx->r[{rn}] << {lsb}) & 0x{mask:08X}u);", !mask);
        }
        return Some(true);
    }
    if op & 0x0FA0_0070 == 0x07A0_0050 {
        // ubfx (bit 22) and sbfx, width bits from lsb of rn
        let (width, lsb) = (((op >> 16) & 0x1F) + 1, (op >> 7) & 0x1F);
        if lsb + width > 32 || rd == 15 {
            return Some(undefined(out, scope, a, op));
        }
        let n = reg(scope, op & 0xF, a + 8);
        if op & (1 << 22) != 0 {
            emit!(out, "    ctx->r[{rd}] = ({n} >> {lsb}) & 0x{:08X}u;", u32::MAX >> (32 - width));
        } else {
            emit!(out, "    ctx->r[{rd}] = (uint32_t)((int32_t)({n} << {}) >> {});", 32 - lsb - width, 32 - width);
        }
        return Some(true);
    }
    if op & 0x0FD0_F0F0 == 0x0710_F010 {
        // sdiv and udiv (bit 21) rd, rn, rm
        let (rd, m, n) = ((op >> 16) & 0xF, reg(scope, (op >> 8) & 0xF, a + 8), reg(scope, op & 0xF, a + 8));
        if rd == 15 {
            return Some(undefined(out, scope, a, op));
        }
        let divide =if op & (1 << 21) != 0 { "s32_udiv" } else { "s32_sdiv" };
        emit!(out, "    ctx->r[{rd}] = {divide}({n}, {m});");
        return Some(true);
    }
    None
}

/// ldc, stc, mcrr and mrrc: VFP's go to vfp, the counter reads are MRRC p15 c14, everything else is Undefined
fn coprocessor_transfer(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    let coprocessor = (op >> 8) & 0xF;
    if matches!(coprocessor, 10 | 11) {
        return None;
    }
    // mrrc p15, opc1, rt, rt2, c14: opc1 0 is CNTPCT, 1 CNTVCT (the same count on Horizon, CNTVOFF being 0)
    let mrrc = op & 0x0FF0_0000 == 0x0C50_0000;
    let (rt, rt2, opc1) = ((op >> 12) & 0xF, (op >> 16) & 0xF, (op >> 4) & 0xF);
    if mrrc && coprocessor == 15 && op & 0xF == 14 && opc1 <= 1 {
        if rt == 15 || rt2 == 15 || rt == rt2 {
            return Some(undefined(out, scope, a, op));
        }
        emit!(out, "    {{ uint64_t t = s32_counter(ctx); ctx->r[{rt}] = (uint32_t)t; ctx->r[{rt2}] = (uint32_t)(t >> 32); }}");
        return Some(true);
    }
    Some(undefined(out, scope, a, op))
}

/// cdp, mcr and mrc: VFP's (and the d16-d31 scalar moves) to vfp8 or vfp, CP15's here, other coprocessors Undefined
fn coprocessor(out: &mut String, scope: &Scope, a: u32, op: u32) -> Option<bool> {
    let coprocessor = (op >> 8) & 0xF;
    let transfer = op & 0x10 != 0;
    match (coprocessor, transfer) {
        (10 | 11, false) => vfp8::data_processing(out, scope, a, op),
        // vmov.32 between a core reg and half a double, d0-d31 (bit 21 the half, bit 7 the bank)
        (11, true) if op & 0x00C0_006F == 0 => {
            let rt = (op >> 12) & 0xF;
            if rt == 15 {
                return Some(undefined(out, scope, a, op));
            }
            let lane =vfp::word(scope, 2 * vfp::dreg((op >> 16) & 0xF, op & (1 << 7) != 0) + ((op >> 21) & 1));
            if op & (1 << 20) != 0 {
                emit!(out, "    ctx->r[{rt}] = {lane};");
            } else {
                emit!(out, "    {lane} = ctx->r[{rt}];");
            }
            Some(true)
        }
        // vdup and the 8/16-bit lane moves are NEON's (W4); the shared lowering would read them as vmov to a single
        // (vmrs and vmsr are coprocessor 10's only)
        (11, true) => Some(neon(out, scope, a, op)),
        (10, true) => None,
        (15, true) => Some(system_register(out, scope, a, op)),
        _ => Some(undefined(out, scope, a, op)),
    }
}

/// mrc and mcr p15 from EL0: the thread id regs, the CP15 barriers, CNTFRQ; any other is Undefined
fn system_register(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    let load = op & (1 << 20) != 0;
    let (opc1, crn, rt, opc2, crm) = ((op >> 21) & 7, (op >> 16) & 0xF, (op >> 12) & 0xF, (op >> 5) & 7, op & 0xF);
    if rt == 15 {
        return undefined(out, scope, a, op);
    }
    match (load, opc1, crn, crm, opc2) {
        // TPIDRURO, the thread's TLS page
        (true, 0, 13, 0, 3) => emit!(out, "    ctx->r[{rt}] = ctx->tls;"),
        // TPIDRURW, per context
        (true, 0, 13, 0, 2) => emit!(out, "    ctx->r[{rt}] = S32(ctx)->tpidrurw;"),
        (false, 0, 13, 0, 2) => emit!(out, "    S32(ctx)->tpidrurw = ctx->r[{rt}];"),
        // CP15DMB, CP15DSB, CP15ISB
        (false, 0, 7, 10, 5) | (false, 0, 7, 10, 4) | (false, 0, 7, 5, 4) => emit!(out, "    S32_FENCE();"),
        // CNTFRQ
        (true, 0, 14, 0, 0) => emit!(out, "    ctx->r[{rt}] = S32_CNTFRQ;"),
        _ => return undefined(out, scope, a, op),
    }
    true
}

/// the cond 0xF space under Switch32: blx and clrex shared, barriers as fences, hints as nothing, FP-ARMv8 to vfp8,
/// NEON to the interpreter (W4), the rest Undefined
pub(super) fn unconditional(out: &mut String, scope: &Scope, a: u32, op: u32) -> bool {
    if op & 0xFE00_0000 == 0xFA00_0000 || op & 0xFFF0_00F0 == 0xF570_0010 {
        return shared_unconditional(out, scope, a, op);
    }
    if op & 0xFFFF_FF00 == 0xF57F_F000 && matches!((op >> 4) & 0xF, 4..=7) {
        // dsb, dmb, isb, sb
        emit!(out, "    S32_FENCE();");
        return true;
    }
    // pld, pldw (imm and reg), pli (imm and reg): no effect on what the code computes
    if op & 0xFD30_F000 == 0xF510_F000 || op & 0xFD70_F000 == 0xF450_F000 {
        return true;
    }
    // NEON data processing and element/structure loads and stores
    if op & 0xFE00_0000 == 0xF200_0000 || op & 0xFF10_0000 == 0xF400_0000 {
        return neon(out, scope, a, op);
    }
    if op & 0xFF00_0E10 == 0xFE00_0A00 {
        if let Some(continues) = vfp8::armv8(out, scope, a, op) {
            return continues;
        }
    }
    undefined(out, scope, a, op)
}
