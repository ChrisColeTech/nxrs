//! nxrs-build: where it is and what its runs are given; psxrs-build beside it (`psxrs`).
//!
//! No contract number is read or asked for (LAUNCH-ENGINES, owner 2026-11-30): the launcher and the
//! engine ship together, the contract never changed, and a slow first answer after a fresh engine
//! build was refusing builds. nxrs-build found is ready to build; `doctor` says what else is missing.

use super::data_dir::{env, release_dir};
use super::files::{is_dir, is_file, read_text};
use super::psxrs::Psxrs;
use crate::constants::{engine as e, words_build as w};
use crate::model::path_text::{absolute, join, native, parent};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toolchain {
    pub nxrs_build: String,
    /// `engine.json`'s `version` beside nxrs-build, for display only
    pub nxrs_version: String,
    pub keys: String,
    /// the browser Play in browser opens (looked for with nxrs-build, off the UI thread)
    pub browser: Option<super::browser::Browser>,
    /// the second engine, for PS4/PS5 sources (found and checked off the UI thread too)
    pub psxrs: Psxrs,
    /// what `nxrs-build ios-identities` answered (asked off the UI thread, `ios_identities::ask`):
    /// whether it builds for iOS, and the keychain's signing identities
    pub ios: crate::model::ios_identity::IosEngine,
}

/// A file, or the program `name` inside a folder; empty when neither.
pub fn resolve(path: &str, name: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let p = absolute(path);
    if is_dir(&p) {
        let inside = join(&p, &format!("{name}{}", e::EXECUTABLE_SUFFIX));
        return if is_file(&inside) {
            inside
        } else {
            String::new()
        };
    }
    if is_file(&p) { p } else { String::new() }
}

impl Toolchain {
    /// `NXRS_BUILD`, else the one chosen in Settings, else the release's `nxrs-engine/` beside the
    /// launcher (beside the `.app` on macOS), else nxrs-build beside it; its version from `engine.json`
    /// when there is one. nxrs-build is never started here.
    pub fn find(chosen: &str, keys: &str) -> Toolchain {
        let mut t = Toolchain {
            keys: keys.to_string(),
            browser: super::browser::find(),
            ..Toolchain::default()
        };
        let bundled = join(&release_dir(), e::BUNDLED_FOLDER);
        // last, the release folder: a development build puts nxrs-build beside nxrs
        t.nxrs_build = [
            env(e::ENV_NXRS_BUILD),
            chosen.to_string(),
            bundled,
            release_dir(),
        ]
        .iter()
        .map(|c| resolve(c, e::NXRS_BUILD_NAME))
        .find(|p| !p.is_empty())
        .unwrap_or_default();
        if !t.nxrs_build.is_empty() {
            t.nxrs_version = read_text(&join(&parent(&t.nxrs_build), e::MANIFEST))
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|m| m.get("version")?.as_str().map(str::to_string))
                .unwrap_or_default();
        }
        t
    }

    /// Why nxrs cannot build here; empty when it can: nxrs-build was found (Windows and Linux).
    pub fn problem(&self) -> String {
        if self.nxrs_build.is_empty() {
            w::NOT_FOUND.into()
        } else {
            String::new()
        }
    }
    pub fn can_build(&self) -> bool {
        self.problem().is_empty()
    }
    /// The installed keys exist (they are passed as `--keys` then).
    pub fn keys_exist(&self) -> bool {
        is_file(&self.keys)
    }
    /// The launcher's environment plus `NXRS_PROD_KEYS`.
    pub fn environment(&self) -> Vec<(String, String)> {
        if self.keys.is_empty() {
            Vec::new()
        } else {
            vec![(e::ENV_KEYS.into(), self.keys.clone())]
        }
    }
    /// For Settings and the engine badge: nxrs-build's path and version; the keys.
    pub fn health_text(&self) -> String {
        let nxrs = if self.nxrs_build.is_empty() {
            w::MISSING.to_string()
        } else if self.nxrs_version.is_empty() {
            native(&self.nxrs_build)
        } else {
            format!("{} ({})", native(&self.nxrs_build), self.nxrs_version)
        };
        let keys = if self.keys.is_empty() {
            w::MISSING.to_string()
        } else {
            native(&self.keys)
        };
        format!("Engine: {nxrs}\nKeys: {keys}")
    }
}
