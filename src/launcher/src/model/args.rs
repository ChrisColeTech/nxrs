//! nxrs-build's arguments (launcher contract v2): a build, an update check, a DLC sync. `keys` is
//! passed only when the installed file exists (`keys_exist`).

use super::game::Game;
use super::path_text::native;

fn keys_args(args: &mut Vec<String>, keys: &str, keys_exist: bool) {
    if !keys.is_empty() && keys_exist {
        args.push("--keys".into());
        args.push(native(keys));
    }
}

/// `build <src> --outdir <dir> -o <name> --jobs <n> --machine [--no-update | --update <pkg>]
/// [--keys <file>]`; the game's own workers over the launcher default, 1 to 64.
pub fn build(game: &Game, keys: &str, keys_exist: bool, jobs: i64) -> Vec<String> {
    let n = if game.workers != 0 {
        game.workers
    } else {
        jobs
    }
    .clamp(1, 64);
    let mut args: Vec<String> = vec![
        "build".into(),
        native(&game.source),
        "--outdir".into(),
        native(&game.build_dir),
        "-o".into(),
        game.output_name.clone(),
        "--jobs".into(),
        n.to_string(),
        "--machine".into(),
    ];
    let update = game.update_token();
    if update == "none" {
        args.push("--no-update".into());
    } else if !update.is_empty() {
        args.push("--update".into());
        args.push(native(&update));
    }
    keys_args(&mut args, keys, keys_exist);
    args
}

/// `relink --outdir <dir> -o <name> --machine`: the built game linked again with the current
/// engine from its kept objects (no source, keys or workers: nothing is opened or compiled).
/// psxrs-build takes the same (its docs/03).
pub fn relink(game: &Game) -> Vec<String> {
    let dir = native(&game.build_dir);
    [
        RELINK,
        "--outdir",
        &dir,
        "-o",
        &game.output_name,
        "--machine",
    ]
    .map(String::from)
    .to_vec()
}

/// The same build for the web (docs/35 W5): `--outdir <web folder> … --target web`.
pub fn build_web(game: &Game, keys: &str, keys_exist: bool, jobs: i64) -> Vec<String> {
    let mut web = game.clone();
    web.build_dir = super::web_build::web_dir(game);
    let mut args = build(&web, keys, keys_exist, jobs);
    if !game.build_dir.is_empty() {
        args.push(crate::constants::web::SHADERS_FROM_ARG.into());
        args.push(native(&game.data_dir()));
    }
    args.extend(crate::constants::web::TARGET_ARGS.map(String::from));
    args
}

/// `update-info --game <src> [--keys <file>] <pkg>...`
pub fn update_info(game: &Game, keys: &str, keys_exist: bool, packages: &[String]) -> Vec<String> {
    let mut args: Vec<String> = vec!["update-info".into(), "--game".into(), native(&game.source)];
    keys_args(&mut args, keys, keys_exist);
    args.extend(packages.iter().map(|p| native(p)));
    args
}

/// `dlc sync --datadir <data> [--keys <file>] <pkg>...`
pub fn dlc_sync(game: &Game, keys: &str, keys_exist: bool) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "dlc".into(),
        "sync".into(),
        "--datadir".into(),
        native(&game.data_dir()),
    ];
    keys_args(&mut args, keys, keys_exist);
    args.extend(game.dlc.iter().map(|p| native(p)));
    args
}

/// `smdh <source> --out <file>`: a 3DS dump's SMDH (icons and titles) for its card
pub fn smdh(source: &str, out: &str) -> Vec<String> {
    vec!["smdh".into(), native(source), "--out".into(), native(out)]
}

/// `icon <source> --out <file>`: a Switch package's control icon (a JPEG) and title for its card
pub fn icon(source: &str, out: &str) -> Vec<String> {
    vec!["icon".into(), native(source), "--out".into(), native(out)]
}

pub const DOCTOR: &str = "doctor";
/// psxrs-build lists its verbs; the launcher looks for `RELINK` there.
pub const CONTRACT: &str = "contract";
pub const RELINK: &str = "relink";

/// psxrs-build's build (its docs/03): `build <src> --outdir <dir> -o <name> --jobs <n> --machine`,
/// the game's own workers over the launcher default; no keys and no updates.
pub fn build_psxrs(game: &Game, jobs: i64) -> Vec<String> {
    let mut args = build(game, "", false, jobs);
    args.truncate(9);
    args
}

/// `info <source> --icon <png>`: a psxrs source's card (title, title ID, version; the icon written).
pub fn psxrs_info(source: &str, icon: &str) -> Vec<String> {
    vec!["info".into(), native(source), "--icon".into(), native(icon)]
}
