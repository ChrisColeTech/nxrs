//! Vertex input: the 12 attribute loaders, their formats, the fixed (default) attributes and the
//! index buffer, gathered on the CPU into the vertex program's 16 input registers per vertex, with
//! strips and fans expanded to a triangle list (Citra/Azahar `vertex_loader.cpp`,
//! `command_processor.cpp`; 3dbrew `GPU/Internal Registers` 0x200-0x22A).

use crate::regs;
use crate::Guest;

/// the vertex attribute configuration decoded from `0x200-0x226`
#[derive(Clone, Debug)]
pub struct Layout {
    pub base: u32,
    /// (format 0 byte / 1 ubyte / 2 short / 3 float, component count) per attribute
    pub formats: [(u32, u32); 12],
    pub fixed_mask: u32,
    pub count: u32,
    /// per attribute: (byte offset from base, stride) when a loader provides it
    pub sources: [Option<(u32, u32)>; 12],
}

pub fn element_size(format: u32) -> u32 {
    match format {
        0 | 1 => 1,
        2 => 2,
        _ => 4,
    }
}

impl Layout {
    pub fn decode(r: &[u32]) -> Layout {
        let base = r[regs::ATTRIB_BASE as usize] & 0x1FFF_FFFE;
        let packed = (r[regs::ATTRIB_FORMAT_LOW as usize] as u64) | ((r[regs::ATTRIB_FORMAT_HIGH as usize] as u64) << 32);
        let mut formats = [(0, 0); 12];
        for (i, f) in formats.iter_mut().enumerate() {
            let bits = (packed >> (4 * i)) & 0xF;
            *f = ((bits & 3) as u32, ((bits >> 2) & 3) as u32 + 1);
        }
        let fixed_mask = ((packed >> 48) & 0xFFF) as u32;
        let count = ((packed >> 60) & 0xF) as u32 + 1;
        let mut sources = [None; 12];
        for loader in 0..12 {
            let at = regs::ATTRIB_LOADER as usize + loader * 3;
            let offset = r[at] & 0x0FFF_FFFF;
            let low = r[at + 1];
            let high = r[at + 2];
            let stride = (high >> 16) & 0xFF;
            let components = (high >> 28) & 0xF;
            let mut position = 0u32;
            for comp in 0..components.min(12) {
                let id = if comp < 8 { (low >> (4 * comp)) & 0xF } else { (high >> (4 * (comp - 8))) & 0xF };
                if id < 12 {
                    let (format, n) = formats[id as usize];
                    let size = element_size(format);
                    position = position.next_multiple_of(size);
                    sources[id as usize] = Some((offset + position, stride));
                    position += size * n;
                } else {
                    position = position.next_multiple_of(4) + (id - 11) * 4;
                }
            }
        }
        // Citra: BitField<1, 28> base_address, physical = base_address * 16
        Layout { base: base * 8, formats, fixed_mask, count, sources }
    }
}

/// reads one attribute of one vertex
fn read_attribute(guest: &dyn Guest, address: u32, format: u32, n: u32) -> [f32; 4] {
    let size = element_size(format);
    let mut bytes = [0u8; 16];
    guest.read(address, &mut bytes[..(size * n) as usize]);
    decode_attribute(&bytes, format, n)
}

/// the vertex indices a draw reads (draw arrays: first + i; indexed: the index buffer)
pub fn indices(guest: &dyn Guest, r: &[u32], indexed: bool, base: u32) -> Vec<u32> {
    let count = r[regs::VERTEX_COUNT as usize];
    let count = count.min(0x10_0000);
    let first = r[regs::VERTEX_OFFSET as usize];
    if !indexed {
        return (0..count).map(|i| first + i).collect();
    }
    let index = r[regs::INDEX_ARRAY as usize];
    let address = base + (index & 0x0FFF_FFFF);
    let wide = index >> 31 != 0;
    let mut bytes = vec![0u8; (count * if wide { 2 } else { 1 }) as usize];
    guest.read(address, &mut bytes);
    if wide {
        bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).collect()
    } else {
        bytes.iter().map(|&b| b as u32).collect()
    }
}

/// the topology (`0x25E` bits 8-9: list, strip, fan, geometry) expanded to triangle-list order
pub fn triangle_list(topology: u32, n: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(n * 3);
    match topology {
        1 => {
            for i in 2..n {
                if i % 2 == 0 {
                    out.extend_from_slice(&[i - 2, i - 1, i]);
                } else {
                    out.extend_from_slice(&[i - 1, i - 2, i]);
                }
            }
        }
        2 => {
            for i in 2..n {
                out.extend_from_slice(&[0, i - 1, i]);
            }
        }
        _ => out.extend(0..n - n % 3),
    }
    out
}

/// gathers the draw's vertices into 16 input registers each (`input_map`: attribute -> register),
/// in triangle-list order
pub fn gather(
    guest: &dyn Guest,
    layout: &Layout,
    fixed: &[[f32; 4]; 16],
    input_map: u64,
    indices: &[u32],
    topology: u32,
) -> Vec<[f32; 4]> {
    expand(&gather_inputs(guest, layout, fixed, input_map, indices), topology)
}

