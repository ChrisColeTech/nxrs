//! Shape changes to translated SPIR-V a driver's compiler needs (the program's meaning is unchanged).
//!
//! `late_outputs`: a vertex shader's Location outputs are written to private copies wherever the translated code
//! writes them and stored to the outputs once, before each return of the entry point. The translator writes each
//! output component where the guest program does, often inside branches; NVIDIA's compiler (nvgpucomp64) faulted
//! compiling Donkey Kong Bananza's vertex shader d87ccbede95b9f2c that way (as a pipeline-library part with any pixel
//! shader, and whole with pixel shader 6655320127e098d6), and compiles it with its outputs written once at the end.

use std::collections::HashMap;

/// The device has shaderDemoteToHelperInvocation (set when the device is made): `kill_demote` may run.
pub static DEMOTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const OP_ENTRY_POINT: u32 = 15;
const OP_TYPE_POINTER: u32 = 32;
const OP_CONSTANT_NULL: u32 = 46;
const OP_FUNCTION: u32 = 54;
const OP_VARIABLE: u32 = 59;
const OP_LOAD: u32 = 61;
const OP_STORE: u32 = 62;
const OP_COPY_MEMORY: u32 = 63;
const OP_ACCESS_CHAIN: u32 = 65;
const OP_IN_BOUNDS_ACCESS_CHAIN: u32 = 66;
const OP_DECORATE: u32 = 71;
const OP_RETURN: u32 = 253;
const OP_NAME: u32 = 5;
const OP_LINE: u32 = 8;
const OP_EXT_INST: u32 = 12;
const OP_LOOP_MERGE: u32 = 246;
const OP_SELECTION_MERGE: u32 = 247;
const OP_SWITCH: u32 = 251;
const DEC_LOCATION: u32 = 30;
const SC_OUTPUT: u32 = 3;
const SC_PRIVATE: u32 = 6;

fn ins(op: u32, ops: &[u32]) -> Vec<u32> {
    let mut v = Vec::with_capacity(ops.len() + 1);
    v.push(((ops.len() as u32 + 1) << 16) | op);
    v.extend_from_slice(ops);
    v
}

/// `words` with the Location outputs written once at the end (see above); None when the module has none, or uses an
/// output in a way this pass does not rewrite (then the module is used as it is).
pub fn late_outputs(words: &[u32]) -> Option<Vec<u32>> {
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    // the instructions: (start, opcode, operands)
    let mut v: Vec<(usize, u32, &[u32])> = Vec::new();
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, &words[i + 1..i + n]));
        i += n;
    }
    let entry = v.iter().find(|x| x.1 == OP_ENTRY_POINT).map(|x| x.2[1])?;
    let mut located = std::collections::HashSet::new();
    let mut components = HashMap::new();
    let mut types = HashMap::new();
    let mut initializers = HashMap::new();
    for x in &v {
        if x.1 == OP_DECORATE && x.2.len() >= 2 && x.2[1] == DEC_LOCATION {
            located.insert(x.2[0]);
        }
        if x.1 == OP_DECORATE && x.2.len() == 3 && x.2[1] == 31 {
            components.insert(x.2[0], x.2[2]);
        }
        if matches!(x.1, 21..=23) {
            types.insert(x.2[0], (x.1, &x.2[1..]));
        }
        if x.1 == OP_VARIABLE && x.2.len() == 4 && x.2[2] == SC_OUTPUT {
            initializers.insert(x.2[1], x.2[3]);
        }
    }
    let mut ptr: HashMap<u32, (u32, u32)> = HashMap::new(); // pointer type -> (storage class, pointee)
    for x in &v {
        if x.1 == OP_TYPE_POINTER {
            ptr.insert(x.2[0], (x.2[1], x.2[2]));
        }
    }
    let mut outs: Vec<(u32, u32)> = Vec::new(); // (variable, its pointee type)
    for x in &v {
        if x.1 == OP_VARIABLE && x.2.len() >= 3 && x.2[2] == SC_OUTPUT && located.contains(&x.2[1])
        {
            outs.push((x.2[1], ptr.get(&x.2[0])?.1));
        }
    }
    if outs.is_empty() {
        return None;
    }
    let is_out = |id: u32| outs.iter().any(|o| o.0 == id);
    let mut bound = words[3];
    let mut new_id = || {
        bound += 1;
        bound - 1
    };
    // Preserve explicit initializers. Otherwise use the translator's unwritten user-attribute
    // defaults (0, 0, 0, 1), including Component decorations. A full-vector export must not turn
    // an unwritten W into zero: fullscreen lighting shaders divide by that varying's W.
    let mut decl: Vec<u32> = Vec::new();
    let mut priv_ptr: HashMap<u32, u32> = HashMap::new();
    let mut defaults: HashMap<(u32, u32), u32> = HashMap::new();
    let mut shadow: HashMap<u32, u32> = HashMap::new();
    for &(var, t) in &outs {
        let pp = *priv_ptr.entry(t).or_insert_with(|| {
            let id = new_id();
            decl.extend(ins(OP_TYPE_POINTER, &[id, SC_PRIVATE, t]));
            id
        });
        let component = components.get(&var).copied().unwrap_or(0);
        let init = if let Some(&init) = initializers.get(&var) {
            init
        } else if let Some(&init) = defaults.get(&(t, component)) {
            init
        } else {
            let (scalar, count) = match types.get(&t) {
                Some((23, a)) => (a[0], a[1]),
                _ => (t, 1),
            };
            let init = match types.get(&scalar) {
                Some((op @ (21 | 22), a)) if a[0] == 32 && count <= 4 => {
                    let mut values = Vec::new();
                    for c in 0..count {
                        let value = if component + c != 3 {
                            0
                        } else if *op == 22 {
                            1.0f32.to_bits()
                        } else {
                            1
                        };
                        let id = new_id();
                        decl.extend(ins(43, &[scalar, id, value]));
                        values.push(id);
                    }
                    if count == 1 {
                        values[0]
                    } else {
                        let id = new_id();
                        let mut args = vec![t, id];
                        args.extend(values);
                        decl.extend(ins(44, &args));
                        id
                    }
                }
                _ => {
                    let id = new_id();
                    decl.extend(ins(OP_CONSTANT_NULL, &[t, id]));
                    id
                }
            };
            defaults.insert((t, component), init);
            init
        };
        let s = new_id();
        decl.extend(ins(OP_VARIABLE, &[pp, s, SC_PRIVATE, init]));
        shadow.insert(var, s);
    }
    // access chains into an output: a private pointer of the component type (declared with the rest)
    for x in &v {
        if (x.1 == OP_ACCESS_CHAIN || x.1 == OP_IN_BOUNDS_ACCESS_CHAIN) && is_out(x.2[2]) {
            let (sc, c) = *ptr.get(&x.2[0])?;
            if sc != SC_OUTPUT {
                return None;
            }
            if !priv_ptr.contains_key(&(c | 0x8000_0000)) {
                let id = new_id();
                decl.extend(ins(OP_TYPE_POINTER, &[id, SC_PRIVATE, c]));
                priv_ptr.insert(c | 0x8000_0000, id);
            }
        }
    }
    let version = words[1];
    let mut out: Vec<u32> = words[..5].to_vec();
    let mut in_entry = false;
    let mut declared = false;
    for &(at, op, a) in &v {
        let whole = &words[at..at + a.len() + 1];
        if op == OP_FUNCTION && !declared {
            out.extend_from_slice(&decl);
            declared = true;
        }
        if op == OP_FUNCTION {
            in_entry = a[1] == entry;
        }
        match op {
            OP_ENTRY_POINT if version >= 0x0001_0400 => {
                // SPIR-V 1.4+: every global the entry point uses is in its interface
                let mut w = whole.to_vec();
                w.extend(outs.iter().map(|o| shadow[&o.0]));
                w[0] = ((w.len() as u32) << 16) | op;
                out.extend(w);
            }
            OP_ACCESS_CHAIN | OP_IN_BOUNDS_ACCESS_CHAIN if is_out(a[2]) => {
                let c = ptr[&a[0]].1;
                let mut w = whole.to_vec();
                w[1] = priv_ptr[&(c | 0x8000_0000)];
                w[3] = shadow[&a[2]];
                out.extend(w);
            }
            OP_LOAD if is_out(a[2]) => {
                let mut w = whole.to_vec();
                w[3] = shadow[&a[2]];
                out.extend(w);
            }
            OP_STORE if is_out(a[0]) => {
                let mut w = whole.to_vec();
                w[1] = shadow[&a[0]];
                out.extend(w);
            }
            OP_COPY_MEMORY if is_out(a[0]) || is_out(a[1]) => return None,
            OP_RETURN if in_entry => {
                for &(var, t) in &outs {
                    let tmp = new_id();
                    out.extend(ins(OP_LOAD, &[t, tmp, shadow[&var]]));
                    out.extend(ins(OP_STORE, &[var, tmp]));
                }
                out.extend_from_slice(whole);
            }
            _ => {
                // any other instruction in a function naming an output: not rewritten (the module stays as it was)
                let ids: &[u32] = match op {
                    // literals that may equal an id: an extended instruction's number, merge controls, switch cases
                    OP_EXT_INST => &a[..3.min(a.len())],
                    OP_SELECTION_MERGE | OP_LOOP_MERGE | OP_SWITCH | OP_LINE => &[],
                    _ => a,
                };
                if declared
                    && op != OP_NAME
                    && op != OP_DECORATE
                    && op != OP_VARIABLE
                    && ids.iter().any(|&w| is_out(w))
                {
                    return None;
                }
                if op == OP_EXT_INST && a.len() > 4 && a[4..].iter().any(|&w| is_out(w)) {
                    return None;
                }
                out.extend_from_slice(whole);
            }
        }
    }
    out[3] = bound;
    Some(out)
}

#[cfg(test)]
mod late_output_tests {
    use super::*;

    fn fixture(component: u32, count: u32, initializer: bool) -> Vec<u32> {
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 20, 0];
        w.extend(ins(OP_ENTRY_POINT, &[0, 10, 0x6e69616d, 0, 5]));
        w.extend(ins(OP_DECORATE, &[5, DEC_LOCATION, 0]));
        w.extend(ins(OP_DECORATE, &[5, 31, component]));
        w.extend(ins(22, &[1, 32]));
        w.extend(ins(23, &[2, 1, count]));
        w.extend(ins(OP_TYPE_POINTER, &[3, SC_OUTPUT, 2]));
        w.extend(ins(OP_CONSTANT_NULL, &[2, 4]));
        w.extend(ins(
            OP_VARIABLE,
            if initializer {
                &[3, 5, SC_OUTPUT, 4]
            } else {
                &[3, 5, SC_OUTPUT]
            },
        ));
        w.extend(ins(OP_FUNCTION, &[6, 10, 0, 7]));
        w.extend(ins(OP_RETURN, &[]));
        w
    }

    fn shadow_value(w: &[u32]) -> Vec<u32> {
        let mut constants: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut at = 5;
        while at < w.len() {
            let n = (w[at] >> 16) as usize;
            let a = &w[at + 1..at + n];
            match w[at] & 65535 {
                43 => {
                    constants.insert(a[1], vec![a[2]]);
                }
                44 => {
                    constants.insert(a[1], a[2..].iter().map(|id| constants[id][0]).collect());
                }
                OP_VARIABLE if a[2] == SC_PRIVATE => return constants[&a[3]].clone(),
                _ => {}
            }
            at += n;
        }
        panic!("no private output");
    }

    #[test]
    fn late_output_defaults_keep_w_one_and_respect_component() {
        assert_eq!(
            shadow_value(&late_outputs(&fixture(0, 4, false)).unwrap()),
            [0, 0, 0, 1.0f32.to_bits()]
        );
        assert_eq!(
            shadow_value(&late_outputs(&fixture(2, 2, false)).unwrap()),
            [0, 1.0f32.to_bits()]
        );
        assert_eq!(
            shadow_value(&late_outputs(&fixture(0, 2, false)).unwrap()),
            [0, 0]
        );
    }

    #[test]
    fn late_outputs_keep_explicit_initializer() {
        let w = late_outputs(&fixture(0, 4, true)).unwrap();
        let mut at = 5;
        let mut found = false;
        while at < w.len() {
            let n = (w[at] >> 16) as usize;
            if w[at] & 65535 == OP_VARIABLE && w[at + 3] == SC_PRIVATE {
                assert_eq!(w[at + 4], 4, "explicit zero must override the default W");
                found = true;
            }
            at += n;
        }
        assert!(found);
    }
}

