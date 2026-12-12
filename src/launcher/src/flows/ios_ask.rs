//! The two Choices boxes of Build > iOS: what the build will be signed with (and the way to change
//! it), and the question the first iOS build asks while nothing is chosen.

use super::Action;
use super::surface::{Ask, Choice, Surface};
use crate::constants::{ios as c, words_contexts as ctx, words_ios as w};
use crate::model::fill::fill;
use crate::model::game::Game;
use crate::model::ios_build::ios_dir;
use crate::model::ios_identity::IosEngine;
use crate::model::ios_signing::{self, IosSigning, Use};
use crate::model::path_text::display;

fn option(label: &str, action: Action) -> Choice {
    Choice {
        label: label.into(),
        action,
        why_not: String::new(),
    }
}

/// "Signing as <team>" (or unsigned), where the .ipa goes, and the two ways on: Change signing…
/// (Settings > iOS) and Build.
pub(super) fn confirm(game: &Game, chosen: &Use) -> Surface {
    let signing = match chosen {
        Use::Sign(i) => format!(
            "{}\n{}",
            fill(w::SIGNING_AS, &[&i.team()]),
            fill(w::SIGNING_WITH, &[&i.name, &i.state()])
        ),
        _ => w::CONFIRM_UNSIGNED.to_string(),
    };
    let place = fill(w::GOES_INTO, &[&display(&ios_dir(game))]);
    let heading = fill(w::CONFIRM_HEADING, &[&game.title]);
    Surface::Choices {
        ask: Ask::new(ctx::BUILD, &heading, &format!("{signing}\n\n{place}"), ""),
        options: vec![
            option(w::CHANGE, Action::Settings(c::SETTINGS_TAB)),
            option(w::BUILD, Action::BuildIosSigned),
        ],
    }
}

/// Nothing is chosen: each offered identity as a line; a button per identity (its team) and Don't
/// sign. When the buttons could not tell the identities apart (two of one team) or would not fit,
/// Choose in Settings… instead; with none to offer, Don't sign alone and why.
pub(super) fn question(signing: &IosSigning, engine: &IosEngine) -> Surface {
    let offered = ios_signing::offered(signing, engine);
    let mut teams: Vec<String> = offered.iter().map(|i| i.team()).collect();
    teams.sort();
    teams.dedup();
    let buttons = offered.len() <= c::ASK_BUTTONS && teams.len() == offered.len();
    let mut lines = vec![w::ASK_TEXT.to_string(), String::new()];
    let mut options = Vec::new();
    for i in offered.iter().filter(|_| buttons) {
        options.push(option(&i.team(), Action::IosSign(i.sha1.clone())));
    }
    lines.extend(offered.iter().map(|i| i.label()));
    if offered.is_empty() {
        // none in the keychain, or every one of them marked Never use
        let none = ios_signing::status(&Default::default(), engine).0;
        let usable = engine.identities.iter().any(|i| i.usable());
        lines.push(if usable { w::ALL_HIDDEN.into() } else { none });
    } else if !buttons {
        lines.push(w::ASK_MANY.into());
        options.push(option(w::IN_SETTINGS, Action::Settings(c::SETTINGS_TAB)));
    }
    lines.push(w::ASK_UNSIGNED.into());
    options.push(option(w::DONT_SIGN, Action::IosSign(c::SIGN_NONE.into())));
    Surface::Choices {
        ask: Ask::new(ctx::BUILD, w::ASK_HEADING, &lines.join("\n"), ""),
        options,
    }
}
