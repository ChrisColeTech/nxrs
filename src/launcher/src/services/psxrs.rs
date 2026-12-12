//! psxrs-build, the second engine (psxrs's docs/03): where it is and what its `doctor` says. It never
//! gates nxrs-build, and a psxrs entry can build once it is found (no version gate either).

use super::data_dir::{env, release_dir};
use super::run::run_captured;
use super::toolchain::resolve;
use crate::constants::{engine as e, timing, words_settings as w};
use crate::model::args::{CONTRACT, DOCTOR, RELINK};
use crate::model::doctor::{self, NxrsDoctor};
use crate::model::fill::fill;
use crate::model::path_text::{join, native};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Psxrs {
    pub path: String,
    /// its `doctor`'s answer; None while not found or not asked yet
    pub doctor: Option<NxrsDoctor>,
    /// its `contract` lists the `relink` verb (Relink host)
    pub relinks: bool,
}

/// `PSXRS_BUILD` (a file or its folder), else the one chosen in Settings or with `--psxrs-build`,
/// else a release's `psxrs-engine/` beside the launcher; empty when none is there.
pub fn find(chosen: &str) -> String {
    let bundled = join(&release_dir(), e::PSXRS_BUNDLED);
    find_in(&env(e::ENV_PSXRS_BUILD), chosen, &bundled)
}

/// The search itself: `env` (the variable's value), then `chosen`, then `bundled`; each a file or a
/// folder that holds psxrs-build.
pub fn find_in(env: &str, chosen: &str, bundled: &str) -> String {
    [env, chosen, bundled]
        .iter()
        .map(|c| resolve(c, e::PSXRS_BUILD_NAME))
        .find(|p| !p.is_empty())
        .unwrap_or_default()
}

/// Found, then asked `doctor` (at most `limit`: whether it runs, and what it checks) and, when
/// that answered, `contract` (whether it can relink, which nothing but Relink host depends on).
pub fn check(chosen: &str, limit: Duration) -> Psxrs {
    let path = find(chosen);
    if path.is_empty() {
        return Psxrs::default();
    }
    let (doctor, relinks) = match run_captured(&path, &[DOCTOR.into()], &[], limit) {
        Some((code, out)) => (doctor::parse(&out, code), lists_relink(&path)),
        None => {
            let silent = fill(w::PSXRS_SILENT, &[&limit.as_secs().to_string()]);
            (NxrsDoctor::failed_to_run(&silent), false)
        }
    };
    Psxrs {
        path,
        doctor: Some(doctor),
        relinks,
    }
}

/// A psxrs-build from before the verb has no such line (or no `contract`).
fn lists_relink(path: &str) -> bool {
    let limit = Duration::from_millis(timing::PSXRS_CONTRACT_MS);
    run_captured(path, &[CONTRACT.into()], &[], limit).is_some_and(|(code, out)| {
        let mut verbs = out.lines().map(|l| l.split_whitespace().next());
        code == 0 && verbs.any(|verb| verb == Some(RELINK))
    })
}

impl Psxrs {
    pub fn found(&self) -> bool {
        !self.path.is_empty()
    }
    /// Why a psxrs entry cannot build; empty when it can (psxrs-build was found).
    pub fn problem(&self) -> String {
        if self.found() {
            String::new()
        } else {
            w::PSXRS_NOT_FOUND.into()
        }
    }
    /// Settings > Engine > Status: where it is, whether it runs, its checks.
    pub fn status(&self) -> String {
        if !self.found() {
            return w::PSXRS_NOT_FOUND.into();
        }
        let p = native(&self.path);
        match &self.doctor {
            None => fill(w::PSXRS_CHECKING, &[&p]),
            Some(d) if !d.error.is_empty() => fill(w::PSXRS_NOT_RUNNING, &[&p, &d.error]),
            // it started and answered, but has no doctor: a psxrs-build from before docs/03
            Some(d) if d.checks.is_empty() => fill(w::PSXRS_NO_DOCTOR, &[&p]),
            Some(d) if d.ok() => fill(w::PSXRS_READY, &[&p]),
            Some(d) => {
                let failed = d.checks.iter().find(|c| !c.ok).map_or("", |c| &c.text);
                fill(w::PSXRS_FAILED, &[&p, failed])
            }
        }
    }
}