/// `sabs_product`: every 32-bit GLSL.std.450 SAbs written as `x * ((x >> 31) | 1)` (mkw-recomp's translator, #395 /
/// #22: NVIDIA's compiler turns an integer abs of a small select followed by an add or xor into code that faults the GPU
/// with "instruction pointer invalid", device lost; it reads `x < 0 ? -x : x`, `max(x, -x)` and `(x ^ m) - m` as that
/// abs too, and leaves the product alone; bit-exact for every 32-bit input). Mario Kart World 1.8.0 lost the device on
/// the title screen 30 s in (lane K; 1,451 of its 11,609 shaders use SAbs). None when the module has none.
pub fn sabs_product(words: &[u32]) -> Option<Vec<u32>> {
    const OP_EXT_INST_IMPORT: u32 = 11;
    const OP_TYPE_INT: u32 = 21;
    const OP_TYPE_VECTOR: u32 = 23;
    const OP_CONSTANT: u32 = 43;
    const OP_CONSTANT_COMPOSITE: u32 = 44;
    const OP_IMUL: u32 = 132;
    const OP_SHIFT_RIGHT_ARITHMETIC: u32 = 195;
    const OP_BITWISE_OR: u32 = 197;
    const GLSL_SABS: u32 = 5;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    // (offset, opcode, word count) of every instruction
    let mut v = vec![];
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    let mut glsl = vec![];
    // 32-bit int types: id -> (component count, scalar type id)
    let mut ints: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut first_fn = 0;
    let mut sites = 0;
    for &(i, op, n) in &v {
        match op {
            OP_EXT_INST_IMPORT if n >= 3 => {
                let name: Vec<u8> = words[i + 2..i + n]
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .take_while(|&b| b != 0)
                    .collect();
                if name == b"GLSL.std.450" {
                    glsl.push(words[i + 1]);
                }
            }
            OP_TYPE_INT if n == 4 && words[i + 2] == 32 => {
                ints.insert(words[i + 1], (1, words[i + 1]));
            }
            OP_TYPE_VECTOR if n == 4 => {
                if let Some(&(1, s)) = ints.get(&words[i + 2]) {
                    ints.insert(words[i + 1], (words[i + 3], s));
                }
            }
            OP_FUNCTION if first_fn == 0 => first_fn = i,
            OP_EXT_INST
                if n == 6
                    && glsl.contains(&words[i + 3])
                    && words[i + 4] == GLSL_SABS
                    && ints.contains_key(&words[i + 1]) =>
            {
                sites += 1;
            }
            _ => {}
        }
    }
    if sites == 0 || first_fn == 0 {
        return None;
    }
    let mut bound = words[3];
    let mut fresh = || {
        bound += 1;
        bound - 1
    };
    // the constants 31 and 1 of each type an SAbs returns, declared before the first function
    let mut consts: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut decl = vec![];
    let mut scalar: HashMap<u32, (u32, u32)> = HashMap::new();
    for &(i, op, n) in &v {
        if op != OP_EXT_INST || n != 6 || !glsl.contains(&words[i + 3]) || words[i + 4] != GLSL_SABS
        {
            continue;
        }
        let t = words[i + 1];
        let Some(&(count, s)) = ints.get(&t) else {
            continue;
        };
        if consts.contains_key(&t) {
            continue;
        }
        let (s31, s1) = *scalar.entry(s).or_insert_with(|| {
            let (a, b) = (fresh(), fresh());
            decl.extend(ins(OP_CONSTANT, &[s, a, 31]));
            decl.extend(ins(OP_CONSTANT, &[s, b, 1]));
            (a, b)
        });
        if count == 1 {
            consts.insert(t, (s31, s1));
        } else {
            let (a, b) = (fresh(), fresh());
            let mut o31 = vec![t, a];
            let mut o1 = vec![t, b];
            for _ in 0..count {
                o31.push(s31);
                o1.push(s1);
            }
            decl.extend(ins(OP_CONSTANT_COMPOSITE, &o31));
            decl.extend(ins(OP_CONSTANT_COMPOSITE, &o1));
            consts.insert(t, (a, b));
        }
    }
    let mut out = Vec::with_capacity(words.len() + decl.len() + sites * 9);
    out.extend_from_slice(&words[..5]);
    for &(i, op, n) in &v {
        if i == first_fn {
            out.extend_from_slice(&decl);
        }
        if op == OP_EXT_INST && n == 6 && glsl.contains(&words[i + 3]) && words[i + 4] == GLSL_SABS
        {
            if let Some(&(c31, c1)) = consts.get(&words[i + 1]) {
                let (t, r, x) = (words[i + 1], words[i + 2], words[i + 5]);
                let (sh, or) = (fresh(), fresh());
                out.extend(ins(OP_SHIFT_RIGHT_ARITHMETIC, &[t, sh, x, c31]));
                out.extend(ins(OP_BITWISE_OR, &[t, or, sh, c1]));
                out.extend(ins(OP_IMUL, &[t, r, x, or]));
                continue;
            }
        }
        out.extend_from_slice(&words[i..i + n]);
    }
    out[3] = bound;
    Some(out)
}

#[cfg(test)]
mod sabs_tests {
    use super::*;

    /// A module with `%r = SAbs %x` on an int and on an ivec2 comes out with the product and its constants, and the
    /// product gives abs for every sign (checked on the formula the words encode).
    #[test]
    fn sabs_becomes_a_product() {
        let mut w = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
        w.extend(ins(
            11,
            &[
                1,
                u32::from_le_bytes(*b"GLSL"),
                u32::from_le_bytes(*b".std"),
                u32::from_le_bytes(*b".450"),
                0,
            ],
        ));
        w.extend(ins(21, &[2, 32, 1])); // int
        w.extend(ins(23, &[3, 2, 2])); // ivec2
        w.extend(ins(OP_FUNCTION, &[2, 10, 0, 11]));
        w.extend(ins(OP_EXT_INST, &[2, 20, 1, 5, 21]));
        w.extend(ins(OP_EXT_INST, &[3, 22, 1, 5, 23]));
        w.extend(ins(OP_EXT_INST, &[2, 24, 1, 4, 21])); // FAbs-numbered other instruction stays
        let out = sabs_product(&w).unwrap();
        let ops: Vec<u32> = {
            let mut v = vec![];
            let mut i = 5;
            while i < out.len() {
                v.push(out[i] & 0xffff);
                i += (out[i] >> 16) as usize;
            }
            v
        };
        // import, int, ivec2, 31, 1, ivec2(31), ivec2(1), function, 2 x (shift, or, mul), the other ext inst
        assert_eq!(
            ops,
            [11, 21, 23, 43, 43, 44, 44, 54, 195, 197, 132, 195, 197, 132, 12]
        );
        assert_eq!(out[3], 100 + 4 + 4);
        assert!(sabs_product(&out).is_none(), "nothing left to rewrite");
        for x in [0i32, 1, -1, 7, -7, i32::MAX, i32::MIN, -2_000_000_000] {
            assert_eq!(x.wrapping_mul((x >> 31) | 1), x.wrapping_abs());
        }
    }
}

/// `kill_demote`: every OpKill (a discard that ends the pixel's invocation midway) made OpDemoteToHelperInvocation, so
/// the pixel stays a helper to the end of the shader (mkw-recomp #22 / #231, as Switch emulators and DXVK do): on
/// NVIDIA a pass whose fragment shader discards midway stuck for 1-1.5 s and lost the device ("instruction pointer
/// invalid"). Mario Kart World 1.8.0 lost the device ~40 s in, on the title scene after the course map (lane K; 2,186
/// of its fragment shaders discard). The kill's block then branches to the merge block of the selection it ends (the
/// usual shape: a header whose OpBranchConditional reaches it), else returns (OpReturnValue of an OpUndef in a function
/// that returns a value). None when the module has no OpKill.
pub fn kill_demote(words: &[u32]) -> Option<Vec<u32>> {
    const OP_EXTENSION: u32 = 10;
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_VOID: u32 = 19;
    const OP_FUNCTION_END: u32 = 56;
    const OP_UNDEF: u32 = 1;
    const OP_PHI: u32 = 245;
    const OP_LABEL: u32 = 248;
    const OP_BRANCH: u32 = 249;
    const OP_BRANCH_CONDITIONAL: u32 = 250;
    const OP_KILL: u32 = 252;
    const OP_RETURN_VALUE: u32 = 254;
    const OP_DEMOTE: u32 = 5380;
    const CAP_DEMOTE: u32 = 5379;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v = vec![];
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    if !v.iter().any(|&(_, op, _)| op == OP_KILL) {
        return None;
    }
    let mut voids = vec![];
    let mut has_cap = false;
    let mut last_cap = 0;
    // label -> the merge block of the selection whose header branches to it; label -> starts with OpPhi
    let mut merge_of: HashMap<u32, u32> = HashMap::new();
    let mut phi_at: HashMap<u32, bool> = HashMap::new();
    let mut pending_merge = 0;
    let mut label = 0;
    for (k, &(i, op, n)) in v.iter().enumerate() {
        match op {
            OP_CAPABILITY if n == 2 => {
                last_cap = k;
                has_cap |= words[i + 1] == CAP_DEMOTE;
            }
            OP_TYPE_VOID if n == 2 => voids.push(words[i + 1]),
            OP_LABEL if n == 2 => {
                label = words[i + 1];
                pending_merge = 0;
                let first = v.get(k + 1).map(|x| x.1);
                phi_at.insert(label, first == Some(OP_PHI));
            }
            OP_SELECTION_MERGE if n >= 2 => pending_merge = words[i + 1],
            OP_BRANCH_CONDITIONAL if n >= 4 && pending_merge != 0 => {
                for t in [words[i + 2], words[i + 3]] {
                    if t != pending_merge {
                        merge_of.entry(t).or_insert(pending_merge);
                    }
                }
            }
            _ => {}
        }
        let _ = label;
    }
    let mut bound = words[3];
    let mut out = Vec::with_capacity(words.len() + 64);
    out.extend_from_slice(&words[..5]);
    let (mut fn_type, mut block) = (0u32, 0u32);
    for (k, &(i, op, n)) in v.iter().enumerate() {
        if op == OP_FUNCTION {
            fn_type = words[i + 1];
        }
        if op == OP_FUNCTION_END {
            fn_type = 0;
        }
        if op == OP_LABEL {
            block = words[i + 1];
        }
        if op == OP_KILL {
            out.extend(ins(OP_DEMOTE, &[]));
            match merge_of.get(&block) {
                Some(&m) if !phi_at.get(&m).copied().unwrap_or(true) => {
                    out.extend(ins(OP_BRANCH, &[m]))
                }
                _ if voids.contains(&fn_type) => out.extend(ins(OP_RETURN, &[])),
                _ => {
                    let u = bound;
                    bound += 1;
                    out.extend(ins(OP_UNDEF, &[fn_type, u]));
                    out.extend(ins(OP_RETURN_VALUE, &[u]));
                }
            }
            continue;
        }
        out.extend_from_slice(&words[i..i + n]);
        if k == last_cap && !has_cap {
            out.extend(ins(OP_CAPABILITY, &[CAP_DEMOTE]));
            let name = b"SPV_EXT_demote_to_helper_invocation\0";
            let mut ws: Vec<u32> = name
                .chunks(4)
                .map(|c| {
                    let mut b = [0u8; 4];
                    b[..c.len()].copy_from_slice(c);
                    u32::from_le_bytes(b)
                })
                .collect();
            out.extend(ins(OP_EXTENSION, &ws));
        }
    }
    out[3] = bound;
    Some(out)
}

