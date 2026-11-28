//! PICA fragment lighting (Azahar `regs_lighting.h` and its GLSL generator's lighting part;
//! 3dbrew `GPU/Internal Registers` 0x140-0x1D9): up to 8 light sources in the slots `0x1D9` names,
//! the 24 lookup tables (distribution 0/1, Fresnel, reflection R/G/B, spot and distance
//! attenuation per light), the LUT input/abs/scale selection, the per-configuration LUT support,
//! normal/tangent maps, clamped highlights and the Fresnel alpha. The result is the primary
//! (diffuse) and secondary (specular) fragment colour, TEV sources 1 and 2.
//!
//! The light constants are in the draw's fragment block (`FRAG_LIGHTS`, 7 vec4 a light, then the
//! global ambient); the tables in the data buffer, two entries (value, difference) a vec4, their
//! offsets in the fragment block (`FRAG_LUTS`, one float per table id: 0-23 lighting, 24 fog).

use super::{FRAG_LIGHTS, FRAG_LUTS};
use crate::regs;
use std::fmt::Write;

/// table ids (Azahar `LightingSampler`)
pub const D0: u32 = 0;
pub const D1: u32 = 1;
pub const FR: u32 = 3;
pub const RB: u32 = 4;
pub const RG: u32 = 5;
pub const RR: u32 = 6;
pub const SP: u32 = 8;
pub const DA: u32 = 16;
pub const FOG_TABLE: u32 = 24;
pub const TABLES: usize = 25;
/// vec4s a light takes in the fragment block
pub const LIGHT_VEC4S: u32 = 7;

/// one LUT's selection: enabled, abs input, input (NH VH NV LN SP CP), scale code
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Lut {
    pub enable: bool,
    pub abs: bool,
    pub input: u32,
    pub scale: u32,
}

/// one light slot
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Slot {
    pub num: u32,
    pub directional: bool,
    pub two_sided: bool,
    pub geo0: bool,
    pub geo1: bool,
    pub spot: bool,
    pub dist: bool,
}

/// what the lighting code depends on
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct LightKey {
    pub count: u32,
    pub slots: [Slot; 8],
    pub config: u32,
    pub bump_mode: u32,
    pub bump_selector: u32,
    pub bump_renorm: bool,
    pub clamp_highlights: bool,
    pub primary_alpha: bool,
    pub secondary_alpha: bool,
    /// d0, d1, sp, fr, rb, rg, rr (the `0x1D0-0x1D2` field order)
    pub luts: [Lut; 7],
}

/// the order of `LightKey::luts`
const LUT_D0: usize = 0;
const LUT_D1: usize = 1;
const LUT_SP: usize = 2;
const LUT_FR: usize = 3;
const LUT_RB: usize = 4;
const LUT_RG: usize = 5;
const LUT_RR: usize = 6;

impl LightKey {
    /// from the register file (lighting enabled: `0x1C6` bit 0 clear)
    pub fn decode(r: &[u32]) -> LightKey {
        let config0 = r[regs::LIGHT_CONFIG0 as usize];
        let config1 = r[regs::LIGHT_CONFIG1 as usize];
        let abs = r[regs::LIGHT_LUT_ABS as usize];
        let input = r[regs::LIGHT_LUT_INPUT as usize];
        let scale = r[regs::LIGHT_LUT_SCALE as usize];
        let slots_word = r[regs::LIGHT_SLOTS as usize];
        let count = (r[regs::LIGHT_MAX_INDEX as usize] & 7) + 1;
        // the disable bit per LUT in config1 (sp has none: per light)
        let disabled = [16, 17, 0xFF, 19, 22, 21, 20];
        let mut luts = [Lut::default(); 7];
        for (i, lut) in luts.iter_mut().enumerate() {
            *lut = Lut {
                enable: disabled[i] == 0xFF || config1 & (1 << disabled[i]) == 0,
                abs: abs & (1 << (4 * i + 1)) == 0,
                input: (input >> (4 * i)) & 7,
                scale: (scale >> (4 * i)) & 7,
            };
        }
        let mut slots = [Slot::default(); 8];
        for (i, slot) in slots.iter_mut().enumerate().take(count as usize) {
            let num = (slots_word >> (4 * i)) & 7;
            let config = r[(regs::LIGHT_SOURCE + 0x10 * num as u16 + 9) as usize];
            *slot = Slot {
                num,
                directional: config & 1 != 0,
                two_sided: config & 2 != 0,
                geo0: config & 4 != 0,
                geo1: config & 8 != 0,
                spot: config1 & (1 << (8 + num)) == 0,
                dist: config1 & (1 << (24 + num)) == 0,
            };
        }
        LightKey {
            count,
            slots,
            config: (config0 >> 4) & 0xF,
            bump_mode: (config0 >> 28) & 3,
            bump_selector: (config0 >> 22) & 3,
            bump_renorm: config0 & (1 << 30) == 0,
            clamp_highlights: config0 & (1 << 27) != 0,
            primary_alpha: config0 & (1 << 2) != 0,
            secondary_alpha: config0 & (1 << 3) != 0,
            luts,
        }
    }

