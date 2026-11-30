//! LAUNCH-ENGINES: no contract gate on nxrs-build (a missing `engine.json` or a `contract` answer
//! that never comes does not block a build; a missing nxrs-build does), and psxrs-build as a second
//! engine: where it is found, what its status says, how it is saved, and how a psxrs source is
//! imported, built and refused for the web through the fake engine copied as `psxrs-build`.

mod common;

use common::*;
use nxrs_launcher::constants::{words_build, words_settings, words_target};
use nxrs_launcher::model::path_text::same_path;
use nxrs_launcher::services::psxrs::{self, Psxrs};
use nxrs_launcher::services::toolchain::Toolchain;
use std::time::{Duration, Instant};

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// The fake engine copied into `dir` as `name` (its answers follow the name).
fn copy_fake(dir: &str, name: &str) -> String {
    std::fs::create_dir_all(dir).unwrap();
    let exe = format!("{dir}/{name}{EXE}");
    std::fs::copy(FAKE, &exe).unwrap();
    exe
}

#[test]
fn nxrs_found_is_ready_without_engine_json_or_a_contract_answer() {
    let (_t, dir) = tmp();
    let engine = format!("{dir}/engine dev/target/release");
    let exe = copy_fake(&engine, "nxrs-build");
    // the fake's `contract` sleeps a minute: a probe would hold find() for its whole limit
    let start = Instant::now();
    let t = Toolchain::find(&engine, "");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert!(
        same_path(&t.nxrs_build, &exe) && t.can_build(),
        "{}",
        t.problem()
    );
    assert!(t.nxrs_version.is_empty());
    // an engine.json naming an old contract changes nothing; its version is shown
    write(
        &format!("{engine}/engine.json"),
        br#"{"contract": 1, "engine": "nxrs", "version": "0.0.1"}"#,
    );
    let t = Toolchain::find(&exe, "");
    assert!(t.can_build() && t.nxrs_version == "0.0.1");
    assert!(t.health_text().contains("(0.0.1)") && !t.health_text().contains("contract"));
    if std::env::var("NXRS_BUILD").is_err() {
        let none = Toolchain::find(&format!("{dir}/nowhere"), "");
        assert!(none.nxrs_build.is_empty() || none.nxrs_build.contains("nxrs-build"));
        let missing = Toolchain::default();
        assert!(!missing.can_build() && missing.problem() == words_build::NOT_FOUND);
    }
}

#[test]
fn psxrs_is_found_by_variable_then_choice_then_release_folder() {
    let (_t, dir) = tmp();
    let (a, b, c) = (
        copy_fake(&format!("{dir}/env"), "psxrs-build"),
        copy_fake(&format!("{dir}/chosen"), "psxrs-build"),
        copy_fake(&format!("{dir}/psxrs-engine"), "psxrs-build"),
    );
    let bundled = format!("{dir}/psxrs-engine");
    let nowhere = format!("{dir}/nowhere");
    assert!(same_path(&psxrs::find_in(&a, &b, &bundled), &a));
    // a folder stands for the psxrs-build inside it
    let chosen = psxrs::find_in("", &format!("{dir}/chosen"), &bundled);
    assert!(same_path(&chosen, &b));
    assert!(same_path(&psxrs::find_in(&nowhere, "", &bundled), &c));
    assert!(psxrs::find_in(&nowhere, &nowhere, &nowhere).is_empty());
}

#[test]
fn psxrs_status_says_found_runs_and_checks() {
    let (_t, dir) = tmp();
    let limit = Duration::from_secs(10);
    let ok = copy_fake(&format!("{dir}/a"), "psxrs-build");
    let s = psxrs::check(&ok, limit);
    assert!(s.found() && s.problem().is_empty());
    assert!(
        s.status().ends_with("runs; all checks passed"),
        "{}",
        s.status()
    );
    // a program that answers another doctor (the fake as nxrs-build: one check fails)
    let other = copy_fake(&format!("{dir}/b"), "other");
    assert!(
        psxrs::check(&other, limit)
            .status()
            .contains("a check failed: Vulkan device")
    );
    // a file that is no program does not run
    let broken = format!("{dir}/c/psxrs-build{EXE}");
    write(&broken, b"not a program");
    assert!(
        psxrs::check(&broken, limit)
            .status()
            .contains("does not run")
    );
    if std::env::var("PSXRS_BUILD").is_err() {
        let none = psxrs::check(&format!("{dir}/nowhere"), limit);
        assert!(!none.found() || none.path.contains("psxrs-build"));
        let missing = Psxrs::default();
        assert_eq!(missing.status(), words_settings::PSXRS_NOT_FOUND);
        assert_eq!(missing.problem(), words_settings::PSXRS_NOT_FOUND);
    }
}

