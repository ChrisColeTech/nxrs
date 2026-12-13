//! `ios-identities` over invented data: `security`'s text as it prints it, and three certificates made for the test
//! with OpenSSL (`iosident_certs.txt`, in `security find-certificate -a -Z -p`'s layout). The teams are invented.
//! Two of the names mislead on purpose, as real ones do: the personal team's certificate carries a company e-mail
//! address in its common name, and the company's carries the person's name.

use super::*;

const CERTS: &str = include_str!("iosident_certs.txt");
const PERSONAL: &str = "4CDE02B822D3E4F21784C4F084FC608846EB6352";
const COMPANY: &str = "282EBB12272D0EE08C286EB4BB50D0F74CEB65A0";
const OLD: &str = "AB2A99407E20996457F116FBA33E5286581A3087";

/// What `security find-identity -p codesigning` prints for the three: the old one refused, two valid.
fn listed() -> String {
    format!(
        "\nPolicy: Code Signing\n  Matching identities\n  \
         1) {COMPANY} \"Apple Development: Jo Example (BBBB222222)\"\n  \
         2) {PERSONAL} \"Apple Development: jo@bigcorp.example (AAAA111111)\"\n  \
         3) {OLD} \"Apple Development: Old Cert (CCCC333333)\" (CSSMERR_TP_CERT_EXPIRED)\n     \
         3 identities found\n\n  Valid identities only\n  \
         1) {COMPANY} \"Apple Development: Jo Example (BBBB222222)\"\n  \
         2) {PERSONAL} \"Apple Development: jo@bigcorp.example (AAAA111111)\"\n     \
         2 valid identities found\n"
    )
}

const NONE: &str = "\nPolicy: Code Signing\n  Matching identities\n     0 identities found\n\n  \
                    Valid identities only\n     0 valid identities found\n";

#[test]
fn the_listing_gives_each_identity_once_with_whether_it_is_valid_and_why_not() {
    let l = parse_identities(&listed());
    let seen: Vec<(&str, bool, &str)> = l
        .iter()
        .map(|i| (i.sha1.as_str(), i.valid, i.problem.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            (COMPANY, true, ""),
            (PERSONAL, true, ""),
            (OLD, false, "CSSMERR_TP_CERT_EXPIRED")
        ],
        "in the order listed"
    );
    assert_eq!(
        l[1].name,
        "Apple Development: jo@bigcorp.example (AAAA111111)"
    );
    assert!(parse_identities(NONE).is_empty());
    // lines that are not an identity: a count, a short hash, a name with a quote inside is kept whole
    assert!(parse_identities("  1) ABCD \"short\"\n     2 valid identities found\n").is_empty());
    let quoted = format!("  1) {OLD} \"A \"quoted\" name\"\n");
    assert_eq!(parse_identities(&quoted)[0].name, "A \"quoted\" name");
    // lower-case hex is the same identity
    let lower = format!("  Matching identities\n  1) {} \"n\"\n", OLD.to_lowercase());
    assert_eq!(parse_identities(&lower)[0].sha1, OLD);
}

#[test]
fn the_team_comes_from_the_certificate_never_from_the_name() {
    let l = identities(&listed(), CERTS);
    let by = |sha1: &str| l.iter().find(|i| i.sha1 == sha1).unwrap().clone();
    // the certificate whose name holds a company's e-mail address is the person's own team
    let personal = by(PERSONAL);
    assert_eq!(
        (personal.team_id.as_str(), personal.team_name.as_str()),
        ("PERSONAL01", "Jo Example")
    );
    assert_eq!(
        personal.name,
        "Apple Development: jo@bigcorp.example (AAAA111111)"
    );
    assert_eq!(
        (personal.not_before.as_str(), personal.not_after.as_str()),
        ("2026-01-01T00:00:00Z", "2027-12-10T12:00:00Z")
    );
    // and the one that carries the person's name is the company's
    let company = by(COMPANY);
    assert_eq!(
        (company.team_id.as_str(), company.team_name.as_str()),
        ("COMPANY002", "Big Corp, Inc.")
    );
    assert_eq!(company.name, "Apple Development: Jo Example (BBBB222222)");
    assert_eq!(company.not_before, "2026-01-02T03:04:05Z");
    let old = by(OLD);
    assert_eq!(
        (old.team_id.as_str(), old.not_after.as_str(), old.valid),
        ("OLDTEAM003", "2024-01-01T00:00:00Z", false)
    );
}

