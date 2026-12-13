//! The game-folder form of an iOS build (launcher contract v2, "iOS game folders"): the form asked
//! once and remembered, the folder copied to the Games drive after its build, and Settings > iOS's
//! Sign again. The copy and the signing run on a thread of their own (`services::ios_folders`);
//! their `Step`s are drained each frame into the console and the status bar.

use super::runs::BuildRun;
use super::{App, Outcome};
use crate::constants::{words_build as wb, words_contexts as ctx, words_ios as w};
use crate::model::fill::fill;
use crate::model::ios_build::{folder, game_json};
use crate::model::ios_form::Form;
use crate::model::ios_signing::Use;
use crate::model::path_text::display;
use crate::services::files;
use crate::services::ios_folders::{self, Step};
use std::sync::mpsc::channel;

/// Which task on the Games drive is running: its words for the end.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum DriveTask {
    /// after a folder build; the build's own outcome is reported when it ends
    Copy,
    Resign,
}

impl App {
    /// The form's answer (`folder` or `app`): remembered, then Build > iOS goes on.
    pub fn choose_ios_form(&mut self, token: &str) {
        let form = Form::from_token(token);
        if form == Form::Unset {
            return;
        }
        self.lib.ios.form = form;
        self.save();
        self.ask_ios_build();
    }

    /// A game folder is signed or it is nothing an iPad loads: why a folder build may not start
    /// with the choice "Don't sign".
    pub(super) fn folder_refusal(&self) -> Option<String> {
        let unsigned = matches!(self.ios_use(), Use::Unsigned);
        (self.lib.ios.form == Form::Folder && unsigned).then(|| w::FOLDER_NEEDS_SIGNING.into())
    }

    /// A folder build's end: `game.json` checked, then the copy to the Games drive when one is set.
    pub(super) fn finish_folder_build(&mut self, run: BuildRun, code: Option<i32>) {
        let made = folder(&run.game);
        let done = code == Some(0) && files::is_file(&game_json(&run.game));
        let games_dir = self.lib.ios.games_dir.clone();
        let copy = done && !run.job.cancelled() && !games_dir.is_empty() && !self.closing;
        let background = run.game.background.clone();
        let complete = fill(w::FOLDER_DONE, &[&display(&made)]);
        self.finish_beside(
            run,
            code,
            done,
            (complete, w::MISSING_FOLDER, w::FOLDER_JOB_DONE),
        );
        if !copy {
            return;
        }
        // with a copy to come, the run's outcome (just reported) waits for it
        self.outcomes.pop();
        self.drive_pending = true;
        let (tx, rx) = channel();
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            let say = |step: Step| {
                let _ = tx.send(step);
                notify();
            };
            let end = ios_folders::copy_to_drive(&made, &games_dir, &background, &say);
            say(Step::Done(end.map(|at| fill(w::COPIED, &[&display(&at)]))));
        });
        self.drive_rx = Some((DriveTask::Copy, rx));
        self.set_progress(w::COPY_PHASE, 0, 0);
    }

    /// Settings > iOS > Sign again: every game folder of the Games drive, with the chosen identity.
    pub fn sign_folders_again(&mut self) {
        let games_dir = self.lib.ios.games_dir.clone();
        let (sha1, team) = match self.ios_use() {
            Use::Sign(i) => (i.sha1.clone(), i.team()),
            _ => (String::new(), String::new()),
        };
        if sha1.is_empty() || games_dir.is_empty() || self.drive_rx.is_some() || self.builder_busy()
        {
            self.message(ctx::BUILD, w::SIGN_AGAIN, w::SIGN_AGAIN_NEEDS, true);
            return;
        }
        self.console.clear();
        self.console.title = w::RESIGN_OUTPUT.into();
        let (tx, rx) = channel();
        let (program, env, notify) = (
            self.tools.nxrs_build.clone(),
            self.tools.environment(),
            self.notify.clone(),
        );
        std::thread::spawn(move || {
            let say = |step: Step| {
                let _ = tx.send(step);
                notify();
            };
            let end = ios_folders::resign_all(&program, &env, &games_dir, &sha1, &say);
            say(Step::Done(
                end.map(|n| fill(w::RESIGNED, &[&n.to_string(), &team])),
            ));
        });
        self.drive_rx = Some((DriveTask::Resign, rx));
        self.set_progress(w::RESIGN_OUTPUT, 0, 0);
    }

    /// A task on the Games drive is running (a second one waits; Sign again is disabled).
    pub fn drive_busy(&self) -> bool {
        self.drive_rx.is_some()
    }

    /// Each frame: what the task said since the last one.
    pub(super) fn drain_drive(&mut self) {
        let Some((task, rx)) = self.drive_rx.as_ref() else {
            return;
        };
        let task = *task;
        let steps: Vec<Step> = rx.try_iter().collect();
        for step in steps {
            match step {
                Step::Line(line) => self.console.push(line),
                Step::Progress(done, total) => {
                    let mb = |n: u64| (n >> 20) as i64;
                    let phase = if task == DriveTask::Copy {
                        w::COPY_PHASE
                    } else {
                        w::RESIGN_OUTPUT
                    };
                    self.set_progress(phase, mb(done), mb(total));
                }
                Step::Done(end) => self.drive_done(task, end),
            }
        }
    }

    fn drive_done(&mut self, task: DriveTask, end: Result<String, String>) {
        self.drive_rx = None;
        self.bar = None;
        let ok = end.is_ok();
        let (done, stopped) = match task {
            DriveTask::Copy => (w::FOLDER_JOB_DONE, wb::JOB_STOPPED),
            DriveTask::Resign => (w::RESIGN_JOB_DONE, w::RESIGN_JOB_STOPPED),
        };
        self.job_label = if ok { done } else { stopped }.into();
        let line = match (&end, task) {
            (Ok(line), _) => line.clone(),
            (Err(why), DriveTask::Copy) => fill(w::COPY_FAILED, &[why]),
            (Err(why), DriveTask::Resign) => why.clone(),
        };
        self.console.push(format!("\n{line}"));
        if !ok {
            let title = match task {
                DriveTask::Copy => w::COPY_PHASE,
                DriveTask::Resign => w::SIGN_AGAIN,
            };
            self.message(ctx::BUILD, title, &line, true);
        }
        if task == DriveTask::Copy && self.drive_pending {
            // the folder build's outcome, held back for its copy
            self.drive_pending = false;
            self.outcomes.push(Outcome::Smoke(ok));
        }
    }
}
