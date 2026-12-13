//! The Frame Rate menu in the macOS menu bar (docs/waves/FPS-MENU.md; nxnative `front_mac.m` DmFpsMenuDelegate):
//! `Native`, `30 fps`, `60 fps` (and `120 fps` where the game's profile allows it), a check on the rate in effect, a
//! click applied at once. The AppKit side is `adapter/menu.m`; the rows, the check and the setter are the os layer's
//! (`nxos::fps`), the same setter the control command `fps` calls. This file is the two callbacks between them and
//! the control command `menu` (what AppKit holds, and a row chosen the way a click chooses it).

use std::ffi::c_char;

/// One row as the shim takes it (`nxrs_fps_item` in `adapter/menu.m`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Row {
    pub target: i32,
    pub checked: i32,
    pub title: [c_char; 24],
}

impl Row {
    const EMPTY: Row = Row {
        target: 0,
        checked: 0,
        title: [0; 24],
    };
}

// iOS has no menu bar: the same rows and the same setter are behind the on-screen pad's gear (`adapter/ios_pad.m`,
// installed by the window module), so `Row`, `fill`, `items` and `pick` are built there too, and the AppKit menu
// below is macOS's alone.
#[cfg(target_os = "macos")]
extern "C" {
    fn nxrs_fps_menu_install(
        items: extern "C" fn(*mut Row, i32) -> i32,
        pick: extern "C" fn(i32),
    ) -> i32;
    fn nxrs_fps_menu_describe(out: *mut c_char, cap: i32) -> i32;
    fn nxrs_fps_menu_click(target: i32) -> i32;
    fn nxrs_fps_menu_hold(seconds: f64) -> i32;
}

/// The os layer's rows into the shim's: as many as fit, each title cut to its field and NUL-terminated. Returns the
/// number written.
pub fn fill(rows: &[nxos::fps::MenuItem], out: &mut [Row]) -> usize {
    let n = rows.len().min(out.len());
    for (r, o) in rows.iter().zip(out.iter_mut()) {
        *o = Row::EMPTY;
        o.target = r.target as i32;
        o.checked = r.checked as i32;
        for (d, b) in o.title[..23].iter_mut().zip(r.title.bytes()) {
            *d = b as c_char;
        }
    }
    n
}

/// AppKit (UIKit on iOS) asks for the rows at every open of the menu (main thread).
pub extern "C" fn items(out: *mut Row, cap: i32) -> i32 {
    if out.is_null() || cap <= 0 {
        return 0;
    }
    // SAFETY: the shim hands its own array of `cap` rows
    let out = unsafe { std::slice::from_raw_parts_mut(out, cap as usize) };
    fill(&nxos::fps::menu_items(), out) as i32
}

