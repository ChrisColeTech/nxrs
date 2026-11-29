//! The 3DS screen window: in the `split` layout the bottom screen has a window of its own, owned by the game
//! window (one taskbar button, minimised and restored with the game, gone when the game quits). It is made and
//! closed on the window thread (`WM_APP_SCREENS` to the game window), so the one message loop serves both, and its
//! keys and focus messages go to the game window's procedure: the controller keys and the hotkeys work from either
//! window, and moving between them keeps the held keys. front3ds blits the bottom screen into it after the same
//! swap as the top screen into the game window, and a left click in it is a touch.
//!
//! Its place is kept in the ini (`ds_screen_window = x y w h`, desktop pixels) when it is moved or closed and used
//! again only while a monitor shows it; F11 / Alt+Enter in it makes it fullscreen on its own monitor
//! (`ds_screen_fullscreen`); `WM_DPICHANGED` takes Windows' suggested rectangle. Closing it puts the screens back
//! together (`ds::screens::merge`); closing the game window quits as before.

use crate::ds::layout::Layout;
use crate::WideZ;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static HWND_: AtomicIsize = AtomicIsize::new(0);
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static PLACEMENT: Mutex<Option<WINDOWPLACEMENT>> = Mutex::new(None);

pub fn hwnd() -> HWND {
    HWND_.load(Ordering::Acquire) as HWND
}

/// The screen window is the foreground window.
pub fn in_front() -> bool {
    let h = hwnd();
    !h.is_null() && unsafe { GetForegroundWindow() } == h
}

/// `ds_screen_window`'s `x y w h` (a width and height above zero), else None.
pub fn parse_place(s: &str) -> Option<(i32, i32, i32, i32)> {
    let v: Vec<i32> = s.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    match v[..] {
        [x, y, w, h] if w > 0 && h > 0 => Some((x, y, w, h)),
        _ => None,
    }
}

/// The client scale of the bottom screen (320x240) in a new screen window: the scale the game window shows the
/// screens at stacked (its client height over 480), at least 1, at most what fits the work area.
pub fn scale_for(owner_client_h: i32, work: (i32, i32)) -> i32 {
    let fit = (work.0 / 320).min(work.1 / 240).max(1);
    (owner_client_h / 480).clamp(1, fit)
}

/// On the window thread (`WM_APP_SCREENS`): the screen window made or closed to match the layout.
pub unsafe fn sync(owner: HWND) {
    let want = crate::ds::screens::current() == Layout::Split;
    let h = hwnd();
    if want && h.is_null() {
        create(owner);
    } else if !want && !h.is_null() {
        keep_place(h);
        HWND_.store(0, Ordering::Release);
        FULLSCREEN.store(false, Ordering::Release);
        *PLACEMENT.lock().unwrap() = None;
        DestroyWindow(h);
        crate::flog!("screen window: closed (screens {})", crate::ds::screens::current().name());
    }
}

/// The window's place now (not while fullscreen or minimised: the windowed place stays the kept one).
unsafe fn keep_place(h: HWND) {
    if FULLSCREEN.load(Ordering::Acquire) || IsIconic(h) != 0 {
        return;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut r) != 0 {
        let v = format!("{} {} {} {}", r.left, r.top, r.right - r.left, r.bottom - r.top);
        if nxconfig::string("ds_screen_window") != v {
            nxconfig::set("ds_screen_window", &v);
            crate::flog!("screen window: place {v} kept");
        }
    }
}

unsafe fn work_area(m: HMONITOR) -> RECT {
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(m, &mut mi);
    mi.rcWork
}

unsafe extern "system" fn each_monitor(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> i32 {
    (*(list as *mut Vec<HMONITOR>)).push(m);
    1
}

/// Where a new screen window goes: the kept place when a monitor still shows it; else, at the game's screen
/// scale, centred on another monitor when one is attached, or beside the game window on its own monitor.
unsafe fn place(owner: HWND) -> (RECT, &'static str) {
    let kept = nxconfig::string("ds_screen_window");
    if let Some((x, y, w, h)) = parse_place(&kept) {
        let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
        if !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null() {
            return (r, "the kept place");
        }
        crate::flog!("screen window: the kept place {kept} is on no monitor now: the default place");
    }
    let home = MonitorFromWindow(owner, MONITOR_DEFAULTTOPRIMARY);
    let mut monitors: Vec<HMONITOR> = Vec::new();
    EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each_monitor), &mut monitors as *mut _ as LPARAM);
    let other = monitors.into_iter().find(|m| *m != home);
    let wa = work_area(other.unwrap_or(home));
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(owner, &mut cr);
    let k = scale_for(cr.bottom, (wa.right - wa.left, wa.bottom - wa.top));
    let mut r = RECT { left: 0, top: 0, right: 320 * k, bottom: 240 * k };
    AdjustWindowRectEx(&mut r, WS_OVERLAPPEDWINDOW, 0, 0);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let (x, y, why) = if other.is_some() {
        (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, "another monitor")
    } else {
        let mut or: RECT = std::mem::zeroed();
        GetWindowRect(owner, &mut or);
        let x = or.right.min(wa.right - w).max(wa.left);
        let y = or.top.min(wa.bottom - h).max(wa.top);
        (x, y, "beside the game window")
    };
    (RECT { left: x, top: y, right: x + w, bottom: y + h }, why)
}

