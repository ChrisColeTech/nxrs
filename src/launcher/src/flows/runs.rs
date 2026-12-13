//! The engine runs the main window keeps: a build, an update check, a DLC sync (one of each at most).

use crate::model::game::Game;
use crate::model::game_update::GameUpdate;
use crate::model::play::PlaySettings;
use crate::services::jobs::Job;

/// What a build makes: the native program, or a version beside it that leaves the native build
/// and the library entry as they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Native,
    /// `--target web`, into the game's web folder
    Web,
    /// `--target ios --sign <sha1>|none`, into the game's iOS folder
    Ios,
}

pub struct BuildRun {
    pub job: Job,
    /// the game as it was handed to the build (its layout resolved)
    pub game: Game,
    pub play: PlaySettings,
    /// the engine said the package also holds add-on content
    pub holds_dlc: bool,
    pub target: Target,
    /// Relink host (`relink`): the code linked again; the library entry is not touched
    pub relink: bool,
}

pub struct ProbeRun {
    pub job: Job,
    pub game_id: String,
    pub found: Vec<GameUpdate>,
    pub errors: Vec<String>,
}

pub struct DlcRun {
    pub job: Job,
    pub game_id: String,
    pub errors: Vec<String>,
}
