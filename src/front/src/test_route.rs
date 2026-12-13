//! Device harness. Launch environment only, never package metadata. Scripted
//! runs always use a fresh save root; no caller-selected paths or commands.
#[cfg(target_os = "ios")]
use std::{path::PathBuf, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Shot,
    Pad(u64, [i32; 4]),
    End,
}

struct Route {
    events: Vec<(u64, Action)>,
    save: std::path::PathBuf,
}

#[cfg(target_os = "ios")]
static ROUTE: OnceLock<Route> = OnceLock::new();

// start:buttons:duration in presents, start:shot, last:end.
fn parse(text: &str) -> Option<Vec<(u64, Action)>> {
    if text.len() > 8192 || !text.is_ascii() {
        return None;
    }
    let mut events = Vec::new();
    let (mut last, mut shots, mut ended) = (0, 0, false);
    for token in text.split(',') {
        let (at, op) = token.split_once(':')?;
        let at = at.parse::<u64>().ok()?;
        if ended || at == 0 || at > 108_000 || events.len() >= 512 {
            return None;
        }
        let action = match op {
            "shot" if shots < 32 => {
                shots += 1;
                Action::Shot
            }
            "end" if at > last => {
                ended = true;
                Action::End
            }
            _ => {
                let (keys, n) = op.split_once(':')?;
                let n = n.parse::<u64>().ok()?;
                if keys.is_empty() || at <= last || !(1..=600).contains(&n) {
                    return None;
                }
                let (buttons, axes) = nxos::input::script::parse_keys(keys).ok()?;
                last = at + n;
                events.push((last, Action::Pad(0, [0; 4])));
                Action::Pad(buttons, axes)
            }
        };
        events.push((at, action));
    }
    events.sort_by_key(|e| e.0);
    (ended && events.last()?.1 == Action::End).then_some(events)
}

