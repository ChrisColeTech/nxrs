//! The iOS signing choice: the engine's answer read, and what a build may use in every state
//! (`ios_settings_tests`: where the choice is kept and how it is said). The identities are
//! invented; two carry names that mislead on purpose (the personal team's certificate names a
//! company's e-mail address, the company's names the person).

use super::ios_identity::{IosEngine, parse, short};
use super::ios_signing::{IosSigning, Signing, Use, offered, resolve};
use crate::constants::words_ios as w;
use serde_json::{Value, json};

pub(super) const PERSONAL: &str = "4CDE02B822D3E4F21784C4F084FC608846EB6352";
pub(super) const COMPANY: &str = "282EBB12272D0EE08C286EB4BB50D0F74CEB65A0";
pub(super) const OLD: &str = "AB2A99407E20996457F116FBA33E5286581A3087";
const REVOKED: &str = "00112233445566778899AABBCCDDEEFF00112233";

fn row(
    sha1: &str,
    name: &str,
    team: (&str, &str),
    after: &str,
    state: (bool, bool, &str),
) -> Value {
    json!({"sha1": sha1, "name": name, "teamId": team.0, "teamName": team.1,
        "notBefore": "2023-01-01T00:00:00Z", "notAfter": after,
        "valid": state.0, "expired": state.1, "problem": state.2})
}

/// What `nxrs-build ios-identities` prints for a keychain with two valid identities, an expired
/// one and one the keychain refuses for another reason.
pub(super) fn answer() -> String {
    let personal = "Apple Development: jo@bigcorp.example (AAAA111111)";
    let company = "Apple Development: Jo Example (BBBB222222)";
    let (ok, late) = ("2027-12-10T12:00:00Z", "2024-01-01T12:00:00Z");
    let rows = [
        row(
            COMPANY,
            company,
            ("COMPANY002", "Big Corp, Inc."),
            ok,
            (true, false, ""),
        ),
        row(
            PERSONAL,
            personal,
            ("PERSONAL01", "Jo Example"),
            ok,
            (true, false, ""),
        ),
        row(
            OLD,
            "Old Cert",
            ("OLDTEAM003", "Old Team"),
            late,
            (false, true, "CSSMERR_TP_CERT_EXPIRED"),
        ),
        row(
            REVOKED,
            "Revoked",
            ("OLDTEAM003", "Old Team"),
            ok,
            (false, false, "CSSMERR_TP_CERT_REVOKED"),
        ),
    ];
    json!({"format": 1, "build": true, "reason": "", "identities": rows}).to_string()
}

pub(super) fn chosen(sha1: &str) -> IosSigning {
    IosSigning {
        signing: Signing::Identity(sha1.into()),
        ..IosSigning::default()
    }
}

#[test]
fn the_answer_is_read_and_each_identity_leads_with_its_team() {
    let e = parse(&answer());
    assert!(e.build && e.reason.is_empty());
    assert_eq!(e.identities.len(), 4);
    let personal = e.find(PERSONAL).unwrap();
    // the certificate named after a company's address is the person's own team, and says so first
    assert_eq!(personal.team(), "Jo Example (PERSONAL01)");
    assert_eq!(
        personal.label(),
        "Jo Example (PERSONAL01) — Apple Development: jo@bigcorp.example (AAAA111111) — expires 2027-12-10"
    );
    let company = e.find(&COMPANY.to_lowercase()).unwrap();
    assert!(
        company
            .label()
            .starts_with("Big Corp, Inc. (COMPANY002) — Apple Development: Jo Example")
    );
    assert!(
        e.find(OLD)
            .unwrap()
            .label()
            .ends_with("— expired 2024-01-01")
    );
    assert!(
        e.find(REVOKED)
            .unwrap()
            .label()
            .ends_with("— not valid for signing")
    );
    assert!(
        personal.usable() && !e.find(OLD).unwrap().usable() && !e.find(REVOKED).unwrap().usable()
    );
    assert_eq!(short(PERSONAL), "4CDE…6352");
    // a certificate without a team is shown by its name
    let bare = parse(
        r#"{"format":1,"build":true,"identities":[{"sha1":"ab","name":"Mine","valid":true}]}"#,
    );
    assert_eq!(
        (bare.identities[0].team(), bare.identities[0].sha1.as_str()),
        ("Mine".to_string(), "AB")
    );
}

