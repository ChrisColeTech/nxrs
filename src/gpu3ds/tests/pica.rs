//! gpu3ds unit tests: register decode, the command processor (uploads, masks, jumps, draws),
//! shader translation (GLSL validated and compiled to SPIR-V by naga), TEV, texture formats,
//! display transfers and the LCD read-out. CPU only, no device.

use gpu3ds::gx::{Event, Pica};
use gpu3ds::regs::{self, f24, unpack_f24x4, Header};
use gpu3ds::shader::pica::{self, VsKey};
use gpu3ds::shader::tev::{self, FsKey, Stage};
use gpu3ds::{lcd, tex, transfer, Guest};
use std::cell::RefCell;

/// guest memory: one flat block at a physical base
struct Flat {
    base: u32,
    bytes: RefCell<Vec<u8>>,
}

impl Flat {
    fn new(base: u32, size: usize) -> Flat {
        Flat { base, bytes: RefCell::new(vec![0; size]) }
    }
    fn put32(&self, address: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            self.write(address + 4 * i as u32, &w.to_le_bytes());
        }
    }
}

impl Guest for Flat {
    fn read(&self, address: u32, out: &mut [u8]) {
        let bytes = self.bytes.borrow();
        for (i, b) in out.iter_mut().enumerate() {
            *b = bytes.get((address - self.base) as usize + i).copied().unwrap_or(0);
        }
    }
    fn write(&self, address: u32, data: &[u8]) {
        let mut bytes = self.bytes.borrow_mut();
        for (i, b) in data.iter().enumerate() {
            if let Some(slot) = bytes.get_mut((address - self.base) as usize + i) {
                *slot = *b;
            }
        }
    }
}

const BASE: u32 = 0x1800_0000;
/// the identity operand descriptor: mask xyzw, selectors xyzw for src1/2/3
const DESC_IDENTITY: u32 = 0xF | (0x1B << 5) | (0x1B << 14) | (0x1B << 23);

fn mov(dst: u32, src: u32) -> u32 {
    (0x13 << 26) | (dst << 21) | (src << 12)
}
const END: u32 = 0x22 << 26;

/// a header word
fn header(id: u16, mask: u32, extra: u32, consecutive: bool) -> u32 {
    id as u32 | (mask << 16) | (extra << 20) | ((consecutive as u32) << 31)
}

fn run(pica: &mut Pica, guest: &Flat, words: &[u32]) -> Vec<Event> {
    guest.put32(BASE, words);
    let mut events = Vec::new();
    pica.run_list(guest, BASE, (words.len() * 4) as u32, &mut |e| events.push(e));
    events
}

#[test]
fn float24_and_packed_uniforms() {
    assert_eq!(f24(0x3F_0000), 1.0);
    assert_eq!(f24(0x40_0000), 2.0);
    assert_eq!(f24(0xBF_0000), -1.0);
    assert_eq!(f24(0x3E_8000), 0.75);
    assert_eq!(f24(0), 0.0);
    // x = 1, y = 2, z = 0, w = -1 packed w first
    let words = [0xBF00_0000, 0x0000_4000, 0x003F_0000];
    assert_eq!(unpack_f24x4(&words), [1.0, 2.0, 0.0, -1.0]);
}

#[test]
fn header_decode_and_masks() {
    let h = Header::decode(0x80F3_02CC);
    assert_eq!(h, Header { id: 0x2CC, mask: 3, extra: 0xF, consecutive: true });
    assert_eq!(regs::expand_mask(0b0101), 0x00FF_00FF);
    assert_eq!(regs::framebuffer_size(0x0018_F0F0), (0xF0, 0x190));
}

