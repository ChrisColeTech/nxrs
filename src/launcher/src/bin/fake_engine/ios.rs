//! The fake engine's iOS side. `ios-identities` prints `ios-identities.json` from beside the
//! program (a test writes the answer it wants there); without that file it is an engine from before
//! the verb: exit 2, as clap answers a subcommand it does not have. `build … --target ios --sign
//! <value>` writes `<name>.ipa` holding the `--sign` value it was given, so a test reads what the
//! launcher passed; without `--sign` it writes `no --sign`.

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

pub fn build(root: &Path, name: &str, sign: Option<String>) -> i32 {
    let said = sign.map_or("no --sign".to_string(), |s| format!("--sign {s}"));
    let ipa = root.join(format!("{name}.ipa"));
    let made = std::fs::create_dir_all(root).is_ok() && std::fs::write(&ipa, said).is_ok();
    println!("@result\tok\t{}", ipa.display());
    if made { 0 } else { 1 }
}
