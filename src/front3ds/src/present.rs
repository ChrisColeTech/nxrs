//! The 3DS present: every few milliseconds player 1's pad goes to the HID service, and when the
//! title swapped a screen buffer both LCDs are read back from guest memory, counted as a present
//! (`nxos::nvn::note_external_present`: the front end's FPS, `status`, the metrics rows), given a
//! frames-CSV row, composed in the `front::ds` layout and blitted with GDI into the front end's
//! window. The title's rendering stays on its `NXGFX_GPU` device; the window's GPU gets no device.

use crate::{pad, Running};
use nxfront::ds::layout::{self, Arrangement, Surface};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// how often the loop looks for a swap and reads the pad
const POLL: Duration = Duration::from_millis(4);
/// a frame is drawn again this often without a swap (a resized window, a title that stopped)
const REDRAW: Duration = Duration::from_millis(100);

/// the arrangement of the fault captures and `fullres`: stacked whatever the player's layout, so
/// the harness's route references do not change with it (docs/36 R15)
pub const CAPTURE: Arrangement = Arrangement::Stacked;

/// the window a surface is presented into (null when it is not open)
#[cfg(windows)]
fn surface_hwnd(s: Surface) -> windows_sys::Win32::Foundation::HWND {
    match s {
        Surface::Main => nxfront::window::hwnd(),
        Surface::Screen => nxfront::screen_window::hwnd(),
    }
}

/// The adapter's 3DS present: the RGBA canvas composited onto the window's layer (software present,
/// the GDI blit's macOS equivalent). Only the main window exists here.
#[cfg(target_os = "macos")]
mod shim {
    unsafe extern "C" {
        pub fn nxrs_ds_present(view: *mut core::ffi::c_void, rgba: *const u8, w: u32, h: u32);
    }
}

/// a touch the control pipe holds until the given time
pub static PIPE_TOUCH: Mutex<Option<((u16, u16), Instant)>> = Mutex::new(None);

/// `NXGFX_FAULT_SHOTS=<folder>` (the harness's `--faults`): the anomaly a capture is owed for, set
/// by the feed; the next present writes it (the Switch graphics' variable and line shape)
pub static FAULT_REQUEST: Mutex<Option<String>> = Mutex::new(None);
/// the harness's `shot` command's path: the next present writes the composited canvas there (docs/43 R19)
pub static SHOT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// at most this many fault captures a run (a steady anomaly must not fill the disk)
const FAULT_CAPTURES: u32 = 40;

/// a frame whose sampled pixels are all near white or all near black: 1 white, 2 black, 0 neither
pub fn flash_kind(rgba: &[u8]) -> u8 {
    let (mut white, mut black, mut n) = (0u32, 0u32, 0u32);
    for px in rgba.chunks_exact(4).step_by(17) {
        n += 1;
        let (lo, hi) = (px[..3].iter().min().copied().unwrap_or(0), px[..3].iter().max().copied().unwrap_or(0));
        white += (lo >= 240) as u32;
        black += (hi <= 12) as u32;
    }
    match n {
        0 => 0,
        _ if white * 100 >= n * 98 => 1,
        _ if black * 100 >= n * 98 => 2,
        _ => 0,
    }
}

/// the fault capture state of the present loop
struct Faults {
    dir: Option<std::path::PathBuf>,
    taken: u32,
    previous: Option<Vec<u8>>,
    previous_flash: u8,
}

impl Faults {
    fn new() -> Faults {
        let dir = std::env::var_os("NXGFX_FAULT_SHOTS").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        if let Some(d) = &dir {
            nxfront::flog!("3ds fault captures to {} (NXGFX_FAULT_SHOTS)", d.display());
        }
        Faults { dir, taken: 0, previous: None, previous_flash: 0 }
    }

    /// after each present: a capture when the feed asked for one or the frame flashed white/black
    fn present(&mut self, present: u64, canvas: &[u8], w: u32, h: u32) {
        let Some(dir) = self.dir.clone() else { return };
        let flash = flash_kind(canvas);
        let flashed = (flash != 0 && self.previous_flash == 0)
            .then(|| format!("a {} frame", if flash == 1 { "white" } else { "black" }));
        let asked = FAULT_REQUEST.lock().unwrap().take();
        if let Some(why) = asked.or(flashed).filter(|_| self.taken < FAULT_CAPTURES) {
            self.taken += 1;
            let file = dir.join(format!("fault-{:02}-p{present}.png", self.taken));
            let before = dir.join(format!("fault-{:02}-p{}-before.png", self.taken, present.saturating_sub(1)));
            let _ = crate::ctl::write_png(&file, w, h, canvas);
            if let Some(prev) = &self.previous {
                let _ = crate::ctl::write_png(&before, w, h, prev);
            }
            nxfront::flog!("3ds fault capture {}: {why} at present {present}: {} ({w}x{h})", self.taken, file.display());
        }
        self.previous = Some(canvas.to_vec());
        self.previous_flash = flash;
    }
}

