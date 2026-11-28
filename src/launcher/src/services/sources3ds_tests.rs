//! The 3DS sources (`threeDsSourceClassification`, the .cia refusals), the entry they make (its
//! format, its title from the SMDH), plus the two real dumps of the wave when they are on disk —
//! service-layer only, against a temp library, never the real one. The SMDH decode is
//! `smdh_tests`.

use super::library_ops::add;
use super::services_tests::{tmp, write};
use super::sources::{game_from_source, retitle, valid_source};
use crate::model::library::Library;

/// an NCCH partition as valid_source reads it: NCCH magic at +0x100; flags[3] (the secondary key
/// slot, 0x01 = 7.x) and flags[7] (bit 2 NoCrypto) at +0x188
fn ncch(encrypted: bool) -> Vec<u8> {
    let mut out = vec![0u8; 0x290];
    out[0x100..0x104].copy_from_slice(b"NCCH");
    if encrypted {
        out[0x18B] = 0x01;
    } else {
        out[0x18F] = 0x04;
    }
    out
}

/// a cart image: NCSD at 0x100, the partition table naming partition 0 at 0x800, the NCCH there
fn cart(ncch: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 0x800];
    out[0x100..0x104].copy_from_slice(b"NCSD");
    out[0x120..0x124].copy_from_slice(&(0x800u32 / 0x200).to_le_bytes());
    out.extend_from_slice(ncch);
    out
}

