//! The fake engine's iOS side. `ios-identities` prints `ios-identities.json` from beside the
//! program (a test writes the answer it wants there); without that file it is an engine from before
//! the verb: exit 2, as clap answers a subcommand it does not have. `build … --target ios --sign
//! <value>` writes `<name>.ipa` holding the `--sign` value it was given, so a test reads what the
//! launcher passed; without `--sign` it writes `no --sign`. With `--ios-layout folder` it writes
//! the game folder instead (`<name>.nxrsgame`: `game.json`, `code/engine.dylib` holding the
//! `--sign` value, a data file, and a dot file as a Mac leaves them), and refuses `--sign none` as
//! nxrs-build does. `ios-resign <folder> --sign <value>` rewrites that library with the new value.

use std::path::Path;

/// The answer's file, beside the program.
pub const ANSWER: &str = "ios-identities.json";

pub fn identities() -> i32 {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(ANSWER)));
    match beside.and_then(|file| std::fs::read_to_string(file).ok()) {
        Some(answer) => {
            println!("{answer}");
            0
        }
        None => 2,
    }
}

pub fn build(root: &Path, name: &str, sign: Option<String>, layout: Option<String>) -> i32 {
    let said = sign.map_or("no --sign".to_string(), |s| format!("--sign {s}"));
    if layout.is_some_and(|l| l == "folder") {
        return build_folder(root, name, &said);
    }
    let ipa = root.join(format!("{name}.ipa"));
    let made = std::fs::create_dir_all(root).is_ok() && std::fs::write(&ipa, said).is_ok();
    println!("@result\tok\t{}", ipa.display());
    if made { 0 } else { 1 }
}

fn build_folder(root: &Path, name: &str, said: &str) -> i32 {
    if said == "--sign none" || said == "no --sign" {
        eprintln!("nxrs-build: error: --ios-layout folder with --target ios needs --sign <sha1>");
        return 2;
    }
    let folder = root.join(format!("{name}.nxrsgame"));
    let write = |rel: &str, text: &str| {
        let file = folder.join(rel);
        let made = file
            .parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_ok());
        made && std::fs::write(file, text).is_ok()
    };
    let made = write("code/engine.dylib", said)
        && write("data/romfs/file.bin", "data")
        && write("data/.DS_Store", "mac")
        && write(
            "game.json",
            "{\"format\": 1, \"interface\": 1, \"platform\": \"ios\"}\n",
        );
    println!("@result\tok\t{}", folder.display());
    if made { 0 } else { 1 }
}

/// `ios-resign <folder> --sign <value>`: exit 1 with a sentence for a folder that is none.
pub fn resign(folder: Option<&String>, sign: Option<String>) -> i32 {
    let (Some(folder), Some(sign)) = (folder.map(Path::new), sign) else {
        return 2;
    };
    let library = folder.join("code/engine.dylib");
    if !folder.join("game.json").is_file() || !library.is_file() {
        eprintln!("{}: not a game folder", folder.display());
        return 1;
    }
    if std::fs::write(&library, format!("--sign {sign} (signed again)")).is_err() {
        return 1;
    }
    println!("signed code/engine.dylib");
    0
}
