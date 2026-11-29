//! Shaders: the PICA vertex program -> GLSL (`pica`), the TEV combiner configuration -> fragment
//! GLSL (`tev`), and GLSL -> SPIR-V in process (naga's GLSL front end and SPIR-V back end).
//!
//! Both stages read one storage buffer of vec4s (binding 0) at offsets passed as push constants:
//! `vbase` the draw's vertex inputs (16 vec4 per vertex), `ubase` the vertex program's uniforms
//! (96 float, then 4 int as vec4, then the bool mask in .x), `tbase` the fragment constants.

pub mod interp;
pub mod light;
pub mod pica;
pub mod tev;
pub mod transfer;

/// the vec4 offsets inside a uniform block
pub const UNIFORM_INTS: u32 = 96;
pub const UNIFORM_BOOLS: u32 = 100;
pub const UNIFORM_VEC4S: u32 = 101;
/// the fragment constant block: 6 TEV constants, the buffer colour, (depth scale, depth offset,
/// alpha reference, -), 3 border colours, the 8 lights (7 vec4 each) and the global ambient, the
/// table offsets (25 floats: 24 lighting LUTs, the fog LUT), the fog colour
pub const FRAG_BUFFER_COLOR: u32 = 6;
pub const FRAG_DEPTH: u32 = 7;
pub const FRAG_BORDER: u32 = 8;
pub const FRAG_LIGHTS: u32 = 11;
pub const FRAG_LUTS: u32 = FRAG_LIGHTS + 8 * light::LIGHT_VEC4S + 1;
pub const FRAG_FOG: u32 = FRAG_LUTS + 7;
pub const FRAG_VEC4S: u32 = FRAG_FOG + 1;

/// the shared declarations of both stages
pub const PRELUDE: &str = "#version 450
layout(set = 0, binding = 0, std430) readonly buffer Data { vec4 data[]; };
layout(push_constant) uniform Push { uint vbase; uint ubase; uint tbase; uint pad; } pc_;
";

/// the varyings: colour, tc0.xy + tc1.xy, tc2.xy + tc0.w, view, quaternion
pub const VARYINGS: [&str; 5] = ["v_color", "v_tc01", "v_tc2w", "v_view", "v_quat"];

/// GLSL -> SPIR-V words (naga), validated
pub fn compile(source: &str, stage: naga::ShaderStage) -> Result<Vec<u32>, String> {
    let mut frontend = naga::front::glsl::Frontend::default();
    let module = frontend
        .parse(&naga::front::glsl::Options::from(stage), source)
        .map_err(|e| format!("glsl: {}", e.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("validate: {}", e.emit_to_string(source)))?;
    let options = naga::back::spv::Options {
        lang_version: (1, 3),
        // the y flip and depth convention are the generated code's own (no wgpu adjustments)
        flags: naga::back::spv::WriterFlags::empty(),
        ..Default::default()
    };
    naga::back::spv::write_vec(&module, &info, &options, None).map_err(|e| format!("spv: {e}"))
}

/// a 64-bit FNV-1a over words (shader and pipeline keys)
pub fn hash_words(words: impl IntoIterator<Item = u32>) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for word in words {
        for byte in word.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    hash
}
