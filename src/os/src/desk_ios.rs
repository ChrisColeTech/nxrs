//! The desktop's dialogs on iOS: there are none yet. An iOS app cannot start `osascript` or `open` (no process can
//! be spawned), and the UIKit alerts are the front end's to show (docs/47 P5). Until they exist every caller takes
//! its headless path, the one a test run takes on the other hosts: it logs what it would have shown and goes on
//! with the default answer.

/// No dialog can be shown: callers log instead.
pub fn has_display() -> bool {
    false
}

/// No dialog tool.
pub fn tool() -> Option<&'static str> {
    None
}

/// A message is not shown; `false` says so.
pub fn message(_title: &str, _text: &str, _warning: bool) -> bool {
    false
}

/// A text box is not shown: the caller keeps its default.
pub fn entry(_title: &str, _prompt: &str, _default: &str) -> Result<Option<String>, String> {
    Err("no text prompt on iOS yet (docs/47 P5)".into())
}

/// Nothing opens a file for the player on iOS.
pub fn open(_path: &std::path::Path) -> bool {
    false
}