#[cfg(test)]
mod kill_tests {
    use super::*;

    fn ops(w: &[u32]) -> Vec<u32> {
        let mut v = vec![];
        let mut i = 5;
        while i < w.len() {
            v.push(w[i] & 0xffff);
            i += (w[i] >> 16) as usize;
        }
        v
    }

    /// `if (c) discard;` in main: demote, then on to the selection's merge block; the capability and extension added.
    #[test]
    fn kill_in_a_selection_branches_to_its_merge() {
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 50, 0];
        w.extend(ins(17, &[1])); // Shader
        w.extend(ins(19, &[2])); // void
        w.extend(ins(OP_FUNCTION, &[2, 10, 0, 11]));
        w.extend(ins(248, &[12]));
        w.extend(ins(OP_SELECTION_MERGE, &[14, 0]));
        w.extend(ins(250, &[20, 13, 14]));
        w.extend(ins(248, &[13]));
        w.extend(ins(252, &[]));
        w.extend(ins(248, &[14]));
        w.extend(ins(OP_RETURN, &[]));
        w.extend(ins(56, &[]));
        let out = kill_demote(&w).unwrap();
        assert_eq!(
            ops(&out),
            [17, 17, 10, 19, 54, 248, 247, 250, 248, 5380, 249, 248, 253, 56]
        );
        assert!(kill_demote(&out).is_none());
        // the branch goes to the merge block 14
        let at = out.iter().position(|&x| x & 0xffff == 5380).unwrap();
        assert_eq!(out[at + 2], 14);
    }

    /// A kill with no selection around it in a function returning a value: demote and return an undefined value.
    #[test]
    fn kill_elsewhere_returns() {
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 50, 0];
        w.extend(ins(17, &[1]));
        w.extend(ins(21, &[3, 32, 1])); // int
        w.extend(ins(OP_FUNCTION, &[3, 10, 0, 11]));
        w.extend(ins(248, &[12]));
        w.extend(ins(252, &[]));
        w.extend(ins(56, &[]));
        let out = kill_demote(&w).unwrap();
        assert_eq!(ops(&out), [17, 17, 10, 21, 54, 248, 5380, 1, 254, 56]);
        assert_eq!(out[3], 51);
    }
}

