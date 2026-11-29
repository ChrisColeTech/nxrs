//! The PICA vertex program -> GLSL (3dbrew `GPU/Shader Instruction Set`; Citra/Azahar
//! `shader_interpreter.cpp` for the semantics). Every instruction word becomes one `case` of a
//! `switch (pc)` inside a bounded loop; the PICA control stack (IF/CALL/LOOP frames: final address,
//! return address, repeat count, increment, loop start) lives in local arrays, so every control
//! shape the hardware runs (nested IF/CALL/LOOP, JMP, BREAKC) runs here without a structuriser.
//! After END the output registers are routed to their semantics (`0x050-0x056`).

use super::{PRELUDE, UNIFORM_BOOLS, UNIFORM_INTS};
use std::fmt::Write;

/// what a vertex program's translation depends on
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct VsKey {
    pub code: Vec<u32>,
    pub desc: Vec<u32>,
    pub entry: u32,
    /// which output registers the program writes (bit i = o_i), compacted in order to slots
    pub output_mask: u32,
    /// per slot: four 5-bit semantics (bits 0-4, 8-12, 16-20, 24-28)
    pub output_map: [u32; 7],
}

const COMPONENTS: [char; 4] = ['x', 'y', 'z', 'w'];
/// the bounded loop's step limit (a runaway program ends instead of hanging the GPU)
const MAX_STEPS: u32 = 65536;

fn selector(desc: u32, shift: u32) -> String {
    let field = (desc >> shift) & 0xFF;
    (0..4).map(|c| COMPONENTS[((field >> (6 - 2 * c)) & 3) as usize]).collect()
}

/// a source operand: `reg` with `bits` (5 or 7) of index, address-register `idx` (uniforms only)
fn source(reg: u32, idx: u32, desc: u32, negate_bit: u32, select_shift: u32) -> String {
    let base = if reg < 0x10 {
        format!("v[{reg}]")
    } else if reg < 0x20 {
        format!("r[{}]", reg - 0x10)
    } else {
        let offset = match idx {
            1 => " + a0.x",
            2 => " + a0.y",
            3 => " + aL",
            _ => "",
        };
        format!("uf({}{offset})", reg - 0x20)
    };
    let negate = if desc & (1 << negate_bit) != 0 { "-" } else { "" };
    format!("({negate}{base}.{})", selector(desc, select_shift))
}

fn dest(reg: u32) -> String {
    if reg < 0x10 {
        format!("o[{reg}]")
    } else {
        format!("r[{}]", reg - 0x10)
    }
}

/// `dst.<mask> = value.<mask>;` for the components the descriptor enables
fn store(out: &mut String, dst: u32, desc: u32, value: &str) {
    let mask: String = (0..4).filter(|c| desc & (1 << (3 - c)) != 0).map(|c| COMPONENTS[c as usize]).collect();
    if mask.is_empty() {
        return;
    }
    let _ = write!(out, "{{ vec4 t_ = {value}; {}.{mask} = t_.{mask}; }} ", dest(dst));
}

fn compare(op: u32, a: &str, b: &str) -> String {
    let op = match op {
        0 => "==",
        1 => "!=",
        2 => "<",
        3 => "<=",
        4 => ">",
        _ => ">=",
    };
    format!("({a} {op} {b})")
}

/// the flow-control condition (refx, refy, condop)
fn condition(word: u32) -> String {
    let refx = if (word >> 25) & 1 != 0 { "true" } else { "false" };
    let refy = if (word >> 24) & 1 != 0 { "true" } else { "false" };
    let x = format!("(cond.x == {refx})");
    let y = format!("(cond.y == {refy})");
    match (word >> 22) & 3 {
        0 => format!("({x} || {y})"),
        1 => format!("({x} && {y})"),
        2 => x,
        _ => y,
    }
}

fn push(out: &mut String, final_address: &str, ret: &str, count: &str, inc: &str, loop_start: &str, kind: u32) {
    let _ = write!(
        out,
        "if (sp < 16) {{ st_final[sp] = {final_address}; st_ret[sp] = {ret}; st_count[sp] = {count}; st_inc[sp] = {inc}; st_loop[sp] = {loop_start}; st_kind[sp] = {kind}; sp++; }} "
    );
}

