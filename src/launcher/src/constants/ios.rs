//! iOS builds (launcher contract v2, "iOS builds"): the folder, nxrs-build's verb and arguments, and
//! the launcher's own settings key for the signing choice.

/// A game's iOS build goes into `<base>/nxrs-ios/<name>`, beside its `<base>/nxrs/<name>`.
pub const IOS_BUILDS_FOLDER: &str = "nxrs-ios";
/// What a finished iOS build has there: `<name>.ipa`.
pub const IPA_SUFFIX: &str = ".ipa";
/// `nxrs-build ios-identities`: the keychain's signing identities and whether it builds for iOS.
pub const IDENTITIES_ARG: &str = "ios-identities";
/// The newest layout of its answer this launcher reads.
pub const IDENTITIES_FORMAT: u64 = 1;
/// `--target ios`, then `--sign <sha1>|none`, last on a build's arguments.
pub const TARGET_ARGS: [&str; 2] = ["--target", "ios"];
pub const SIGN_ARG: &str = "--sign";
/// `--sign none`, and the saved choice "don't sign".
pub const SIGN_NONE: &str = "none";
/// `library.json`: `"iosSigning": {"identity": "<SHA-1>" | "none", "hidden": ["<SHA-1>", …]}`,
/// written only when something is chosen or hidden.
pub const SETTINGS_KEY: &str = "iosSigning";
pub const KEY_IDENTITY: &str = "identity";
pub const KEY_HIDDEN: &str = "hidden";
/// In the same object: `"form": "folder" | "app"` (which form Build > iOS makes; absent: asked) and
/// `"gamesDir": "<folder>"` (the Games drive a game folder is copied to; absent: not copied).
pub const KEY_FORM: &str = "form";
pub const KEY_GAMES_DIR: &str = "gamesDir";
pub const FORM_FOLDER: &str = "folder";
pub const FORM_APP: &str = "app";
/// `--ios-layout folder`, after `--target ios`: the game folder for the mobile launcher (launcher
/// contract v2, "iOS game folders"); the app form passes nothing.
pub const LAYOUT_ARGS: [&str; 2] = ["--ios-layout", "folder"];
/// What a finished folder build has in its iOS folder: `<name>.nxrsgame/game.json`.
pub const FOLDER_SUFFIX: &str = ".nxrsgame";
pub const GAME_JSON: &str = "game.json";
/// The library entry's background, copied into the folder on the Games drive under this name.
pub const BACKGROUND: &str = "background.jpg";
/// A copy to the Games drive is written under `<name>.nxrsgame.part` and renamed when complete.
pub const PART_SUFFIX: &str = ".part";
/// The folder that was there, moved aside while the read-back copy takes its place, then removed.
pub const OLD_SUFFIX: &str = ".old";
/// `nxrs-build ios-resign <folder> --sign <sha1>`: a folder's code signed again.
pub const RESIGN_ARG: &str = "ios-resign";
/// Settings' rail entry (the sixth, shown only when the engine builds for iOS).
pub const SETTINGS_TAB: usize = 5;
/// The first build's question has a button per identity up to this many; more are chosen in Settings.
pub const ASK_BUTTONS: usize = 2;
/// A fingerprint is shown by this many of its first and last digits.
pub const SHORT_DIGITS: usize = 4;