#[test]
fn anything_but_the_document_is_an_engine_without_ios() {
    let none = IosEngine::default();
    assert!(!none.build);
    // clap's refusal of an unknown subcommand, nothing, other JSON, a layout newer than this reads
    let refusal = "error: unrecognized subcommand 'ios-identities'\n\nUsage: nxrs-build <COMMAND>";
    for text in [
        refusal,
        "",
        "[]",
        "{\"build\": true}",
        r#"{"format": 2, "build": true}"#,
    ] {
        assert_eq!(parse(text), none, "{text}");
    }
    // the engine of today: the verb, but no --target ios
    let today = parse(
        r#"{"format":1,"build":false,"reason":"this nxrs-build has no --target ios","identities":[]}"#,
    );
    assert!(!today.build && today.reason.contains("--target ios"));
}

#[test]
fn a_build_uses_exactly_the_choice_or_stops() {
    let e = parse(&answer());
    let unset = IosSigning::default();
    assert_eq!(resolve(&unset, &e), Use::Ask);
    assert_eq!(
        resolve(&unset, &e).sign_arg(),
        None,
        "never the first in the list"
    );
    let none = IosSigning::from_json(Some(&json!({"identity": "none"})));
    assert_eq!(resolve(&none, &e).sign_arg().as_deref(), Some("none"));
    let personal = chosen(PERSONAL);
    assert_eq!(resolve(&personal, &e).sign_arg().as_deref(), Some(PERSONAL));
    // expired, refused, gone: no --sign value at all, never another identity
    let gone = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF";
    for (sha1, stopped) in [
        (OLD, "expired on 2024-01-01"),
        (REVOKED, "CSSMERR_TP_CERT_REVOKED"),
        (gone, "no longer in the keychain"),
    ] {
        let s = chosen(sha1);
        let used = resolve(&s, &e);
        assert_eq!(used.sign_arg(), None, "{sha1}");
        let (text, red) = used.sentence();
        assert!(
            red && text.contains(stopped) && text.ends_with(w::STOPS),
            "{text}"
        );
    }
    assert!(matches!(resolve(&chosen(gone), &e), Use::Gone(_)));
    // only what can sign now is offered, in the keychain's order
    let list: Vec<&str> = offered(&unset, &e)
        .iter()
        .map(|i| i.sha1.as_str())
        .collect();
    assert_eq!(list, [COMPANY, PERSONAL]);
}

#[test]
fn never_use_hides_an_identity_and_unchooses_it() {
    let e = parse(&answer());
    let mut s = chosen(COMPANY);
    s.hide(&COMPANY.to_lowercase());
    s.hide(COMPANY);
    assert_eq!(
        (s.signing.clone(), s.hidden.clone()),
        (Signing::Unset, vec![COMPANY.to_string()])
    );
    let list: Vec<&str> = offered(&s, &e).iter().map(|i| i.sha1.as_str()).collect();
    assert_eq!(list, [PERSONAL], "not offered");
    // hiding another leaves the choice; a file that names a hidden identity as the choice asks
    let mut p = chosen(PERSONAL);
    p.hide(COMPANY);
    assert_eq!(p.signing, Signing::Identity(PERSONAL.into()));
    let odd = IosSigning::from_json(Some(&json!({"identity": COMPANY, "hidden": [COMPANY]})));
    assert_eq!(resolve(&odd, &e), Use::Ask);
    s.show(COMPANY);
    assert!(s.hidden.is_empty() && offered(&s, &e).len() == 2);
    assert_eq!(
        s.signing,
        Signing::Unset,
        "using it again does not choose it"
    );
}
