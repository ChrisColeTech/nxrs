//! Fixtures of the iOS tests: an invented keychain as `nxrs-build ios-identities` answers it, a game
//! whose iOS folder is inside the test's own folder, and a launcher state whose engine builds for
//! iOS. Two of the names mislead on purpose: the personal team's certificate carries a company's
//! e-mail address, the company's carries the person's name.

use super::{app_with, read, settle, write};
use nxrs_launcher::flows::surface::Surface;
use nxrs_launcher::flows::{Action, App};
use nxrs_launcher::model::game::Game;
use nxrs_launcher::model::ios_form::Form;
use nxrs_launcher::model::ios_identity::{IosEngine, parse};
use nxrs_launcher::model::ios_signing::{IosSigning, Signing};
use serde_json::{Value, json};

pub const PERSONAL: &str = "4CDE02B822D3E4F21784C4F084FC608846EB6352";
pub const COMPANY: &str = "282EBB12272D0EE08C286EB4BB50D0F74CEB65A0";
pub const OLD: &str = "AB2A99407E20996457F116FBA33E5286581A3087";
/// a fingerprint no keychain here has
pub const GONE: &str = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
pub const PERSONAL_TEAM: &str = "Jo Example (PERSONAL01)";
pub const COMPANY_TEAM: &str = "Big Corp, Inc. (COMPANY002)";
pub const PERSONAL_NAME: &str = "Apple Development: jo@bigcorp.example (AAAA111111)";
pub const COMPANY_NAME: &str = "Apple Development: Jo Example (BBBB222222)";

pub fn row(sha1: &str, name: &str, team: (&str, &str), expired: bool) -> Value {
    let after = if expired {
        "2024-01-01T12:00:00Z"
    } else {
        "2027-12-10T12:00:00Z"
    };
    let problem = if expired {
        "CSSMERR_TP_CERT_EXPIRED"
    } else {
        ""
    };
    json!({"sha1": sha1, "name": name, "teamId": team.0, "teamName": team.1,
        "notBefore": "2023-01-01T00:00:00Z", "notAfter": after,
        "valid": !expired, "expired": expired, "problem": problem})
}

/// The engine's document over `rows`; `build`: it builds for iOS.
pub fn document(build: bool, rows: &[Value]) -> String {
    let reason = if build {
        ""
    } else {
        "this nxrs-build has no --target ios"
    };
    json!({"format": 1, "build": build, "reason": reason, "identities": rows}).to_string()
}

/// The company's identity, the personal one, and one that expired: in the keychain's order.
pub fn rows() -> Vec<Value> {
    vec![
        row(
            COMPANY,
            COMPANY_NAME,
            ("COMPANY002", "Big Corp, Inc."),
            false,
        ),
        row(PERSONAL, PERSONAL_NAME, ("PERSONAL01", "Jo Example"), false),
        row(OLD, "Old Cert", ("OLDTEAM003", "Old Team"), true),
    ]
}

/// An engine that builds for iOS on a Mac with those three identities.
pub fn engine() -> IosEngine {
    parse(&document(true, &rows()))
}

/// The app form is chosen in both (the `.ipa`'s tests); `ios_folder`'s tests choose the folder.
pub fn chosen(sha1: &str) -> IosSigning {
    IosSigning {
        signing: Signing::Identity(sha1.into()),
        form: Form::App,
        ..IosSigning::default()
    }
}

/// No signing choice yet (the first iOS build asks), the app form chosen.
pub fn unset() -> IosSigning {
    IosSigning {
        form: Form::App,
        ..IosSigning::default()
    }
}

pub fn unsigned() -> IosSigning {
    IosSigning {
        signing: Signing::Unsigned,
        form: Form::App,
        ..IosSigning::default()
    }
}

/// A built game "Kart" in `<dir>/nxrs/Kart`, so its iOS folder is `<dir>/nxrs-ios/Kart`.
pub fn game(dir: &str) -> Game {
    let g = Game {
        id: "g".into(),
        title: "Kart".into(),
        output_name: "Kart".into(),
        build_dir: format!("{dir}/nxrs/Kart"),
        engine: "nxrs".into(),
        source: format!("{dir}/Kart.nsp"),
        built_source: format!("{dir}/Kart.nsp"),
        ..Game::default()
    };
    std::fs::create_dir_all(g.data_dir()).unwrap();
    write(&g.executable(), b"fixture");
    write(&g.code_module(), b"fixture");
    write(&g.source, b"PFS0");
    g
}

/// The open Choices box: its heading, its text, each option's (label, action).
pub fn asked(app: &App) -> (String, String, Vec<(String, Action)>) {
    match app.surfaces.last() {
        Some(Surface::Choices { ask, options }) => {
            let options = options.iter().map(|o| (o.label.clone(), o.action.clone()));
            (ask.heading.clone(), ask.text.clone(), options.collect())
        }
        other => panic!("a Choices box is open: {other:?}"),
    }
}

/// Runs the build `action` starts to its end; the `.ipa`'s text (empty: none was made).
pub fn built(app: &mut App, action: Action) -> String {
    app.surfaces.clear();
    app.dispatch(action);
    settle(app);
    let g = app.lib.find("g").unwrap().clone();
    read(&nxrs_launcher::model::ios_build::ipa(&g))
}

/// A launcher over that game whose engine (the fake one) answered `engine`, with `signing` saved.
pub fn app(dir: &str, engine: IosEngine, signing: IosSigning) -> App {
    let mut app = app_with(dir, vec![game(dir)]);
    app.tools.ios = engine;
    app.lib.ios = signing;
    app
}
