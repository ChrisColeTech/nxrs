//! A psxrs source (LAUNCH-ENGINES, psxrs docs/03): its shape, and its card at import. The launcher
//! checks the container only (a package's magic, or a game folder's files) and asks
//! `psxrs-build info <source> --icon <png>` for the title, the title ID and the icon.

use super::files::{is_dir, is_file, read_at};
use super::run::run_captured;
use super::source_card::SourceCard;
use super::toolchain::Toolchain;
use crate::constants::{engine as e, timing};
use crate::model::args;
use crate::model::path_text::{from_native, join, suffix};
use std::time::Duration;

/// A package (`.pkg` starting `\x7FCNT` or `\x7FFIH`) or a folder psxrs-build reads.
pub fn is_psxrs(source: &str) -> bool {
    if is_dir(source) {
        return e::PSXRS_FOLDER_FILES
            .iter()
            .any(|files| files.iter().all(|f| super::files::exists(&join(source, f))));
    }
    let magic = |head: Vec<u8>| e::PSXRS_PACKAGE_MAGICS.iter().any(|m| head.starts_with(m));
    suffix(source) == "pkg" && read_at(source, 0, 4).is_ok_and(magic)
}

/// The engine a source builds with.
pub fn engine_for(source: &str) -> &'static str {
    if is_psxrs(source) {
        e::ENGINE_PSXRS
    } else {
        e::ENGINE_NXRS
    }
}

/// `info`'s answer: the value after `label` on its line.
fn value_of(said: &str, label: &str) -> String {
    said.lines()
        .find_map(|l| l.trim_end().strip_prefix(label))
        .map_or(String::new(), |v| v.trim().to_string())
}

/// The source's card, its icon written as `<temp>\nxrs-cards\<id>.png`. None when psxrs-build is not
/// found; psxrs-build's reason when it cannot read the source.
pub fn card(tools: &Toolchain, source: &str, id: &str) -> Option<Result<SourceCard, String>> {
    if !tools.psxrs.found() {
        return None;
    }
    let dir = join(
        &from_native(&std::env::temp_dir().to_string_lossy()),
        e::CARDS_FOLDER,
    );
    if !super::files::make_dir(&dir) {
        return Some(Err(dir));
    }
    let icon = join(&dir, &format!("{id}.png"));
    let asked = run_captured(
        &tools.psxrs.path,
        &args::psxrs_info(source, &icon),
        &[],
        Duration::from_millis(timing::PSXRS_INFO_MS),
    );
    Some(match asked {
        None => Err(tools.psxrs.path.clone()),
        Some((0, said)) => Ok(SourceCard {
            title: value_of(&said, "title: "),
            title_id: value_of(&said, "title id: "),
            smdh: if is_file(&icon) { icon } else { String::new() },
        }),
        Some((_, said)) => Err(said.trim().to_string()),
    })
}
