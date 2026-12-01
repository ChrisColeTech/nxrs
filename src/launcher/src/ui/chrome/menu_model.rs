//! The menus' entries (`createMenusAndToolbar`, `showContextMenu`); their enabled states are
//! `menu_enabled`'s.

pub use super::menu_enabled::{Enabled, enabled};
use crate::constants::menus as m;
use crate::flows::{Action, App};

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Separator,
    Command {
        label: String,
        shortcut: &'static str,
        enabled: bool,
        checked: Option<bool>,
        /// why it is disabled, when that needs saying (its tooltip)
        why: String,
        action: Action,
    },
}

fn cmd(label: impl Into<String>, shortcut: &'static str, enabled: bool, action: Action) -> Item {
    Item::Command {
        label: label.into(),
        shortcut,
        enabled,
        checked: None,
        why: String::new(),
        action,
    }
}
fn check(label: &str, checked: bool, action: Action) -> Item {
    Item::Command {
        label: label.into(),
        shortcut: "",
        enabled: true,
        checked: Some(checked),
        why: String::new(),
        action,
    }
}

/// Relink host, for an nxrs or psxrs game with a native build: beside Build; disabled with its reason.
fn relink(app: &App) -> Vec<Item> {
    let Some(id) = app.selected_id().filter(|id| app.offers_relink(id)) else {
        return Vec::new();
    };
    let why = app.why_not_relink(&id).unwrap_or_default();
    vec![Item::Command {
        label: m::RELINK.into(),
        shortcut: "",
        enabled: why.is_empty(),
        checked: None,
        why,
        action: Action::Relink,
    }]
}

pub fn filter_label(app: &App) -> String {
    let n = app.filters.query().active_count();
    if n > 0 {
        format!("{} ({n})", m::FILTER)
    } else {
        m::FILTER.into()
    }
}

pub fn menu(app: &App, name: &str) -> Vec<Item> {
    let e = enabled(app);
    match name {
        "File" => vec![
            cmd(m::ADD_GAME, m::KEY_ADD, true, Action::AddGame),
            cmd(m::ADD_FOLDER, "", true, Action::AddFolder),
            cmd(m::IMPORT_BUILD, "", true, Action::ImportBuildPick),
            Item::Separator,
            cmd(m::SETTINGS, "", true, Action::Settings(0)),
            Item::Separator,
            cmd(m::EXIT, m::KEY_EXIT, true, Action::Exit),
        ],
        // one Play and one Build: each asks Native or Web (owner, 2026-11-27)
        "Game" => vec![
            cmd(m::PLAY, "", e.play, Action::Play),
            cmd(e.stop_label, "", e.stop, Action::Stop),
            cmd(app.build_label(), m::KEY_BUILD, e.build, Action::Build),
            Item::Separator,
            cmd(m::INSTALL_DLC, "", e.per_game, Action::InstallDlc),
            cmd(m::INSTALL_UPDATES, "", e.per_game, Action::InstallUpdates),
            Item::Separator,
            cmd(m::REMOVE, "", e.remove, Action::RemoveGame),
        ],
        "Keys" => vec![
            cmd(m::INSTALL_KEYS, "", true, Action::InstallKeys),
            cmd(m::KEYS_FOLDER, "", true, Action::OpenKeysFolder),
        ],
        "View" => vec![
            check(m::GALLERY, app.lib.view_mode == 0, Action::ViewMode(0)),
            check(m::LIST, app.lib.view_mode == 1, Action::ViewMode(1)),
            Item::Separator,
            cmd(
                filter_label(app),
                m::KEY_FILTER,
                true,
                Action::ToggleFilters,
            ),
            check(
                m::BACKGROUND,
                app.lib.show_background,
                Action::ToggleBackground,
            ),
            cmd(m::REFRESH, m::KEY_REFRESH, true, Action::Refresh),
            Item::Separator,
            cmd(m::CONSOLE, m::KEY_CONSOLE, true, Action::ViewConsole),
            check(
                m::OUTPUT_TOGGLE,
                app.lib.console.visible,
                Action::ToggleConsole,
            ),
        ],
        "Help" => vec![cmd(m::ABOUT, "", true, Action::About)],
        _ => Vec::new(),
    }
}

/// The game context menu of the gallery and the list.
pub fn context(app: &App) -> Vec<Item> {
    let e = enabled(app);
    let mut items = vec![
        cmd(m::PLAY, "", e.play, Action::Play),
        cmd(app.build_label(), m::KEY_BUILD, e.build, Action::Build),
    ];
    items.extend(relink(app));
    items.extend([
        cmd(
            m::PROPERTIES,
            m::KEY_PROPERTIES,
            e.exists,
            Action::Properties(0),
        ),
        Item::Separator,
        cmd(m::BUILD_FOLDER, "", e.exists, Action::OpenBuildFolder),
        cmd(m::SAVE_FOLDER, "", e.save_folder, Action::OpenSaveFolder),
        cmd(m::GAME_LOG, "", e.log, Action::ViewGameLog),
        Item::Separator,
        cmd(m::REMOVE, "", e.remove, Action::RemoveGame),
    ]);
    items
}

/// The Add game button's drop-down.
pub fn add_menu() -> Vec<Item> {
    vec![
        cmd(m::ADD_GAME, m::KEY_ADD, true, Action::AddGame),
        cmd(m::ADD_FOLDER, "", true, Action::AddFolder),
        cmd(m::IMPORT_BUILD, "", true, Action::ImportBuildPick),
    ]
}
