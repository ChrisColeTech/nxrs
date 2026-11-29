//! The PICA command processor: command-list parse (value/header pairs, byte-enable masks, extra
//! words, consecutive writes, the command-buffer jump channels), the register file with its
//! triggered side effects (shader code/descriptor/uniform uploads, fixed attributes, P3D, draws),
//! and draw assembly into a `Draw` the executor runs (3dbrew `GPU/Internal Registers`; Citra/Azahar
//! `command_processor.cpp`).

use crate::regs::{self, f24, unpack_f24x4, Header};
use crate::shader::light::{self, LightKey};
use crate::shader::pica::VsKey;
use crate::shader::tev::{FsKey, Stage};
use crate::shader::{interp, FRAG_VEC4S, UNIFORM_VEC4S};
use crate::{gs, tex, vertex, Guest};
use std::sync::Arc;

/// a lookup table as the shaders read it: two (value, difference) entries a vec4
pub type Table = Arc<Vec<[f32; 4]>>;

/// one shader unit's program memory and uniforms
#[derive(Clone)]
pub struct ShaderUnit {
    pub code: Vec<u32>,
    pub code_len: usize,
    pub desc: Vec<u32>,
    pub code_index: usize,
    pub desc_index: usize,
    pub floats: Vec<[f32; 4]>,
    float_index: usize,
    float_buffer: Vec<u32>,
}

impl Default for ShaderUnit {
    fn default() -> Self {
        ShaderUnit {
            code: vec![0; 4096],
            code_len: 0,
            desc: vec![0; 128],
            code_index: 0,
            desc_index: 0,
            floats: vec![[0.0; 4]; 96],
            float_index: 0,
            float_buffer: Vec::new(),
        }
    }
}

/// a decoded texture for one unit
#[derive(Clone, Debug)]
pub struct Texture {
    pub address: u32,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    /// the guest bytes' content hash (`content_hash`): with the address, format and size, the
    /// identity of the decoded image (`Pica::decoded`, the executor's image cache)
    pub hash: u64,
    pub rgba: Arc<Vec<u8>>,
    pub mag_linear: bool,
    pub min_linear: bool,
    pub wrap_s: u32,
    pub wrap_t: u32,
}

/// the fixed-function state of a draw
#[derive(Clone, Debug, Default)]
pub struct Raster {
    pub cull: u32,
    /// x, y (PICA window corner, y up), width, height
    pub viewport: [f32; 4],
    /// (x0, y0, x1, y1) inclusive, PICA window coordinates
    pub scissor: Option<[u32; 4]>,
    pub depth_test: Option<u32>,
    pub depth_write: bool,
    pub color_mask: u32,
    /// (eq rgb, eq a, src rgb, dst rgb, src a, dst a)
    pub blend: Option<[u32; 6]>,
    pub blend_color: [f32; 4],
    /// (func, ref, input mask, write mask, fail, zfail, zpass)
    pub stencil: Option<[u32; 7]>,
}

/// where a draw renders
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub color: u32,
    pub color_format: u32,
    pub depth: u32,
    pub depth_format: u32,
    pub width: u32,
    pub height: u32,
}

pub struct Draw {
    pub vertices: Vec<[f32; 4]>,
    pub vs: VsKey,
    pub uniforms: Vec<[f32; 4]>,
    pub fs: FsKey,
    pub frag: Vec<[f32; 4]>,
    pub textures: [Option<Texture>; 3],
    pub raster: Raster,
    pub target: Target,
    /// the parts of the hardware this draw asked for that are not built (gap lines)
    pub missing: Vec<&'static str>,
    /// the lookup tables the fragment stage reads (table id, contents)
    pub tables: Vec<(u32, Table)>,
    /// `0x25E` bits 8-9
    pub topology: u32,
    /// the geometry stage this draw ran: (mode, what it did)
    pub gs: Option<(u32, gs::Stats)>,
    /// the geometry registers of a geometry draw (`Pica::gs_line`, for the notes)
    pub gs_line: Option<String>,
}