/// the tiniest .cia: the 0x2020 header (content 0 in its bitmap), an RSA-2048 signed TMD naming
/// `title` with one content record (its CBC/title-key bit when asked), the content after it
fn cia(cbc: bool, title: u64) -> Vec<u8> {
    let mut out = vec![0u8; 0x2020];
    out[..4].copy_from_slice(&0x2020u32.to_le_bytes());
    out[0x20] = 0x80;
    let tmd_at = 0x2040usize;
    let sig = 0x140usize;
    let record = tmd_at + sig + 0xC4 + 64 * 0x24;
    let tmd_size = record + 0x30 - tmd_at;
    let content_at = (tmd_at + tmd_size).next_multiple_of(0x40);
    out.resize(content_at + 16, 0);
    out[0x10..0x14].copy_from_slice(&(tmd_size as u32).to_le_bytes());
    out[tmd_at..tmd_at + 4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
    out[tmd_at + sig + 0x4C..tmd_at + sig + 0x54].copy_from_slice(&title.to_be_bytes());
    out[tmd_at + sig + 0x9E..tmd_at + sig + 0xA0].copy_from_slice(&1u16.to_be_bytes());
    out[record + 4..record + 6].copy_from_slice(&0u16.to_be_bytes());
    let kind = u16::from(cbc);
    out[record + 6..record + 8].copy_from_slice(&kind.to_be_bytes());
    out
}

fn named(dir: &str, name: &str, bytes: &[u8]) -> String {
    let path = format!("{dir}/{name}");
    write(&path, bytes);
    path
}

/// .cxi/.app/.3ds are accepted encrypted or decrypted (the engine decrypts and judges by the
/// ExHeader hash, docs/37) and refused only for the wrong shape, by their own words
#[test]
fn three_ds_sources_accept_and_refuse() {
    let (_t, dir) = tmp();
    for encrypted in [false, true] {
        let ncch = ncch(encrypted);
        valid_source(&named(&dir, "Game.cxi", &ncch)).unwrap();
        valid_source(&named(&dir, "Game.app", &ncch)).unwrap();
        valid_source(&named(&dir, "Game.3ds", &cart(&ncch))).unwrap();
    }
    let no_ncsd = valid_source(&named(&dir, "Not a cart.3ds", &[0u8; 0x900])).unwrap_err();
    assert!(no_ncsd.contains("NCSD"), "{no_ncsd}");
    let no_ncch = valid_source(&named(&dir, "Not an exe.cxi", &[0u8; 0x290])).unwrap_err();
    assert!(no_ncch.contains("NCCH"), "{no_ncch}");
}

/// a game .cia is accepted plain or behind its title-key (CBC) layer, refused wrong-shaped,
/// empty or not a game
#[test]
fn cia_sources_accept_and_refuse() {
    let (_t, dir) = tmp();
    let game = 0x0004_0000_0FF3_DE00u64;
    valid_source(&named(&dir, "Game.cia", &cia(false, game))).unwrap();
    valid_source(&named(&dir, "Title key.cia", &cia(true, game))).unwrap();
    let update = valid_source(&named(
        &dir,
        "Update.cia",
        &cia(false, 0x0004_000E_0FF3_DE00),
    ))
    .unwrap_err();
    assert!(update.contains("update or add-on"), "{update}");
    let addon =
        valid_source(&named(&dir, "DLC.cia", &cia(false, 0x0004_008C_0FF3_DE00))).unwrap_err();
    assert!(addon.contains("update or add-on"), "{addon}");
    let no_header = valid_source(&named(&dir, "Not a cia.cia", &[0u8; 0x2100])).unwrap_err();
    assert!(no_header.contains(".cia"), "{no_header}");
    let mut empty = cia(false, game);
    empty[0x20] = 0;
    let no_content = valid_source(&named(&dir, "Empty.cia", &empty)).unwrap_err();
    assert!(no_content.contains(".cia"), "{no_content}");
}

/// a 3DS entry shows its container as its format (never EXTRACTED) and takes the SMDH's title,
/// with an ASCII output name and the build folder that follows from it
#[test]
fn three_ds_entries_have_their_format_and_smdh_title() {
    let (_t, dir) = tmp();
    for (name, format) in [
        ("Moon.cia", "3DS CIA"),
        ("Sonic.3ds", "3DS CART"),
        ("Game.cxi", "3DS CXI"),
        ("Game.APP", "3DS CXI"),
    ] {
        assert_eq!(
            game_from_source(&format!("{dir}/{name}"), "").format(),
            format
        );
    }
    let mut game = game_from_source(&format!("{dir}/Pokemon Moon-USA-RF-Retail.cia"), "");
    retitle(&mut game, " Pokémon Moon ", "");
    assert_eq!(game.title, "Pokémon Moon");
    assert_eq!(game.output_name, "Pokemon Moon");
    assert!(
        game.build_dir.ends_with("nxrs/Pokemon Moon"),
        "{}",
        game.build_dir
    );
    retitle(&mut game, "  ", "");
    assert_eq!(
        game.title, "Pokémon Moon",
        "an empty SMDH title changes nothing"
    );
}

/// the wave's two real dumps import through the service layer when they are on disk (skipped
/// without them, so the default suite stays green everywhere); the entry lands in a temp library
#[test]
fn the_real_dumps_import_when_present() {
    let dumps = [
        r"P:\Games\Nintendo\DUMPS\Sonic Generations (3ds)\Sonic Generations (USA) Decrypted.3ds",
        r"P:\Games\Nintendo\DUMPS\Pokemon Moon (cia)\Pokemon Moon-USA-RF-Retail.cia",
    ];
    let (_t, dir) = tmp();
    for dump in dumps {
        if !std::path::Path::new(dump).is_file() {
            eprintln!("skipped: {dump} is not on disk");
            continue;
        }
        valid_source(dump).unwrap();
        let game = game_from_source(dump, "");
        assert!(game.nxrs(), "{}", game.title);
        assert!(game.format().starts_with("3DS "), "{}", game.format());
        assert!(
            game.title.starts_with("Sonic Generations") || game.title.starts_with("Pokemon Moon"),
            "{}",
            game.title
        );
        let mut library = Library::new(&format!("{dir}/library.json"));
        assert!(add(&mut library, game));
        assert_eq!(library.games.len(), 1);
    }
}
