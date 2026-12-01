//! The fake engine copied as `psxrs-build`: answers as psxrs's docs/03 says. `doctor` (both checks
//! pass), `info <source> --icon <png>` (the title is the source's file name, the icon a copy of
//! `<source>.png` when there is one), `build` (the player; the lifted image and the manifest in
//! `<name>_data`).

use std::path::Path;

/// This copy is named psxrs-build.
pub fn named() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .is_some_and(|s| s == "psxrs-build")
}

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("doctor") => {
            println!("ok   compiler: llvm-mingw clang (fake)");
            println!("ok   runner: this psxrs-build");
            0
        }
        Some("info") => info(args),
        Some("build") => build(args),
        _ => {
            eprintln!("usage: psxrs-build <verb> [arguments]");
            2
        }
    }
}

fn info(args: &[String]) -> i32 {
    let Some(source) = args.get(1) else { return 2 };
    let title = Path::new(source)
        .file_stem()
        .map_or(String::new(), |s| s.to_string_lossy().into_owned());
    println!("console: PS4\ntitle id: CUSA00001\ntitle: {title} (fake)\nversion: 01.00");
    if let Some(icon) = super::arg_after(args, "--icon") {
        let Ok(png) = std::fs::read(format!("{source}.png")) else {
            eprintln!("psxrs-build: {source}: no icon0.png");
            return 1;
        };
        if std::fs::write(&icon, png).is_err() {
            return 1;
        }
        println!("icon: {icon}");
    }
    0
}

fn build(args: &[String]) -> i32 {
    let (Some(dir), Some(name)) = (
        super::arg_after(args, "--outdir"),
        super::arg_after(args, "-o"),
    ) else {
        return 2;
    };
    for (stage, n) in [
        ("load", 1),
        ("translate", 1),
        ("generate", 1),
        ("compile", 3),
    ] {
        eprintln!("@progress\t{stage}\t{n}\t{n}");
    }
    if std::env::var("FAKE_FAIL").is_ok() {
        println!("@result\terror\tfailed on purpose");
        return 1;
    }
    let root = Path::new(&dir);
    // the player's name follows the platform, as the fake nxrs-build's does (the launcher looks for it so)
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let (player, data) = (format!("{name}{suffix}"), root.join(format!("{name}_data")));
    let made = std::fs::create_dir_all(&data).is_ok()
        && std::fs::write(root.join(&player), b"fake player").is_ok()
        && std::fs::write(data.join("lift-image.exe"), b"fake image").is_ok()
        && std::fs::write(data.join("manifest.json"), b"{}").is_ok();
    println!("@result\tok\t{}", root.join(&player).display());
    if made { 0 } else { 1 }
}
