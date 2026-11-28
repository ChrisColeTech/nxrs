//! `boot3ds_os --window` (3DS-W5b): the two screens in a real window for the owner to watch, in
//! the `front::ds` stacked layout (the same `layout` math the captures use), with the keyboard
//! mapped to the 3DS buttons. The title's rendering stays on the `NXGFX_GPU` device; each
//! present reads both LCD framebuffers back from guest memory (as the captures do) and blits the
//! composed frame with GDI, so the display GPU gets no device or workload from the harness, and
//! os3ds does not depend on `front` (the cycle 3DS-W4 hit). Closing the window ends the run.

use super::layout;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetDC, ReleaseDC, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetForegroundWindow, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassW, ShowWindow, TranslateMessage,
    CW_USEDEFAULT, IDC_ARROW, MSG, PM_REMOVE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_QUIT, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

/// set by the window procedure when the owner closes the window
static CLOSED: AtomicBool = AtomicBool::new(false);

/// the 3DS HID button bits (3dbrew `HID Shared Memory` PAD state) and the keys that press them
const KEYS: [(i32, u32); 12] = [
    (b'X' as i32, 1 << 0),   // A
    (b'Z' as i32, 1 << 1),   // B
    (0x08, 1 << 2),          // Backspace: Select
    (0x0D, 1 << 3),          // Enter: Start
    (0x27, 1 << 4),          // Right
    (0x25, 1 << 5),          // Left
    (0x26, 1 << 6),          // Up
    (0x28, 1 << 7),          // Down
    (b'W' as i32, 1 << 8),   // R
    (b'Q' as i32, 1 << 9),   // L
    (b'S' as i32, 1 << 10),  // X
    (b'A' as i32, 1 << 11),  // Y
];

/// the circle pad from I/J/K/L (full deflection, the HID range)
const CIRCLE: i16 = 0x9C;

/// the key map in one line, for the boot log and the wave doc
pub const KEY_MAP: &str = "X=A Z=B S=X A=Y Q=L W=R Enter=Start Backspace=Select arrows=D-pad IJKL=circle pad";

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_CLOSE => {
            CLOSED.store(true, Ordering::Release);
            // SAFETY: the window this procedure belongs to
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            // SAFETY: plain Win32 call on the window's own thread
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: the default handling for everything else
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// runs the window on the calling thread until the owner closes it or `done` is set; `frame`
/// gives the current [top, bottom] screen images, `pad` takes the keyboard's buttons and circle
/// pad, `closed` is called once when the owner closes the window
pub fn run(
    done: &AtomicBool,
    frame: &dyn Fn() -> [Option<Vec<u8>>; 2],
    pad: &dyn Fn(u32, i16, i16),
    closed: &dyn Fn(),
) -> Result<(), String> {
    let class = wide("nxrs-3ds-window");
    let title = wide("nxrs 3DS - boot3ds_os");
    let (cw, ch) = layout::Arrangement::Stacked.canvas();
    // SAFETY: Win32 window creation on this thread with a static procedure and owned strings
    let hwnd = unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(procedure),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        // twice the console's size to start; the layout letterboxes any size the owner drags to
        let mut rect = RECT { left: 0, top: 0, right: (cw * 2) as i32, bottom: (ch * 2) as i32 };
        AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, 0);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("the window could not be created".to_owned());
        }
        ShowWindow(hwnd, SW_SHOW);
        hwnd
    };
    let mut last_pad = (u32::MAX, 0i16, 0i16);
    let mut next = Instant::now();
    loop {
        // SAFETY: the message pump of the window this thread created
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    CLOSED.store(true, Ordering::Release);
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if CLOSED.load(Ordering::Acquire) {
            closed();
            return Ok(());
        }
        if done.load(Ordering::Acquire) {
            // SAFETY: the window this thread created
            unsafe { DestroyWindow(hwnd) };
            return Ok(());
        }
        // the keyboard, only while the window has the focus
        // SAFETY: plain Win32 queries
        let focused = unsafe { GetForegroundWindow() } == hwnd;
        let down = |key: i32| focused && unsafe { GetAsyncKeyState(key) } as u16 & 0x8000 != 0;
        let buttons = KEYS.iter().filter(|(key, _)| down(*key)).fold(0u32, |bits, (_, bit)| bits | bit);
        let cx = if down(b'L' as i32) { CIRCLE } else if down(b'J' as i32) { -CIRCLE } else { 0 };
        let cy = if down(b'I' as i32) { CIRCLE } else if down(b'K' as i32) { -CIRCLE } else { 0 };
        if (buttons, cx, cy) != last_pad {
            pad(buttons, cx, cy);
            last_pad = (buttons, cx, cy);
        }
        present(hwnd, frame());
        next += Duration::from_millis(16);
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
}

/// composes both screens for the client area (the layout's letterbox) and blits it
fn present(hwnd: HWND, [top, bottom]: [Option<Vec<u8>>; 2]) {
    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: the window this thread created
    unsafe { GetClientRect(hwnd, &mut client) };
    let (w, h) = ((client.right - client.left).max(1) as u32, (client.bottom - client.top).max(1) as u32);
    let mut pixels = layout::compose(layout::Arrangement::Stacked, top.as_deref(), bottom.as_deref(), w, h);
    // GDI wants BGRA
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        // negative: rows top down
        biHeight: -(h as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    // SAFETY: a DC of our window, a w x h 32-bit top-down image that outlives the call
    unsafe {
        let dc = GetDC(hwnd);
        StretchDIBits(dc, 0, 0, w as i32, h as i32, 0, 0, w as i32, h as i32, pixels.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
        ReleaseDC(hwnd, dc);
    }
}
