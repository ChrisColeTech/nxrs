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

/// Build > iOS: which form, asked once (Settings > iOS changes it).
pub const FORM_HEADING: &str = "Build {} for iOS as a game folder or as an app?";
pub const FORM_TEXT: &str = "A game folder is played by nxrs mobile, the launcher on the iPad: it is copied to your games drive and holds the game's data, its code and its engine. An app (.ipa) is installed by itself. Your answer is remembered; File > Settings > iOS changes it.";
pub const FORM_FOLDER: &str = "Game folder (for nxrs mobile)";
pub const FORM_APP: &str = "App (.ipa)";
pub const FOLDER_NEEDS_SIGNING: &str = "A game folder cannot be unsigned: an iPad loads a game's code only when the team that signed nxrs mobile signed the code too. Choose a signing identity in File > Settings > iOS, or build the app (.ipa) instead.";
/// The confirm box for a game folder: the folder; then the Games drive, or that none is set.
pub const FOLDER_GOES_INTO: &str = "The game folder goes into {}";
pub const THEN_COPIED: &str = "and is then copied to {}";
pub const NOT_COPIED: &str =
    "No games drive is set (File > Settings > iOS): the folder stays there.";

/// Settings > iOS: the game folders.
pub const FOLDER_GROUP: &str = "Game folders";
pub const FOLDER_TIP: &str = "For nxrs mobile, the launcher on the iPad. Build > iOS can make a game folder instead of an app; the folder is copied to the games drive, which is the folder nxrs mobile is pointed at.";
pub const FORM_ROW: &str = "Build as";
pub const FORM_TIP: &str = "What Build > iOS makes. Not chosen: the next iOS build asks.";
pub const GAMES_ROW: &str = "Games drive";
pub const GAMES_TIP: &str = "The folder game folders are copied to after a build: a folder on the drive you plug into the iPad (for example its nxrs folder). Empty: a game folder stays in the game's iOS folder.";
pub const SIGN_AGAIN: &str = "Sign again";
pub const SIGN_AGAIN_TIP: &str = "Signs the code of every game folder on the games drive again with the identity chosen above, without rebuilding: after a certificate was renewed, or when nxrs mobile says a game was refused.";
pub const DRIVE_UNSET: &str = "No games drive is set: game folders are not copied anywhere.";
/// The folder.
pub const DRIVE_MISSING: &str = "{} cannot be reached (is the drive connected?).";
/// The folder; how many.
pub const DRIVE_COUNT: &str = "{}: {} game folder(s).";
pub const DRIVE_EMPTY: &str = "There are no game folders in {}.";
pub const SIGN_AGAIN_NEEDS: &str =
    "Sign again needs a signing identity that can sign now and a games drive.";

/// A game folder's copy to the games drive, in the build's console.
pub const COPYING: &str = "Copying {} to {} ...";
pub const COPY_PHASE: &str = "Copying to the games drive";
pub const READING_BACK: &str = "Reading the copy back ...";
/// The file.
pub const COPY_DIFFERS: &str = "{} on the drive is not the file that was copied (read back and compared). The folder that was on the drive is as it was; check the drive";
pub const COPIED: &str = "Copied to {}";
pub const COPY_FAILED: &str = "The game folder was built, but not copied: {}";
pub const CANNOT_WRITE: &str = "{} cannot be written";
pub const FOLDER_DONE: &str = "iOS game folder complete: {}";
pub const FOLDER_JOB_DONE: &str = "iOS game folder complete";
pub const MISSING_FOLDER: &str =
    "nxrs-build finished, but the game folder is incomplete (no game.json).";
/// Sign again: each folder; the end (how many, the team); a refusal (the folder, what was said).
pub const RESIGN_OUTPUT: &str = "Sign again";
pub const RESIGNING: &str = "Signing {} again ...";
pub const RESIGNED: &str = "{} game folder(s) signed again as {}.";
pub const RESIGN_FAILED: &str = "{} was not signed: {}";
pub const NO_ANSWER: &str = "nxrs-build did not answer";
pub const RESIGN_JOB_DONE: &str = "Signed again";
pub const RESIGN_JOB_STOPPED: &str = "Sign again stopped";

/// The build's console and its end.
pub const OUTPUT: &str = "iOS build output";
pub const SIGNING_LINE: &str = "Signing: {}\n";
pub const UNSIGNED_SHORT: &str = "unsigned";
pub const NO_FOLDER: &str = "Cannot create the iOS build folder.";
pub const DONE: &str = "iOS build complete: {}";
pub const JOB_DONE: &str = "iOS build complete";
pub const MISSING_FILES: &str = "nxrs-build finished, but the iOS build is incomplete (no .ipa).";
