//! Opt-in (minutes, a real engine, a real title, a real signing identity): the launcher's own
//! folder build of a game and its copy to a Games drive folder. It does nothing unless every
//! variable is set; nothing of them is written anywhere but the scratch folder.
//!
//!   NXRS_REAL_ENGINE   the nxrs-build to use
//!   NXRS_REAL_KEYS     prod.keys
//!   NXRS_REAL_SOURCE   the game's package;  NXRS_REAL_UPDATE  its update package (may be empty)
//!   NXRS_REAL_NAME     the output name (the native build's)
//!   NXRS_REAL_BUILD    a build folder `<scratch>/nxrs/<name>` (a link to the native build serves:
//!                      its shaders are read from it; the iOS folder is made beside `nxrs`)
//!   NXRS_REAL_SIGN     the identity's SHA-1;  NXRS_REAL_DRIVE  the Games drive folder (scratch)

mod common;

use common::*;
use nxrs_launcher::flows::{Action, Outcome};
use nxrs_launcher::model::game::Game;
use nxrs_launcher::model::game_update::GameUpdate;
use nxrs_launcher::model::ios_build;
use nxrs_launcher::model::ios_form::Form;
use nxrs_launcher::model::ios_signing::Signing;
use std::time::Duration;

#[test]
fn a_real_title_builds_as_a_game_folder_and_is_copied_to_the_drive() {
    let var = |name: &str| std::env::var(format!("NXRS_REAL_{name}")).ok();
    let (Some(engine), Some(keys), Some(source), Some(name), Some(build), Some(sign), Some(drive)) = (
        var("ENGINE"),
        var("KEYS"),
        var("SOURCE"),
        var("NAME"),
        var("BUILD"),
        var("SIGN"),
        var("DRIVE"),
    ) else {
        return;
    };
    let (_t, dir) = tmp();
    let update = var("UPDATE").filter(|u| !u.is_empty());
    let game = Game {
        id: "real".into(),
        title: name.clone(),
        output_name: name.clone(),
        build_dir: build,
        engine: "nxrs".into(),
        source: source.clone(),
        built_source: source,
        updates: update
            .map(|path| GameUpdate {
                path,
                ..GameUpdate::default()
            })
            .into_iter()
            .collect(),
        ..Game::default()
    };
    let mut app = app_with(&dir, vec![game]);
    (app.lib.nxrs_build, app.lib.keys_path) = (engine, keys);
    app.refresh_tools_now();
    assert!(app.ios_shown(), "this engine builds for iOS");
    app.lib.ios.signing = Signing::Identity(sign.to_ascii_uppercase());
    (app.lib.ios.form, app.lib.ios.games_dir) = (Form::Folder, drive.clone());
    std::fs::create_dir_all(&drive).unwrap();
    app.dispatch(Action::BuildIosSigned);
    assert!(app.wait_idle(Duration::from_secs(3600)), "the build ended");
    let lines: Vec<&str> = app.console.lines.iter().map(String::as_str).collect();
    let said = lines.join("\n");
    assert_eq!(app.outcomes, vec![Outcome::Smoke(true)], "{said}");
    let g = app.lib.games[0].clone();
    let built = ios_build::folder(&g);
    let there = ios_build::on_drive(&built, &drive);
    for file in ["game.json", "checksums.sha256", "code/engine.dylib"] {
        let (a, b) = (format!("{built}/{file}"), format!("{there}/{file}"));
        assert_eq!(
            std::fs::read(a).unwrap(),
            std::fs::read(b).unwrap(),
            "{file}"
        );
    }
    assert!(!std::path::Path::new(&format!("{there}.part")).exists());
    println!(
        "{}",
        said.lines().rev().take(8).collect::<Vec<_>>().join("\n")
    );
}
