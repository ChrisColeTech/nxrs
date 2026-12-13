//! nxrs-build's launcher contract and the names the build folder uses.

pub const ENGINE_NXRS: &str = "nxrs";
/// `<name>_build*\nxrs.link.json`: written by a full build once it linked; `nxrs-build relink`
/// links the game again from it (Relink host).
pub const BUILD_FOLDER_SUFFIX: &str = "_build";
pub const LINK_RECORD: &str = "nxrs.link.json";
/// A build goes into `<source folder or Build location>\nxrs\<name>` (owner, 2026-11-26).
pub const BUILDS_FOLDER: &str = "nxrs";
/// The layout before: `<source folder>\SwitchRecomp Builds\<name> [nxrs]` (moved by the migration).
pub const LEGACY_BUILDS: &str = "SwitchRecomp Builds";
pub const LEGACY_SUFFIX: &str = " [nxrs]";
pub const NXRS_BUILD_NAME: &str = "nxrs-build";
/// The second engine (psxrs docs/03): its program, its release folder beside the launcher, its
/// development variable, and the `engine` its library entries carry.
pub const PSXRS_BUILD_NAME: &str = "psxrs-build";
pub const PSXRS_BUNDLED: &str = "psxrs-engine";
pub const ENV_PSXRS_BUILD: &str = "PSXRS_BUILD";
pub const ENGINE_PSXRS: &str = "psxrs";
/// What psxrs-build reads: a package by its magic (`\x7FCNT`, or `\x7FFIH` around one), or a game
/// folder by these files.
pub const PSXRS_PACKAGE_MAGICS: [&[u8]; 2] = [b"\x7FCNT", b"\x7FFIH"];
pub const PSXRS_FOLDER_FILES: [[&str; 2]; 2] = [
    ["eboot.bin", "sce_sys/param.sfo"],
    ["app0", "sce_sys/param.json"],
];
/// In a psxrs build's data folder (`<name>_data`, its package): the lifted program and the manifest.
pub const PSXRS_IMAGE: &str = "lift-image.exe";
pub const PSXRS_MANIFEST: &str = "manifest.json";
/// What psxrs-build starts an error's line with.
pub const PSXRS_ERROR: &str = "psxrs-build: ";
/// An engine's exit code for arguments it does not take, a verb it does not have among them.
pub const EXIT_BAD_ARGUMENTS: i32 = 2;
/// The release folder beside the launcher that holds nxrs-build and `engine.json`.
pub const BUNDLED_FOLDER: &str = "nxrs-engine";
pub const MANIFEST: &str = "engine.json";
/// `NXRS_BUILD`: a development nxrs-build (a file or its folder).
pub const ENV_NXRS_BUILD: &str = "NXRS_BUILD";
/// `NXRS_DATA_DIR`: the launcher's data folder instead of `%LOCALAPPDATA%\nxrs` (development, tests).
pub const ENV_DATA_DIR: &str = "NXRS_DATA_DIR";
pub const ENV_KEYS: &str = "NXRS_PROD_KEYS";
/// The 3DS dumps (`.3ds`, `.cia`, `.cxi`, `.app`): their card comes from `nxrs-build smdh`.
pub const SUFFIXES_3DS: [&str; 4] = ["3ds", "cia", "cxi", "app"];
/// The Switch packages whose card comes from `nxrs-build icon` (a NUP has no control icon: the call
/// says so and the game is added without a cover).
pub const SUFFIXES_SWITCH: [&str; 3] = ["nsp", "xci", "nup"];
/// The Switch packages that need prod.keys to be read or built: adding or building one without
/// keys opens Keys > Install keys first.
pub const SUFFIXES_KEYED: [&str; 2] = ["nsp", "xci"];
/// `nxrs-build icon` prints the package's title on this line.
pub const ICON_TITLE: &str = "TITLE\t";
/// `nxrs-build smdh` writes a 3DS source's SMDH into `<temp>\nxrs-cards\<entry id>.smdh`; adding
/// the game copies it into the artwork folder.
pub const CARDS_FOLDER: &str = "nxrs-cards";
pub const DATA_FOLDER: &str = "nxrs";
pub const LIBRARY_FILE: &str = "library.json";
pub const QT_BACKUP: &str = "library.qt-backup";
pub const KEYS_FILE: &str = "keys/prod.keys";
pub const LEGACY_FOLDERS: [&str; 2] = [
    "RecompLauncher/RecompLauncher",
    "RecompLauncher/SwitchRecompLauncher",
];
/// The player's files of a removed game wait in `<data folder>\saves\<title id>` (kept_saves).
pub const SAVES_FOLDER: &str = "saves";
/// The player's folders in a data folder (saves, SD card, cheats), and the build's mods folder.
pub const PLAYER_FOLDERS: [&str; 3] = ["save", "sdmc", "cheats"];
pub const MODS_FOLDER: &str = "mods";
pub const NPDM: &str = "exefs/main.npdm";
/// macOS: the engine keeps a game's save in `<data folder>/games/<title id>/save`, outside the build
/// (`save_home`; the engine's `savehome`).
pub const GAMES_FOLDER: &str = "games";
pub const SAVE_FOLDER: &str = "save";
pub const NOT_A_BUILD: &str = "Not deleted: this folder is not a build of this game, or it holds the \
                               game's package: ";
