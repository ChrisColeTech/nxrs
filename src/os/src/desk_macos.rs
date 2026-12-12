//! The desktop's own dialogs on macOS: `osascript`'s `display dialog` for a message, a text box or a question, and
//! `open` for files the browser opens. No AppleScript UI is shown in a headless run (`NXRS_TEST_RUN`, no display
//! session) — the callers log what they would have shown, as on Linux.

use std::process::{Command, Stdio};

/// A display to open a window on (a logged-in GUI session).
pub fn has_display() -> bool {
    std::env::var_os("SSH_CONNECTION").is_none()
        && (std::env::var_os("TERM_PROGRAM").is_some()
            || std::env::var_os("__CF_USER_TEXT_ENCODING").is_some()
            || std::env::var_os("HOME").is_some())
}

pub fn tool() -> Option<&'static str> {
    if has_display() {
        Some("osascript")
    } else {
        None
    }
}

fn osa(script: &str) -> Option<String> {
    let out = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A message box. `warning` chooses the caution icon. True when it was shown and acknowledged.
pub fn message(title: &str, text: &str, warning: bool) -> bool {
    if !has_display() {
        return false;
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let icon = if warning { "caution" } else { "note" };
    osa(&format!(
        "display dialog \"{}\" with title \"{}\" buttons {{\"OK\"}} default button \"OK\" with icon {}",
        esc(text),
        esc(title),
        icon
    ))
    .is_some()
}

/// A text box with `default`: the text typed, `None` when cancelled. Empty means the default kept.
pub fn entry(title: &str, prompt: &str, default: &str) -> Result<Option<String>, String> {
    if !has_display() {
        return Err("no display".into());
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "text returned of (display dialog \"{}\" with title \"{}\" default answer \"{}\" buttons {{\"OK\", \"Cancel\"}} default button \"OK\")",
        esc(prompt),
        esc(title),
        esc(default)
    );
    match osa(&script) {
        Some(s) => Ok(Some(s)),
        None => Ok(None),
    }
}

/// Opens `path` with the default application.
pub fn open(path: &std::path::Path) -> bool {
    Command::new("open")
        .arg(path)
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
