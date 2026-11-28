//! The PICA shader program on the CPU: the same instruction semantics as the GLSL translation in
//! `pica.rs` (3dbrew `GPU/Shader Instruction Set`; Azahar `shader_interpreter.cpp`), plus the
//! geometry-only EMIT/SETEMIT. Geometry draws run their vertex and geometry programs here (naga has
//! no geometry stage; see `gs.rs`). The control stack (IF/CALL/LOOP frames) and the step bound are
//! the GLSL loop's, so a program behaves the same on both paths.

use super::{UNIFORM_BOOLS, UNIFORM_INTS};

pub type Vec4 = [f32; 4];

/// one shader unit's program and uniforms (`uniforms`: 96 floats, 4 ints as vec4, the bool mask
/// in .x: the GLSL block's layout, `Pica::unit_uniforms`)
pub struct Unit<'a> {
    pub code: &'a [u32],
    pub desc: &'a [u32],
    pub entry: u32,
    pub uniforms: &'a [Vec4],
}

/// what a geometry program's EMIT hands on: the SETEMIT state and the output registers
pub struct Emit<'a> {
    pub vertex_id: usize,
    pub primitive: bool,
    pub winding: bool,
    pub outputs: &'a [Vec4; 16],
}

const MAX_STEPS: u32 = 65536;

#[derive(Clone, Copy, Default)]
struct Frame {
    final_address: i32,
    ret: i32,
    count: i32,
    inc: i32,
    loop_start: i32,
    is_loop: bool,
}

struct State<'a> {
    unit: &'a Unit<'a>,
    v: [Vec4; 16],
    r: [Vec4; 16],
    /// the two output banks (EMIT switches between them, Azahar `output_bank`)
    o: [[Vec4; 16]; 2],
    bank: usize,
    a0: [i32; 2],
    al: i32,
    cond: [bool; 2],
}

fn sm(a: f32, b: f32) -> f32 {
    let p = a * b;
    if p.is_nan() && !a.is_nan() && !b.is_nan() {
        0.0
    } else {
        p
    }
}

fn dot3(a: Vec4, b: Vec4) -> f32 {
    sm(a[0], b[0]) + sm(a[1], b[1]) + sm(a[2], b[2])
}

fn dot4(a: Vec4, b: Vec4) -> f32 {
    dot3(a, b) + sm(a[3], b[3])
}

fn splat(x: f32) -> Vec4 {
    [x; 4]
}

fn map(a: Vec4, b: Vec4, f: impl Fn(f32, f32) -> f32) -> Vec4 {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])]
}

impl State<'_> {
    fn uniform(&self, n: i32) -> Vec4 {
        if (0..96).contains(&n) {
            self.unit.uniforms.get(n as usize).copied().unwrap_or([1.0; 4])
        } else {
            [1.0; 4]
        }
    }

    fn int_uniform(&self, n: u32) -> [i32; 4] {
        let u = self.unit.uniforms.get((UNIFORM_INTS + n) as usize).copied().unwrap_or([0.0; 4]);
        [u[0] as i32, u[1] as i32, u[2] as i32, u[3] as i32]
    }

    fn bool_uniform(&self, n: u32) -> bool {
        let mask = self.unit.uniforms.get(UNIFORM_BOOLS as usize).map_or(0, |u| u[0] as u32);
        (mask >> n) & 1 != 0
    }

    /// a source operand (`pica::source`)
    fn source(&self, reg: u32, idx: u32, desc: u32, negate_bit: u32, select_shift: u32) -> Vec4 {
        let base = if reg < 0x10 {
            self.v[reg as usize]
        } else if reg < 0x20 {
            self.r[(reg - 0x10) as usize]
        } else {
            let offset = match idx {
                1 => self.a0[0],
                2 => self.a0[1],
                3 => self.al,
                _ => 0,
            };
            self.uniform((reg - 0x20) as i32 + offset)
        };
        let field = (desc >> select_shift) & 0xFF;
        let mut out = [0.0; 4];
        for (c, o) in out.iter_mut().enumerate() {
            *o = base[((field >> (6 - 2 * c)) & 3) as usize];
        }
        if desc & (1 << negate_bit) != 0 {
            out = out.map(|x| -x);
        }
        out
    }

    fn store(&mut self, dst: u32, desc: u32, value: Vec4) {
        let target = if dst < 0x10 { &mut self.o[self.bank][dst as usize] } else { &mut self.r[(dst & 0xF) as usize] };
        for (c, t) in target.iter_mut().enumerate() {
            if desc & (1 << (3 - c)) != 0 {
                *t = value[c];
            }
        }
    }

    fn condition(&self, word: u32) -> bool {
        let x = self.cond[0] == ((word >> 25) & 1 != 0);
        let y = self.cond[1] == ((word >> 24) & 1 != 0);
        match (word >> 22) & 3 {
            0 => x || y,
            1 => x && y,
            2 => x,
            _ => y,
        }
    }
}