unsafe fn create(owner: HWND) {
    let hi = GetModuleHandleW(std::ptr::null());
    let class = "NxrsScreenWindow".encode_wide_z();
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_OWNDC;
        wc.lpfnWndProc = Some(proc_);
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        wc.hIcon = LoadIconW(hi, 1 as _);
        if wc.hIcon.is_null() {
            wc.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        wc.hbrBackground = GetStockObject(BLACK_BRUSH) as HBRUSH;
        wc.lpszClassName = class.as_ptr();
        RegisterClassExW(&wc);
    });
    let (r, why) = place(owner);
    let title = format!("{} - bottom screen - nxrs", crate::game().title).encode_wide_z();
    // owned (hWndParent = the game window, no WS_CHILD): one taskbar button, minimised with the game
    let h = CreateWindowExW(
        0,
        class.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPEDWINDOW,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        owner,
        std::ptr::null_mut(),
        hi,
        std::ptr::null(),
    );
    if h.is_null() {
        crate::flog!("[RED] screen window: CreateWindowExW failed ({}): the screens stay together", GetLastError());
        crate::ds::screens::merge();
        return;
    }
    HWND_.store(h as isize, Ordering::Release);
    // shown without taking the keys from the game window (F9 was pressed there)
    ShowWindow(h, SW_SHOWNOACTIVATE);
    if nxconfig::flag("ds_screen_fullscreen") {
        set_fullscreen(true);
    }
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    crate::flog!(
        "screen window: open, {}x{} client at {},{} ({why}){}",
        cr.right,
        cr.bottom,
        r.left,
        r.top,
        if FULLSCREEN.load(Ordering::Acquire) { ", fullscreen" } else { "" }
    );
}

/// Borderless over its own monitor, or back to its frame and place.
pub fn set_fullscreen(on: bool) {
    let h = hwnd();
    if h.is_null() || FULLSCREEN.load(Ordering::Acquire) == on {
        return;
    }
    unsafe { crate::window::borderless(h, on, &PLACEMENT) };
    FULLSCREEN.store(on, Ordering::Release);
}

/// F11 / Alt+Enter while the screen window is in front; kept in the ini.
pub fn toggle_fullscreen() {
    let on = !FULLSCREEN.load(Ordering::Acquire);
    set_fullscreen(on);
    nxconfig::set("ds_screen_fullscreen", if on { "1" } else { "0" });
    crate::flog!("screen window: {}", if on { "fullscreen" } else { "windowed" });
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            // the present loop draws within 100 ms; black until the title's first frame
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            if nxos::nvn::presents() == 0 {
                FillRect(dc, &ps.rcPaint, GetStockObject(BLACK_BRUSH) as HBRUSH);
            }
            EndPaint(h, &ps);
            return 0;
        }
        WM_CLOSE => {
            crate::flog!("screen window: closed by the player: the screens go back together");
            crate::ds::screens::merge();
            return 0;
        }
        WM_EXITSIZEMOVE => keep_place(h),
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            crate::flog!("screen window: {} dpi", w & 0xffff);
            return 0;
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_KILLFOCUS | WM_SETFOCUS => {
            return crate::window::wndproc(h, m, w, l);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_place_is_four_numbers_with_a_size() {
        assert_eq!(parse_place("100 -20 980 760"), Some((100, -20, 980, 760)));
        assert_eq!(parse_place(""), None);
        assert_eq!(parse_place("1 2 0 5"), None, "no width");
        assert_eq!(parse_place("1 2 3"), None);
    }

    #[test]
    fn a_new_screen_window_takes_the_games_scale_within_the_work_area() {
        assert_eq!(scale_for(1620, (3840, 2080)), 3, "the default game window here");
        assert_eq!(scale_for(300, (3840, 2080)), 1);
        assert_eq!(scale_for(4000, (1280, 680)), 2, "kept on a small monitor");
    }
}