/// The two rewrites over a folder of translated modules (`NXGFX_SPVFIX_IN`), written to `NXGFX_SPVFIX_OUT` for
/// spirv-val; opt-in: `cargo test -p graphics --lib spvfix_folder -- --ignored`.
#[cfg(test)]
#[test]
#[ignore]
fn spvfix_folder() {
    let (Ok(i), Ok(o)) = (
        std::env::var("NXGFX_SPVFIX_IN"),
        std::env::var("NXGFX_SPVFIX_OUT"),
    ) else {
        return;
    };
    std::fs::create_dir_all(&o).unwrap();
    let mut n = 0;
    for e in std::fs::read_dir(&i).unwrap().flatten() {
        let b = std::fs::read(e.path()).unwrap();
        if b.len() % 4 != 0 {
            continue;
        }
        let w: Vec<u32> = b
            .chunks(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let k = kill_demote(&w);
        let s = sabs_product(k.as_deref().unwrap_or(&w));
        let m = mesh_indices(s.as_deref().or(k.as_deref()).unwrap_or(&w));
        // shared memory zeroed: task / mesh shaders only (as shader.rs applies it)
        let is_mesh = {
            let (mut i, mut f) = (5, false);
            while i < w.len() && w[i] >> 16 != 0 {
                f |= w[i] & 0xffff == OP_ENTRY_POINT && (w[i + 1] == 5364 || w[i + 1] == 5365);
                i += (w[i] >> 16) as usize;
            }
            f
        };
        let z = if is_mesh {
            zero_workgroup(m.as_deref().or(s.as_deref()).or(k.as_deref()).unwrap_or(&w))
        } else {
            None
        };
        if k.is_none() && s.is_none() && m.is_none() && z.is_none() {
            continue;
        }
        let out = z.or(m).or(s).or(k).unwrap();
        let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(std::path::Path::new(&o).join(e.file_name()), bytes).unwrap();
        n += 1;
    }
    eprintln!("{n} modules rewritten");
}

/// `mesh_indices`: a mesh shader's primitive indices held below its vertex count (each stored index AND
/// (OutputVertices - 1); the vertex count a power of two, as the translator declares it). The translated mesh shaders
/// take each primitive's three indices from shared memory, eight bits each (0..255), against 32 vertices declared, and
/// a primitive whose indices the game did not write there (shared memory starts undefined) named a vertex past the
/// outputs; mkw-recomp's translator zeroes its index array first and its count stays inside it. Mario Kart World lost
/// the device in direct mesh draws with an "invalid read" while indirect / 3D ones were skipped (lane K2). Indices
/// already in range are unchanged. None when the module stores no primitive indices.
pub fn mesh_indices(words: &[u32]) -> Option<Vec<u32>> {
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_TYPE_INT: u32 = 21;
    const OP_TYPE_VECTOR: u32 = 23;
    const OP_CONSTANT: u32 = 43;
    const OP_CONSTANT_COMPOSITE: u32 = 44;
    const OP_BITWISE_AND: u32 = 199;
    const MODE_OUTPUT_VERTICES: u32 = 26;
    const DEC_BUILTIN: u32 = 11;
    // PrimitivePointIndicesEXT, PrimitiveLineIndicesEXT, PrimitiveTriangleIndicesEXT
    const INDEX_BUILTINS: [u32; 3] = [5294, 5295, 5296];
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v = vec![];
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    let mut verts = 0u32;
    let mut index_vars: Vec<u32> = vec![];
    let mut uints: HashMap<u32, ()> = HashMap::new();
    let mut vecs: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut ptrs: HashMap<u32, u32> = HashMap::new();
    let mut first_fn = 0;
    for &(i, op, n) in &v {
        match op {
            OP_EXECUTION_MODE if n >= 4 && words[i + 2] == MODE_OUTPUT_VERTICES => {
                verts = words[i + 3]
            }
            OP_DECORATE
                if n >= 4
                    && words[i + 2] == DEC_BUILTIN
                    && INDEX_BUILTINS.contains(&words[i + 3]) =>
            {
                index_vars.push(words[i + 1])
            }
            OP_TYPE_INT if n == 4 && words[i + 2] == 32 && words[i + 3] == 0 => {
                uints.insert(words[i + 1], ());
            }
            OP_TYPE_VECTOR if n == 4 => {
                vecs.insert(words[i + 1], (words[i + 2], words[i + 3]));
            }
            OP_TYPE_POINTER if n == 4 => {
                ptrs.insert(words[i + 1], words[i + 3]);
            }
            OP_FUNCTION if first_fn == 0 => first_fn = i,
            _ => {}
        }
    }
    if index_vars.is_empty() || verts == 0 || !verts.is_power_of_two() || first_fn == 0 {
        return None;
    }
    // access chains into the index arrays: result id -> pointee type
    let mut chains: HashMap<u32, u32> = HashMap::new();
    for &(i, op, n) in &v {
        if (op == OP_ACCESS_CHAIN || op == OP_IN_BOUNDS_ACCESS_CHAIN)
            && n >= 4
            && index_vars.contains(&words[i + 3])
        {
            chains.insert(words[i + 2], *ptrs.get(&words[i + 1])?);
        }
    }
    let mut bound = words[3];
    let mut fresh = || {
        bound += 1;
        bound - 1
    };
    let mut consts: HashMap<u32, u32> = HashMap::new();
    let mut scalar: HashMap<u32, u32> = HashMap::new();
    let mut decl = vec![];
    let mut sites = 0;
    for &(i, op, n) in &v {
        if op != OP_STORE || n < 3 {
            continue;
        }
        if index_vars.contains(&words[i + 1]) {
            return None; // the whole array stored at once: not rewritten
        }
        let Some(&t) = chains.get(&words[i + 1]) else {
            continue;
        };
        let s = if uints.contains_key(&t) {
            t
        } else {
            vecs.get(&t)
                .filter(|(c, _)| uints.contains_key(c))
                .map(|(c, _)| *c)?
        };
        if !consts.contains_key(&t) {
            let sc = *scalar.entry(s).or_insert_with(|| {
                let c = fresh();
                decl.extend(ins(OP_CONSTANT, &[s, c, verts - 1]));
                c
            });
            let c = if t == s {
                sc
            } else {
                let c = fresh();
                let mut o = vec![t, c];
                o.extend(std::iter::repeat_n(sc, vecs[&t].1 as usize));
                decl.extend(ins(OP_CONSTANT_COMPOSITE, &o));
                c
            };
            consts.insert(t, c);
        }
        sites += 1;
    }
    if sites == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(words.len() + decl.len() + sites * 5);
    out.extend_from_slice(&words[..5]);
    for &(i, op, n) in &v {
        if i == first_fn {
            out.extend_from_slice(&decl);
        }
        if op == OP_STORE && n >= 3 {
            if let Some(t) = chains.get(&words[i + 1]) {
                let r = fresh();
                out.extend(ins(OP_BITWISE_AND, &[*t, r, words[i + 2], consts[t]]));
                let mut st = words[i..i + n].to_vec();
                st[2] = r;
                out.extend(st);
                continue;
            }
        }
        out.extend_from_slice(&words[i..i + n]);
    }
    out[3] = bound;
    Some(out)
}

#[cfg(test)]
mod mesh_index_tests {
    use super::*;

    /// A store of a uvec3 into gl_PrimitiveTriangleIndicesEXT[i] gets an AND with uvec3(31) first (32 vertices).
    #[test]
    fn primitive_indices_are_held_below_the_vertex_count() {
        let mut w = vec![0x0723_0203, 0x0001_0000, 0, 100, 0];
        w.extend(ins(16, &[1, 26, 32])); // OutputVertices 32
        w.extend(ins(OP_DECORATE, &[9, 11, 5296]));
        w.extend(ins(21, &[2, 32, 0])); // uint
        w.extend(ins(23, &[3, 2, 3])); // uvec3
        w.extend(ins(OP_TYPE_POINTER, &[4, 3, 3])); // Output uvec3*
        w.extend(ins(OP_FUNCTION, &[2, 10, 0, 11]));
        w.extend(ins(OP_ACCESS_CHAIN, &[4, 20, 9, 21]));
        w.extend(ins(OP_STORE, &[20, 22]));
        w.extend(ins(OP_STORE, &[30, 22])); // another store stays
        let out = mesh_indices(&w).unwrap();
        let ops: Vec<u32> = {
            let mut v = vec![];
            let mut i = 5;
            while i < out.len() {
                v.push(out[i] & 0xffff);
                i += (out[i] >> 16) as usize;
            }
            v
        };
        // mode, decorate, uint, uvec3, pointer, 31, uvec3(31), function, chain, and, store, store
        assert_eq!(ops, [16, 71, 21, 23, 32, 43, 44, 54, 65, 199, 62, 62]);
        assert!(out.windows(3).any(|x| x == [2, 100, 31]), "the constant 31");
        assert_eq!(out[3], 103);
    }
}

/// A value of the first-store preamble, as far as `first_store` follows it: built-in IDs, constants and the integer
/// arithmetic a global invocation index and its zero test are made of.
#[derive(Clone, Debug, PartialEq)]
enum Term {
    Wg(u32),
    Lid(u32),
    Gid(u32),
    C(u32),
    B(bool),
    Add(Box<Term>, Box<Term>),
    Mul(Box<Term>, Box<Term>),
    Shl(Box<Term>, Box<Term>),
    Or(Box<Term>, Box<Term>),
    Ne(Box<Term>, Box<Term>),
    Eq(Box<Term>, Box<Term>),
    Not(Box<Term>),
    /// logical and of two tests
    And(Box<Term>, Box<Term>),
    /// bitwise not (`OpNot`); `~x + 1` becomes `Neg(x)`
    Inv(Box<Term>),
    /// two's complement negation (`OpSNegate`, `0 - x`, `~x + 1`)
    Neg(Box<Term>),
    Unknown,
}

/// Whether `x` is `wg.axis * size` (or `wg.axis << log2(size)`).
fn is_wg_times(x: &Term, axis: u32, size: u32) -> bool {
    match x {
        Term::Mul(a, b) => {
            (**a == Term::Wg(axis) && **b == Term::C(size))
                || (**b == Term::Wg(axis) && **a == Term::C(size))
        }
        Term::Shl(a, b) => {
            **a == Term::Wg(axis) && matches!(**b, Term::C(s) if s < 32 && 1u32 << s == size)
        }
        _ => false,
    }
}

/// Whether `t` is the global invocation index along `axis` of a workgroup `size` wide: `wg * size + lid` (or with a
/// shift), or the GlobalInvocationId built-in.
fn is_index(t: &Term, axis: u32, size: u32) -> bool {
    match t {
        Term::Gid(a) => *a == axis,
        Term::Add(a, b) => {
            (is_wg_times(a, axis, size) && **b == Term::Lid(axis))
                || (is_wg_times(b, axis, size) && **a == Term::Lid(axis))
        }
        _ => false,
    }
}

/// The axes whose global invocation index `cond` tests for zero, as a mask (bit 0 x, 1 y, 2 z), when `cond` holds in
/// the dispatch's first invocation alone along every axis a workgroup is more than one invocation wide; 0 otherwise.
/// `cond` is one test or a logical and of tests, each of: `idx == 0` (`wg * size + lid`, or GlobalInvocationId),
/// `(idx.x | idx.y) == 0`, `-lid == wg * size` (Mario Kart World's scenery lists, `2ce9071c2f22d74f`: `~lid.x + 1 ==
/// wg.x << 6`; that is `wg * size + lid == 0` in 32 bits), or `wg == 0` along an axis one invocation wide. Axes left out
/// are those the dispatch must be one workgroup long on for the test to name one invocation (`dispatch_guest` runs
/// the first part over the dispatch's own count there).
fn first_invocation_form(cond: &Term, local: [u32; 3]) -> u8 {
    fn tests(t: &Term, out: &mut Vec<(Term, Term)>) -> bool {
        match t {
            Term::And(a, b) => tests(a, out) && tests(b, out),
            Term::Eq(a, b) => {
                out.push(((**a).clone(), (**b).clone()));
                true
            }
            Term::Not(n) => match &**n {
                Term::Ne(a, b) => {
                    out.push(((**a).clone(), (**b).clone()));
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }
    let mut eqs = Vec::new();
    if !tests(cond, &mut eqs) {
        return 0;
    }
    let mut mask = 0u8;
    for (a, b) in &eqs {
        let zero_of = |x: &Term| -> u8 {
            let mut m = 0;
            for axis in 0..3 {
                if is_index(x, axis, local[axis as usize])
                    || (*x == Term::Wg(axis) && local[axis as usize] == 1)
                {
                    m |= 1 << axis;
                }
            }
            if let Term::Or(p, q) = x {
                if (is_index(p, 0, local[0]) && is_index(q, 1, local[1]))
                    || (is_index(q, 0, local[0]) && is_index(p, 1, local[1]))
                {
                    m |= 3;
                }
            }
            m
        };
        let neg_lid = |n: &Term, w: &Term| -> u8 {
            let mut m = 0;
            for axis in 0..3 {
                if *n == Term::Neg(Box::new(Term::Lid(axis))) && is_wg_times(w, axis, local[axis as usize]) {
                    m |= 1 << axis;
                }
            }
            m
        };
        let m = if *b == Term::C(0) {
            zero_of(a)
        } else if *a == Term::C(0) {
            zero_of(b)
        } else {
            neg_lid(a, b) | neg_lid(b, a)
        };
        if m == 0 {
            return 0;
        }
        mask |= m;
    }
    // every axis more than one invocation wide is tested
    if (0..3).any(|axis| local[axis] > 1 && mask & (1 << axis) == 0) {
        return 0;
    }
    mask
}

/// `first_store`'s finding: the conditional branches of the guarded storage-buffer stores (word offsets), the merge
/// label of the last one, the form, and the first free ID / the bool type.
struct FirstStore {
    branches: Vec<usize>,
    last_merge: u32,
    form: u8,
    bool_ty: u32,
    first_fn: usize,
}

/// A compute program that resets a storage-buffer word from its dispatch's first invocation alone in straight-line
/// preamble code (`if (global index == 0) sb[k] = value`, before any atomic, barrier, loop or other memory write),
/// while every workgroup appends to it later with atomics (mkw-recomp `00ae28b`, after nxnative: four of Mario Kart
/// World's scenery-list programs). Nothing orders workgroup 0 ahead of the others, so a workgroup that appends before the
/// reset loses its entries: trees and bushes dropped at random, frame to frame. Returns the program split in two and the
/// form (`first_invocation_form`: the mask of the axes the test names the first invocation on): `part` 1 makes only
/// the guarded stores and returns after the last one; `part` 2 runs the program without them. The runtime dispatches
/// part 1 (one workgroup on the tested axes), a barrier, then the dispatch with part 2. None when the program has no
/// such preamble.
pub fn first_store(words: &[u32], part: u8) -> Option<(Vec<u32>, u8)> {
    let f = first_store_find(words)?;
    let mut bound = words[3];
    let (t_id, f_id, ret, cont) = (bound, bound + 1, bound + 2, bound + 3);
    bound += 4;
    let mut out = Vec::with_capacity(words.len() + 16);
    out.extend_from_slice(&words[..5]);
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        let op = words[i] & 0xffff;
        if i == f.first_fn {
            out.extend(ins(41, &[f.bool_ty, t_id])); // OpConstantTrue
            out.extend(ins(42, &[f.bool_ty, f_id])); // OpConstantFalse
        }
        if part == 2 && f.branches.contains(&i) {
            let mut b = words[i..i + n].to_vec();
            b[1] = f_id;
            out.extend(b);
        } else {
            out.extend_from_slice(&words[i..i + n]);
        }
        if part == 1 && op == 248 && words[i + 1] == f.last_merge {
            // the last guarded store's merge block: return here (a selection on a constant, so the rest stays reachable
            // in form and the module valid)
            out.extend(ins(OP_SELECTION_MERGE, &[cont, 0]));
            out.extend(ins(250, &[t_id, ret, cont]));
            out.extend(ins(248, &[ret]));
            out.extend(ins(OP_RETURN, &[]));
            out.extend(ins(248, &[cont]));
        }
        i += n;
    }
    out[3] = bound;
    Some((out, f.form))
}

fn first_store_find(words: &[u32]) -> Option<FirstStore> {
    const OP_EXECUTION_MODE: u32 = 16;
    const OP_TYPE_BOOL: u32 = 20;
    const OP_CONSTANT: u32 = 43;
    const OP_CONSTANT_TRUE: u32 = 41;
    const OP_CONSTANT_FALSE: u32 = 42;
    const OP_LABEL: u32 = 248;
    const OP_BRANCH: u32 = 249;
    const OP_BRANCH_CONDITIONAL: u32 = 250;
    const OP_PHI: u32 = 245;
    const SC_INPUT: u32 = 1;
    const SC_UNIFORM: u32 = 2;
    const SC_WORKGROUP: u32 = 4;
    const SC_FUNCTION: u32 = 7;
    const SC_STORAGE_BUFFER: u32 = 12;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v: Vec<(usize, u32, &[u32])> = Vec::new();
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, &words[i + 1..i + n]));
        i += n;
    }
    // a compute entry point with a literal workgroup size
    let ep = v.iter().find(|x| x.1 == OP_ENTRY_POINT)?;
    if ep.2[0] != 5 || v.iter().filter(|x| x.1 == OP_ENTRY_POINT).count() != 1 {
        return None;
    }
    let entry = ep.2[1];
    let ls = v
        .iter()
        .find(|x| x.1 == OP_EXECUTION_MODE && x.2[0] == entry && x.2[1] == 17 && x.2.len() >= 5)?;
    let local = [ls.2[2], ls.2[3], ls.2[4]];
    let mut builtin: HashMap<u32, u32> = HashMap::new();
    for x in v.iter().filter(|x| x.1 == OP_DECORATE && x.2.len() >= 3 && x.2[1] == 11) {
        builtin.insert(x.2[0], x.2[2]);
    }
    // gl_NumWorkGroups would differ in the one-workgroup dispatch
    if builtin.values().any(|&b| b == 24) {
        return None;
    }
    let bool_ty = v.iter().find(|x| x.1 == OP_TYPE_BOOL)?.2[0];
    let first_fn = v.iter().find(|x| x.1 == OP_FUNCTION)?.0;
    let mut terms: HashMap<u32, Term> = HashMap::new();
    let mut ptr_sc: HashMap<u32, u32> = HashMap::new();
    // a pointer to an input built-in's component: (built-in, component)
    let mut bi_ptr: HashMap<u32, (u32, Option<u32>)> = HashMap::new();
    let mut consts: HashMap<u32, u32> = HashMap::new();
    for x in &v {
        match x.1 {
            OP_CONSTANT if x.2.len() == 3 => {
                consts.insert(x.2[1], x.2[2]);
                terms.insert(x.2[1], Term::C(x.2[2]));
            }
            OP_CONSTANT_TRUE => {
                terms.insert(x.2[1], Term::B(true));
            }
            OP_CONSTANT_FALSE => {
                terms.insert(x.2[1], Term::B(false));
            }
            OP_VARIABLE => {
                ptr_sc.insert(x.2[1], x.2[2]);
                if x.2[2] == SC_INPUT {
                    if let Some(&b) = builtin.get(&x.2[1]) {
                        bi_ptr.insert(x.2[1], (b, None));
                    }
                }
            }
            _ => {}
        }
    }
    let axis_term = |b: u32, c: u32| match b {
        26 => Term::Wg(c),
        27 => Term::Lid(c),
        28 => Term::Gid(c),
        _ => Term::Unknown,
    };
    // the entry function's instructions
    let start = v.iter().position(|x| x.1 == OP_FUNCTION && x.2[1] == entry)?;
    let end = start + v[start..].iter().position(|x| x.1 == 56)?;
    let body = &v[start + 1..end];
    let t = |terms: &HashMap<u32, Term>, id: u32| terms.get(&id).cloned().unwrap_or(Term::Unknown);
    let mut vars: HashMap<u32, Term> = HashMap::new();
    let mut found: Vec<(usize, u32, usize, usize)> = Vec::new(); // (branch word offset, merge, body from, to)
    let mut written_in_store_blocks: Vec<(u32, usize, usize)> = Vec::new();
    let mut form = 0u8;
    // the guarded block being walked: (condition, merge label, branch word offset, body index start, stores, written)
    let mut guard: Option<(Term, u32, usize, usize, usize, Vec<u32>)> = None;
    let mut k = 0;
    'walk: while k < body.len() {
        let (_, op, o) = body[k];
        match op {
            OP_LABEL | OP_VARIABLE | OP_LINE | 317 => {}
            OP_ACCESS_CHAIN | OP_IN_BOUNDS_ACCESS_CHAIN => {
                let sc = ptr_sc.get(&o[2]).copied().unwrap_or(0);
                ptr_sc.insert(o[1], sc);
                if let Some(&(b, None)) = bi_ptr.get(&o[2]) {
                    if o.len() == 4 {
                        if let Some(&c) = consts.get(&o[3]) {
                            bi_ptr.insert(o[1], (b, Some(c)));
                        }
                    }
                }
            }
            OP_LOAD => {
                let term = if let Some(&(b, Some(c))) = bi_ptr.get(&o[2]) {
                    axis_term(b, c)
                } else if let Some(&(b, None)) = bi_ptr.get(&o[2]) {
                    // the whole vector: its components through OpCompositeExtract
                    bi_ptr.insert(o[1], (b, None));
                    Term::Unknown
                } else if ptr_sc.get(&o[2]) == Some(&SC_FUNCTION) {
                    vars.get(&o[2]).cloned().unwrap_or(Term::Unknown)
                } else {
                    Term::Unknown
                };
                terms.insert(o[1], term);
            }
            81 if o.len() == 4 => {
                // OpCompositeExtract of a loaded built-in vector
                let term = match bi_ptr.get(&o[2]) {
                    Some(&(b, None)) => axis_term(b, o[3]),
                    _ => Term::Unknown,
                };
                terms.insert(o[1], term);
            }
            124 | 113 => {
                // OpBitcast, OpCopyObject
                let term = t(&terms, o[2]);
                terms.insert(o[1], term);
            }
            128 | 130 | 132 | 196 | 197 | 170 | 171 | 166 | 167 => {
                let (a, b) = (t(&terms, o[2]), t(&terms, o[3]));
                let term = match op {
                    // ~x + 1: -x
                    128 if b == Term::C(1) && matches!(a, Term::Inv(_)) => match a {
                        Term::Inv(x) => Term::Neg(x),
                        _ => Term::Unknown,
                    },
                    128 if a == Term::C(1) && matches!(b, Term::Inv(_)) => match b {
                        Term::Inv(x) => Term::Neg(x),
                        _ => Term::Unknown,
                    },
                    128 => Term::Add(Box::new(a), Box::new(b)),
                    // OpISub 0 - x
                    130 if a == Term::C(0) => Term::Neg(Box::new(b)),
                    130 => Term::Unknown,
                    132 => Term::Mul(Box::new(a), Box::new(b)),
                    196 => Term::Shl(Box::new(a), Box::new(b)),
                    197 => Term::Or(Box::new(a), Box::new(b)),
                    170 => Term::Eq(Box::new(a), Box::new(b)),
                    171 => Term::Ne(Box::new(a), Box::new(b)),
                    // x || false, x && true: x
                    166 if b == Term::B(false) => a,
                    166 if a == Term::B(false) => b,
                    167 if b == Term::B(true) => a,
                    167 if a == Term::B(true) => b,
                    167 => Term::And(Box::new(a), Box::new(b)),
                    _ => Term::Unknown,
                };
                terms.insert(o[1], term);
            }
            168 => {
                let term = Term::Not(Box::new(t(&terms, o[2])));
                terms.insert(o[1], term);
            }
            // OpSNegate, OpNot
            126 | 200 => {
                let x = Box::new(t(&terms, o[2]));
                let term = if op == 126 { Term::Neg(x) } else { Term::Inv(x) };
                terms.insert(o[1], term);
            }
            OP_STORE => {
                let sc = ptr_sc.get(&o[0]).copied();
                match sc {
                    Some(SC_FUNCTION) => {
                        let is_var = body.iter().any(|x| x.1 == OP_VARIABLE && x.2[1] == o[0]);
                        if let Some(g) = guard.as_mut() {
                            if is_var {
                                g.5.push(o[0]);
                            }
                            vars.remove(&o[0]);
                        } else if is_var {
                            let term = t(&terms, o[1]);
                            vars.insert(o[0], term);
                        } else {
                            // a part of a function variable: what it holds is no longer followed
                            break 'walk;
                        }
                    }
                    Some(6) | Some(SC_WORKGROUP) => {}
                    Some(SC_UNIFORM) | Some(SC_STORAGE_BUFFER) => {
                        // any value the preamble computes: the first part runs the same preamble in the dispatch's
                        // own first workgroup, so it stores what the first invocation would (`2ce9071c2f22d74f`
                        // stores a value it set to 1 under the same test)
                        match guard.as_mut() {
                            Some(g) => g.4 += 1,
                            None => break 'walk,
                        }
                    }
                    _ => break 'walk,
                }
            }
            OP_SELECTION_MERGE if guard.is_none() => {
                let merge = o[0];
                let (Some(&(bat, bop, b)), Some(&(_, lop, l))) = (body.get(k + 1), body.get(k + 2))
                else {
                    break 'walk;
                };
                if bop != OP_BRANCH_CONDITIONAL || b[2] != merge || b[1] == merge || lop != OP_LABEL || l[0] != b[1]
                {
                    break 'walk;
                }
                guard = Some((t(&terms, b[0]), merge, bat, k + 2, 0, Vec::new()));
                k += 3;
                continue;
            }
            OP_BRANCH => {
                let next = body.get(k + 1);
                if !matches!(next, Some(&(_, OP_LABEL, l)) if l[0] == o[0]) {
                    break 'walk;
                }
                if let Some((cond, merge, bat, from, stores, written)) = guard.take() {
                    if o[0] != merge {
                        break 'walk;
                    }
                    for w in &written {
                        vars.remove(w);
                    }
                    if stores > 0 {
                        let f = first_invocation_form(&cond, local);
                        if f == 0 || (form != 0 && f != form) {
                            break 'walk;
                        }
                        form = f;
                        found.push((bat, merge, from, k));
                        for w in written {
                            written_in_store_blocks.push((w, from, k));
                        }
                    }
                }
            }
            // anything else that branches, loops, synchronizes, writes memory or ends the program: past the preamble
            OP_BRANCH_CONDITIONAL | OP_SELECTION_MERGE | OP_LOOP_MERGE | OP_SWITCH | OP_RETURN | 254 | 252 | 255
            | 4416 | 5380 | 57 | 224 | 225 | 99 | OP_COPY_MEMORY | 227..=242 | 318 | 319 | 6035 | OP_PHI => {
                break 'walk;
            }
            _ => {
                // other results (samples, ballots, conversions): values the test does not follow
                if let Some(&r) = o.get(1) {
                    terms.entry(r).or_insert(Term::Unknown);
                }
            }
        }
        k += 1;
    }
    let (_, last_merge, _, _) = *found.last()?;
    // the function variables a store block writes are read nowhere else (the second part runs without them)
    for &(var, from, to) in &written_in_store_blocks {
        let read_outside = body
            .iter()
            .enumerate()
            .any(|(j, x)| (j < from || j > to) && x.1 == OP_LOAD && x.2[2] == var);
        if read_outside {
            return None;
        }
    }
    // the last merge block is entered only from its guarded block (it becomes the first part's return)
    let entered = body
        .iter()
        .filter(|x| {
            (x.1 == OP_BRANCH && x.2[0] == last_merge)
                || (x.1 == OP_BRANCH_CONDITIONAL && (x.2[1] == last_merge || x.2[2] == last_merge))
                || (x.1 == OP_SWITCH && x.2[1..].contains(&last_merge))
        })
        .count();
    let phi = body
        .iter()
        .any(|x| x.1 == OP_PHI && x.2[2..].iter().skip(1).step_by(2).any(|&p| p == last_merge));
    if entered != 2 || phi {
        return None;
    }
    Some(FirstStore {
        branches: found.iter().map(|f| f.0).collect(),
        last_merge,
        form,
        bool_ty,
        first_fn,
    })
}

