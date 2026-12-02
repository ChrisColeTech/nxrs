//! The 3DS control-pipe commands. The pipe, its registry and the Switch-neutral commands are the
//! front end's (`status`, `shot` (the window), `press`, `pads`, `counters`, `get`/`set`/`run`,
//! `quit`); these replace the ones that read the Switch graphics or touch screen and add the
//! diagnostics `play.py` asks for when a run stalls:
//!
//! - `fullres [path]`: both LCDs at their own resolution, stacked (400x480), as a PNG, now;
//! - `touch <x> <y> [seconds]`: a press on the bottom screen (320x240), held that long (0.1);
//! - `layout [name]`: the screen layout (stacked, side, top, bottom, split), set or shown;
//! - `pad`: the pad state the HID service reads now (buttons, circle pad, touch);
//! - `threads`: every guest thread's pc and wait; `gfx`: gpu3ds' counters, the LCD set-up and its
//!   gaps; `gaps`: the gap ledgers of the services, the kernel and the GPU.

use crate::{present, running, Running};
use nxfront::ds::layout;
use nxfront::flog;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn register() {
    use nxconfig::ctl::register;
    register("fullres", "[path]: both 3DS screens at their own resolution (400x480, stacked), PNG", |a| {
        let Some(r) = running() else { return "the title is not running".into() };
        let path = match a.first() {
            Some(p) => PathBuf::from(p),
            None => nxfront::capture::captures_dir().join(format!("ctl_{}.png", nxos::nvn::presents())),
        };
        match fullres(r, &path) {
            Ok(()) => path.display().to_string(),
            Err(e) => {
                flog!("[RED] 3ds screenshot: {}: {e}", path.display());
                "failed".into()
            }
        }
    });
    register("touch", "<x> <y> [seconds]: a press on the bottom screen (320x240), held that long (0.1)", |a| {
        match parse_touch(a) {
            Ok((x, y, seconds)) => {
                *present::PIPE_TOUCH.lock().unwrap() =
                    Some(((x, y), Instant::now() + Duration::from_secs_f64(seconds)));
                format!("touched {x} {y} for {seconds} s")
            }
            Err(e) => e,
        }
    });
    register("layout", "[stacked|side|top|bottom|split]: the screen layout, set (kept in the ini) or shown", |a| {
        layout_command(a)
    });
    register("pad", ": the 3DS pad state the HID service reads now (buttons, circle pad, touch)", |_| match running() {
        Some(r) => {
            let now = &r.host.input.lock().unwrap().now;
            format_pad(now.buttons, now.cx, now.cy, now.touch)
        }
        None => "the title is not running".into(),
    });
    register("threads", ": every guest thread's pc and wait", |_| match running() {
        Some(r) => threads(r),
        None => "the title is not running".into(),
    });
    register("gfx", ": gpu3ds' counters, the LCDs and the GPU's gaps", |_| match running() {
        Some(r) => gfx(r),
        None => "the title is not running".into(),
    });
    register("gaps", ": the gap ledgers (services, kernel, GPU) with counts", |_| match running() {
        Some(r) => gaps(r),
        None => "the title is not running".into(),
    });
}

/// `touch x y [seconds]`: on the bottom screen, seconds 0..30 (0.1 when not given)
pub fn parse_touch(a: &[&str]) -> Result<(u16, u16, f64), String> {
    let usage = || "usage: touch <x 0-319> <y 0-239> [seconds]".to_owned();
    let x = a.first().and_then(|v| v.parse::<u16>().ok()).filter(|x| *x < 320).ok_or_else(usage)?;
    let y = a.get(1).and_then(|v| v.parse::<u16>().ok()).filter(|y| *y < 240).ok_or_else(usage)?;
    let seconds = a.get(2).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.1).clamp(0.0, 30.0);
    Ok((x, y, seconds))
}

/// `pad`'s reply: `buttons 0x0001 circle 0,0 touch 160,120` (`touch none` when not touched)
pub fn format_pad(buttons: u32, cx: i16, cy: i16, touch: Option<(u16, u16)>) -> String {
    let touch = touch.map_or("none".to_owned(), |(x, y)| format!("{x},{y}"));
    format!("buttons {buttons:#06x} circle {cx},{cy} touch {touch}")
}

/// `layout [name]`: the layout set through `ds::screens` (logged `ctl: screens <name>`), or shown
pub fn layout_command(a: &[&str]) -> String {
    use nxfront::ds::{layout::Layout, screens};
    let Some(name) = a.first() else { return format!("screens {}", screens::current().name()) };
    match Layout::parse(name) {
        Some(l) => match screens::set(l, "ctl") {
            Ok(l) => format!("screens {}", l.name()),
            Err(e) => e,
        },
        None => "usage: layout <stacked|side|top|bottom|split>".into(),
    }
}

/// both screens stacked at 400x480, written to `path`; the log line names the present it shows
/// (play_events reads `3ds screenshot: present N (WxH) written to <path>`)
fn fullres(r: &Running, path: &Path) -> Result<(), String> {
    let [top, bottom] = r.screens();
    let (w, h) = present::CAPTURE.canvas();
    let rgba = layout::compose(present::CAPTURE, top.as_deref(), bottom.as_deref(), w, h);
    write_png(path, w, h, &rgba)?;
    flog!("{}", screenshot_line(nxos::nvn::presents(), w, h, path));
    Ok(())
}

pub fn screenshot_line(present: u64, w: u32, h: u32, path: &Path) -> String {
    format!("3ds screenshot: present {present} ({w}x{h}) written to {}", path.display())
}

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // written beside and renamed: a reader never sees half a file
    let part = path.with_extension("png.part");
    let file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())
}

