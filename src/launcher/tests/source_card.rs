//! A 3DS source's card: at import the fake engine's `smdh` hands over the dump's SMDH (the entry
//! takes its title and icon, copied into the artwork folder); after a build an entry without a
//! cover takes the build's `control.smdh`. A Switch package's card comes from the fake's `icon`
//! (its control icon, a JPEG, and its title); a NUP has no icon and is added without a cover.

mod common;

use common::*;
use nxrs_launcher::model::game::Game;
use nxrs_launcher::services::artwork_decode;

/// an SMDH (3dbrew layout) whose English short title is `title`
fn smdh(title: &str) -> Vec<u8> {
    let mut out = vec![0u8; 0x36C0];
    out[..4].copy_from_slice(b"SMDH");
    let bytes: Vec<u8> = title.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let english = 0x08 + 0x200;
    out[english..english + bytes.len()].copy_from_slice(&bytes);
    out
}

/// the smallest game .cia the launcher accepts (header, one RSA-2048 TMD record)
fn cia() -> Vec<u8> {
    let mut out = vec![0u8; 0x2020];
    out[..4].copy_from_slice(&0x2020u32.to_le_bytes());
    out[0x20] = 0x80;
    let (tmd, sig) = (0x2040usize, 0x140usize);
    let record = tmd + sig + 0xC4 + 64 * 0x24;
    out.resize(record + 0x30 + 0x40, 0);
    out[0x10..0x14].copy_from_slice(&((record + 0x30 - tmd) as u32).to_le_bytes());
    out[tmd..tmd + 4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
    out[tmd + sig + 0x4C..tmd + sig + 0x54]
        .copy_from_slice(&0x0004_0000_0017_5E00u64.to_be_bytes());
    out[tmd + sig + 0x9E..tmd + sig + 0xA0].copy_from_slice(&1u16.to_be_bytes());
    out
}

#[test]
fn a_3ds_source_gets_its_smdh_title_and_card_at_import() {
    let (_t, dir) = tmp();
    let source = format!("{dir}/games/Pokemon Moon-USA-RF-Retail.cia");
    write(&source, &cia());
    write(&format!("{source}.smdh"), &smdh("Pokémon Moon"));
    let mut app = app_with(&dir, vec![]);
    assert!(app.import_source(&source, false, ""));
    let g = &app.lib.games[0];
    assert_eq!(g.title, "Pokémon Moon");
    assert_eq!(g.output_name, "Pokemon Moon");
    assert_eq!(g.format(), "3DS CIA");
    assert!(g.cover.starts_with(&app.artwork_folder()), "{}", g.cover);
    assert!(g.cover.ends_with("-cover.smdh"), "{}", g.cover);
    let (_, titles) = artwork_decode::smdh(&g.cover).unwrap();
    assert_eq!(titles[0], "Pokémon Moon");

    // without an SMDH from the engine: the file name, no art, and a console line saying why
    let other = format!("{dir}/games/Other Game.cia");
    write(&other, &cia());
    assert!(app.import_source(&other, false, ""));
    let g = app
        .lib
        .games
        .iter()
        .find(|g| g.source.ends_with("Other Game.cia"))
        .unwrap();
    assert_eq!((g.title.as_str(), g.cover.as_str()), ("Other Game", ""));
    assert!(
        app.console
            .lines
            .iter()
            .any(|l| l.contains("carries no SMDH icon"))
    );
}

#[test]
fn a_switch_package_gets_its_control_icon_and_title_at_import() {
    let (_t, dir) = tmp();
    let source = format!("{dir}/games/Super Mario Galaxy 2 [0100FD8022DAA000][v1.0.0][Base].nsp");
    write(&source, b"PFS0");
    write(&format!("{source}.icon"), &jpeg());
    write(
        &format!("{source}.title"),
        "Super Mario Galaxy 2".as_bytes(),
    );
    let mut app = app_with(&dir, vec![]);
    assert!(app.import_source(&source, false, ""));
    let g = &app.lib.games[0];
    assert_eq!(g.title, "Super Mario Galaxy 2");
    assert!(g.cover.starts_with(&app.artwork_folder()), "{}", g.cover);
    assert!(g.cover.ends_with("-cover.jpg"), "{}", g.cover);
    let img = artwork_decode::decode(&g.cover).unwrap();
    assert_eq!((img.width(), img.height()), (4, 4));

    // a NUP holds no control icon: the file name, no art, and the console line saying why
    let nup = format!("{dir}/games/Star Fox.nup");
    write(&nup, b"NUP\x01");
    assert!(app.import_source(&nup, false, ""));
    let g = app.lib.games.iter().find(|g| g.source == nup).unwrap();
    assert_eq!((g.title.as_str(), g.cover.as_str()), ("Star Fox", ""));
    assert!(
        app.console
            .lines
            .iter()
            .any(|l| l.contains("Star Fox.nup") && l.contains("carries no control icon"))
    );
}

#[test]
fn a_build_without_a_cover_adopts_its_control_smdh() {
    let (_t, dir) = tmp();
    let source = format!("{dir}/games/Moon.cia");
    write(&source, &cia());
    let game = Game {
        id: "m".into(),
        title: "Moon".into(),
        output_name: "Moon".into(),
        engine: "nxrs".into(),
        build_dir: format!("{dir}/builds/Moon"),
        source,
        ..Game::default()
    };
    write(
        &format!("{}/control.smdh", game.data_dir()),
        &smdh("Pokémon Moon"),
    );
    let mut app = app_with(&dir, vec![game]);
    app.start_build();
    settle(&mut app);
    let g = &app.lib.games[0];
    assert!(g.cover.starts_with(&app.artwork_folder()), "{}", g.cover);
    assert_eq!(artwork_decode::smdh(&g.cover).unwrap().1[0], "Pokémon Moon");
}
