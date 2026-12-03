//! A source's card at import: a 3DS dump's SMDH (icon and titles), a Switch package's control
//! icon and title. The launcher never reads an engine crate and cannot decrypt a dump or a
//! package, so it asks `nxrs-build smdh` / `icon`, which open the source as a build does; the
//! card lands in a temporary folder and adding the game copies it into the artwork folder.

use super::files::is_file;
use super::run::run_captured;
use super::toolchain::Toolchain;
use crate::constants::{engine as e, timing};
use crate::model::args;
use crate::model::path_text::{from_native, join, suffix};
use std::time::Duration;

/// What the source's card gave: the file the card decodes (an SMDH, or a Switch icon's JPEG), and
/// its title (may be empty); a psxrs source's card (`psxrs_source::card`) also its title ID, and
/// its icon as the file.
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

/// A Switch package (NSP, XCI, NUP) by its suffix.
pub fn is_switch(source: &str) -> bool {
    e::SUFFIXES_SWITCH.contains(&suffix(source).as_str())
}

/// A Switch package that needs prod.keys (NSP, XCI) by its suffix.
pub fn needs_keys(source: &str) -> bool {
    e::SUFFIXES_KEYED.contains(&suffix(source).as_str())
}

/// The source's card through nxrs-build, written as `<temp>\nxrs-cards\<id>.smdh` (3DS) or
/// `<id>.jpg` (Switch). None for a source that is neither or when no engine can run here; the
/// engine's reason when the query fails or its card does not read.
pub fn card(tools: &Toolchain, source: &str, id: &str) -> Option<Result<SourceCard, String>> {
    if super::psxrs_source::is_psxrs(source) {
        return super::psxrs_source::card(tools, source, id);
    }
    let three_ds = is_3ds(source);
    if !(three_ds || is_switch(source)) || !tools.can_build() {
        return None;
    }
    let dir = join(
        &from_native(&std::env::temp_dir().to_string_lossy()),
        e::CARDS_FOLDER,
    );
    let out = join(
        &dir,
        &format!("{id}.{}", if three_ds { "smdh" } else { "jpg" }),
    );
    let asked = run_captured(
        &tools.nxrs_build,
        &if three_ds {
            args::smdh(source, &out)
        } else {
            args::icon(source, &out)
        },
        &tools.environment(),
        Duration::from_millis(timing::SMDH_MS),
    );
    Some(match asked {
        None => Err(tools.nxrs_build.clone()),
        Some((0, _)) if three_ds => {
            super::artwork_decode::smdh(&out).map(|(_, titles)| SourceCard {
                title: titles
                    .first()
                    .map(|t| t.trim().to_string())
                    .unwrap_or_default(),
                title_id: String::new(),
                smdh: out,
            })
        }
        Some((0, said)) if is_file(&out) => Ok(SourceCard {
            title: said
                .lines()
                .find_map(|l| l.trim_end().strip_prefix(e::ICON_TITLE))
                .map_or(String::new(), |t| t.trim().to_string()),
            title_id: String::new(),
            smdh: out,
        }),
        Some((_, said)) => Err(said.trim().to_string()),
    })
}