    /// the tables this key reads
    pub fn tables(&self) -> Vec<u32> {
        let mut t = Vec::new();
        let mut add = |id: u32| {
            if !t.contains(&id) {
                t.push(id);
            }
        };
        for (i, table) in [(LUT_D0, D0), (LUT_D1, D1), (LUT_FR, FR), (LUT_RB, RB), (LUT_RG, RG), (LUT_RR, RR)] {
            if self.luts[i].enable && supported(self.config, table) {
                add(table);
            }
        }
        for slot in &self.slots[..self.count.min(8) as usize] {
            if slot.spot && supported(self.config, SP) {
                add(SP + slot.num);
            }
            if slot.dist {
                add(DA + slot.num);
            }
        }
        t
    }
}

/// whether a lighting configuration has a table (Azahar `IsLightingSamplerSupported`; config 7 is 8)
pub fn supported(config: u32, table: u32) -> bool {
    match table {
        D0 => config != 1,
        D1 => !matches!(config, 0 | 1 | 5),
        FR => !matches!(config, 0 | 2 | 4),
        RR => config != 3,
        RG | RB => matches!(config, 4 | 5 | 8),
        _ => !matches!(config, 2 | 3),
    }
}

/// the LUT scale code as a factor
pub fn scale(code: u32) -> f32 {
    match code {
        1 => 2.0,
        2 => 4.0,
        3 => 8.0,
        6 => 0.25,
        7 => 0.5,
        _ => 1.0,
    }
}

/// a table's lookup on the CPU, as the generated GLSL does it (tests): `entries` are (value,
/// difference) pairs; `abs` inputs index [0, 1] by 256, signed inputs [-1, 1) by 128 (two's
/// complement halves)
pub fn lookup(entries: &[[f32; 2]], pos: f32, abs: bool) -> f32 {
    let (index, delta) = if abs {
        let i = ((pos * 256.0) as i32).clamp(0, 255);
        (i, pos * 256.0 - i as f32)
    } else {
        let i = ((pos * 128.0) as i32).clamp(-128, 127);
        (if i < 0 { i + 256 } else { i }, pos * 128.0 - i as f32)
    };
    let e = entries[index as usize];
    e[0] + e[1] * delta
}

/// the light constants of the fragment block: per light (spec0, spec1, diffuse, ambient,
/// position, spot direction, (dist bias, dist scale)), then the global ambient
pub fn constants(r: &[u32]) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(8 * LIGHT_VEC4S as usize + 1);
    for light in 0..8u16 {
        let at = |o: u16| r[(regs::LIGHT_SOURCE + 0x10 * light + o) as usize];
        let spot = |w: u32, shift: u32| (((w >> shift) as i32) << 19 >> 19) as f32 / 2047.0;
        out.push(regs::light_color(at(0)));
        out.push(regs::light_color(at(1)));
        out.push(regs::light_color(at(2)));
        out.push(regs::light_color(at(3)));
        out.push([regs::f16(at(4) & 0xFFFF), regs::f16(at(4) >> 16), regs::f16(at(5) & 0xFFFF), 0.0]);
        out.push([spot(at(6), 0), spot(at(6), 16), spot(at(7), 0), 0.0]);
        out.push([regs::f20(at(0xA)), regs::f20(at(0xB)), 0.0, 0.0]);
    }
    out.push(regs::light_color(r[regs::LIGHT_GLOBAL_AMBIENT as usize]));
    out
}