pub fn start(running: &'static Running) {
    let _ = std::thread::Builder::new().name("3ds present".into()).spawn(move || run(running));
}

fn run(running: &'static Running) {
    let t0 = Instant::now();
    let (mut last_swaps, mut last_draw, mut last_present) = (0u64, Instant::now(), None::<Instant>);
    let mut faults = Faults::new();
    while !nxfront::quitting() && !running.process.stopped() {
        input(running);
        let [top, bottom] = running.gpu.screens();
        // the top screen's swaps are the title's frames (the bottom's when it shows only that one)
        let swaps = if top.updates > 0 { top.updates } else { bottom.updates };
        let swapped = swaps != last_swaps;
        if swapped || last_draw.elapsed() >= REDRAW {
            let [top, bottom] = running.screens();
            if swapped {
                last_swaps = swaps;
                let n = nxos::nvn::note_external_present();
                frame_row(n, t0, last_present.map(|t| t.elapsed()));
                last_present = Some(Instant::now());
                // the harness's `shot` (play.py's sheets, the ctl): the composited canvas as a PNG (docs/43 R19)
                if let Some(path) = SHOT.lock().unwrap().take() {
                    let (w, h) = CAPTURE.canvas();
                    match crate::ctl::write_png(&path, w, h, &layout::compose(CAPTURE, top.as_deref(), bottom.as_deref(), w, h)) {
                        Ok(()) => nxfront::flog!("3ds screenshot: {} ({w}x{h})", path.display()),
                        Err(e) => nxfront::flog!("[RED] 3ds screenshot {}: {e}", path.display()),
                    }
                }
                if faults.dir.is_some() {
                    let (w, h) = CAPTURE.canvas();
                    faults.present(n, &layout::compose(CAPTURE, top.as_deref(), bottom.as_deref(), w, h), w, h);
                }
            }
            // each surface of the layout gets its composition of the same frame, in this one pass
            for (surface, arrangement) in layout::windows(nxfront::ds::screens::current()) {
                let (w, h) = arrangement.canvas();
                let canvas = layout::compose(arrangement, top.as_deref(), bottom.as_deref(), w, h);
                blit(surface, &canvas, w, h);
            }
            last_draw = Instant::now();
        }
        std::thread::sleep(POLL);
    }
}

/// metrics: one frames-CSV row a present (its number, seconds since the title started, the time
/// since the last present)
fn frame_row(n: u64, t0: Instant, since: Option<Duration>) {
    if !nxconfig::metrics::enabled() {
        return;
    }
    if n == 1 {
        nxconfig::metrics::frame("#present,seconds,frame_ms".to_owned());
    }
    let ms = since.map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    nxconfig::metrics::frame(format!("{n},{:.4},{ms:.3}", t0.elapsed().as_secs_f64()));
}

/// player 1 (keyboard, pads, `press`, the replay) and the touch (the pipe's, else the mouse's
/// left button on the bottom screen) into the HID service's pad state
fn input(running: &Running) {
    let (buttons, axes) = nxos::input::peek_player1();
    let (buttons, cx, cy) = pad::to_3ds(buttons, axes);
    let pipe = {
        let mut held = PIPE_TOUCH.lock().unwrap();
        match *held {
            Some((at, until)) if Instant::now() < until => Some(at),
            Some(_) => {
                *held = None;
                None
            }
            None => None,
        }
    };
    let mouse = mouse_touch();
    touch_log(mouse);
    let touch = pipe.or(mouse.map(|(at, _)| at));
    let mut script = running.host.input.lock().unwrap();
    let now = &mut script.now;
    if (now.buttons, now.cx, now.cy, now.touch) != (buttons, cx, cy, touch) {
        now.buttons = buttons;
        now.cx = cx;
        now.cy = cy;
        now.touch = touch;
    }
}

/// one log line when a mouse touch starts, naming the window it came from (the split screen
/// window's touches are the ones W6b shows reaching the HID pad state)
fn touch_log(mouse: Option<((u16, u16), Surface)>) {
    static DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let down = mouse.is_some();
    if DOWN.swap(down, std::sync::atomic::Ordering::AcqRel) != down {
        if let Some(((x, y), surface)) = mouse {
            let from = if surface == Surface::Screen { "the screen window" } else { "the game window" };
            nxfront::flog!("3ds touch: down at {x},{y} from {from}");
        }
    }
}

