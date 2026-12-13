//! The game window on macOS: a winit window (AppKit) on the process's main thread, its `CAMetalLayer` handed to
//! graphics as the Metal present surface (`VK_EXT_metal_surface`). The same behaviour as the Win32 / Linux windows
//! (`window.rs`, `window_linux.rs`): windowed or fullscreen (borderless) from the ini's `fullscreen`, F11 switches and
//! keeps the choice; the title shows the game, then the state (FPS limit, recording, frame generation).
//!
//! AppKit owns the process's main thread (winit panics if the `EventLoop` is made anywhere else), so this module's
//! `run_main` never returns until the game quits; the guest's main thread runs on a worker the entry spawned
//! (`front/src/lib.rs`). Title / fullscreen / cursor changes from workers are posted to the main thread as `Task`s
//! (docs/43 §7).
//!
//! Keys: F1 help and controls, F3 screenshot (captures/), F4 FPS limit 60 / unlimited, F5 diagnostic dump, F7 record
//! video, F6 the cheat panel, F8 full-resolution capture, F11 fullscreen, Esc quit. A held key's auto-repeat never
//! repeats these. Keys are read by position (winit's physical key codes) and handed to the keyboard map as Windows
//! virtual-key codes.

use crate::keys;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

mod shim {
    use std::ffi::c_void;
    extern "C" {
        pub fn nxrs_metal_layer_for_view(view: *mut c_void) -> *mut c_void;
        pub fn nxrs_metal_layer_resize(view: *mut c_void, layer: *mut c_void);
        /// The 3DS present: the RGBA canvas composited onto the window's layer (software, the GDI
        /// blit's equivalent); the layer is touched on the main thread only.
        pub fn nxrs_ds_present(view: *mut c_void, rgba: *const u8, w: u32, h: u32);
        /// Marks the app's window-state restoration secure, so a crashed run's saved state does not
        /// bring up the modal restore prompt on the main thread (docs/43 R19).
        #[cfg(target_os = "macos")]
        pub fn nxrs_secure_restorable_state();

        /// iOS (adapter/ios_pad.m): the on-screen pad over the view, with its gear menu (the Frame Rate rows and
        /// their setter, `menu_macos`; Quit); then the pad's state each tick (buttons as `keys::HELD`'s low 16
        /// bits, sticks -32767..32767, up positive); returns the number of controllers connected (their own
        /// input is the input layer's, `nxos::input::gc_apple`).
        /// iOS: the game's frames a second for the pad view's FPS counter (the gear menu's row), and the counter
        /// shown or hidden as that row does.
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_pad_set_fps(fps: f64);
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_pad_show_fps(on: i32);
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_pad_install(
            view: *mut c_void,
            items: Option<extern "C" fn(*mut crate::menu_macos::Row, i32) -> i32>,
            pick: Option<extern "C" fn(i32)>,
            quit: Option<extern "C" fn()>,
        );
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_pad_state(buttons: *mut u64, axes: *mut i32) -> i32;
        /// iOS (adapter/ios_app.m): the audio session set up, and the app's moves to the background and back,
        /// the thermal state and the audio interruptions reported from then on; 1 when the session is active.
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_app_install(
            background: extern "C" fn(i32),
            thermal: extern "C" fn(i32),
            audio: extern "C" fn(i32),
        ) -> i32;
        /// iOS, the hosted start (adapter/ios_view.m): a view of the engine's own filling the host's view, which
        /// takes the touches the pad leaves (`touch(down, x, y)` in pixels) and reports its size in pixels when
        /// it is laid out (`layout(w, h)`); the Metal view and the pad go inside it. Null without a view.
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_host_view(
            host_view: *mut c_void,
            touch: extern "C" fn(i32, f64, f64),
            layout: extern "C" fn(f64, f64),
            size: *mut f64,
        ) -> *mut c_void;
        /// iOS, the hosted start (adapter/ios_app.m): `active(1)` at "did become active", `active(0)` at "will
        /// resign active" (what winit's `resumed` / `suspended` are); returns 1 when the app is active now.
        #[cfg(target_os = "ios")]
        pub fn nxrs_ios_app_active_install(active: extern "C" fn(i32)) -> i32;
    }
}

static WINDOW: OnceLock<Arc<Window>> = OnceLock::new();
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static FOCUSED: AtomicBool = AtomicBool::new(false);
static MINIMISED: AtomicBool = AtomicBool::new(false);
pub static HELP_OPEN: AtomicBool = AtomicBool::new(false);
static TITLE: Mutex<String> = Mutex::new(String::new());
static FPS: Mutex<String> = Mutex::new(String::new());
static STATE: Mutex<[String; 3]> = Mutex::new([String::new(), String::new(), String::new()]);
/// The last cursor position in the client area (pixels) and the client size.
static CURSOR: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
static LBUTTON: AtomicBool = AtomicBool::new(false);
static CLIENT: AtomicU32 = AtomicU32::new(0);
/// The CAMetalLayer (and its owning NSView) handed to graphics, as raw pointers (touched on the main thread only).
static METAL_LAYER: OnceLock<usize> = OnceLock::new();
static METAL_VIEW: OnceLock<usize> = OnceLock::new();
/// The guest's exit code, written by the guest worker when its main returns, read by `run_main` after `Task::Quit`.
static GUEST_EXIT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The event-loop proxy, so worker threads can hand `Task`s to the main thread.
static PROXY: OnceLock<EventLoopProxy<Task>> = OnceLock::new();