#[cfg(test)]
mod first_store_tests {
    use super::*;

    /// A compute module shaped as the translator writes Mario Kart World's 8x4 scenery program 811ae21f81975fcb:
    /// function variables, the first-invocation test `(wg.x * 8 + lid.x | (wg.y << 2) + lid.y) != 0`, a guarded
    /// assignment, the guarded reset `sb[k] = 0`, then an atomic add to the same buffer.
    fn module(local: [u32; 3], test_y_shift: u32, extra_load: bool) -> Vec<u32> {
        // ids: 1 void, 2 fn type, 3 uint, 4 bool, 5 uvec3, 6 ptr Input uvec3, 7 ptr Input uint, 8 wg var, 9 lid var,
        // 10 ptr Function uint, 11 ptr Uniform uint, 12 sbuf var (ptr Uniform struct, its type 13/14), 15-18 consts,
        // 20 main, 21.. instructions
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 200, 0];
        w.extend(ins(OP_ENTRY_POINT, &[5, 20, 0x6e69_616d, 0, 8, 9]));
        w.extend(ins(16, &[20, 17, local[0], local[1], local[2]]));
        w.extend(ins(OP_DECORATE, &[8, 11, 26]));
        w.extend(ins(OP_DECORATE, &[9, 11, 27]));
        w.extend(ins(19, &[1]));
        w.extend(ins(33, &[2, 1]));
        w.extend(ins(21, &[3, 32, 0]));
        w.extend(ins(20, &[4]));
        w.extend(ins(23, &[5, 3, 3]));
        w.extend(ins(OP_TYPE_POINTER, &[6, 1, 5]));
        w.extend(ins(OP_TYPE_POINTER, &[7, 1, 3]));
        w.extend(ins(OP_VARIABLE, &[6, 8, 1]));
        w.extend(ins(OP_VARIABLE, &[6, 9, 1]));
        w.extend(ins(OP_TYPE_POINTER, &[10, 7, 3]));
        w.extend(ins(OP_TYPE_POINTER, &[11, 2, 3]));
        w.extend(ins(29, &[13, 3])); // runtime array
        w.extend(ins(30, &[14, 13])); // struct
        w.extend(ins(OP_TYPE_POINTER, &[16, 2, 14]));
        w.extend(ins(OP_VARIABLE, &[16, 12, 2]));
        w.extend(ins(43, &[3, 15, 0]));
        w.extend(ins(43, &[3, 17, 1]));
        w.extend(ins(43, &[3, 18, local[0]]));
        w.extend(ins(43, &[3, 19, test_y_shift]));
        w.extend(ins(OP_FUNCTION, &[1, 20, 0, 2]));
        w.extend(ins(248, &[21]));
        w.extend(ins(OP_VARIABLE, &[10, 22, 7])); // index x
        w.extend(ins(OP_VARIABLE, &[10, 23, 7])); // guarded assignment
        w.extend(ins(OP_VARIABLE, &[10, 24, 7])); // the store block's own variable
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 30, 8, 15])); // wg.x
        w.extend(ins(OP_LOAD, &[3, 31, 30]));
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 32, 9, 15])); // lid.x
        w.extend(ins(OP_LOAD, &[3, 33, 32]));
        w.extend(ins(132, &[3, 34, 31, 18])); // wg.x * LX
        w.extend(ins(128, &[3, 35, 34, 33]));
        w.extend(ins(OP_STORE, &[22, 35]));
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 36, 8, 17])); // wg.y
        w.extend(ins(OP_LOAD, &[3, 37, 36]));
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 38, 9, 17])); // lid.y
        w.extend(ins(OP_LOAD, &[3, 39, 38]));
        w.extend(ins(196, &[3, 40, 37, 19])); // wg.y << s
        w.extend(ins(128, &[3, 41, 40, 39]));
        w.extend(ins(OP_LOAD, &[3, 42, 22]));
        w.extend(ins(197, &[3, 43, 42, 41]));
        w.extend(ins(171, &[4, 44, 43, 15]));
        w.extend(ins(168, &[4, 45, 44]));
        // if (!p) r = 1 (a guarded assignment)
        w.extend(ins(OP_SELECTION_MERGE, &[51, 0]));
        w.extend(ins(250, &[45, 50, 51]));
        w.extend(ins(248, &[50]));
        w.extend(ins(OP_STORE, &[23, 17]));
        w.extend(ins(249, &[51]));
        w.extend(ins(248, &[51]));
        // if (!p) { t = r; sb[t] = 0 }
        w.extend(ins(OP_SELECTION_MERGE, &[53, 0]));
        w.extend(ins(250, &[45, 52, 53]));
        w.extend(ins(248, &[52]));
        w.extend(ins(OP_LOAD, &[3, 54, 23]));
        w.extend(ins(OP_STORE, &[24, 54]));
        w.extend(ins(OP_LOAD, &[3, 55, 24]));
        w.extend(ins(OP_ACCESS_CHAIN, &[11, 56, 12, 15, 55]));
        w.extend(ins(OP_STORE, &[56, 15]));
        w.extend(ins(249, &[53]));
        w.extend(ins(248, &[53]));
        if extra_load {
            w.extend(ins(OP_LOAD, &[3, 60, 24]));
        }
        w.extend(ins(OP_ACCESS_CHAIN, &[11, 57, 12, 15, 15]));
        w.extend(ins(234, &[3, 58, 57, 17, 15, 17])); // atomic add
        w.extend(ins(OP_RETURN, &[]));
        w.extend(ins(56, &[]));
        w
    }

    fn ops(w: &[u32]) -> Vec<u32> {
        let (mut v, mut i) = (vec![], 5);
        while i < w.len() {
            v.push(w[i] & 0xffff);
            i += (w[i] >> 16) as usize;
        }
        v
    }

    /// A compute module shaped as the translator writes Mario Kart World's scenery-list programs (nxnative's names):
    /// `three` false: `2ce9071c2f22d74f` (64x1): `p = ~lid.x + 1 != wg.x << 6`, `v = ~lid.x + 1; if (!p) v = 1`,
    /// `if (!p) sb[0] = 0`, `if (!p) sb[2] = v`, a barrier, an atomic add. `three` true: `0823b08c2027a38d` (8x8): the
    /// test `wg.z == 0 && (~lid.x + 1 == wg.x << 3) && !(~lid.y + 1 != wg.y << 3)` (without the y test when `no_y`),
    /// `sb[1] = 0`, a barrier, an atomic add.
    fn scenery_module(three: bool, no_y: bool) -> Vec<u32> {
        // ids: 1 void, 2 fn type, 3 uint, 4 bool, 5 uvec3, 6 ptr Input uvec3, 7 ptr Input uint, 8 wg var, 9 lid var,
        // 10 ptr Function uint, 11 ptr Uniform uint, 12 sbuf var, 13/14 its types, 16 ptr Uniform struct,
        // 26 ptr Function bool, 15 0, 17 1, 18 the shift, 19 2, 25 the scope / semantics, 20 main
        let (local, shift) = if three { ([8, 8, 1], 3) } else { ([64, 1, 1], 6) };
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 300, 0];
        w.extend(ins(OP_ENTRY_POINT, &[5, 20, 0x6e69_616d, 0, 8, 9]));
        w.extend(ins(16, &[20, 17, local[0], local[1], local[2]]));
        w.extend(ins(OP_DECORATE, &[8, 11, 26]));
        w.extend(ins(OP_DECORATE, &[9, 11, 27]));
        w.extend(ins(19, &[1]));
        w.extend(ins(33, &[2, 1]));
        w.extend(ins(21, &[3, 32, 0]));
        w.extend(ins(20, &[4]));
        w.extend(ins(23, &[5, 3, 3]));
        w.extend(ins(OP_TYPE_POINTER, &[6, 1, 5]));
        w.extend(ins(OP_TYPE_POINTER, &[7, 1, 3]));
        w.extend(ins(OP_VARIABLE, &[6, 8, 1]));
        w.extend(ins(OP_VARIABLE, &[6, 9, 1]));
        w.extend(ins(OP_TYPE_POINTER, &[10, 7, 3]));
        w.extend(ins(OP_TYPE_POINTER, &[11, 2, 3]));
        w.extend(ins(OP_TYPE_POINTER, &[26, 7, 4]));
        w.extend(ins(29, &[13, 3]));
        w.extend(ins(30, &[14, 13]));
        w.extend(ins(OP_TYPE_POINTER, &[16, 2, 14]));
        w.extend(ins(OP_VARIABLE, &[16, 12, 2]));
        w.extend(ins(43, &[3, 15, 0]));
        w.extend(ins(43, &[3, 17, 1]));
        w.extend(ins(43, &[3, 18, shift]));
        w.extend(ins(43, &[3, 19, 2]));
        w.extend(ins(43, &[3, 25, 264]));
        w.extend(ins(OP_FUNCTION, &[1, 20, 0, 2]));
        w.extend(ins(248, &[21]));
        w.extend(ins(OP_VARIABLE, &[10, 22, 7])); // v (the guarded assignment's variable)
        w.extend(ins(OP_VARIABLE, &[10, 23, 7])); // its copy
        w.extend(ins(OP_VARIABLE, &[26, 24, 7])); // p
        // -lid.x == wg.x << s, as `~lid.x + 1` against a shift
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 30, 8, 15]));
        w.extend(ins(OP_LOAD, &[3, 31, 30]));
        w.extend(ins(196, &[3, 32, 31, 18]));
        w.extend(ins(OP_ACCESS_CHAIN, &[7, 33, 9, 15]));
        w.extend(ins(OP_LOAD, &[3, 34, 33]));
        w.extend(ins(200, &[3, 35, 34]));
        w.extend(ins(128, &[3, 36, 35, 17]));
        let (cond, stored) = if three {
            w.extend(ins(170, &[4, 37, 36, 32])); // x: -lid.x == wg.x << 3
            w.extend(ins(OP_ACCESS_CHAIN, &[7, 60, 8, 19])); // wg.z
            w.extend(ins(OP_LOAD, &[3, 61, 60]));
            w.extend(ins(170, &[4, 62, 61, 15]));
            let xy = if no_y {
                37
            } else {
                w.extend(ins(OP_ACCESS_CHAIN, &[7, 63, 8, 17])); // wg.y
                w.extend(ins(OP_LOAD, &[3, 64, 63]));
                w.extend(ins(196, &[3, 65, 64, 18]));
                w.extend(ins(OP_ACCESS_CHAIN, &[7, 66, 9, 17])); // lid.y
                w.extend(ins(OP_LOAD, &[3, 67, 66]));
                w.extend(ins(200, &[3, 68, 67]));
                w.extend(ins(128, &[3, 69, 68, 17]));
                w.extend(ins(171, &[4, 70, 69, 65]));
                w.extend(ins(168, &[4, 71, 70]));
                w.extend(ins(167, &[4, 72, 37, 71]));
                72
            };
            w.extend(ins(167, &[4, 73, 62, xy]));
            (73, None)
        } else {
            w.extend(ins(171, &[4, 37, 36, 32]));
            w.extend(ins(OP_STORE, &[24, 37]));
            w.extend(ins(OP_STORE, &[22, 36]));
            w.extend(ins(OP_LOAD, &[4, 38, 24]));
            w.extend(ins(168, &[4, 39, 38]));
            // if (!p) v = 1 (no memory written: left in both parts)
            w.extend(ins(OP_SELECTION_MERGE, &[51, 0]));
            w.extend(ins(250, &[39, 50, 51]));
            w.extend(ins(248, &[50]));
            w.extend(ins(OP_STORE, &[22, 17]));
            w.extend(ins(249, &[51]));
            w.extend(ins(248, &[51]));
            w.extend(ins(OP_LOAD, &[3, 40, 22]));
            w.extend(ins(OP_STORE, &[23, 40]));
            (39, Some(23))
        };
        // if (cond) sb[k] = 0
        w.extend(ins(OP_SELECTION_MERGE, &[53, 0]));
        w.extend(ins(250, &[cond, 52, 53]));
        w.extend(ins(248, &[52]));
        w.extend(ins(OP_ACCESS_CHAIN, &[11, 41, 12, 15, if three { 17 } else { 15 }]));
        w.extend(ins(OP_STORE, &[41, 15]));
        w.extend(ins(249, &[53]));
        w.extend(ins(248, &[53]));
        if let Some(v) = stored {
            // if (cond) sb[2] = v (the value set under the same test)
            w.extend(ins(OP_SELECTION_MERGE, &[55, 0]));
            w.extend(ins(250, &[cond, 54, 55]));
            w.extend(ins(248, &[54]));
            w.extend(ins(OP_ACCESS_CHAIN, &[11, 42, 12, 15, 19]));
            w.extend(ins(OP_LOAD, &[3, 43, v]));
            w.extend(ins(OP_STORE, &[42, 43]));
            w.extend(ins(249, &[55]));
            w.extend(ins(248, &[55]));
        }
        w.extend(ins(224, &[19, 19, 25])); // barrier
        w.extend(ins(OP_ACCESS_CHAIN, &[11, 44, 12, 15, 15]));
        w.extend(ins(234, &[3, 45, 44, 17, 15, 17])); // atomic add
        w.extend(ins(OP_RETURN, &[]));
        w.extend(ins(56, &[]));
        w
    }

    #[test]
    fn the_scenery_lists_reset_is_split_off() {
        // 2ce9071c2f22d74f: one row, a negated index, a stored value set under the test
        let w = scenery_module(false, false);
        let (first, form) = first_store(&w, 1).expect("the 64x1 scenery-list reset");
        assert_eq!(form, 0b001, "the x axis tested");
        let (rest, _) = first_store(&w, 2).unwrap();
        // the new IDs: true, false, the return label, the continue label
        let t = w[3];
        assert_eq!(first[3], t + 4);
        // part 1: a return right after the last guarded store's merge (label 55)
        assert!(first.windows(4).any(|x| x == [(4 << 16) | 250, t, t + 2, t + 3]));
        assert!(first.windows(3).any(|x| x == [(2 << 16) | 248, t + 2, (1 << 16) | OP_RETURN]));
        // part 2: both stores' branches on false, the guarded assignment's left alone
        assert!(rest.windows(4).any(|x| x == [(4 << 16) | 250, t + 1, 52, 53]));
        assert!(rest.windows(4).any(|x| x == [(4 << 16) | 250, t + 1, 54, 55]));
        assert!(rest.windows(4).any(|x| x == [(4 << 16) | 250, 39, 50, 51]));
        // 0823b08c2027a38d: 8x8, three axes in a logical and
        let w = scenery_module(true, false);
        let (_, form) = first_store(&w, 1).expect("the 8x8 scenery-list reset");
        assert_eq!(form, 0b111, "x and y by their index, z by its workgroup");
        // without the y test, every row of the first workgroup would reset: not split
        assert!(first_store(&scenery_module(true, true), 1).is_none());
    }

    #[test]
    fn the_first_invocation_reset_is_split_off() {
        let w = module([8, 4, 1], 2, false);
        let (first, form) = first_store(&w, 1).unwrap();
        assert_eq!(form, 0b011, "(idx.x | idx.y) == 0: the x and y axes tested");
        let (rest, _) = first_store(&w, 2).unwrap();
        assert_eq!(first[3], 204);
        // part 1: the constants, then a return right after the reset's merge label
        let o = ops(&first);
        let fun = o.iter().position(|&x| x == OP_FUNCTION).unwrap();
        assert_eq!(&o[fun - 2..fun], &[41, 42]);
        assert!(first.windows(4).any(|x| x == [(4 << 16) | 250, 200, 202, 203]), "branch on true to the return");
        assert!(first.windows(3).any(|x| x == [(2 << 16) | 248, 202, (1 << 16) | OP_RETURN]));
        // part 2: the reset's branch on false, the guarded assignment's left alone
        assert!(rest.windows(4).any(|x| x == [(4 << 16) | 250, 201, 52, 53]));
        assert!(rest.windows(4).any(|x| x == [(4 << 16) | 250, 45, 50, 51]));
        assert_eq!(ops(&rest).iter().filter(|&&x| x == OP_RETURN).count(), 1);
    }

    #[test]
    fn other_programs_are_left_alone() {
        // the test's shift does not match the workgroup's height (4 = 1 << 2)
        assert!(first_store(&module([8, 4, 1], 3, false), 1).is_none());
        // a workgroup two deep: (idx.x | idx.y) == 0 is not the first invocation alone
        assert!(first_store(&module([8, 4, 2], 2, false), 1).is_none());
        // the store block's variable read after it
        assert!(first_store(&module([8, 4, 1], 2, true), 1).is_none());
    }

    /// Both parts of every module of a folder (`NXGFX_SPVFIX_IN`) that has the preamble, written to `NXGFX_SPVFIX_OUT`
    /// as `<name>.first.spv` / `<name>.rest.spv` for spirv-val; opt-in:
    /// `cargo test -p graphics --lib first_store_folder -- --ignored`.
    #[test]
    #[ignore]
    fn first_store_folder() {
        let (Ok(i), Ok(o)) = (std::env::var("NXGFX_SPVFIX_IN"), std::env::var("NXGFX_SPVFIX_OUT")) else {
            return;
        };
        std::fs::create_dir_all(&o).unwrap();
        for e in std::fs::read_dir(&i).unwrap().flatten() {
            let b = std::fs::read(e.path()).unwrap();
            if b.len() % 4 != 0 || e.path().extension().is_none_or(|x| x != "spv") {
                continue;
            }
            let w: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            for part in [1u8, 2] {
                let Some((out, form)) = first_store(&w, part) else {
                    break;
                };
                let stem = e.path().file_stem().unwrap().to_string_lossy().into_owned();
                let name = format!("{stem}.{}.spv", if part == 1 { "first" } else { "rest" });
                let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
                std::fs::write(std::path::Path::new(&o).join(&name), bytes).unwrap();
                eprintln!("{name}: form {form}");
            }
        }
    }
}