/// the left button held over a game window's bottom screen: the touch and the window it is in.
/// Whichever game window is under the cursor counts, so the click that brings the screen window to
/// the front is a touch too.
#[cfg(windows)]
fn mouse_touch() -> Option<((u16, u16), Surface)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, WindowFromPoint};
    if !nxfront::window::focused() {
        return None;
    }
    // SAFETY: plain Win32 queries on the front end's own windows
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000 == 0 {
            return None;
        }
        let mut cursor = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut cursor) == 0 {
            return None;
        }
        let under = WindowFromPoint(cursor);
        for (surface, arrangement) in layout::windows(nxfront::ds::screens::current()) {
            let hwnd = surface_hwnd(surface);
            if hwnd.is_null() || hwnd != under {
                continue;
            }
            let mut p = cursor;
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if ScreenToClient(hwnd, &mut p) == 0 || GetClientRect(hwnd, &mut r) == 0 {
                return None;
            }
            return pad::touch_at(arrangement, r.right.max(1) as u32, r.bottom.max(1) as u32, p.x, p.y)
                .map(|at| (at, surface));
        }
        None
    }
}

#[cfg(not(windows))]
fn mouse_touch() -> Option<((u16, u16), Surface)> {
    None
}

/// the canvas (`w` x `h` RGBA), scaled to fit the surface's client area and centred, black around it
#[cfg(windows)]
fn blit(surface: Surface, canvas: &[u8], w: u32, h: u32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let hwnd = surface_hwnd(surface);
    if hwnd.is_null() {
        return;
    }
    let mut bgra = canvas.to_vec();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    // SAFETY: the front end's window, a DC released below, a w x h 32-bit top-down image that
    // outlives the call
    unsafe {
        let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetClientRect(hwnd, &mut client);
        let (cw, ch) = (client.right.max(1), client.bottom.max(1));
        let scale = (cw as f32 / w as f32).min(ch as f32 / h as f32);
        let (dw, dh) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
        let (dx, dy) = ((cw - dw) / 2, (ch - dh) / 2);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let dc = GetDC(hwnd);
        let black = GetStockObject(BLACK_BRUSH) as HBRUSH;
        for r in [
            RECT { left: 0, top: 0, right: cw, bottom: dy },
            RECT { left: 0, top: dy + dh, right: cw, bottom: ch },
            RECT { left: 0, top: dy, right: dx, bottom: dy + dh },
            RECT { left: dx + dw, top: dy, right: cw, bottom: dy + dh },
        ] {
            if r.right > r.left && r.bottom > r.top {
                FillRect(dc, &r, black);
            }
        }
        SetStretchBltMode(dc, COLORONCOLOR);
        StretchDIBits(dc, dx, dy, dw, dh, 0, 0, w as i32, h as i32, bgra.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
        ReleaseDC(hwnd, dc);
    }
}

/// macOS: the composed canvas as a CGImage on the window's layer (adapter/metal_layer.m's
/// `nxrs_ds_present`, the software present — the window's GPU gets no device in the 3DS lane). One
/// window here (both screens stacked), so only the main surface blits; the split screen window is a
/// Windows shape.
#[cfg(target_os = "macos")]
fn blit(surface: Surface, canvas: &[u8], w: u32, h: u32) {
    if surface != Surface::Main {
        return;
    }
    let view = nxfront::window::ns_view();
    if view == 0 {
        return;
    }
    // SAFETY: the front end's own window's view and a canvas of exactly w * h * 4 bytes; the shim
    // copies the bytes and touches the layer on the main thread only
    unsafe {
        shim::nxrs_ds_present(view as *mut core::ffi::c_void, canvas.as_ptr(), w, h);
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn blit(_surface: Surface, _canvas: &[u8], _w: u32, _h: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_black_frames_are_flashes() {
        assert_eq!(flash_kind(&[255u8; 400 * 4]), 1);
        assert_eq!(flash_kind(&[0, 0, 0, 255].repeat(400)), 2);
        let mut scene = [250u8, 250, 250, 255].repeat(400);
        scene[..200 * 4].fill(90);
        assert_eq!(flash_kind(&scene), 0, "a scene with white in it");
    }

    #[test]
    fn a_requested_capture_writes_the_frame_and_the_one_before() {
        let dir = std::env::temp_dir().join(format!("front3ds-faults-{}", std::process::id()));
        let mut f = Faults { dir: Some(dir.clone()), taken: 0, previous: None, previous_flash: 0 };
        let scene = [90u8, 120, 30, 255].repeat(4);
        f.present(1, &scene, 2, 2);
        *FAULT_REQUEST.lock().unwrap() = Some("a new gap".into());
        f.present(2, &scene, 2, 2);
        assert!(dir.join("fault-01-p2.png").is_file() && dir.join("fault-01-p1-before.png").is_file());
        f.present(3, &[255u8; 16], 2, 2);
        assert!(dir.join("fault-02-p3.png").is_file(), "the white frame");
        f.present(4, &[255u8; 16], 2, 2);
        assert_eq!(f.taken, 2, "a white frame after a white frame is not a new flash");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