/// A row was clicked (main thread): its target goes to the setter.
pub extern "C" fn pick(target: i32) {
    crate::flog!("menu: Frame Rate: {}", nxos::fps::name(target as u32));
    let _ = nxos::fps::set_target(target as i64);
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn nxrs_ios_display_mode() -> i32 {
    nxos::services::oe::opmode()
}

#[cfg(target_os = "ios")]
#[no_mangle]
pub extern "C" fn nxrs_ios_pick_display_mode(mode: i32) {
    let value = match mode {
        0 => "0",
        1 => "1",
        _ => return,
    };
    nxconfig::set("docked", value);
    // A32 boot does not install options::watch. This is a no-op if the watcher already ran.
    nxos::services::oe::set_opmode(mode);
    nxconfig::flush();
    crate::flog!("menu: Display Mode: docked={mode}");
}

/// Appends the menu to the app's main menu. Main thread, once the application has finished launching (winit's
/// `resumed`: its default menu is there by then).
#[cfg(target_os = "macos")]
pub fn install() {
    // SAFETY: called on the main thread; the callbacks are plain functions that live as long as the process
    match unsafe { nxrs_fps_menu_install(items, pick) } {
        1 => crate::flog!("menu: Frame Rate added to the menu bar"),
        2 => crate::flog!(
            "menu: the app had no main menu yet; one was made for Frame Rate (an app menu with Quit, then it)"
        ),
        0 => crate::flog!("[RED] menu: Frame Rate not added (not on the main thread)"),
        _ => {}
    }
}

#[cfg(target_os = "macos")]
fn describe() -> String {
    let mut buf = vec![0u8; 2048];
    // SAFETY: the shim writes at most `cap` bytes, NUL-terminated
    let n = unsafe { nxrs_fps_menu_describe(buf.as_mut_ptr() as *mut c_char, buf.len() as i32) };
    buf.truncate(n.max(0) as usize);
    String::from_utf8_lossy(&buf).into_owned()
}

/// The control command `menu`: alone, the menu bar's titles and the Frame Rate rows as AppKit holds them now
/// (`<target> <checked> <title>`); `menu click <0|native|30|60|120>` chooses that row through AppKit, as a click on
/// it does (the row's action sent to its target); `menu hold <seconds>` opens the menu on the main thread for that
/// long (AppKit's menu tracking loop, as for a menu opened from the bar) and closes it, answering at once: with
/// `status` before and after it shows whether the game presents while a menu is open.
#[cfg(target_os = "macos")]
pub fn command(args: &[&str]) -> String {
    const USAGE: &str = "usage: menu [click <0|native|30|60|120> | hold <seconds>]\n";
    match args {
        [] => describe(),
        ["click", t] => match nxos::fps::parse(t) {
            // SAFETY: the shim hops to the main thread itself
            Some(n) if unsafe { nxrs_fps_menu_click(n as i32) } == 1 => describe(),
            Some(n) => format!("no Frame Rate row for {n}\n{}", describe()),
            None => USAGE.into(),
        },
        ["hold", s] => match s.parse::<f64>() {
            // SAFETY: the shim does its AppKit work on the main thread's queue
            Ok(secs) if secs > 0.0 => match unsafe { nxrs_fps_menu_hold(secs) } {
                1 => format!(
                    "the Frame Rate menu is opened for {} s\n",
                    secs.clamp(0.1, 30.0)
                ),
                _ => "the Frame Rate menu is not installed\n".into(),
            },
            _ => USAGE.into(),
        },
        _ => USAGE.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(r: &Row) -> String {
        r.title
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8 as char)
            .collect()
    }

    /// The rows the shim shows are the os layer's, in order: the target a click sets, the check, the title
    /// NUL-terminated; no more than the shim has room for.
    #[test]
    fn the_shims_rows_are_the_os_layers() {
        let rows = nxos::fps::menu_items_of(30, 120);
        let mut out = [Row::EMPTY; 8];
        assert_eq!(fill(&rows, &mut out), 4);
        let got: Vec<(i32, i32, String)> = out[..4]
            .iter()
            .map(|r| (r.target, r.checked, title(r)))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 0, "Native".to_string()),
                (30, 1, "30 fps".to_string()),
                (60, 0, "60 fps".to_string()),
                (120, 0, "120 fps".to_string()),
            ]
        );
        assert!(out[..4].iter().all(|r| r.title[23] == 0));
        let mut two = [Row::EMPTY; 2];
        assert_eq!(fill(&rows, &mut two), 2);
        assert_eq!(title(&two[1]), "30 fps");
        // without fps_max 120 there is no 120 row to click
        let rows = nxos::fps::menu_items_of(0, 60);
        assert_eq!(fill(&rows, &mut out), 3);
        assert_eq!((out[0].target, out[0].checked), (0, 1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_menu_commands_usage() {
        assert!(command(&["click"]).starts_with("usage"));
        assert!(command(&["click", "fast"]).starts_with("usage"));
        assert!(command(&["open", "it"]).starts_with("usage"));
    }
}