/// `draw_params`: a vertex shader's reads of the NVN driver bank's base instance (c0 byte 0x644, `vp_c0[100].y`) read
/// the `BaseInstance` built-in instead, as Ryujinx's own `DrawParametersReplace` does when the host has the draw
/// parameters. On the console the word holds the draw's base instance whatever made the draw; here c0 is built on the
/// CPU, which knows an indirect draw's base instance only as the record the GPU wrote (`exec::c0_bytes` wrote the
/// CPU's 0). Mario Kart World's scenery vertex shaders index their instance list with `InstanceIndex - BaseInstance +
/// c0[0x644]`, and the culling places each kind's instances at a base it allocates on the GPU in no fixed order: with
/// 0 in c0 the shrubs and cacti drew other kinds' instances in some frames (objects in one frame and gone the next;
/// MKW-FLICK). Vulkan's `BaseInstance` is the draw's `firstInstance`, the same value as c0's for a direct draw. A
/// module without a `BaseInstance` variable gets one (with the DrawParameters capability, 32-bit int and Input pointer
/// types as needed). None when the module is not a vertex shader or has no such read.
pub fn draw_params(words: &[u32]) -> Option<(Vec<u32>, usize)> {
    let w = with_base_instance(words)?;
    draw_params_read(&w)
}