pub enum Event {
    Draw(Box<Draw>),
    /// a write to `0x010`: the P3D interrupt
    Finalize,
}

pub struct Pica {
    pub regs: Vec<u32>,
    pub vs: ShaderUnit,
    pub gs: ShaderUnit,
    pub fixed: [[f32; 4]; 16],
    fixed_index: usize,
    fixed_buffer: Vec<u32>,
    /// the 24 lighting LUTs (256 raw entries each) and the fog LUT (128)
    pub luts: Vec<[u32; 256]>,
    pub fog_lut: [u32; 128],
    /// the tables converted for the shaders, rebuilt after a write (`light::TABLES` ids)
    tables: Vec<Option<Table>>,
    /// decoded textures: (address, format, width, height) -> (content hash, RGBA)
    decoded: std::collections::HashMap<(u32, u32, u32, u32), (u64, Arc<Vec<u8>>)>,
    pub draws: u64,
    pub lists: u64,
    /// the GPU's diagnostic notes (slow geometry draws)
    pub notes: Option<Arc<crate::Notes>>,
    /// microseconds in draw assembly (3DS-W5d profile): all of it, vertex gather, textures
    /// (read + hash + decode), the geometry stage on the CPU
    pub prof: [u64; 4],
    /// textures already read and hashed in this command list (the guest's CPU cannot run while
    /// a list is processed, so its bytes only change through `Guest::generation`) (3DS-W5d)
    list_textures: std::collections::HashMap<(u32, u32, u32, u32), (u64, Arc<Vec<u8>>)>,
    list_generation: u64,
}

impl Default for Pica {
    fn default() -> Self {
        Pica {
            regs: vec![0; regs::COUNT],
            vs: ShaderUnit::default(),
            gs: ShaderUnit::default(),
            fixed: [[0.0, 0.0, 0.0, 1.0]; 16],
            fixed_index: 0,
            fixed_buffer: Vec::new(),
            luts: vec![[0; 256]; 24],
            fog_lut: [0; 128],
            tables: vec![None; light::TABLES],
            decoded: Default::default(),
            draws: 0,
            lists: 0,
            notes: None,
            prof: [0; 4],
            list_textures: Default::default(),
            list_generation: 0,
        }
    }
}

