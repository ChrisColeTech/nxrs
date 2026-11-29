//! the 3DS output guard (A32-W1, AARCH32-PLAN §7): discovery and the generated C of fixed programs, hashed and
//! pinned to what the commit before the Switch target flag gave. The fixtures include the two patterns that flag
//! teaches discovery (a clang PIC jump table, `mov lr, pc` before a branch), so a change that leaks past the flag
//! into 3DS output moves the hash. Seconds-fast; the real-title form is nxrs-cli's ignored
//! `real_3ds_generated_c_matches_the_library`.

use sha2::{Digest, Sha256};
use std::fmt::Write;
use translator3ds::codegen::{self, Unit};
use translator3ds::discover::{self, Program, Source};
use translator3ds::image::Segment;

const BASE: u32 = 0x0010_0000;

fn program(words: &[u32], seeds: &[(u32, Source)]) -> Program {
    Program {
        text: Segment { base: BASE, bytes: words.iter().flat_map(|w| w.to_le_bytes()).collect() },
        seeds: seeds.to_vec(),
        slots: None,
    }
}

fn fixtures() -> Vec<Program> {
    let entry = [(BASE, Source::Entry)];
    vec![
        // a clang PIC jump table: cmp; bhi; lsl; add rT, pc, #k; ldr; add pc, rA, rT; table of offsets
        program(
            &[
                0xE350_0002, // cmp r0, #2
                0x8A00_0007, // bhi 0x100028
                0xE1A0_1100, // lsl r1, r0, #2
                0xE28F_2008, // add r2, pc, #8 (table at 0x10001c)
                0xE791_1002, // ldr r1, [r1, r2]
                0xE081_F002, // add pc, r1, r2
                0xE1A0_0000, // nop
                0x0000_0010, // case 0: 0x10002c
                0x0000_0014, // case 1: 0x100030
                0x0000_0018, // case 2: 0x100034
                0xE12F_FF1E, // default: bx lr
                0xE3A0_0001, // mov r0, #1
                0xE3A0_0002, // mov r0, #2
                0xE12F_FF1E, // bx lr
            ],
            &entry,
        ),
        // mov lr, pc before b and before bx: calls in ARMv4 form
        program(
            &[
                0xE92D_4010, // push {r4, lr}
                0xE1A0_E00F, // mov lr, pc
                0xEA00_0002, // b 0x100018
                0xE3A0_0005, // mov r0, #5
                0xE8BD_8010, // pop {r4, pc}
                0xE1A0_0000, // nop
                0xE3A0_1001, // mov r1, #1
                0xE1A0_E00F, // mov lr, pc
                0xE12F_FF13, // bx r3
                0xE12F_FF1E, // bx lr
            ],
            &entry,
        ),
        // calls, an svc, literals, a branch table and an address table, Thumb through blx
        program(
            &[
                0xEB00_0002, // bl 0x100010
                0xEF00_0000, // svc 0
                0xEAFF_FFFE, // b .
                0xDEAD_BEEF, // never reached
                0xE59F_0000, // ldr r0, [pc]
                0xE12F_FF1E, // bx lr
                BASE + 0x20, // the literal, a code pointer
                0xE12F_FF1E, // bx lr
                0xE350_0001, // cmp r0, 1
                0x908F_F100, // addls pc, pc, r0 lsl 2
                0xEA00_0002, // b default
                0xEA00_0002, // b case 0
                0xEA00_0002, // b case 1
                0x0000_0000, // data
                0xE12F_FF1E, // default
                0xE12F_FF1E, // case 0
                0xE12F_FF1E, // case 1
                0xFA00_0000, // blx to Thumb at 0x10004c
                0xE12F_FF1E, // bx lr
                0x4770_2001, // movs r0, 1; bx lr (Thumb)
            ],
            &[(BASE, Source::Entry), (BASE + 0x20, Source::Export), (BASE + 0x44, Source::Relocation)],
        ),
    ]
}

/// discovery's findings and the generated C, as one text to hash
fn render(program: &Program) -> String {
    let analysis = discover::analyze(program);
    let mut out = String::new();
    for (entry, f) in &analysis.functions {
        writeln!(out, "{entry:08X} {:?} {:?} {:08X?} {:08X?}", f.source, f.mode, f.instructions, f.labels).unwrap();
    }
    writeln!(
        out,
        "code {} literal {} indirect {} tables {} svc {} dead {}",
        analysis.count(discover::Byte::Code),
        analysis.count(discover::Byte::Literal),
        analysis.indirect_sites,
        analysis.jump_tables,
        analysis.svc_sites,
        analysis.dead_ends
    )
    .unwrap();
    let units = [Unit { module: None, program, analysis: &analysis }];
    for (name, contents) in codegen::generate(&units, &[]) {
        writeln!(out, "== {name}\n{contents}").unwrap();
    }
    out
}

#[test]
fn three_ds_discovery_and_c_are_those_of_the_base_commit() {
    let mut hash = Sha256::new();
    for program in fixtures() {
        // the generated set embeds recomp.h through include_str!, whose line endings follow the checkout (CRLF on a
        // Windows checkout, LF on Linux): hash the text with LF endings so both give the same value
        hash.update(render(&program).replace("\r\n", "\n"));
    }
    let hash = format!("{:x}", hash.finalize());
    // pinned at 0b99de3 (before Target::Switch32), LF endings; a 3DS change that moves this is the 3DS session's to
    // re-pin
    assert_eq!(hash, "db88e0ce7b8be5be536a9d6168fb367bca76c35f8b48dab48aff3d4876c8fc87");
}

/// the guard can see the flag: the first two fixtures are the patterns Switch32 reads differently
#[test]
fn the_switch32_patterns_in_the_fixtures_change_discovery_under_the_flag() {
    for program in &fixtures()[..2] {
        let (ctr, switch) = (
            discover::analyze_for(program, translator3ds::Target::Ctr),
            discover::analyze_for(program, translator3ds::Target::Switch32),
        );
        let shape = |a: &discover::Analysis| {
            a.functions.iter().map(|(e, f)| (*e, f.instructions.clone(), f.labels.clone())).collect::<Vec<_>>()
        };
        assert_ne!(shape(&ctr), shape(&switch));
        assert_eq!(shape(&ctr), shape(&discover::analyze(program)));
    }
}
