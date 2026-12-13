//! Opt-in smoke against a signed build, with a deliberate isolated home.
#![cfg(target_os = "macos")]

use nxrs_launcher::flows::App;
use nxrs_launcher::services::{ini_file, jobs::noop, platform, save_home};
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn stop_between_polls() {
    use nxrs_launcher::model::{game::Game, programs::Programs};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Command;
    if std::env::var_os("NXRS_TEST_SWITCH_CHILD").is_some() {
        std::thread::sleep(Duration::from_secs(3));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let game = Game {
        id: "pair".into(),
        output_name: "Game".into(),
        build_dir: tmp.path().canonicalize().unwrap().to_string_lossy().into(),
        programs: Some(Programs {
            loaders: vec!["Game".into(), "Game_p1".into()],
            state: String::new(),
            generation: "a".repeat(32),
            caches: vec![],
        }),
        ..Game::default()
    };
    std::fs::create_dir_all(game.run_dir()).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), game.executable()).unwrap();
    let spawn = |group| {
        Command::new(game.executable())
            .env("NXRS_TEST_SWITCH_CHILD", "1")
            .arg("stop_between_polls")
            .process_group(group)
            .spawn()
            .unwrap()
    };
    let mut app = App::new("", false, noop());
    app.selected = game.id.clone();
    app.lib.games.push(game.clone());
    for (overlap, reverse) in [(false, false), (true, false), (false, true)] {
        let mut first = spawn(0);
        let group = first.id() as i32;
        if reverse {
            let second = spawn(group);
            first.kill().unwrap();
            first.wait().unwrap();
            first = second;
        }
        app.poll_games();
        assert_eq!(app.running.get(&game.id), Some(&first.id()));
        let mut next = spawn(group);
        let mut unrelated = spawn(0);
        if !overlap {
            first.kill().unwrap();
            first.wait().unwrap();
        }
        app.stop();
        let status = next.wait().unwrap();
        let first_status = first.wait().unwrap();
        let other = unrelated.try_wait().unwrap();
        let _ = unrelated.kill();
        unrelated.wait().unwrap();
        assert_eq!(
            status.signal(),
            Some(libc::SIGTERM),
            "overlap={overlap} reverse={reverse}"
        );
        assert!(other.is_none(), "different process group: {other:?}");
        if overlap {
            assert_eq!(first_status.signal(), Some(libc::SIGTERM));
        }
    }
}

fn socket_path(pid: u32) -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| "/tmp".into());
    dir.join(format!("nxrs_ctl_{pid}"))
}

fn control(pid: u32, command: &str) -> String {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    let mut socket = UnixStream::connect(socket_path(pid)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(socket, "{command}").unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    println!("{pid} {command}: {reply}");
    reply
}

fn locked(path: &Path) {
    use std::os::unix::fs::MetadataExt;
    let f = std::fs::File::open(path).unwrap();
    let meta = f.metadata().unwrap();
    let lock = f.try_lock();
    println!("{} {}:{} {lock:?}", path.display(), meta.dev(), meta.ino());
    assert!(matches!(lock, Err(std::fs::TryLockError::WouldBlock)));
}

fn registration(pid: u32) {
    let result = std::process::Command::new("lsappinfo")
        .args(["info", "-only", "bundleid", &format!("#{pid}")])
        .output()
        .unwrap();
    let info = String::from_utf8_lossy(&result.stdout);
    println!("Launch Services {pid}: {info}");
    assert!(result.status.success() && info.contains("com.nxrs.game-01005ea01c0fc000"));
}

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
    let start = Instant::now();
    app.play();
    let pid = app.running[&game.id];
    println!(
        "Play: {pid} at {:?}, save: {save}, ini: {}",
        start.elapsed(),
        game.ini_path()
    );
    let track = std::env::var_os("NXRS_TEST_SXSG_HANDOFF").is_some();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // A cold macOS launch can spend >20 seconds before main. A PID
        // alone doesn't prove that the loader has entered its locked region.
        let output = Path::new(&bundle).parent().unwrap();
        let owner = Path::new(&save).parent().unwrap();
        while !socket_path(pid).exists() {
            assert_eq!(
                platform::find_running_games(&app.lib.games).get(&game.id),
                Some(&pid),
                "loader disappeared before socket readiness"
            );
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "no control socket"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("Socket after {:?}", start.elapsed());
        assert!(control(pid, "status").contains("shown "));
        println!("Ready after {:?}", start.elapsed());
        locked(output);
        locked(owner);
        std::thread::sleep(Duration::from_secs(12));
        app.tick();
        assert_eq!(app.running.get(&game.id), Some(&pid));
        let check = || {
            locked(output);
            locked(owner);
        };
        check();
        if track {
            assert_eq!(std::env::var("NXRS_TEST_RUN").as_deref(), Ok("1"));
            registration(pid);
            std::thread::sleep(Duration::from_secs(153));
            for wait in [8, 6] {
                assert!(control(pid, "press A").contains("pressed"));
                std::thread::sleep(Duration::from_secs(wait));
            }
            app.tick();
            let next = app.running[&game.id];
            assert_ne!(next, pid);
            for wait in [12, 26, 30] {
                std::thread::sleep(Duration::from_secs(wait));
                app.tick();
                assert_eq!(app.running.get(&game.id), Some(&next));
                check();
                registration(next);
                assert!(control(next, "status").contains("shown "));
            }
            assert_eq!(open().running.get(&game.id), Some(&next));
            println!("Tracked {pid} -> {next} including reopen; both locks retained");
        }
    }));
    app.tick();
    app.stop();
    let start = Instant::now();
    while !platform::find_running_games(&app.lib.games).is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Stop timed out: {pid}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
    for path in [Path::new(&bundle), Path::new(&save)] {
        std::fs::File::open(path.parent().unwrap())
            .unwrap()
            .try_lock()
            .unwrap();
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
