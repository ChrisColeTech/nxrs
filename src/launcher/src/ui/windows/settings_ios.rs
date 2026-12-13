//! Settings > iOS (shown only when the engine builds for iOS): which identity iOS builds are signed
//! with, in the page grammar of the other sections. The select leads each identity with its team;
//! the status line under it says what follows from the choice; Refresh reads the keychain again (an
//! immediate action, as Engine's Check again); every identity can be marked "Never use", which
//! moves it to the collapsed Hidden list. The choice and the marks are the Draft's: Apply saves them.

use crate::constants::words_ios as w;
use crate::flows::App;
use crate::flows::settings::SettingsDraft;
use crate::model::fill::fill;
use crate::model::ios_identity::{Identity, IosEngine, short};
use crate::model::ios_signing::{self, Signing, Use};
use crate::ui::theme;
use crate::ui::widgets::page::{group, row, rule};
use crate::ui::widgets::rail::Icon;
use crate::ui::widgets::{button, form};
use egui::{Role, Ui, WidgetInfo};

pub fn show(ui: &mut Ui, app: &mut App, s: &mut SettingsDraft) {
    let p = theme::of(ui.ctx());
    let engine = app.tools.ios.clone();
    group(ui, Icon::Phone, w::SIGNING_GROUP, w::SIGNING_TIP);
    row(ui, w::IDENTITY_ROW, w::IDENTITY_TIP, |ui| {
        choice(ui, s, &engine)
    });
    let (text, stops) = ios_signing::status(&s.ios, &engine);
    form::status(ui, &p, &text, stops);
    ui.add_space(8.0);
    if button::ghost(ui, w::REFRESH, !app.tools_refreshing()).clicked() {
        app.refresh_tools();
    }
    rule(ui);
    group(ui, Icon::Phone, w::LIST_GROUP, w::LIST_TIP);
    let shown = |i: &&Identity| !s.ios.is_hidden(&i.sha1);
    let shown: Vec<&Identity> = engine.identities.iter().filter(shown).collect();
    if shown.is_empty() {
        form::status(ui, &p, w::NO_OTHERS, false);
    }
    for i in shown {
        let detail = fill(w::DETAIL, &[&i.name, &i.state()]);
        if mark(ui, (&i.team(), &detail, &i.label()), w::NEVER_USE) {
            s.ios.hide(&i.sha1);
        }
    }
    if !s.ios.hidden.is_empty() {
        hidden_list(ui, s, &engine);
    }
    // the game folders for nxrs mobile: the form, the Games drive, Sign again
    rule(ui);
    super::settings_ios_folders::show(ui, app, s);
}

/// The collapsed list of the identities marked "Never use", each with Use again.
fn hidden_list(ui: &mut Ui, s: &mut SettingsDraft, engine: &IosEngine) {
    let title = fill(w::HIDDEN, &[&s.ios.hidden.len().to_string()]);
    egui::CollapsingHeader::new(title)
        .id_salt("ios-hidden")
        .show(ui, |ui| {
            for sha1 in s.ios.hidden.clone() {
                // one that left the keychain is still listed, by its fingerprint's ends
                let gone = fill(w::GONE, &[&short(&sha1)]);
                let words = engine.find(&sha1).map_or((gone, String::new()), |i| {
                    (i.team(), fill(w::DETAIL, &[&i.name, &i.state()]))
                });
                if mark(ui, (&words.0, &words.1, ""), w::USE_AGAIN) {
                    s.ios.show(&sha1);
                }
            }
        });
}

/// The select: Don't sign first, then each identity that can sign now and is not hidden. What is
/// chosen shows as it is, also when it is no option (nothing chosen, expired, refused, gone).
fn choice(ui: &mut Ui, s: &mut SettingsDraft, engine: &IosEngine) {
    let chosen = match ios_signing::resolve(&s.ios, engine) {
        Use::Ask => w::NOT_CHOSEN.to_string(),
        Use::Unsigned => w::UNSIGNED.to_string(),
        Use::Sign(i) | Use::Expired(i) | Use::Invalid(i) => i.label(),
        Use::Gone(sha1) => fill(w::GONE, &[&short(sha1)]),
    };
    let mut options = vec![(w::UNSIGNED.to_string(), Signing::Unsigned)];
    for i in ios_signing::offered(&s.ios, engine) {
        options.push((i.label(), Signing::Identity(i.sha1.clone())));
    }
    let width = ui.available_width();
    // the accessible node carries what is chosen as its value (the shown text may be cut short)
    let mut info = WidgetInfo::labeled(Role::ComboBox, true, w::IDENTITY_ROW);
    info.current_text_value = Some(chosen.clone());
    let response = egui::ComboBox::from_id_salt(w::IDENTITY_ROW)
        .selected_text(chosen)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for (label, value) in options {
                ui.selectable_value(&mut s.ios.signing, value, label);
            }
        });
    response.response.widget_info(|| info.clone());
}

/// One identity's row: its team as the label (the whole line in its info mark), the verb as a
/// ghost button named with the identity, then the certificate's name and state. True when pressed.
fn mark(ui: &mut Ui, (team, detail, tip): (&str, &str, &str), verb: &str) -> bool {
    let p = theme::of(ui.ctx());
    let mut pressed = false;
    row(ui, team, tip, |ui| {
        let name = fill(w::BUTTON_NAME, &[verb, team, detail]);
        let pressing = button::ghost(ui, verb, true);
        pressing.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        pressed = pressing.clicked();
        let text = egui::RichText::new(detail).color(p.muted);
        ui.add(egui::Label::new(text).wrap().selectable(true));
    });
    pressed
}
