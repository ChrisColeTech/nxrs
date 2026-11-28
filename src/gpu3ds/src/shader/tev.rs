//! The fragment stage: the six TEV combiner stages (3dbrew `GPU/Internal Registers` TEV; the
//! semantics as Citra/Azahar's GLSL generator models them, including the one-stage-delayed combiner
//! buffer), texture sampling for units 0-2, the alpha test, and the PICA depth (scale/offset).

use super::light::{self, LightKey};
use super::{FRAG_BORDER, FRAG_BUFFER_COLOR, FRAG_DEPTH, FRAG_FOG, PRELUDE};
use std::fmt::Write;

/// one combiner stage's registers
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Stage {
    pub sources: u32,
    pub operands: u32,
    pub ops: u32,
    pub scale: u32,
}

/// what a fragment shader depends on (constants come from the buffer, not the key)
#[derive(Clone, Debug, Default, Hash, PartialEq, Eq)]
pub struct FsKey {
    pub stages: [Stage; 6],
    /// `0x0E0` bits 8-15 (buffer update flags)
    pub buffer_update: u32,
    /// the texture units in use (bits 0-2)
    pub textures: u32,
    /// unit 2 samples with texture coordinate 1 (`0x080` bit 13)
    pub tex2_uses_tc1: bool,
    /// unit 0's type (`params` bits 28-30): 0 2D, 3 projection; others are a gap
    pub tex0_type: u32,
    /// alpha test: enable + function
    pub alpha_test: Option<u32>,
    /// fragment lighting (`0x1C6` bit 0 clear): primary and secondary colour, TEV sources 1 and 2
    pub lighting: Option<LightKey>,
    /// fog (`0x0E0` mode 5) with its flip bit (16)
    pub fog: Option<bool>,
    /// W-buffered depth (`0x06D` bit 0 clear)
    pub w_buffer: bool,
}

fn color_source(source: u32) -> &'static str {
    match source {
        0 => "v_color",
        1 => "primary_",
        2 => "secondary_",
        3 => "tex0",
        4 => "tex1",
        5 => "tex2",
        6 => "vec4(0.0)",
        0xD => "buffer_",
        0xE => "konst",
        _ => "last",
    }
}

fn color_modifier(modifier: u32, src: &str) -> String {
    match modifier {
        0 => format!("{src}.rgb"),
        1 => format!("(vec3(1.0) - {src}.rgb)"),
        2 => format!("{src}.aaa"),
        3 => format!("(vec3(1.0) - {src}.aaa)"),
        4 => format!("{src}.rrr"),
        5 => format!("(vec3(1.0) - {src}.rrr)"),
        8 => format!("{src}.ggg"),
        9 => format!("(vec3(1.0) - {src}.ggg)"),
        12 => format!("{src}.bbb"),
        13 => format!("(vec3(1.0) - {src}.bbb)"),
        _ => format!("{src}.rgb"),
    }
}

fn alpha_modifier(modifier: u32, src: &str) -> String {
    match modifier {
        0 => format!("{src}.a"),
        1 => format!("(1.0 - {src}.a)"),
        2 => format!("{src}.r"),
        3 => format!("(1.0 - {src}.r)"),
        4 => format!("{src}.g"),
        5 => format!("(1.0 - {src}.g)"),
        6 => format!("{src}.b"),
        _ => format!("(1.0 - {src}.b)"),
    }
}

fn combine(op: u32, a: &str, b: &str, c: &str, one: &str, half: &str, zero: &str) -> String {
    match op {
        0 => a.to_owned(),
        1 => format!("{a} * {b}"),
        2 => format!("min({a} + {b}, {one})"),
        3 => format!("clamp({a} + {b} - {half}, {zero}, {one})"),
        4 => format!("{a} * {c} + {b} * ({one} - {c})"),
        5 => format!("max({a} - {b}, {zero})"),
        8 => format!("min({a} * {b} + {c}, {one})"),
        9 => format!("min({a} + {b}, {one}) * {c}"),
        _ => a.to_owned(),
    }
}

fn scale_of(bits: u32) -> &'static str {
    match bits & 3 {
        1 => "2.0",
        2 => "4.0",
        _ => "1.0",
    }
}

