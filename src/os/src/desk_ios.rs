//! The desktop's dialogs on iOS (docs/47 P5): UIKit alerts over the game's view (`desk_ios.m`). An iOS app cannot
//! start `osascript` or a dialog tool (no process can be spawned), so the alert is the app's own: asked for from the
//! game's thread, shown and answered on the main thread, polled from here. One alert at a time; opening one closes
//! the one before it. A call from the main thread itself shows nothing (it would wait for an answer only it could
//! deliver) and takes the caller's headless path, as before these existed.

use std::ffi::{c_char, c_int, c_uint, CString};

extern "C" {
    fn nx_ios_alert_open(title: *const c_char, text: *const c_char, kind: c_int, deflt: *const c_char) -> c_uint;
    fn nx_ios_alert_answer(gen: c_uint) -> c_int;
    fn nx_ios_alert_text(buf: *mut c_char, n: usize) -> usize;
    fn nx_ios_alert_close(gen: c_uint);
    fn nx_ios_alert_tap(ok: c_int) -> c_int;
    fn nx_ios_ui_shot(path: *const c_char) -> c_int;
}

/// The control commands of the alerts (a scripted route on a device has no finger and sees no screen):
/// `alert ok|cancel` answers the alert on screen as a tap would, `uishot <name>` writes the window as UIKit draws
/// it, alerts included, into the captures folder.
pub fn register_commands() {
    nxconfig::ctl::register("alert", "ok | cancel: answers the alert on screen as a tap on that button", |a| {
        let ok = match a.first().copied() {
            Some("ok") => 1,
            Some("cancel") => 0,
            _ => return "alert ok | cancel".into(),
        };
        // SAFETY: no pointers; the shim answers on the main thread
        if unsafe { nx_ios_alert_tap(ok) } != 0 {
            crate::log!("ctl: alert answered {}", if ok != 0 { "OK" } else { "Cancel" });
            "answered".into()
        } else {
            "no alert is up".into()
        }
    });
    nxconfig::ctl::register("uishot", "<name>: the window as UIKit draws it (alerts included) into the captures folder", |a| {
        let Some(name) = a.first() else { return "uishot <name>".into() };
        let dir = std::env::current_dir().unwrap_or_default().join("captures");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join(std::path::Path::new(name).file_name().unwrap_or_default());
        let cp = c(&p.to_string_lossy());
        // SAFETY: a NUL-terminated path that lives through the call
        if unsafe { nx_ios_ui_shot(cp.as_ptr()) } != 0 {
            format!("{}", p.display())
        } else {
            "failed".into()
        }
    });
}

/// The alert's buttons and field (`desk_ios.m`): a Cancel button, a text field.
const CANCEL: c_int = 1;
const FIELD: c_int = 2;
/// `nx_ios_alert_answer`: still up, OK, no window to show it over (Cancel is 0).
const OPEN: c_int = -1;
const OK: c_int = 1;
const NOT_SHOWN: c_int = -2;

/// A C string of `s` (its text up to a NUL, which no title or prompt holds).
fn c(s: &str) -> CString {
    CString::new(s.split('\0').next().unwrap_or("")).unwrap_or_default()
}

fn ask(title: &str, text: &str, kind: c_int, default: &str) -> Option<c_uint> {
    let (t, x, d) = (c(title), c(text), c(default));
    // SAFETY: three NUL-terminated strings that live through the call (the shim copies them)
    let gen = unsafe { nx_ios_alert_open(t.as_ptr(), x.as_ptr(), kind, d.as_ptr()) };
    if gen != 0 {
        crate::log!(
            "alert {gen}: \"{title}\": \"{}\" (OK{}{})",
            text.replace('\n', " / "),
            if kind & CANCEL != 0 { ", Cancel" } else { "" },
            if kind & FIELD != 0 { ", a text field" } else { "" }
        );
    }
    (gen != 0).then_some(gen)
}

/// Waits for the alert's answer: Some(true) OK, Some(false) Cancel, None when it could not be shown.
fn wait(gen: c_uint) -> Option<bool> {
    loop {
        // SAFETY: a ticket of `open`
        match unsafe { nx_ios_alert_answer(gen) } {
            OPEN => std::thread::sleep(std::time::Duration::from_millis(30)),
            NOT_SHOWN => {
                crate::log!("alert {gen}: no window to show it over");
                return None;
            }
            a => {
                crate::log!("alert {gen}: answered {}", if a == OK { "OK" } else { "Cancel" });
                return Some(a == OK);
            }
        }
    }
}

/// Dialogs can be shown (from any thread but the main one).
pub fn has_display() -> bool {
    true
}

/// The dialog "tool": the app's own alerts.
pub fn tool() -> Option<&'static str> {
    Some("UIKit")
}

/// A message with an OK button. True when it was shown and acknowledged.
pub fn message(title: &str, text: &str, _warning: bool) -> bool {
    ask(title, text, 0, "").and_then(wait).is_some()
}

/// A text box with `default`: the text typed, `None` when cancelled.
pub fn entry(title: &str, prompt: &str, default: &str) -> Result<Option<String>, String> {
    let Some(gen) = ask(title, prompt, CANCEL | FIELD, default) else {
        return Err("no text prompt from the main thread".into());
    };
    match wait(gen) {
        None => Err("no window to show the text prompt over".into()),
        Some(false) => Ok(None),
        Some(true) => {
            let mut buf = vec![0u8; 2048];
            // SAFETY: a buffer of the length given; the shim writes at most that, NUL-terminated
            let n = unsafe { nx_ios_alert_text(buf.as_mut_ptr() as *mut c_char, buf.len()) };
            buf.truncate(n);
            Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
        }
    }
}

/// Nothing opens a file for the player on iOS (the Files app shows `Documents`).
pub fn open(_path: &std::path::Path) -> bool {
    false
}

/// A question that stays up until it is answered or closed from here: the prompt window of `ui.rs` (the controller
/// prompt, the Home prompt, the user picker), as the Linux desktop's.
pub struct Question {
    gen: c_uint,
}

impl Question {
    /// Opens it: OK answers "confirm", Cancel "cancel".
    pub fn open(title: &str, text: &str) -> Option<Question> {
        ask(title, text, CANCEL, "").map(|gen| Question { gen })
    }

    /// The answer once the player gave one: Some(true) confirm, Some(false) cancel, None still open.
    pub fn answer(&mut self) -> Option<bool> {
        // SAFETY: this question's ticket
        match unsafe { nx_ios_alert_answer(self.gen) } {
            OPEN => None,
            a => {
                crate::log!("alert {}: answered {}", self.gen, if a == OK { "OK" } else { "Cancel" });
                Some(a == OK)
            }
        }
    }

    /// Closes it (the controllers answered).
    pub fn close(self) {
        // SAFETY: this question's ticket
        unsafe { nx_ios_alert_close(self.gen) };
    }
}