/// per-index vertices in triangle-list order, flattened (16 registers a vertex)
pub fn expand(per_index: &[[[f32; 4]; 16]], topology: u32) -> Vec<[f32; 4]> {
    let order = triangle_list(topology, per_index.len());
    let mut out = Vec::with_capacity(order.len() * 16);
    for i in order {
        out.extend_from_slice(&per_index[i]);
    }
    out
}

/// each index's 16 input registers, in index order
pub fn gather_inputs(
    guest: &dyn Guest,
    layout: &Layout,
    fixed: &[[f32; 4]; 16],
    input_map: u64,
    indices: &[u32],
) -> Vec<[[f32; 4]; 16]> {
    let base = layout.base;
    let mut per_index: Vec<[[f32; 4]; 16]> = Vec::with_capacity(indices.len());
    // 3DS-W5d: each attribute's bytes for the draw's index range are read from guest memory once
    // (a read per vertex and attribute was most of the draw assembly time)
    let (lo, hi) = (indices.iter().copied().min().unwrap_or(0), indices.iter().copied().max().unwrap_or(0));
    let spans: Vec<Option<(u32, Vec<u8>)>> = (0..layout.count.min(12) as usize)
        .map(|attribute| {
            if layout.fixed_mask & (1 << attribute) != 0 {
                return None;
            }
            let (offset, stride) = layout.sources[attribute]?;
            let (format, n) = layout.formats[attribute];
            let start = base.wrapping_add(offset).wrapping_add(lo.wrapping_mul(stride));
            let len = (hi - lo) as u64 * stride as u64 + (element_size(format) * n) as u64;
            if len > SPAN_BYTES {
                return None;
            }
            let mut bytes = vec![0u8; len as usize];
            guest.read(start, &mut bytes);
            Some((start, bytes))
        })
        .collect();
    // 3DS-W5e: attribute by attribute over all the vertices, the format chosen once per attribute
    // (a per-vertex, per-attribute, per-component `match` was most of the gather time); a later
    // attribute routed to the same register still wins, as in the vertex-by-vertex order
    per_index.resize(indices.len(), [[0.0, 0.0, 0.0, 1.0]; 16]);
    for attribute in 0..layout.count.min(12) as usize {
        let register = ((input_map >> (4 * attribute)) & 0xF) as usize;
        let source = if layout.fixed_mask & (1 << attribute) != 0 { None } else { layout.sources[attribute] };
        let Some((offset, stride)) = source else {
            for inputs in per_index.iter_mut() {
                inputs[register] = fixed[attribute];
            }
            continue;
        };
        let (format, n) = layout.formats[attribute];
        match &spans[attribute] {
            Some((_, bytes)) => {
                let at = |index: u32| (index.wrapping_sub(lo).wrapping_mul(stride)) as usize;
                match format {
                    0 => fill::<0>(&mut per_index, indices, register, n, bytes, at),
                    1 => fill::<1>(&mut per_index, indices, register, n, bytes, at),
                    2 => fill::<2>(&mut per_index, indices, register, n, bytes, at),
                    _ => fill::<3>(&mut per_index, indices, register, n, bytes, at),
                }
            }
            None => {
                for (inputs, &index) in per_index.iter_mut().zip(indices) {
                    let address = base.wrapping_add(offset).wrapping_add(index.wrapping_mul(stride));
                    inputs[register] = read_attribute(guest, address, format, n);
                }
            }
        }
    }
    per_index
}

/// one attribute of every vertex from its span, the format a constant
fn fill<const F: u32>(per_index: &mut [[[f32; 4]; 16]], indices: &[u32], register: usize, n: u32, bytes: &[u8], at: impl Fn(u32) -> usize) {
    let n = n.min(4) as usize;
    for (inputs, &index) in per_index.iter_mut().zip(indices) {
        let b = &bytes[at(index)..];
        let mut value = [0.0, 0.0, 0.0, 1.0];
        for (c, slot) in value.iter_mut().enumerate().take(n) {
            *slot = match F {
                0 => b[c] as i8 as f32,
                1 => b[c] as f32,
                2 => i16::from_le_bytes([b[2 * c], b[2 * c + 1]]) as f32,
                _ => f32::from_le_bytes([b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]]),
            };
        }
        inputs[register] = value;
    }
}

/// an attribute range larger than this is read per vertex instead
const SPAN_BYTES: u64 = 16 << 20;

/// one attribute from its bytes
fn decode_attribute(bytes: &[u8], format: u32, n: u32) -> [f32; 4] {
    let mut value = [0.0, 0.0, 0.0, 1.0];
    for c in 0..n as usize {
        value[c] = match format {
            0 => bytes[c] as i8 as f32,
            1 => bytes[c] as f32,
            2 => i16::from_le_bytes([bytes[2 * c], bytes[2 * c + 1]]) as f32,
            _ => f32::from_le_bytes([bytes[4 * c], bytes[4 * c + 1], bytes[4 * c + 2], bytes[4 * c + 3]]),
        };
    }
    value
}
