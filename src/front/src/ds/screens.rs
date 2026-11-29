//! The live screen layout of a 3DS title (`ds_layout`): front3ds enables it before the window opens
//! (the Switch front never does, so F9 and the F1 page's "Screens" exist only for 3DS titles); it
//! starts from the ini and is changed by F9 / Shift+F9, the F1 page, the control pipe's `layout`
//! and an edit of the ini while playing. Each change is logged and written back to the ini, and
//! the window thread is told (it opens or closes the screen window for `split`). The layout before
//! `split` is kept: closing the screen window goes back to it.

use super::layout::Layout;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// whether this front end can open the bottom screen's own window (Linux: not built, so `split`
/// is out of the cycle and refused there)
pub const SPLIT: bool = cfg!(windows);

static ENABLED: AtomicBool = AtomicBool::new(false);
static CURRENT: AtomicU8 = AtomicU8::new(0);
static BEFORE_SPLIT: AtomicU8 = AtomicU8::new(0);

fn of(i: u8) -> Layout {
    Layout::ALL[i as usize % Layout::ALL.len()]
}

fn index(l: Layout) -> u8 {
    Layout::ALL.iter().position(|x| *x == l).unwrap_or(0) as u8
}

/// what a layout value from the ini becomes here: unknown values are stacked, and `split` where
/// no second window can be made is stacked with a log line
pub fn accept(value: &str, split: bool) -> (Layout, Option<String>) {
    match Layout::parse(value) {
        Some(Layout::Split) if !split => {
            (Layout::Stacked, Some("ds_layout=split: no second window on this platform; stacked".into()))
        }
        Some(l) => (l, None),
        None => (Layout::Stacked, Some(format!("ds_layout={value}: not a layout; stacked"))),
    }
}

/// A 3DS title: the layout from the ini (read by `setup`), followed live from now on.
pub fn enable() {
    let (l, note) = accept(&nxconfig::string("ds_layout"), SPLIT);
    if let Some(note) = note {
        crate::flog!("screens: {note}");
    }
    CURRENT.store(index(l), Ordering::Release);
    ENABLED.store(true, Ordering::Release);
    crate::flog!("screens: {} (ds_layout)", l.name());
    // a listener runs under nxconfig's listener lock: it never calls nxconfig::set
    nxconfig::on_change(|k, v| {
        if k == "ds_layout" {
            from_ini(v);
        }
    });
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub fn current() -> Layout {
    of(CURRENT.load(Ordering::Acquire))
}

/// whether the bottom screen has a window of its own now
pub fn split() -> bool {
    enabled() && current() == Layout::Split
}

fn store(l: Layout) {
    let old = current();
    if l == Layout::Split && old != Layout::Split {
        BEFORE_SPLIT.store(index(old), Ordering::Release);
    }
    CURRENT.store(index(l), Ordering::Release);
}

/// Sets the layout (`why` names who: "F9", "F1", "ctl"), logs it, writes it to the ini and tells the
/// window thread.
pub fn set(l: Layout, why: &str) -> Result<Layout, String> {
    if !enabled() {
        return Err("not a 3DS title".into());
    }
    if l == Layout::Split && !SPLIT {
        return Err("split: no second window on this platform".into());
    }
    store(l);
    crate::flog!("{why}: screens {}", l.name());
    nxconfig::set("ds_layout", l.name());
    crate::window::screens_changed();
    Ok(l)
}

/// F9 (`step` 1) / Shift+F9 (-1)
pub fn cycle(step: i32, why: &str) {
    let _ = set(current().step(step, SPLIT), why);
}

/// The screen window was closed: the screens go back together, in the layout before `split`.
pub fn merge() {
    let back = of(BEFORE_SPLIT.load(Ordering::Acquire));
    let _ = set(if back == Layout::Split { Layout::Stacked } else { back }, "screen window closed");
}

/// The ini was edited while playing (a change made here comes back equal and does nothing).
fn from_ini(value: &str) {
    if !enabled() {
        return;
    }
    let (l, note) = accept(value, SPLIT);
    if l == current() {
        return;
    }
    if let Some(note) = note {
        crate::flog!("screens: {note}");
    }
    store(l);
    crate::flog!("settings file: screens {}", l.name());
    crate::window::screens_changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_values_are_accepted_or_stacked_with_a_note() {
        assert_eq!(accept("side", true), (Layout::Side, None));
        assert_eq!(accept("split", true), (Layout::Split, None));
        let (l, note) = accept("split", false);
        assert_eq!(l, Layout::Stacked);
        assert!(note.is_some_and(|n| n.contains("no second window")));
        assert_eq!(accept("nonsense", true).0, Layout::Stacked);
    }

    #[test]
    fn the_layout_before_split_is_kept_for_the_merge() {
        store(Layout::Side);
        store(Layout::Split);
        assert_eq!(of(BEFORE_SPLIT.load(Ordering::Acquire)), Layout::Side);
        store(Layout::Split);
        assert_eq!(of(BEFORE_SPLIT.load(Ordering::Acquire)), Layout::Side, "split again keeps it");
        store(Layout::Stacked);
    }
}
