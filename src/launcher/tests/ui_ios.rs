//! Settings > iOS through the real shell (IOS-SIGN-UX): the tab and Build's iOS button exist only
//! with an engine that builds for iOS; the tab in each state by its visible text (nothing chosen,
//! chosen, unsigned, expired, gone from the keychain, no identities, one hidden); Never use and
//! Use again; Apply saves the choice (`ui_ios_build.rs`: what iOS shows before it builds).

mod common;

use common::ios::*;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use nxrs_launcher::constants::ios::SETTINGS_TAB;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::surface::Surface;
use nxrs_launcher::flows::{Action, App};
use nxrs_launcher::model::ios_identity::{IosEngine, parse};
use nxrs_launcher::model::ios_signing::{IosSigning, Signing};
use nxrs_launcher::services::jobs::noop;
use nxrs_launcher::ui::shell::Shell;

type Window = Harness<'static, Shell>;

fn harness(app: App) -> Window {
    HarnessBuilder::default()
        .with_size([1280.0, 800.0])
        .build_ui_state(|ui, s: &mut Shell| s.frame(ui), Shell::new(app, noop()))
}

/// Settings > iOS open over an engine that answered `engine`, with `signing` saved.
fn tab(dir: &str, engine: IosEngine, signing: IosSigning) -> Window {
    let mut app = app(dir, engine, signing);
    app.dispatch(Action::Settings(SETTINGS_TAB));
    let mut h = harness(app);
    h.run_steps(4);
    h
}

fn sees(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).count() > 0
}

/// What the select shows as chosen (its accessible value).
fn selected(h: &Window) -> String {
    let select = h.get_by_role_and_label(Role::ComboBox, w::IDENTITY_ROW);
    select.value().unwrap_or_default()
}

fn draft(h: &Window) -> IosSigning {
    match h.state().app.surfaces.last() {
        Some(Surface::Settings(d)) => d.ios.clone(),
        other => panic!("Settings is open: {other:?}"),
    }
}

/// An identity's button: its verb, team and certificate.
fn mark(verb: &str, team: &str, name: &str) -> String {
    format!("{verb} {team}, {name} · expires 2027-12-10")
}

#[test]
fn no_ios_tab_and_no_ios_button_without_the_capability() {
    let (_t, dir) = tmp();
    // today's engine: it lists identities but has no --target ios
    let today = parse(&document(false, &rows()));
    for engine in [IosEngine::default(), today] {
        let mut h = tab(&dir, engine, chosen(PERSONAL));
        assert!(h.query_by_role_and_label(Role::Tab, "iOS").is_none());
        assert!(h.query_by_role_and_label(Role::Tab, "Play").is_some());
        assert!(!sees(&h, w::SIGNING_GROUP) && !sees(&h, PERSONAL_TEAM));
        assert!(sees(&h, "Screen mode"), "the last section there is, Play");
        let app = &mut h.state_mut().app;
        app.surfaces.clear();
        app.dispatch(Action::Build);
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Button, "Web").is_some());
        assert!(h.query_by_role_and_label(Role::Button, "iOS").is_none());
    }
}

#[test]
fn nothing_chosen_lists_the_identities_by_team_and_offers_unsigned_first() {
    let (_t, dir) = tmp();
    let mut h = tab(&dir, engine(), IosSigning::default());
    assert!(h.query_by_role_and_label(Role::Tab, "iOS").is_some());
    assert_eq!(selected(&h), w::NOT_CHOSEN);
    assert!(sees(&h, w::STATUS_UNSET));
    // every identity is listed by its team, the expired one as expired
    for text in [PERSONAL_TEAM, COMPANY_TEAM, "Old Team (OLDTEAM003)"] {
        assert!(sees(&h, text), "{text}");
    }
    assert!(sees(&h, "Old Cert · expired 2024-01-01"));
    assert!(!sees(&h, "Hidden ("), "nothing hidden: no Hidden list");
    // the select: Don't sign first, then the two that can sign; never the expired one
    h.get_by_role_and_label(Role::ComboBox, w::IDENTITY_ROW)
        .click();
    h.run_steps(4);
    let personal = format!("{PERSONAL_TEAM} — {PERSONAL_NAME} — expires 2027-12-10");
    let company = format!("{COMPANY_TEAM} — {COMPANY_NAME} — expires 2027-12-10");
    let top = |label: &str| h.get_by_label(label).rect().top();
    assert!(top(w::UNSIGNED) < top(&company) && top(&company) < top(&personal));
    assert!(h.query_by_label_contains("— expired 2024-01-01").is_none());
    // choosing one and Apply saves its fingerprint
    h.get_by_label(&personal).click();
    h.run_steps(4);
    assert_eq!(selected(&h), personal);
    assert!(sees(
        &h,
        &format!("iOS builds are signed as {PERSONAL_TEAM}")
    ));
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let app = &h.state().app;
    assert!(app.surfaces.is_empty());
    assert_eq!(app.lib.ios.signing, chosen(PERSONAL).signing);
    assert_eq!(library(&app.lib.path)["iosSigning"]["identity"], PERSONAL);
}