/// Work handed to the main thread from workers (the front end's loop, `os::ui`, the recorder).
pub enum Task {
    /// Refresh the window title from the TITLE / FPS / STATE cells.
    Title,
    /// Apply the cursor grab / visibility for the current focus, mode and fullscreen.
    Cursor,
    /// Switch fullscreen (borderless) on or off.
    Fullscreen(bool),
    /// The guest's main returned: end the event loop, returning its exit code.
    Quit,
}

fn window() -> Option<&'static Arc<Window>> {
    WINDOW.get()
}

/// A state shown after the title: slot 0 the FPS limit, 1 recording, 2 frame generation ("" clears it).
pub fn set_state(slot: usize, text: &str) {
    STATE.lock().unwrap()[slot] = text.to_string();
    refresh_title();
}

pub fn set_fps(fps: f64) {
    *FPS.lock().unwrap() = format!("{fps:.1} FPS");
    refresh_title();
    // iOS has no title bar: the gear menu's FPS Counter row shows the same figure over the game
    #[cfg(target_os = "ios")]
    // SAFETY: a plain value; the shim updates its label on the main thread
    unsafe {
        shim::nxrs_ios_pad_set_fps(fps)
    };
}

/// iOS: the FPS counter shown or hidden, as the gear menu's row does (the control command `fpscounter`).
#[cfg(target_os = "ios")]
pub fn show_fps_counter(on: bool) {
    // SAFETY: a plain value; the shim works on the main thread
    unsafe { shim::nxrs_ios_pad_show_fps(on as i32) };
}

fn title_text() -> String {
    let mut t = TITLE.lock().unwrap().clone();
    let fps = FPS.lock().unwrap();
    if !fps.is_empty() {
        t.push_str("  |  ");
        t.push_str(&fps);
    }
    for s in STATE.lock().unwrap().iter().filter(|s| !s.is_empty()) {
        t.push_str("  |  ");
        t.push_str(s);
    }
    t
}

/// Rebuilds the title on the main thread (workers post `Task::Title`; the window's creation calls it directly).
fn refresh_title() {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Task::Title);
    } else if let Some(w) = window() {
        w.set_title(&title_text());
    }
}

fn apply_title() {
    if let Some(w) = window() {
        w.set_title(&title_text());
    }
}

fn apply_fullscreen(on: bool) {
    if FULLSCREEN.load(Ordering::Acquire) == on {
        return;
    }
    let Some(w) = window() else { return };
    w.set_fullscreen(if on {
        Some(Fullscreen::Borderless(None))
    } else {
        None
    });
    FULLSCREEN.store(on, Ordering::Release);
    crate::flog!("window: {}", if on { "fullscreen" } else { "windowed" });
    apply_cursor();
}

pub fn set_fullscreen(on: bool) {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Task::Fullscreen(on));
    } else {
        apply_fullscreen(on);
    }
}

pub fn fullscreen() -> bool {
    FULLSCREEN.load(Ordering::Acquire)
}

/// F11 (Alt+Enter has no Mac equivalent): the player's choice is kept in the ini.
fn toggle_fullscreen() {
    let on = !fullscreen();
    set_fullscreen(on);
    nxconfig::set("fullscreen", if on { "1" } else { "0" });
}

fn mouse_mode() -> bool {
    nxconfig::flag("mouse_right_stick")
}

fn minimized() -> bool {
    MINIMISED.load(Ordering::Acquire)
}

/// Grabs and hides the cursor while the mouse is the right stick and the game is in front; the cursor is hidden in
/// fullscreen too. Applied on the main thread (`Task::Cursor`): the winit window is not touched off the main thread.
pub fn mouse_capture() {
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Task::Cursor);
    } else {
        apply_cursor();
    }
}

fn apply_cursor() {
    if let Some(w) = window() {
        let active = mouse_mode()
            && !HELP_OPEN.load(Ordering::Acquire)
            && FOCUSED.load(Ordering::Acquire)
            && !minimized();
        if active {
            if w.set_cursor_grab(CursorGrabMode::Locked).is_err() {
                let _ = w.set_cursor_grab(CursorGrabMode::Confined);
            }
            w.set_cursor_visible(false);
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            w.set_cursor_visible(!fullscreen());
        }
    }
    keys::MOUSE_DX.store(0, Ordering::Relaxed);
    keys::MOUSE_DY.store(0, Ordering::Relaxed);
}

pub fn focused() -> bool {
    FOCUSED.load(Ordering::Acquire) && !HELP_OPEN.load(Ordering::Acquire)
}

/// The window's NSView, for the 3DS present's software blit (`nxrs_ds_present`); 0 until the window exists.
pub fn ns_view() -> usize {
    *METAL_VIEW.get().unwrap_or(&0)
}

/// The window's `CAMetalLayer` (what graphics presents to); 0 until the window exists.
pub fn metal_layer() -> usize {
    *METAL_LAYER.get().unwrap_or(&0)
}