/// the GLSL helpers (before `main`): table lookups and the quaternion rotation
pub fn helpers() -> String {
    format!(
        "vec2 lut_entry(uint t, int i) {{ vec4 o = data[pc_.tbase + {FRAG_LUTS}u + t / 4u]; vec4 e = data[uint(o[t % 4u]) + uint(i >> 1)]; return (i & 1) == 0 ? e.xy : e.zw; }}
float lut_u(uint t, float pos) {{ int i = clamp(int(pos * 256.0), 0, 255); float d = pos * 256.0 - float(i); vec2 e = lut_entry(t, i); return e.x + e.y * d; }}
float lut_s(uint t, float pos) {{ int i = clamp(int(pos * 128.0), -128, 127); float d = pos * 128.0 - float(i); if (i < 0) {{ i += 256; }} vec2 e = lut_entry(t, i); return e.x + e.y * d; }}
vec3 qrot(vec4 q, vec3 v) {{ return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v); }}
"
    )
}

/// the lighting code inside `main` (textures sampled before it): sets `primary_` and `secondary_`
pub fn lighting_glsl(key: &LightKey, out: &mut String) {
    out.push_str(
        "    vec4 diffuse_sum = vec4(0.0, 0.0, 0.0, 1.0); vec4 specular_sum = vec4(0.0, 0.0, 0.0, 1.0);
    vec3 light_vector = vec3(0.0); vec3 refl_value = vec3(0.0); vec3 spot_dir = vec3(0.0); vec3 half_vector = vec3(0.0);
    float dot_product = 0.0; float clamp_highlights = 1.0; float geo_factor = 1.0;
    vec3 view = v_view.xyz;
",
    );
    let perturbation = format!("2.0 * tex{}.rgb - 1.0", key.bump_selector.min(2));
    match key.bump_mode {
        1 => {
            let _ = writeln!(out, "    vec3 surface_normal = {perturbation};");
            if key.bump_renorm {
                out.push_str("    surface_normal.z = sqrt(max(1.0 - (surface_normal.x * surface_normal.x + surface_normal.y * surface_normal.y), 0.0));\n");
            }
            out.push_str("    vec3 surface_tangent = vec3(1.0, 0.0, 0.0);\n");
        }
        2 => {
            let _ = writeln!(out, "    vec3 surface_tangent = {perturbation};");
            out.push_str("    vec3 surface_normal = vec3(0.0, 0.0, 1.0);\n");
        }
        _ => out.push_str("    vec3 surface_normal = vec3(0.0, 0.0, 1.0); vec3 surface_tangent = vec3(1.0, 0.0, 0.0);\n"),
    }
    out.push_str(
        "    vec4 nq = normalize(v_quat);
    vec3 normal = qrot(nq, surface_normal);
    vec3 tangent = qrot(nq, surface_tangent);
",
    );
    let lut_value = |table: u32, lut: &Lut, two_sided: bool| -> String {
        let index = match lut.input {
            0 => "dot(normal, normalize(half_vector))".to_owned(),
            1 => "dot(normalize(view), normalize(half_vector))".to_owned(),
            2 => "dot(normal, normalize(view))".to_owned(),
            3 => "dot(light_vector, normal)".to_owned(),
            4 => "dot(light_vector, spot_dir)".to_owned(),
            5 if key.config == 8 => {
                "dot(normalize(half_vector) - normal * dot(normal, normalize(half_vector)), tangent)".to_owned()
            }
            _ => "0.0".to_owned(),
        };
        let value = if lut.abs {
            let index = if two_sided { format!("abs({index})") } else { format!("max({index}, 0.0)") };
            format!("lut_u({table}u, {index})")
        } else {
            format!("lut_s({table}u, {index})")
        };
        format!("({:?} * {value})", scale(lut.scale))
    };
    let count = key.count.clamp(1, 8) as usize;
    for (i, slot) in key.slots[..count].iter().enumerate() {
        let base = FRAG_LIGHTS + LIGHT_VEC4S * slot.num;
        let c = |o: u32| format!("fc({}u)", base + o);
        let (spec0, spec1, diffuse, ambient, position, spot, atten) = (c(0), c(1), c(2), c(3), c(4), c(5), c(6));
        if slot.directional {
            let _ = writeln!(out, "    light_vector = normalize({position}.xyz);");
        } else {
            let _ = writeln!(out, "    light_vector = normalize({position}.xyz + view);");
        }
        let _ = writeln!(out, "    spot_dir = {spot}.xyz;\n    half_vector = normalize(view) + light_vector;");
        let _ = writeln!(
            out,
            "    dot_product = {};",
            if slot.two_sided { "abs(dot(light_vector, normal))" } else { "max(dot(light_vector, normal), 0.0)" }
        );
        if key.clamp_highlights {
            out.push_str("    clamp_highlights = sign(dot_product);\n");
        }
        let spot_atten = if slot.spot && supported(key.config, SP) {
            lut_value(SP + slot.num, &key.luts[LUT_SP], slot.two_sided)
        } else {
            "1.0".to_owned()
        };
        let dist_atten = if slot.dist {
            format!("lut_u({}u, clamp({atten}.y * length(-view - {position}.xyz) + {atten}.x, 0.0, 1.0))", DA + slot.num)
        } else {
            "1.0".to_owned()
        };
        if slot.geo0 || slot.geo1 {
            out.push_str("    geo_factor = dot(half_vector, half_vector);\n    geo_factor = geo_factor == 0.0 ? 0.0 : min(dot_product / geo_factor, 1.0);\n");
        }
        let lut_or_one = |li: usize, table: u32| {
            if key.luts[li].enable && supported(key.config, table) {
                lut_value(table, &key.luts[li], slot.two_sided)
            } else {
                "1.0".to_owned()
            }
        };
        let mut specular_0 = format!("({} * {spec0}.rgb)", lut_or_one(LUT_D0, D0));
        if slot.geo0 {
            specular_0 = format!("({specular_0} * geo_factor)");
        }
        let _ = writeln!(out, "    refl_value.r = {};", lut_or_one(LUT_RR, RR));
        if key.luts[LUT_RG].enable && supported(key.config, RG) {
            let _ = writeln!(out, "    refl_value.g = {};", lut_value(RG, &key.luts[LUT_RG], slot.two_sided));
        } else {
            out.push_str("    refl_value.g = refl_value.r;\n");
        }
        if key.luts[LUT_RB].enable && supported(key.config, RB) {
            let _ = writeln!(out, "    refl_value.b = {};", lut_value(RB, &key.luts[LUT_RB], slot.two_sided));
        } else {
            out.push_str("    refl_value.b = refl_value.r;\n");
        }
        let mut specular_1 = format!("({} * refl_value * {spec1}.rgb)", lut_or_one(LUT_D1, D1));
        if slot.geo1 {
            specular_1 = format!("({specular_1} * geo_factor)");
        }
        // Fresnel: only the last slot
        if i == count - 1 && key.luts[LUT_FR].enable && supported(key.config, FR) {
            let value = lut_value(FR, &key.luts[LUT_FR], slot.two_sided);
            if key.primary_alpha {
                let _ = writeln!(out, "    diffuse_sum.a = {value};");
            }
            if key.secondary_alpha {
                let _ = writeln!(out, "    specular_sum.a = {value};");
            }
        }
        let _ = writeln!(
            out,
            "    diffuse_sum.rgb += (({diffuse}.rgb * dot_product) + {ambient}.rgb) * {dist_atten} * {spot_atten};"
        );
        let _ = writeln!(
            out,
            "    specular_sum.rgb += ({specular_0} + {specular_1}) * clamp_highlights * {dist_atten} * {spot_atten};"
        );
    }
    let _ = writeln!(
        out,
        "    diffuse_sum.rgb += fc({}u).rgb;\n    vec4 primary_ = clamp(diffuse_sum, vec4(0.0), vec4(1.0));\n    vec4 secondary_ = clamp(specular_sum, vec4(0.0), vec4(1.0));",
        FRAG_LIGHTS + 8 * LIGHT_VEC4S
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_entries_decode_value_and_signed_difference() {
        assert_eq!(regs::light_lut_entry(0xFFF), [1.0, 0.0]);
        let e = regs::light_lut_entry((1 << 23) | (2047 << 12) | 0x800);
        assert!((e[0] - 2048.0 / 4095.0).abs() < 1e-6);
        assert_eq!(e[1], -1.0);
        // fog: value in bits 13-23, signed difference in 0-12
        assert_eq!(regs::fog_lut_entry(2047 << 13), [1.0, 0.0]);
        assert_eq!(regs::fog_lut_entry(0x1FFF)[1], -1.0 / 2047.0);
    }

    #[test]
    fn lookups_interpolate_unsigned_and_wrap_signed() {
        let mut table = vec![[0.0f32, 0.0]; 256];
        table[128] = [0.5, 0.25];
        table[255] = [0.9, 0.0];
        table[0] = [0.1, 1.0];
        // unsigned: 0.5 -> entry 128 exactly; 0.5 + 1/512 -> half way to the next by the difference
        assert_eq!(lookup(&table, 0.5, true), 0.5);
        assert_eq!(lookup(&table, 0.5 + 1.0 / 512.0, true), 0.5 + 0.125);
        // signed: -1/128 is entry 255 (two's complement), 0 is entry 0, deltas within the entry
        assert_eq!(lookup(&table, -1.0 / 128.0, false), 0.9);
        assert_eq!(lookup(&table, 0.5 / 128.0, false), 0.1 + 0.5);
        assert_eq!(lookup(&table, 2.0, true), 0.9 + 1.0 * 0.0, "clamped to the last entry");
    }

    #[test]
    fn colours_positions_and_attenuation_decode() {
        assert_eq!(regs::light_color((255 << 20) | (510 << 10) | 51), [1.0, 2.0, 0.2, 0.0]);
        assert_eq!(regs::f16(0x3C00), 1.0);
        assert_eq!(regs::f16(0xC000), -2.0);
        assert_eq!(regs::f20(0x3F000), 1.0);
        assert_eq!(regs::f20(0), 0.0);
        assert_eq!(regs::f24(0x3F0000), 1.0, "f24 and the generic decode agree");
        assert_eq!(regs::pica_float(0x3F0000, 16, 7), 1.0);
    }

    #[test]
    fn configurations_name_their_tables() {
        assert!(supported(0, D0) && !supported(0, D1) && supported(0, SP) && !supported(0, FR));
        assert!(!supported(3, RR) && supported(3, FR) && !supported(3, SP + 2));
        assert!(supported(8, RG) && supported(8, RB) && supported(8, D1));
        assert_eq!(scale(6), 0.25);
        let mut r = vec![0u32; regs::COUNT];
        r[regs::LIGHT_MAX_INDEX as usize] = 1;
        r[regs::LIGHT_SLOTS as usize] = 0x30; // slot 0 light 0, slot 1 light 3
        r[regs::LIGHT_CONFIG1 as usize] = (1 << 17) | (0xFF << 24) | (1 << 8); // no d1, no distance, light 0 no spot
        r[(regs::LIGHT_SOURCE + 0x39) as usize] = 1; // light 3 directional
        let key = LightKey::decode(&r);
        assert_eq!(key.count, 2);
        assert_eq!(key.slots[1].num, 3);
        assert!(key.slots[1].directional && key.slots[1].spot && !key.slots[0].spot);
        assert!(!key.luts[LUT_D1].enable && key.luts[LUT_D0].enable && key.luts[LUT_D0].abs);
        assert_eq!(key.tables(), [D0, RR, SP + 3]);
    }
}