#[test]
fn command_list_uploads_masks_finalize() {
    let guest = Flat::new(BASE, 0x1_0000);
    let mut pica = Pica::default();
    let list = [
        // code index 0, then two code words to the same data register (extra 1, not consecutive)
        0, header(0x2CB, 0xF, 0, false),
        mov(0, 0), header(0x2CC, 0xF, 1, false),
        END, 0,
        // descriptor 0
        0, header(0x2D5, 0xF, 0, false),
        DESC_IDENTITY, header(0x2D6, 0xF, 0, false),
        // float uniform 5 (float24): x 1, y 2, z 0, w -1 through consecutive data registers
        5, header(0x2C0, 0xF, 0, false),
        0xBF00_0000, header(0x2C1, 0xF, 2, true),
        0x0000_4000, 0x003F_0000,
        // a masked write: only byte 0 of 0x107 changes
        0xFFFF_FFFF, header(0x107, 0x1, 0, false),
        // finalize
        0x1234_5678, header(0x010, 0xF, 0, false),
    ];
    let events = run(&mut pica, &guest, &list);
    assert_eq!(pica.vs.code[0], mov(0, 0));
    assert_eq!(pica.vs.code[1], END);
    assert_eq!(pica.vs.code_len, 2);
    assert_eq!(pica.vs.desc[0], DESC_IDENTITY);
    assert_eq!(pica.vs.floats[5], [1.0, 2.0, 0.0, -1.0]);
    assert_eq!(pica.regs[0x107], 0xFF);
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Finalize)).count(), 1);
}

#[test]
fn command_buffer_jump_follows_the_new_list() {
    let guest = Flat::new(BASE, 0x1_0000);
    let mut pica = Pica::default();
    // the second list at BASE + 0x1000 writes 0x0FD and finalizes
    let second = [0xAABB_CCDD, header(0x0FD, 0xF, 0, false), 1, header(0x010, 0xF, 0, false)];
    guest.put32(BASE + 0x1000, &second);
    let first = [
        (second.len() as u32 * 4) / 8, header(0x238, 0xF, 0, false),
        (BASE + 0x1000) / 8, header(0x23A, 0xF, 0, false),
        1, header(0x23C, 0xF, 0, false),
        // never reached: the jump replaces the list
        0x1111_1111, header(0x0FD, 0xF, 0, false),
    ];
    let events = run(&mut pica, &guest, &first);
    assert_eq!(pica.regs[0x0FD], 0xAABB_CCDD);
    assert_eq!(events.len(), 1);
}

