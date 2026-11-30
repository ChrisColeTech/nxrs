//! A 3DS source's card at import: its SMDH (icon and titles). The launcher never reads an engine
//! crate and cannot decrypt a dump, so it asks `nxrs-build smdh`, which opens the dump as a build
//! does; the SMDH lands in a temporary folder and adding the game copies it into the artwork folder.

use super::run::run_captured;
use super::toolchain::Toolchain;
use crate::constants::{engine as e, timing};
use crate::model::args;
use crate::model::path_text::{from_native, join, suffix};
use std::time::Duration;

/// What the dump's SMDH gave: the file the card decodes, and its short title (may be empty); a
/// psxrs source's card (`psxrs_source::card`) also its title ID, and its icon as the file.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceCard {
    pub smdh: String,
    pub title: String,
    pub title_id: String,
}

/// A 3DS dump by its suffix.
pub fn is_3ds(source: &str) -> bool {
    e::SUFFIXES_3DS.contains(&suffix(source).as_str())
}

/// The dump's card through `nxrs-build smdh`, written as `<temp>\nxrs-cards\<id>.smdh`. None for a
/// source that is no 3DS dump or when no engine can run here; the engine's reason when the query
/// fails or its SMDH does not decode.
pub fn card(tools: &Toolchain, source: &str, id: &str) -> Option<Result<SourceCard, String>> {
    if super::psxrs_source::is_psxrs(source) {
        return super::psxrs_source::card(tools, source, id);
    }
    if !is_3ds(source) || !tools.can_build() {
        return None;
    }
    let dir = join(
        &from_native(&std::env::temp_dir().to_string_lossy()),
        e::CARDS_FOLDER,
    );
    let out = join(&dir, &format!("{id}.smdh"));
    let asked = run_captured(
        &tools.nxrs_build,
        &args::smdh(source, &out),
        &tools.environment(),
        Duration::from_millis(timing::SMDH_MS),
    );
    Some(match asked {
        None => Err(tools.nxrs_build.clone()),
        Some((0, _)) => super::artwork_decode::smdh(&out).map(|(_, titles)| SourceCard {
            title: titles
                .first()
                .map(|t| t.trim().to_string())
                .unwrap_or_default(),
            title_id: String::new(),
            smdh: out,
        }),
        Some((_, said)) => Err(said.trim().to_string()),
    })
}