/// the fragment stage's GLSL
pub fn fragment_glsl(key: &FsKey) -> String {
    let mut out = String::from(PRELUDE);
    for (i, name) in super::VARYINGS.iter().enumerate() {
        let _ = writeln!(out, "layout(location = {i}) in vec4 {name};");
    }
    out.push_str("layout(location = 0) out vec4 frag_color;\n");
    for unit in 0..3 {
        let _ = writeln!(out, "layout(set = 0, binding = {}) uniform texture2D t{unit};", 1 + unit);
        let _ = writeln!(out, "layout(set = 0, binding = {}) uniform sampler s{unit};", 4 + unit);
    }
    out.push_str("vec4 fc(uint n) { return data[pc_.tbase + n]; }\n");
    if key.lighting.is_some() || key.fog.is_some() {
        out.push_str(&light::helpers());
    }
    out.push_str("void main() {\n");
    // texture units: memory row 0 is t = 1, so v = 1 - t
    let tc0 = if key.tex0_type == 3 { "(v_tc01.xy / v_tc2w.z)" } else { "v_tc01.xy" };
    let coords = [tc0.to_owned(), "v_tc01.zw".to_owned(), if key.tex2_uses_tc1 { "v_tc01.zw" } else { "v_tc2w.xy" }.to_owned()];
    for unit in 0..3 {
        if key.textures & (1 << unit) != 0 {
            let _ = writeln!(
                out,
                "    vec2 uv{unit} = {}; vec4 tex{unit} = texture(sampler2D(t{unit}, s{unit}), vec2(uv{unit}.x, 1.0 - uv{unit}.y));",
                coords[unit]
            );
        } else {
            let _ = writeln!(out, "    vec4 tex{unit} = fc({}u + {unit}u);", FRAG_BORDER);
        }
    }
    match &key.lighting {
        Some(lighting) => light::lighting_glsl(lighting, &mut out),
        None => out.push_str("    vec4 primary_ = vec4(0.0); vec4 secondary_ = vec4(0.0);\n"),
    }
    let _ = writeln!(out, "    vec4 last = vec4(0.0); vec4 buffer_ = vec4(0.0); vec4 next_buffer = fc({FRAG_BUFFER_COLOR}u);");
    for (i, stage) in key.stages.iter().enumerate() {
        let src = |n: u32| (stage.sources >> (4 * n)) & 0xF;
        let asrc = |n: u32| (stage.sources >> (16 + 4 * n)) & 0xF;
        let cmod = |n: u32| (stage.operands >> (4 * n)) & 0xF;
        let amod = |n: u32| (stage.operands >> (12 + 4 * n)) & 0x7;
        let cop = stage.ops & 0xF;
        let aop = (stage.ops >> 16) & 0xF;
        let _ = writeln!(out, "    {{ vec4 konst = fc({i}u);");
        let c: Vec<String> = (0..3).map(|n| color_modifier(cmod(n), color_source(src(n)))).collect();
        let a: Vec<String> = (0..3).map(|n| alpha_modifier(amod(n), color_source(asrc(n)))).collect();
        let color = match cop {
            6 | 7 => format!("vec3(min(dot({} - vec3(0.5), {} - vec3(0.5)) * 4.0, 1.0))", c[0], c[1]),
            op => combine(op, &c[0], &c[1], &c[2], "vec3(1.0)", "vec3(0.5)", "vec3(0.0)"),
        };
        let alpha = if cop == 7 {
            "color_out.r".to_owned()
        } else {
            match aop {
                6 | 7 => format!("min(dot(vec3({} - 0.5), vec3({} - 0.5)) * 4.0, 1.0)", a[0], a[1]),
                op => combine(op, &a[0], &a[1], &a[2], "1.0", "0.5", "0.0"),
            }
        };
        let _ = writeln!(out, "      vec3 color_out = clamp({color}, vec3(0.0), vec3(1.0));");
        let _ = writeln!(out, "      float alpha_out = clamp({alpha}, 0.0, 1.0);");
        let _ = writeln!(
            out,
            "      last = clamp(vec4(color_out * {}, alpha_out * {}), vec4(0.0), vec4(1.0)); }}",
            scale_of(stage.scale),
            scale_of(stage.scale >> 16)
        );
        out.push_str("    buffer_ = next_buffer;\n");
        if i < 4 {
            if key.buffer_update & (1 << i) != 0 {
                out.push_str("    next_buffer.rgb = last.rgb;\n");
            }
            if key.buffer_update & (1 << (4 + i)) != 0 {
                out.push_str("    next_buffer.a = last.a;\n");
            }
        }
    }
    if let Some(func) = key.alpha_test {
        let reference = format!("fc({FRAG_DEPTH}u).z");
        match crate::regs::compare_glsl(func) {
            Some(op) => {
                let _ = writeln!(out, "    if (!(last.a {op} {reference})) {{ discard; }}");
            }
            // "never": every fragment fails (a runtime-true test: naga rejects code after a bare discard)
            None if func & 7 == 0 => out.push_str("    if (gl_FragCoord.z >= -1.0) { discard; }\n"),
            None => {}
        }
    }
    // the PICA depth (Azahar's SPIR-V generator): z/w is in [-1, 0] and the vertex stage negated z,
    // so z/w = -gl_FragCoord.z; W-buffering (`0x06D` bit 0 clear) divides by gl_FragCoord.w
    let _ = writeln!(out, "    vec4 depth = fc({FRAG_DEPTH}u);\n    float z_depth = -gl_FragCoord.z * depth.x + depth.y;");
    if key.w_buffer {
        out.push_str("    z_depth /= gl_FragCoord.w;\n");
    }
    // fog (Azahar's generator): the depth indexes the 128-entry fog LUT, the colour mixes in
    if let Some(flip) = key.fog {
        let index = if flip { "(1.0 - z_depth) * 128.0" } else { "z_depth * 128.0" };
        let _ = writeln!(
            out,
            "    {{ float fog_index = {index}; float fog_i = clamp(floor(fog_index), 0.0, 127.0); float fog_f = fog_index - fog_i;
      vec2 fe = lut_entry({}u, int(fog_i)); float fog_factor = clamp(fe.x + fe.y * fog_f, 0.0, 1.0);
      last.rgb = mix(fc({FRAG_FOG}u).rgb, last.rgb, fog_factor); }}",
            light::FOG_TABLE
        );
    }
    out.push_str("    gl_FragDepth = clamp(z_depth, 0.0, 1.0);\n    frag_color = last;\n}\n");
    out
}
