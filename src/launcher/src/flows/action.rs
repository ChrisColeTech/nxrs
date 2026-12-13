//! Every user command: menus, context menus, shortcuts, card buttons and command-line flags produce
//! these, and `dispatch` handles them (the Qt `QAction`s).

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    AddGame,
    AddFolder,
    ImportBuildPick,
    Settings(usize),
    Exit,
    /// Play: asks Native or Web (the target chooser)
    Play,
    Stop,
    /// Build: asks Native or Web (the target chooser)
    Build,
    /// Relink host: the native build's code linked again with the current engine, nothing compiled
    Relink,
    /// the chooser's answers: the native build started from this PC, the native build made
    PlayNative,
    BuildNative,
    /// a build for the browser: `--target web` into the game's web folder
    BuildWeb,
    /// the chooser's iOS: shows what the build will be signed with (or asks, or says why not)
    BuildIos,
    /// that box's Build: `--target ios --sign <the saved choice>` into the game's iOS folder
    BuildIosSigned,
    /// the first iOS build's answer, remembered: an identity's SHA-1, or `none`; then the build
    IosSign(String),
    /// Build > iOS's first question, remembered: `folder` (for nxrs mobile) or `app`; then on
    IosForm(String),
    /// Settings > iOS > Sign again: every game folder of the Games drive signed again
    IosSignAgain,
    /// the web build served locally, opened in a Chromium browser
    PlayWeb,
    Properties(usize),
    InstallDlc,
    InstallUpdates,
    RemoveGame,
    InstallKeys,
    OpenKeysFolder,
    ViewMode(i64),
    ToggleFilters,
    ToggleBackground,
    Refresh,
    ViewConsole,
    ToggleConsole,
    About,
    /// a web page in the default browser (About's Website and GitHub)
    OpenUrl(String),
    OpenBuildFolder,
    OpenSaveFolder,
    ViewGameLog,
    OpenBuildLog,
    ClearConsole,
    ToolPopup,
    Select(String),
    Activate,
    CardPrimary(String),
    CardProperties(String),
    CardActivate(String),
    /// answers of question boxes
    /// the game's id, and whether its build is deleted too (its saves kept first)
    ConfirmRemove(String, bool),
    ConfirmClose,
}

/// What a command-line run waits for.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Smoke(bool),
    Dlc(bool, String),
    Update(bool, String),
}

/// Why a DLC sync runs: what its end says and does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DlcReason {
    Installed,
    Built,
    Play,
    Changed,
}