#[test]
fn draw_gathers_float_attributes_through_loader_and_map() {
    let guest = Flat::new(BASE, 0x1_0000);
    let mut pica = Pica::default();
    // three vertices of 3 floats at BASE + 0x2000, stride 12
    let floats: Vec<u32> = [0.0f32, 0.5, 0.25, 1.0, -1.0, 0.0, -0.5, 0.75, 1.0].iter().map(|f| f.to_bits()).collect();
    guest.put32(BASE + 0x2000, &floats);
    let list = [
        (BASE + 0x2000) / 8, header(0x200, 0xF, 0, false),
        // attribute 0: float, 3 components; one attribute
        0xB, header(0x201, 0xF, 0, false),
        0, header(0x202, 0xF, 0, false),
        // loader 0: offset 0, component 0 = attribute 0, stride 12, one component
        0, header(0x203, 0xF, 2, true),
        0, (12 << 16) | (1 << 28),
        // attribute 0 -> input register 3
        3, header(0x2BB, 0xF, 0, false),
        3, header(0x228, 0xF, 0, false),
        0, header(0x22A, 0xF, 0, false),
        0, header(0x25E, 0xF, 0, false),
        1, header(0x22E, 0xF, 0, false),
    ];
    let events = run(&mut pica, &guest, &list);
    let draw = events.into_iter().find_map(|e| if let Event::Draw(d) = e { Some(d) } else { None }).expect("a draw");
    assert_eq!(draw.vertices.len(), 3 * 16);
    assert_eq!(draw.vertices[3], [0.0, 0.5, 0.25, 1.0]);
    assert_eq!(draw.vertices[16 + 3], [1.0, -1.0, 0.0, 1.0]);
    assert_eq!(draw.vertices[32 + 3], [-0.5, 0.75, 1.0, 1.0]);
    assert_eq!(draw.vertices[0], [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn strips_and_fans_expand_to_lists() {
    assert_eq!(gpu3ds::vertex::triangle_list(1, 4), vec![0, 1, 2, 2, 1, 3]);
    assert_eq!(gpu3ds::vertex::triangle_list(2, 4), vec![0, 1, 2, 0, 2, 3]);
    assert_eq!(gpu3ds::vertex::triangle_list(0, 7), vec![0, 1, 2, 3, 4, 5]);
}

fn key(code: Vec<u32>) -> VsKey {
    let mut desc = vec![0; 128];
    desc[0] = DESC_IDENTITY;
    // o0 = position (0,1,2,3), o1 = colour (8..11), o2 = texcoord0 (12, 13)
    VsKey { code, desc, entry: 0, output_mask: 0b111, output_map: [0x0302_0100, 0x0B0A_0908, 0x1F1F_0D0C, 0, 0, 0, 0] }
}

#[test]
fn vertex_program_translates_and_compiles() {
    let k = key(vec![mov(0, 0), mov(1, 1), mov(2, 2), END]);
    let glsl = pica::switch_glsl(&k);
    assert!(glsl.contains("case 0: { { vec4 t_ = (v[0].xyzw); o[0].xyzw = t_.xyzw; } pc = 1; break; }"), "{glsl}");
    assert!(glsl.contains("sem[8] = o[1].x;"));
    assert!(glsl.contains("sem[13] = o[2].y;"));
    // 3DS-W5d: a vertex a rounding step past the far plane is put on it (the sky was clipped)
    assert!(glsl.contains("if (ndc_z < -1.0 && ndc_z > -1.00001) { p_.z = -p_.w; }"), "{glsl}");
    assert!(glsl.contains("gl_Position = vec4(p_.x, -p_.y, -p_.z, p_.w);"));
    let spirv = gpu3ds::shader::compile(&glsl, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
    assert_eq!(spirv[0], 0x0723_0203);
}

#[test]
fn control_flow_and_every_alu_opcode_compile() {
    let alu = |op: u32| (op << 26) | (0x10 << 21) | (0x20 << 12) | (1 << 7);
    let mut code: Vec<u32> = [0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x12, 0x13]
        .iter()
        .map(|&op| alu(op))
        .collect();
    // inverted forms, CMP, MAD, MADI
    code.extend([(0x18 << 26) | (0x11 << 21) | (1 << 14) | (0x21 << 7), (0x2E << 26) | (2 << 24) | (5 << 21) | (0x10 << 12) | (1 << 7)]);
    code.extend([(0x38 << 26) | (0x10 << 24) | (1 << 17) | (0x22 << 10) | (2 << 5), (0x30 << 26) | (0x10 << 24) | (1 << 17) | (2 << 12) | (0x23 << 5)]);
    let n = code.len() as u32;
    // IFU b0 [n+1, n+3) else [n+3, n+4); LOOP i0 over [n+4, n+5]; CALLU; JMPU; BREAKC; END
    code.push((0x27 << 26) | ((n + 3) << 10) | 1);
    code.extend([mov(0, 0), mov(1, 1), mov(2, 2)]);
    code.push((0x29 << 26) | ((n + 6) << 10));
    code.extend([mov(0x10, 0x10), (0x23 << 26) | (1 << 22)]);
    code.push((0x26 << 26) | ((n + 9) << 10) | 1);
    code.push((0x2D << 26) | ((n + 10) << 10));
    code.push(mov(1, 0));
    code.push(END);
    // 3DS-W5d: the program nests, so it translates without the switch; the switch form of the
    // same program still compiles (programs that do not nest use it)
    let k = key(code);
    let glsl = pica::vertex_glsl(&k);
    gpu3ds::shader::compile(&glsl, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
    assert!(glsl.contains("ivec4 li = ui(0); aL = li.y;"));
    assert!(glsl.contains("smul((v[1].xyzw), (uf(2).xyzw)) + (v[2].xyzw)"));
    assert!(!glsl.contains("switch (pc)"), "{glsl}");
    let body = pica::structured(&k).unwrap();
    assert!(body.contains("if (ub(0)) {") && body.contains("} else {"), "IFU as if/else: {body}");
    assert!(body.contains("for (int it = 0; it < 256; it++) {") && body.contains("if (it >= li.x) { break; } aL += li.z;"), "LOOP: {body}");
    assert!(body.contains("{ break; }"), "BREAKC inside the loop: {body}");
    assert!(body.contains("if (!((ub(0) == true))) {"), "JMPU forward as a skipped block: {body}");
    assert!(body.ends_with("return; }"), "END: {body}");
    let switch = pica::switch_glsl(&k);
    gpu3ds::shader::compile(&switch, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{switch}"));
}

#[test]
fn the_stand_in_routes_cpu_outputs_like_the_program() {
    // 3DS-W5e (D6): while a switch-form program's pipeline builds on the worker, its vertices run
    // on the CPU and the precomputed form only routes the output registers. Same routing text as
    // the program's own form, no program code, and it compiles.
    let back = key(vec![mov(0, 0), (0x2D << 26) | (0 << 10), END]);
    assert!(pica::structured(&back).is_none(), "the worker path is for switch-form programs");
    let stand_in = pica::precomputed_glsl(&back);
    let own = pica::switch_glsl(&back);
    let routing = |s: &str| s[s.find("float sem[24]").unwrap()..].to_owned();
    assert_eq!(routing(&stand_in), routing(&own));
    assert!(!stand_in.contains("switch (pc)") && stand_in.contains("o[i] = data[pc_.vbase"));
    gpu3ds::shader::compile(&stand_in, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{stand_in}"));
    // the CPU run gives the output registers the stand-in reads: o0 = v0
    let k = key(vec![mov(0, 0), mov(1, 1), END]);
    let unit = gpu3ds::shader::interp::Unit { code: &k.code, desc: &k.desc, entry: 0, uniforms: &[] };
    let mut inputs = [[0.0f32; 4]; 16];
    inputs[0] = [0.5, -0.25, 0.75, 1.0];
    inputs[1] = [0.1, 0.2, 0.3, 0.4];
    let o = gpu3ds::shader::interp::run(&unit, &inputs, None);
    assert_eq!((o[0], o[1]), (inputs[0], inputs[1]));
}

#[test]
fn a_program_that_does_not_nest_keeps_the_switch() {
    // a backward JMPU (a hand-written loop) and a BREAK outside any loop do not nest
    let back = key(vec![mov(0, 0), (0x2D << 26) | (0 << 10), END]);
    assert!(pica::structured(&back).is_none());
    assert!(pica::vertex_glsl(&back).contains("switch (pc)"));
    let stray_break = key(vec![mov(0, 0), 0x20 << 26, END]);
    assert!(pica::structured(&stray_break).is_none());
    // an IF whose else block leaves the region of the CALL it is in
    let leaves = key(vec![(0x24 << 26) | (2 << 10) | 2, END, (0x27 << 26) | (3 << 10) | 4, mov(0, 0), mov(1, 1), END]);
    assert!(pica::structured(&leaves).is_none());
    // Sonic's skinning shape: a subroutine whose JMPU leaves it for the program's tail (to END)
    let jmpu_out = |to: u32| (0x2D << 26) | (to << 10);
    let tail = key(vec![(0x24 << 26) | (3 << 10) | 3, mov(2, 2), END, mov(0, 0), jmpu_out(7), mov(1, 1), END, mov(2, 0), END]);
    let body = pica::structured(&tail).unwrap_or_else(|| panic!("{:?}", pica::structure(&tail)));
    assert!(body.contains("void prog() { if (true) { { vec4 t_ = (v[0].xyzw); o[0].xyzw = t_.xyzw; } if ((ub(0) == true)) { esc_7(); return; } "), "{body}");
    assert!(body.starts_with("void esc_7() { { vec4 t_ = (v[0].xyzw); o[2].xyzw = t_.xyzw; } return; }"), "the escape runs the tail to END, once: {body}");
    gpu3ds::shader::compile(&pica::vertex_glsl(&tail), naga::ShaderStage::Vertex).unwrap();
    // an escape from a subroutine called inside a loop runs past the loop's end to END: the PICA
    // compares the pc only with the top frame (the call), so the loop frame never pops
    let in_loop = key(vec![(0x29 << 26) | (6 << 10), (0x24 << 26) | (4 << 10) | 1, mov(2, 2), mov(1, 1), jmpu_out(6), mov(0, 0), mov(1, 1), END]);
    let body = pica::structured(&in_loop).unwrap_or_else(|| panic!("{:?}", pica::structure(&in_loop)));
    assert!(body.contains("if ((ub(0) == true)) { esc_6(); return; }"), "{body}");
    assert!(body.contains("void esc_6() { { vec4 t_ = (v[1].xyzw); o[1].xyzw = t_.xyzw; } return; }"), "{body}");
    gpu3ds::shader::compile(&pica::vertex_glsl(&in_loop), naga::ShaderStage::Vertex).unwrap();
    // a CALL to a subroutine: inlined at the call
    let call = key(vec![(0x24 << 26) | (3 << 10) | 1, mov(1, 1), END, mov(0, 0)]);
    let body = pica::structured(&call).unwrap();
    assert!(body.starts_with("void prog() { if (true) { { vec4 t_ = (v[0].xyzw); o[0].xyzw = t_.xyzw; } } "), "{body}");
    let glsl = pica::vertex_glsl(&call);
    gpu3ds::shader::compile(&glsl, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
}

#[test]
fn tev_modulate_texture_with_vertex_colour_and_alpha_test() {
    // stage 0: colour = tex0 * primary, alpha = tex0.a * primary.a; stages 1-5 pass "previous"
    let modulate = Stage { sources: 0x0003 | (0x0003 << 16) | (0x00 << 4), operands: 0, ops: 1 | (1 << 16), scale: 0 };
    let pass = Stage { sources: 0x000F | (0x000F << 16), operands: 0, ops: 0, scale: 0 };
    let key = FsKey {
        stages: [modulate, pass, pass, pass, pass, pass],
        buffer_update: 0b0001_0001,
        textures: 1,
        tex2_uses_tc1: false,
        tex0_type: 0,
        alpha_test: Some(6),
        lighting: None,
        fog: None,
        w_buffer: false,
    };
    let glsl = tev::fragment_glsl(&key);
    assert!(glsl.contains("float z_depth = -gl_FragCoord.z * depth.x + depth.y;"), "the PICA z/w is -z");
    assert!(glsl.contains("tex0.rgb * v_color.rgb"), "{glsl}");
    assert!(glsl.contains("if (!(last.a > fc(7u).z)) { discard; }"));
    assert!(glsl.contains("next_buffer.rgb = last.rgb;"));
    assert!(glsl.contains("vec2(uv0.x, 1.0 - uv0.y)"));
    gpu3ds::shader::compile(&glsl, naga::ShaderStage::Fragment).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
}

#[test]
fn tev_every_operation_and_modifier_compiles() {
    let mut stages = [Stage::default(); 6];
    for (i, s) in stages.iter_mut().enumerate() {
        let ops = [(0, 0), (2, 3), (4, 4), (5, 5), (6, 8), (7, 9)][i];
        *s = Stage {
            sources: 0x0E_D5_43 | (0xF_E_D << 16),
            operands: (0xD | (0x9 << 4) | (0x3 << 8)) | (7 << 12) | (5 << 16) | (3 << 20),
            ops: ops.0 | (ops.1 << 16),
            scale: 1 | (2 << 16),
        };
    }
    let key = FsKey {
        stages,
        buffer_update: 0xFF,
        textures: 0b111,
        tex2_uses_tc1: true,
        tex0_type: 3,
        alpha_test: Some(0),
        lighting: None,
        fog: None,
        w_buffer: true,
    };
    let glsl = tev::fragment_glsl(&key);
    gpu3ds::shader::compile(&glsl, naga::ShaderStage::Fragment).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
}

#[test]
fn lit_and_fogged_fragments_compile_for_every_lut_input_and_bump_mode() {
    use gpu3ds::shader::light::{LightKey, Lut, Slot};
    // stage 0: primary + secondary fragment colour (sources 1 and 2), then pass
    let add = Stage { sources: 0x21 | (0x21 << 16), operands: 0, ops: 2 | (2 << 16), scale: 0 };
    let pass = Stage { sources: 0x000F | (0x000F << 16), operands: 0, ops: 0, scale: 0 };
    for (config, bump) in [(0u32, 0u32), (4, 1), (8, 2), (5, 0), (6, 1)] {
        let mut luts = [Lut::default(); 7];
        for (i, l) in luts.iter_mut().enumerate() {
            *l = Lut { enable: true, abs: i % 2 == 0, input: (i as u32 + config) % 6, scale: [0, 1, 2, 3, 6, 7, 0][i] };
        }
        let slot = |num: u32, directional: bool| Slot { num, directional, two_sided: num == 2, geo0: true, geo1: num == 5, spot: true, dist: !directional };
        let lighting = LightKey {
            count: 3,
            slots: [slot(0, true), slot(2, false), slot(5, false), Slot::default(), Slot::default(), Slot::default(), Slot::default(), Slot::default()],
            config,
            bump_mode: bump,
            bump_selector: 1,
            bump_renorm: true,
            clamp_highlights: true,
            primary_alpha: true,
            secondary_alpha: true,
            luts,
        };
        let key = FsKey {
            stages: [add, pass, pass, pass, pass, pass],
            buffer_update: 0,
            textures: 0b011,
            tex2_uses_tc1: false,
            tex0_type: 0,
            alpha_test: None,
            lighting: Some(lighting),
            fog: Some(config == 8),
            w_buffer: config == 4,
        };
        let glsl = tev::fragment_glsl(&key);
        assert!(glsl.contains("primary_.rgb") && glsl.contains("secondary_.rgb"), "{glsl}");
        assert!(glsl.contains("lut_entry(24u"), "the fog table");
        gpu3ds::shader::compile(&glsl, naga::ShaderStage::Fragment).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
    }
}

#[test]
fn only_reachable_instructions_are_translated_and_keyed() {
    // program A at 0: IFU b0 -> [1] else [2], END at 3; program B at 10 (another entry): MOV, END
    let ifu = (0x27 << 26) | (2 << 10) | 1;
    let mut code = vec![ifu, mov(0, 0), mov(0, 1), 0x22 << 26, 0xDEAD_BEEF, 0, 0, 0, 0, 0, mov(1, 2), 0x22 << 26];
    let live = pica::reachable(&code, 0);
    assert_eq!(&live[..5], &[true, true, true, true, false]);
    assert!(!live[10]);
    let a = pica::trim(&code, 0);
    assert_eq!(a.len(), 4, "trailing unreachable words cut");
    code[10] = mov(2, 3);
    assert_eq!(pica::trim(&code, 0), a, "a change outside the reachable code keeps the key");
    assert_eq!(pica::trim(&code, 10)[10], mov(2, 3));
    let glsl = pica::switch_glsl(&key(code.clone()));
    assert!(glsl.contains("case 3:") && !glsl.contains("case 4:") && !glsl.contains("case 10:"), "{glsl}");
}

#[test]
fn the_geometry_passthrough_program_compiles() {
    let key = gpu3ds::gs::passthrough_key(7, [0x0302_0100, 0x0B0A_0908, 0x0D0C_1F1F, 0x1F1F_1F1F, 0, 0, 0]);
    let glsl = pica::vertex_glsl(&key);
    assert!(glsl.contains("sem[8] = o[1].x;"), "{glsl}");
    gpu3ds::shader::compile(&glsl, naga::ShaderStage::Vertex).unwrap_or_else(|e| panic!("{e}\n{glsl}"));
}

#[test]
fn morton_and_texture_formats() {
    assert_eq!(tex::morton(1, 0), 1);
    assert_eq!(tex::morton(0, 1), 2);
    assert_eq!(tex::morton(7, 7), 63);
    assert_eq!(tex::tiled_index(8, 0, 16), 64);
    assert_eq!(tex::tiled_index(0, 8, 16), 128);
    // RGB565 8x8: texel (1, 0) is morton index 1 = pure red
    let mut data = vec![0u8; 128];
    data[2..4].copy_from_slice(&0xF800u16.to_le_bytes());
    let rgba = tex::decode_texture(3, 8, 8, &data);
    assert_eq!(&rgba[4..8], &[255, 0, 0, 255]);
    // RGBA8 is stored ABGR
    let mut data = vec![0u8; 256];
    data[0..4].copy_from_slice(&[0x40, 0x30, 0x20, 0x10]);
    assert_eq!(&tex::decode_texture(0, 8, 8, &data)[0..4], &[0x10, 0x20, 0x30, 0x40]);
    // IA8: byte 0 alpha, byte 1 intensity; A4 high nibble is the odd texel
    let mut data = vec![0u8; 128];
    data[0..2].copy_from_slice(&[0x80, 0xFF]);
    assert_eq!(&tex::decode_texture(5, 8, 8, &data)[0..4], &[255, 255, 255, 0x80]);
    let mut data = vec![0u8; 32];
    data[0] = 0xF0;
    let a4 = tex::decode_texture(11, 8, 8, &data);
    assert_eq!((a4[3], a4[7]), (0, 255));
}

#[test]
fn etc1_individual_and_differential_blocks() {
    // individual: base colours R1 = 0xF, G1 = 0, B1 = 0 (subblock 1), table 0, all indices 0 -> +2
    let block: u64 = (0xF0u64 << 56) | (0x00 << 48) | (0x00 << 40);
    assert_eq!(tex::etc1_decode(block, 0, 0), [255, 2, 2]);
    // msb set for texel 0 -> -2
    let block = block | (1 << 16);
    assert_eq!(tex::etc1_decode(block, 0, 0), [253, 0, 0]);
    // differential: R base 16 (5 bits) -> 132, second subblock delta +1 -> 17 -> 140
    let diff: u64 = ((16u64 << 3 | 1) << 56) | (2 << 32);
    assert_eq!(tex::etc1_decode(diff, 0, 0)[0], 132 + 2);
    assert_eq!(tex::etc1_decode(diff, 3, 0)[0], 140 + 2);
}

#[test]
fn colour_buffer_round_trip() {
    for format in 0..5 {
        let rgba: Vec<u8> = (0..16 * 8).flat_map(|i| [((i * 17) & 0xF0) as u8, 0x80, 0xF0, 0xFF]).collect();
        let mut data = vec![0u8; (16 * 8 * tex::color_buffer_bpp(format)) as usize];
        tex::encode_color_buffer(format, 16, 8, &rgba, &mut data);
        let back = tex::decode_color_buffer(format, 16, 8, &data);
        for (a, b) in rgba.iter().zip(&back) {
            assert!((*a as i32 - *b as i32).abs() <= 17, "format {format}: {a} vs {b}");
        }
    }
}

#[test]
fn display_transfer_detiles_and_converts() {
    let guest = Flat::new(BASE, 0x1_0000);
    // tiled RGBA8 8x8 input: texel (1, 0) red (morton index 1)
    guest.write(BASE + 4, &[0xFF, 0x00, 0x00, 0xFF]);
    let t = transfer::DisplayTransfer {
        input: BASE,
        output: BASE + 0x1000,
        input_dims: 8 | (8 << 16),
        output_dims: 8 | (8 << 16),
        flags: 1 << 12, // RGBA8 -> RGB8, tiled -> linear
    };
    transfer::display_transfer(&guest, &t);
    let mut out = [0u8; 6];
    guest.read(BASE + 0x1000, &mut out);
    // RGB8 stored BGR: texel 1 = red
    assert_eq!(out, [0, 0, 0, 0, 0, 0xFF]);
    // texture copy: 32 bytes in lines of 16 with a 16-byte gap on the input
    guest.write(BASE + 0x2000, &[1; 16]);
    guest.write(BASE + 0x2020, &[2; 16]);
    transfer::texture_copy(&guest, BASE + 0x2000, BASE + 0x3000, 32, 1 | (1 << 16), 2);
    let mut copied = [0u8; 32];
    guest.read(BASE + 0x3000, &mut copied);
    assert_eq!(&copied[..16], &[1; 16]);
    assert_eq!(&copied[16..], &[2; 16]);
}

/// the crop flag (Pokémon Moon: a 256-wide target into a 240-wide screen) reads input lines of
/// the input width and keeps the first output-width pixels of each; with a flip the output
/// lands shifted by (in - out) x (out height - 1) pixels (Azahar `SwBlitter::DisplayTransfer`)
#[test]
fn a_cropping_transfer_strides_by_the_input_width() {
    let guest = Flat::new(BASE, 0x1_0000);
    // tiled RGBA8 16x16 input: every texel's red = its x, green = its y
    let (in_w, in_h, out_w) = (16u32, 16u32, 8u32);
    for y in 0..in_h {
        for x in 0..in_w {
            let morton = (0..3).fold(0, |m, b| m | ((x >> b) & 1) << (2 * b) | ((y >> b) & 1) << (2 * b + 1));
            let index = (y & !7) * in_w + (x & !7) * 8 + morton;
            guest.write(BASE + index * 4, &[0xFF, 0, y as u8, x as u8]);
        }
    }
    let t = |flags: u32, output: u32| transfer::DisplayTransfer {
        input: BASE,
        output,
        input_dims: in_w | (in_h << 16),
        output_dims: out_w | (in_h << 16),
        flags,
    };
    // crop, RGBA8 -> RGBA8, tiled -> linear
    transfer::display_transfer(&guest, &t(4, BASE + 0x2000));
    for (x, y) in [(0, 0), (7, 0), (3, 9), (7, 15)] {
        let mut px = [0u8; 4];
        guest.read(BASE + 0x2000 + (y * out_w + x) * 4, &mut px);
        assert_eq!((px[3], px[2]), (x as u8, y as u8), "output ({x}, {y}) is input ({x}, {y})");
    }
    // crop + flip: the skew of (16 - 8) x 15 pixels, rows flipped
    let flipped = t(5, BASE + 0x4000);
    assert_eq!(flipped.output_address(), BASE + 0x4000 + 8 * 15 * 4);
    assert_eq!(t(4, BASE).output_address(), BASE, "crop alone keeps the address");
    assert_eq!(t(1, BASE).output_address(), BASE, "flip alone keeps the address");
    transfer::display_transfer(&guest, &flipped);
    let mut px = [0u8; 4];
    guest.read(flipped.output_address() + (15 * out_w + 2) * 4, &mut px);
    assert_eq!((px[3], px[2]), (2, 0), "the last output row is input row 0");
}

#[test]
fn a_downscaling_transfer_writes_only_the_scaled_size() {
    // 16x16 RGBA8 tiled -> 2x2 downscale, the output size register 16x16 (the pre-scale size):
    // 8x8 pixels (256 bytes) are written, the bytes after them are left alone
    let guest = Flat::new(BASE, 0x1_0000);
    guest.write(BASE, &[0x80; 16 * 16 * 4]);
    guest.write(BASE + 0x2000 + 256, &[0x5A; 64]);
    let t = transfer::DisplayTransfer {
        input: BASE,
        output: BASE + 0x2000,
        input_dims: 16 | (16 << 16),
        output_dims: 16 | (16 << 16),
        flags: 0x2000020 | (0 << 12), // 2x2, no swizzle, RGBA8 -> RGBA8
    };
    transfer::display_transfer(&guest, &t);
    let mut out = [0u8; 256 + 64];
    guest.read(BASE + 0x2000, &mut out);
    assert!(out[..256].iter().all(|&b| b == 0x80), "the scaled image");
    assert!(out[256..].iter().all(|&b| b == 0x5A), "nothing written past 8x8");
}

#[test]
fn lcd_read_out_rotates_columns() {
    let guest = Flat::new(BASE, 400 * 240 * 3);
    // memory row 0 (screen column 0), first byte triple = the screen's bottom-left pixel
    guest.write(BASE, &[0x00, 0x00, 0xFF]);
    let screen = lcd::Screen { address: BASE, stride: 240 * 3, format: 1, updates: 1 };
    let image = lcd::read_screen(&guest, &screen, 400).unwrap();
    let bottom_left = ((239 * 400) * 4) as usize;
    assert_eq!(&image.rgba[bottom_left..bottom_left + 4], &[0xFF, 0, 0, 255]);
}