/// From the front-end loop: player 1's keyboard and mouse, and the focus.
pub fn poll_input() {
    static MOUSE: Mutex<keys::Mouse> = Mutex::new(keys::Mouse::new());
    let f = focused();
    nxos::input::set_focus(f);
    // the game's focus state (oe message 15): in front 1, behind another window 2, minimised 3
    let st = if minimized() {
        3
    } else if f {
        1
    } else {
        2
    };
    nxos::services::oe::set_focus(st);
    // nothing is presented while minimised (graphics asks the front end)
    nxgfx::vk::present::set_minimised(st == 3);
    // NXRS_CONTROLLER_BACKGROUND=1: the keyboard counts out of focus too (keys posted by a test script)
    static BG: OnceLock<bool> = OnceLock::new();
    let f = f || *BG.get_or_init(|| nxos::input::env_flag("NXRS_CONTROLLER_BACKGROUND"));
    nxos::input::set_suspended(HELP_OPEN.load(Ordering::Acquire));
    let held = if f {
        keys::HELD.load(Ordering::Acquire)
    } else {
        0
    };
    let m = if mouse_mode() {
        Some(MOUSE.lock().unwrap().stick(f))
    } else {
        None
    };
    let (b, a) = keys::state(held, m);
    // iOS: the on-screen pad is player 1's buttons and sticks beside a hardware keyboard's; a stick the pad
    // deflects replaces the keys' (docs/47 P5). Controllers are the input layer's own (`input::gc_apple`)
    #[cfg(target_os = "ios")]
    let (b, a) = {
        let (mut pb, mut pa) = (0u64, [0i32; 4]);
        // SAFETY: two out-parameters of the shim's own sizes
        unsafe { shim::nxrs_ios_pad_state(&mut pb, pa.as_mut_ptr()) };
        if !f {
            pb = 0;
            pa = [0; 4];
        }
        let mut a = a;
        for i in 0..4 {
            if pa[i] != 0 {
                a[i] = pa[i];
            }
        }
        (b | (pb & 0xffff), a)
    };
    nxos::input::set_keyboard(b | crate::script_now(), a);
    home_quit();
    cheat_combo();
}

/// The cheat panel from a controller: Home + Minus pressed together (F6 on the keyboard).
fn cheat_combo() {
    static WAS: AtomicBool = AtomicBool::new(false);
    let minus = nxos::input::devices().iter().any(|d| d.2 >> 11 & 1 != 0);
    let now = minus && nxos::input::home_held();
    if now && !WAS.swap(true, Ordering::AcqRel) {
        crate::flog!("Home + Minus: the cheat panel");
        nxos::cheats::panel_open();
    } else if !now {
        WAS.store(false, Ordering::Release);
    }
}

/// Home held 2 s on a controller: "Quit the game?" over it. The ini's `home_quit=0` (or `NXOS_HOME_QUIT=0`) turns it
/// off.
fn home_quit() {
    use nxos::ui::{HomeQuit, HqPhase};
    static Q: Mutex<Option<(HomeQuit, std::time::Instant)>> = Mutex::new(None);
    if !nxconfig::flag("home_quit") || std::env::var("NXOS_HOME_QUIT").as_deref() == Ok("0") {
        return;
    }
    let mut g = Q.lock().unwrap();
    let (q, t0) = g.get_or_insert_with(|| (HomeQuit::default(), std::time::Instant::now()));
    let before = q.phase;
    let (pa, pb) = nxos::ui::pads_ab();
    let (confirm, cancel) = if before == HqPhase::Prompt {
        nxos::ui::keys()
    } else {
        (false, false)
    };
    let now = q.step(
        t0.elapsed().as_secs_f64(),
        nxos::input::home_held(),
        pa,
        pb,
        confirm,
        cancel,
    );
    if now == before {
        return;
    }
    match now {
        HqPhase::Prompt => {
            crate::flog!("Home held: the quit prompt");
            nxos::input::set_prompt(true);
            let (title, hint) = nxos::ui_text::texts(nxos::ui_text::Prompt::HomeQuit, 0, 0);
            nxos::ui::show(&title, &hint);
        }
        HqPhase::Quit => {
            nxos::ui::hide();
            crate::flog!("Home: quit from the prompt");
            std::thread::spawn(|| crate::quit("Home"));
        }
        HqPhase::Settle => nxos::ui::hide(),
        HqPhase::Idle if before == HqPhase::Settle => nxos::input::set_prompt(false),
        _ => {}
    }
}

fn fps_limit_toggle() {
    let now = nxconfig::fps_limit_hz();
    let v = if now == 0 { "1" } else { "0" };
    nxconfig::set("fps_limit", v);
    let text = if v == "0" {
        "FPS limit: unlimited".to_string()
    } else {
        format!("FPS limit: {}", nxconfig::fps_limit_hz())
    };
    crate::flog!("F4: {text}");
    set_state(0, &text);
}

pub fn diag_dump() {
    crate::flog!(
        "F5: diagnostic dump (presents {}, the os gaps so far below)",
        nxos::nvn::presents()
    );
    nxos::log::report_gaps("F5");
    let dir = crate::game().exe_dir.join("captures");
    let _ = std::fs::create_dir_all(&dir);
    let mut s = format!("presents {}\n", nxos::nvn::presents());
    for (k, w, n) in nxos::log::gaps() {
        s.push_str(&format!("{k:?}\t{w}\t{n}\n"));
    }
    s.push_str(&nxconfig::ctl::run("pads"));
    // every guest thread: what it waits for, the host function it is in, its guest frames (F5)
    let threads = nxrt::kernel::try_get()
        .map(|_| nxrt::kernel::dump_threads())
        .unwrap_or_default();
    crate::flog!("F5: guest threads\n{threads}");
    s.push_str("\n# guest threads\n");
    s.push_str(&threads);
    let _ = std::fs::write(dir.join("threads.txt"), s);
}

