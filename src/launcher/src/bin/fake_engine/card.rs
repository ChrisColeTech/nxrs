//! `smdh <source> --out <file>`: the fake has no decryptor, so a test puts the dump's SMDH beside
//! it as `<source>.smdh`; the fake copies that to `--out` and says `SMDH\t<out>`, or refuses as
//! nxrs-build does for a dump without an icon.
//! `icon <package> --out <file>`: the same with `<package>.icon` (the JPEG) and `<package>.title`;
//! without keys (`NXRS_PROD_KEYS` naming no file) it refuses as nxrs-build does.

pub fn icon(args: &[String]) -> i32 {
    let (Some(source), Some(out)) = (args.get(1), super::arg_after(args, "--out")) else {
        return 2;
    };
    let keys = std::env::var("NXRS_PROD_KEYS").unwrap_or_default();
    if !std::path::Path::new(&keys).is_file() {
        eprintln!("Cannot load the game: Nintendo keys are not installed.");
        return 1;
    }
    let Ok(bytes) = std::fs::read(format!("{source}.icon")) else {
        eprintln!("{source} carries no control icon");
        return 1;
    };
    if let Some(dir) = std::path::Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&out, bytes).is_err() {
        return 1;
    }
    println!("ICON\t{out}");
    if let Ok(title) = std::fs::read_to_string(format!("{source}.title")) {
        println!("TITLE\t{}", title.trim());
    }
    0
}

pub fn smdh(args: &[String]) -> i32 {
    let (Some(source), Some(out)) = (args.get(1), super::arg_after(args, "--out")) else {
        return 2;
    };
    let beside = format!("{source}.smdh");
    let Ok(bytes) = std::fs::read(&beside) else {
        eprintln!("{source} carries no SMDH icon");
        return 1;
    };
    if let Some(dir) = std::path::Path::new(&out).parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&out, bytes).is_err() {
        return 1;
    }
    println!("SMDH\t{out}");
    0
}
