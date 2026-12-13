//! The signing choice for iOS builds (`library.json` `"iosSigning"`): an identity by its
//! certificate's SHA-1, or unsigned, or nothing chosen yet; and the identities marked "Never use".
//! `resolve` is the one rule for what a build may use: it never falls back to another identity.

use super::fill::fill;
use super::ios_identity::{Identity, IosEngine, same, short};
use crate::constants::{ios as c, words_ios as w};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Signing {
    /// nothing chosen: the first iOS build asks
    #[default]
    Unset,
    /// an unsigned .ipa (`--sign none`)
    Unsigned,
    /// the certificate's SHA-1 (`--sign <sha1>`)
    Identity(String),
}

impl Signing {
    /// From `--sign`'s value, which is also how the choice is saved: `none`, or a fingerprint.
    pub fn from_token(token: &str) -> Signing {
        match token.trim() {
            "" => Signing::Unset,
            c::SIGN_NONE => Signing::Unsigned,
            sha1 => Signing::Identity(sha1.to_ascii_uppercase()),
        }
    }
    pub fn token(&self) -> Option<String> {
        match self {
            Signing::Unset => None,
            Signing::Unsigned => Some(c::SIGN_NONE.into()),
            Signing::Identity(sha1) => Some(sha1.clone()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IosSigning {
    pub signing: Signing,
    /// fingerprints marked "Never use": not offered, not asked about (the keychain keeps them)
    pub hidden: Vec<String>,
    /// the form Build > iOS makes: a game folder for nxrs mobile, or the app
    pub form: super::ios_form::Form,
    /// the Games drive: where a game folder is copied after its build; empty: nowhere
    pub games_dir: String,
}

impl IosSigning {
    pub fn from_json(value: Option<&Value>) -> IosSigning {
        let Some(o) = value.and_then(Value::as_object) else {
            return IosSigning::default();
        };
        let mut hidden: Vec<String> = Vec::new();
        for sha1 in super::json_fields::paths_of(o, c::KEY_HIDDEN) {
            if !hidden.iter().any(|h| same(h, &sha1)) {
                hidden.push(sha1.to_ascii_uppercase());
            }
        }
        let token = super::json_fields::str_of(o, c::KEY_IDENTITY);
        IosSigning {
            signing: Signing::from_token(&token),
            hidden,
            form: super::ios_form::Form::from_token(&super::json_fields::str_of(o, c::KEY_FORM)),
            games_dir: super::json_fields::str_of(o, c::KEY_GAMES_DIR),
        }
    }
    /// None while nothing is chosen and nothing hidden (the library file is written as before).
    pub fn to_json(&self) -> Option<Value> {
        let mut o = serde_json::Map::new();
        if let Some(token) = self.signing.token() {
            o.insert(c::KEY_IDENTITY.into(), json!(token));
        }
        if !self.hidden.is_empty() {
            o.insert(c::KEY_HIDDEN.into(), json!(self.hidden));
        }
        if let Some(form) = self.form.token() {
            o.insert(c::KEY_FORM.into(), json!(form));
        }
        if !self.games_dir.is_empty() {
            o.insert(c::KEY_GAMES_DIR.into(), json!(self.games_dir));
        }
        (!o.is_empty()).then_some(Value::Object(o))
    }
    pub fn is_hidden(&self, sha1: &str) -> bool {
        self.hidden.iter().any(|h| same(h, sha1))
    }
    /// "Never use": hidden, and no longer the choice when it was.
    pub fn hide(&mut self, sha1: &str) {
        if !self.is_hidden(sha1) {
            self.hidden.push(sha1.to_ascii_uppercase());
        }
        if matches!(&self.signing, Signing::Identity(chosen) if same(chosen, sha1)) {
            self.signing = Signing::Unset;
        }
    }
    /// "Use again".
    pub fn show(&mut self, sha1: &str) {
        self.hidden.retain(|h| !same(h, sha1));
    }
}

/// What an iOS build uses, from the saved choice and the keychain as the engine read it.
#[derive(Clone, Debug, PartialEq)]
pub enum Use<'a> {
    /// nothing chosen (or the chosen one was hidden): ask
    Ask,
    Unsigned,
    Sign(&'a Identity),
    Expired(&'a Identity),
    /// the keychain refuses it for another reason
    Invalid(&'a Identity),
    /// its fingerprint is no longer in the keychain
    Gone(&'a str),
}

pub fn resolve<'a>(s: &'a IosSigning, engine: &'a IosEngine) -> Use<'a> {
    match &s.signing {
        Signing::Unset => Use::Ask,
        Signing::Unsigned => Use::Unsigned,
        Signing::Identity(sha1) if s.is_hidden(sha1) => Use::Ask,
        Signing::Identity(sha1) => match engine.find(sha1) {
            None => Use::Gone(sha1),
            Some(i) if i.expired => Use::Expired(i),
            Some(i) if !i.valid => Use::Invalid(i),
            Some(i) => Use::Sign(i),
        },
    }
}

/// The identities a choice is made from: usable now and not hidden, in the keychain's order.
pub fn offered<'a>(s: &IosSigning, engine: &'a IosEngine) -> Vec<&'a Identity> {
    let pick = |i: &&Identity| i.usable() && !s.is_hidden(&i.sha1);
    engine.identities.iter().filter(pick).collect()
}

impl Use<'_> {
    /// `--sign`'s value; None when the build must not start.
    pub fn sign_arg(&self) -> Option<String> {
        match self {
            Use::Unsigned => Some(c::SIGN_NONE.into()),
            Use::Sign(i) => Some(i.sha1.clone()),
            _ => None,
        }
    }
    /// The choice in a sentence, and whether it stops a build (shown in red).
    pub fn sentence(&self) -> (String, bool) {
        match self {
            Use::Ask => (w::STATUS_UNSET.into(), false),
            Use::Unsigned => (w::STATUS_UNSIGNED.into(), false),
            Use::Sign(i) => (about(i, w::STATUS_SIGNED, &i.expiry(), &[]), false),
            Use::Expired(i) => (about(i, w::STATUS_EXPIRED, &i.expiry(), &[w::STOPS]), true),
            Use::Invalid(i) => {
                let why = match i.problem.as_str() {
                    "" => String::new(),
                    p => format!(" ({p})"),
                };
                (about(i, w::STATUS_INVALID, &why, &[w::STOPS]), true)
            }
            Use::Gone(sha1) => (fill(w::STATUS_GONE, &[&short(sha1), w::STOPS]), true),
        }
    }
}

/// A sentence about an identity: its team, its certificate's name, `third`, then `rest`.
fn about(i: &Identity, sentence: &str, third: &str, rest: &[&str]) -> String {
    let team = i.team();
    fill(
        sentence,
        &[&[team.as_str(), i.name.as_str(), third], rest].concat(),
    )
}

/// Settings > iOS's status line: the choice's sentence, and that the keychain has no identity to
/// sign with when it has none (with the engine's reason when it could not read it).
pub fn status(s: &IosSigning, engine: &IosEngine) -> (String, bool) {
    let chosen = resolve(s, engine);
    let (line, stops) = chosen.sentence();
    if engine.identities.iter().any(Identity::usable) {
        return (line, stops);
    }
    let none = match engine.reason.as_str() {
        "" => w::STATUS_NONE.to_string(),
        why => format!("{} ({why})", w::STATUS_NONE),
    };
    match chosen {
        Use::Ask => (none, false),
        _ => (format!("{line}\n{none}"), stops),
    }
}