/// `words` with a `BaseInstance` input variable (the module as it is when it has one); None when it is not one
/// vertex entry point's module.
fn with_base_instance(words: &[u32]) -> Option<Vec<u32>> {
    const OP_CAPABILITY: u32 = 17;
    const OP_TYPE_INT: u32 = 21;
    const CAP_DRAW_PARAMETERS: u32 = 4427;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v: Vec<(usize, u32, usize)> = Vec::new();
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    let ops = |&(i, _, n): &(usize, u32, usize)| &words[i + 1..i + n];
    let eps: Vec<_> = v.iter().filter(|x| x.1 == OP_ENTRY_POINT).copied().collect();
    if eps.len() != 1 || ops(&eps[0])[0] != 0 {
        return None;
    }
    if v.iter().any(|x| x.1 == OP_DECORATE && ops(x).len() >= 3 && ops(x)[1] == 11 && ops(x)[2] == 4425) {
        return Some(words.to_vec());
    }
    let first_fn = v.iter().find(|x| x.1 == OP_FUNCTION)?.0;
    let has_cap = v.iter().any(|x| x.1 == OP_CAPABILITY && ops(x)[0] == CAP_DRAW_PARAMETERS);
    let last_cap = v.iter().filter(|x| x.1 == OP_CAPABILITY).last()?.0;
    // the new decoration goes after the last annotation (or, with none, after the entry point, modes and debug names)
    let after = |pick: &dyn Fn(u32) -> bool| {
        v.iter().take_while(|x| x.0 < first_fn).filter(|x| pick(x.1)).last().map(|x| x.0 + x.2)
    };
    let decor_end = after(&|op| matches!(op, 71..=75 | 332 | 5632 | 5633))
        .or_else(|| after(&|op| matches!(op, 3..=7 | 15 | 16 | 330 | 331)))?;
    let int =v.iter().filter(|x| x.1 == OP_TYPE_INT && x.0 < first_fn).find_map(|x| {
        let o = ops(x);
        (o[1] == 32 && o[2] == 1).then_some(o[0])
    });
    let mut bound = words[3];
    let mut fresh = || {
        bound += 1;
        bound - 1
    };
    let int_id = int.unwrap_or_else(&mut fresh);
    let ptr = int.and_then(|t| {
        v.iter().filter(|x| x.1 == OP_TYPE_POINTER && x.0 < first_fn).find_map(|x| {
            let o = ops(x);
            (o[1] == 1 && o[2] == t).then_some(o[0])
        })
    });
    let ptr_id = ptr.unwrap_or_else(&mut fresh);
    let var = fresh();
    let mut out = Vec::with_capacity(words.len() + 16);
    out.extend_from_slice(&words[..5]);
    for &(i, op, n) in &v {
        if i == first_fn {
            if int.is_none() {
                out.extend(ins(OP_TYPE_INT, &[int_id, 32, 1]));
            }
            if ptr.is_none() {
                out.extend(ins(OP_TYPE_POINTER, &[ptr_id, 1, int_id]));
            }
            out.extend(ins(OP_VARIABLE, &[ptr_id, var, 1]));
        }
        if op == OP_ENTRY_POINT {
            // the interface gets the new input
            let mut e = words[i..i + n].to_vec();
            e.push(var);
            e[0] = ((n as u32 + 1) << 16) | OP_ENTRY_POINT;
            out.extend(e);
        } else {
            out.extend_from_slice(&words[i..i + n]);
        }
        if i == last_cap && !has_cap {
            out.extend(ins(OP_CAPABILITY, &[CAP_DRAW_PARAMETERS]));
        }
        if i + n == decor_end {
            out.extend(ins(OP_DECORATE, &[var, 11, 4425]));
        }
    }
    out[3] = bound;
    Some(out)
}

/// `draw_params` on a module that has a `BaseInstance` variable.
fn draw_params_read(words: &[u32]) -> Option<(Vec<u32>, usize)> {
    const OP_CONSTANT: u32 = 43;
    const OP_BITCAST: u32 = 124;
    const BUILTIN: u32 = 11;
    const BASE_INSTANCE: u32 = 4425;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v: Vec<(usize, u32, usize)> = Vec::new();
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    let ops = |&(i, _, n): &(usize, u32, usize)| &words[i + 1..i + n];
    // a vertex entry point (execution model 0)
    let eps: Vec<_> = v.iter().filter(|x| x.1 == OP_ENTRY_POINT).collect();
    if eps.len() != 1 || ops(eps[0])[0] != 0 {
        return None;
    }
    // c0: the variable named `vp_c0` (the translator's name for the vertex stage's driver bank)
    let c0 = v.iter().filter(|x| x.1 == OP_NAME).find_map(|x| {
        let o = ops(x);
        let name: Vec<u8> = o[1..].iter().flat_map(|w| w.to_le_bytes()).take_while(|&b| b != 0).collect();
        (name == b"vp_c0").then_some(o[0])
    })?;
    let base = v
        .iter()
        .filter(|x| x.1 == OP_DECORATE)
        .find_map(|x| {
            let o = ops(x);
            (o.len() >= 3 && o[1] == BUILTIN && o[2] == BASE_INSTANCE).then_some(o[0])
        })?;
    // its type: the pointee of the variable's pointer type
    let base_ptr = v.iter().filter(|x| x.1 == OP_VARIABLE).find_map(|x| {
        let o = ops(x);
        (o[1] == base).then_some(o[0])
    })?;
    let base_ty = v.iter().filter(|x| x.1 == OP_TYPE_POINTER).find_map(|x| {
        let o = ops(x);
        (o[0] == base_ptr).then_some(o[2])
    })?;
    let consts: HashMap<u32, u32> = v
        .iter()
        .filter(|x| x.1 == OP_CONSTANT && x.2 == 4)
        .map(|x| (ops(x)[1], ops(x)[2]))
        .collect();
    // pointers to c0[0][100][1]: the word at byte 0x644 of a bank of vec4s
    let ptrs: Vec<u32> = v
        .iter()
        .filter(|x| matches!(x.1, OP_ACCESS_CHAIN | OP_IN_BOUNDS_ACCESS_CHAIN))
        .filter_map(|x| {
            let o = ops(x);
            let idx: Vec<Option<u32>> = o[3..].iter().map(|id| consts.get(id).copied()).collect();
            (o[2] == c0 && idx == [Some(0), Some(100), Some(1)]).then_some(o[1])
        })
        .collect();
    let loads: Vec<usize> = v
        .iter()
        .filter(|x| x.1 == OP_LOAD && ptrs.contains(&ops(x)[2]))
        .map(|x| x.0)
        .collect();
    if loads.is_empty() {
        return None;
    }
    let mut bound = words[3];
    let mut out = Vec::with_capacity(words.len() + loads.len() * 4);
    out.extend_from_slice(&words[..5]);
    for &(i, _, n) in &v {
        if loads.contains(&i) {
            // `%r = OpLoad %t %p` -> `%b = OpLoad %int %BaseInstance; %r = OpBitcast %t %b`
            let (ty, r) = (words[i + 1], words[i + 2]);
            let b = bound;
            bound += 1;
            out.extend(ins(OP_LOAD, &[base_ty, b, base]));
            out.extend(ins(OP_BITCAST, &[ty, r, b]));
        } else {
            out.extend_from_slice(&words[i..i + n]);
        }
    }
    out[3] = bound;
    Some((out, loads.len()))
}

