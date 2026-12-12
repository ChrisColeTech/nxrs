//! Build > iOS (IOS-SIGN-UX): shown only with an engine that builds for iOS; the build is signed
//! with exactly the identity chosen (`--sign <its SHA-1>`) or not at all (`--sign none`); an
//! identity that expired or left the keychain stops the build with its reason (`ios_ask.rs`: the
//! question while nothing is chosen). The fake engine writes the `--sign` value it was given into
//! the `.ipa`.

mod common;

use common::ios::*;
use common::*;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::surface::Surface;
use nxrs_launcher::flows::{Action, App, Outcome};
use nxrs_launcher::services::ios_identities;

/// The build output panel's lines.
fn console(app: &App) -> String {
    let lines: Vec<&str> = app.console.lines.iter().map(String::as_str).collect();
    lines.join("\n") + "\n"
}

#[test]
fn the_engine_found_is_asked_and_one_without_the_verb_has_no_ios() {
    let (_t, dir) = tmp();
    // an engine from before the verb exits 2: no iOS, nothing else changes
    let exe = fake_as(&format!("{dir}/old"), "nxrs-build");
    let old = ios_identities::ask(&exe);
    assert!(!old.build && old.identities.is_empty());
    assert!(!ios_identities::ask(&format!("{dir}/none/nxrs-build")).build);
    // one that answers: its capability and its identities, read from a real process
    let exe = fake_as(&format!("{dir}/new"), "nxrs-build");
    write(
        &format!("{dir}/new/ios-identities.json"),
        document(true, &rows()).as_bytes(),
    );
    let found = ios_identities::ask(&exe);
    assert_eq!(found, engine());
    assert_eq!(found.find(PERSONAL).unwrap().team(), PERSONAL_TEAM);
    // and the launcher's own look for its tools carries the answer
    let mut app = app_with(&dir, vec![game(&dir)]);
    app.lib.nxrs_build = exe;
    app.refresh_tools_now();
    if std::env::var_os("NXRS_BUILD").is_none() {
        assert!(app.ios_shown() && app.tools.ios.identities.len() == 3);
    }
    // today's engine: the verb, but no --target ios: the identities are known, nothing is shown
    let mut today = app_with(&dir, vec![game(&dir)]);
    today.tools.ios = nxrs_launcher::model::ios_identity::parse(&document(false, &rows()));
    assert!(!today.ios_shown());
}

#[test]
fn without_the_capability_there_is_no_ios_anywhere() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, Default::default(), chosen(PERSONAL));
    std::fs::remove_file(app.lib.games[0].executable()).unwrap();
    app.refresh_facts();
    app.dispatch(Action::Build);
    let (heading, text, options) = asked(&app);
    let labels: Vec<&str> = options.iter().map(|o| o.0.as_str()).collect();
    assert_eq!(labels, ["Native", "Web"], "no iOS button");
    assert!(
        !heading.contains("iOS") && !text.contains("iOS"),
        "{heading} {text}"
    );
    // nothing reaches an iOS build by another way either
    app.surfaces.clear();
    app.interactive = true;
    app.dispatch(Action::BuildIos);
    assert!(app.surfaces.is_empty(), "iOS asks nothing");
    assert_eq!(
        built(&mut app, Action::BuildIosSigned),
        "",
        "and builds nothing"
    );
    assert_eq!(app.outcomes, vec![Outcome::Smoke(false)]);
    assert!(
        app.why_not_ios("g").is_none(),
        "the game itself could build"
    );
}

#[test]
fn build_offers_ios_and_shows_what_it_will_be_signed_with() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), chosen(PERSONAL));
    app.dispatch(Action::Build);
    let (heading, text, options) = asked(&app);
    assert_eq!(heading, "Build Kart natively, for the web or for iOS?");
    assert!(text.ends_with(w::BUILD_TEXT), "{text}");
    assert_eq!(options.last(), Some(&("iOS".to_string(), Action::BuildIos)));
    assert_eq!(options.len(), 3);
    // the native build is up to date and the web one could build: iOS enables Build by itself too
    assert!(app.can_target("g", true));
    app.surfaces.clear();
    app.dispatch(Action::BuildIos);
    let (heading, text, options) = asked(&app);
    assert_eq!(heading, "Build Kart for iOS?");
    // the team first; the certificate's misleading name only after it
    let first = format!("Signing as {PERSONAL_TEAM}\n“{PERSONAL_NAME}”, expires 2027-12-10.");
    assert!(text.starts_with(&first), "{text}");
    assert!(text.contains("nxrs-ios"), "where the .ipa goes: {text}");
    let change = Action::Settings(nxrs_launcher::constants::ios::SETTINGS_TAB);
    assert_eq!(
        options,
        [
            (w::CHANGE.to_string(), change),
            (w::BUILD.to_string(), Action::BuildIosSigned)
        ]
    );
    assert!(app.outcomes.is_empty(), "nothing started yet");
    // Build: the chosen fingerprint, and nothing else, reaches the engine
    assert_eq!(
        built(&mut app, Action::BuildIosSigned),
        format!("--sign {PERSONAL}")
    );
    assert_eq!(app.outcomes, vec![Outcome::Smoke(true)]);
    let said = console(&app);
    assert!(
        said.contains(&format!("Signing: {PERSONAL_TEAM}\n")),
        "{said}"
    );
    assert!(said.contains("iOS build complete"), "{said}");
    // the native build and the library entry are as they were
    let g = &app.lib.games[0];
    assert!(app.facts_of("g").has_build && !g.build_incomplete);
    assert!(read(&nxrs_launcher::model::ios_build::build_log(g)).contains("compile unit"));
}

#[test]
fn unsigned_by_choice_passes_none() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), unsigned());
    app.dispatch(Action::BuildIos);
    let (_, text, options) = asked(&app);
    assert!(text.starts_with(w::CONFIRM_UNSIGNED), "{text}");
    assert_eq!(options.len(), 2, "Change signing… and Build");
    assert_eq!(built(&mut app, Action::BuildIosSigned), "--sign none");
    assert!(console(&app).contains("Signing: unsigned\n"));
}

#[test]
fn an_expired_or_missing_identity_stops_the_build() {
    let (_t, dir) = tmp();
    for (sha1, why) in [
        (OLD, "expired on 2024-01-01"),
        (GONE, "(FFFF…FFFF) is no longer in the keychain"),
    ] {
        let mut app = app(&dir, engine(), chosen(sha1));
        app.interactive = true;
        app.dispatch(Action::BuildIos);
        let Some(Surface::Message {
            context,
            title,
            text,
            error,
            ..
        }) = app.surfaces.last().cloned()
        else {
            panic!("a message: {:?}", app.surfaces)
        };
        assert_eq!(
            (context.as_str(), title.as_str()),
            ("Build", w::CANNOT_BUILD)
        );
        assert!(error && text.contains(why), "{text}");
        assert!(text.ends_with(w::CHOOSE_ANOTHER), "{text}");
        assert!(!text.contains(PERSONAL_TEAM) && !text.contains(COMPANY_TEAM));
        // and the build itself refuses, whatever asks for it: no fallback to another identity
        assert_eq!(built(&mut app, Action::BuildIosSigned), "", "{sha1}");
        assert_eq!(app.outcomes, vec![Outcome::Smoke(false)], "{sha1}");
        let Some(Surface::Message { title, text, .. }) = app.surfaces.last() else {
            panic!("a message")
        };
        assert_eq!(title, "Cannot start build");
        assert!(text.contains(why), "{text}");
        assert_eq!(app.lib.ios, chosen(sha1), "the choice is not replaced");
    }
}
