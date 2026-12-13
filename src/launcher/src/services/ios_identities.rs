//! `nxrs-build ios-identities`, waited for: whether the engine builds for iOS and the keychain's
//! code-signing identities (the engine reads the keychain; the launcher never does). Asked where the
//! tools are looked for, off the UI thread. It gates nothing: without an answer there is no iOS.

use super::run::run_captured;
use crate::constants::{ios as c, timing};
use crate::model::ios_identity::{self, IosEngine};
use std::time::Duration;

/// The answer of the nxrs-build at `nxrs_build`. None found, one without the verb (it exits 2), one
/// that fails or does not answer in time: an engine without iOS.
pub fn ask(nxrs_build: &str) -> IosEngine {
    if !super::files::is_file(nxrs_build) {
        return IosEngine::default();
    }
    let limit = Duration::from_millis(timing::IOS_IDENTITIES_MS);
    match run_captured(nxrs_build, &[c::IDENTITIES_ARG.into()], &[], limit) {
        Some((0, out)) => ios_identity::parse(&out),
        _ => IosEngine::default(),
    }
}