/// one instruction's GLSL (the body of its `case`)
pub fn instruction(pc: u32, word: u32, descs: &[u32]) -> String {
    let opcode = word >> 26;
    let desc_of = |i: u32| descs.get(i as usize).copied().unwrap_or(0);
    let next = pc + 1;
    let mut out = String::new();
    // MAD / MADI
    if opcode >= 0x30 {
        let desc = desc_of(word & 0x1F);
        let idx = (word >> 22) & 3;
        let src1 = (word >> 17) & 0x1F;
        let dst = (word >> 24) & 0x1F;
        let (s2, s3) = if opcode >= 0x38 {
            let src2 = (word >> 10) & 0x7F;
            let src3 = (word >> 5) & 0x1F;
            (source(src2, idx, desc, 13, 14), source(src3, 0, desc, 22, 23))
        } else {
            let src2 = (word >> 12) & 0x1F;
            let src3 = (word >> 5) & 0x7F;
            (source(src2, 0, desc, 13, 14), source(src3, idx, desc, 22, 23))
        };
        let s1 = source(src1, 0, desc, 4, 5);
        store(&mut out, dst, desc, &format!("smul({s1}, {s2}) + {s3}"));
        let _ = write!(out, "pc = {next};");
        return out;
    }
    // CMP
    if opcode >> 1 == 0x17 {
        let desc = desc_of(word & 0x7F);
        let s1 = source((word >> 12) & 0x7F, (word >> 19) & 3, desc, 4, 5);
        let s2 = source((word >> 7) & 0x1F, 0, desc, 13, 14);
        let cx = compare((word >> 24) & 7, &format!("{s1}.x"), &format!("{s2}.x"));
        let cy = compare((word >> 21) & 7, &format!("{s1}.y"), &format!("{s2}.y"));
        let _ = write!(out, "cond = bvec2({cx}, {cy}); pc = {next};");
        return out;
    }
    let desc = desc_of(word & 0x7F);
    let dst = (word >> 21) & 0x1F;
    let idx = (word >> 19) & 3;
    let inverted = matches!(opcode, 0x18..=0x1B);
    let (s1, s2) = if inverted {
        (source((word >> 14) & 0x1F, 0, desc, 4, 5), source((word >> 7) & 0x7F, idx, desc, 13, 14))
    } else {
        (source((word >> 12) & 0x7F, idx, desc, 4, 5), source((word >> 7) & 0x1F, 0, desc, 13, 14))
    };
    let flow_dst = (word >> 10) & 0xFFF;
    let num = word & 0xFF;
    let bool_id = (word >> 22) & 0xF;
    let int_id = (word >> 22) & 3;
    let value = match opcode {
        0x00 => Some(format!("{s1} + {s2}")),
        0x01 => Some(format!("vec4(dot3s({s1}, {s2}))")),
        0x02 => Some(format!("vec4(dot4s({s1}, {s2}))")),
        0x03 | 0x18 => Some(format!("vec4(dot4s(vec4({s1}.xyz, 1.0), {s2}))")),
        0x04 | 0x19 => Some(format!("vec4(1.0, {s1}.y * {s2}.y, {s1}.z, {s2}.w)")),
        0x05 => Some(format!("vec4(exp2({s1}.x))")),
        0x06 => Some(format!("vec4(log2({s1}.x))")),
        0x07 => {
            let _ = write!(out, "cond = bvec2({s1}.x >= 0.0, {s1}.w >= 0.0); ");
            Some(format!("vec4(max({s1}.x, 0.0), clamp({s1}.y, -127.9961, 127.9961), 0.0, max({s1}.w, 0.0))"))
        }
        0x08 => Some(format!("smul({s1}, {s2})")),
        0x09 | 0x1A => Some(format!("vec4(greaterThanEqual({s1}, {s2}))")),
        0x0A | 0x1B => Some(format!("vec4(lessThan({s1}, {s2}))")),
        0x0B => Some(format!("floor({s1})")),
        0x0C => Some(format!("max({s1}, {s2})")),
        0x0D => Some(format!("min({s1}, {s2})")),
        0x0E => Some(format!("vec4(1.0 / {s1}.x)")),
        0x0F => Some(format!("vec4(inversesqrt({s1}.x))")),
        0x13 => Some(s1.clone()),
        _ => None,
    };
    if let Some(value) = value {
        store(&mut out, dst, desc, &value);
        let _ = write!(out, "pc = {next};");
        return out;
    }
    match opcode {
        // MOVA: a0.x / a0.y from the masked x / y components
        0x12 => {
            if desc & 8 != 0 {
                let _ = write!(out, "a0.x = clamp(int({s1}.x), -128, 127); ");
            }
            if desc & 4 != 0 {
                let _ = write!(out, "a0.y = clamp(int({s1}.y), -128, 127); ");
            }
            let _ = write!(out, "pc = {next};");
        }
        // BREAK / BREAKC: leave the innermost loop
        0x20 | 0x23 => {
            let test = if opcode == 0x20 { "true".to_owned() } else { condition(word) };
            let _ = write!(
                out,
                "pc = {next}; if ({test}) {{ while (sp > 0) {{ sp--; if (st_kind[sp] == 1) {{ pc = st_ret[sp]; break; }} }} }}"
            );
        }
        // END
        0x22 => out.push_str("pc = -1;"),
        // CALL, CALLC, CALLU
        0x24..=0x26 => {
            let test = match opcode {
                0x24 => "true".to_owned(),
                0x25 => condition(word),
                _ => format!("ub({bool_id})"),
            };
            let _ = write!(out, "if ({test}) {{ ");
            push(&mut out, &format!("{}", flow_dst + num), &format!("{next}"), "0", "0", "0", 0);
            let _ = write!(out, "pc = {flow_dst}; }} else {{ pc = {next}; }}");
        }
        // IFU, IFC
        0x27 | 0x28 => {
            let test = if opcode == 0x27 { format!("ub({bool_id})") } else { condition(word) };
            let _ = write!(out, "if ({test}) {{ ");
            push(&mut out, &format!("{flow_dst}"), &format!("{}", flow_dst + num), "0", "0", "0", 0);
            let _ = write!(out, "pc = {next}; }} else {{ ");
            push(&mut out, &format!("{}", flow_dst + num), &format!("{}", flow_dst + num), "0", "0", "0", 0);
            let _ = write!(out, "pc = {flow_dst}; }}");
        }
        // LOOP: body [pc + 1, dst], int uniform x + 1 times, aL from y, step z
        0x29 => {
            let _ = write!(out, "{{ ivec4 li = ui({int_id}); aL = li.y; ");
            push(&mut out, &format!("{}", flow_dst + 1), &format!("{}", flow_dst + 1), "li.x", "li.z", &format!("{next}"), 1);
            let _ = write!(out, "pc = {next}; }}");
        }
        // JMPC, JMPU (JMPU jumps when the bool equals !(num & 1))
        0x2C | 0x2D => {
            let test = if opcode == 0x2C {
                condition(word)
            } else {
                format!("(ub({bool_id}) == {})", if num & 1 != 0 { "false" } else { "true" })
            };
            let _ = write!(out, "pc = {test} ? {flow_dst} : {next};");
        }
        // NOP, EMIT/SETEMIT (geometry only) and unknown words: no effect
        _ => {
            let _ = write!(out, "pc = {next};");
        }
    }
    out
}