#[test]
fn each_saved_choice_shows_as_what_it_is() {
    let (_t, dir) = tmp();
    let h = tab(&dir, engine(), chosen(PERSONAL));
    assert!(selected(&h).starts_with(PERSONAL_TEAM), "{}", selected(&h));
    let line = format!(
        "iOS builds are signed as {PERSONAL_TEAM} with “{PERSONAL_NAME}”, which expires 2027-12-10."
    );
    assert!(sees(&h, &line));
    let h = tab(&dir, engine(), unsigned());
    assert_eq!(selected(&h), w::UNSIGNED);
    assert!(sees(&h, w::STATUS_UNSIGNED));
    // expired: shown as expired, in the stopping line; no other identity takes its place
    let h = tab(&dir, engine(), chosen(OLD));
    assert_eq!(
        selected(&h),
        "Old Team (OLDTEAM003) — Old Cert — expired 2024-01-01"
    );
    assert!(sees(
        &h,
        "“Old Cert”, expired on 2024-01-01. iOS builds stop"
    ));
    assert_eq!(draft(&h), chosen(OLD));
    // gone from the keychain: named by its fingerprint's ends
    let h = tab(&dir, engine(), chosen(GONE));
    assert_eq!(selected(&h), "Not in the keychain (FFFF…FFFF)");
    assert!(sees(&h, "(FFFF…FFFF) is no longer in the keychain"));
    // no identity at all: said, with how to make one; unsigned is the only option
    let mut h = tab(&dir, parse(&document(true, &[])), IosSigning::default());
    assert!(sees(&h, w::STATUS_NONE) && sees(&h, w::NO_OTHERS));
    h.get_by_role_and_label(Role::ComboBox, w::IDENTITY_ROW)
        .click();
    h.run_steps(4);
    assert!(h.query_by_label(w::UNSIGNED).is_some());
    assert!(h.query_by_label_contains("— expires").is_none());
}

#[test]
fn never_use_hides_an_identity_until_use_again() {
    let (_t, dir) = tmp();
    // two identities, so the Hidden list is in view without scrolling
    let two = parse(&document(true, &rows()[..2]));
    let mut h = tab(&dir, two, chosen(COMPANY));
    let never = mark(w::NEVER_USE, COMPANY_TEAM, COMPANY_NAME);
    h.get_by_role_and_label(Role::Button, &never).click();
    h.run_steps(4);
    // hidden in the Draft, and no longer the choice: nothing else is chosen in its place
    assert_eq!(draft(&h).hidden, [COMPANY]);
    assert_eq!(draft(&h).signing, Signing::Unset);
    assert_eq!(selected(&h), w::NOT_CHOSEN);
    assert!(h.query_by_role_and_label(Role::Button, &never).is_none());
    assert!(sees(&h, "Hidden (1)"));
    let keep = mark(w::NEVER_USE, PERSONAL_TEAM, PERSONAL_NAME);
    assert!(h.query_by_role_and_label(Role::Button, &keep).is_some());
    // the Hidden list is collapsed; opened, it offers Use again
    let again = mark(w::USE_AGAIN, COMPANY_TEAM, COMPANY_NAME);
    assert!(h.query_by_role_and_label(Role::Button, &again).is_none());
    h.get_by_label("Hidden (1)").click();
    h.run_steps(8);
    // not an option while hidden
    h.get_by_role_and_label(Role::ComboBox, w::IDENTITY_ROW)
        .click();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains(&format!("{COMPANY_TEAM} — "))
            .is_none()
    );
    h.get_by_label(w::UNSIGNED).click();
    h.run_steps(4);
    // Apply keeps the mark with the choice; the keychain is not the launcher's to change
    h.get_by_role_and_label(Role::Button, &again).click();
    h.run_steps(4);
    assert!(draft(&h).hidden.is_empty() && !sees(&h, "Hidden ("));
    h.get_by_role_and_label(Role::Button, &never).click();
    h.run_steps(4);
    // marking it removes nothing from the list the engine answered with (read before Apply: Apply
    // asks the engine again in the background, and the fake one here has no answer to give)
    assert_eq!(
        h.state().app.tools.ios.identities.len(),
        2,
        "still in the keychain"
    );
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_steps(4);
    let app = &h.state().app;
    assert_eq!(app.lib.ios.hidden, [COMPANY]);
    assert_eq!(app.lib.ios.signing, Signing::Unsigned);
}
