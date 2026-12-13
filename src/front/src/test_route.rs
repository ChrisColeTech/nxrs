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

#[cfg(target_os = "ios")]
struct Route {
    events: Vec<(u64, Action)>,
    save: PathBuf,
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

#[cfg(target_os = "ios")]
pub(super) fn prepare() {
    let Some(spec) = std::env::var_os("NXRS_TEST_ROUTE") else { return };
    let Some(events) = spec.to_str().and_then(parse) else {
        nxrt::rt::fatal("invalid device test route");
    };
    let save = std::env::temp_dir().join(format!("nxrs-route-{}", std::process::id()));
    if std::fs::create_dir(&save).is_err() || ROUTE.set(Route { events, save }).is_err() {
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