// An optional developer launch prefix restores one committed file, never
// the transaction's .work tree. The launch cannot name a source or destination.
fn isolate(tmp: &std::path::Path, pid: u32, seeded: bool) -> std::io::Result<std::path::PathBuf> {
    use std::{fs, io};
    let save = tmp.join(format!("nxrs-route-{pid}"));
    fs::create_dir(&save)?;
    if !seeded {
        return Ok(save);
    }
    let seed = tmp.join("nxrs-route-seed");
    if !seed.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut files = fs::read_dir(seed)?;
    let file = files.next().ok_or(io::ErrorKind::NotFound)??;
    if files.next().is_some() || !file.file_type()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let input = options.open(file.path())?;
    let meta = input.metadata()?;
    if !meta.is_file() || !(1..=16 * 1024 * 1024).contains(&meta.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let user = save.join("user1");
    fs::create_dir(&user)?;
    let mut output = fs::File::create_new(user.join(file.file_name()))?;
    use io::Read;
    if io::copy(&mut input.take(meta.len() + 1), &mut output)? != meta.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(save)
}

fn prepare_at(tmp: &std::path::Path, pid: u32, spec: &str) -> std::io::Result<Route> {
    let seeded = spec.strip_prefix("seed-user1,");
    let events = parse(seeded.unwrap_or(spec))
        .ok_or_else(|| std::io::Error::other("invalid device test route"))?;
    let save = isolate(tmp, pid, seeded.is_some())?;
    Ok(Route { events, save })
}

#[cfg(target_os = "ios")]
pub(super) fn prepare() {
    let Some(spec) = std::env::var_os("NXRS_TEST_ROUTE") else { return };
    let route = prepare_at(&std::env::temp_dir(), std::process::id(), spec.to_str().unwrap_or_default())
        .unwrap_or_else(|e| nxrt::rt::fatal(&format!("cannot isolate device test save: {e}")));
    if ROUTE.set(route).is_err() {
        nxrt::rt::fatal("cannot isolate device test save");
    }
}

#[cfg(target_os = "ios")]
pub(super) fn save() -> Option<PathBuf> {
    ROUTE.get().map(|r| r.save.clone())
}

#[cfg(target_os = "ios")]
pub(super) fn runner() -> impl FnMut() {
    let mut events = ROUTE.get().into_iter().flat_map(|r| &r.events).peekable();
    move || {
        if events.peek().is_none() {
            return;
        }
        let now = nxos::nvn::presents();
        while let Some(&(at, action)) = events.next_if(|e| e.0 <= now) {
            crate::flog!("test route: present {now} (target {at}) {action:?}");
            match action {
                Action::Shot => {
                    let path = crate::capture::captures_dir().join(format!("route-{at}.png"));
                    nxgfx::vk::shot::request(&path.display().to_string());
                }
                Action::Pad(b, axes) => nxos::input::SCRIPT.set(b, axes),
                Action::End => crate::quit("device test route completed"),
            }
        }
    }
}

#[test]
fn bounded_pad_script_releases_and_fails_closed() {
    let events = parse("10:L+R:5,12:shot,30:end").unwrap();
    assert_eq!(events[0], (10, Action::Pad(192, [0; 4])));
    assert_eq!(events[1], (12, Action::Shot));
    assert_eq!(events[2], (15, Action::Pad(0, [0; 4])));
    for bad in ["", "10:A:1", "1:A:600,2:end", "4:shot,1:end", "2:A:6,4:B:1,10:end",
                "1:A:601,999:end", "1:../x:1,3:end", "1:end,2:shot", "109000:end"] {
        assert!(parse(bad).is_none(), "{bad}");
    }
    assert!(parse(&("1:shot,".repeat(33) + "2:end")).is_none());
}

#[test]
fn restore_single_use_save_to_fresh_transactions_only() {
    use std::fs;
    let tmp = std::env::temp_dir().join(format!("route-restore-test-{}", std::process::id()));
    fs::create_dir(&tmp).unwrap();
    let seed = tmp.join("nxrs-route-seed");
    assert!(isolate(&tmp, 1, true).is_err());
    fs::create_dir(&seed).unwrap();
    assert!(isolate(&tmp, 2, true).is_err());
    fs::write(seed.join("slot.dat"), b"map").unwrap();
    let empty = prepare_at(&tmp, 3, "1:shot,2:end").unwrap();
    assert!(!empty.save.join("user1").exists());
    assert!(prepare_at(&tmp, 4, "seed-user1,1:A:8").is_err());
    let spec = "seed-user1,1:shot,2:end";
    let restored = prepare_at(&tmp, 4, spec).unwrap();
    assert_eq!(restored.events, empty.events);
    let first = restored.save.join("user1/slot.dat");
    fs::write(&first, b"consumed").unwrap();
    assert!(isolate(&tmp, 4, true).is_err());
    let second = isolate(&tmp, 5, true).unwrap().join("user1/slot.dat");
    assert_eq!(fs::read(first).unwrap(), b"consumed");
    assert_eq!(fs::read(second).unwrap(), b"map");
    assert_eq!(fs::read(seed.join("slot.dat")).unwrap(), b"map");
    fs::create_dir(seed.join("extra")).unwrap();
    assert!(isolate(&tmp, 6, true).is_err());
    #[cfg(unix)]
    {
        fs::rename(&seed, tmp.join("original")).unwrap();
        std::os::unix::fs::symlink(tmp.join("original"), &seed).unwrap();
        assert!(isolate(&tmp, 7, true).is_err());
        fs::remove_file(&seed).unwrap();
        fs::create_dir(&seed).unwrap();
        std::os::unix::fs::symlink(tmp.join("original/slot.dat"), seed.join("slot.dat")).unwrap();
        assert!(isolate(&tmp, 8, true).is_err());
    }
    fs::remove_dir_all(tmp).unwrap();
}

// Local scratch input only. Never open a title home or the protected archive.
#[test]
#[ignore = "requires a disposable build/play/route-fixture/nxrs-route-seed and NXRS_TEST_ROUTE"]
fn restore_local_route_fixture_twice() {
    use std::fs;
    let tmp = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/play/route-fixture");
    let spec = std::env::var("NXRS_TEST_ROUTE").unwrap();
    let events = parse(spec.strip_prefix("seed-user1,").unwrap()).unwrap();
    let seed = tmp.join("nxrs-route-seed");
    let file = fs::read_dir(&seed).unwrap().next().unwrap().unwrap().file_name();
    let source = seed.join(&file);
    let original = fs::read(&source).unwrap();
    let pid = std::process::id();
    for id in [pid, pid + 1] {
        let route = prepare_at(&tmp, id, &spec).unwrap();
        assert_eq!(route.events, events);
        assert_eq!(route.save, tmp.join(format!("nxrs-route-{id}")));
        let restored = route.save.join("user1").join(&file);
        assert_eq!(fs::read(&restored).unwrap(), original);
        eprintln!("restored {} bytes, {} events, scratch {id}", original.len(), events.len());
        // Simulate the one-use transaction changing only the first copy.
        if id == pid {
            fs::write(restored, b"consumed").unwrap();
        }
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}