/// the instructions control can reach from `entry` (3DS-W5c: titles upload the whole 512-word
/// program memory with several programs in it; translating every word made the driver spend ~2 s
/// on each pipeline). Branch targets, both sides of IF/CALL/JMP, loop bodies and the words after
/// them are followed; END stops a path.
pub fn reachable(code: &[u32], entry: u32) -> Vec<bool> {
    let mut seen = vec![false; code.len()];
    let mut work = vec![entry as usize];
    while let Some(pc) = work.pop() {
        if pc >= code.len() || seen[pc] {
            continue;
        }
        seen[pc] = true;
        let word = code[pc];
        let opcode = word >> 26;
        let flow_dst = ((word >> 10) & 0xFFF) as usize;
        let num = (word & 0xFF) as usize;
        match opcode {
            0x22 => {}
            0x24..=0x26 => work.extend([flow_dst, pc + 1]),
            0x27 | 0x28 => work.extend([pc + 1, flow_dst, flow_dst + num]),
            0x29 => work.extend([pc + 1, flow_dst + 1]),
            0x2C | 0x2D => work.extend([flow_dst, pc + 1]),
            _ => work.push(pc + 1),
        }
    }
    seen
}

/// the program with the words control cannot reach cleared and the trailing ones cut (the shader
/// key: two programs in the same memory with the same reachable code share a translation)
pub fn trim(code: &[u32], entry: u32) -> Vec<u32> {
    let live = reachable(code, entry);
    let mut out: Vec<u32> = code.iter().zip(&live).map(|(&w, &l)| if l { w } else { 0 }).collect();
    let end = live.iter().rposition(|&l| l).map_or(0, |i| i + 1);
    out.truncate(end.max(1));
    out
}

