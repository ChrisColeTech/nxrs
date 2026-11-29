//! the ARM decoder: ARMv6-K, the classes the recompiler runs and the ones it leaves to
//! `interpret` (msr/mrs forms, exception returns, user-bank multiples, pair loads, odd
//! coprocessors). Everything this host has no semantics for stops the step with a miss logged
//! — the boot's gap discipline, at instruction grain.

use super::*;

/// one ARM instruction
pub fn step(ctx: &mut Context, mem: &Memory, address: u32, log: &mut dyn MissLog, svc: SvcSink) -> Step {
    let opcode = mem.read32(address);
    let cond = opcode >> 28;
    if std::env::var_os("GOLDEN_TRACE").is_some() {
        eprintln!("arm::step at {address:#x} opcode {opcode:#010x} group {}", opcode >> 25 & 7);
    }
    if cond == 0xF {
        return unconditional(ctx, address, opcode, log);
    }
    if !cond_holds(ctx, cond) {
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    match opcode >> 25 & 7 {
        0 | 1 => special_or_data(ctx, mem, address, opcode, log, svc),
        2 => transfer_word_byte(ctx, mem, address, opcode, log),
        3 => media_or_extend(ctx, mem, address, opcode, log),
        4 => multiple_transfer(ctx, mem, address, opcode, log),
        5 => {
            // B/BL: cond 101L imm24
            let link = opcode >> 24 & 1 != 0;
            let offset = (((opcode & 0x00FF_FFFF) << 8) as i32) >> 6;
            if link {
                ctx.r[14] = address + 4;
            }
            ctx.r[15] = (address as i32 + 8 + offset) as u32;
            Step::Taken
        }
        6 => vfp::step(ctx, mem, address, opcode, log),
        7 => coprocessor_or_svc(ctx, mem, address, opcode, log, svc),
        _ => unreachable!("three bits name every group"),
    }
}

/// the cond = 1111 space (ARM ARM v6 A3.16): BLX(1), PLD, CLREX, CPS, SETEND. The class is bits
/// 27-25 (the cond bits masked off: 3DS-W5 found every form here refused, Sonic's memcpy `PLD`
/// at 0x333540 re-entering the interpreter forever).
fn unconditional(ctx: &mut Context, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    match opcode >> 25 & 7 {
        // BLX(1): 1111 101H imm24 (H = bit 24, the halfword)
        5 => {
            let offset = ((((opcode & 0x00FF_FFFF) << 8) as i32) >> 6) | ((opcode >> 24) as i32 & 1) << 1;
            ctx.r[14] = address + 4;
            ctx.thumb = 1;
            ctx.r[15] = (address as i32 + 8 + offset) as u32;
            Step::Taken
        }
        // PLD: 1111 01I1 U101 Rn 1111 ... (immediate or register offset), a prefetch hint
        2 | 3 if opcode >> 20 & 0xD7 == 0x55 && opcode >> 12 & 0xF == 0xF => {
            ctx.r[15] = address + 4;
            Step::Next
        }
        // CLREX (v6K): 1111 0101 0111 1111 1111 0000 0001 1111, drops the exclusive reservation
        2 if opcode == 0xF57F_F01F => {
            ctx.exclusive = 0;
            ctx.r[15] = address + 4;
            Step::Next
        }
        // CPS (1111 0001 0000 ...) and SETEND (1111 0001 0000 0001 ...): mode and byte-order
        // changes have no meaning on this flat little-endian host
        0 if opcode >> 20 & 0xFF == 0x10 => {
            ctx.r[15] = address + 4;
            Step::Next
        }
        _ => {
            log.miss(address, opcode, "unconditional form this host does not run");
            Step::Unsupported
        }
    }
}

/// the groups that decode below the data-processing ones
fn special_or_data(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog, _svc: SvcSink) -> Step {
    // 3DS-W5b: the multiply/swap/exclusive and extra load/store spaces are bit 25 = 0 only
    // (ARM ARM v6 A3.1); with bit 25 set bits[7:4] are the immediate's, so `BIC r1, r1, #0xFF`
    // (Sonic's GSP queue pop at 0x46DCC8) was taken for a halfword transfer and refused forever
    let immediate = opcode >> 25 & 1 != 0;
    if !immediate && opcode >> 4 & 0xF == 0x9 {
        return exchange_group(ctx, mem, address, opcode, log);
    }
    // the extra load/store forms (halfword, signed byte/halfword, LDRD/STRD) live in this
    // group too: bits[7:4] = 1xx1 below the exchange pattern
    let bits74 = opcode >> 4 & 0xF;
    if !immediate && bits74 & 0b1001 == 0b1001 && bits74 & 0b0110 != 0 {
        return media_or_extend(ctx, mem, address, opcode, log);
    }
    // MRS rd, cpsr: cond 0001 0000 rd 0000 0000 1111 0000
    if opcode >> 20 & 0xFF == 0x10 && opcode >> 4 & 0xFFF == 0x0F0 {
        let rd = (opcode >> 12 & 0xF) as usize;
        let value = (ctx.n as u32) << 31
            | (ctx.z as u32) << 30
            | (ctx.c as u32) << 29
            | (ctx.v as u32) << 28
            | (ctx.q as u32) << 27
            | u32::from(ctx.ge & 0xF) << 16
            | (ctx.thumb as u32) << 5
            | 0x10;
        reg_write(ctx, rd, value);
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // BX / BLX(2): cond 0001 0010 1111 1111 1111 00x1 rm. 3DS-MOON4: the test took bits[5:4]
    // only, which are 11 for BLX, so `blx rm` fell through and ran as nothing at all (Moon's
    // SeqEditor never called its listener when interpreted)
    if opcode >> 20 & 0xFF == 0x12 && opcode >> 8 & 0xFFF == 0xFFF && matches!(opcode >> 4 & 0xF, 0x1 | 0x3) {
        let target = reg_read(ctx, (opcode & 0xF) as usize, address, false);
        if opcode >> 4 & 0x3 == 0x3 {
            ctx.r[14] = address + 4;
        }
        jump_arm(ctx, target);
        return Step::Taken;
    }
    // BKPT: cond 0001 0010 imm12 0111 imm8
    if opcode >> 20 & 0xFF == 0x12 && opcode >> 4 & 0xF == 0x7 {
        log.miss(address, opcode, "bkpt");
        return Step::Unsupported;
    }
    // CLZ: cond 0001 0110 1111 rd 1111 0001 rm
    if opcode >> 20 & 0xFF == 0x16 && opcode >> 16 & 0xF == 0xF && opcode >> 8 & 0xF == 0xF && opcode >> 4 & 0xF == 0x1 {
        let rd = (opcode >> 12 & 0xF) as usize;
        let rm = (opcode & 0xF) as usize;
        reg_write(ctx, rd, ctx.r[rm].leading_zeros());
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // MSR cpsr, register: cond 0001 0R10 mask 1111 0000 0000 rm
    if matches!(opcode >> 20 & 0xFF, 0x12 | 0x16) && opcode >> 12 & 0xF == 0xF && opcode >> 4 & 0xFFF == 0 {
        let value = reg_read(ctx, (opcode & 0xF) as usize, address, false);
        apply_msr(ctx, opcode >> 16 & 0xF, value, log, address, opcode);
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    data_processing(ctx, address, opcode, log)
}

/// multiplies (bit24 clear) and swaps/exclusives (bit24 set): bits[7:4] == 1001
fn exchange_group(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let rd = (opcode >> 12 & 0xF) as usize;
    let rn = (opcode >> 16 & 0xF) as usize;
    let rs = (opcode >> 8 & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;
    let set_flags = opcode >> 20 & 1 != 0;
    if opcode >> 24 & 1 == 0 {
        // the destination register sits at bits[19:16] in every multiply
        let destination = (opcode >> 16 & 0xF) as usize;
        // bits[23:21] name the form: 000 MUL, 001 MLA, 010 UMAAL, 100 UMULL, 101 UMLAL,
        // 110 SMULL, 111 SMLAL
        match opcode >> 21 & 0x7 {
            // MUL/MLA: Rd = Rm*Rs (+ Rn)
            kind @ (0x0 | 0x1) => {
                let product = ctx.r[rm].wrapping_mul(ctx.r[rs]);
                let value = if kind == 0x1 { product.wrapping_add(ctx.r[(opcode >> 12 & 0xF) as usize]) } else { product };
                if destination == 15 {
                    log.miss(address, opcode, "a multiply into pc");
                    return Step::Unsupported;
                }
                ctx.r[destination] = value;
                if set_flags {
                    ctx.n = (value >> 31 != 0) as u8;
                    ctx.z = (value == 0) as u8;
                }
                ctx.r[15] = address + 4;
                Step::Next
            }
            // UMAAL: RdHi:RdLo = Rn*Rm + RdHi + RdLo
            0x2 => {
                let sum = (ctx.r[rm] as u64) * (ctx.r[rs] as u64)
                    + ctx.r[(opcode >> 12 & 0xF) as usize] as u64
                    + ctx.r[destination] as u64;
                ctx.r[(opcode >> 12 & 0xF) as usize] = (sum & 0xFFFF_FFFF) as u32;
                ctx.r[destination] = (sum >> 32) as u32;
                ctx.r[15] = address + 4;
                Step::Next
            }
            // UMULL/UMLAL/SMULL/SMLAL (+S): RdHi:RdLo = Rn*Rm (+ RdHi:RdLo)
            kind @ 0x4..=0x7 => {
                let mut product = if kind & 0b010 == 0 {
                    (ctx.r[rm] as u64) * (ctx.r[rs] as u64)
                } else {
                    ((ctx.r[rm] as i32 as i64) * (ctx.r[rs] as i32 as i64)) as u64
                };
                if kind & 0x1 != 0 {
                    product = product.wrapping_add(ctx.r[(opcode >> 12 & 0xF) as usize] as u64 | (ctx.r[destination] as u64) << 32);
                }
                ctx.r[(opcode >> 12 & 0xF) as usize] = (product & 0xFFFF_FFFF) as u32;
                ctx.r[destination] = (product >> 32) as u32;
                if set_flags {
                    ctx.n = (product >> 63 != 0) as u8;
                    ctx.z = (product == 0) as u8;
                }
                ctx.r[15] = address + 4;
                Step::Next
            }
            _ => {
                log.miss(address, opcode, "a multiply form this host does not run");
                Step::Unsupported
            }
        }
    } else {
        match opcode >> 20 & 0xF {
            // SWP/SWPB
            0x4 => {
                let base = ctx.r[rn];
                let loaded = if opcode >> 22 & 1 != 0 { mem.read8(base) as u32 } else { mem.read32(base) };
                let stored = ctx.r[rm];
                if opcode >> 22 & 1 != 0 {
                    mem.write8(base, stored as u8);
                } else {
                    mem.write32(base, stored);
                }
                ctx.r[rd] = loaded;
                ctx.r[15] = address + 4;
                Step::Next
            }
            // STREX/LDREX and the v6K byte, halfword and double forms
            kind @ 0x8..=0xF => {
                let strex = kind & 1 == 0;
                let pairs = kind & 2 != 0;
                let size = match kind & 3 {
                    0 => 4usize,
                    2 => 1,
                    3 => 2,
                    _ => 8,
                };
                let at = ctx.r[rn];
                if strex {
                    let pass = ctx.exclusive != 0 && ctx.exclusive_address == at;
                    if pass {
                        match size {
                            1 => mem.write8(at, ctx.r[rm] as u8),
                            2 => mem.write16(at, ctx.r[rm] as u16),
                            4 => mem.write32(at, ctx.r[rm]),
                            _ => {
                                mem.write32(at, ctx.r[rm]);
                                mem.write32(at.wrapping_add(4), ctx.r[(rm + 1) & 0xF]);
                            }
                        }
                    }
                    ctx.exclusive = 0;
                    ctx.r[rd] = !pass as u32;
                } else {
                    let value = match size {
                        1 => mem.read8(at) as u32,
                        2 => mem.read16(at) as u32,
                        4 => mem.read32(at),
                        _ => {
                            let low = mem.read32(at);
                            ctx.r[(rd + 1) & 0xF] = mem.read32(at.wrapping_add(4));
                            low
                        }
                    };
                    ctx.exclusive = 1;
                    ctx.exclusive_address = at;
                    ctx.r[rd] = value;
                }
                let _ = pairs;
                ctx.r[15] = address + 4;
                Step::Next
            }
            _ => {
                log.miss(address, opcode, "an exchange form this host does not run");
                Step::Unsupported
            }
        }
    }
}

/// data processing, immediate and register-shifted operands
fn data_processing(ctx: &mut Context, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let opcode_name = opcode >> 21 & 0xF;
    let set_flags = opcode >> 20 & 1 != 0;
    let rd = (opcode >> 12 & 0xF) as usize;
    let rn = (opcode >> 16 & 0xF) as usize;
    let immediate = opcode >> 25 & 1 != 0;
    let carry_in = ctx.c != 0;

    // the operand, shifted, with its carry out
    let (operand, carry_out) = if immediate {
        let rotate = (opcode >> 8 & 0xF) * 2;
        shift_value(opcode & 0xFF, &Shift { kind: ShiftKind::Ror, amount: rotate, by_register: false }, carry_in, rotate)
    } else {
        let rm = (opcode & 0xF) as usize;
        let value = reg_read(ctx, rm, address, false);
        if rm == 15 && opcode >> 4 & 1 != 0 {
            log.miss(address, opcode, "a register-controlled shift reading r15");
            return Step::Unsupported;
        }
        let shift = if opcode >> 4 & 1 != 0 {
            let amount = reg_read(ctx, (opcode >> 8 & 0xF) as usize, address, false) & 0xFF;
            match opcode >> 5 & 3 {
                0 => Shift { kind: ShiftKind::Lsl, amount, by_register: true },
                1 => Shift { kind: ShiftKind::Lsr, amount, by_register: true },
                2 => Shift { kind: ShiftKind::Asr, amount, by_register: true },
                _ => Shift { kind: ShiftKind::Ror, amount, by_register: true },
            }
        } else {
            let amount = opcode >> 7 & 0x1F;
            // 3DS-W5b: LSR #0 and ASR #0 encode a shift by 32 (ARM ARM A5.1.7/A5.1.9); this
            // took them for 1, and Sonic's CRILAYLA bit reader (`lsr rX, rY, #32` forms)
            // decompressed garbage whenever a slice resumed in the interpreter
            let wide = if amount == 0 { 32 } else { amount };
            match opcode >> 5 & 3 {
                0 => Shift { kind: ShiftKind::Lsl, amount, by_register: false },
                1 => Shift { kind: ShiftKind::Lsr, amount: wide, by_register: false },
                2 => Shift { kind: ShiftKind::Asr, amount: wide, by_register: false },
                _ if amount == 0 => Shift { kind: ShiftKind::Rrx, amount: 0, by_register: false },
                _ => Shift { kind: ShiftKind::Ror, amount, by_register: false },
            }
        };
        shift_value(value, &shift, carry_in, shift_amount(&shift, value))
    };

    // a flagged write to pc is an exception return, the host has no spsr
    if set_flags && rd == 15 && opcode_name < 0x8 {
        log.miss(address, opcode, "an exception return");
        return Step::Unsupported;
    }

    let first = reg_read(ctx, rn, address, false);
    let result;
    match opcode_name {
        0x0 | 0x8 => {
            // AND, TST
            result = first & operand;
            if set_flags || opcode_name == 0x8 {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
        0x1 | 0x9 => {
            // EOR, TEQ
            result = first ^ operand;
            if set_flags || opcode_name == 0x9 {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
        0x2 => {
            let (value, carry, overflow) = sub_flags(first, operand, false);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0x3 => {
            let (value, carry, overflow) = sub_flags(operand, first, false);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0x4 => {
            let (value, carry, overflow) = add_flags(first, operand, false);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0x5 => {
            let (value, carry, overflow) = add_flags(first, operand, carry_in);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0x6 => {
            let (value, carry, overflow) = sub_flags(first, operand, !carry_in);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0x7 => {
            let (value, carry, overflow) = sub_flags(operand, first, !carry_in);
            result = value;
            if set_flags {
                ctx.n = (value >> 31 != 0) as u8;
                ctx.z = (value == 0) as u8;
                ctx.c = carry as u8;
                ctx.v = overflow as u8;
            }
        }
        0xA => {
            // CMP
            let (value, carry, overflow) = sub_flags(first, operand, false);
            ctx.n = (value >> 31 != 0) as u8;
            ctx.z = (value == 0) as u8;
            ctx.c = carry as u8;
            ctx.v = overflow as u8;
            ctx.r[15] = address + 4;
            return Step::Next;
        }
        0xB => {
            // CMN
            let (value, carry, overflow) = add_flags(first, operand, false);
            ctx.n = (value >> 31 != 0) as u8;
            ctx.z = (value == 0) as u8;
            ctx.c = carry as u8;
            ctx.v = overflow as u8;
            ctx.r[15] = address + 4;
            return Step::Next;
        }
        0xC => {
            result = first | operand;
            if set_flags {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
        0xD => {
            result = operand;
            if set_flags {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
        0xE => {
            result = first & !operand;
            if set_flags {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
        _ => {
            result = !operand;
            if set_flags {
                ctx.n = (result >> 31 != 0) as u8;
                ctx.z = (result == 0) as u8;
                ctx.c = carry_out as u8;
            }
        }
    }
    if matches!(opcode_name, 0x8 | 0x9) {
        // 3DS-W5b: TST and TEQ only set flags; they wrote their result into Rd (encoded 0000),
        // so `teq r7, #1` at Sonic's 0x27EE00 set r0 = 1 whenever a slice resumed mid-block in
        // the interpreter, and the CGFX setup loop then walked from address 1 to its table end
        // (85M faulting reads, stores through garbage pointers)
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    if rd == 15 {
        // a plain write to pc stays in ARM state, word aligned
        ctx.r[15] = result & !3;
        Step::Taken
    } else {
        ctx.r[rd] = result;
        ctx.r[15] = address + 4;
        Step::Next
    }
}

/// MSR: the fields this flat host has are the flags and the state bit; control fields drop with
/// one logged line (the codegen leaves every msr to this interpreter, so the two sides match)
fn apply_msr(ctx: &mut Context, mask: u32, value: u32, log: &mut dyn MissLog, address: u32, opcode: u32) {
    if mask & 0b1000 != 0 {
        ctx.n = (value >> 31 & 1) as u8;
        ctx.z = (value >> 30 & 1) as u8;
        ctx.c = (value >> 29 & 1) as u8;
        ctx.v = (value >> 28 & 1) as u8;
        ctx.q = (value >> 27 & 1) as u8;
    }
    if mask & 0b0100 != 0 {
        ctx.ge = (value >> 16 & 0xF) as u8;
    }
    if mask & 0b0010 != 0 || mask & 0b0001 != 0 {
        ctx.thumb = (value >> 5 & 1) as u8;
    }
    if mask & 0b0011 != 0 {
        // control fields (mode, interrupt masks, endianness) have no meaning on this host; a
        // thumb flip is the one control bit that does, handled above
        log.miss(address, opcode, "msr control fields (mode/interrupts) dropped");
    }
}

/// LDR/STR word and byte, immediate offset (the group-2 form: bits[27:25] = 010), pc-relative
/// literal loads included
fn transfer_word_byte(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let pre_index = opcode >> 24 & 1 != 0;
    let up = opcode >> 23 & 1 != 0;
    let byte = opcode >> 22 & 1 != 0;
    let writeback = opcode >> 21 & 1 != 0;
    let load = opcode >> 20 & 1 != 0;
    let rn = (opcode >> 16 & 0xF) as usize;
    let rd = (opcode >> 12 & 0xF) as usize;
    let offset = opcode & 0xFFF;
    let delta = if up { offset as i32 } else { -(offset as i32) };
    let base = reg_read(ctx, rn, address, false);
    let offset_address = (base as i32).wrapping_add(delta) as u32;
    let target = if pre_index { offset_address } else { base };

    if load {
        if rd == 15 {
            if byte {
                log.miss(address, opcode, "a byte load into pc");
                return Step::Unsupported;
            }
            // 3DS-W5b: `ldr pc, [sp], #4` (a one-register pop) and `ldr pc, [rn, rm, lsl #2]`
            // (a jump table) were refused; ARMv5+ interworking on bit 0
            let value = mem.read32(target);
            if writeback || !pre_index {
                ctx.r[rn] = offset_address;
            }
            jump_arm(ctx, value);
            return Step::Taken;
        }
        ctx.r[rd] = if byte { mem.read8(target) as u32 } else { mem.read32(target) };
    } else if byte {
        mem.write8(target, ctx.r[rd] as u8);
    } else {
        mem.write32(target, ctx.r[rd]);
    }
    if writeback || !pre_index {
        ctx.r[rn] = offset_address;
    }
    ctx.r[15] = address + 4;
    Step::Next
}

/// LDR/STR word and byte with a register offset (group 3, bits[7:4] == 0000), the shifted
/// register form included
fn register_transfer_word_byte(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let pre_index = opcode >> 24 & 1 != 0;
    let up = opcode >> 23 & 1 != 0;
    let byte = opcode >> 22 & 1 != 0;
    let writeback = opcode >> 21 & 1 != 0;
    let load = opcode >> 20 & 1 != 0;
    let rn = (opcode >> 16 & 0xF) as usize;
    let rd = (opcode >> 12 & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;
    let value = reg_read(ctx, rm, address, false);
    let amount = opcode >> 7 & 0x1F;
    // LSR #0 / ASR #0 encode 32 (as in data processing)
    let wide = if amount == 0 { 32 } else { amount };
    let shift = match opcode >> 5 & 3 {
        0 => Shift { kind: ShiftKind::Lsl, amount, by_register: false },
        1 => Shift { kind: ShiftKind::Lsr, amount: wide, by_register: false },
        2 => Shift { kind: ShiftKind::Asr, amount: wide, by_register: false },
        _ if amount == 0 => Shift { kind: ShiftKind::Rrx, amount: 0, by_register: false },
        _ => Shift { kind: ShiftKind::Ror, amount, by_register: false },
    };
    let offset = shift_value(value, &shift, ctx.c != 0, shift_amount(&shift, value)).0;
    let delta = if up { offset as i32 } else { -(offset as i32) };
    let base = reg_read(ctx, rn, address, false);
    let offset_address = (base as i32).wrapping_add(delta) as u32;
    let target = if pre_index { offset_address } else { base };

    if load {
        if rd == 15 {
            if byte {
                log.miss(address, opcode, "a byte load into pc");
                return Step::Unsupported;
            }
            // 3DS-W5b: `ldr pc, [sp], #4` (a one-register pop) and `ldr pc, [rn, rm, lsl #2]`
            // (a jump table) were refused; ARMv5+ interworking on bit 0
            let value = mem.read32(target);
            if writeback || !pre_index {
                ctx.r[rn] = offset_address;
            }
            jump_arm(ctx, value);
            return Step::Taken;
        }
        ctx.r[rd] = if byte { mem.read8(target) as u32 } else { mem.read32(target) };
    } else if byte {
        mem.write8(target, ctx.r[rd] as u8);
    } else {
        mem.write32(target, ctx.r[rd]);
    }
    if writeback || !pre_index {
        ctx.r[rn] = offset_address;
    }
    ctx.r[15] = address + 4;
    Step::Next
}

/// the halfword transfers, the pair transfers, the extends, and the register-offset word/byte
/// single transfer (group 3 holds all of them: bits[7:4] names the form)
fn media_or_extend(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let bits74 = opcode >> 4 & 0xF;
    // LDRD/STRD: the group-0 space, bit20 clear, bits[7:4] 1101 (load) or 1111 (store)
    if opcode >> 25 & 0x7 != 3 && opcode >> 20 & 1 == 0 && matches!(bits74, 0xD | 0xF) {
        return pair_transfer(ctx, mem, address, opcode, log);
    }
    // the register-offset word/byte transfer: group 3 with bit 4 clear, any shift (3DS-W5b: the
    // gate was bits[7:4] == 0000, so an odd LSL amount or an LSR/ASR/ROR offset was refused)
    if opcode >> 25 & 0x7 == 3 && opcode >> 4 & 1 == 0 {
        return register_transfer_word_byte(ctx, mem, address, opcode, log);
    }
    // halfword / signed byte transfers: the group-0/1 space, bits[7:4] = 1SH1 with SH naming the
    // form (group 3 reuses those bit patterns for media instructions below)
    if opcode >> 25 & 0x7 != 3 && bits74 & 0b1001 == 0b1001 && bits74 & 0b0110 != 0 {
        let signed_byte = (bits74 >> 1) & 3 == 0b10;
        let signed_half = (bits74 >> 1) & 3 == 0b11;
        let pre_index = opcode >> 24 & 1 != 0;
        let up = opcode >> 23 & 1 != 0;
        let writeback = opcode >> 21 & 1 != 0;
        let load = opcode >> 20 & 1 != 0;
        let rn = (opcode >> 16 & 0xF) as usize;
        let rd = (opcode >> 12 & 0xF) as usize;
        let offset = if opcode >> 22 & 1 != 0 {
            (opcode >> 8 & 0xF) << 4 | opcode & 0xF
        } else {
            reg_read(ctx, (opcode & 0xF) as usize, address, false)
        };
        let delta = if up { offset as i32 } else { -(offset as i32) };
        let base = reg_read(ctx, rn, address, false);
        let offset_address = (base as i32).wrapping_add(delta) as u32;
        let target = if pre_index { offset_address } else { base };
        if load {
            ctx.r[rd] = if signed_byte {
                mem.read8(target) as i8 as i32 as u32
            } else if signed_half {
                mem.read16(target) as i16 as i32 as u32
            } else {
                mem.read16(target) as u32
            };
        } else {
            mem.write16(target, ctx.r[rd] as u16);
        }
        if writeback || !pre_index {
            ctx.r[rn] = offset_address;
        }
        ctx.r[15] = address + 4;
        return Step::Next;
    }

    let rd = (opcode >> 12 & 0xF) as usize;
    // the extends: 0x6A/0x6B/0x6E, 1111 in bits[15:12], bits[7:4] == 0111, rotate in bits[11:8]
    if matches!(opcode >> 20 & 0xFF, 0x6A | 0x6B | 0x6E) && opcode >> 16 & 0xF == 0xF && bits74 == 0x7 {
        let rm = (opcode & 0xF) as usize;
        let value = ctx.r[rm].rotate_right((opcode >> 10 & 0x3) * 8);
        ctx.r[rd] = match opcode >> 20 & 0xF {
            0xA => value as u8 as i8 as i32 as u32,
            0xB => value as u16 as i16 as i32 as u32,
            _ => value & 0xFF,
        };
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // UXTH: 0x6F, 1111 in bits[15:12], rotate not 1111 (that pattern is REVSH)
    if opcode >> 20 & 0xFF == 0x6F && opcode >> 16 & 0xF == 0xF && bits74 == 0x7 && opcode >> 8 & 0xF != 0xF {
        let rm = (opcode & 0xF) as usize;
        ctx.r[rd] = ctx.r[rm].rotate_right((opcode >> 10 & 0x3) * 8) & 0xFFFF;
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // REV / REV16 / REVSH: bits[11:8] == 1111, bits[7:4] names the form; REVSH is the 0x6F
    // family, REV/REV16 the 0x6B family
    if matches!(opcode >> 20 & 0xFF, 0x6B | 0x6F) && opcode >> 16 & 0xF == 0xF && opcode >> 8 & 0xF == 0xF {
        let rm = (opcode & 0xF) as usize;
        let value = ctx.r[rm];
        let revsh = opcode >> 20 & 0xF == 0xF;
        ctx.r[rd] = if revsh {
            (value as u16).swap_bytes() as i16 as i32 as u32
        } else if bits74 == 0x3 {
            value.swap_bytes()
        } else {
            ((value & 0x00FF_00FF) << 8) | ((value >> 8) & 0x00FF_00FF)
        };
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // ARMv6 parallel add/subtract (SADD8, UQSUB8, SHASX, ...): 0110 0 op1 Rn Rd 1111 op2 1 Rm
    if matches!(opcode >> 20 & 0xFF, 0x61 | 0x62 | 0x63 | 0x65 | 0x66 | 0x67)
        && opcode >> 8 & 0xF == 0xF
        && bits74 & 1 == 1
        && matches!(bits74 >> 1, 0 | 1 | 2 | 3 | 4 | 7)
    {
        let rn = (opcode >> 16 & 0xF) as usize;
        let rm = (opcode & 0xF) as usize;
        let (value, ge) = parallel_add_sub(opcode >> 20 & 7, bits74 >> 1, ctx.r[rn], ctx.r[rm]);
        ctx.r[rd] = value;
        if let Some(ge) = ge {
            ctx.ge = ge;
        }
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    // SEL: 0x68, 1111 in bits[11:8], bits[7:4] 1011: bytes from Rn where GE[i], else Rm
    if opcode >> 20 & 0xFF == 0x68 && opcode >> 8 & 0xF == 0xF && bits74 == 0xB {
        let (a, b) = (ctx.r[(opcode >> 16 & 0xF) as usize], ctx.r[(opcode & 0xF) as usize]);
        let mask = (0..4).filter(|i| ctx.ge >> i & 1 != 0).fold(0u32, |m, i| m | 0xFF << (8 * i));
        ctx.r[rd] = (a & mask) | (b & !mask);
        ctx.r[15] = address + 4;
        return Step::Next;
    }
    log.miss(address, opcode, "a media/extend form this host does not run");
    Step::Unsupported
}

/// the ARMv6 parallel add/subtract family (ARM ARM A5.4.1): `prefix` 1 S, 2 Q, 3 SH, 5 U, 6 UQ,
/// 7 UH; `op` 0 ADD16, 1 ASX, 2 SAX, 3 SUB16, 4 ADD8, 7 SUB8. Returns the result and, for the
/// S/U forms, the new GE bits.
pub fn parallel_add_sub(prefix: u32, op: u32, a: u32, b: u32) -> (u32, Option<u8>) {
    let signed = prefix < 4;
    let (bits, lanes) = if op >= 4 { (8u32, 4u32) } else { (16, 2) };
    let mask = (1u64 << bits) as u32 - 1;
    let lane = |v: u32, i: u32| -> i64 {
        let raw = (v >> (bits * i)) & mask;
        if signed {
            ((raw << (32 - bits)) as i32 >> (32 - bits)) as i64
        } else {
            raw as i64
        }
    };
    let mut result = 0u32;
    let mut ge = 0u8;
    for i in 0..lanes {
        // ASX: low lane subtracts b's high lane, high lane adds b's low lane; SAX the reverse
        let (other, add) = match op {
            0 | 4 => (i, true),
            3 | 7 => (i, false),
            1 => (1 - i, i == 1),
            _ => (1 - i, i == 0),
        };
        let (x, y) = (lane(a, i), lane(b, other));
        let sum = if add { x + y } else { x - y };
        let value = match prefix {
            2 => sum.clamp(-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
            6 => sum.clamp(0, (1 << bits) - 1),
            3 | 7 => sum >> 1,
            _ => sum,
        };
        let set = match prefix {
            1 => sum >= 0,
            5 => if add { sum >= 1 << bits } else { sum >= 0 },
            _ => false,
        };
        if set {
            ge |= if bits == 8 { 1 << i } else { 0b11 << (2 * i) };
        }
        result |= ((value as u32) & mask) << (bits * i);
    }
    (result, matches!(prefix, 1 | 5).then_some(ge))
}

/// LDRD/STRD: two registers, one address
fn pair_transfer(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let pre_index = opcode >> 24 & 1 != 0;
    let up = opcode >> 23 & 1 != 0;
    let writeback = opcode >> 21 & 1 != 0;
    let load = opcode >> 4 & 0xF == 0xD;
    let rn = (opcode >> 16 & 0xF) as usize;
    let rd = (opcode >> 12 & 0xF) as usize;
    let offset = opcode & 0xF | ((opcode >> 8 & 0xF) << 4);
    let delta = if up { offset as i32 } else { -(offset as i32) };
    let base = reg_read(ctx, rn, address, false);
    let offset_address = (base as i32).wrapping_add(delta) as u32;
    let target = if pre_index { offset_address } else { base };
    if load {
        if rd & 1 != 0 || rd >= 14 {
            log.miss(address, opcode, "a pair load into a register this host refuses");
            return Step::Unsupported;
        }
        ctx.r[rd] = mem.read32(target);
        ctx.r[rd + 1] = mem.read32(target.wrapping_add(4));
    } else {
        if rd & 1 != 0 {
            log.miss(address, opcode, "a pair store from an odd register");
            return Step::Unsupported;
        }
        mem.write32(target, ctx.r[rd]);
        mem.write32(target.wrapping_add(4), ctx.r[rd + 1]);
    }
    if writeback || !pre_index {
        ctx.r[rn] = offset_address;
    }
    ctx.r[15] = address + 4;
    Step::Next
}

/// LDM/STM
fn multiple_transfer(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog) -> Step {
    let load = opcode >> 20 & 1 != 0;
    let rn = (opcode >> 16 & 0xF) as usize;
    if opcode >> 22 & 1 != 0 {
        log.miss(address, opcode, "a user-bank multiple transfer");
        return Step::Unsupported;
    }
    if rn == 15 {
        log.miss(address, opcode, "a multiple transfer based on pc");
        return Step::Unsupported;
    }
    let pre_index = opcode >> 24 & 1 != 0;
    let up = opcode >> 23 & 1 != 0;
    let writeback = opcode >> 21 & 1 != 0;
    let list = opcode & 0xFFFF;
    let count = list.count_ones();
    if count == 0 {
        log.miss(address, opcode, "an empty register list");
        return Step::Unsupported;
    }
    let base = ctx.r[rn];
    let mut at = if up { base + if pre_index { 4 } else { 0 } } else { base - 4 * count };
    let mut loaded_pc = false;
    for register in 0..16usize {
        if list >> register & 1 == 0 {
            continue;
        }
        if load {
            if register == 15 {
                // ARMv5T+ LoadWritePC interworks on bit 0 (ARM ARM A2.3.1): an ARM function's
                // `pop {.., pc}` returning to Thumb code continues in Thumb (3DS-MOON: Moon's
                // init-array loop, Thumb at 0x100f00, resumed in ARM 2 bytes early and re-ran its
                // `blx r0` with the callee's result forever)
                jump_arm(ctx, mem.read32(at));
                loaded_pc = true;
            } else {
                ctx.r[register] = mem.read32(at);
            }
        } else {
            mem.write32(at, ctx.r[register]);
        }
        at += 4;
    }
    if writeback || !up {
        ctx.r[rn] = if up { base + 4 * count } else { base - 4 * count };
    }
    if loaded_pc {
        Step::Taken
    } else {
        ctx.r[15] = address + 4;
        Step::Next
    }
}

/// the svc, then MCR/MRC (cp15 answered: the TLS register, the barrier/cache sites, id reads)
fn coprocessor_or_svc(ctx: &mut Context, mem: &Memory, address: u32, opcode: u32, log: &mut dyn MissLog, svc: SvcSink) -> Step {
    // SVC: cond 1110 1111 imm24
    if opcode >> 24 & 0xF == 0xF {
        let number = opcode & 0x00FF_FFFF;
        ctx.r[15] = address + 4;
        svc(ctx, number);
        return Step::Svc(number);
    }
    let coproc = opcode >> 8 & 0xF;
    let load = opcode >> 20 & 1 != 0;
    let rd = (opcode >> 12 & 0xF) as usize;
    let crn = opcode >> 16 & 0xF;
    let crm = opcode & 0xF;
    let opc1 = opcode >> 21 & 0x7;
    let opc2 = opcode >> 5 & 0x7;
    if opcode >> 4 & 1 == 0 {
        if super::vfp::owns(opcode) {
            return super::vfp::data_processing(ctx, address, opcode, log);
        }
        log.miss(address, opcode, "a coprocessor data op");
        return Step::Unsupported;
    }
    if super::vfp::owns(opcode) {
        return super::vfp::register_transfer(ctx, mem, address, opcode, log);
    }
    if coproc == 15 {
        if load && opc1 == 0 && crn == 13 && opc2 == 3 && crm == 0 {
            // mrc p15, 0, rd, c13, c0, 3: the thread's TLS address
            ctx.r[rd] = ctx.tls;
            ctx.r[15] = address + 4;
            return Step::Next;
        }
        if !load && matches!(crn, 7 | 8 | 10) {
            // cache and TLB maintenance and barriers: nothing diverges on this host
            ctx.r[15] = address + 4;
            return Step::Next;
        }
        if load && crn == 0 && crm == 0 {
            ctx.r[rd] = 0;
            ctx.r[15] = address + 4;
            return Step::Next;
        }
        log.miss(address, opcode, "a cp15 form this host does not answer");
        return Step::Unsupported;
    }
    let _ = (load, opc1, opc2);
    log.miss(address, opcode, "a coprocessor this host does not have");
    Step::Unsupported
}

#[cfg(test)]
mod tests {
    use super::parallel_add_sub;
    use super::{unconditional, Step};
    use crate::interp::NoLog;

    #[test]
    fn the_unconditional_space_runs_pld_clrex_cps_setend_and_blx() {
        let mut ctx = crate::interp::tests::boxed_context();
        let mut log = NoLog;
        // Sonic's memcpy at 0x333540: pld [r1, #0x40] (refused before 3DS-W5: the cond bits
        // were not masked off the class)
        for pld in [0xF5D1_F040u32, 0xF551_F000, 0xF7D1_F002] {
            assert_eq!(unconditional(&mut ctx, 0x0033_3540, pld, &mut log), Step::Next, "{pld:#x}");
            assert_eq!(ctx.r[15], 0x0033_3544);
        }
        ctx.exclusive = 1;
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xF57F_F01F, &mut log), Step::Next);
        assert_eq!(ctx.exclusive, 0, "CLREX drops the reservation");
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xF101_0200, &mut log), Step::Next, "SETEND BE");
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xF10C_0080, &mut log), Step::Next, "CPSID i");
        // BLX(1) to a Thumb target: imm24 = 2 (8 bytes), H = 1 (+2): 0x1000 + 8 + 8 + 2
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xFB00_0002, &mut log), Step::Taken);
        assert_eq!((ctx.r[15], ctx.r[14], ctx.thumb), (0x1012, 0x1004, 1));
        // backwards: imm24 = -4 (-16 bytes), H = 0
        ctx.thumb = 0;
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xFAFF_FFFC, &mut log), Step::Taken);
        assert_eq!(ctx.r[15], 0x0FF8);
        // RFE/SRS stay misses
        assert_eq!(unconditional(&mut ctx, 0x1000, 0xF8BD_0A00, &mut log), Step::Unsupported);
    }

    #[test]
    fn uqsub8_finds_the_zero_bytes_strcmp_looks_for() {
        // Sonic's strcmp at 0x323BC0: uqsub8 r12, lr (0x01010101), r2
        assert_eq!(parallel_add_sub(6, 7, 0x0101_0101, 0x0200_0180), (0x0001_0000, None));
        assert_eq!(parallel_add_sub(6, 7, 0x0101_0101, 0x6F67_2E46), (0, None));
    }

    #[test]
    fn the_ge_forms_and_the_halving_and_exchange_forms() {
        // UADD8: carry out of lane 3 sets GE[3]
        assert_eq!(parallel_add_sub(5, 4, 0xFF00_0001, 0x0100_0001), (0x0000_0002, Some(0b1000)));
        // SSUB16: low 5 - 3 = 2 (GE[1:0]), high 1 - 2 = -1
        assert_eq!(parallel_add_sub(1, 3, 0x0001_0005, 0x0002_0003), (0xFFFF_0002, Some(0b0011)));
        // QADD8 saturates, UHADD16 halves
        assert_eq!(parallel_add_sub(2, 4, 0x0000_007F, 0x0000_0001), (0x0000_007F, None));
        assert_eq!(parallel_add_sub(7, 0, 0x0003_FFFF, 0x0001_0001), (0x0002_8000, None));
        // SASX (signed exchange): low = a.lo - b.hi, high = a.hi + b.lo
        assert_eq!(parallel_add_sub(1, 1, 0x0010_0020, 0x0005_0003).0, 0x0013_001B);
    }
}
