//! Build answered iOS (IOS-SIGN-UX; launcher contract v2, "iOS builds"). Shown only when the engine
//! says it builds for iOS. The build is signed with the identity chosen once in Settings > iOS (kept
//! by its certificate's SHA-1) or not signed; the user sees which before it starts and can change
//! it; with nothing chosen it asks and remembers; an identity that expired or left the keychain
//! stops the build. The launcher never picks an identity itself.

use super::runs::{BuildRun, Target};
use super::surface::Choice;
use super::{Action, App, ios_ask};
use crate::constants::{words_contexts as ctx, words_ios as w, words_target as wt};
use crate::model::fill::fill;
use crate::model::game::Game;
use crate::model::ios_build::ipa;
use crate::model::ios_form::Form;
use crate::model::ios_signing::{self, Signing, Use};
use crate::model::path_text::display;
use crate::services::files;

impl App {
    /// The engine found builds for iOS: Settings > iOS and Build's iOS button exist.
    pub fn ios_shown(&self) -> bool {
        self.tools.ios.build
    }

    /// The tools are being looked for again (Settings > iOS's Refresh is waiting).
    pub fn tools_refreshing(&self) -> bool {
        self.tools_rx.is_some()
    }

    /// What an iOS build would use now.
    pub(super) fn ios_use(&self) -> Use<'_> {
        ios_signing::resolve(&self.lib.ios, &self.tools.ios)
    }

    /// Why an iOS build of `next` may not start; None when it may (signed, or unsigned by choice).
    pub(super) fn ios_refusal(&self, next: &Game) -> Option<String> {
        if !self.ios_shown() {
            return Some(w::NO_IOS_ENGINE.into());
        }
        if next.psxrs() {
            return Some(w::NO_IOS_PSXRS.into());
        }
        match self.ios_use() {
            Use::Unsigned | Use::Sign(_) => self.folder_refusal(),
            Use::Ask => Some(w::NOT_CHOSEN_YET.into()),
            stopped => Some(format!("{}{}", stopped.sentence().0, w::CHOOSE_ANOTHER)),
        }
    }

    /// The build console's first line about signing; empty for the other targets.
    pub(super) fn signing_line(&self, to: Target) -> String {
        let who = match self.ios_use() {
            _ if to != Target::Ios => return String::new(),
            Use::Sign(i) => i.team(),
            _ => w::UNSIGNED_SHORT.into(),
        };
        fill(w::SIGNING_LINE, &[&who])
    }

    /// Why Build > iOS of `id` cannot run now (its disabled button's tooltip); None: it can.
    pub fn why_not_ios(&self, id: &str) -> Option<String> {
        let game = self.lib.find(id).filter(|_| !self.demo);
        let Some(game) = game else {
            return Some(wt::PREVIEW.into());
        };
        let problem = self.build_problem(game);
        if game.psxrs() {
            Some(w::NO_IOS_PSXRS.into())
        } else if self.builder_busy() {
            Some(wt::OTHER_BUILD.into())
        } else if !self.facts_of(id).source_available {
            Some(wt::NO_SOURCE.into())
        } else {
            Some(problem).filter(|p| !p.is_empty())
        }
    }

    /// Build's third option, when the engine builds for iOS.
    pub(super) fn ios_choice(&self, id: &str) -> Option<Choice> {
        self.ios_shown().then(|| Choice {
            label: w::IOS.into(),
            action: Action::BuildIos,
            why_not: self.why_not_ios(id).unwrap_or_default(),
        })
    }

    /// iOS pressed: the box that says what the build will be signed with, the question when nothing
    /// is chosen yet, or why it cannot be built.
    pub fn ask_ios_build(&mut self) {
        let Some(game) = self
            .selected_id()
            .and_then(|id| self.lib.find(&id).cloned())
        else {
            return;
        };
        if !self.tools_checked {
            // asked before the tools were looked for (a flag at start): looked for now
            self.refresh_tools_now();
        }
        if !self.ios_shown() || self.why_not_ios(&game.id).is_some() {
            return;
        }
        // which form, asked once: a game folder for nxrs mobile, or the app
        if self.lib.ios.form == Form::Unset {
            self.surfaces.push(ios_ask::form_question(&game));
            return;
        }
        let chosen = self.ios_use();
        let plan = match (&chosen, self.folder_refusal()) {
            (Use::Ask, _) => Ok(ios_ask::question(&self.lib.ios, &self.tools.ios)),
            (Use::Unsigned, Some(why)) => Err(why),
            (Use::Unsigned | Use::Sign(_), _) => {
                Ok(ios_ask::confirm(&game, &chosen, &self.lib.ios))
            }
            (stopped, _) => Err(format!("{}{}", stopped.sentence().0, w::CHOOSE_ANOTHER)),
        };
        match plan {
            Ok(surface) => self.surfaces.push(surface),
            Err(text) => self.message(ctx::BUILD, w::CANNOT_BUILD, &text, true),
        }
    }

    /// The question's answer (`none`, or an offered identity's SHA-1): remembered, then the build.
    pub fn sign_ios_with(&mut self, token: &str) {
        let choice = Signing::from_token(token);
        let offered = ios_signing::offered(&self.lib.ios, &self.tools.ios);
        let known = match &choice {
            Signing::Unset => false,
            Signing::Unsigned => true,
            Signing::Identity(sha1) => offered.iter().any(|i| &i.sha1 == sha1),
        };
        if !known {
            return;
        }
        self.lib.ios.signing = choice;
        self.save();
        self.start_ios_build();
    }

    pub fn start_ios_build(&mut self) {
        self.start_build_kind(Target::Ios);
    }

    /// An iOS build's end: its `.ipa` checked; the native build and the library entry stay.
    pub(super) fn finish_ios_build(&mut self, run: BuildRun, code: Option<i32>) {
        if self.lib.ios.form == Form::Folder {
            return self.finish_folder_build(run, code);
        }
        let app = ipa(&run.game);
        let done = code == Some(0) && files::is_file(&app);
        let complete = fill(w::DONE, &[&display(&app)]);
        self.finish_beside(run, code, done, (complete, w::MISSING_FILES, w::JOB_DONE));
    }
}
