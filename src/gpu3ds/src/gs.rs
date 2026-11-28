//! The geometry stage on the CPU (Azahar `geometry_pipeline.cpp`, `shader_unit.cpp`,
//! `primitive_assembly.cpp`). naga, the in-process GLSL -> SPIR-V compiler, has no geometry stage
//! and neither has the web target (docs/35 §4.4), so a draw with `0x229` use_gs runs its vertex
//! program and its geometry program in `shader::interp` and draws what the geometry program emits
//! through a pass-through vertex program (`passthrough_key`) on the ordinary vertex path.
//!
//! The vertex program's outputs (compacted by its output mask, `0x24A` + 1 of them) feed the
//! geometry unit in one of three modes (`0x252` bits 0-7):
//! - point: into the geometry program's input registers (`0x289` + 1 attributes, mapped by
//!   `0x28B/0x28C`), one invocation each time they fill;
//! - variable primitive: an index-stream value is the vertex count (written to c0), then the first
//!   `0x254` + 1 vertices' outputs and the rest's first output go to c1 onwards, one invocation per
//!   batch;
//! - fixed primitive: `fixed vertex count` vertices' outputs go to the float uniforms from
//!   `start_index`, one invocation each time they fill.
//!
//! EMIT copies the output registers named by the geometry output mask into vertex slot `vertex_id`;
//! with `prim_emit` the three slots go to the primitive assembler (winding swaps the triangle's
//! first two vertices). After each invocation the bool uniform b15 is set.

use crate::shader::interp::{self, Emit, Unit, Vec4};
use crate::shader::pica::VsKey;
use crate::shader::UNIFORM_BOOLS;

pub const MODE_POINT: u32 = 0;
pub const MODE_VARIABLE: u32 = 1;
pub const MODE_FIXED: u32 = 2;

/// the geometry unit's set-up for one draw
#[derive(Clone, Debug)]
pub struct Setup {
    pub mode: u32,
    /// vertex program outputs per vertex (`0x24A` + 1)
    pub vs_outputs: usize,
    /// geometry program input attributes (`0x289` bits 0-3, + 1)
    pub gs_inputs: usize,
    /// attribute -> input register, 4 bits each (`0x28B/0x28C`)
    pub input_map: u64,
    pub fixed_vertices: usize,
    pub start: usize,
    pub main_vertices: usize,
    pub code: Vec<u32>,
    pub desc: Vec<u32>,
    pub entry: u32,
    pub output_mask: u32,
    /// the geometry unit's uniforms (the `Unit` layout); float uniforms take the buffered vertices
    pub uniforms: Vec<Vec4>,
}

/// what one geometry draw did (for the notes)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub invocations: u32,
    pub emitted: u32,
    pub triangles: u32,
}

/// the primitive assembler over emitted vertices (`PrimitiveAssembler::SubmitVertex`)
struct Assembler {
    topology: u32,
    buffer: [Vec<Vec4>; 2],
    index: usize,
    strip_ready: bool,
    winding: bool,
    out: Vec<Vec<Vec4>>,
}

impl Assembler {
    fn submit(&mut self, v: Vec<Vec4>) {
        match self.topology {
            1 | 2 => {
                if self.strip_ready {
                    self.out.push(self.buffer[0].clone());
                    self.out.push(self.buffer[1].clone());
                    self.out.push(v.clone());
                }
                self.buffer[self.index] = v;
                self.strip_ready |= self.index == 1;
                self.index = if self.topology == 1 { 1 - self.index } else { 1 };
            }
            _ => {
                if self.index < 2 {
                    self.buffer[self.index] = v;
                    self.index += 1;
                } else {
                    self.index = 0;
                    let (a, b) = if self.topology == 3 && self.winding { (1, 0) } else { (0, 1) };
                    self.winding = false;
                    self.out.push(self.buffer[a].clone());
                    self.out.push(self.buffer[b].clone());
                    self.out.push(v);
                }
            }
        }
    }
}

/// the vertex program's outputs compacted by its output mask (`WriteOutput`)
fn compact(outputs: &[Vec4; 16], mask: u32) -> Vec<Vec4> {
    (0..16).filter(|r| mask & (1 << r) != 0).map(|r| outputs[r]).collect()
}

