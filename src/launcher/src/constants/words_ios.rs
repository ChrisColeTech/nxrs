//! What Settings > iOS and an iOS build say. Only what the launcher knows: which identities the
//! keychain holds, whose team each certificate names, when it expires, and what was chosen.

pub const TAB: &str = "iOS";
pub const SIGNING_GROUP: &str = "Signing";
pub const SIGNING_TIP: &str = "The identity every iOS build is signed with. The choice is kept by the certificate's SHA-1 fingerprint, never by its name, and the launcher never picks one for you.";
pub const IDENTITY_ROW: &str = "Signing identity";
pub const IDENTITY_TIP: &str = "Each identity is shown by the team its certificate names (the team's name and ID), then the certificate's own name, then the day it expires. Read the team: a certificate's name can carry another team's e-mail address or a person's name.";
pub const UNSIGNED: &str = "Don't sign (unsigned .ipa)";
pub const NOT_CHOSEN: &str = "Not chosen";
/// The team, the certificate's name, its state.
pub const LABEL: &str = "{} — {} — {}";
pub const EXPIRES: &str = "expires {}";
pub const EXPIRED: &str = "expired {}";
pub const NOT_VALID: &str = "not valid for signing";
/// The fingerprint's ends.
pub const GONE: &str = "Not in the keychain ({})";
pub const REFRESH: &str = "Refresh";
pub const REFRESHING: &str = "Reading the keychain…";

pub const LIST_GROUP: &str = "Identities";
pub const LIST_TIP: &str = "Every code-signing identity in your keychains. Never use hides one from the choice above and from the question an iOS build asks; nothing is removed from the keychain, and Use again brings it back. Apply saves these marks.";
pub const NEVER_USE: &str = "Never use";
pub const USE_AGAIN: &str = "Use again";
/// A button's accessible name: its verb, the team, the certificate's name.
pub const BUTTON_NAME: &str = "{} {}, {}";
/// The certificate's name, its state.
pub const DETAIL: &str = "{} · {}";
pub const HIDDEN: &str = "Hidden ({})";
pub const NO_OTHERS: &str = "No identities to choose from.";

/// The status line under the select.
pub const STATUS_UNSET: &str = "Nothing is chosen yet: the first iOS build asks.";
pub const STATUS_UNSIGNED: &str =
    "iOS builds are not signed: a sideloading tool signs the .ipa when it installs it.";
/// The team, the certificate's name, the day.
pub const STATUS_SIGNED: &str = "iOS builds are signed as {} with “{}”, which expires {}.";
pub const STATUS_EXPIRED: &str = "The chosen identity, {} “{}”, expired on {}. {}";
/// The team, the certificate's name, the keychain's reason.
pub const STATUS_INVALID: &str = "The chosen identity, {} “{}”, is not valid for signing{}. {}";
pub const STATUS_GONE: &str = "The chosen identity ({}) is no longer in the keychain. {}";
pub const STOPS: &str = "iOS builds stop until you choose another.";
pub const STATUS_NONE: &str = "No signing identity was found in the keychain: an iOS build can only be unsigned. Create one in Xcode (Settings > Accounts > Manage Certificates), then press Refresh.";

/// The Build chooser with iOS: its heading, the sentence added to its text, the third button.
pub const BUILD_HEADING: &str = "Build {} natively, for the web or for iOS?";
pub const BUILD_TEXT: &str = " iOS builds the .ipa into its iOS folder.";
pub const IOS: &str = "iOS";
pub const NO_IOS_PSXRS: &str =
    "No iOS version: psxrs-build builds this game as a Windows program only, for now.";

/// iOS pressed: what the build will use, and the way to change it.
pub const CONFIRM_HEADING: &str = "Build {} for iOS?";
/// The team; then the certificate's name and its state.
pub const SIGNING_AS: &str = "Signing as {}";
pub const SIGNING_WITH: &str = "“{}”, {}.";
pub const CONFIRM_UNSIGNED: &str =
    "Unsigned: a sideloading tool signs the .ipa when it installs it.";
/// The folder.
pub const GOES_INTO: &str = "The .ipa goes into {}";
pub const CHANGE: &str = "Change signing…";
pub const BUILD: &str = "Build";

/// The first iOS build: nothing is chosen yet.
pub const ASK_HEADING: &str = "How should iOS builds be signed?";
pub const ASK_TEXT: &str = "Nothing is chosen yet. Your answer is remembered for every iOS build; File > Settings > iOS changes it.";
pub const ASK_MANY: &str =
    "Choose the identity in Settings: there are more than fit here, or two of one team.";
pub const ALL_HIDDEN: &str =
    "Every identity in the keychain is marked Never use (File > Settings > iOS).";
pub const ASK_UNSIGNED: &str = "Don't sign: a sideloading tool signs the .ipa when it installs it.";
pub const DONT_SIGN: &str = "Don't sign";
pub const IN_SETTINGS: &str = "Choose in Settings…";

/// The build that does not start.
pub const CANNOT_BUILD: &str = "Cannot build for iOS";
pub const CHOOSE_ANOTHER: &str = " Choose another in File > Settings > iOS.";
pub const NOT_CHOSEN_YET: &str = "No signing choice is saved for iOS builds: choose an identity, or Don't sign, in File > Settings > iOS.";
pub const NO_IOS_ENGINE: &str = "This nxrs-build does not build for iOS.";

/// The build's console and its end.
pub const OUTPUT: &str = "iOS build output";
pub const SIGNING_LINE: &str = "Signing: {}\n";
pub const UNSIGNED_SHORT: &str = "unsigned";
pub const NO_FOLDER: &str = "Cannot create the iOS build folder.";
pub const DONE: &str = "iOS build complete: {}";
pub const JOB_DONE: &str = "iOS build complete";
pub const MISSING_FILES: &str = "nxrs-build finished, but the iOS build is incomplete (no .ipa).";
