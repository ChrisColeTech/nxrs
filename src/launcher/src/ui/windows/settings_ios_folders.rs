//! Settings > iOS, the game folders (launcher contract v2, "iOS game folders"): which form Build >
//! iOS makes, the Games drive a game folder is copied to, and Sign again for the folders there.
//! The form and the drive are the Draft's (Apply saves them); Sign again is an immediate action,
//! as Refresh is, and works on what is saved: it waits for Apply while the page has changes.

use crate::constants::words_ios as w;
use crate::flows::settings::SettingsDraft;
use crate::flows::{Action, App};
use crate::model::fill::fill;
use crate::model::ios_form::Form;
use crate::model::ios_signing::{self, Use};
use crate::model::path_text::display;
use crate::services::{files, ios_folders};
use crate::ui::theme;
use crate::ui::widgets::field::{self, Browse};
use crate::ui::widgets::page::{group, row};
use crate::ui::widgets::rail::Icon;
use crate::ui::widgets::{button, form};
use egui::{Role, Ui, WidgetInfo};

pub fn show(ui: &mut Ui, app: &mut App, s: &mut SettingsDraft) {
    let p = theme::of(ui.ctx());
    group(ui, Icon::Phone, w::FOLDER_GROUP, w::FOLDER_TIP);
    row(ui, w::FORM_ROW, w::FORM_TIP, |ui| form_choice(ui, s));
    row(ui, w::GAMES_ROW, w::GAMES_TIP, |ui| {
        let browse = Browse::Folder;
        field::path(
            ui,
            &mut s.ios.games_dir,
            w::GAMES_ROW,
            w::GAMES_ROW,
            browse,
            "",
        );
    });
    let (text, missing) = drive_status(s.ios.games_dir.trim());
    form::status(ui, &p, &text, missing);
    ui.add_space(8.0);
    // what is saved is what is signed: an identity that can sign now, and a drive that is there
    let saved = s.ios == app.lib.ios;
    let signs = matches!(
        ios_signing::resolve(&app.lib.ios, &app.tools.ios),
        Use::Sign(_)
    );
    let ready = saved && signs && !missing && !s.ios.games_dir.trim().is_empty();
    let idle = !app.drive_busy() && !app.builder_busy();
    let pressing = button::ghost(ui, w::SIGN_AGAIN, ready && idle).on_hover_text(w::SIGN_AGAIN_TIP);
    pressing.widget_info(|| WidgetInfo::labeled(Role::Button, ready && idle, w::SIGN_AGAIN));
    if pressing.clicked() {
        app.dispatch(Action::IosSignAgain);
    }
}

/// The select: not chosen (the next iOS build asks), the game folder, the app.
fn form_choice(ui: &mut Ui, s: &mut SettingsDraft) {
    let options = [
        (w::NOT_CHOSEN, Form::Unset),
        (w::FORM_FOLDER, Form::Folder),
        (w::FORM_APP, Form::App),
    ];
    let chosen = options
        .iter()
        .find(|(_, form)| *form == s.ios.form)
        .map_or(w::NOT_CHOSEN, |(label, _)| label);
    let mut info = WidgetInfo::labeled(Role::ComboBox, true, w::FORM_ROW);
    info.current_text_value = Some(chosen.to_string());
    let width = ui.available_width();
    let response = egui::ComboBox::from_id_salt(w::FORM_ROW)
        .selected_text(chosen)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for (label, value) in options {
                ui.selectable_value(&mut s.ios.form, value, label);
            }
        });
    response.response.widget_info(|| info.clone());
}

/// The line under the drive's field, and whether it is a problem (shown in red): not set, not
/// reachable now, or how many game folders are there.
fn drive_status(games_dir: &str) -> (String, bool) {
    if games_dir.is_empty() {
        return (w::DRIVE_UNSET.into(), false);
    }
    if !files::is_dir(games_dir) {
        return (fill(w::DRIVE_MISSING, &[&display(games_dir)]), true);
    }
    let count = ios_folders::folders(games_dir).len().to_string();
    (fill(w::DRIVE_COUNT, &[&display(games_dir), &count]), false)
}
