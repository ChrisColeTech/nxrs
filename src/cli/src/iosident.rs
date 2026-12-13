//! `nxrs-build ios-identities` (docs/LAUNCHER_CONTRACT.md "iOS builds"): the code-signing identities of this Mac's
//! keychains as one JSON document, for the launcher's Settings > iOS, and whether this nxrs-build builds for iOS.
//!
//! Read-only: `security find-identity -p codesigning` lists the identities (a certificate with its private key) and
//! which of them are valid now; `security find-certificate -a -Z -p` gives every certificate with its SHA-1, and the
//! identity's team (the subject's OU and O), common name and dates are read from the certificate itself. No private
//! key is used, nothing is signed, nothing is written and neither command asks for anything. An identity is named
//! by its SHA-1 everywhere: two certificates can carry names that mislead about whose team they belong to.
//!
//! Elsewhere than macOS the answer is an empty list with the reason.

use serde_json::{json, Value};
use std::collections::HashMap;

/// The document's layout number.
pub const FORMAT: u64 = 1;
/// `build --target`'s value for a device build: the launcher shows its iOS entries when the answer's `build` is true.
pub const TARGET_IOS: &str = "ios";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// the certificate's SHA-1, 40 upper-case hex digits: what `--sign` takes
    pub sha1: String,
    /// the certificate's common name (as `security` lists it when the certificate could not be read)
    pub name: String,
    /// the subject's OU and O: the team's id and name
    pub team_id: String,
    pub team_name: String,
    /// `YYYY-MM-DDTHH:MM:SSZ`; empty when the certificate could not be read
    pub not_before: String,
    pub not_after: String,
    /// `security` lists it among the valid identities
    pub valid: bool,
    /// what `security` put in brackets after one it refuses (`CSSMERR_TP_CERT_EXPIRED`)
    pub problem: String,
}

/// One identity line of `security find-identity`: `  1) <40 hex> "<name>"` and, after one it refuses,
/// ` (<problem>)`. (SHA-1, name, problem).
fn identity_line(line: &str) -> Option<(String, String, String)> {
    let (number, rest) = line.trim().split_once(") ")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (sha1, rest) = rest.split_once(' ')?;
    if sha1.len() != 40 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rest = rest.trim().strip_prefix('"')?;
    let (name, after) = rest.rsplit_once('"')?;
    let problem = after.trim().trim_start_matches('(').trim_end_matches(')');
    Some((
        sha1.to_ascii_uppercase(),
        name.to_string(),
        problem.to_string(),
    ))
}

/// `security find-identity -p codesigning`: every identity under "Matching identities", valid when it is also under
/// "Valid identities only". In the order listed; only `sha1`, `name`, `valid` and `problem` are set.
pub fn parse_identities(text: &str) -> Vec<Identity> {
    let mut out: Vec<Identity> = Vec::new();
    let mut valid_part = false;
    for line in text.lines() {
        if line.contains("Valid identities only") {
            valid_part = true;
        }
        let Some((sha1, name, problem)) = identity_line(line) else {
            continue;
        };
        match out.iter_mut().find(|i| i.sha1 == sha1) {
            Some(known) => known.valid |= valid_part,
            None => out.push(Identity {
                sha1,
                name,
                problem,
                valid: valid_part,
                ..Identity::default()
            }),
        }
    }
    out
}

