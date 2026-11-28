//! `smdh <source> --out <file>`: the fake has no decryptor, so a test puts the dump's SMDH beside
//! it as `<source>.smdh`; the fake copies that to `--out` and says `SMDH\t<out>`, or refuses as
//! nxrs-build does for a dump without an icon.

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
