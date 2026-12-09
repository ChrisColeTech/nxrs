//! The system's UI fonts: Segoe UI and its semibold, Cascadia Mono or Consolas (and Consolas Bold for
//! the title bar's wordmark), and a CJK face for
//! Japanese titles (Windows). macOS: SF / Helvetica, SF Mono / Menlo, Hiragino, Apple Symbols. Linux:
//! Noto / DejaVu.

/// (bytes, face index in a collection) of each role; None when the system has none of its files.
pub struct FontFiles {
    pub ui: Option<(Vec<u8>, u32)>,
    pub semibold: Option<(Vec<u8>, u32)>,
    pub mono: Option<(Vec<u8>, u32)>,
    /// the title bar's wordmark
    pub mono_bold: Option<(Vec<u8>, u32)>,
    pub cjk: Option<(Vec<u8>, u32)>,
    /// marks the UI faces lack (the doctor's ✓ and ✗)
    pub symbols: Option<(Vec<u8>, u32)>,
}

#[cfg(not(target_os = "macos"))]
fn first(candidates: &[String]) -> Option<(Vec<u8>, u32)> {
    candidates
        .iter()
        .find_map(|p| std::fs::read(p).ok().map(|b| (b, 0)))
}

#[cfg(target_os = "macos")]
fn first_face(path: &str, index: u32) -> Option<(Vec<u8>, u32)> {
    std::fs::read(path).ok().map(|b| (b, index))
}

pub fn load() -> FontFiles {
    #[cfg(windows)]
    {
        windows()
    }
    #[cfg(target_os = "macos")]
    {
        macos()
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        linux()
    }
}

#[cfg(windows)]
fn windows() -> FontFiles {
    let dir = std::env::var("WINDIR")
        .map(|w| format!("{w}\\Fonts"))
        .unwrap_or_else(|_| "C:\\Windows\\Fonts".into());
    let p = |names: &[&str]| {
        names
            .iter()
            .map(|n| format!("{dir}\\{n}"))
            .collect::<Vec<_>>()
    };
    FontFiles {
        ui: first(&p(&["segoeui.ttf"])),
        semibold: first(&p(&["seguisb.ttf", "segoeuib.ttf"])),
        mono: first(&p(&["CascadiaMono.ttf", "consola.ttf"])),
        mono_bold: first(&p(&["consolab.ttf"])),
        cjk: first(&p(&[
            "YuGothM.ttc",
            "meiryo.ttc",
            "msgothic.ttc",
            "malgun.ttf",
        ])),
        symbols: first(&p(&["seguisym.ttf"])),
    }
}

#[cfg(target_os = "macos")]
fn macos() -> FontFiles {
    FontFiles {
        ui: mac_font(&["SFNS.ttf", "Helvetica.ttc", "HelveticaNeue.ttc"]),
        semibold: mac_font(&["Arial Bold.ttf", "HelveticaNeue.ttc", "Helvetica.ttc"]),
        mono: mac_font(&["SFNSMono.ttf", "Menlo.ttc", "Monaco.ttf"]),
        mono_bold: mac_font_face("Menlo.ttc", 1).or_else(|| mac_font(&["SFNSMono.ttf"])),
        cjk: mac_font(&[
            "ヒラギノ角ゴシック W3.ttc",
            "Hiragino Sans GB.ttc",
            "PingFang.ttc",
        ]),
        symbols: mac_font(&["Apple Symbols.ttf", "Apple Color Emoji.ttc"]),
    }
}

/// The system's font folders, then the user's: macOS keeps the UI faces in the first two.
#[cfg(target_os = "macos")]
fn mac_dirs() -> Vec<String> {
    let mut dirs = vec![
        "/System/Library/Fonts".to_string(),
        "/System/Library/Fonts/Supplemental".to_string(),
        "/Library/Fonts".to_string(),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(format!("{home}/Library/Fonts"));
    }
    dirs
}

#[cfg(target_os = "macos")]
fn mac_font(names: &[&str]) -> Option<(Vec<u8>, u32)> {
    mac_dirs().iter().find_map(|dir| {
        names
            .iter()
            .find_map(|name| std::fs::read(format!("{dir}/{name}")).ok().map(|b| (b, 0)))
    })
}

#[cfg(target_os = "macos")]
fn mac_font_face(name: &str, index: u32) -> Option<(Vec<u8>, u32)> {
    mac_dirs()
        .iter()
        .find_map(|dir| first_face(&format!("{dir}/{name}"), index))
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn linux() -> FontFiles {
    let p = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    FontFiles {
        ui: first(&p(&[
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ])),
        semibold: first(&p(&[
            "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ])),
        mono: first(&p(&["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"])),
        mono_bold: first(&p(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        ])),
        cjk: first(&p(&[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        ])),
        symbols: first(&p(&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"])),
    }
}
