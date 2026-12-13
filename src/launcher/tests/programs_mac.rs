//! Opt-in smoke against a signed build, with a deliberate isolated home.
#![cfg(target_os = "macos")]

use nxrs_launcher::flows::App;
use nxrs_launcher::services::{ini_file, jobs::noop, platform, save_home};
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
#[ignore = "real managed Mac build, isolated home and exclusive GPU required"]
fn play_stop_and_reopen() {
    let home = std::env::var("NXRS_DATA_DIR").unwrap();
    let root = Path::new(&home);
    assert!(root.is_absolute() && root.join(".isolated-smoke").is_file());
    assert!(std::env::var_os("NXOS_SAVE").is_none());
    let bundle = std::env::var("NXRS_TEST_PROGRAM_APP").unwrap();
    let library = format!("{home}/library.json");
    assert!(!Path::new(&library).exists());
    let open = || {
        let mut app = App::new(&library, false, noop());
        app.interactive = false;
        app.open();
        app
    };
    let mut app = open();
    assert!(app.import_build(&bundle));
    let game = app.selected_game().unwrap().clone();
    assert!(app.import_build(&game.executable()));
    assert_eq!(app.lib.games.len(), 1);
    assert_eq!(game.programs.as_ref().unwrap().loaders.len(), 2);
    assert!(Path::new(&game.source).is_file());
    let save = save_home::folder(&game);
    assert!(Path::new(&save).starts_with(root) && Path::new(&save).is_dir());
    assert!(Path::new(&game.ini_path()).starts_with(root));
    assert!(platform::find_running_games(&app.lib.games).is_empty());
    app.play();
    let pid = app.running[&game.id];
    println!("Play: {pid}, save: {save}, ini: {}", game.ini_path());
    std::thread::sleep(Duration::from_secs(12));
    app.tick();
    assert_eq!(app.running.get(&game.id), Some(&pid));
    app.stop();
    let start = Instant::now();
    while !platform::find_running_games(&app.lib.games).is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Stop timed out: {pid}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let docked = ini_file::read_docked(&game.ini_path());
    ini_file::write_docked(&game.ini_path(), !docked).unwrap();
    let again = open();
    let loaded = again.lib.find(&game.id).unwrap();
    assert_eq!(loaded.programs, game.programs);
    assert_eq!(save_home::folder(loaded), save);
    assert_eq!(ini_file::read_docked(&loaded.ini_path()), !docked);
    println!("Stop: {pid} gone; one entry; source and external settings verified");
}
