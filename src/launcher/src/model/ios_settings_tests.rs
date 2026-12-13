//! The iOS signing choice where it is kept and said: the library file (by fingerprint, and only
//! when there is a choice), Settings > iOS's status line in each state, and the build's arguments.
//! The invented keychain is `ios_tests`'.

use super::game::Game;
use super::ios_form::Form;
use super::ios_identity::parse;
use super::ios_signing::{IosSigning, Signing, status};
use super::ios_tests::{COMPANY, OLD, PERSONAL, answer, chosen};
use super::library::Library;
use super::{ios_build, library_json};
use crate::constants::words_ios as w;
use serde_json::{Value, json};

#[test]
fn the_choice_is_kept_by_fingerprint_and_only_when_there_is_one() {
    let mut lib = Library::new("library.json");
    let Value::Object(untouched) = library_json::to_json(&lib) else {
        panic!("an object")
    };
    assert!(
        !untouched.contains_key("iosSigning"),
        "nothing chosen: no key"
    );
    lib.ios = chosen(PERSONAL);
    lib.ios.hide(COMPANY);
    let Value::Object(written) = library_json::to_json(&lib) else {
        panic!("an object")
    };
    assert_eq!(
        written["iosSigning"],
        json!({"identity": PERSONAL, "hidden": [COMPANY]})
    );
    let mut read = Library::new("library.json");
    library_json::settings_from(&written, &mut read);
    assert_eq!(read.ios, lib.ios);
    assert!(
        !read.extra.contains_key("iosSigning"),
        "a known key, not kept twice"
    );
    // unsigned is `none`; fingerprints in lower case are the same identities; duplicates go
    let text = json!({"identity": "none", "hidden": [COMPANY.to_lowercase(), COMPANY, ""]});
    let unsigned = IosSigning::from_json(Some(&text));
    assert_eq!(
        (unsigned.signing.clone(), unsigned.hidden.clone()),
        (Signing::Unsigned, vec![COMPANY.to_string()])
    );
    assert_eq!(
        unsigned.to_json(),
        Some(json!({"identity": "none", "hidden": [COMPANY]}))
    );
    let lower = IosSigning::from_json(Some(&json!({"identity": PERSONAL.to_lowercase()})));
    assert_eq!(lower.signing, Signing::Identity(PERSONAL.into()));
    // marks alone are kept too; a mistyped value is nothing chosen
    let marks = IosSigning::from_json(Some(&json!({"hidden": [OLD]})));
    assert_eq!(
        (marks.signing.clone(), marks.to_json()),
        (Signing::Unset, Some(json!({"hidden": [OLD]})))
    );
    assert_eq!(
        IosSigning::from_json(Some(&json!("x"))),
        IosSigning::default()
    );
    assert_eq!(IosSigning::from_json(None).to_json(), None);
}