fn base64(text: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// `security find-certificate -a -Z -p`: each certificate's DER by its `SHA-1 hash:` line.
pub fn parse_certificates(text: &str) -> HashMap<String, Vec<u8>> {
    let mut out = HashMap::new();
    let (mut sha1, mut pem, mut inside) = (String::new(), String::new(), false);
    for line in text.lines() {
        let line = line.trim();
        if let Some(hash) = line.strip_prefix("SHA-1 hash:") {
            sha1 = hash.trim().to_ascii_uppercase();
        } else if line.starts_with("-----BEGIN CERTIFICATE") {
            (inside, pem) = (true, String::new());
        } else if line.starts_with("-----END CERTIFICATE") {
            if !sha1.is_empty() {
                out.insert(std::mem::take(&mut sha1), base64(&pem));
            }
            inside = false;
        } else if inside {
            pem.push_str(line);
        }
    }
    out
}

/// One DER element: (tag, contents, what follows it). None when the bytes are not one.
fn element(d: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, &first) = (d.first()?, d.get(1)?);
    let (len, head) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 4 {
            return None;
        }
        let len = d
            .get(2..2 + n)?
            .iter()
            .fold(0usize, |a, b| (a << 8) | usize::from(*b));
        (len, 2 + n)
    };
    let end = head.checked_add(len)?;
    Some((tag, d.get(head..end)?, d.get(end..)?))
}

/// A DER string's text: BMPString is UTF-16, the others are read as UTF-8 (ASCII in practice).
fn text_of(tag: u8, v: &[u8]) -> String {
    if tag == 0x1e {
        let units: Vec<u16> = v
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(v).into_owned()
    }
}

/// UTCTime (`YYMMDDHHMMSSZ`, 1950-2049) or GeneralizedTime (`YYYYMMDDHHMMSSZ`) as `YYYY-MM-DDTHH:MM:SSZ`.
fn time_of(tag: u8, v: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(v).ok()?.strip_suffix('Z')?;
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (year, rest) = match (tag, s.len()) {
        (0x17, 12) => {
            let yy: u32 = s[..2].parse().ok()?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, &s[2..])
        }
        (0x18, 14) => (s[..4].parse().ok()?, &s[4..]),
        _ => return None,
    };
    Some(format!(
        "{year:04}-{}-{}T{}:{}:{}Z",
        &rest[..2],
        &rest[2..4],
        &rest[4..6],
        &rest[6..8],
        &rest[8..10]
    ))
}

/// What a certificate says of itself: the subject's CN, O and OU, and its validity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subject {
    pub name: String,
    pub team_name: String,
    pub team_id: String,
    pub not_before: String,
    pub not_after: String,
}

/// Reads an X.509 certificate's validity and subject (RFC 5280: Certificate > tbsCertificate > [0] version, serial,
/// signature, issuer, validity, subject). None when the bytes are not a certificate.
pub fn subject_of(der: &[u8]) -> Option<Subject> {
    let (_, certificate, _) = element(der)?;
    let (_, mut tbs, _) = element(certificate)?;
    let (tag, _, after) = element(tbs)?;
    if tag == 0xa0 {
        tbs = after;
    }
    let (_, _, tbs) = element(tbs)?; // serial
    let (_, _, tbs) = element(tbs)?; // signature algorithm
    let (_, _, tbs) = element(tbs)?; // issuer
    let (_, validity, tbs) = element(tbs)?;
    let (from_tag, from, validity) = element(validity)?;
    let (to_tag, to, _) = element(validity)?;
    let mut s = Subject {
        not_before: time_of(from_tag, from)?,
        not_after: time_of(to_tag, to)?,
        ..Subject::default()
    };
    let (_, mut names, _) = element(tbs)?;
    while let Some((_, mut set, rest)) = element(names) {
        names = rest;
        while let Some((_, pair, more)) = element(set) {
            set = more;
            let Some((0x06, oid, value)) = element(pair) else {
                continue;
            };
            let Some((tag, v, _)) = element(value) else {
                continue;
            };
            // 2.5.4.3 commonName, 2.5.4.10 organizationName, 2.5.4.11 organizationalUnitName
            match oid {
                [0x55, 0x04, 0x03] => s.name = text_of(tag, v),
                [0x55, 0x04, 0x0a] => s.team_name = text_of(tag, v),
                [0x55, 0x04, 0x0b] => s.team_id = text_of(tag, v),
                _ => {}
            }
        }
    }
    Some(s)
}

