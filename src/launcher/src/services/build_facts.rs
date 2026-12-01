//! What the disk says about a game's build (`Game::hasBuild`, `updatePending`, `version`).

use super::files::{is_dir, is_file, read_at};
use crate::constants::engine as e;
use crate::model::facts::Facts;
use crate::model::game::{Game, in_place_package, same_token};
use crate::model::path_text::{join, same_path};

/// Its executable, code module and data folder are there (a psxrs build: its player, and the
/// lifted image and manifest in its data folder), the build finished and was made from its source
/// (or it has none).
fn built_files(g: &Game) -> bool {
    let data = |name: &str| is_file(&join(&g.data_dir(), name));
    let engine_files = if g.psxrs() {
        data(e::PSXRS_IMAGE) && data(e::PSXRS_MANIFEST)
    } else {
        is_file(&g.code_module()) && is_dir(&g.data_dir())
    };
    !g.build_incomplete
        && !g.build_dir.is_empty()
        && !g.output_name.is_empty()
        && is_file(&g.executable())
        && engine_files
        && (g.source.is_empty() || same_path(&g.built_source, &g.source))
}

pub fn has_build(g: &Game) -> bool {
    built_files(g) && same_token(&g.built_update, &g.update_token())
}

/// Built, but with another update than the one chosen now: build again.
pub fn update_pending(g: &Game) -> bool {
    built_files(g) && !same_token(&g.built_update, &g.update_token())
}

pub fn source_available(g: &Game) -> bool {
    super::files::exists(&g.source)
}

/// Play can start it: an nxrs or psxrs build that is there.
pub fn playable(g: &Game) -> bool {
    (g.nxrs() || g.psxrs()) && has_build(g)
}

pub fn facts(g: &Game) -> Facts {
    Facts {
        has_build: has_build(g),
        update_pending: update_pending(g),
        source_available: source_available(g),
        // only a build made before the build carried its data reads its package while it plays
        in_place: in_place_package(&g.source) && super::markers::reads_in_place(&g.data_dir()),
        build_incomplete: g.build_incomplete,
        web_build: super::web_serve::can_serve(g),
        relinkable: has_link_record(g),
    }
}

/// One of its build folders (`<name>_build`, `_build_v<N>`, `_build_base`) holds the link record
/// nxrs-build writes when a full build's link succeeded (what `relink` links again).
pub fn has_link_record(g: &Game) -> bool {
    let base = format!("{}{}", g.output_name, e::BUILD_FOLDER_SUFFIX);
    g.nxrs()
        && !g.output_name.is_empty()
        && super::files::list(&g.build_dir)
            .iter()
            .filter(|(name, folder)| *folder && name.starts_with(&base))
            .any(|(name, _)| is_file(&join(&join(&g.build_dir, name), e::LINK_RECORD)))
}

/// The built game's display version ("1.1.1"), from the control data the build staged.
pub fn version(g: &Game) -> String {
    let Ok(raw) = read_at(&join(&g.data_dir(), e::NACP), e::NACP_VERSION_AT, 16) else {
        return String::new();
    };
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    let text = String::from_utf8_lossy(&raw[..end]).into_owned();
    if text.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        text
    } else {
        String::new()
    }
}

/// The game's own `<name>.log` is there.
pub fn has_log(g: &Game) -> bool {
    super::files::exists(&join(&g.build_dir, &format!("{}.log", g.output_name)))
}