#[test]
fn the_status_line_says_only_what_is_known() {
    let e = parse(&answer());
    assert_eq!(
        status(&IosSigning::default(), &e),
        (w::STATUS_UNSET.to_string(), false)
    );
    let none = IosSigning::from_json(Some(&json!({"identity": "none"})));
    assert_eq!(status(&none, &e), (w::STATUS_UNSIGNED.to_string(), false));
    let (text, red) = status(&chosen(PERSONAL), &e);
    let name = "Apple Development: jo@bigcorp.example (AAAA111111)";
    let signed = format!(
        "iOS builds are signed as Jo Example (PERSONAL01) with “{name}”, which expires 2027-12-10."
    );
    assert_eq!((text, red), (signed, false));
    let (text, red) = status(&chosen(OLD), &e);
    let expired = "The chosen identity, Old Team (OLDTEAM003) “Old Cert”, expired on 2024-01-01.";
    assert_eq!(text, format!("{expired} {}", w::STOPS));
    assert!(red);
    // no identity that can sign: said, with how to make one; the choice's own line stays first
    let empty = parse(r#"{"format":1,"build":true,"reason":"","identities":[]}"#);
    assert_eq!(
        status(&IosSigning::default(), &empty),
        (w::STATUS_NONE.to_string(), false)
    );
    let (text, red) = status(&none, &empty);
    assert!(
        !red && text.starts_with(w::STATUS_UNSIGNED) && text.ends_with(w::STATUS_NONE),
        "{text}"
    );
    let (text, red) = status(&chosen(PERSONAL), &empty);
    assert!(
        red && text.contains("(4CDE…6352) is no longer in the keychain")
            && text.ends_with(w::STATUS_NONE)
    );
    let unread = parse(
        r#"{"format":1,"build":true,"reason":"security find-identity failed: x","identities":[]}"#,
    );
    assert!(
        status(&IosSigning::default(), &unread)
            .0
            .ends_with("(security find-identity failed: x)")
    );
    // nothing here claims what the launcher cannot know (a team's kind, what a profile allows)
    for word in ["free", "paid", "profile", "7 days"] {
        let all = [
            w::STATUS_UNSET,
            w::STATUS_UNSIGNED,
            w::STATUS_SIGNED,
            w::STATUS_NONE,
            w::SIGNING_TIP,
        ];
        assert!(all.iter().all(|s| !s.contains(word)), "{word}");
    }
}

#[test]
fn an_ios_build_goes_beside_the_native_one_and_names_its_signing_last() {
    // an absolute path has a drive on Windows
    let at = |path: &str| format!("{}{path}", if cfg!(windows) { "P:" } else { "" });
    let g = Game {
        output_name: "Kart".into(),
        source: at("/games/Kart.nsp"),
        build_dir: at("/games/nxrs/Kart"),
        ..Game::default()
    };
    assert_eq!(ios_build::ios_dir(&g), at("/games/nxrs-ios/Kart"));
    assert_eq!(ios_build::ipa(&g), at("/games/nxrs-ios/Kart/Kart.ipa"));
    assert_eq!(
        ios_build::build_log(&g),
        at("/games/nxrs-ios/Kart/Kart.build.log")
    );
    let args = ios_build::args(&g, ("", false), 4, PERSONAL, Form::App);
    let n = args.len();
    assert_eq!(args[n - 4..], ["--target", "ios", "--sign", PERSONAL]);
    assert!(
        args.iter()
            .any(|a| a.ends_with("nxrs-ios/Kart") || a.ends_with("nxrs-ios\\Kart")),
        "{args:?}"
    );
    assert!(args.contains(&"--shaders-from".to_string()) && args[0] == "build");
    let unsigned = ios_build::args(&g, ("", false), 4, "none", Form::Unset);
    assert_eq!(unsigned[unsigned.len() - 2..], ["--sign", "none"]);
    assert!(!unsigned.contains(&"--ios-layout".to_string()));
    assert_eq!(
        ios_build::ios_dir(&Game::default()),
        "",
        "no build folder: none"
    );
    // the game folder: the same build with --ios-layout folder before the signing
    let folder = ios_build::args(&g, ("", false), 4, PERSONAL, Form::Folder);
    let n = folder.len();
    let last = [
        "--target",
        "ios",
        "--ios-layout",
        "folder",
        "--sign",
        PERSONAL,
    ];
    assert_eq!(folder[n - 6..], last);
    assert_eq!(folder[..n - 6], args[..args.len() - 4]);
    let built = at("/games/nxrs-ios/Kart/Kart.nxrsgame");
    assert_eq!(ios_build::folder(&g), built);
    let json = at("/games/nxrs-ios/Kart/Kart.nxrsgame/game.json");
    assert_eq!(ios_build::game_json(&g), json);
    let on_drive = ios_build::on_drive(&ios_build::folder(&g), "/Volumes/DRIVE/nxrs");
    assert_eq!(on_drive, "/Volumes/DRIVE/nxrs/Kart.nxrsgame");
    let resign = ios_build::resign_args(&on_drive, PERSONAL);
    assert_eq!(resign[0], "ios-resign");
    assert_eq!(resign[2..], ["--sign", PERSONAL]);
}

#[test]
fn the_form_and_the_games_drive_are_kept_with_the_signing_choice() {
    let mut s = IosSigning::default();
    assert_eq!(
        s.to_json(),
        None,
        "nothing chosen: the library file as before"
    );
    (s.form, s.games_dir) = (Form::Folder, "/Volumes/DRIVE/nxrs".into());
    let saved = s.to_json().unwrap_or_default();
    assert_eq!(saved["form"], "folder");
    assert_eq!(saved["gamesDir"], "/Volumes/DRIVE/nxrs");
    assert_eq!(IosSigning::from_json(Some(&saved)), s);
    // a file from before these keys: the form is asked, nothing is copied
    let old = serde_json::json!({"identity": PERSONAL});
    let read = IosSigning::from_json(Some(&old));
    assert_eq!((read.form, read.games_dir.as_str()), (Form::Unset, ""));
}
