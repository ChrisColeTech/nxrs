//! `nxrs-build ios-identities`' answer (launcher contract v2, "iOS builds"): whether this engine
//! builds for iOS, and the keychain's code-signing identities. An identity is known by its
//! certificate's SHA-1 and shown by its team first: a certificate's name can mislead about whose it is.

use super::fill::fill;
use super::json_fields::{bool_of, str_of};
use crate::constants::{ios as c, words_ios as w};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    /// the certificate's SHA-1, 40 upper-case hex digits
    pub sha1: String,
    /// the certificate's common name
    pub name: String,
    /// the certificate's OU and O
    pub team_id: String,
    pub team_name: String,
    /// `YYYY-MM-DDTHH:MM:SSZ`
    pub not_after: String,
    /// the keychain lists it as valid for signing now
    pub valid: bool,
    pub expired: bool,
    /// the keychain's reason for one it refuses
    pub problem: String,
}

impl Identity {
    /// "Team name (TEAMID)": what tells two identities apart. A certificate without a team (not
    /// Apple's) is shown by its name.
    pub fn team(&self) -> String {
        match (self.team_name.is_empty(), self.team_id.is_empty()) {
            (false, false) => format!("{} ({})", self.team_name, self.team_id),
            (false, true) => self.team_name.clone(),
            (true, false) => self.team_id.clone(),
            (true, true) => self.name.clone(),
        }
    }
    /// The day it expires, here: "2027-12-10".
    pub fn expiry(&self) -> String {
        super::dates::parse(&self.not_after).map_or_else(
            || self.not_after.chars().take(10).collect(),
            |d| d.format("%Y-%m-%d").to_string(),
        )
    }
    /// "expires 2027-12-10", "expired 2024-01-01", or "not valid for signing".
    pub fn state(&self) -> String {
        if self.expired {
            fill(w::EXPIRED, &[&self.expiry()])
        } else if self.valid {
            fill(w::EXPIRES, &[&self.expiry()])
        } else {
            w::NOT_VALID.into()
        }
    }
    /// The select's line: the team, the certificate's name, its state.
    pub fn label(&self) -> String {
        fill(w::LABEL, &[&self.team(), &self.name, &self.state()])
    }
    /// A build can be signed with it now.
    pub fn usable(&self) -> bool {
        self.valid && !self.expired
    }
}

/// What the engine found: `build` is the capability (the launcher shows its iOS entries only then).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IosEngine {
    pub build: bool,
    /// why it cannot build for iOS, or could not read the keychain
    pub reason: String,
    pub identities: Vec<Identity>,
}

impl IosEngine {
    pub fn find(&self, sha1: &str) -> Option<&Identity> {
        self.identities.iter().find(|i| same(&i.sha1, sha1))
    }
}

/// Two fingerprints are the same identity (hex in either case).
pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A fingerprint by its ends: "ABCD…1234".
pub fn short(sha1: &str) -> String {
    let n = c::SHORT_DIGITS;
    if sha1.len() <= 2 * n || !sha1.is_ascii() {
        return sha1.to_string();
    }
    format!("{}…{}", &sha1[..n], &sha1[sha1.len() - n..])
}

/// Reads the answer. Output that is not the document, or one newer than this launcher reads, is an
/// engine without iOS.
pub fn parse(output: &str) -> IosEngine {
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(output.trim()) else {
        return IosEngine::default();
    };
    let format = o.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format == 0 || format > c::IDENTITIES_FORMAT {
        return IosEngine::default();
    }
    let list = o.get("identities").and_then(Value::as_array);
    let identities = list
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|i| Identity {
            sha1: str_of(i, "sha1").to_ascii_uppercase(),
            name: str_of(i, "name"),
            team_id: str_of(i, "teamId"),
            team_name: str_of(i, "teamName"),
            not_after: str_of(i, "notAfter"),
            valid: bool_of(i, "valid", false),
            expired: bool_of(i, "expired", false),
            problem: str_of(i, "problem"),
        })
        .filter(|i| !i.sha1.is_empty())
        .collect();
    IosEngine {
        build: bool_of(&o, "build", false),
        reason: str_of(&o, "reason"),
        identities,
    }
}
