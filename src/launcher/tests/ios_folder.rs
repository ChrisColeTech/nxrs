//! The game-folder form of an iOS build (launcher contract v2, "iOS game folders"): Build > iOS
//! asks which form once and remembers it; a folder is built with `--ios-layout folder`, never
//! unsigned; after the build it is copied to the Games drive under a `.part` name, without dot
//! files, with the entry's background; Sign again signs every folder there with the chosen
//! identity. The engine is the fake one (`src/bin/fake_engine/ios.rs`).

mod common;

use common::ios::*;
use common::*;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::{Action, App, Outcome};
use nxrs_launcher::model::ios_build;
use nxrs_launcher::model::ios_form::Form;
use nxrs_launcher::model::ios_signing::{IosSigning, Signing};
use nxrs_launcher::model::path_text::native;

/// A launcher whose iOS choice is `signing` with the folder form and the Games drive `drive`.
fn folder_app(dir: &str, signing: Signing, drive: &str) -> App {
    let ios = IosSigning {
        signing,
        form: Form::Folder,
        games_dir: drive.into(),
        ..IosSigning::default()
    };
    app(dir, engine(), ios)
}

fn build(app: &mut App) {
    app.surfaces.clear();
    app.dispatch(Action::BuildIosSigned);
    settle(app);
}

/// The build output panel's lines.
fn console(app: &App) -> String {
    let lines: Vec<&str> = app.console.lines.iter().map(String::as_str).collect();
    lines.join("\n") + "\n"
}

#[test]
fn build_ios_asks_the_form_once_and_remembers_it() {
    let (_t, dir) = tmp();
    let none = IosSigning {
        signing: Signing::Identity(PERSONAL.into()),
        ..IosSigning::default()
    };
    let mut app = app(&dir, engine(), none);
    app.dispatch(Action::BuildIos);
    let (heading, text, options) = asked(&app);
    assert_eq!(heading, "Build Kart for iOS as a game folder or as an app?");
    assert_eq!(text, w::FORM_TEXT);
    assert_eq!(
        options,
        [
            (w::FORM_FOLDER.to_string(), Action::IosForm("folder".into())),
            (w::FORM_APP.to_string(), Action::IosForm("app".into())),
        ]
    );
    assert!(app.outcomes.is_empty(), "nothing started");
    // an answer that is no form is no answer
    app.dispatch(Action::IosForm("ipa".into()));
    assert_eq!(app.lib.ios.form, Form::Unset);
    // the folder: saved, and the box that follows says where it goes and that no drive is set
    app.surfaces.clear();
    app.dispatch(Action::IosForm("folder".into()));
    assert_eq!(library(&app.lib.path)["iosSigning"]["form"], "folder");
    let (heading, text, _) = asked(&app);
    assert_eq!(heading, "Build Kart for iOS?");
    assert!(text.contains("The game folder goes into"), "{text}");
    assert!(text.ends_with(w::NOT_COPIED), "{text}");
    // asked once
    app.surfaces.clear();
    app.dispatch(Action::BuildIos);
    assert_eq!(asked(&app).0, "Build Kart for iOS?");
}

#[test]
fn a_game_folder_is_never_unsigned() {
    let (_t, dir) = tmp();
    let mut app = folder_app(&dir, Signing::Unsigned, "");
    build(&mut app);
    assert_eq!(app.outcomes, vec![Outcome::Smoke(false)]);
    let g = app.lib.games[0].clone();
    assert!(read(&ios_build::game_json(&g)).is_empty(), "nothing built");
    // Build > iOS says why instead of offering the build
    app.interactive = true;
    app.surfaces.clear();
    app.dispatch(Action::BuildIos);
    let said = format!("{:?}", app.surfaces.last());
    assert!(said.contains("cannot be unsigned"), "{said}");
    // the app form with the same choice builds, unsigned, as before
    app.interactive = false;
    app.lib.ios.form = Form::App;
    assert_eq!(built(&mut app, Action::BuildIosSigned), "--sign none");
}

