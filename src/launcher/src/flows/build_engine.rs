//! Which engine builds a game (LAUNCH-ENGINES): nxrs-build, or psxrs-build for a psxrs entry (its
//! package or folder was psxrs's at import); the program, arguments, environment and log of its
//! build, and why it cannot build. One build job flow serves both.

use super::App;
use crate::model::args;
use crate::model::game::Game;

/// A build's process: the program, its arguments and environment, and the log file it writes to.
pub(super) struct BuildCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub log: String,
}

impl App {
    /// Why `game`'s engine cannot build here; empty when it can (its program was found).
    pub fn build_problem(&self, game: &Game) -> String {
        if game.psxrs() {
            self.tools.psxrs.problem()
        } else {
            self.tools.problem()
        }
    }
    /// The same for a library entry by its id (nxrs-build's when there is no such entry).
    pub fn build_problem_of(&self, id: &str) -> String {
        self.lib
            .find(id)
            .map_or_else(|| self.tools.problem(), |g| self.build_problem(g))
    }

    /// `next`'s build: psxrs-build's (`args::build_psxrs`, no keys) for a psxrs entry, else
    /// nxrs-build's, native or (`web`) for the browser.
    pub(super) fn build_command(&self, next: &Game, web: bool) -> BuildCommand {
        let (keys, have_keys, jobs) = (&self.tools.keys, self.tools.keys_exist(), self.lib.jobs);
        if next.psxrs() {
            return BuildCommand {
                program: self.tools.psxrs.path.clone(),
                args: args::build_psxrs(next, jobs),
                env: Vec::new(),
                log: next.build_log(),
            };
        }
        let (log, args) = if web {
            let a = args::build_web(next, keys, have_keys, jobs);
            (Self::web_build_log(next), a)
        } else {
            (next.build_log(), args::build(next, keys, have_keys, jobs))
        };
        BuildCommand {
            program: self.tools.nxrs_build.clone(),
            args,
            env: self.tools.environment(),
            log,
        }
    }
}