/// The identities `find_identity` lists, each completed from its certificate in `find_certificate`.
pub fn identities(find_identity: &str, find_certificate: &str) -> Vec<Identity> {
    let certificates = parse_certificates(find_certificate);
    let mut list = parse_identities(find_identity);
    for i in &mut list {
        if let Some(s) = certificates.get(&i.sha1).and_then(|der| subject_of(der)) {
            if !s.name.is_empty() {
                i.name = s.name;
            }
            (i.team_id, i.team_name, i.not_before, i.not_after) =
                (s.team_id, s.team_name, s.not_before, s.not_after);
        }
    }
    list
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ` (the civil-from-days rule of the proleptic Gregorian calendar).
pub fn utc(seconds: u64) -> String {
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The values `build --target` takes in `cmd` (nxrs-build's own definition).
pub fn build_targets(cmd: &clap::Command) -> Vec<String> {
    cmd.get_subcommands()
        .find(|c| c.get_name() == "build")
        .and_then(|b| b.get_arguments().find(|a| a.get_id() == "target"))
        .map(|a| {
            a.get_possible_values()
                .iter()
                .map(|v| v.get_name().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The document: `listed` is the keychain's identities or why they could not be read, `targets` what
/// `build --target` takes, `mac` whether this is a Mac, `now` the time as `utc` writes it.
pub fn document(
    listed: Result<Vec<Identity>, String>,
    targets: &[String],
    mac: bool,
    now: &str,
) -> Value {
    let build = mac && targets.iter().any(|t| t == TARGET_IOS);
    let (list, failure) = match listed {
        Ok(list) => (list, String::new()),
        Err(why) => (Vec::new(), why),
    };
    let reason = if !failure.is_empty() {
        failure
    } else if !build {
        "this nxrs-build has no --target ios".to_string()
    } else {
        String::new()
    };
    let rows: Vec<Value> = list
        .iter()
        .map(|i| {
            let expired = !i.not_after.is_empty() && i.not_after.as_str() < now;
            json!({"sha1": i.sha1, "name": i.name, "teamId": i.team_id, "teamName": i.team_name,
                "notBefore": i.not_before, "notAfter": i.not_after, "valid": i.valid, "expired": expired,
                "problem": i.problem})
        })
        .collect();
    json!({"format": FORMAT, "build": build, "reason": reason, "identities": rows})
}

/// `security <args>`: its output, or why it could not be had.
#[cfg(target_os = "macos")]
fn security(args: &[&str]) -> Result<String, String> {
    let run = std::process::Command::new("/usr/bin/security")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("security {} did not start: {e}", args[0]))?;
    if !run.status.success() {
        let said = String::from_utf8_lossy(&run.stderr).trim().to_string();
        return Err(format!("security {} failed: {said}", args[0]));
    }
    Ok(String::from_utf8_lossy(&run.stdout).into_owned())
}

/// (also what `build --target ios --sign <sha1>` looks its identity up in, `ios::sign_app`)
#[cfg(target_os = "macos")]
pub fn keychain() -> Result<Vec<Identity>, String> {
    let listed = security(&["find-identity", "-p", "codesigning"])?;
    let certificates = security(&["find-certificate", "-a", "-Z", "-p"])?;
    Ok(identities(&listed, &certificates))
}

#[cfg(not(target_os = "macos"))]
pub fn keychain() -> Result<Vec<Identity>, String> {
    Err("iOS apps are built and signed on a Mac".to_string())
}

/// `ios-identities`: prints the document; exit 0 (an answer was given, even an empty one).
pub fn command(cmd: &clap::Command) -> i32 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let doc = document(
        keychain(),
        &build_targets(cmd),
        cfg!(target_os = "macos"),
        &utc(now),
    );
    crate::out::line(&serde_json::to_string_pretty(&doc).unwrap_or_else(|_| doc.to_string()));
    0
}

#[cfg(test)]
#[path = "iosident_tests.rs"]
mod tests;
