//! Relink host (owner, 2026-11-30): the selected game's code linked again with the current engine
//! (`nxrs-build relink`; for a psxrs game, the chosen `psxrs-build relink`) after a change to the
//! host, as a build job with its log. The library entry and the game's settings stay as they were;
//! a full build is what changes them.

use super::runs::BuildRun;
use super::{App, Outcome};
use crate::constants::{engine as e, words_build as b, words_relink as w, words_target as t};
use crate::model::args;
use crate::model::fill::fill;
use crate::model::game::Game;
use crate::model::path_text::{display, parent};
use crate::services::jobs::{Job, Spec, open_build_log};

impl App {
    /// Relink host is offered for `id`: an nxrs or psxrs game whose native build is there.
    pub fn offers_relink(&self, id: &str) -> bool {
        let engine = |g: &Game| g.nxrs() || g.psxrs();
        !self.demo && self.lib.find(id).is_some_and(engine) && self.facts_of(id).has_build
    }

    /// Why `id` cannot be relinked now (the entry's tooltip); None: it can. Whether a psxrs
    /// build's objects can be used, only psxrs-build can say: it checks every one when it runs.
    pub fn why_not_relink(&self, id: &str) -> Option<String> {
        let psxrs = self.lib.find(id).is_some_and(Game::psxrs);
        let problem = self.build_problem_of(id);
        let reason = if !self.offers_relink(id) {
            w::NO_BUILD
        } else if self.builder_busy() {
            t::OTHER_BUILD
        } else if self.is_running(id) {
            t::RUNNING
        } else if psxrs && !self.tools_checked {
            w::CHECKING
        } else if psxrs && problem.is_empty() {
            return (!self.tools.psxrs.relinks).then(|| w::NO_VERB.into());
        } else if !problem.is_empty() {
            return Some(problem);
        } else if !self.facts_of(id).relinkable {
            w::NO_RECORD
        } else {
            return None;
        };
        Some(reason.into())
    }

    /// Relinks the selected game; a refusal is said (a headless run ends with it).
    pub fn start_relink(&mut self) {
        let Some(game) = self.selected_game().cloned() else {
            return;
        };
        let started = match self.why_not_relink(&game.id) {
            Some(reason) => Err(reason),
            None => self.start_relink_job(game.clone()),
        };
        if let Err(err) = started {
            self.outcomes.push(Outcome::Smoke(false));
            let context = crate::constants::words_contexts::BUILD;
            self.message(context, w::CANNOT_START, &err, true);
            return;
        }
        self.console.clear();
        self.console
            .push(format!("Output: {}\n", display(&game.build_dir)));
        self.console.title = format!("{} — {}", w::OUTPUT, game.title);
        self.lib.console.visible = true;
        self.refresh_facts();
    }

    fn start_relink_job(&mut self, game: Game) -> Result<(), String> {
        let (program, env) = if game.psxrs() {
            (self.tools.psxrs.path.clone(), Vec::new())
        } else {
            (self.tools.nxrs_build.clone(), self.tools.environment())
        };
        let args = args::relink(&game);
        let log = open_build_log(&game.build_log())?;
        let spec = Spec {
            program: &program,
            args: &args,
            cwd: &parent(&program),
            env: &env,
            log: Some(log),
        };
        let job = Job::start(spec, self.notify.clone())
            .map_err(|err| format!("{}{err}", b::NOT_STARTED))?;
        self.build = Some(BuildRun {
            job,
            game,
            play: self.lib.play(),
            holds_dlc: false,
            target: super::runs::Target::Native,
            relink: true,
        });
        self.set_progress(e::STARTING, 0, 0);
        Ok(())
    }

    /// A relink's end: nothing of the library entry changes (the engine's own lines say why it
    /// was refused or failed).
    pub(super) fn finish_relink(&mut self, run: BuildRun, code: Option<i32>) {
        let ok = code == Some(0) && !run.job.cancelled();
        let detail = if run.job.cancelled() {
            w::CANCELLED.to_string()
        } else if ok {
            w::DONE.to_string()
        } else if run.game.psxrs() && code == Some(e::EXIT_BAD_ARGUMENTS) {
            // psxrs-build was replaced by one without the verb after it was checked
            w::NO_VERB.to_string()
        } else {
            fill(w::FAILED, &[&code.unwrap_or(-1).to_string()])
        };
        run.job.log_line(&detail);
        if run.game.psxrs() && !ok && !self.interactive {
            // no output panel in a headless run: the engine's reason is printed
            let mut lines = self.console.lines.iter().rev();
            let said = lines.find_map(|line| line.strip_prefix(e::PSXRS_ERROR));
            let said = said.filter(|_| code != Some(e::EXIT_BAD_ARGUMENTS));
            let reason = said.unwrap_or(&detail).to_string();
            self.message(crate::constants::words_contexts::BUILD, "", &reason, true);
        }
        self.console.push(format!("\n{detail}"));
        self.console.title = if ok {
            w::OUTPUT_COMPLETE
        } else {
            w::OUTPUT_STOPPED
        }
        .into();
        self.bar = None;
        self.job_label = if ok { w::JOB_DONE } else { w::JOB_STOPPED }.into();
        self.refresh_facts();
        if self.closing {
            self.close_now = true;
        }
        self.outcomes.push(Outcome::Smoke(ok));
    }
}