#[test]
fn psxrs_choice_is_saved_by_the_flag_and_left_out_when_empty() {
    let (_t, dir) = tmp();
    let lib = fixture(&dir);
    let exe = copy_fake(&format!("{dir}/dev"), "psxrs-build");
    let out = nxrs(
        &format!("{dir}/data"),
        &["--library", &lib, "--psxrs-build", &exe, "--nxrs-doctor"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    let saved = library(&lib)["psxrsBuild"]
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(same_path(&saved, &exe), "{saved}");
    let mut app = app_with(&dir, vec![]);
    app.lib.path = lib.clone();
    app.open();
    assert!(same_path(&app.lib.psxrs_build, &exe));
    app.set_psxrs_build("");
    assert!(library(&lib).get("psxrsBuild").is_none());
}

#[test]
fn a_psxrs_source_is_imported_built_and_kept_off_the_web() {
    let (_t, dir) = tmp();
    let source = format!("{dir}/games/CUSA00001");
    write(&format!("{source}/eboot.bin"), b"\x7FELF");
    write(&format!("{source}/sce_sys/param.sfo"), b"\0PSF");
    write(&format!("{source}.png"), b"\x89PNG fake icon");
    let mut app = app_with(&dir, vec![]);
    app.lib.output_root = format!("{dir}/out");
    app.tools.psxrs = psxrs::check(
        &copy_fake(&format!("{dir}/px"), "psxrs-build"),
        Duration::from_secs(10),
    );
    assert!(app.import_source(&source, false, ""));
    let g = app.lib.games[0].clone();
    assert!(g.psxrs() && g.title == "CUSA00001 (fake)" && g.title_id == "CUSA00001");
    assert!(!g.cover.is_empty(), "the icon became the card's cover");
    assert_eq!(
        app.why_not(&g.id, true, true).as_deref(),
        Some(words_target::NO_WEB_PSXRS)
    );
    assert_eq!(
        app.why_not(&g.id, false, true).as_deref(),
        Some(words_target::NO_WEB_PSXRS)
    );
    assert!(app.why_not(&g.id, true, false).is_none());
    app.start_build();
    settle(&mut app);
    let g = app.lib.games[0].clone();
    let log = read(&g.build_log());
    assert!(
        log.contains("@progress\tgenerate") && log.contains("@result\tok"),
        "{log}"
    );
    assert!(nxrs_launcher::services::build_facts::has_build(&g), "{log}");
    assert!(app.facts_of(&g.id).playable());
    // without psxrs-build a psxrs entry cannot build, and nxrs-build's presence does not help
    app.tools.psxrs = Psxrs::default();
    let why = app.why_not(&g.id, true, false);
    assert!(why.is_some_and(|w| w == words_settings::PSXRS_NOT_FOUND || w.contains("up to date")));
}

#[test]
fn a_package_is_psxrs_by_its_magic_only() {
    let (_t, dir) = tmp();
    let (good, bad) = (format!("{dir}/a.pkg"), format!("{dir}/b.pkg"));
    write(&good, b"\x7FCNT\0\0\0\0");
    write(&bad, b"PFS0\0\0\0\0");
    use nxrs_launcher::services::{psxrs_source, sources};
    assert!(psxrs_source::is_psxrs(&good) && sources::valid_source(&good).is_ok());
    assert!(!psxrs_source::is_psxrs(&bad) && sources::valid_source(&bad).is_err());
    assert_eq!(sources::game_from_source(&good, "").engine, "psxrs");
    assert_eq!(sources::game_from_source(&good, "").format(), "PKG");
}
