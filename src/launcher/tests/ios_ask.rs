//! The first iOS build (IOS-SIGN-UX): with nothing chosen it asks which identity, or unsigned,
//! remembers the answer by fingerprint and never takes the first identity itself; it asks only
//! about identities that can sign and are not marked Never use; with none, unsigned is the only
//! choice; identities its buttons could not tell apart are chosen in Settings.

mod common;

use common::ios::*;
use common::*;
use nxrs_launcher::constants::words_ios as w;
use nxrs_launcher::flows::{Action, App, Outcome};
use nxrs_launcher::model::ios_identity::parse;
use nxrs_launcher::model::ios_signing::{IosSigning, Signing};

#[test]
fn nothing_chosen_asks_remembers_and_never_takes_the_first() {
    let (_t, dir) = tmp();
    let mut app = app(&dir, engine(), IosSigning::default());
    // asked directly, the build refuses: nothing is taken from the list
    assert_eq!(built(&mut app, Action::BuildIosSigned), "");
    assert_eq!(app.outcomes, vec![Outcome::Smoke(false)]);
    app.outcomes.clear();
    app.dispatch(Action::BuildIos);
    let (heading, text, options) = asked(&app);
    assert_eq!(heading, w::ASK_HEADING);
    assert!(text.contains(&format!("{COMPANY_TEAM} — {COMPANY_NAME}")));
    assert!(text.contains(&format!("{PERSONAL_TEAM} — {PERSONAL_NAME}")));
    assert!(!text.contains("Old Team"), "an expired one is not offered");
    assert_eq!(
        options,
        [
            (COMPANY_TEAM.to_string(), Action::IosSign(COMPANY.into())),
            (PERSONAL_TEAM.to_string(), Action::IosSign(PERSONAL.into())),
            (w::DONT_SIGN.to_string(), Action::IosSign("none".into())),
        ]
    );
    assert!(app.outcomes.is_empty() && app.lib.ios == IosSigning::default());
    // an answer that is not one of the offered identities is no answer
    for odd in [OLD, GONE, ""] {
        assert_eq!(built(&mut app, Action::IosSign(odd.into())), "", "{odd}");
        assert_eq!(app.lib.ios.signing, Signing::Unset);
    }
    // the second identity answered: saved by its fingerprint, then built with it
    let said = built(&mut app, Action::IosSign(PERSONAL.into()));
    assert_eq!(said, format!("--sign {PERSONAL}"));
    assert_eq!(
        library(&app.lib.path)["iosSigning"]["identity"],
        PERSONAL,
        "remembered"
    );
    assert!(
        !read(&app.lib.path).contains("Jo Example"),
        "by fingerprint only"
    );
    app.dispatch(Action::BuildIos);
    assert_eq!(asked(&app).0, "Build Kart for iOS?", "it asks once");
}

#[test]
fn the_question_offers_only_what_can_be_told_apart() {
    let (_t, dir) = tmp();
    let labels = |app: &App| -> Vec<String> { asked(app).2.into_iter().map(|o| o.0).collect() };
    // the company's identity marked Never use: it is not asked about
    let mut hidden = IosSigning::default();
    hidden.hide(COMPANY);
    let mut one = app(&dir, engine(), hidden.clone());
    one.dispatch(Action::BuildIos);
    assert_eq!(labels(&one), [PERSONAL_TEAM, w::DONT_SIGN]);
    assert!(!asked(&one).1.contains("Big Corp"));
    // no identity at all: unsigned is the only choice, and the text says how to make one
    let mut zero = app(&dir, parse(&document(true, &[])), IosSigning::default());
    zero.dispatch(Action::BuildIos);
    assert_eq!(labels(&zero), [w::DONT_SIGN]);
    assert!(asked(&zero).1.contains(w::STATUS_NONE));
    assert_eq!(
        built(&mut zero, Action::IosSign("none".into())),
        "--sign none"
    );
    assert_eq!(zero.lib.ios.signing, Signing::Unsigned);
    // every identity hidden: the same single choice, said as it is
    hidden.hide(PERSONAL);
    let mut all = app(&dir, engine(), hidden);
    all.dispatch(Action::BuildIos);
    assert_eq!(labels(&all), [w::DONT_SIGN]);
    assert!(asked(&all).1.contains(w::ALL_HIDDEN));
    // two certificates of one team: their buttons would read the same, so Settings chooses
    let mut twins = rows();
    let team = ("PERSONAL01", "Jo Example");
    twins[0] = row(COMPANY, "Apple Distribution: Jo Example", team, false);
    let mut two = app(&dir, parse(&document(true, &twins)), IosSigning::default());
    two.dispatch(Action::BuildIos);
    assert_eq!(labels(&two), [w::IN_SETTINGS, w::DONT_SIGN]);
    assert!(asked(&two).1.contains(w::ASK_MANY));
    // three that can sign: more buttons than fit, so Settings again
    let mut three = rows();
    three[2] = row(OLD, "Third", ("THIRDTEAM3", "Third Team"), false);
    let mut many = app(&dir, parse(&document(true, &three)), IosSigning::default());
    many.dispatch(Action::BuildIos);
    assert_eq!(labels(&many), [w::IN_SETTINGS, w::DONT_SIGN]);
}
