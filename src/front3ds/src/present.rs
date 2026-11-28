//! The 3DS present: every few milliseconds player 1's pad goes to the HID service, and when the
//! title swapped a screen buffer both LCDs are read back from guest memory, counted as a present
//! (`nxos::nvn::note_external_present`: the front end's FPS, `status`, the metrics rows), given a
//! frames-CSV row, composed in the `front::ds` layout and blitted with GDI into the front end's
//! window. The title's rendering stays on its `NXGFX_GPU` device; the window's GPU gets no device.

use crate::{pad, Running};
use nxfront::ds::layout::{self, Arrangement};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// how often the loop looks for a swap and reads the pad
const POLL: Duration = Duration::from_millis(4);
/// a frame is drawn again this often without a swap (a resized window, a title that stopped)
const REDRAW: Duration = Duration::from_millis(100);

/// the screen arrangement (stacked: the console's own shape)
pub const ARRANGEMENT: Arrangement = Arrangement::Stacked;

/// a touch the control pipe holds until the given time
pub static PIPE_TOUCH: Mutex<Option<((u16, u16), Instant)>> = Mutex::new(None);

pub fn start(running: &'static Running) {
    let _ = std::thread::Builder::new().name("3ds present".into()).spawn(move || run(running));
}

fn run(running: &'static Running) {
    let t0 = Instant::now();
    let (mut last_swaps, mut last_draw, mut last_present) = (0u64, Instant::now(), None::<Instant>);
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
            }
            let (w, h) = layout::Arrangement::canvas(ARRANGEMENT);
            let canvas = layout::compose(ARRANGEMENT, top.as_deref(), bottom.as_deref(), w, h);
            blit(&canvas, w, h);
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
    let touch = pipe.or_else(mouse_touch);
    let mut script = running.host.input.lock().unwrap();
    let now = &mut script.now;
    if (now.buttons, now.cx, now.cy, now.touch) != (buttons, cx, cy, touch) {
        now.buttons = buttons;
        now.cx = cx;
        now.cy = cy;
        now.touch = touch;
    }
}

#[cfg(windows)]
fn mouse_touch() -> Option<(u16, u16)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
    if !nxfront::window::focused() {
        return None;
    }
    let hwnd = nxfront::window::hwnd();
    // SAFETY: plain Win32 queries on the front end's own window
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000 == 0 {
            return None;
        }
        let mut p = POINT { x: 0, y: 0 };
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetCursorPos(&mut p) == 0 || ScreenToClient(hwnd, &mut p) == 0 || GetClientRect(hwnd, &mut r) == 0 {
            return None;
        }
        pad::touch_at(ARRANGEMENT, r.right.max(1) as u32, r.bottom.max(1) as u32, p.x, p.y)
    }
}

#[cfg(not(windows))]
fn mouse_touch() -> Option<(u16, u16)> {
    None
}

/// the canvas (`w` x `h` RGBA), scaled to fit the client area and centred, black around it
#[cfg(windows)]
fn blit(canvas: &[u8], w: u32, h: u32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let hwnd = nxfront::window::hwnd();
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

#[cfg(not(windows))]
fn blit(_canvas: &[u8], _w: u32, _h: u32) {}
