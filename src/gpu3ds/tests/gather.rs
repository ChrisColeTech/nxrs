//! 3DS-W5e: the vertex gather goes attribute by attribute with the format fixed per attribute.
//! Checked against a vertex-by-vertex reference written here from the PICA rules (each format's
//! components, a fixed attribute, a later attribute routed to the same register wins, indices in
//! any order and repeated).

use gpu3ds::vertex::{gather_inputs, Layout};
use gpu3ds::Guest;

struct Flat(Vec<u8>);

impl Guest for Flat {
    fn read(&self, address: u32, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate() {
            *b = self.0.get(address as usize + i).copied().unwrap_or(0);
        }
    }
    fn write(&self, _: u32, _: &[u8]) {}
}

fn component(bytes: &[u8], format: u32, c: usize) -> f32 {
    match format {
        0 => bytes[c] as i8 as f32,
        1 => bytes[c] as f32,
        2 => i16::from_le_bytes([bytes[2 * c], bytes[2 * c + 1]]) as f32,
        _ => f32::from_le_bytes(bytes[4 * c..4 * c + 4].try_into().unwrap()),
    }
}

#[test]
fn gather_matches_the_vertex_by_vertex_rules() {
    // memory: a pseudo-random pattern, floats kept finite by building them from small ints
    let mut memory: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    for i in (0x400..0x800).step_by(4) {
        memory[i..i + 4].copy_from_slice(&((i as f32) * 0.25 - 300.0).to_le_bytes());
    }
    let guest = Flat(memory);
    // attribute 0 float x3 at 0x400 stride 16; 1 byte x4 (signed) at 0x10 stride 5; 2 short x2
    // at 0x100 stride 6; 3 ubyte x1 at 0x200 stride 3; 4 fixed; 5 short x4 to register 1 again
    let mut layout = Layout { base: 0, formats: [(0, 1); 12], fixed_mask: 1 << 4, count: 6, sources: [None; 12] };
    layout.formats[..6].copy_from_slice(&[(3, 3), (0, 4), (2, 2), (1, 1), (3, 4), (2, 4)]);
    layout.sources[..6].copy_from_slice(&[Some((0x400, 16)), Some((0x10, 5)), Some((0x100, 6)), Some((0x200, 3)), None, Some((0x300, 8))]);
    let mut fixed = [[0.0f32; 4]; 16];
    fixed[4] = [9.0, 8.0, 7.0, 6.0];
    // registers: a0 -> 0, a1 -> 1, a2 -> 2, a3 -> 3, a4 -> 4, a5 -> 1
    let input_map: u64 = 0x14_3210;
    let indices = [7u32, 3, 3, 0, 12, 5, 7];
    let got = gather_inputs(&guest, &layout, &fixed, input_map, &indices);
    for (slot, &index) in indices.iter().enumerate() {
        let mut want = [[0.0, 0.0, 0.0, 1.0]; 16];
        for attribute in 0..6usize {
            let register = ((input_map >> (4 * attribute)) & 0xF) as usize;
            want[register] = if attribute == 4 {
                fixed[4]
            } else {
                let (format, n) = layout.formats[attribute];
                let (offset, stride) = layout.sources[attribute].unwrap();
                let at = (offset + index * stride) as usize;
                let mut v = [0.0, 0.0, 0.0, 1.0];
                for (c, value) in v.iter_mut().enumerate().take(n as usize) {
                    *value = component(&guest.0[at..], format, c);
                }
                v
            };
        }
        assert_eq!(got[slot], want, "vertex {slot} (index {index})");
    }
}