#[cfg(test)]
mod draw_params_tests {
    use super::*;

    /// A vertex shader shaped as the translator writes MKW's shrub shader `def3f05b1930ac56`: `BaseInstance`
    /// declared (the instance ID is `InstanceIndex - BaseInstance`), and the instance list indexed with that plus
    /// `vp_c0[100].y`, which `name` names (`vp_c0`, or another bank).
    fn module(name: &[u8; 8]) -> Vec<u32> {
        // ids: 1 void, 2 fn, 3 int, 4 float, 5 vec4, 6 arr[256] vec4, 7 struct, 8 ptr Uniform struct, 9 c0 var,
        // 10 ptr Uniform float, 11 ptr Input int, 12 BaseInstance var, 13-16 consts 0, 100, 1, 256, 20 main
        let mut w = vec![0x0723_0203, 0x0001_0300, 0, 100, 0];
        w.extend(ins(OP_ENTRY_POINT, &[0, 20, 0x6e69_616d, 0, 12]));
        let n: Vec<u32> = name.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        w.extend(ins(OP_NAME, &[9, n[0], n[1], 0]));
        w.extend(ins(OP_DECORATE, &[12, 11, 4425]));
        w.extend(ins(19, &[1]));
        w.extend(ins(33, &[2, 1]));
        w.extend(ins(21, &[3, 32, 1]));
        w.extend(ins(22, &[4, 32]));
        w.extend(ins(23, &[5, 4, 4]));
        w.extend(ins(43, &[3, 13, 0]));
        w.extend(ins(43, &[3, 14, 100]));
        w.extend(ins(43, &[3, 15, 1]));
        w.extend(ins(43, &[3, 16, 256]));
        w.extend(ins(28, &[6, 5, 16]));
        w.extend(ins(30, &[7, 6]));
        w.extend(ins(OP_TYPE_POINTER, &[8, 2, 7]));
        w.extend(ins(OP_TYPE_POINTER, &[10, 2, 4]));
        w.extend(ins(OP_TYPE_POINTER, &[11, 1, 3]));
        w.extend(ins(OP_VARIABLE, &[8, 9, 2]));
        w.extend(ins(OP_VARIABLE, &[11, 12, 1]));
        w.extend(ins(OP_FUNCTION, &[1, 20, 0, 2]));
        w.extend(ins(248, &[21]));
        w.extend(ins(OP_ACCESS_CHAIN, &[10, 30, 9, 13, 14, 15])); // c0[0][100][1]
        w.extend(ins(OP_LOAD, &[4, 31, 30]));
        w.extend(ins(124, &[3, 32, 31]));
        w.extend(ins(OP_ACCESS_CHAIN, &[10, 33, 9, 13, 14, 13])); // c0[0][100][0]: left alone
        w.extend(ins(OP_LOAD, &[4, 34, 33]));
        w.extend(ins(OP_RETURN, &[]));
        w.extend(ins(56, &[]));
        w
    }

    #[test]
    fn the_driver_banks_base_instance_reads_the_draws_own() {
        let w = module(b"vp_c0\0\0\0");
        let (out, n) = draw_params(&w).expect("a read of c0's base instance");
        assert_eq!(n, 1);
        assert_eq!(out[3], 101);
        // %100 = OpLoad %int %BaseInstance; %31 = OpBitcast %float %100
        assert!(out.windows(4).any(|x| x == [(4 << 16) | OP_LOAD, 3, 100, 12]));
        assert!(out.windows(4).any(|x| x == [(4 << 16) | 124, 4, 31, 100]));
        assert!(!out.windows(4).any(|x| x == [(4 << 16) | OP_LOAD, 4, 31, 30]));
        // the other word of the same vec4 is still read from c0
        assert!(out.windows(4).any(|x| x == [(4 << 16) | OP_LOAD, 4, 34, 33]));
    }

    #[test]
    fn a_module_without_base_instance_gets_one() {
        // the module without its BaseInstance variable, decoration and interface entry (74 of MKW's vertex shaders)
        let mut w = module(b"vp_c0\0\0\0");
        let strip = |w: &mut Vec<u32>, pat: &[u32]| {
            let at = w.windows(pat.len()).position(|x| x == pat).unwrap();
            w.drain(at..at + pat.len());
        };
        strip(&mut w, &ins(OP_DECORATE, &[12, 11, 4425]));
        strip(&mut w, &ins(OP_VARIABLE, &[11, 12, 1]));
        let ep = w.iter().position(|&x| x & 0xffff == OP_ENTRY_POINT).unwrap();
        w[ep] -= 1 << 16;
        w.remove(ep + 5);
        w.splice(5..5, ins(17, &[1])); // OpCapability Shader
        let (out, n) = draw_params(&w).expect("a read of c0's base instance");
        assert_eq!(n, 1);
        // a new variable (id 100) of the existing Input int pointer, decorated, in the interface, the capability
        assert!(out.windows(4).any(|x| x == [(4 << 16) | OP_VARIABLE, 11, 100, 1]));
        assert!(out.windows(4).any(|x| x == [(4 << 16) | OP_DECORATE, 100, 11, 4425]));
        assert!(out.windows(6).any(|x| x == [(6 << 16) | OP_ENTRY_POINT, 0, 20, 0x6e69_616d, 0, 100]));
        assert!(out.windows(2).any(|x| x == [(2 << 16) | 17, 4427]));
        assert!(out.windows(4).any(|x| x == [(4 << 16) | OP_LOAD, 3, 101, 100]));
        assert_eq!(out[3], 102);
    }

    #[test]
    fn other_banks_and_stages_are_left_alone() {
        assert!(draw_params(&module(b"vp_c9\0\0\0")).is_none());
        let mut w = module(b"vp_c0\0\0\0");
        w[6] = 4; // a fragment entry point
        assert!(draw_params(&w).is_none());
    }

    /// Every vertex module of a folder (`NXGFX_SPVFIX_IN`) that reads c0's base instance, written to
    /// `NXGFX_SPVFIX_OUT` as `<name>.dp.spv` for spirv-val; opt-in: `cargo test -p graphics --lib draw_params_folder --
    /// --ignored`.
    #[test]
    #[ignore]
    fn draw_params_folder() {
        let (Ok(i), Ok(o)) = (std::env::var("NXGFX_SPVFIX_IN"), std::env::var("NXGFX_SPVFIX_OUT")) else {
            return;
        };
        std::fs::create_dir_all(&o).unwrap();
        let (mut n, mut reads) = (0, 0);
        for e in std::fs::read_dir(&i).unwrap().flatten() {
            let b = std::fs::read(e.path()).unwrap();
            if b.len() % 4 != 0 || e.path().extension().is_none_or(|x| x != "spv") {
                continue;
            }
            let w: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            let Some((out, k)) = draw_params(&w) else { continue };
            n += 1;
            reads += k;
            let stem = e.path().file_stem().unwrap().to_string_lossy().into_owned();
            let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
            std::fs::write(std::path::Path::new(&o).join(format!("{stem}.dp.spv")), bytes).unwrap();
        }
        eprintln!("{n} vertex shaders, {reads} reads of c0's base instance");
    }
}

/// The device has shaderZeroInitializeWorkgroupMemory (set when the device is made): `zero_workgroup` may run.
pub static ZERO_WG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `zero_workgroup`: every Workgroup variable (shared memory, task payload staging) without an initializer gets a
/// null one, so a word the program reads before writing it reads 0, not what the last workgroup on that SM left there.
/// The translated task / mesh shaders take counts and indices from shared memory (a task's mesh-group count at word
/// 357, a mesh shader's primitive count and indices); mkw-recomp's translator zeroes its index array before a mesh
/// shader runs. None when the module has no such variable.
pub fn zero_workgroup(words: &[u32]) -> Option<Vec<u32>> {
    const SC_WORKGROUP: u32 = 4;
    if words.len() < 5 || words[0] != 0x0723_0203 {
        return None;
    }
    let mut v = vec![];
    let mut i = 5;
    while i < words.len() {
        let n = (words[i] >> 16) as usize;
        if n == 0 || i + n > words.len() {
            return None;
        }
        v.push((i, words[i] & 0xffff, n));
        i += n;
    }
    let mut ptrs: HashMap<u32, u32> = HashMap::new();
    let mut sites = 0;
    for &(i, op, n) in &v {
        if op == OP_TYPE_POINTER && n == 4 {
            ptrs.insert(words[i + 1], words[i + 3]);
        }
        if op == OP_FUNCTION {
            break;
        }
        if op == OP_VARIABLE && n == 4 && words[i + 3] == SC_WORKGROUP {
            sites += 1;
        }
    }
    if sites == 0 {
        return None;
    }
    let mut bound = words[3];
    let mut out = Vec::with_capacity(words.len() + sites * 8);
    out.extend_from_slice(&words[..5]);
    let mut in_fn = false;
    for &(i, op, n) in &v {
        in_fn |= op == OP_FUNCTION;
        if !in_fn && op == OP_VARIABLE && n == 4 && words[i + 3] == SC_WORKGROUP {
            if let Some(&t) = ptrs.get(&words[i + 1]) {
                let z = bound;
                bound += 1;
                out.extend(ins(OP_CONSTANT_NULL, &[t, z]));
                out.extend(ins(
                    OP_VARIABLE,
                    &[words[i + 1], words[i + 2], SC_WORKGROUP, z],
                ));
                continue;
            }
        }
        out.extend_from_slice(&words[i..i + n]);
    }
    out[3] = bound;
    Some(out)
}

#[cfg(test)]
mod zero_wg_tests {
    use super::*;

    #[test]
    fn workgroup_variables_get_a_null_initializer() {
        let mut w = vec![0x0723_0203, 0x0001_0000, 0, 50, 0];
        w.extend(ins(21, &[2, 32, 0]));
        w.extend(ins(OP_TYPE_POINTER, &[3, 4, 2])); // Workgroup uint*
        w.extend(ins(OP_TYPE_POINTER, &[4, 3, 2])); // Output uint*
        w.extend(ins(OP_VARIABLE, &[3, 10, 4]));
        w.extend(ins(OP_VARIABLE, &[4, 11, 3]));
        w.extend(ins(OP_FUNCTION, &[2, 12, 0, 13]));
        let out = zero_workgroup(&w).unwrap();
        assert!(
            out.windows(4)
                .any(|x| x == [(3 << 16) | 46, 2, 50, (5 << 16) | 59]),
            "null constant before the variable"
        );
        assert!(
            out.windows(4).any(|x| x == [3, 10, 4, 50]),
            "the variable initialized with it"
        );
        assert!(
            out.windows(3).any(|x| x == [4, 11, 3]),
            "the output variable untouched"
        );
        assert_eq!(out[3], 51);
    }
}