/// The Windows virtual-key code of a key by position (letters and digits as their ASCII capitals, as Win32 does):
/// what `keys::keymap` and the hotkeys read.
pub fn vk_of(k: KeyCode) -> u32 {
    use KeyCode as K;
    const LETTERS: [KeyCode; 26] = [
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
    ];
    if let Some(i) = LETTERS.iter().position(|&l| l == k) {
        return b'A' as u32 + i as u32;
    }
    const DIGITS: [KeyCode; 10] = [
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
    ];
    if let Some(i) = DIGITS.iter().position(|&d| d == k) {
        return b'0' as u32 + i as u32;
    }
    const FKEYS: [KeyCode; 12] = [
        K::F1,
        K::F2,
        K::F3,
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
    ];
    if let Some(i) = FKEYS.iter().position(|&f| f == k) {
        return 0x70 + i as u32;
    }
    match k {
        K::Space => 0x20,
        K::Enter | K::NumpadEnter => 0x0D,
        K::Backspace => 0x08,
        K::Tab => 0x09,
        K::Escape => 0x1B,
        K::ArrowLeft => 0x25,
        K::ArrowUp => 0x26,
        K::ArrowRight => 0x27,
        K::ArrowDown => 0x28,
        K::ShiftLeft | K::ShiftRight => 0x10,
        K::ControlLeft | K::ControlRight => 0x11,
        K::AltLeft | K::AltRight => 0x12,
        _ => 0,
    }
}

const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_F1: u32 = 0x70;
const VK_F3: u32 = 0x72;
const VK_F4: u32 = 0x73;
const VK_F5: u32 = 0x74;
const VK_F6: u32 = 0x75;
const VK_F7: u32 = 0x76;
const VK_F8: u32 = 0x77;
const VK_F9: u32 = 0x78;
const VK_F11: u32 = 0x7A;

/// Shift is held (Shift+F9 steps the 3DS layout back)
static SHIFT: AtomicBool = AtomicBool::new(false);

/// The 3DS layout changed: one window here (the present loop reads the layout each frame), so nothing to open or
/// close.
pub fn screens_changed() {}

/// A key from the window: the hotkeys on their press (never on auto-repeat), the rest into player 1's keyboard.
fn key(vk: u32, down: bool, repeat: bool, alt: bool) {
    if vk == 0 {
        return;
    }
    if down && alt && vk == VK_RETURN {
        if !repeat {
            toggle_fullscreen();
        }
        return;
    }
    let hot = (vk == VK_F9 && crate::ds::screens::enabled())
        || [
            VK_ESCAPE, VK_F1, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F11,
        ]
        .contains(&vk);
    if hot && down {
        if repeat {
            return;
        }
        match vk {
            VK_ESCAPE => {
                let fg = FOCUSED.load(Ordering::Acquire);
                if std::env::var("NXRS_ESC_QUIT").is_ok_and(|v| v.trim() == "0") {
                    crate::flog!("Esc ignored (NXRS_ESC_QUIT=0; window in the foreground: {fg})");
                } else {
                    crate::flog!("Esc: quit (window in the foreground: {fg})");
                    std::thread::spawn(|| crate::quit("Esc"));
                }
            }
            VK_F11 => toggle_fullscreen(),
            VK_F1 => crate::help::show(),
            VK_F3 => {
                std::thread::spawn(crate::capture::screenshot);
            }
            VK_F4 => fps_limit_toggle(),
            VK_F5 => diag_dump(),
            VK_F6 => nxos::cheats::panel_open(),
            VK_F7 => crate::rec::toggle(),
            VK_F8 => crate::capture::full_res(),
            VK_F9 => {
                let back = SHIFT.load(Ordering::Acquire);
                crate::ds::screens::cycle(
                    if back { -1 } else { 1 },
                    if back { "Shift+F9" } else { "F9" },
                );
            }
            _ => {}
        }
        return;
    }
    if hot {
        return;
    }
    if down {
        keys::HELD.fetch_or(keys::keymap(vk), Ordering::AcqRel);
    } else {
        keys::HELD.fetch_and(!keys::keymap(vk), Ordering::AcqRel);
    }
}

/// The mouse's left button as the touch screen (not while the mouse is the right stick).
fn touch(down: bool) {
    let (x, y) = *CURSOR.lock().unwrap();
    let c = CLIENT.load(Ordering::Relaxed);
    let (cw, ch) = ((c >> 16).max(1) as f64, (c & 0xffff).max(1) as f64);
    let sx = (x.max(0.0) * 1280.0 / cw) as u32;
    let sy = (y.max(0.0) * 720.0 / ch) as u32;
    nxos::input::set_touch(down, sx.min(1279), sy.min(719));
}

struct App {
    ready: Option<std::sync::mpsc::SyncSender<()>>,
    mods: ModifiersState,
}