/// runs the draw: `inputs` per vertex in index order, `indices` the index stream (variable mode
/// reads its counts there). Returns the assembled triangles' vertices, each the geometry outputs
/// compacted into registers 0.. of 16, and what happened
pub fn run(vs: &Unit, vs_output_mask: u32, gs: &mut Setup, inputs: &[[Vec4; 16]], indices: &[u32], topology: u32) -> (Vec<Vec4>, Stats) {
    let mut stats = Stats::default();
    let mut assembler =
        Assembler { topology, buffer: [Vec::new(), Vec::new()], index: 0, strip_ready: false, winding: false, out: Vec::new() };
    let mut slots: [Vec<Vec4>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let vs_outputs = gs.vs_outputs.clamp(1, 16);
    let mut point_buffer: Vec<Vec4> = Vec::with_capacity(16);
    let mut cursor = gs.start;
    let (mut need_index, mut main_left, mut total_left) = (true, 0usize, 0usize);
    let invoke = |gs: &mut Setup, gs_inputs: &[Vec4; 16], stats: &mut Stats, assembler: &mut Assembler, slots: &mut [Vec<Vec4>; 3]| {
        let unit = Unit { code: &gs.code, desc: &gs.desc, entry: gs.entry, uniforms: &gs.uniforms };
        let mask = gs.output_mask;
        let mut sink = |e: Emit| {
            stats.emitted += 1;
            if e.vertex_id < 3 {
                slots[e.vertex_id] = compact(e.outputs, mask);
            }
            if e.primitive {
                if e.winding {
                    assembler.winding = true;
                }
                for slot in slots.iter() {
                    assembler.submit(slot.clone());
                }
            }
        };
        interp::run(&unit, gs_inputs, Some(&mut sink));
        stats.invocations += 1;
        // b15 after every invocation
        if let Some(b) = gs.uniforms.get_mut(UNIFORM_BOOLS as usize) {
            b[0] = ((b[0] as u32) | 0x8000) as f32;
        }
    };
    for (i, vertex_inputs) in inputs.iter().enumerate() {
        if gs.mode == MODE_VARIABLE && need_index {
            let count = indices.get(i).copied().unwrap_or(0) as usize;
            if count == 0 {
                continue;
            }
            if let Some(c0) = gs.uniforms.get_mut(0) {
                *c0 = [count as f32; 4];
            }
            cursor = 1;
            main_left = gs.main_vertices;
            total_left = count;
            need_index = false;
            continue;
        }
        let outputs = interp::run(vs, vertex_inputs, None);
        let attrs = compact(&outputs, vs_output_mask);
        let attr = |k: usize| attrs.get(k).copied().unwrap_or([0.0; 4]);
        match gs.mode {
            MODE_VARIABLE => {
                let n = if main_left > 0 {
                    main_left -= 1;
                    vs_outputs
                } else {
                    1
                };
                for k in 0..n {
                    if let Some(u) = gs.uniforms.get_mut(cursor).filter(|_| cursor < 96) {
                        *u = attr(k);
                    }
                    cursor += 1;
                }
                total_left -= 1;
                if total_left == 0 {
                    need_index = true;
                    invoke(gs, &[[0.0, 0.0, 0.0, 1.0]; 16], &mut stats, &mut assembler, &mut slots);
                }
            }
            MODE_FIXED => {
                for k in 0..vs_outputs {
                    if let Some(u) = gs.uniforms.get_mut(cursor).filter(|_| cursor < 96) {
                        *u = attr(k);
                    }
                    cursor += 1;
                }
                if cursor >= gs.start + vs_outputs * gs.fixed_vertices.max(1) {
                    cursor = gs.start;
                    invoke(gs, &[[0.0, 0.0, 0.0, 1.0]; 16], &mut stats, &mut assembler, &mut slots);
                }
            }
            _ => {
                for k in 0..vs_outputs {
                    point_buffer.push(attr(k));
                }
                if point_buffer.len() >= gs.gs_inputs.max(1) {
                    let mut regs = [[0.0, 0.0, 0.0, 1.0]; 16];
                    for (a, value) in point_buffer.iter().enumerate().take(16) {
                        regs[((gs.input_map >> (4 * a)) & 0xF) as usize] = *value;
                    }
                    point_buffer.clear();
                    invoke(gs, &regs, &mut stats, &mut assembler, &mut slots);
                }
            }
        }
    }
    let mut vertices = Vec::with_capacity(assembler.out.len() * 16);
    for v in &assembler.out {
        let mut regs = [[0.0, 0.0, 0.0, 1.0]; 16];
        for (k, a) in v.iter().enumerate().take(16) {
            regs[k] = *a;
        }
        vertices.extend_from_slice(&regs);
    }
    stats.triangles = (assembler.out.len() / 3) as u32;
    (vertices, stats)
}

/// a vertex program that copies input register i to output register i for the `count` geometry
/// outputs, routed by the draw's semantic map (`0x050-0x056`)
pub fn passthrough_key(count: usize, output_map: [u32; 7]) -> VsKey {
    let count = count.clamp(1, 16) as u32;
    let mut code: Vec<u32> = (0..count).map(|i| (0x13 << 26) | (i << 21) | (i << 12)).collect();
    code.push(0x22 << 26);
    VsKey { code, desc: vec![PASS_DESC], entry: 0, output_mask: (1 << count) - 1, output_map }
}

/// mask xyzw, source swizzle xyzw
const PASS_DESC: u32 = 0xF | (0x1B << 5);

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: u32 = 0xF | (0x1B << 5) | (0x1B << 14) | (0x1B << 23);

    fn mov(dst: u32, src: u32) -> u32 {
        (0x13 << 26) | (dst << 21) | (src << 12)
    }

    fn setemit(id: u32, prim: u32, wind: u32) -> u32 {
        (0x2B << 26) | (id << 24) | (prim << 23) | (wind << 22)
    }

    const END: u32 = 0x22 << 26;
    const EMIT: u32 = 0x2A << 26;

    /// VS: o0 = v0 (position), o1 = v1
    fn vs_code() -> Vec<u32> {
        vec![mov(0, 0), mov(1, 1), END]
    }

    fn uniforms() -> Vec<Vec4> {
        vec![[0.0; 4]; 101]
    }

    #[test]
    fn point_mode_expands_one_input_into_a_wound_triangle() {
        // GS: three vertices from v0 offset by c0..c2 (r0 = v0 + c_i), winding on the last SETEMIT
        let add = |c: u32| (0x00 << 26) | (0 << 21) | ((0x20 + c) << 12);
        let gs_code = vec![setemit(0, 0, 0), add(0), EMIT, setemit(1, 0, 0), add(1), EMIT, setemit(2, 1, 1), add(2), EMIT, END];
        let mut u = uniforms();
        u[0] = [0.0; 4];
        u[1] = [1.0, 0.0, 0.0, 0.0];
        u[2] = [0.0, 1.0, 0.0, 0.0];
        let vs_u = uniforms();
        let vs_code = vs_code();
        let vs = Unit { code: &vs_code, desc: &[IDENTITY], entry: 0, uniforms: &vs_u };
        let mut gs = Setup {
            mode: MODE_POINT,
            vs_outputs: 2,
            gs_inputs: 2,
            input_map: 0x10,
            fixed_vertices: 0,
            start: 0,
            main_vertices: 0,
            code: gs_code,
            desc: vec![IDENTITY],
            entry: 0,
            output_mask: 1,
            uniforms: u,
        };
        let mut inputs = [[0.0, 0.0, 0.0, 1.0]; 16];
        inputs[0] = [5.0, 5.0, 0.0, 1.0];
        let (vertices, stats) = run(&vs, 0b11, &mut gs, &[inputs, inputs], &[0, 1], 3);
        assert_eq!(stats, Stats { invocations: 2, emitted: 6, triangles: 2 });
        // winding: the first two vertices swap
        let xy: Vec<[f32; 2]> = vertices.chunks(16).map(|v| [v[0][0], v[0][1]]).collect();
        assert_eq!(&xy[..3], &[[6.0, 5.0], [5.0, 5.0], [5.0, 6.0]]);
        assert_eq!(gs.uniforms[UNIFORM_BOOLS as usize][0] as u32 & 0x8000, 0x8000, "b15 after an invocation");
    }

    #[test]
    fn fixed_mode_buffers_vertices_into_uniforms_from_start() {
        // GS: emit c4, c6, c8 (the three buffered vertices' first outputs), as one triangle
        let gs_code = vec![
            setemit(0, 0, 0),
            mov(0, 0x24),
            EMIT,
            setemit(1, 0, 0),
            mov(0, 0x26),
            EMIT,
            setemit(2, 1, 0),
            mov(0, 0x28),
            EMIT,
            END,
        ];
        let vs_code = vs_code();
        let vs_u = uniforms();
        let vs = Unit { code: &vs_code, desc: &[IDENTITY], entry: 0, uniforms: &vs_u };
        let mut gs = Setup {
            mode: MODE_FIXED,
            vs_outputs: 2,
            gs_inputs: 1,
            input_map: 0,
            fixed_vertices: 3,
            start: 4,
            main_vertices: 0,
            code: gs_code,
            desc: vec![IDENTITY],
            entry: 0,
            output_mask: 1,
            uniforms: uniforms(),
        };
        let inputs: Vec<[Vec4; 16]> = (0..3)
            .map(|i| {
                let mut v = [[0.0; 4]; 16];
                v[0] = [i as f32, 0.0, 0.0, 1.0];
                v
            })
            .collect();
        let (vertices, stats) = run(&vs, 0b11, &mut gs, &inputs, &[0, 1, 2], 3);
        assert_eq!(stats.invocations, 1);
        let x: Vec<f32> = vertices.chunks(16).map(|v| v[0][0]).collect();
        assert_eq!(x, [0.0, 1.0, 2.0]);
    }

    #[test]
    fn variable_mode_reads_the_count_from_the_index_stream() {
        // GS: c0.x is the count; emit c1 (main vertex, 2 outputs: c1, c2), c3, c4 (positions only)
        let gs_code = vec![
            setemit(0, 0, 0),
            mov(0, 0x21),
            EMIT,
            setemit(1, 0, 0),
            mov(0, 0x23),
            EMIT,
            setemit(2, 1, 0),
            mov(0, 0x24),
            EMIT,
            END,
        ];
        let vs_code = vs_code();
        let vs_u = uniforms();
        let vs = Unit { code: &vs_code, desc: &[IDENTITY], entry: 0, uniforms: &vs_u };
        let mut gs = Setup {
            mode: MODE_VARIABLE,
            vs_outputs: 2,
            gs_inputs: 1,
            input_map: 0,
            fixed_vertices: 0,
            start: 0,
            main_vertices: 1,
            code: gs_code,
            desc: vec![IDENTITY],
            entry: 0,
            output_mask: 1,
            uniforms: uniforms(),
        };
        // index stream: 3 (the count), then three vertices
        let inputs: Vec<[Vec4; 16]> = (0..4)
            .map(|i| {
                let mut v = [[0.0; 4]; 16];
                v[0] = [10.0 * i as f32, 0.0, 0.0, 1.0];
                v
            })
            .collect();
        let (vertices, stats) = run(&vs, 0b11, &mut gs, &inputs, &[3, 1, 2, 3], 3);
        assert_eq!(stats.invocations, 1);
        assert_eq!(gs.uniforms[0], [3.0; 4]);
        let x: Vec<f32> = vertices.chunks(16).map(|v| v[0][0]).collect();
        assert_eq!(x, [10.0, 20.0, 30.0]);
    }

    #[test]
    fn the_passthrough_program_copies_each_output() {
        let key = passthrough_key(3, [0; 7]);
        assert_eq!(key.output_mask, 0b111);
        let u = uniforms();
        let unit = Unit { code: &key.code, desc: &key.desc, entry: 0, uniforms: &u };
        let mut inputs = [[0.0; 4]; 16];
        inputs[2] = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(interp::run(&unit, &inputs, None)[2], [1.0, 2.0, 3.0, 4.0]);
    }
}