/// the semantic slots a key routes: (semantic id, output register, component)
pub fn semantic_routes(key: &VsKey) -> Vec<(u32, u32, usize)> {
    let mut routes = Vec::new();
    let registers: Vec<u32> = (0..16).filter(|i| key.output_mask & (1 << i) != 0).collect();
    for (slot, map) in key.output_map.iter().enumerate() {
        let Some(&register) = registers.get(slot) else { break };
        for c in 0..4 {
            let semantic = (map >> (8 * c)) & 0x1F;
            if semantic < 24 {
                routes.push((semantic, register, c));
            }
        }
    }
    routes
}

/// how many nested CALLs the structured translation inlines
const CALL_DEPTH: u32 = 32;

/// the flow condition of a jump/call/if word as GLSL (`None`: not a conditional form)
fn flow_test(opcode: u32, word: u32) -> String {
    let bool_id = (word >> 22) & 0xF;
    match opcode {
        0x24 | 0x20 => "true".to_owned(),
        0x25 | 0x28 | 0x23 | 0x2C => condition(word),
        0x26 | 0x27 => format!("ub({bool_id})"),
        // JMPU jumps when the bool equals !(num & 1)
        _ => format!("(ub({bool_id}) == {})", if word & 1 != 0 { "false" } else { "true" }),
    }
}

