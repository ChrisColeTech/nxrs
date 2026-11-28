//! The SMDH card decode against the format as 3dbrew gives it (titles from 0x08 in 0x200-byte
//! entries of short 0x80 / long 0x100 / publisher 0x80; the 48x48 large icon at 0x24C0 in 8x8
//! tiles, Morton order inside a tile), and against the review's reference decode of Moon's real
//! SMDH when that evidence is on disk.

use super::artwork_decode::{decode, smdh};
use super::services_tests::{tmp, write};

/// The colour a test icon has at (x, y): every pixel different, so a wrong tile or Morton order
/// shows.
fn rgb565(x: u32, y: u32) -> u16 {
    let (r, g, b) = (x * 31 / 47, y * 63 / 47, (x + y) % 32);
    ((r << 11) | (g << 5) | b) as u16
}

fn expand(p: u16) -> [u8; 4] {
    let (r, g, b) = (
        u32::from(p >> 11),
        u32::from((p >> 5) & 0x3F),
        u32::from(p & 0x1F),
    );
    [
        (r * 255 / 31) as u8,
        (g * 255 / 63) as u8,
        (b * 255 / 31) as u8,
        255,
    ]
}

/// Where pixel (x, y) is stored in the large icon: its 8x8 tile (left to right, then down), then
/// x's bits in the even and y's in the odd places of the index inside the tile.
fn stored_at(x: u32, y: u32) -> usize {
    let tile = (y / 8) * 6 + x / 8;
    let mut inner = 0;
    for bit in 0..3 {
        inner |= (((x % 8) >> bit) & 1) << (2 * bit);
        inner |= (((y % 8) >> bit) & 1) << (2 * bit + 1);
    }
    (tile * 64 + inner) as usize
}

/// An SMDH laid out as 3dbrew's SMDH page: magic, version, the sixteen title entries from 0x08,
/// the settings, the small icon at 0x2040 and the large one at 0x24C0 (0x36C0 bytes in all).
fn smdh_file(entries: &[(usize, [&str; 3])]) -> Vec<u8> {
    let mut out = vec![0u8; 0x36C0];
    out[..4].copy_from_slice(b"SMDH");
    for (entry, texts) in entries {
        let base = 0x08 + entry * 0x200;
        for (text, (at, len)) in texts.iter().zip([(0, 0x80), (0x80, 0x100), (0x180, 0x80)]) {
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert!(bytes.len() <= len);
            out[base + at..base + at + bytes.len()].copy_from_slice(&bytes);
        }
    }
    for y in 0..48 {
        for x in 0..48 {
            let at = 0x24C0 + stored_at(x, y) * 2;
            out[at..at + 2].copy_from_slice(&rgb565(x, y).to_le_bytes());
        }
    }
    out
}

#[test]
fn smdh_titles_and_tiled_icon_follow_3dbrew() {
    let (_t, dir) = tmp();
    let path = format!("{dir}/card.smdh");
    // a long title past 0x40 bytes and a publisher past the old 0x40-byte field
    let long = "Pokémon Moon: a long description that runs past sixty-four bytes";
    write(
        &path,
        &smdh_file(&[
            (
                0,
                [
                    "ポケットモンスター ムーン",
                    "ポケットモンスター ムーン",
                    "Nintendo",
                ],
            ),
            (1, ["Pokémon Moon", long, "The Pokémon Company / Nintendo"]),
        ]),
    );
    let (img, titles) = smdh(&path).unwrap();
    assert_eq!(
        titles,
        vec!["Pokémon Moon", long, "The Pokémon Company / Nintendo"]
    );
    assert_eq!((img.width(), img.height()), (48, 48));
    for y in 0..48 {
        for x in 0..48 {
            assert_eq!(
                img.get_pixel(x, y).0,
                expand(rgb565(x, y)),
                "pixel ({x}, {y})"
            );
        }
    }
    // the card decoder dispatches on the magic
    assert_eq!(decode(&path).unwrap(), img);
    // no English entry: the first one
    write(&path, &smdh_file(&[(0, ["Sonic JP", "Long", "Sega"])]));
    assert_eq!(smdh(&path).unwrap().1, vec!["Sonic JP", "Long", "Sega"]);
    // cut short before the large icon ends, or not an SMDH at all
    write(&path, &smdh_file(&[])[..0x3000]);
    assert!(smdh(&path).is_err());
    write(&path, b"not an smdh at all");
    assert!(decode(&path).is_err());
}

/// Moon's real SMDH (the review's staged control.smdh) decodes to the review's 3dbrew reference
/// picture and title; skipped when the evidence is not on disk
#[test]
fn moons_real_smdh_matches_the_3dbrew_reference_when_present() {
    let evidence = r"D:\Projects\RecompLauncherEngine\build\DS\CIA";
    let smdh_path =
        format!(r"{evidence}\library-builds\cli\Pokemon Moon-USA-RF-Retail_data\control.smdh");
    let reference = format!(r"{evidence}\smdh-moon-3dbrew.png");
    if !std::path::Path::new(&smdh_path).is_file() || !std::path::Path::new(&reference).is_file() {
        eprintln!("skipped: the 3DS-CIA evidence is not on disk");
        return;
    }
    let (img, titles) = smdh(&smdh_path).unwrap();
    assert_eq!(titles, vec!["Pokémon Moon", "Pokémon Moon", "Nintendo"]);
    let want = image::open(&reference).unwrap().to_rgba8();
    assert_eq!(want.dimensions(), img.dimensions());
    for (x, y, p) in want.enumerate_pixels() {
        let got = img.get_pixel(x, y).0;
        // the reference may expand 5/6-bit channels by bit replication; one step apart at most
        for c in 0..3 {
            assert!(
                got[c].abs_diff(p.0[c]) <= 8,
                "({x}, {y}) {got:?} vs {:?}",
                p.0
            );
        }
    }
}
