//! The software keyboard library applet (applet 0x401), as Azahar's HLE applet
//! (`hle/applets/swkbd.cpp`, the frontend's checks in `frontend/applets/swkbd.cpp`) behind the
//! APT library-applet calls (`apt.rs`). The text comes from the same place as the Switch keyboard
//! (`nxos::services::swkbd`): a box over the game to type in, with `keyboard_text` ("Player") in
//! it, or that text at once when `keyboard_box` is off or no box can open.
//!
//! The exchange (Azahar `AppletManager` + `SoftwareKeyboard`): the application prepares the
//! applet, sends it a Request with its capture-buffer size (answered with a Response carrying a
//! new shared memory), starts it with the 0x400-byte `SoftwareKeyboardConfig` and the shared
//! memory the text goes into, and waits for its parameter: WakeupByExit with the config back
//! (return code, text length), or a Message when the config asks for the title's own check.

use crate::hle::{AptParameter, Host};
use runtime3ds::Process3ds;

pub const SOFTWARE_KEYBOARD: u32 = 0x401;
/// SoftwareKeyboard1 (the system applet's id for the same keyboard)
pub const SOFTWARE_KEYBOARD_1: u32 = 0x201;
pub const CONFIG_SIZE: usize = 0x400;

// APT signals (Azahar `SignalType`)
pub const SIGNAL_WAKEUP: u32 = 0x1;
pub const SIGNAL_REQUEST: u32 = 0x2;
pub const SIGNAL_RESPONSE: u32 = 0x3;
pub const SIGNAL_MESSAGE: u32 = 0x5;
pub const SIGNAL_WAKEUP_BY_EXIT: u32 = 0xA;
pub const SIGNAL_WAKEUP_BY_CANCEL: u32 = 0xC;

// SoftwareKeyboardConfig offsets (Azahar `swkbd.h`, 0x400 bytes)
const NUM_BUTTONS_M1: usize = 0x04;
const VALID_INPUT: usize = 0x08;
const FILTER_FLAGS: usize = 0x18;
const MAX_TEXT_LENGTH: usize = 0x20;
const MAX_DIGITS: usize = 0x24;
const HINT_TEXT: usize = 0x90;
const HINT_TEXT_LEN: usize = 65;
const INITIAL_TEXT_OFFSET: usize = 0x120;
const RETURN_CODE: usize = 0x138;
const TEXT_OFFSET: usize = 0x144;
const TEXT_LENGTH: usize = 0x148;
const CALLBACK_RESULT: usize = 0x14C;

// filter flags
const FILTER_DIGITS: u32 = 1;
const FILTER_AT: u32 = 1 << 1;
const FILTER_PERCENT: u32 = 1 << 2;
const FILTER_BACKSLASH: u32 = 1 << 3;
const FILTER_CALLBACK: u32 = 1 << 5;

/// the library applet slot (Azahar's LibraryApplet slot with its HLE applet)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryApplet {
    pub id: u32,
    /// the applet that launched it, which its parameters go back to
    pub parent: u32,
    /// started (the Wakeup with the config arrived)
    pub active: bool,
    /// the config as last received (0x400 bytes)
    pub config: Vec<u8>,
    /// the text shared memory: (handle, base address in the application)
    pub text_memory: Option<(u32, u32)>,
}