impl App {
    fn make_window(&mut self, el: &ActiveEventLoop) {
        crate::flog!("window: make_window");
        if window().is_some() {
            return;
        }
        // the client area: the largest 16:9 that fits three quarters of the primary monitor
        let mon = el
            .primary_monitor()
            .or_else(|| el.available_monitors().next());
        let (mw, mh) = mon
            .as_ref()
            .map(|m| (m.size().width as i32, m.size().height as i32))
            .unwrap_or((1920, 1080));
        nxos::services::vi::HOST_SCREEN
            .store((mw as u64) << 32 | mh as u32 as u64, Ordering::Release);
        let (aw, ah) = (mw * 3 / 4, mh * 3 / 4);
        let (cw, ch) = if aw * 9 > ah * 16 {
            (ah * 16 / 9, ah)
        } else {
            (aw, aw * 9 / 16)
        };
        let no_activate = std::env::var("NXRS_NO_ACTIVATE").is_ok_and(|v| v.trim() == "1");
        let attrs = Window::default_attributes()
            .with_title(title_text())
            .with_inner_size(winit::dpi::PhysicalSize::new(
                cw.max(640) as u32,
                ch.max(360) as u32,
            ))
            .with_active(!no_activate);
        let w = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                crate::flog!("[RED] window: it could not be created ({e})");
                if let Some(tx) = self.ready.take() {
                    let _ = tx.send(());
                }
                el.exit();
                return;
            }
        };
        let _ = WINDOW.set(w.clone());
        if no_activate {
            crate::flog!("window: shown without taking the focus (NXRS_NO_ACTIVATE=1)");
        }
        // the Metal surface: the CAMetalLayer on the winit view, handed to graphics as the window
        use raw_window_handle::HasWindowHandle;
        // AppKit: winit's NSView. UIKit (iOS, docs/47 P5): winit's UIView, a plain view, so the shim puts a
        // CAMetalLayer-backed view inside it (adapter/ios_view.m)
        let view = match w.window_handle().ok().map(|h| h.as_raw()) {
            Some(raw_window_handle::RawWindowHandle::AppKit(h)) => Ok(h.ns_view.as_ptr()),
            Some(raw_window_handle::RawWindowHandle::UiKit(h)) => Ok(h.ui_view.as_ptr()),
            other => Err(other),
        };
        match view {
            Ok(view) => {
                attach_view(view);
            }
            Err(other) => {
                crate::flog!("[RED] window: unexpected handle ({other:?})");
            }
        }
        if nxconfig::flag("fullscreen") {
            apply_fullscreen(true);
        }
        let sz = w.inner_size();
        CLIENT.store(
            sz.width.min(0xffff) << 16 | sz.height.min(0xffff),
            Ordering::Relaxed,
        );
        crate::flog!(
            "window: {}x{} client ({})",
            sz.width,
            sz.height,
            if fullscreen() {
                "fullscreen"
            } else {
                "windowed"
            }
        );
        crate::lsfg::launch_app();
        apply_cursor();
        if let Some(tx) = self.ready.take() {
            let _ = tx.send(());
        }
    }
}

/// The second half of a window's making, shared by winit's window and the hosted start's view: the Metal layer
/// on `view` handed to graphics, and on iOS the on-screen pad, the controllers' count, the audio session and the
/// app's notices. Main thread. False when the view got no layer.
fn attach_view(view: *mut c_void) -> bool {
    // SAFETY: a live NSView / UIView, on the main thread
    let layer = unsafe { shim::nxrs_metal_layer_for_view(view) };
    if layer.is_null() {
        crate::flog!("[RED] window: no CAMetalLayer");
        return false;
    }
    let _ = METAL_VIEW.set(view as usize);
    let _ = METAL_LAYER.set(layer as usize);
    nxgfx::set_window(layer as isize, 0);
    // iOS: the on-screen pad above the picture, and the controllers
    #[cfg(target_os = "ios")]
    {
        let (mut b, mut a) = (0u64, [0i32; 4]);
        // SAFETY: the view, on the main thread; two out-parameters of the shim's sizes
        // a 3DS title has none of the rate machinery: no Frame Rate rows in its menu
        let switch = !crate::NO_SWITCH_GRAPHICS.load(Ordering::Acquire);
        let pads = unsafe {
            shim::nxrs_ios_pad_install(
                view,
                switch.then_some(crate::menu_macos::items as _),
                switch.then_some(crate::menu_macos::pick as _),
                Some(ios_menu_quit),
            );
            shim::nxrs_ios_pad_state(&mut b, a.as_mut_ptr())
        };
        // the audio session before the game's sound opens its output; the background, the
        // thermal state and audio interruptions from here on
        // SAFETY: plain functions that live as long as the process, on the main thread
        let session = unsafe {
            shim::nxrs_ios_app_install(ios_app::background, ios_app::thermal, ios_app::audio)
        };
        if session == 0 {
            crate::flog!(
                "[RED] audio session: not set up; the sound uses the system's default session"
            );
        }
        crate::flog!(
            "controls: the on-screen pad is {}; {pads} controller(s) connected",
            if pads > 0 {
                "hidden (a controller is connected)"
            } else {
                "shown"
            }
        );
    }
    true
}