fn compare(op: u32, a: f32, b: f32) -> bool {
    match op {
        0 => a == b,
        1 => a != b,
        2 => a < b,
        3 => a <= b,
        4 => a > b,
        _ => a >= b,
    }
}

/// runs the program from its entry on `inputs`; EMIT calls `emit`. Returns the output registers
/// (the bank in use at END)
pub fn run(unit: &Unit, inputs: &[Vec4; 16], mut emit: Option<&mut dyn FnMut(Emit)>) -> [Vec4; 16] {
    let mut s = State {
        unit,
        v: *inputs,
        r: [[0.0; 4]; 16],
        o: [[[0.0, 0.0, 0.0, 1.0]; 16]; 2],
        bank: 0,
        a0: [0, 0],
        al: 0,
        cond: [false, false],
    };
    let (mut vertex_id, mut primitive, mut winding) = (0usize, false, false);
    let mut stack: Vec<Frame> = Vec::with_capacity(16);
    let mut pc = unit.entry as i32;
    let desc_of = |i: u32| unit.desc.get(i as usize).copied().unwrap_or(0);
    for _ in 0..MAX_STEPS {
        while let Some(top) = stack.last_mut() {
            if pc != top.final_address {
                break;
            }
            if top.count == 0 {
                pc = top.ret;
                stack.pop();
            } else {
                top.count -= 1;
                s.al += top.inc;
                pc = top.loop_start;
            }
        }
        if pc < 0 || pc as usize >= unit.code.len() {
            break;
        }
        let word = unit.code[pc as usize];
        let next = pc + 1;
        let opcode = word >> 26;
        let push = |stack: &mut Vec<Frame>, f: Frame| {
            if stack.len() < 16 {
                stack.push(f);
            }
        };
        // MAD / MADI
        if opcode >= 0x30 {
            let desc = desc_of(word & 0x1F);
            let idx = (word >> 22) & 3;
            let s1 = s.source((word >> 17) & 0x1F, 0, desc, 4, 5);
            let (s2, s3) = if opcode >= 0x38 {
                (s.source((word >> 10) & 0x7F, idx, desc, 13, 14), s.source((word >> 5) & 0x1F, 0, desc, 22, 23))
            } else {
                (s.source((word >> 12) & 0x1F, 0, desc, 13, 14), s.source((word >> 5) & 0x7F, idx, desc, 22, 23))
            };
            let value = map(map(s1, s2, sm), s3, |a, b| a + b);
            s.store((word >> 24) & 0x1F, desc, value);
            pc = next;
            continue;
        }
        // CMP
        if opcode >> 1 == 0x17 {
            let desc = desc_of(word & 0x7F);
            let s1 = s.source((word >> 12) & 0x7F, (word >> 19) & 3, desc, 4, 5);
            let s2 = s.source((word >> 7) & 0x1F, 0, desc, 13, 14);
            s.cond = [compare((word >> 24) & 7, s1[0], s2[0]), compare((word >> 21) & 7, s1[1], s2[1])];
            pc = next;
            continue;
        }
        let desc = desc_of(word & 0x7F);
        let dst = (word >> 21) & 0x1F;
        let idx = (word >> 19) & 3;
        let inverted = matches!(opcode, 0x18..=0x1B);
        let (s1, s2) = if inverted {
            (s.source((word >> 14) & 0x1F, 0, desc, 4, 5), s.source((word >> 7) & 0x7F, idx, desc, 13, 14))
        } else {
            (s.source((word >> 12) & 0x7F, idx, desc, 4, 5), s.source((word >> 7) & 0x1F, 0, desc, 13, 14))
        };
        let flow_dst = ((word >> 10) & 0xFFF) as i32;
        let num = (word & 0xFF) as i32;
        let bool_id = (word >> 22) & 0xF;
        let value = match opcode {
            0x00 => Some(map(s1, s2, |a, b| a + b)),
            0x01 => Some(splat(dot3(s1, s2))),
            0x02 => Some(splat(dot4(s1, s2))),
            0x03 | 0x18 => Some(splat(dot4([s1[0], s1[1], s1[2], 1.0], s2))),
            0x04 | 0x19 => Some([1.0, s1[1] * s2[1], s1[2], s2[3]]),
            0x05 => Some(splat(s1[0].exp2())),
            0x06 => Some(splat(s1[0].log2())),
            0x07 => {
                s.cond = [s1[0] >= 0.0, s1[3] >= 0.0];
                Some([s1[0].max(0.0), s1[1].clamp(-127.9961, 127.9961), 0.0, s1[3].max(0.0)])
            }
            0x08 => Some(map(s1, s2, sm)),
            0x09 | 0x1A => Some(map(s1, s2, |a, b| (a >= b) as u32 as f32)),
            0x0A | 0x1B => Some(map(s1, s2, |a, b| (a < b) as u32 as f32)),
            0x0B => Some(s1.map(f32::floor)),
            0x0C => Some(map(s1, s2, |a, b| if a > b { a } else { b })),
            0x0D => Some(map(s1, s2, |a, b| if a < b { a } else { b })),
            0x0E => Some(splat(1.0 / s1[0])),
            0x0F => Some(splat(1.0 / s1[0].sqrt())),
            0x13 => Some(s1),
            _ => None,
        };
        if let Some(value) = value {
            s.store(dst, desc, value);
            pc = next;
            continue;
        }
        pc = next;
        match opcode {
            // MOVA
            0x12 => {
                if desc & 8 != 0 {
                    s.a0[0] = (s1[0] as i32).clamp(-128, 127);
                }
                if desc & 4 != 0 {
                    s.a0[1] = (s1[1] as i32).clamp(-128, 127);
                }
            }
            // BREAK / BREAKC: leave the innermost loop
            0x20 | 0x23 => {
                if opcode == 0x20 || s.condition(word) {
                    while let Some(f) = stack.pop() {
                        if f.is_loop {
                            pc = f.ret;
                            break;
                        }
                    }
                }
            }
            0x22 => break,
            // CALL, CALLC, CALLU
            0x24..=0x26 => {
                let taken = match opcode {
                    0x24 => true,
                    0x25 => s.condition(word),
                    _ => s.bool_uniform(bool_id),
                };
                if taken {
                    push(&mut stack, Frame { final_address: flow_dst + num, ret: next, ..Default::default() });
                    pc = flow_dst;
                }
            }
            // IFU, IFC
            0x27 | 0x28 => {
                let taken = if opcode == 0x27 { s.bool_uniform(bool_id) } else { s.condition(word) };
                if taken {
                    push(&mut stack, Frame { final_address: flow_dst, ret: flow_dst + num, ..Default::default() });
                } else {
                    push(&mut stack, Frame { final_address: flow_dst + num, ret: flow_dst + num, ..Default::default() });
                    pc = flow_dst;
                }
            }
            // LOOP
            0x29 => {
                let li = s.int_uniform((word >> 22) & 3);
                s.al = li[1];
                push(
                    &mut stack,
                    Frame { final_address: flow_dst + 1, ret: flow_dst + 1, count: li[0], inc: li[2], loop_start: next, is_loop: true },
                );
            }
            // EMIT: the current bank is a vertex; later writes go to the other bank
            0x2A => {
                if let Some(e) = emit.as_mut() {
                    e(Emit { vertex_id, primitive, winding, outputs: &s.o[s.bank] });
                }
                s.bank ^= 1;
            }
            // SETEMIT vertex_id (24-25), prim_emit (23), winding (22)
            0x2B => {
                vertex_id = ((word >> 24) & 3) as usize;
                primitive = (word >> 23) & 1 != 0;
                winding = (word >> 22) & 1 != 0;
            }
            // JMPC, JMPU
            0x2C => {
                if s.condition(word) {
                    pc = flow_dst;
                }
            }
            0x2D => {
                if s.bool_uniform(bool_id) == (num & 1 == 0) {
                    pc = flow_dst;
                }
            }
            _ => {}
        }
    }
    s.o[s.bank]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a format-1 instruction word: opcode, dst, src1 (7 bits), src2 (5 bits), descriptor index
    pub fn op1(opcode: u32, dst: u32, src1: u32, src2: u32, desc: u32) -> u32 {
        (opcode << 26) | (dst << 21) | (src1 << 12) | (src2 << 7) | desc
    }

    /// the identity descriptor: mask xyzw, swizzles xyzw for all three sources
    pub const IDENTITY: u32 = 0xF | (0x1B << 5) | (0x1B << 14) | (0x1B << 23);

    fn uniforms(f: &[(usize, Vec4)], ints: [[f32; 4]; 4], bools: u32) -> Vec<Vec4> {
        let mut u = vec![[0.0; 4]; 101];
        for &(i, v) in f {
            u[i] = v;
        }
        u[96..100].copy_from_slice(&ints);
        u[100][0] = bools as f32;
        u
    }

    #[test]
    fn arithmetic_matches_the_glsl_semantics() {
        // ADD r0, c0, v0 ; MUL o0, r0, v1 ; DP3 o1, v0, v1 ; END
        let code = [
            op1(0x00, 0x10, 0x20, 0x00, 0),
            op1(0x08, 0x00, 0x10, 0x01, 0),
            op1(0x01, 0x01, 0x00, 0x01, 0),
            0x22 << 26,
        ];
        let u = uniforms(&[(0, [1.0, 2.0, 3.0, 4.0])], [[0.0; 4]; 4], 0);
        let unit = Unit { code: &code, desc: &[IDENTITY], entry: 0, uniforms: &u };
        let mut inputs = [[0.0; 4]; 16];
        inputs[0] = [1.0, 1.0, 1.0, 1.0];
        inputs[1] = [2.0, 0.5, 0.0, f32::INFINITY];
        let o = run(&unit, &inputs, None);
        assert_eq!(o[0][..3], [4.0, 1.5, 0.0]);
        assert_eq!(o[0][3], f32::INFINITY);
        assert_eq!(o[1], [2.5; 4]);
        // 0 * inf is 0 in PICA multiplies
        let zero = [op1(0x08, 0x00, 0x00, 0x01, 0), 0x22 << 26];
        let unit = Unit { code: &zero, desc: &[IDENTITY], entry: 0, uniforms: &u };
        inputs[0] = [0.0; 4];
        assert_eq!(run(&unit, &inputs, None)[0], [0.0; 4]);
    }

    #[test]
    fn a_loop_runs_its_count_plus_one_and_steps_al() {
        // LOOP i0 over [1, 1]: r0 += c[aL]... use ADD r0, r0, v0 four times (i0.x = 3)
        let code = [
            (0x29 << 26) | (1 << 10), // LOOP i0, body ends at 1
            op1(0x00, 0x10, 0x10, 0x00, 0),
            op1(0x13, 0x00, 0x10, 0x00, 0),
            0x22 << 26,
        ];
        let u = uniforms(&[], [[3.0, 0.0, 1.0, 0.0], [0.0; 4], [0.0; 4], [0.0; 4]], 0);
        let unit = Unit { code: &code, desc: &[IDENTITY], entry: 0, uniforms: &u };
        let mut inputs = [[0.0; 4]; 16];
        inputs[0] = [1.0; 4];
        assert_eq!(run(&unit, &inputs, None)[0], [4.0; 4]);
    }

    #[test]
    fn ifu_takes_the_branch_its_bool_names() {
        // IFU b3 -> [1] else [2], then END at 3
        let ifu = (0x27 << 26) | (3 << 22) | (2 << 10) | 1;
        let code = [ifu, op1(0x13, 0x00, 0x00, 0, 0), op1(0x13, 0x00, 0x01, 0, 0), 0x22 << 26];
        let mut inputs = [[0.0; 4]; 16];
        inputs[0] = [1.0; 4];
        inputs[1] = [2.0; 4];
        for (bools, want) in [(1 << 3, 1.0), (0, 2.0)] {
            let u = uniforms(&[], [[0.0; 4]; 4], bools);
            let unit = Unit { code: &code, desc: &[IDENTITY], entry: 0, uniforms: &u };
            assert_eq!(run(&unit, &inputs, None)[0], [want; 4]);
        }
    }

    #[test]
    fn emit_hands_on_vertices_with_the_setemit_state_and_switches_banks() {
        // SETEMIT 0; MOV o0, v0; EMIT; SETEMIT 1; MOV o0, v1; EMIT; SETEMIT 2 prim winding;
        // MOV o0, v2; EMIT; END
        let setemit = |id: u32, prim: u32, wind: u32| (0x2B << 26) | (id << 24) | (prim << 23) | (wind << 22);
        let code = [
            setemit(0, 0, 0),
            op1(0x13, 0x00, 0x00, 0, 0),
            0x2A << 26,
            setemit(1, 0, 0),
            op1(0x13, 0x00, 0x01, 0, 0),
            0x2A << 26,
            setemit(2, 1, 1),
            op1(0x13, 0x00, 0x02, 0, 0),
            0x2A << 26,
            0x22 << 26,
        ];
        let u = uniforms(&[], [[0.0; 4]; 4], 0);
        let unit = Unit { code: &code, desc: &[IDENTITY], entry: 0, uniforms: &u };
        let mut inputs = [[0.0; 4]; 16];
        for (i, input) in inputs.iter_mut().take(3).enumerate() {
            *input = [i as f32 + 1.0; 4];
        }
        let mut seen = Vec::new();
        let mut sink = |e: Emit| seen.push((e.vertex_id, e.primitive, e.winding, e.outputs[0][0]));
        run(&unit, &inputs, Some(&mut sink));
        assert_eq!(seen, [(0, false, false, 1.0), (1, false, false, 2.0), (2, true, true, 3.0)]);
    }
}