impl LibraryApplet {
    pub fn new(id: u32, parent: u32) -> LibraryApplet {
        LibraryApplet { id, parent, active: false, config: Vec::new(), text_memory: None }
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn put_u16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// a NUL-terminated UTF-16 field of at most `len` units
fn utf16_field(b: &[u8], at: usize, len: usize) -> String {
    let units: Vec<u16> = (0..len).map(|i| u16_at(b, at + 2 * i)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// the parts of the config the keyboard acts on
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// 0 one button (OK), 1 two (Cancel | OK), 2 three, 3 none
    pub buttons_m1: u32,
    /// 0 anything, 1 not empty, 2 not empty and not blank, 3 not blank, 4 fixed length
    pub valid_input: u32,
    pub filters: u32,
    pub max_text_length: u16,
    pub max_digits: u16,
    pub hint: String,
    pub initial_text_offset: u32,
}

impl Config {
    pub fn parse(bytes: &[u8]) -> Option<Config> {
        if bytes.len() < CONFIG_SIZE {
            return None;
        }
        Some(Config {
            buttons_m1: u32_at(bytes, NUM_BUTTONS_M1),
            valid_input: u32_at(bytes, VALID_INPUT),
            filters: u32_at(bytes, FILTER_FLAGS),
            max_text_length: u16_at(bytes, MAX_TEXT_LENGTH),
            max_digits: u16_at(bytes, MAX_DIGITS),
            hint: utf16_field(bytes, HINT_TEXT, HINT_TEXT_LEN),
            initial_text_offset: u32_at(bytes, INITIAL_TEXT_OFFSET),
        })
    }

    /// the OK button's index (the rightmost; Azahar's frontend presses it, and only its text is
    /// checked)
    pub fn ok_button(&self) -> u8 {
        match self.buttons_m1 {
            1 => 1,
            2 => 2,
            _ => 0,
        }
    }
}

/// Azahar `Frontend::SoftwareKeyboard::ValidateInput` (filters, length, accepted input): why the
/// text cannot be sent, or None
pub fn validate(config: &Config, text: &str) -> Option<&'static str> {
    if config.filters & FILTER_DIGITS != 0
        && text.chars().filter(|c| c.is_ascii_digit()).count() > config.max_digits as usize
    {
        return Some("more digits than the keyboard allows");
    }
    if config.filters & FILTER_AT != 0 && text.contains('@') {
        return Some("an @ sign is not allowed");
    }
    if config.filters & FILTER_PERCENT != 0 && text.contains('%') {
        return Some("a % sign is not allowed");
    }
    if config.filters & FILTER_BACKSLASH != 0 && text.contains('\\') {
        return Some("a backslash is not allowed");
    }
    let units = text.encode_utf16().count();
    if units > config.max_text_length as usize {
        return Some("longer than the keyboard's maximum length");
    }
    let blank = text.chars().all(|c| c.is_ascii_whitespace());
    match config.valid_input {
        4 if units != config.max_text_length as usize => Some("the keyboard wants a fixed length"),
        2 if blank => Some("blank input is not allowed"),
        3 if blank => Some("blank input is not allowed"),
        1 if text.is_empty() => Some("empty input is not allowed"),
        _ => None,
    }
}

/// Azahar `SoftwareKeyboard::Update`: the return code for the button, the text length and
/// offset 0 written into the config; the UTF-16 text with its terminator for the shared memory
pub fn answer(config_bytes: &mut [u8], config: &Config, text: &str, button: u8) -> Vec<u8> {
    let return_code: i32 = match config.buttons_m1 {
        0 => 0,
        1 => 1 + button.min(1) as i32,
        2 => 3 + button.min(2) as i32,
        _ => -1,
    };
    put_u32(config_bytes, RETURN_CODE, return_code as u32);
    let units: Vec<u16> = text.encode_utf16().collect();
    put_u16(config_bytes, TEXT_LENGTH, units.len() as u16);
    put_u32(config_bytes, TEXT_OFFSET, 0);
    let mut out = Vec::with_capacity(units.len() * 2 + 2);
    for u in units.iter().chain(std::iter::once(&0)) {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// the text to offer: the title's initial text in the shared memory, else `keyboard_text`
fn initial_text(process: &Process3ds, config: &Config, memory: Option<(u32, u32)>) -> String {
    if let Some((_, base)) = memory {
        if base != 0 && config.initial_text_offset != u32::MAX {
            let at = base.wrapping_add(config.initial_text_offset);
            let mut raw = vec![0u8; 2 * (config.max_text_length as usize + 1).min(512)];
            process.memory.read_bytes(at, &mut raw);
            let text = utf16_field(&raw, 0, raw.len() / 2);
            if !text.is_empty() {
                return text;
            }
        }
    }
    nxos::services::swkbd::default_text()
}

/// queues a parameter for the application and signals its parameter event (Azahar
/// `CancelAndSendParameter` to an LLE destination)
pub fn send_to_application(host: &Host, process: &Process3ds, parameter: AptParameter) {
    let event = {
        let mut state = host.state.lock().unwrap();
        state.apt.next_parameter = Some(parameter);
        state.apt.parameter_pending = true;
        state.apt_parameter_event
    };
    if let Some(event) = event {
        process.signal_event(event);
    }
}

/// a parameter the application sends to the keyboard (Azahar `Applet::ReceiveParameter` +
/// `SoftwareKeyboard::ReceiveParameterImpl`); Err names what it cannot take
pub fn receive(host: &Host, process: &Process3ds, parameter: AptParameter) -> Result<(), String> {
    let Some(applet) = host.state.lock().unwrap().apt.library.clone() else {
        return Err("no library applet is prepared".into());
    };
    match parameter.signal {
        SIGNAL_WAKEUP => start(host, process, applet, parameter),
        SIGNAL_WAKEUP_BY_CANCEL => {
            finalize(host, process, &applet, applet.config.clone());
            Ok(())
        }
        SIGNAL_REQUEST => {
            // the capture buffer's size: a new shared memory of that size answers it
            let size = if parameter.buffer.len() >= 4 { u32_at(&parameter.buffer, 0) } else { 0 };
            let Some(memory) = host.register_shared(process, crate::hle::SharedKind::Other, size.max(0x1000)) else {
                return Err(format!("no shared memory of {size:#x} bytes for the capture buffer"));
            };
            host.say(format!("swkbd: Request (capture buffer {size:#x} bytes) -> Response with shared memory {memory:#x}"));
            send_to_application(
                host,
                process,
                AptParameter { sender: applet.id, destination: applet.parent, signal: SIGNAL_RESPONSE, object: memory, buffer: Vec::new() },
            );
            Ok(())
        }
        SIGNAL_MESSAGE => {
            // the title's callback verdict on the text: 0 OK, 1 close (banned input), 2 retry
            let mut config = parameter.buffer.clone();
            if config.len() < CONFIG_SIZE {
                return Err(format!("a callback Message of {} bytes (the config is 0x400)", config.len()));
            }
            match u32_at(&config, CALLBACK_RESULT) {
                0 => finalize(host, process, &applet, config),
                1 => {
                    put_u32(&mut config, RETURN_CODE, 30);
                    put_u32(&mut config, TEXT_OFFSET, 0);
                    put_u16(&mut config, TEXT_LENGTH, 0);
                    finalize(host, process, &applet, config);
                }
                _ => {
                    let mut applet = applet;
                    applet.config = config;
                    host.state.lock().unwrap().apt.library = Some(applet.clone());
                    run_keyboard(host, process, applet);
                }
            }
            Ok(())
        }
        other => Err(format!("signal {other:#x} to the software keyboard")),
    }
}

/// Azahar `SoftwareKeyboard::Start`: the config and the text memory, then the keyboard runs
fn start(host: &Host, process: &Process3ds, mut applet: LibraryApplet, parameter: AptParameter) -> Result<(), String> {
    if parameter.buffer.len() != CONFIG_SIZE {
        return Err(format!("a keyboard config of {} bytes (0x400 expected)", parameter.buffer.len()));
    }
    applet.active = true;
    applet.config = parameter.buffer;
    applet.text_memory = process.memory_block(parameter.object).map(|(base, _)| (parameter.object, base));
    host.state.lock().unwrap().apt.library = Some(applet.clone());
    run_keyboard(host, process, applet);
    Ok(())
}

/// the frontend: on its own host thread (a box waits for the player while the title's threads,
/// parked on the parameter event, keep the core free), then Update
fn run_keyboard(host: &Host, process: &Process3ds, applet: LibraryApplet) {
    let host = host as *const Host as usize;
    let process = process as *const Process3ds as usize;
    std::thread::Builder::new()
        .name("os3ds-swkbd".into())
        .spawn(move || {
            // safe: the host and the process outlive the run's threads (the DSP clock relies on the same)
            let (host, process) = unsafe { (&*(host as *const Host), &*(process as *const Process3ds)) };
            keyboard(host, process, applet);
        })
        .ok();
}

fn keyboard(host: &Host, process: &Process3ds, applet: LibraryApplet) {
    let Some(config) = Config::parse(&applet.config) else { return };
    let default = initial_text(process, &config, applet.text_memory);
    let title = if config.hint.is_empty() { "Enter text".to_string() } else { config.hint.clone() };
    let max = config.max_text_length as usize;
    let mut offered = default;
    let text = loop {
        let text = nxos::services::swkbd::ask_text(&title, &offered, max).unwrap_or_else(|| offered.clone());
        match validate(&config, &text) {
            None => break text,
            Some(why) if nxos::services::swkbd::box_opens() => {
                host.say(format!("swkbd: '{text}' refused ({why}); asking again"));
                offered = text;
            }
            Some(why) => {
                host.gap(format!(
                    "swkbd: keyboard_text '{text}' does not fit the title's keyboard ({why}); set keyboard_text or keyboard_box"
                ));
                return;
            }
        }
    };
    let mut bytes = applet.config.clone();
    let text_bytes = answer(&mut bytes, &config, &text, config.ok_button());
    match applet.text_memory {
        Some((_, base)) if base != 0 => process.memory.write_bytes(base, &text_bytes),
        _ => host.gap("swkbd: the title gave no text memory the keyboard can write"),
    }
    host.say(format!("swkbd: \"{title}\" -> '{text}' (max {max}, buttons {})", config.buttons_m1 + 1));
    if config.filters & FILTER_CALLBACK != 0 {
        if let Some(a) = host.state.lock().unwrap().apt.library.as_mut() {
            a.config = bytes.clone();
        }
        send_to_application(
            host,
            process,
            AptParameter { sender: applet.id, destination: applet.parent, signal: SIGNAL_MESSAGE, object: 0, buffer: bytes },
        );
    } else {
        finalize(host, process, &applet, bytes);
    }
}

/// Azahar `SoftwareKeyboard::Finalize` -> `CloseLibraryApplet`: WakeupByExit with the config
/// back to the parent, and the library slot is free again
fn finalize(host: &Host, process: &Process3ds, applet: &LibraryApplet, config: Vec<u8>) {
    host.state.lock().unwrap().apt.library = None;
    send_to_application(
        host,
        process,
        AptParameter { sender: applet.id, destination: applet.parent, signal: SIGNAL_WAKEUP_BY_EXIT, object: 0, buffer: config },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(buttons_m1: u32, valid: u32, filters: u32, max: u16) -> Vec<u8> {
        let mut b = vec![0u8; CONFIG_SIZE];
        put_u32(&mut b, NUM_BUTTONS_M1, buttons_m1);
        put_u32(&mut b, VALID_INPUT, valid);
        put_u32(&mut b, FILTER_FLAGS, filters);
        put_u16(&mut b, MAX_TEXT_LENGTH, max);
        for (i, u) in "Name".encode_utf16().enumerate() {
            put_u16(&mut b, HINT_TEXT + 2 * i, u);
        }
        b
    }

    #[test]
    fn the_config_reads_at_azahars_offsets() {
        let c = Config::parse(&config(1, 2, FILTER_AT, 8)).unwrap();
        assert_eq!((c.buttons_m1, c.valid_input, c.filters, c.max_text_length), (1, 2, FILTER_AT, 8));
        assert_eq!(c.hint, "Name");
        assert_eq!(c.ok_button(), 1);
    }

    #[test]
    fn the_checks_are_the_frontends() {
        let c = Config::parse(&config(0, 2, FILTER_AT | FILTER_DIGITS, 6)).unwrap();
        assert_eq!(validate(&c, "Player"), None);
        assert!(validate(&c, "Players").is_some(), "seven characters, six allowed");
        assert!(validate(&c, "a@b").is_some());
        assert!(validate(&c, "a1").is_some(), "max digits 0");
        assert!(validate(&c, "   ").is_some(), "not blank");
        let fixed = Config::parse(&config(0, 4, 0, 4)).unwrap();
        assert!(validate(&fixed, "abc").is_some());
        assert_eq!(validate(&fixed, "abcd"), None);
    }

    #[test]
    fn the_answer_carries_the_buttons_return_code_and_the_text() {
        let mut bytes = config(1, 0, 0, 10);
        let c = Config::parse(&bytes).unwrap();
        let text = answer(&mut bytes, &c, "Yumi", c.ok_button());
        assert_eq!(u32_at(&bytes, RETURN_CODE), 2, "D1Click1: the right (OK) button of two");
        assert_eq!(u16_at(&bytes, TEXT_LENGTH), 4);
        assert_eq!(u32_at(&bytes, TEXT_OFFSET), 0);
        assert_eq!(text, vec![b'Y', 0, b'u', 0, b'm', 0, b'i', 0, 0, 0]);
        let mut one = config(0, 0, 0, 10);
        let c1 = Config::parse(&one).unwrap();
        answer(&mut one, &c1, "x", c1.ok_button());
        assert_eq!(u32_at(&one, RETURN_CODE), 0, "D0Click");
    }
}