/// emits the instructions of [start, end) as nested GLSL (3DS-W5d). `loops`: how many loops
/// enclose the region (BREAK needs one); `depth`: inlined calls. `budget` bounds the size (calls
/// inlined many times). Err: a shape this translation does not nest (a backward jump, a region
/// that leaves its parent, a BREAK outside a loop); the switch translation runs those.
///
/// `finals`: the end addresses of the regions (call, IF, loop frames) enclosing this one. A JMP
/// forward out of its region (Sonic's skinning program jumps from a subroutine to the shared
/// tail) is emitted as an "escape": the code from its target to END, inlined, which must end the
/// program before it reaches any enclosing frame's end (where the PICA would pop that frame).
#[allow(clippy::too_many_arguments)]
fn region(out: &mut String, key: &VsKey, start: usize, end: usize, loops: u32, depth: u32, budget: &mut usize, finals: &mut Vec<usize>) -> Result<(), String> {
    let code = &key.code;
    let mut pc = start;
    let fail = |pc: usize, word: u32, why: &str| Err(format!("{why} at {pc} ({word:#010x}) in [{start}, {end})"));
    let escape = end == usize::MAX && !finals.is_empty();
    while pc < end {
        if *budget == 0 {
            return fail(pc, 0, "size budget spent");
        }
        if escape && finals.contains(&pc) {
            return fail(pc, 0, "escaped code reaching an enclosing frame's end");
        }
        *budget -= 1;
        let Some(&word) = code.get(pc) else {
            // past the program: the switch's default ends the program
            out.push_str("return; ");
            return Ok(());
        };
        let opcode = word >> 26;
        let dst = ((word >> 10) & 0xFFF) as usize;
        let num = (word & 0xFF) as usize;
        match opcode {
            0x22 => {
                out.push_str("return; ");
                return Ok(());
            }
            0x20 | 0x23 => {
                if loops == 0 {
                    return fail(pc, word, "BREAK outside a loop");
                }
                let _ = write!(out, "if ({}) {{ break; }} ", flow_test(opcode, word));
                if opcode == 0x20 {
                    return Ok(());
                }
                pc += 1;
            }
            0x24..=0x26 => {
                if depth >= CALL_DEPTH || dst + num > code.len() || num == 0 {
                    return fail(pc, word, "CALL too deep, empty or past the code");
                }
                let _ = write!(out, "if ({}) {{ ", flow_test(opcode, word));
                finals.push(dst + num);
                let r = region(out, key, dst, dst + num, loops, depth + 1, budget, finals);
                finals.pop();
                r?;
                out.push_str("} ");
                pc += 1;
            }
            0x27 | 0x28 => {
                if dst < pc + 1 || dst + num > end {
                    return fail(pc, word, "IF leaving its region");
                }
                let _ = write!(out, "if ({}) {{ ", flow_test(opcode, word));
                // both branches return to dst + num (the true branch's frame ends at dst)
                finals.push(dst);
                let r = region(out, key, pc + 1, dst, loops, depth, budget, finals);
                finals.pop();
                r?;
                out.push_str("} else { ");
                finals.push(dst + num);
                let r = region(out, key, dst, dst + num, loops, depth, budget, finals);
                finals.pop();
                r?;
                out.push_str("} ");
                pc = dst + num;
            }
            0x29 => {
                if dst < pc + 1 || dst + 1 > end {
                    return fail(pc, word, "LOOP leaving its region");
                }
                let int_id = (word >> 22) & 3;
                // the body runs x + 1 times; aL starts at y and steps by z between iterations
                let _ = write!(out, "{{ ivec4 li = ui({int_id}); aL = li.y; for (int it = 0; it < 256; it++) {{ ");
                finals.push(dst + 1);
                let r = region(out, key, pc + 1, dst + 1, loops + 1, depth, budget, finals);
                finals.pop();
                r?;
                out.push_str("if (it >= li.x) { break; } aL += li.z; } } ");
                pc = dst + 1;
            }
            0x2C | 0x2D => {
                if dst <= pc {
                    return fail(pc, word, "JMP backward");
                }
                if dst <= end {
                    let _ = write!(out, "if (!({})) {{ ", flow_test(opcode, word));
                    region(out, key, pc + 1, dst, loops, depth, budget, finals)?;
                    out.push_str("} ");
                    pc = dst;
                } else {
                    // out of the region: the code from the target runs to END (an escape)
                    // the PICA compares the pc with the top frame's end only (Azahar
                    // `shader_interpreter.cpp`): the frame just left is the one that matters
                    // The tail is one function a target, called from every escape to it (inlined,
                    // Sonic's skinning program blew past any size bound)
                    let name = escape_function(key, dst, end, budget)?;
                    let _ = write!(out, "if ({}) {{ {name}(); return; }} ", flow_test(opcode, word));
                    pc += 1;
                }
            }
            _ => {
                let body = instruction(pc as u32, word, &key.desc);
                let tail = format!("pc = {};", pc + 1);
                let Some(body) = body.strip_suffix(&tail) else { return fail(pc, word, "instruction with its own flow") };
                out.push_str(body);
                pc += 1;
            }
        }
    }
    Ok(())
}

/// the program as nested GLSL statements (if/else, inlined calls, for loops, `return` at END),
/// or `None` when its control flow does not nest (3DS-W5c: the `switch (pc)` form of the
/// 467-word skinning program cost the driver 1.3-1.5 s on its first pipeline build)
pub fn structured(key: &VsKey) -> Option<String> {
    structure(key).ok()
}

/// the escape tails of the program being translated: finished (address, body) in the order they
/// were finished (callees first), and the ones being emitted (a tail that escapes to itself is
/// recursion GLSL cannot express)
#[derive(Default)]
struct Escapes {
    done: Vec<(usize, String)>,
    open: Vec<usize>,
}

thread_local! {
    static ESCAPES: std::cell::RefCell<Escapes> = Default::default();
}

