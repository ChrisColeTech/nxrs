//! Properties > Runtime's Screens row: only a 3DS title has it, it shows the layout its INI holds,
//! and Apply writes the chosen one into the INI (the engine reads `ds_layout` at start and live).

mod common;

use common::*;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, HarnessBuilder};
use nxrs_launcher::flows::surface::Surface;
use nxrs_launcher::flows::{Action, App};
use nxrs_launcher::model::game::Game;
use nxrs_launcher::services::jobs::noop;
use nxrs_launcher::ui::shell::Shell;

fn harness(app: App) -> Harness<'static, Shell> {
    let shell = Shell::new(app, noop());
    HarnessBuilder::default()
        .with_size([1280.0, 800.0])
        .build_ui_state(|ui, s: &mut Shell| s.frame(ui), shell)
}

/// A built 3DS title (its source a `.3ds` dump) whose INI already says `side`.
fn built_3ds(dir: &str) -> Game {
    let mut g = built_game(dir);
    g.source = format!("{dir}/Sonic.3ds");
    write(&g.source, b"NCSD");
    write(
        &g.ini_path(),
        b"[Display]\r\nfullscreen=0\r\nds_layout=side\r\n",
    );
    g
}

#[test]
fn a_3ds_title_has_a_screens_row_written_on_apply() {
    let (_t, dir) = tmp();
    let game = built_3ds(&dir);
    let ini = game.ini_path();
    let mut app = app_with(&dir, vec![game]);
    app.dispatch(Action::Properties(2));
    let mut h = harness(app);
    h.run();
    assert!(h.query_all_by_label("Screen layout").count() > 0, "the row");
    let draft = match h.state().app.surfaces.last() {
        Some(Surface::Properties(d)) => d.clone(),
        _ => panic!("Properties is open"),
    };
    assert_eq!(draft.ds_layout, "side", "read from the INI");
    let mut split = *draft;
    split.ds_layout = "split".into();
    assert!(h.state_mut().app.apply_properties(&split));
    let text = read(&ini);
    assert!(text.contains("ds_layout=split"), "{text}");
    assert!(
        text.contains("fullscreen=0\r\n"),
        "the other lines kept: {text}"
    );
}

#[test]
fn a_switch_title_has_no_screens_row() {
    let (_t, dir) = tmp();
    let game = built_game(&dir);
    let mut app = app_with(&dir, vec![game]);
    app.dispatch(Action::Properties(2));
    let mut h = harness(app);
    h.run();
    assert!(h.query_all_by_label("Controller layout").count() > 0);
    assert_eq!(h.query_all_by_label("Screen layout").count(), 0);
}
