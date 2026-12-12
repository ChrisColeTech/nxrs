//! A game's iOS build (launcher contract v2, "iOS builds" and "iOS game folders"): where it goes,
//! what a finished one has (the `.ipa`, or the game folder with its `game.json`), nxrs-build's
//! arguments for it, and where a game folder goes on the Games drive.

use super::game::Game;
use super::ios_form::Form;
use super::path_text::{file_name, join, native, parent};
use crate::constants::{ios as c, web};

/// `<base>/nxrs-ios/<name>` beside the game's `<base>/nxrs/<name>`; empty without a build folder.
pub fn ios_dir(game: &Game) -> String {
    if game.build_dir.is_empty() || game.output_name.is_empty() {
        return String::new();
    }
    let base = parent(&parent(&game.build_dir));
    join(&join(&base, c::IOS_BUILDS_FOLDER), &game.output_name)
}

/// The app a finished iOS build leaves there: `<name>.ipa`.
pub fn ipa(game: &Game) -> String {
    let name = format!("{}{}", game.output_name, c::IPA_SUFFIX);
    join(&ios_dir(game), &name)
}

/// The game folder a finished folder build leaves there: `<name>.nxrsgame`.
pub fn folder(game: &Game) -> String {
    let name = format!("{}{}", game.output_name, c::FOLDER_SUFFIX);
    join(&ios_dir(game), &name)
}

/// What says a folder build is complete: the folder's `game.json` (written last).
pub fn game_json(game: &Game) -> String {
    join(&folder(game), c::GAME_JSON)
}

/// Where a game folder goes on the Games drive: `<games dir>/<name>.nxrsgame`.
pub fn on_drive(folder: &str, games_dir: &str) -> String {
    join(games_dir, &file_name(folder))
}

/// The engine's log of an iOS build, in its folder.
pub fn build_log(game: &Game) -> String {
    let name = format!("{}{}", game.output_name, web::BUILD_LOG_SUFFIX);
    join(&ios_dir(game), &name)
}

/// The build's arguments with `--outdir <iOS folder>`, the native build's shaders as for web, then
/// `--target ios`, `--ios-layout folder` for the game folder, and `--sign <sign>` last; `sign` is
/// a certificate's SHA-1, or `none`.
pub fn args(
    game: &Game,
    (keys, keys_exist): (&str, bool),
    jobs: i64,
    sign: &str,
    form: Form,
) -> Vec<String> {
    let mut ios = game.clone();
    ios.build_dir = ios_dir(game);
    let mut args = super::args::build(&ios, keys, keys_exist, jobs);
    if !game.build_dir.is_empty() {
        args.push(web::SHADERS_FROM_ARG.into());
        args.push(native(&game.data_dir()));
    }
    args.extend(c::TARGET_ARGS.map(String::from));
    if form == Form::Folder {
        args.extend(c::LAYOUT_ARGS.map(String::from));
    }
    args.push(c::SIGN_ARG.into());
    args.push(sign.to_string());
    args
}

/// `ios-resign <folder> --sign <sha1>`: a game folder's code signed again without rebuilding.
pub fn resign_args(folder: &str, sha1: &str) -> Vec<String> {
    vec![
        c::RESIGN_ARG.into(),
        native(folder),
        c::SIGN_ARG.into(),
        sha1.to_string(),
    ]
}
