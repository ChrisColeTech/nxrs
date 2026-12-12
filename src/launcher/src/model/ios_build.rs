//! A game's iOS build (launcher contract v2, "iOS builds"): where it goes, the `.ipa` a finished
//! one has, and nxrs-build's arguments for it.

use super::game::Game;
use super::path_text::{join, native, parent};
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

/// The engine's log of an iOS build, in its folder.
pub fn build_log(game: &Game) -> String {
    let name = format!("{}{}", game.output_name, web::BUILD_LOG_SUFFIX);
    join(&ios_dir(game), &name)
}

/// The build's arguments with `--outdir <iOS folder>`, the native build's shaders as for web, then
/// `--target ios --sign <sign>` last; `sign` is a certificate's SHA-1, or `none`.
pub fn args(game: &Game, keys: &str, keys_exist: bool, jobs: i64, sign: &str) -> Vec<String> {
    let mut ios = game.clone();
    ios.build_dir = ios_dir(game);
    let mut args = super::args::build(&ios, keys, keys_exist, jobs);
    if !game.build_dir.is_empty() {
        args.push(web::SHADERS_FROM_ARG.into());
        args.push(native(&game.data_dir()));
    }
    args.extend(c::TARGET_ARGS.map(String::from));
    args.push(c::SIGN_ARG.into());
    args.push(sign.to_string());
    args
}