/// iOS, the hosted start (docs/48 §3.3): the window is a view the host made. What winit's window gave comes
/// from a view of the engine's own inside it (touches, the size at each layout) and from the application's
/// active / inactive notices; nothing of winit runs (its event loop refuses a process whose application already
/// runs). Main thread; false when the view could not be given a picture.
#[cfg(target_os = "ios")]
pub fn hosted_window(host_view: *mut c_void, title: &str) -> bool {
    extern "C" fn on_touch(down: i32, x: f64, y: f64) {
        *CURSOR.lock().unwrap() = (x, y);
        touch(down != 0);
    }
    extern "C" fn on_layout(w: f64, h: f64) {
        let (w, h) = (w as u32, h as u32);
        MINIMISED.store(w == 0 || h == 0, Ordering::Release);
        CLIENT.store(w.min(0xffff) << 16 | h.min(0xffff), Ordering::Relaxed);
        if let (Some(view), Some(layer)) = (METAL_VIEW.get(), METAL_LAYER.get()) {
            // SAFETY: the engine's own view and its layer, on the main thread (UIKit's layout)
            unsafe { shim::nxrs_metal_layer_resize(*view as *mut c_void, *layer as *mut c_void) };
            nxgfx::vk::present::window_resized();
        }
    }
    extern "C" fn on_active(on: i32) {
        ios_app::active(on != 0);
    }
    crate::flog!("window: hosted, in the host's view (no event loop of the engine's)");
    *TITLE.lock().unwrap() = format!("{title} - nxrs");
    // [0..2] the view in pixels, [2..4] its screen in pixels
    let mut size = [0f64; 4];
    // SAFETY: the host's UIView, on the main thread; callbacks that live as long as the process
    let view =
        unsafe { shim::nxrs_ios_host_view(host_view, on_touch, on_layout, size.as_mut_ptr()) };
    if view.is_null() {
        crate::flog!("[RED] window: the host gave no view");
        return false;
    }
    nxos::services::vi::HOST_SCREEN.store(
        (size[2] as u64) << 32 | size[3] as u32 as u64,
        Ordering::Release,
    );
    CLIENT.store(
        (size[0] as u32).min(0xffff) << 16 | (size[1] as u32).min(0xffff),
        Ordering::Relaxed,
    );
    if !attach_view(view) {
        return false;
    }
    // SAFETY: a function that lives as long as the process, on the main thread
    let active = unsafe { shim::nxrs_ios_app_active_install(on_active) } != 0;
    ios_app::active(active);
    crate::flog!(
        "window: {}x{} client (hosted; the screen {}x{}; the app is {})",
        size[0] as u32,
        size[1] as u32,
        size[2] as u32,
        size[3] as u32,
        if active { "active" } else { "not active" }
    );
    true
}

/// What follows from the app's being active or not (winit's `resumed` / `suspended`; the hosted start's
/// notices): whether the game has the focus, and whether its held keys are dropped.
#[cfg(any(target_os = "ios", test))]
fn active_change(active: bool) -> (bool, bool) {
    (active, !active)
}

/// iOS: Quit in the pad's menu (main thread): the game ends as the control command `quit` ends it, from a thread
/// of its own (the exit waits for a screenshot's writer and the caches, and never returns).
#[cfg(target_os = "ios")]
extern "C" fn ios_menu_quit() {
    std::thread::spawn(|| crate::quit("Quit in the on-screen pad's menu"));
}

/// What the log says of a thermal state (`NSProcessInfo.thermalState`: 0 nominal, 1 fair, 2 serious, 3 critical).
#[cfg(any(target_os = "ios", test))]
fn thermal_line(state: i32) -> String {
    match state {
        0 => "thermal state: nominal".into(),
        1 => "thermal state: fair".into(),
        2 => "thermal state: serious (the system is lowering the device's speed; frame rates below this point are the heat's)".into(),
        3 => "[RED] thermal state: critical (the system may dim the screen and stop the app)".into(),
        n => format!("thermal state: {n} (not a state this build knows)"),
    }
}

/// Whether the game is held: while the app is not active (the app switcher, the control centre, a system alert)
/// or in the background. Held, the game stops at its next present, its clock stands still and its sound is silent
/// (`nxos::clock::set_hold`, the web build's pause): it goes on where it stopped, and nothing is drawn in the
/// background, where iOS ends an app that uses the GPU.
#[cfg(any(target_os = "ios", test))]
fn hold_wanted(inactive: bool, background: bool) -> bool {
    inactive || background
}

/// iOS: the app's state from `adapter/ios_app.m` and winit, and the hold that follows from it.
#[cfg(target_os = "ios")]
mod ios_app {
    use std::sync::atomic::{AtomicBool, Ordering};

    pub static INACTIVE: AtomicBool = AtomicBool::new(false);
    static BACKGROUND: AtomicBool = AtomicBool::new(false);
    static HELD: AtomicBool = AtomicBool::new(false);

    /// The hold brought in line with the two states; `why` for the log.
    pub fn apply(why: &str) {
        let on = super::hold_wanted(
            INACTIVE.load(Ordering::Acquire),
            BACKGROUND.load(Ordering::Acquire),
        );
        if HELD.swap(on, Ordering::AcqRel) != on {
            nxos::clock::set_hold(on);
            nxgfx::nvn::window::set_held(on);
            crate::flog!(
                "app: {why}: the game {}",
                if on {
                    "is held (its clock stands, it stops at its next present, its sound is silent)"
                } else {
                    "runs again"
                }
            );
        }
    }

