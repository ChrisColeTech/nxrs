//! Where a game's save folder is. In the build, `<name>_data/save`, except on macOS: a build there is a
//! `.app` that every rebuild replaces, so the engine keeps the save per user, outside it, in
//! `<data folder>/games/<title id>/save` (the engine's `savehome`; `<data folder>` is this launcher's:
//! `NXRS_DATA_DIR`, else `~/Library/Application Support/nxrs`). Removing, deleting or moving a build
//! does not reach that folder.

use super::files::is_dir;
use super::{data_dir, kept_saves};
use crate::constants::engine as e;
use crate::model::game::Game;
use crate::model::path_text::join;

/// The save folder the engine keeps outside the build for the game whose data folder is `data_dir`,
/// under the data folder `root`. None when the build names no title id (its save stays in the build).
pub fn outside(root: &str, data_dir: &str) -> Option<String> {
    let id = kept_saves::title_id(data_dir)?;
    Some(join(
        &join(&join(root, e::GAMES_FOLDER), &id),
        e::SAVE_FOLDER,
    ))
}

/// The save folder to show for a game: with `per_user` (macOS) the one outside the build when it
/// exists, else the build's (a save the engine has not moved out yet, or a game that has none).
pub fn folder_in(root: &str, game: &Game, per_user: bool) -> String {
    if let Some(p) = &game.programs {
        return join(&p.state, e::SAVE_FOLDER);
    }
    let in_build = join(&game.data_dir(), e::SAVE_FOLDER);
    if !per_user {
        return in_build;
    }
    match outside(root, &game.data_dir()) {
        Some(home) if is_dir(&home) => home,
        _ => in_build,
    }
}

/// The save folder of a game on this system.
pub fn folder(game: &Game) -> String {
    folder_in(&data_dir::data_dir(), game, cfg!(target_os = "macos"))
}