/// Before the migration's first write, the library file is copied here (once).
pub const PRE_LAYOUT_BACKUP: &str = "library.pre-layout.json";
/// Covers and backgrounds are copied into `<data folder>\artwork\<entry id>-<kind>.<ext>`.
pub const ARTWORK_FOLDER: &str = "artwork";
/// The kinds, in the copies' names: the cover first.
pub const ART_KINDS: [&str; 2] = ["cover", "background"];
/// Before the start's first artwork repoint, the library file is copied here (once).
pub const PRE_ARTWORK_BACKUP: &str = "library.pre-artwork.json";

/// macOS: a built game is the bundle `<name>.app`; the loader runs from `Contents/MacOS` inside it,
/// with its code module and data folder beside it. Other targets put the loader in the build folder.
#[cfg(target_os = "macos")]
pub const BUNDLE_SUFFIX: &str = ".app";
#[cfg(target_os = "macos")]
pub const BUNDLE_CONTENTS: &str = "Contents";
#[cfg(target_os = "macos")]
pub const BUNDLE_MACOS_DIR: &str = "MacOS";
#[cfg(target_os = "macos")]
pub const BUNDLE_EXECUTABLE_DIR: &str = "Contents/MacOS";
#[cfg(windows)]
pub const EXECUTABLE_SUFFIX: &str = ".exe";
#[cfg(not(windows))]
pub const EXECUTABLE_SUFFIX: &str = "";
#[cfg(windows)]
pub const MODULE_SUFFIX: &str = "_code.dll";
#[cfg(target_os = "macos")]
pub const MODULE_SUFFIX: &str = "_code.dylib";
#[cfg(all(not(windows), not(target_os = "macos")))]
pub const MODULE_SUFFIX: &str = "_code.so";

/// The `@progress` stages and what the launcher calls them.
pub const STAGES: [(&str, &str); 9] = [
    ("open", "Opening the game"),
    // psxrs-build's (its docs/03)
    ("load", "Opening the game"),
    ("generate", "Writing native C"),
    ("analyze", "Analyzing ARM64 code"),
    ("translate", "Generating native C"),
    ("compile", "Compiling native code"),
    ("link", "Linking native module"),
    ("shaders", "Translating shaders"),
    ("data", "Preparing game data"),
];
pub const STARTING: &str = "Starting recompiler";
pub const STOPPING: &str = "Stopping build processes";
pub const PACKAGE_DLC_LINE: &str = "DLC: this package also holds add-on content";
pub const DLC_ERROR: &str = "DLC error: ";
pub const UPDATE_ERROR: &str = "UPDATE error: ";
/// Covers found in a native build's data folder, in this order (a 3DS build stages its SMDH as
/// `control.smdh`; the artwork decoder reads its icon by the SMDH magic).
pub const BUILD_ICONS: [&str; 4] = [
    "icon.jpg",
    "icon.png",
    "icon_AmericanEnglish.dat",
    "control.smdh",
];
/// The engine's own folders, in a game's data folder.
pub const NACP: &str = "control.nacp";
pub const NACP_VERSION_AT: u64 = 0x3060;
pub const DLC_MANIFEST: &str = "dlc.manifest";
/// What the build's extracted RomFS was made from (the old marker's text): the package, the update.
pub const ROMFS_SOURCE: &str = "romfs.source";
/// The in-place markers of builds made before the build carried its data (read from the package).
pub const ROMFS_NUP: &str = "romfs.nup";
pub const ROMFS_NSP: &str = "romfs.nsp";
pub const PROGRAM_STORE: &str = ".nxrs";
pub const PROGRAM_MANIFEST: &str = "programs.json";
pub const PROGRAM_RESOURCES: &str = "Contents/Resources";
pub const PROGRAM_CONTENT: &str = "content";
pub const PROGRAM_PROTECTED: &str =
    "This build holds multiple programs or recovery data. Keep the entire folder: ";