    /// The app became active or stopped being so (the hosted start's notices; winit's path sets the same cells
    /// in `resumed` / `suspended`): the focus, the held keys, the hold.
    pub fn active(on: bool) {
        let (focus, drop_keys) = super::active_change(on);
        super::FOCUSED.store(focus, Ordering::Release);
        if drop_keys {
            crate::keys::HELD.store(0, Ordering::Release);
        }
        INACTIVE.store(!on, Ordering::Release);
        apply(if on {
            "active again"
        } else {
            "no longer active"
        });
    }

    pub extern "C" fn background(on: i32) {
        BACKGROUND.store(on != 0, Ordering::Release);
        crate::flog!(
            "app: {}",
            if on != 0 {
                "in the background (the system suspends it shortly)"
            } else {
                "coming to the foreground"
            }
        );
        apply(if on != 0 {
            "in the background"
        } else {
            "coming to the foreground"
        });
    }

    pub extern "C" fn thermal(state: i32) {
        crate::flog!("{}", super::thermal_line(state));
    }

    pub extern "C" fn audio(on: i32) {
        if on == 0 {
            crate::flog!("audio session: interrupted by the system (a call, an alarm)");
        } else {
            crate::flog!("audio session: active again; the output is opened again");
            nxos::media::sink::reopen_output();
        }
    }
}