/// the words of a command list from guest memory
pub fn read_words(guest: &dyn Guest, address: u32, bytes: u32) -> Vec<u32> {
    let mut raw = vec![0u8; (bytes.min(0x0100_0000) & !3) as usize];
    guest.read(address, &mut raw);
    raw.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

impl Pica {
    /// runs a command list (physical address, byte size), following command-buffer jumps
    pub fn run_list(&mut self, guest: &dyn Guest, address: u32, bytes: u32, sink: &mut dyn FnMut(Event)) {
        self.lists += 1;
        self.list_textures.clear();
        self.list_generation = guest.generation();
        let mut words = read_words(guest, address, bytes);
        let mut at = 0usize;
        let mut jumps = 0;
        while at + 1 < words.len() {
            let value = words[at];
            let header = Header::decode(words[at + 1]);
            let mut values = vec![value];
            for i in 0..header.extra as usize {
                values.push(words.get(at + 2 + i).copied().unwrap_or(0));
            }
            // a command is the pair plus its extra words, padded to 8 bytes
            at += (2 + header.extra as usize).next_multiple_of(2);
            let mut jump = None;
            for (i, &v) in values.iter().enumerate() {
                let id = if header.consecutive { header.id + i as u16 } else { header.id };
                if let Some(target) = self.write(guest, id, v, header.mask, sink) {
                    jump = Some(target);
                }
            }
            if let Some((target, size)) = jump {
                jumps += 1;
                if jumps > 4096 {
                    break;
                }
                words = read_words(guest, target, size);
                at = 0;
            }
        }
    }

    /// one register write; returns a command-buffer jump (address, bytes)
    pub fn write(&mut self, guest: &dyn Guest, id: u16, value: u32, mask: u32, sink: &mut dyn FnMut(Event)) -> Option<(u32, u32)> {
        let index = id as usize;
        if index >= regs::COUNT {
            return None;
        }
        let bits = regs::expand_mask(mask);
        let value = (self.regs[index] & !bits) | (value & bits);
        self.regs[index] = value;
        match id {
            regs::FINALIZE => sink(Event::Finalize),
            regs::DRAW_ARRAYS | regs::DRAW_ELEMENTS => {
                let began = std::time::Instant::now();
                let draw = self.assemble(guest, id == regs::DRAW_ELEMENTS);
                self.prof[0] += began.elapsed().as_micros() as u64;
                self.draws += 1;
                sink(Event::Draw(Box::new(draw)));
            }
            // the LUT data ports: the entry at the index register, which counts up
            0x1C8..=0x1CF => {
                let config = self.regs[regs::LIGHT_LUT_CONFIG as usize];
                let (index, table) = ((config & 0xFF) as usize, ((config >> 8) & 0x1F) as usize);
                if table < 24 {
                    self.luts[table][index] = value;
                    self.tables[table] = None;
                }
                self.regs[regs::LIGHT_LUT_CONFIG as usize] = (config & !0xFF) | ((index as u32 + 1) & 0xFF);
            }
            0x0E8..=0x0EF => {
                let index = self.regs[regs::FOG_LUT_INDEX as usize] & 0xFFFF;
                self.fog_lut[(index % 128) as usize] = value;
                self.tables[light::FOG_TABLE as usize] = None;
                self.regs[regs::FOG_LUT_INDEX as usize] = (index + 1) & 0xFFFF;
            }
            regs::FIXED_ATTRIB_INDEX => {
                self.fixed_index = (value & 0xF) as usize;
                self.fixed_buffer.clear();
            }
            0x233..=0x235 => {
                self.fixed_buffer.push(value);
                if self.fixed_buffer.len() == 3 {
                    let words = [self.fixed_buffer[0], self.fixed_buffer[1], self.fixed_buffer[2]];
                    if self.fixed_index < 16 {
                        self.fixed[self.fixed_index] = unpack_f24x4(&words);
                    }
                    // index 15 is immediate-mode vertex submission (not used by this path)
                    self.fixed_index += 1;
                    self.fixed_buffer.clear();
                }
            }
            _ => {}
        }
        for channel in 0..2 {
            if id == regs::CMDBUF_JUMP[channel] {
                let size = (self.regs[regs::CMDBUF_SIZE[channel] as usize] & 0x1F_FFFF) * 8;
                let address = (self.regs[regs::CMDBUF_ADDRESS[channel] as usize] & 0x0FFF_FFFF) * 8;
                return Some((address, size));
            }
        }
        for (base, gs) in [(regs::VS_BASE, false), (regs::GS_BASE, true)] {
            if id >= base && id < base + 0x30 {
                let unit = if gs { &mut self.gs } else { &mut self.vs };
                upload(unit, id - base, value);
            }
        }
        None
    }

    fn unit_reg(&self, offset: u16) -> u32 {
        self.regs[(regs::VS_BASE + offset) as usize]
    }

    fn gs_reg(&self, offset: u16) -> u32 {
        self.regs[(regs::GS_BASE + offset) as usize]
    }

    /// a shader unit's uniforms in the shaders' block layout: 96 floats, the 4 int vectors (x and w
    /// unsigned, y and z signed bytes), the bool mask in .x
    fn unit_uniforms(&self, unit: &ShaderUnit, base: u16) -> Vec<[f32; 4]> {
        let reg = |o: u16| self.regs[(base + o) as usize];
        let mut uniforms = unit.floats.clone();
        for i in 0..4 {
            let w = reg(regs::SH_INT + i as u16);
            uniforms.push([(w & 0xFF) as f32, ((w >> 8) & 0xFF) as u8 as i8 as f32, ((w >> 16) & 0xFF) as u8 as i8 as f32, ((w >> 24) & 0xFF) as f32]);
        }
        uniforms.push([(reg(regs::SH_BOOL) & 0xFFFF) as f32, 0.0, 0.0, 0.0]);
        debug_assert_eq!(uniforms.len(), UNIFORM_VEC4S as usize);
        uniforms
    }

    /// a lookup table converted for the shaders (cached until its data is written)
    fn table(&mut self, id: u32) -> Table {
        if let Some(t) = &self.tables[id as usize] {
            return t.clone();
        }
        let pairs: Vec<[f32; 2]> = if id == light::FOG_TABLE {
            self.fog_lut.iter().map(|&w| regs::fog_lut_entry(w)).collect()
        } else {
            self.luts[id as usize].iter().map(|&w| regs::light_lut_entry(w)).collect()
        };
        let table: Table = Arc::new(pairs.chunks(2).map(|p| [p[0][0], p[0][1], p[1][0], p[1][1]]).collect());
        self.tables[id as usize] = Some(table.clone());
        table
    }

    /// the geometry unit's set-up (`gs.rs`) from `0x229-0x254` and the unit at `0x280`
    fn gs_setup(&self) -> gs::Setup {
        let r = &self.regs;
        let config = r[regs::GS_CONFIG as usize];
        let input = self.gs_reg(regs::SH_INPUT_COUNT);
        let code_len = self.gs.code_len.max(1);
        gs::Setup {
            mode: config & 0xFF,
            vs_outputs: (r[regs::VS_OUTPUT_TOTAL_A as usize] & 0xF) as usize + 1,
            gs_inputs: (input & 0xF) as usize + 1,
            input_map: (self.gs_reg(regs::SH_INPUT_MAP_LOW) as u64) | ((self.gs_reg(regs::SH_INPUT_MAP_HIGH) as u64) << 32),
            fixed_vertices: ((config >> 8) & 0xF) as usize + 1,
            start: ((config >> 16) & 0xFF) as usize,
            main_vertices: (r[regs::GS_MAIN_VERTICES as usize] & 0xFF) as usize + 1,
            code: self.gs.code[..code_len].to_vec(),
            desc: self.gs.desc.clone(),
            entry: self.gs_reg(regs::SH_ENTRY) & 0xFFFF,
            output_mask: self.gs_reg(regs::SH_OUTPUT_MASK) & 0xFFFF,
            uniforms: self.unit_uniforms(&self.gs, regs::GS_BASE),
        }
    }

    /// one line naming a geometry set-up (the notes)
    pub fn gs_line(&self) -> String {
        let r = &self.regs;
        format!(
            "gs: 0x229 {:#x}, 0x244 {:#x}, 0x24A {:#x}, 0x252 {:#x}, 0x254 {:#x}, 0x25E {:#x}, unit 0x289 {:#x} 0x28A {:#x} 0x28B {:#x} 0x28C {:#x} 0x28D {:#x}, code {} words",
            r[regs::GEOMETRY_CONFIG as usize],
            r[regs::GS_EXCLUSIVE as usize],
            r[regs::VS_OUTPUT_TOTAL_A as usize],
            r[regs::GS_CONFIG as usize],
            r[regs::GS_MAIN_VERTICES as usize],
            r[regs::PRIMITIVE_CONFIG as usize],
            self.gs_reg(regs::SH_INPUT_COUNT),
            self.gs_reg(regs::SH_ENTRY),
            self.gs_reg(regs::SH_INPUT_MAP_LOW),
            self.gs_reg(regs::SH_INPUT_MAP_HIGH),
            self.gs_reg(regs::SH_OUTPUT_MASK),
            self.gs.code_len
        )
    }

    /// assembles a draw from the current state
    pub fn assemble(&mut self, guest: &dyn Guest, indexed: bool) -> Draw {
        let mut missing = Vec::new();
        let gather_began = std::time::Instant::now();
        let layout = vertex::Layout::decode(&self.regs);
        let indices = vertex::indices(guest, &self.regs, indexed, layout.base);
        let input_map = (self.unit_reg(regs::SH_INPUT_MAP_LOW) as u64) | ((self.unit_reg(regs::SH_INPUT_MAP_HIGH) as u64) << 32);
        let topology = (self.regs[regs::PRIMITIVE_CONFIG as usize] >> 8) & 3;
        let per_index = vertex::gather_inputs(guest, &layout, &self.fixed, input_map, &indices);
        self.prof[1] += gather_began.elapsed().as_micros() as u64;
        // the semantic map of what reaches the rasteriser (the geometry program's outputs when
        // one runs)
        let mut output_map = [0u32; 7];
        for (i, m) in output_map.iter_mut().enumerate() {
            *m = self.regs[regs::VS_OUTPUT_MAP as usize + i];
        }
        let total = (self.regs[regs::VS_OUTPUT_TOTAL as usize] & 7) as usize;
        for m in output_map.iter_mut().skip(total.max(1)) {
            *m = 0x1F1F_1F1F;
        }
        let code_len = self.vs.code_len.max(1);
        let mut vs = VsKey {
            code: crate::shader::pica::trim(&self.vs.code[..code_len], self.unit_reg(regs::SH_ENTRY) & 0xFFFF),
            desc: self.vs.desc.clone(),
            entry: self.unit_reg(regs::SH_ENTRY) & 0xFFFF,
            output_mask: self.unit_reg(regs::SH_OUTPUT_MASK) & 0xFFFF,
            output_map,
        };
        let mut uniforms = self.unit_uniforms(&self.vs, regs::VS_BASE);
        let gs_line = (self.regs[regs::GEOMETRY_CONFIG as usize] & 3 == 2).then(|| self.gs_line());
        let (vertices, gs_ran) = if gs_line.is_some() {
            // the geometry shader: the vertex and geometry programs on the CPU (`gs.rs`)
            let mut setup = self.gs_setup();
            let unit = interp::Unit { code: &vs.code, desc: &vs.desc, entry: vs.entry, uniforms: &uniforms };
            let began = std::time::Instant::now();
            if let (Some(notes), true) = (&self.notes, per_index.len() >= 4096) {
                notes.push(format!("gs draw of {} vertices (mode {}) starting", per_index.len(), setup.mode));
            }
            let (vertices, stats) = gs::run(&unit, vs.output_mask, &mut setup, &per_index, &indices, topology);
            let spent = began.elapsed();
            self.prof[3] += spent.as_micros() as u64;
            if let (Some(notes), true) = (&self.notes, spent.as_millis() >= 20) {
                notes.push(format!(
                    "gs draw: {} vertices, mode {}, {} ms ({} runs, {} emits, {} triangles; vs {} words, gs {} words)",
                    per_index.len(),
                    setup.mode,
                    spent.as_millis(),
                    stats.invocations,
                    stats.emitted,
                    stats.triangles,
                    vs.code.len(),
                    setup.code.len()
                ));
            }
            // b15 stays set after the draw's invocations, as the unit's uniform does
            if stats.invocations > 0 {
                self.regs[(regs::GS_BASE + regs::SH_BOOL) as usize] |= 0x8000;
            }
            vs = gs::passthrough_key(setup.output_mask.count_ones() as usize, output_map);
            uniforms = vec![[0.0; 4]; UNIFORM_VEC4S as usize];
            (vertices, Some((setup.mode, stats)))
        } else {
            // topology 3 without a geometry program is a list (Azahar `primitive_assembly.cpp`)
            (vertex::expand(&per_index, topology), None)
        };
        let r = &self.regs;
        // textures
        let config = r[regs::TEXTURE_CONFIG as usize];
        if config & regs::PROCTEX_ENABLE_BIT != 0 {
            missing.push("procedural texture (unit 3)");
        }
        let mut textures: [Option<Texture>; 3] = [None, None, None];
        let mut frag = vec![[0.0f32; 4]; FRAG_VEC4S as usize];
        let textures_began = std::time::Instant::now();
        for unit in 0..3 {
            let reg = regs::TEXTURE_UNIT[unit] as usize;
            frag[crate::shader::FRAG_BORDER as usize + unit] = rgba_word(r[reg]);
            if config & (1 << unit) == 0 {
                continue;
            }
            let size = r[reg + 1];
            let (height, width) = (size & 0x7FF, (size >> 16) & 0x7FF);
            let params = r[reg + 2];
            let address = (r[reg + 4] & 0x0FFF_FFFF) * 8;
            let format = r[regs::TEXTURE_FORMAT[unit] as usize] & 0xF;
            let kind = (params >> 28) & 7;
            if unit == 0 && !matches!(kind, 0 | 3) {
                missing.push("texture type other than 2D/projection (cube/shadow)");
            }
            if width == 0 || height == 0 || width > 1024 || height > 1024 {
                missing.push("texture with an invalid size");
                continue;
            }
            let key = (address, format, width, height);
            let generation = guest.generation();
            if generation != self.list_generation {
                self.list_textures.clear();
                self.list_generation = generation;
            }
            let (hash, rgba) = match self.list_textures.get(&key) {
                Some((h, rgba)) => (*h, rgba.clone()),
                None => {
                    let mut data = vec![0u8; tex::texture_size(format, width, height)];
                    guest.read(address, &mut data);
                    // decoded once per content: the same address, format, size and bytes reuse the image
                    let hash = content_hash(&data);
                    let rgba = match self.decoded.get(&key) {
                        Some((h, rgba)) if *h == hash => rgba.clone(),
                        _ => {
                            let rgba = Arc::new(tex::decode_texture(format, width, height, &data));
                            if self.decoded.len() >= DECODED_TEXTURES {
                                self.decoded.clear();
                            }
                            self.decoded.insert(key, (hash, rgba.clone()));
                            rgba
                        }
                    };
                    self.list_textures.insert(key, (hash, rgba.clone()));
                    (hash, rgba)
                }
            };
            textures[unit] = Some(Texture {
                address,
                format,
                width,
                height,
                hash,
                rgba,
                mag_linear: params & 2 != 0,
                min_linear: params & 4 != 0,
                wrap_s: (params >> 12) & 7,
                wrap_t: (params >> 8) & 7,
            });
        }
        self.prof[2] += textures_began.elapsed().as_micros() as u64;
        // fragment lighting (Azahar: on unless `0x1C6` bit 0) and fog (`0x0E0` mode 5)
        let lighting = (r[regs::LIGHT_DISABLE as usize] & 1 == 0).then(|| LightKey::decode(r));
        if lighting.is_some() {
            if r[regs::LIGHT_CONFIG0 as usize] & 1 != 0 {
                missing.push("shadowed fragment lighting");
            }
            for (i, c) in light::constants(r).into_iter().enumerate() {
                frag[crate::shader::FRAG_LIGHTS as usize + i] = c;
            }
        }
        let buffer_config = r[regs::TEV_BUFFER_CONFIG as usize];
        let fog = match buffer_config & 7 {
            5 => Some(buffer_config & (1 << 16) != 0),
            0 => None,
            _ => {
                missing.push("gas");
                None
            }
        };
        if fog.is_some() {
            frag[crate::shader::FRAG_FOG as usize] = rgba_word(r[regs::FOG_COLOR as usize]);
        }
        let mut stages = [Stage::default(); 6];
        for (i, s) in stages.iter_mut().enumerate() {
            let at = regs::TEV_STAGE[i] as usize;
            *s = Stage { sources: r[at], operands: r[at + 1], ops: r[at + 2], scale: r[at + 4] };
            frag[i] = rgba_word(r[at + 3]);
        }
        frag[crate::shader::FRAG_BUFFER_COLOR as usize] = rgba_word(r[regs::TEV_BUFFER_COLOR as usize]);
        let alpha = r[regs::ALPHA_TEST as usize];
        frag[crate::shader::FRAG_DEPTH as usize] = [
            f24(r[regs::DEPTH_SCALE as usize]),
            f24(r[regs::DEPTH_OFFSET as usize]),
            ((alpha >> 8) & 0xFF) as f32 / 255.0,
            0.0,
        ];
        let fs = FsKey {
            stages,
            buffer_update: (buffer_config >> 8) & 0xFF,
            textures: (0..3).filter(|&u| textures[u].is_some()).fold(0, |m, u| m | (1 << u)),
            tex2_uses_tc1: config & (1 << 13) != 0,
            tex0_type: (r[regs::TEXTURE_UNIT[0] as usize + 2] >> 28) & 7,
            alpha_test: (alpha & 1 != 0).then_some((alpha >> 4) & 7),
            lighting,
            fog,
            w_buffer: r[regs::DEPTHMAP_ENABLE as usize] & 1 == 0,
        };
        // fixed function
        let corner = r[regs::VIEWPORT_CORNER as usize];
        let sign10 = |v: u32| ((v as i32) << 22 >> 22) as f32;
        let viewport = [
            sign10(corner & 0x3FF),
            sign10((corner >> 16) & 0x3FF),
            2.0 * f24(r[regs::VIEWPORT_WIDTH as usize]),
            2.0 * f24(r[regs::VIEWPORT_HEIGHT as usize]),
        ];
        let scissor = match r[regs::SCISSOR_MODE as usize] & 3 {
            0 => None,
            mode => {
                if mode == 1 {
                    missing.push("exclusive scissor");
                }
                let (lo, hi) = (r[regs::SCISSOR_MIN as usize], r[regs::SCISSOR_MAX as usize]);
                Some([lo & 0x3FF, (lo >> 16) & 0x3FF, hi & 0x3FF, (hi >> 16) & 0x3FF])
            }
        };
        let depth_color = r[regs::DEPTH_COLOR_MASK as usize];
        let allow_color = r[regs::COLOR_BUFFER_WRITE as usize] != 0;
        let allow_depth = r[regs::DEPTH_BUFFER_WRITE as usize] != 0;
        let color_op = r[regs::COLOR_OPERATION as usize];
        let blend = if color_op & 0x100 != 0 {
            let b = r[regs::BLEND_FUNC as usize];
            Some([b & 7, (b >> 8) & 7, (b >> 16) & 0xF, (b >> 20) & 0xF, (b >> 24) & 0xF, (b >> 28) & 0xF])
        } else {
            if r[regs::LOGIC_OP as usize] & 0xF != 3 {
                missing.push("logic op other than copy");
            }
            None
        };
        let stencil_test = r[regs::STENCIL_TEST as usize];
        let stencil_op = r[regs::STENCIL_OP as usize];
        let stencil = (stencil_test & 1 != 0).then_some([
            (stencil_test >> 4) & 7,
            (stencil_test >> 16) & 0xFF,
            (stencil_test >> 24) & 0xFF,
            (stencil_test >> 8) & 0xFF,
            stencil_op & 7,
            (stencil_op >> 4) & 7,
            (stencil_op >> 8) & 7,
        ]);
        let raster = Raster {
            cull: r[regs::CULL_MODE as usize] & 3,
            viewport,
            scissor,
            depth_test: (depth_color & 1 != 0).then_some((depth_color >> 4) & 7),
            depth_write: depth_color & 0x1000 != 0 && allow_depth,
            color_mask: if allow_color { (depth_color >> 8) & 0xF } else { 0 },
            blend,
            blend_color: rgba_word(r[regs::BLEND_COLOR as usize]),
            stencil,
        };
        let (width, height) = regs::framebuffer_size(r[regs::FRAMEBUFFER_SIZE as usize]);
        let target = Target {
            color: (r[regs::COLOR_ADDRESS as usize] & 0x0FFF_FFFF) * 8,
            color_format: (r[regs::COLOR_FORMAT as usize] >> 16) & 7,
            depth: (r[regs::DEPTH_ADDRESS as usize] & 0x0FFF_FFFF) * 8,
            depth_format: r[regs::DEPTH_FORMAT as usize] & 3,
            width,
            height,
        };
        let mut ids = fs.lighting.map_or_else(Vec::new, |l| l.tables());
        if fs.fog.is_some() {
            ids.push(light::FOG_TABLE);
        }
        let tables = ids.into_iter().map(|id| (id, self.table(id))).collect();
        Draw { vertices, vs, uniforms, fs, frag, textures, raster, target, missing, tables, topology, gs: gs_ran, gs_line }
    }
}

/// at most this many decoded textures are kept (all dropped when full)
const DECODED_TEXTURES: usize = 2048;

/// a 64-bit hash of a texture's guest bytes (8 bytes a step, multiply-rotate mixing)
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = bytes.len() as u64;
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h.rotate_left(5) ^ w).wrapping_mul(0x51_7CC1_B727_220A_95);
    }
    for &b in chunks.remainder() {
        h = (h.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7CC1_B727_220A_95);
    }
    h
}

