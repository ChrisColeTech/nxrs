//! Relink host (owner, 2026-11-30): the context menu offers it for a built nxrs game, disabled with
//! its reason until the build keeps a link record; it runs `nxrs-build relink` (the fake engine's)
//! as a build job and leaves the library entry as it was.

mod common;

use common::*;
use nxrs_launcher::constants::{engine as suffix, words_relink as w};
use nxrs_launcher::flows::{Action, Outcome};
use nxrs_launcher::ui::chrome::menu_model::{Item, context};

/// Relink host in the context menu: (enabled, why not).
fn entry(items: &[Item]) -> Option<(bool, String)> {
    items.iter().find_map(|i| match i {
        Item::Command {
            label,
            enabled,
            why,
            action: Action::Relink,
            ..
        } if label == "Relink host" => Some((*enabled, why.clone())),
        _ => None,
    })
}

#[test]
fn relink_host_runs_as_a_build_job_once_the_build_has_its_link_record() {
    let (_t, dir) = tmp();
    let built = built_game(&dir);
    let mut app = app_with(&dir, vec![built.clone()]);
    // a build from before the record: shown, disabled, its reason the tooltip
    assert_eq!(entry(&context(&app)), Some((false, w::NO_RECORD.into())));
    // a full build wrote the record: it can run
    let record = format!("{}/Kart_build/nxrs.link.json", built.build_dir);
    write(&record, b"{}");
    app.refresh_facts();
    assert_eq!(entry(&context(&app)), Some((true, String::new())));
    app.dispatch(Action::Relink);
    assert!(app.is_building("g"), "a build job: Cancel build, the bar");
    settle(&mut app);
    assert_eq!(app.outcomes, vec![Outcome::Smoke(true)]);
    assert_eq!(app.console.title, w::OUTPUT_COMPLETE);
    let shown = Vec::from(app.console.lines.clone()).join("\n");
    let linked = format!("Linking Kart{} ...", suffix::MODULE_SUFFIX);
    assert!(shown.contains(&linked) && shown.contains(w::DONE));
    assert_eq!(read(&built.code_module()), "relinked module");
    assert!(read(&built.build_log()).contains("@result\tok\tKart"));
    let g = &app.lib.games[0];
    assert_eq!(
        (&g.built_update, g.build_incomplete, &g.last_built),
        (&built.built_update, false, &built.last_built),
        "the entry is as it was"
    );
    // the engine's refusal (the record gone since the menu was read) is shown and fails the job
    std::fs::remove_file(&record).unwrap();
    app.outcomes.clear();
    app.dispatch(Action::Relink);
    settle(&mut app);
    assert_eq!(app.outcomes, vec![Outcome::Smoke(false)]);
    let shown = Vec::from(app.console.lines.clone()).join("\n");
    assert!(shown.contains("Cannot relink Kart: no link record"));
}
