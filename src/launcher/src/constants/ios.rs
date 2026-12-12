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
/// Settings' rail entry (the sixth, shown only when the engine builds for iOS).
pub const SETTINGS_TAB: usize = 5;
/// The first build's question has a button per identity up to this many; more are chosen in Settings.
pub const ASK_BUTTONS: usize = 2;
/// A fingerprint is shown by this many of its first and last digits.
pub const SHORT_DIGITS: usize = 4;