/// the function running the code from `dst` to END (made once a program)
fn escape_function(key: &VsKey, dst: usize, left: usize, budget: &mut usize) -> Result<String, String> {
    let name = format!("esc_{dst}");
    let state = ESCAPES.with(|e| {
        let e = e.borrow();
        if e.done.iter().any(|(a, _)| *a == dst) {
            Some(true)
        } else if e.open.contains(&dst) {
            Some(false)
        } else {
            None
        }
    });
    match state {
        Some(true) => return Ok(name),
        Some(false) => return Err(format!("an escape to {dst} inside its own tail")),
        None => {}
    }
    ESCAPES.with(|e| e.borrow_mut().open.push(dst));
    let mut body = String::new();
    let r = region(&mut body, key, dst, usize::MAX, 0, 0, budget, &mut vec![left]);
    ESCAPES.with(|e| {
        let mut e = e.borrow_mut();
        e.open.retain(|&a| a != dst);
        if r.is_ok() {
            e.done.push((dst, body));
        }
    });
    r.map(|_| name)
}

/// the structured program text (the escape tails' functions, then `prog`), or why the program
/// does not nest (the notes say it)
pub fn structure(key: &VsKey) -> Result<String, String> {
    ESCAPES.with(|e| *e.borrow_mut() = Escapes::default());
    let mut out = String::new();
    let mut budget = key.code.len() * 8 + 1024;
    let r = region(&mut out, key, key.entry as usize, usize::MAX, 0, 0, &mut budget, &mut Vec::new());
    let escapes = ESCAPES.with(|e| std::mem::take(&mut *e.borrow_mut()));
    r?;
    let mut text = String::new();
    for (address, body) in escapes.done {
        let _ = writeln!(text, "void esc_{address}() {{ {body}}}");
    }
    let _ = write!(text, "void prog() {{ {out}}}");
    Ok(text)
}

const HELPERS: &str = "float sm(float a, float b) { float p = a * b; return (isnan(p) && !isnan(a) && !isnan(b)) ? 0.0 : p; }
vec4 smul(vec4 a, vec4 b) { return vec4(sm(a.x, b.x), sm(a.y, b.y), sm(a.z, b.z), sm(a.w, b.w)); }
float dot3s(vec4 a, vec4 b) { return sm(a.x, b.x) + sm(a.y, b.y) + sm(a.z, b.z); }
float dot4s(vec4 a, vec4 b) { return dot3s(a, b) + sm(a.w, b.w); }
";

/// the vertex stage's GLSL: the structured form when the program nests, else the interpreter
/// loop over a `switch (pc)`
pub fn vertex_glsl(key: &VsKey) -> String {
    structured_glsl(key).unwrap_or_else(|| switch_glsl(key))
}

/// the declarations and helpers both forms share
fn header() -> String {
    let mut out = String::from(PRELUDE);
    for (i, name) in super::VARYINGS.iter().enumerate() {
        let _ = writeln!(out, "layout(location = {i}) out vec4 {name};");
    }
    let _ = write!(
        out,
        "vec4 uf(int n) {{ return (n >= 0 && n < 96) ? data[pc_.ubase + uint(n)] : vec4(1.0); }}
ivec4 ui(int n) {{ return ivec4(data[pc_.ubase + {UNIFORM_INTS}u + uint(n)]); }}
bool ub(int n) {{ return ((uint(data[pc_.ubase + {UNIFORM_BOOLS}u].x) >> uint(n)) & 1u) != 0u; }}
{HELPERS}"
    );
    out
}