/// an RGBA byte word (r in bits 0-7) as floats
pub fn rgba_word(w: u32) -> [f32; 4] {
    [(w & 0xFF) as f32 / 255.0, ((w >> 8) & 0xFF) as f32 / 255.0, ((w >> 16) & 0xFF) as f32 / 255.0, (w >> 24) as f32 / 255.0]
}

/// a shader unit's upload registers
fn upload(unit: &mut ShaderUnit, offset: u16, value: u32) {
    match offset {
        regs::SH_FLOAT_INDEX => {
            unit.float_index = (value & 0xFF) as usize;
            unit.float_buffer.clear();
            // bit 31: 32-bit floats (four words), else float24 (three)
            unit.float_buffer.reserve(if value >> 31 != 0 { 4 } else { 3 });
            unit.float_buffer.push(value >> 31);
        }
        o if (regs::SH_FLOAT_DATA..regs::SH_FLOAT_DATA + 8).contains(&o) => {
            if unit.float_buffer.is_empty() {
                unit.float_buffer.push(0);
            }
            unit.float_buffer.push(value);
            let f32_mode = unit.float_buffer[0] != 0;
            let need = if f32_mode { 5 } else { 4 };
            if unit.float_buffer.len() == need {
                let value = if f32_mode {
                    let w = &unit.float_buffer[1..5];
                    [f32::from_bits(w[3]), f32::from_bits(w[2]), f32::from_bits(w[1]), f32::from_bits(w[0])]
                } else {
                    unpack_f24x4(&[unit.float_buffer[1], unit.float_buffer[2], unit.float_buffer[3]])
                };
                if unit.float_index < 96 {
                    unit.floats[unit.float_index] = value;
                }
                unit.float_index += 1;
                unit.float_buffer.truncate(1);
            }
        }
        regs::SH_CODE_INDEX => unit.code_index = (value & 0xFFF) as usize,
        o if (regs::SH_CODE_DATA..regs::SH_CODE_DATA + 8).contains(&o) => {
            if unit.code_index < unit.code.len() {
                unit.code[unit.code_index] = value;
                unit.code_len = unit.code_len.max(unit.code_index + 1);
            }
            unit.code_index += 1;
        }
        regs::SH_DESC_INDEX => unit.desc_index = (value & 0x7F) as usize,
        o if (regs::SH_DESC_DATA..regs::SH_DESC_DATA + 8).contains(&o) => {
            if unit.desc_index < unit.desc.len() {
                unit.desc[unit.desc_index] = value;
            }
            unit.desc_index += 1;
        }
        _ => {}
    }
}
