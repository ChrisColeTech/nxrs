//! The game-folder form through the real shell (launcher contract v2, "iOS game folders"): Build >
//! iOS's question about the form, with its two buttons; Settings > iOS's Game folders group: the
//! form's select, the Games drive's field and what it says of the drive, and Sign again, which is
//! there to press only with a saved identity and a drive that can be reached.

mod common;

use common::ios::*;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, HarnessBuilder};
use nxrs_launcher::constants::ios::SETTINGS_TAB;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::{Action, App};
use nxrs_launcher::model::ios_form::Form;
use nxrs_launcher::model::ios_signing::{IosSigning, Signing};
use nxrs_launcher::services::jobs::noop;
use nxrs_launcher::ui::shell::Shell;

type Window = Harness<'static, Shell>;

fn harness(app: App) -> Window {
    HarnessBuilder::default()
        .with_size([1280.0, 1100.0])
        .build_ui_state(|ui, s: &mut Shell| s.frame(ui), Shell::new(app, noop()))
}

fn sees(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).count() > 0
}

fn settings(dir: &str, ios: IosSigning) -> Window {
    let mut app = app(dir, engine(), ios);
    app.dispatch(Action::Settings(SETTINGS_TAB));
    let mut h = harness(app);
    h.run_steps(4);
    h
}

fn sign_again_enabled(h: &Window) -> bool {
    !h.get_by_role_and_label(Role::Button, w::SIGN_AGAIN)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn build_ios_asks_the_form_with_a_button_for_each() {
    let (_t, dir) = tmp();
    let none = IosSigning {
        signing: Signing::Identity(PERSONAL.into()),
        ..IosSigning::default()
    };
    let mut app = app(&dir, engine(), none);
    app.dispatch(Action::BuildIos);
    let mut h = harness(app);
    h.run_steps(4);
    assert!(sees(
        &h,
        "Build Kart for iOS as a game folder or as an app?"
    ));
    assert!(sees(&h, "played by nxrs mobile"));
    assert!(
        h.query_by_role_and_label(Role::Button, w::FORM_APP)
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, w::FORM_FOLDER)
        .click();
    h.run_steps(4);
    // remembered, and the next box is the build's own, for a game folder
    assert_eq!(h.state().app.lib.ios.form, Form::Folder);
    assert!(sees(&h, "Build Kart for iOS?"));
    assert!(sees(&h, "The game folder goes into"));
    assert!(sees(&h, w::NOT_COPIED));
}

#[test]
fn settings_show_the_form_the_drive_and_sign_again() {
    let (_t, dir) = tmp();
    // the app form saved, no drive: nothing to sign again
    let mut h = settings(&dir, chosen(PERSONAL));
    assert!(sees(&h, w::FOLDER_GROUP));
    let form = h.get_by_role_and_label(Role::ComboBox, w::FORM_ROW);
    assert_eq!(form.value().unwrap_or_default(), w::FORM_APP);
    assert!(sees(&h, w::DRIVE_UNSET));
    assert!(!sign_again_enabled(&h));
    // the group is under the identities' list: scrolled to, then the folder form chosen in the
    // select, and Apply saves it
    form.scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, w::FORM_ROW).click();
    h.run_steps(4);
    h.get_by_label(w::FORM_FOLDER).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let saved = &h.state().app.lib;
    assert_eq!(saved.ios.form, Form::Folder);
    assert_eq!(library(&saved.path)["iosSigning"]["form"], "folder");
}

#[test]
fn the_drive_line_says_what_is_there_and_sign_again_waits_for_it() {
    let (_t, dir) = tmp();
    let drive = format!("{dir}/drive/nxrs");
    let with = |signing: Signing, games_dir: &str| IosSigning {
        signing,
        form: Form::Folder,
        games_dir: games_dir.into(),
        ..IosSigning::default()
    };
    // a drive that is not there: said in so many words, and nothing to press
    let h = settings(&dir, with(Signing::Identity(PERSONAL.into()), &drive));
    assert!(sees(&h, "cannot be reached (is the drive connected?)"));
    assert!(!sign_again_enabled(&h));
    // there, with two game folders (a copy still being written is not one)
    for name in ["Kart.nxrsgame", "Party.nxrsgame", "Half.nxrsgame.part"] {
        write(&format!("{drive}/{name}/game.json"), b"{}");
    }
    let h = settings(&dir, with(Signing::Identity(PERSONAL.into()), &drive));
    assert!(sees(&h, "2 game folder(s)."));
    assert!(sign_again_enabled(&h));
    // unsigned by choice: there is no identity to sign again with
    let h = settings(&dir, with(Signing::Unsigned, &drive));
    assert!(!sign_again_enabled(&h));
}
