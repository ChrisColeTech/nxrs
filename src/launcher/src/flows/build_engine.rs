//! Which engine builds a game (LAUNCH-ENGINES): nxrs-build, or psxrs-build for a psxrs entry (its
//! package or folder was psxrs's at import); the program, arguments, environment and log of its
//! build, and why it cannot build. One build job flow serves both.

use super::App;
use super::runs::Target;
use crate::constants::{words_build as w, words_ios as wi, words_target as wt, words_web as ww};
use crate::model::game::Game;
use crate::model::web_build::web_dir;
use crate::model::{args, ios_build};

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

    /// Where a build to `to` goes, its console's heading, and what is said when its folder cannot
    /// be made.
    pub(super) fn build_place(game: &Game, to: Target) -> (String, &'static str, &'static str) {
        match to {
            Target::Native => (game.build_dir.clone(), w::OUTPUT, w::NO_FOLDER),
            Target::Web => (web_dir(game), ww::OUTPUT, ww::NO_FOLDER),
            Target::Ios => (ios_build::ios_dir(game), wi::OUTPUT, wi::NO_FOLDER),
        }
    }

    /// Why `next` has no build to `to` at all, or may not start one now: a psxrs entry has only
    /// its Windows program; an iOS build needs a signing choice it may use (`ios_refusal`).
    pub(super) fn target_refusal(&self, next: &Game, to: Target) -> Option<String> {
        match to {
            Target::Native => None,
            Target::Web => next.psxrs().then(|| wt::NO_WEB_PSXRS.into()),
            Target::Ios => self.ios_refusal(next),
        }
    }

    /// `next`'s build: psxrs-build's (`args::build_psxrs`, no keys) for a psxrs entry, else
    /// nxrs-build's: native, for the browser, or for iOS with the signing choice.
    pub(super) fn build_command(&self, next: &Game, to: Target) -> BuildCommand {
        let (keys, have_keys, jobs) = (&self.tools.keys, self.tools.keys_exist(), self.lib.jobs);
        if next.psxrs() {
            return BuildCommand {
                program: self.tools.psxrs.path.clone(),
                args: args::build_psxrs(next, jobs),
                env: Vec::new(),
                log: next.build_log(),
            };
        }
        let (log, args) = match to {
            Target::Web => {
                let a = args::build_web(next, keys, have_keys, jobs);
                (Self::web_build_log(next), a)
            }
            Target::Ios => {
                // checked before (`ios_refusal`); never another identity, never a silent "none"
                let sign = self.ios_use().sign_arg().unwrap_or_default();
                let form = self.lib.ios.form;
                let a = ios_build::args(next, (keys, have_keys), jobs, &sign, form);
                (ios_build::build_log(next), a)
            }
            Target::Native => (next.build_log(), args::build(next, keys, have_keys, jobs)),
        };
        BuildCommand {
            program: self.tools.nxrs_build.clone(),
            args,
            env: self.tools.environment(),
            log,
        }
    }
}