#[test]
fn an_identity_without_a_readable_certificate_keeps_its_listed_name() {
    let l = identities(
        &listed(),
        "SHA-1 hash: 00\n-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
    );
    assert_eq!(l.len(), 3);
    assert_eq!(l[0].name, "Apple Development: Jo Example (BBBB222222)");
    assert!(l[0].team_id.is_empty() && l[0].not_after.is_empty() && l[0].valid);
    // bytes that are not a certificate, and one cut short, are no subject (never a panic)
    assert_eq!(subject_of(&[0x30, 0x03, 0x02, 0x01, 0x01]), None);
    let der = parse_certificates(CERTS).remove(PERSONAL).unwrap();
    assert!(subject_of(&der).is_some());
    for cut in 0..der.len() {
        let _ = subject_of(&der[..cut]);
    }
}

#[test]
fn certificate_times_are_read_in_both_forms() {
    assert_eq!(
        time_of(0x17, b"271210120000Z").as_deref(),
        Some("2027-12-10T12:00:00Z")
    );
    assert_eq!(
        time_of(0x17, b"991231235959Z").as_deref(),
        Some("1999-12-31T23:59:59Z")
    );
    assert_eq!(
        time_of(0x18, b"20500101000000Z").as_deref(),
        Some("2050-01-01T00:00:00Z")
    );
    assert_eq!(time_of(0x17, b"2712101200Z"), None);
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(utc(1_796_947_199), "2026-12-10T23:59:59Z");
}

fn command_with(targets: &'static [&'static str]) -> clap::Command {
    let target = clap::Arg::new("target")
        .long("target")
        .value_parser(targets.to_vec());
    clap::Command::new("nxrs-build").subcommand(clap::Command::new("build").arg(target))
}

#[test]
fn the_document_lists_them_and_says_whether_this_engine_builds_for_ios() {
    let now = "2026-12-11T00:00:00Z";
    // an engine whose build takes only `web`: the identities are listed, `build` is false with the reason
    let web_only = build_targets(&command_with(&["web"]));
    assert_eq!(web_only, ["web"]);
    let d = document(Ok(identities(&listed(), CERTS)), &web_only, true, now);
    assert_eq!(
        (d["format"].as_u64(), d["build"].as_bool()),
        (Some(1), Some(false))
    );
    assert_eq!(d["reason"], "this nxrs-build has no --target ios");
    let rows = d["identities"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    let personal = rows.iter().find(|r| r["sha1"] == PERSONAL).unwrap();
    assert_eq!(
        *personal,
        serde_json::json!({"sha1": PERSONAL, "name": "Apple Development: jo@bigcorp.example (AAAA111111)",
            "teamId": "PERSONAL01", "teamName": "Jo Example", "notBefore": "2026-01-01T00:00:00Z",
            "notAfter": "2027-12-10T12:00:00Z", "valid": true, "expired": false, "problem": ""})
    );
    let old = rows.iter().find(|r| r["sha1"] == OLD).unwrap();
    assert_eq!(
        (old["valid"].as_bool(), old["expired"].as_bool()),
        (Some(false), Some(true))
    );
    assert_eq!(old["problem"], "CSSMERR_TP_CERT_EXPIRED");
    // once `build --target` takes `ios`, on a Mac: `build` is true and there is nothing to explain
    let ios = build_targets(&command_with(&["web", "ios", "ios-sim"]));
    let d = document(Ok(Vec::new()), &ios, true, now);
    assert_eq!(
        (d["build"].as_bool(), d["reason"].as_str()),
        (Some(true), Some(""))
    );
    assert!(d["identities"].as_array().unwrap().is_empty());
    // the same engine elsewhere, or a keychain that could not be listed: no build, the reason, an empty list
    let d = document(
        Err("iOS apps are built and signed on a Mac".into()),
        &ios,
        false,
        now,
    );
    assert_eq!(
        (d["build"].as_bool(), d["reason"].as_str()),
        (Some(false), Some("iOS apps are built and signed on a Mac"))
    );
    assert!(d["identities"].as_array().unwrap().is_empty());
    // a command without a build or a --target has no targets
    assert!(build_targets(&clap::Command::new("x")).is_empty());
}
