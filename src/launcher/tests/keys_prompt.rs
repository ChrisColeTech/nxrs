//! Adding or building an NSP/XCI without prod.keys opens Keys > Install keys (its picker answered
//! by the test): cancelled, the game is added without a cover and a build does not start, with no
//! error box; once installed, the card is read and the build starts. Nothing is asked when keys
//! are installed. One test: it points `NXRS_DATA_DIR` (where keys install) at its own folder.

mod common;

use common::*;
use nxrs_launcher::flows::Outcome;
use nxrs_launcher::services::pickers::Pick;
use std::sync::Mutex;

/// what the picker answers next (None: cancelled), and how often it was opened
static PICK: Mutex<(Option<String>, usize)> = Mutex::new((None, 0));

fn pick(_: &Pick) -> Option<String> {
    let mut p = PICK.lock().unwrap();
    p.1 += 1;
    p.0.clone()
}
fn answer(with: Option<&str>) -> usize {
    let mut p = PICK.lock().unwrap();
    p.0 = with.map(str::to_string);
    p.1
}
fn asked() -> usize {
    PICK.lock().unwrap().1
}

#[test]
fn a_switch_package_without_keys_asks_for_them_when_added_and_built() {
    let (_t, dir) = tmp();
    let data = format!("{dir}/data");
    // SAFETY: the only test in this binary; nothing else reads the environment meanwhile
    unsafe { std::env::set_var("NXRS_DATA_DIR", &data) };
    let source = format!("{dir}/games/Kart.nsp");
    write(&source, b"PFS0");
    write(&format!("{source}.icon"), &jpeg());
    write(&format!("{source}.title"), b"Mario Kart 8 Deluxe");
    let mut app = app_with(&dir, vec![]);
    (app.tools.keys, app.lib.keys_path) = (String::new(), String::new());
    // Install keys finds the engine again on a worker: it finds the fake
    app.lib.nxrs_build = app.tools.nxrs_build.clone();
    app.interactive = true;
    app.pick_file = pick;

    // cancelled: added as before, without a cover, the console saying why; no box
    answer(None);
    assert!(app.import_source(&source, false, ""));
    assert_eq!(asked(), 1);
    let g = app.lib.games[0].clone();
    assert_eq!((g.title.as_str(), g.cover.as_str()), ("Kart", ""));
    assert!(
        app.console
            .lines
            .iter()
            .any(|l| l.contains("not installed"))
    );
    assert!(app.surfaces.is_empty());

    // Build, cancelled: nothing starts, no box
    app.selected = g.id.clone();
    app.start_build();
    assert_eq!(asked(), 2);
    assert!(!app.is_building(&g.id) && app.surfaces.is_empty() && app.outcomes.is_empty());

    // Build, keys picked: installed into the data folder, then the build runs
    let picked = format!("{dir}/Downloads/prod.keys");
    write(&picked, b"header_key = 00");
    answer(Some(&picked));
    app.start_build();
    assert_eq!(asked(), 3);
    assert_eq!(read(&format!("{data}/keys/prod.keys")), "header_key = 00");
    assert!(app.is_building(&g.id));
    settle(&mut app);
    assert_eq!(app.outcomes, vec![Outcome::Smoke(true)]);
    app.surfaces.clear();

    // keys installed: adding asks nothing and the card is read
    let other = format!("{dir}/games/Galaxy.xci");
    let mut card = vec![0u8; 0x104];
    card[0x100..].copy_from_slice(b"HEAD");
    write(&other, &card);
    write(&format!("{other}.icon"), &jpeg());
    write(&format!("{other}.title"), b"Super Mario Galaxy");
    assert!(app.import_source(&other, false, ""));
    assert_eq!(asked(), 3);
    let g = app.lib.games.iter().find(|g| g.source == other).unwrap();
    assert_eq!(g.title, "Super Mario Galaxy");
    assert!(g.cover.ends_with("-cover.jpg"), "{}", g.cover);

    // no keys again, picked at add: installed, then the card is read
    std::fs::remove_file(format!("{data}/keys/prod.keys")).unwrap();
    let third = format!("{dir}/games/Third.nsp");
    write(&third, b"PFS0");
    write(&format!("{third}.icon"), &jpeg());
    write(&format!("{third}.title"), b"Third Game");
    answer(Some(&picked));
    assert!(app.import_source(&third, false, ""));
    assert_eq!(asked(), 4);
    let g = app.lib.games.iter().find(|g| g.source == third).unwrap();
    assert_eq!(g.title, "Third Game");
    assert!(g.cover.ends_with("-cover.jpg"), "{}", g.cover);
}
