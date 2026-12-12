//! Build and Play answered Web (docs/35 W5, one Play and one Build since W5b): the build runs like any
//! other through contract v2 (`--target web`, into the game's web folder); Play serves that folder from
//! the launcher's own web server and opens it in a Chromium browser.

use super::runs::{BuildRun, Target};
use super::{App, Outcome};
use crate::constants::{web as c, words_build as w, words_web as ww};
use crate::model::fill::fill;
use crate::model::game::Game;
use crate::model::path_text::join;
use crate::model::web_build::{imported_page, page_parts, web_dir};
use crate::services::browser;
use crate::services::web_serve::{self, WebServer};

impl App {
    pub fn start_web_build(&mut self) {
        self.start_build_kind(Target::Web);
    }

    /// The engine's log of a web build, in its web folder.
    pub(super) fn web_build_log(g: &Game) -> String {
        join(
            &web_dir(g),
            &format!("{}{}", g.output_name, c::BUILD_LOG_SUFFIX),
        )
    }

    /// A web build's end: its folder checked; the native build and the library entry stay as they were.
    pub(super) fn finish_web_build(&mut self, run: BuildRun, code: Option<i32>) {
        let done = code == Some(0) && web_serve::has_web_build(&web_dir(&run.game));
        let words = (ww::DONE.to_string(), ww::MISSING_FILES, ww::JOB_DONE);
        self.finish_beside(run, code, done, words);
    }

    /// The end of a build beside the native one (web, iOS): `done` says its files are there; the
    /// words are its (complete, incomplete, status bar) lines.
    pub(super) fn finish_beside(
        &mut self,
        run: BuildRun,
        code: Option<i32>,
        done: bool,
        (complete, missing, job_done): (String, &str, &str),
    ) {
        let detail = if run.job.cancelled() {
            w::CANCELLED.to_string()
        } else if code != Some(0) {
            fill(w::FAILED, &[&code.unwrap_or(-1).to_string()])
        } else if done {
            complete
        } else {
            missing.to_string()
        };
        let ok = done && !run.job.cancelled();
        run.job.log_line(&detail);
        self.console.push(format!("\n{detail}"));
        self.console.title = if ok {
            w::OUTPUT_COMPLETE
        } else {
            w::OUTPUT_STOPPED
        }
        .into();
        self.bar = None;
        self.job_label = if ok { job_done } else { w::JOB_STOPPED }.into();
        self.refresh_facts();
        if self.closing {
            self.close_now = true;
        }
        self.outcomes.push(Outcome::Smoke(ok));
    }

    /// Play > Web can run: a finished web build and a browser that can play it.
    pub fn can_play_web(&self, id: &str) -> bool {
        !self.demo && self.tools.browser.is_some() && self.facts_of(id).web_build
    }

    /// Serves the selected game's web build (the server starts at the first Play) and opens it.
    pub fn play_in_browser(&mut self) {
        let Some(id) = self.selected_id() else { return };
        let (Some(game), Some(b)) = (self.lib.find(&id).cloned(), self.tools.browser.clone())
        else {
            return;
        };
        if !self.can_play_web(&id) {
            return;
        }
        match self
            .serve(&game)
            .and_then(|url| browser::open(&b, &url).map(|_| url))
        {
            Ok(url) => self.job_label = fill(ww::OPENED, &[&b.name, &url]),
            Err(err) => {
                let play = crate::constants::words_contexts::PLAY;
                self.message(play, ww::NOT_SERVED_TITLE, &err, true)
            }
        }
    }

    /// Mounts the game's web folder on the server (started now if it is not running); its address.
    fn serve(&mut self, game: &Game) -> Result<String, String> {
        let page = imported_page(game);
        let mount = match page {
            Some(p) => web_serve::open_site(p),
            None => web_serve::open_build(&web_serve::played_web_dir(game)).map(|(_, m)| m),
        };
        let mut mount = mount.map_err(|e| format!("{}{e}", ww::BAD_BUILD))?;
        // the page's run-time shaders are translated by the engine the launcher builds with
        if page.is_none() {
            mount.translator = self.tools.nxrs_build.clone();
        }
        if self.web_server.is_none() {
            let server = WebServer::start(web_serve::wanted_port())?;
            if let Some(note) = server.moved_note() {
                self.console.push(note);
            }
            self.web_server = Some(server);
        }
        match &self.web_server {
            Some(s) if page.is_some() => {
                let query = page_parts(&game.web_build).1;
                s.mount_site(&game.output_name, mount, query)
            }
            Some(s) => s.mount(&game.output_name, mount),
            None => Err(ww::NO_SERVER.into()),
        }
    }
}
