//! Build > iOS through the real shell (IOS-SIGN-UX): the chooser's iOS button; the box that says
//! "Signing as <team>" before anything starts, with Change signing… opening Settings > iOS and
//! Build building with that identity; an expired choice told, not built; the first build's question
//! drawn with a button per identity.

mod common;

use common::ios::*;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, HarnessBuilder};
use nxrs_launcher::constants::ios::SETTINGS_TAB;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::surface::Surface;
use nxrs_launcher::flows::{Action, App};
use nxrs_launcher::model::ios_signing::IosSigning;
use nxrs_launcher::services::jobs::noop;
use nxrs_launcher::ui::shell::Shell;

type Window = Harness<'static, Shell>;

fn harness(app: App) -> Window {
    let mut h = HarnessBuilder::default()
        .with_size([1280.0, 800.0])
        .build_ui_state(|ui, s: &mut Shell| s.frame(ui), Shell::new(app, noop()));
    h.run_steps(4);
    h
}

fn sees(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).count() > 0
}

#[test]
fn ios_says_signing_as_the_team_before_it_builds_and_opens_settings_to_change_it() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), chosen(PERSONAL));
    app.dispatch(Action::Build);
    let mut h = harness(app);
    assert!(sees(&h, "Build Kart natively, for the web or for iOS?"));
    let ios = h.get_by_role_and_label(Role::Button, "iOS");
    assert!(!ios.accesskit_node().is_disabled());
    ios.click();
    h.run_steps(4);
    assert!(sees(&h, "Build Kart for iOS?"));
    assert!(sees(&h, &format!("Signing as {PERSONAL_TEAM}")));
    assert!(h.state().app.outcomes.is_empty(), "not started yet");
    h.get_by_role_and_label(Role::Button, w::CHANGE).click();
    h.run_steps(4);
    assert!(matches!(
        h.state().app.surfaces.last(),
        Some(Surface::Settings(d)) if d.tab == SETTINGS_TAB
    ));
    assert!(sees(&h, w::SIGNING_GROUP) && sees(&h, w::IDENTITY_ROW));
    assert!(h.state().app.outcomes.is_empty(), "changing builds nothing");
    // the other button builds, with that identity
    let app = &mut h.state_mut().app;
    app.surfaces.clear();
    app.dispatch(Action::BuildIos);
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, w::BUILD).click();
    h.run_steps(4);
    let app = &mut h.state_mut().app;
    settle(app);
    let made = nxrs_launcher::model::ios_build::ipa(&app.lib.games[0]);
    assert_eq!(read(&made), format!("--sign {PERSONAL}"));
}

#[test]
fn an_expired_choice_is_told_not_built() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), chosen(OLD));
    app.interactive = true;
    app.dispatch(Action::BuildIos);
    let mut h = harness(app);
    assert!(sees(&h, w::CANNOT_BUILD));
    assert!(sees(&h, "expired on 2024-01-01"));
    assert!(sees(&h, "Choose another in File > Settings > iOS."));
    assert!(h.query_by_role_and_label(Role::Button, w::BUILD).is_none());
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let app = &h.state().app;
    assert!(app.surfaces.is_empty() && app.outcomes.is_empty());
}

#[test]
fn the_first_build_asks_with_a_button_per_team_and_builds_with_the_one_pressed() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), IosSigning::default());
    app.dispatch(Action::BuildIos);
    let mut h = harness(app);
    assert!(sees(&h, w::ASK_HEADING));
    assert!(sees(&h, &format!("{PERSONAL_TEAM} — {PERSONAL_NAME}")));
    for label in [COMPANY_TEAM, PERSONAL_TEAM, w::DONT_SIGN] {
        let button = h.get_by_role_and_label(Role::Button, label);
        assert!(!button.accesskit_node().is_disabled(), "{label}");
    }
    assert!(
        h.query_by_role_and_label(Role::Button, "Old Team (OLDTEAM003)")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, PERSONAL_TEAM).click();
    h.run_steps(4);
    let app = &mut h.state_mut().app;
    settle(app);
    assert_eq!(app.lib.ios, chosen(PERSONAL), "remembered");
    let made = nxrs_launcher::model::ios_build::ipa(&app.lib.games[0]);
    assert_eq!(read(&made), format!("--sign {PERSONAL}"));
}