#[test]
fn a_folder_build_goes_to_the_games_drive_whole_and_without_dot_files() {
    let (_t, dir) = tmp();
    let drive = format!("{dir}/drive/nxrs");
    std::fs::create_dir_all(&drive).unwrap();
    let mut app = folder_app(&dir, Signing::Identity(PERSONAL.into()), &drive);
    // the entry's background goes with it; a folder of the same name on the drive is replaced
    let background = format!("{dir}/art/back.jpg");
    write(&background, &jpeg());
    app.lib.games[0].background = background;
    write(
        &format!("{drive}/Kart.nxrsgame/old.txt"),
        b"the copy from before",
    );
    app.dispatch(Action::BuildIos);
    let (_, text, _) = asked(&app);
    assert!(
        // said as the host writes paths
        text.contains(&format!("and is then copied to {}", native(&drive))),
        "{text}"
    );
    build(&mut app);
    assert_eq!(
        app.outcomes,
        vec![Outcome::Smoke(true)],
        "once, after the copy"
    );
    let g = app.lib.games[0].clone();
    // built with the layout and the chosen fingerprint
    let built = ios_build::folder(&g);
    assert_eq!(
        read(&format!("{built}/code/engine.dylib")),
        format!("--sign {PERSONAL}")
    );
    assert!(read(&ios_build::build_log(&g)).contains("compile unit"));
    assert!(read(&ios_build::ipa(&g)).is_empty(), "no .ipa in this form");
    // on the drive: the folder whole, the background in, no dot file, no .part, the old copy gone
    let there = format!("{drive}/Kart.nxrsgame");
    assert_eq!(
        read(&format!("{there}/code/engine.dylib")),
        format!("--sign {PERSONAL}")
    );
    assert_eq!(read(&format!("{there}/data/romfs/file.bin")), "data");
    assert!(read(&format!("{there}/game.json")).contains("\"format\": 1"));
    assert_eq!(
        std::fs::read(format!("{there}/background.jpg")).unwrap(),
        jpeg()
    );
    assert!(std::path::Path::new(&format!("{built}/data/.DS_Store")).exists());
    assert!(!std::path::Path::new(&format!("{there}/data/.DS_Store")).exists());
    assert!(!std::path::Path::new(&format!("{there}/old.txt")).exists());
    assert!(!std::path::Path::new(&format!("{there}.part")).exists());
    let said = console(&app);
    assert!(said.contains("iOS game folder complete"), "{said}");
    assert!(said.contains("Copying Kart.nxrsgame to"), "{said}");
    assert!(said.contains("Copied to"), "{said}");
}

#[test]
fn a_drive_that_is_not_there_keeps_the_folder_and_says_so() {
    let (_t, dir) = tmp();
    let drive = format!("{dir}/not plugged in/nxrs");
    let mut app = folder_app(&dir, Signing::Identity(PERSONAL.into()), &drive);
    build(&mut app);
    assert_eq!(app.outcomes, vec![Outcome::Smoke(false)]);
    let g = app.lib.games[0].clone();
    assert!(
        !read(&ios_build::game_json(&g)).is_empty(),
        "the folder is built"
    );
    let said = console(&app);
    assert!(said.contains("was built, but not copied"), "{said}");
    assert!(said.contains("cannot be reached"), "{said}");
    assert!(!std::path::Path::new(&drive).exists(), "nothing made there");
}

#[test]
fn sign_again_signs_every_folder_of_the_drive_with_the_chosen_identity() {
    let (_t, dir) = tmp();
    let drive = format!("{dir}/drive/nxrs");
    let mut app = folder_app(&dir, Signing::Identity(PERSONAL.into()), &drive);
    for name in ["Kart", "Party"] {
        write(&format!("{drive}/{name}.nxrsgame/game.json"), b"{}");
        write(
            &format!("{drive}/{name}.nxrsgame/code/engine.dylib"),
            b"--sign OLD",
        );
    }
    write(&format!("{drive}/Half.nxrsgame.part/game.json"), b"{}");
    write(&format!("{drive}/notes.txt"), b"not a folder");
    app.dispatch(Action::IosSignAgain);
    settle(&mut app);
    for name in ["Kart", "Party"] {
        let library = read(&format!("{drive}/{name}.nxrsgame/code/engine.dylib"));
        assert_eq!(library, format!("--sign {PERSONAL} (signed again)"));
    }
    let said = console(&app);
    assert!(said.contains("Signing Kart.nxrsgame again"), "{said}");
    assert!(
        said.contains(&format!(
            "2 game folder(s) signed again as {PERSONAL_TEAM}."
        )),
        "{said}"
    );
    // one that is no game folder stops it, by name, with what the engine said
    std::fs::remove_file(format!("{drive}/Party.nxrsgame/game.json")).unwrap();
    app.dispatch(Action::IosSignAgain);
    settle(&mut app);
    let said = console(&app);
    assert!(said.contains("Party.nxrsgame was not signed:"), "{said}");
    assert!(said.contains("not a game folder"), "{said}");
    // unsigned, or without a drive, there is nothing to sign with or in
    app.lib.ios.signing = Signing::Unsigned;
    app.dispatch(Action::IosSignAgain);
    assert!(!app.drive_busy());
}