fn threads(r: &Running) -> String {
    let rows = (0..r.process.thread_count())
        .map(|i| (i, r.process.thread_pc(i), r.process.thread_exited(i), r.process.waiting_of(i).map(|w| format!("{w:?}"))))
        .collect::<Vec<_>>();
    // each line gains the thread's svc trace and budget: a loop of svcs shows a growing count
    let lines = format_threads(&rows);
    lines
        .lines()
        .enumerate()
        .map(|(i, line)| match (r.process.thread_svc(i), r.process.thread_pc(i)) {
            (Some(svc), Some((_, budget, _))) => format!("{line} | {} | budget {budget}\n", svc_suffix(svc)),
            _ => format!("{line}\n"),
        })
        .collect()
}

/// a thread's svc trace: the last svc (its IPC header for 0x32), where, inside it or back, and
/// the count
pub fn svc_suffix((number, site, header, inside, count): (u32, u32, u32, bool, u64)) -> String {
    let ipc = if number == 0x32 { format!(" header {header:#010x}") } else { String::new() };
    let now = if inside { "inside" } else { "returned" };
    format!("last svc {number:#04x}{ipc} at {site:#x} ({now}), svcs {count}")
}

/// one line a thread: index, pc (and Thumb), and what it waits on / whether it ended
pub fn format_threads(rows: &[(usize, Option<(u32, i32, u8)>, bool, Option<String>)]) -> String {
    let mut s = String::new();
    for (i, pc, exited, waiting) in rows {
        let at = pc.map_or("not started".to_owned(), |(pc, _, thumb)| format!("pc {pc:#010x}{}", if thumb != 0 { " thumb" } else { "" }));
        let state = if *exited { "ended".to_owned() } else { waiting.clone().unwrap_or_else(|| "running".to_owned()) };
        s.push_str(&format!("thread {i}: {at}, {state}\n"));
    }
    if s.is_empty() {
        s.push_str("no guest threads yet\n");
    }
    s
}

fn gfx(r: &Running) -> String {
    let mut s = format!("{}\n", r.gpu.stats());
    for (i, screen) in r.gpu.screens().iter().enumerate() {
        s.push_str(&format!(
            "screen {i}: address {:#x} stride {:#x} format {} (set {}x)\n",
            screen.address, screen.stride, screen.format, screen.updates
        ));
    }
    s.push_str(&format!("presents {}\n", nxos::nvn::presents()));
    s.push_str(&ledger(&r.gpu.gaps()));
    s
}

fn gaps(r: &Running) -> String {
    let mut s = String::from("-- services (os3ds) --\n");
    s.push_str(&ledger(&r.host.gaps()));
    s.push_str("-- kernel (runtime3ds) --\n");
    s.push_str(&ledger(&r.process.gaps()));
    s.push_str("-- GPU (gpu3ds) --\n");
    s.push_str(&ledger(&r.gpu.gaps()));
    s
}

pub fn ledger(lines: &[(String, u64)]) -> String {
    lines.iter().map(|(line, count)| format!("[{count}x] {line}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_takes_bottom_screen_coordinates() {
        assert_eq!(parse_touch(&["160", "120"]), Ok((160, 120, 0.1)));
        assert_eq!(parse_touch(&["0", "239", "2"]), Ok((0, 239, 2.0)));
        assert_eq!(parse_touch(&["1", "1", "99"]).unwrap().2, 30.0);
        assert!(parse_touch(&["320", "10"]).is_err(), "off the bottom screen");
        assert!(parse_touch(&["10"]).is_err());
    }

    #[test]
    fn pad_and_layout_replies() {
        assert_eq!(format_pad(1, 0, -156, Some((160, 120))), "buttons 0x0001 circle 0,-156 touch 160,120");
        assert_eq!(format_pad(0, 0, 0, None), "buttons 0x0000 circle 0,0 touch none");
        assert!(layout_command(&["diagonal"]).starts_with("usage"));
        assert_eq!(layout_command(&["split"]), "not a 3DS title", "screens not enabled in a test");
    }

    #[test]
    fn the_screenshot_line_is_the_one_the_harness_reads() {
        let line = screenshot_line(42, 400, 480, Path::new("C:/run/03-title.png"));
        assert_eq!(line, "3ds screenshot: present 42 (400x480) written to C:/run/03-title.png");
    }

    #[test]
    fn threads_and_ledgers_read_one_line_each() {
        let rows = vec![
            (0, Some((0x2a7b28, 0, 0)), false, Some("Object".to_owned())),
            (1, Some((0x100, 0, 1)), false, None),
            (2, None, true, None),
        ];
        assert_eq!(
            format_threads(&rows),
            "thread 0: pc 0x002a7b28, Object\nthread 1: pc 0x00000100 thumb, running\nthread 2: not started, ended\n"
        );
        assert_eq!(format_threads(&[]), "no guest threads yet\n");
        assert_eq!(
            svc_suffix((0x32, 0x2ea7d8, 0x0026_0000, true, 41)),
            "last svc 0x32 header 0x00260000 at 0x2ea7d8 (inside), svcs 41"
        );
        assert_eq!(svc_suffix((0x22, 0x2c93f0, 0, false, 7)), "last svc 0x22 at 0x2c93f0 (returned), svcs 7");
        assert_eq!(ledger(&[("cecd:u".into(), 3)]), "[3x] cecd:u\n");
    }

    #[test]
    fn a_png_is_written_whole() {
        let path = std::env::temp_dir().join(format!("front3ds-{}", std::process::id())).join("shot.png");
        write_png(&path, 2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[bytes.len() - 8..bytes.len() - 4], b"IEND");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