/// the structured form (3DS-W5d), `None` when the program's control flow does not nest
pub fn structured_glsl(key: &VsKey) -> Option<String> {
    let body = structured(key)?;
    let mut out = header();
    {
        let _ = write!(
            out,
            "vec4 v[16]; vec4 r[16]; vec4 o[16]; ivec2 a0; int aL; bvec2 cond;
{body}
void main() {{
    for (int i = 0; i < 16; i++) {{ v[i] = data[pc_.vbase + uint(gl_VertexIndex) * 16u + uint(i)]; r[i] = vec4(0.0); o[i] = vec4(0.0, 0.0, 0.0, 1.0); }}
    a0 = ivec2(0); aL = 0; cond = bvec2(false);
    prog();
"
        );
        routes(&mut out, key);
    }
    Some(out)
}

/// the interpreter form: every reachable instruction a `case` of a `switch (pc)` in a bounded
/// loop, the PICA control stack in local arrays (any control shape)
pub fn switch_glsl(key: &VsKey) -> String {
    let mut out = header();
    let _ = write!(
        out,
        "void main() {{
    vec4 v[16]; vec4 r[16]; vec4 o[16];
    for (int i = 0; i < 16; i++) {{ v[i] = data[pc_.vbase + uint(gl_VertexIndex) * 16u + uint(i)]; r[i] = vec4(0.0); o[i] = vec4(0.0, 0.0, 0.0, 1.0); }}
    ivec2 a0 = ivec2(0); int aL = 0; bvec2 cond = bvec2(false);
    int st_final[16]; int st_ret[16]; int st_count[16]; int st_inc[16]; int st_loop[16]; int st_kind[16];
    for (int i = 0; i < 16; i++) {{ st_final[i] = -2; st_ret[i] = 0; st_count[i] = 0; st_inc[i] = 0; st_loop[i] = 0; st_kind[i] = 0; }}
    int sp = 0;
    int pc = {};
    for (int step = 0; step < {MAX_STEPS}; step++) {{
        while (sp > 0 && pc == st_final[sp - 1]) {{
            if (st_count[sp - 1] == 0) {{ pc = st_ret[sp - 1]; sp--; }}
            else {{ st_count[sp - 1]--; aL += st_inc[sp - 1]; pc = st_loop[sp - 1]; }}
        }}
        if (pc < 0) {{ break; }}
        switch (pc) {{
",
        key.entry
    );
    let live = reachable(&key.code, key.entry);
    for (pc, &word) in key.code.iter().enumerate() {
        if live[pc] {
            let _ = writeln!(out, "        case {pc}: {{ {} break; }}", instruction(pc as u32, word, &key.desc));
        }
    }
    out.push_str("        default: { pc = -1; break; }\n        }\n    }\n");
    routes(&mut out, key);
    out
}

/// the precomputed form (3DS-W5e): the vertex program already ran on the CPU (`interp::run`, the
/// same semantics) and each vertex's 16 slots hold its output registers; only the routing to the
/// semantics is left. Small and the same for every program with this output map, so it compiles
/// in milliseconds while the program's own pipeline builds on the worker.
pub fn precomputed_glsl(key: &VsKey) -> String {
    let mut out = header();
    out.push_str(
        "void main() {
    vec4 o[16];
    for (int i = 0; i < 16; i++) { o[i] = data[pc_.vbase + uint(gl_VertexIndex) * 16u + uint(i)]; }
",
    );
    routes(&mut out, key);
    out
}

/// the end of `main`: the output registers routed to their semantics and the varyings
fn routes(out: &mut String, key: &VsKey) {
    out.push_str("    float sem[24]; for (int i = 0; i < 24; i++) { sem[i] = 0.0; }\n    sem[3] = 1.0;\n");
    for (semantic, register, c) in semantic_routes(key) {
        let _ = writeln!(out, "    sem[{semantic}] = o[{register}].{};", COMPONENTS[c]);
    }
    out.push_str(
        "    // Azahar's SanitizeVertex (glsl_shader_gen.cpp): a z a hair past the far plane (z/w in
    // (-1.00001, -1)) is put on it, one a hair in front of the near plane on it. 3DS-W5d: Green
    // Hill's sky is drawn on the far plane (z = -w up to rounding) and was clipped away (black)
    vec4 p_ = vec4(sem[0], sem[1], sem[2], sem[3]);
    float ndc_z = p_.z / p_.w;
    if (ndc_z > 0.0 && ndc_z < 0.000001) { p_.z = 0.0; }
    if (ndc_z < -1.0 && ndc_z > -1.00001) { p_.z = -p_.w; }
    gl_Position = vec4(p_.x, -p_.y, -p_.z, p_.w);
    v_color = min(abs(vec4(sem[8], sem[9], sem[10], sem[11])), vec4(1.0));
    v_tc01 = vec4(sem[12], sem[13], sem[14], sem[15]);
    v_tc2w = vec4(sem[22], sem[23], sem[16], 0.0);
    v_view = vec4(sem[18], sem[19], sem[20], 0.0);
    v_quat = vec4(sem[4], sem[5], sem[6], sem[7]);
}
",
    );
}