impl ApplicationHandler<Task> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        crate::flog!("window: resumed");
        self.make_window(el);
        // iOS: the app is in front again (`suspended` took the focus away; UIKit sends no other word of it), and
        // the game it held runs
        #[cfg(target_os = "ios")]
        {
            FOCUSED.store(true, Ordering::Release);
            ios_app::INACTIVE.store(false, Ordering::Release);
            ios_app::apply("active again");
        }
        // the Frame Rate menu, for a Switch title (the application has finished launching: winit's own menu is in
        // place). A 3DS title has none of the rate machinery, and a menu that does nothing is not shown
        // (the menu bar is macOS's; iOS's settings surface is the pad's menu, docs/47 P5)
        #[cfg(target_os = "macos")]
        if !crate::NO_SWITCH_GRAPHICS.load(Ordering::Acquire) {
            crate::menu_macos::install();
        }
    }

    /// iOS: the app left the foreground (winit: `applicationWillResignActive`); `resumed` is its return.
    fn suspended(&mut self, _el: &ActiveEventLoop) {
        crate::flog!("window: suspended");
        FOCUSED.store(false, Ordering::Release);
        keys::HELD.store(0, Ordering::Release);
        #[cfg(target_os = "ios")]
        {
            ios_app::INACTIVE.store(true, Ordering::Release);
            ios_app::apply("no longer active");
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, task: Task) {
        match task {
            Task::Title => apply_title(),
            Task::Cursor => apply_cursor(),
            Task::Fullscreen(on) => apply_fullscreen(on),
            // UIKit's run loop never returns (winit's `run_app` is `UIApplicationMain`): the process ends here
            #[cfg(target_os = "ios")]
            Task::Quit => {
                let _ = el;
                crate::flog!("window: the guest ended; the app exits");
                std::process::exit(GUEST_EXIT.load(Ordering::Acquire));
            }
            #[cfg(not(target_os = "ios"))]
            Task::Quit => el.exit(),
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                if std::env::var("NXRS_CLOSE_QUIT").is_ok_and(|v| v.trim() == "0") {
                    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
                    let mut last = LAST.lock().unwrap();
                    if !last.is_some_and(|t| t.elapsed().as_secs_f64() < 10.0) {
                        *last = Some(std::time::Instant::now());
                        crate::flog!("window: close ignored (NXRS_CLOSE_QUIT=0); a second close within 10 s quits");
                        return;
                    }
                }
                crate::flog!("window: closed by the user or the system");
                std::thread::spawn(|| crate::quit("the window was closed"));
            }
            WindowEvent::Focused(f) => {
                FOCUSED.store(f, Ordering::Release);
                if !f {
                    keys::HELD.store(0, Ordering::Release);
                }
                apply_cursor();
            }
            WindowEvent::Moved(_) | WindowEvent::Occluded(_) => apply_cursor(),
            WindowEvent::Resized(sz) => {
                let (w, h) = (sz.width as u32, sz.height as u32);
                MINIMISED.store(w == 0 || h == 0, Ordering::Release);
                CLIENT.store(
                    sz.width.min(0xffff) << 16 | sz.height.min(0xffff),
                    Ordering::Relaxed,
                );
                if let (Some(view), Some(layer)) = (METAL_VIEW.get(), METAL_LAYER.get()) {
                    unsafe {
                        shim::nxrs_metal_layer_resize(*view as *mut c_void, *layer as *mut c_void)
                    };
                }
                apply_cursor();
                nxgfx::vk::present::window_resized();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                SHIFT.store(self.mods.shift_key(), Ordering::Release);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(k) = event.physical_key {
                    key(
                        vk_of(k),
                        event.state == ElementState::Pressed,
                        event.repeat,
                        self.mods.alt_key(),
                    );
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                *CURSOR.lock().unwrap() = (position.x, position.y);
                if LBUTTON.load(Ordering::Relaxed) && !mouse_mode() {
                    touch(true);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if !mouse_mode() => {
                let down = state == ElementState::Pressed;
                LBUTTON.store(down, Ordering::Relaxed);
                touch(down);
            }
            // a finger on the view (iOS): the game's touch screen, one point, as the mouse's left button is
            WindowEvent::Touch(t) => {
                *CURSOR.lock().unwrap() = (t.location.x, t.location.y);
                touch(matches!(
                    t.phase,
                    winit::event::TouchPhase::Started | winit::event::TouchPhase::Moved
                ));
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, ev: DeviceEvent) {
        // raw mouse motion: the right stick while the mouse is it
        if let DeviceEvent::MouseMotion { delta } = ev {
            if mouse_mode() && focused() {
                keys::MOUSE_DX.fetch_add(delta.0 as i32, Ordering::Relaxed);
                keys::MOUSE_DY.fetch_add(delta.1 as i32, Ordering::Relaxed);
            }
        }
    }
}

/// Runs the AppKit event loop on the calling thread (the process's main thread). `ready` fires once the window exists
/// and has been handed to graphics. Returns the guest's exit code after `Task::Quit` (the guest main posts it when it
/// returns). Never returns before the event loop ends.
pub fn run_main(title: String, ready: std::sync::mpsc::SyncSender<()>) -> i32 {
    crate::flog!("window: run_main entered");
    debug_assert!(
        unsafe { libc::pthread_main_np() } == 1,
        "the AppKit event loop must run on the process's main thread"
    );
    *TITLE.lock().unwrap() = format!("{title} - nxrs");
    let el = match EventLoop::<Task>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            crate::flog!("[RED] window: no AppKit event loop ({e})");
            let _ = ready.send(());
            return 1;
        }
    };
    // SAFETY: the shim only adds a delegate method (idempotent, the ObjC runtime's own locking)
    #[cfg(target_os = "macos")]
    unsafe {
        shim::nxrs_secure_restorable_state()
    };
    // the proxy workers post through; stored before the loop so `post`/`quit_with` never see an unset cell
    let _ = PROXY.set(el.create_proxy());
    let mut app = App {
        ready: Some(ready),
        mods: ModifiersState::empty(),
    };
    if let Err(e) = el.run_app(&mut app) {
        crate::flog!("[RED] window: the event loop failed ({e})");
    }
    crate::flog!("window: the event loop ended");
    GUEST_EXIT.load(Ordering::Acquire)
}

/// Posts the guest's exit code and asks the main thread to end the event loop (called by the entry's guest worker).
pub fn quit_with(code: i32) {
    GUEST_EXIT.store(code, Ordering::Release);
    if let Some(p) = PROXY.get() {
        let _ = p.send_event(Task::Quit);
    }
    // hosted: no event loop of the engine's to end; the game's end is reported to the host
    #[cfg(target_os = "ios")]
    if crate::hosted::active() {
        crate::hosted::ended(code, "the game's main returned");
    }
}

#[cfg(test)]
mod tests {
    /// iOS: the game is held whenever the app is not the active one in front, and runs only when it is both.
    #[test]
    fn the_game_is_held_unless_the_app_is_active_and_in_front() {
        assert!(!super::hold_wanted(false, false));
        assert!(
            super::hold_wanted(true, false),
            "the app switcher, the control centre"
        );
        assert!(super::hold_wanted(false, true));
        assert!(super::hold_wanted(true, true), "the home screen: both");
    }

    /// iOS: each thermal state has its own line; only the critical one is red.
    #[test]
    fn thermal_states_are_named_and_only_critical_is_red() {
        let lines: Vec<String> = (0..4).map(super::thermal_line).collect();
        for (l, name) in lines.iter().zip(["nominal", "fair", "serious", "critical"]) {
            assert!(l.contains(name), "{l}");
        }
        assert_eq!(lines.iter().filter(|l| l.starts_with("[RED]")).count(), 1);
        assert!(lines[3].starts_with("[RED]"));
        assert!(super::thermal_line(9).contains('9'));
    }

    /// The hosted start's active / inactive notices: active gives the focus and keeps the keys; inactive takes
    /// the focus and drops them; and the hold follows the same rule as under winit.
    #[test]
    fn the_hosted_notices_move_the_focus_the_keys_and_the_hold() {
        assert_eq!(super::active_change(true), (true, false));
        assert_eq!(super::active_change(false), (false, true));
        for (active, background) in [(true, false), (false, false), (false, true), (true, true)] {
            let (focus, _) = super::active_change(active);
            assert_eq!(
                super::hold_wanted(!focus, background),
                !active || background
            );
        }
    }

    #[test]
    fn keys_by_position_are_virtual_key_codes() {
        use winit::keyboard::KeyCode as K;
        assert_eq!(super::vk_of(K::KeyX), 0x58);
        assert_eq!(super::vk_of(K::Digit3), 0x33);
        assert_eq!(super::vk_of(K::F11), 0x7A);
        assert_eq!(super::vk_of(K::ArrowDown), 0x28);
        assert_eq!(crate::keys::keymap(super::vk_of(K::KeyZ)), 1 << 1);
    }
}
