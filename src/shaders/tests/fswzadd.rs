//! SM86 FSWZADD as the translator turns it into SPIR-V: every operation code in every quad lane, checked against the
//! hardware's table (docs/waves/SM86-FIX.md). Quad lane k (0 top left, 1 top right, 2 bottom left, 3 bottom right)
//! takes the code in mask bits 6-2k..7-2k: 0 a + c, 1 a - c, 2 c - a, 3 c (nvdisasm's NP spelling "PP", "PN", "NP",
//! "ZP", lane 0 first; Mesa NAK's and nouveau's SM70 encoders).
//!
//! A synthetic compute program (`S2R`, `I2FP`, `FSWZADD R2, R0, R1, mask`, `STS`, `EXIT`, encodings as Mario Kart World's
//! programs have them) goes through `prebuild::translate_one` (dmsh_xlate + spirv-val); the test then reads the
//! translated swizzle-add: the two operand tables (`OpConstantComposite` of four floats, Ra's first, as Ryujinx's
//! `GenerateSwizzleAdd` declares them), and the mask constant that indexes them per lane (`(mask >> lane * 2) & 3`).
//!
//! Opt-in (it runs the translator): `cargo test --release -p shaders --test fswzadd -- --ignored`, with the tool to test
//! in `NXSHADERS_XLATE` (else the repository's `build/tools/dmsh_xlate`) and spirv-val found as the build finds it.

use std::collections::HashMap;

/// Ra's and Rc's factor for each hardware code: a + c, a - c, c - a, c.
const HW: [(f32, f32); 4] = [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (0.0, 1.0)];

/// The compute program: R0 = float(tid.x), R1 = float(tid.y), R2 = FSWZADD(R0, R1, mask), shared[0] = R2.
fn program(mask: u8) -> (Vec<u8>, Vec<u8>) {
    let ins: [(u64, u64); 7] = [
        (0x0000_0000_0000_7919, 0x000e_2400_0000_2100), // S2R R0, SR_TID.X
        (0x0000_0000_0001_7919, 0x000e_6a00_0000_2200), // S2R R1, SR_TID.Y
        (0x0000_0000_0000_7245, 0x000f_e400_0020_1000), // I2FP.F32.U32 R0, R0
        (0x0000_0001_0001_7245, 0x000f_e400_0020_1000), // I2FP.F32.U32 R1, R1
        ((mask as u64) << 32 | 0x0002_7822, 0x001f_c600_0000_0001), // FSWZADD R2, R0, R1, mask
        (0x0000_0002_ff00_7388, 0x000f_e800_0000_0800), // STS [RZ], R2
        (0x0000_0000_0000_794d, 0x000f_ea00_0380_0000), // EXIT
    ];
    let code: Vec<u8> = ins
        .iter()
        .flat_map(|&(lo, hi)| [lo.to_le_bytes(), hi.to_le_bytes()].concat())
        .collect();
    let mut ctl = vec![0u8; 0xd8];
    let put = |c: &mut Vec<u8>, o: usize, v: u32| c[o..o + 4].copy_from_slice(&v.to_le_bytes());
    ctl[..4].copy_from_slice(&shaders::nvn::CTL_MAGIC);
    ctl[4] = 0xc9;
    put(&mut ctl, 0x30, 0xd8);
    put(&mut ctl, 0x38, code.len() as u32); // the instructions
    put(&mut ctl, 0x40, code.len() as u32); // no c1 segment
    put(&mut ctl, 0x44, code.len() as u32);
    ctl[0x56] = 5; // compute
    put(&mut ctl, 0x58, 4);
    put(&mut ctl, 0x5c, 1);
    put(&mut ctl, 0x60, 1);
    put(&mut ctl, 0x64, 16); // shared memory
    ctl[0xa0] = mask;
    (ctl, code)
}

fn words(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

/// (Ra's factors, Rc's factors, the mask the tables are indexed by) of the module's one swizzle-add.
fn swizzle_add(spv: &[u32]) -> ([f32; 4], [f32; 4], u32) {
    let (mut consts, mut defs) = (HashMap::new(), HashMap::new());
    let mut tables = vec![];
    let mut i = 5;
    while i < spv.len() {
        let (n, op) = ((spv[i] >> 16) as usize, spv[i] & 0xffff);
        let w = &spv[i..i + n];
        match op {
            43 => {
                consts.insert(w[2], w[3]); // OpConstant
            }
            44 if n == 7 => tables.push((w[2], [w[3], w[4], w[5], w[6]])), // OpConstantComposite of four
            77 | 194 | 199 => {
                defs.insert(w[2], (op, w[3..].to_vec()));
            }
            _ => {}
        }
        i += n;
    }
    let float_tables: Vec<(u32, [f32; 4])> = tables
        .into_iter()
        .filter_map(|(id, c)| {
            let v: Option<Vec<f32>> = c
                .iter()
                .map(|x| consts.get(x).map(|&b| f32::from_bits(b)))
                .collect();
            let v: [f32; 4] = v?.try_into().ok()?;
            Some((id, v))
        })
        .filter(|(_, v)| v.iter().all(|x| [-1.0, 0.0, 1.0].contains(x)))
        .collect();
    assert_eq!(
        float_tables.len(),
        2,
        "the two operand tables of the swizzle-add"
    );
    // OpVectorExtractDynamic (77) table, index; index = OpBitwiseAnd (199) (OpShiftRightLogical (194) mask, shift), 3
    let index = defs
        .values()
        .find_map(|(op, a)| (*op == 77 && a[0] == float_tables[0].0).then_some(a[1]))
        .expect("the Ra table indexed per lane");
    let (op, and) = &defs[&index];
    assert_eq!(*op, 199, "index = (mask >> shift) & 3");
    let shifted = if consts.get(&and[1]) == Some(&3) {
        and[0]
    } else {
        and[1]
    };
    let (op, shr) = &defs[&shifted];
    assert_eq!(*op, 194, "index = (mask >> shift) & 3");
    let mask = *consts.get(&shr[0]).expect("a constant mask");
    (float_tables[0].1, float_tables[1].1, mask)
}

fn translate(mask: u8, dir: &std::path::Path) -> Vec<u32> {
    let (ctl, code) = program(mask);
    let key = shaders::prebuild::translate_one(&ctl, &code, dir)
        .unwrap_or_else(|e| panic!("mask {mask:#04x}: {e}"));
    let spv = dir.join(&key).join("spv").join(format!("{key}.spv"));
    words(&std::fs::read(&spv).unwrap())
}

#[test]
#[ignore = "runs dmsh_xlate and spirv-val (NXSHADERS_XLATE picks the translator)"]
fn fswzadd_every_code_in_every_lane() {
    let dir = std::env::temp_dir().join(format!("nxrs-fswzadd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // each code in every lane (0x00, 0x55, 0xaa, 0xff), lanes told apart (0x1b, 0xe4, 0x2d), Mario Kart World's three
    let mut wrong = vec![];
    for mask in [0x00u8, 0x55, 0xaa, 0xff, 0x1b, 0xe4, 0x2d, 0x66, 0x5a, 0xeb] {
        let (fa, fc, m) = swizzle_add(&translate(mask, &dir));
        for lane in 0..4 {
            let k = ((m >> (lane * 2)) & 3) as usize;
            let got = (fa[k], fc[k]);
            let want = HW[((mask >> ((3 - lane) * 2)) & 3) as usize];
            if got != want {
                wrong.push(format!(
                    "mask {mask:#04x} lane {lane}: a * {} + c * {}, want a * {} + c * {}",
                    got.0, got.1, want.0, want.1
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
