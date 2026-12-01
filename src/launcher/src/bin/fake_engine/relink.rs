//! `relink --outdir <dir> -o <name> --machine`: as nxrs-build, a build whose `<name>_build` holds
//! the link record a full build writes is linked again (the module rewritten, a build's lines);
//! one without it is refused by name with exit 1.

use std::path::Path;

pub const RECORD: &str = "nxrs.link.json";

pub fn relink(args: &[String]) -> i32 {
    let (Some(dir), Some(name)) = (
        super::arg_after(args, "--outdir"),
        super::arg_after(args, "-o"),
    ) else {
        return 2;
    };
    let root = Path::new(&dir);
    if !root.join(format!("{name}_build")).join(RECORD).is_file() {
        let why = format!("Cannot relink {name}: no link record ({RECORD})");
        println!("@result\terror\t{why}");
        eprintln!("{why}");
        return 1;
    }
    println!("Relinking {name}: 3 kept objects (nothing is translated or compiled)");
    println!("Linking {name}_code.dll ...");
    println!("@progress\tlink\t0\t1");
    let module = if cfg!(windows) {
        format!("{name}_code.dll")
    } else {
        format!("{name}_code.so")
    };
    let made = std::fs::write(root.join(module), b"relinked module").is_ok();
    println!("@progress\tlink\t1\t1");
    println!("@result\tok\t{name}");
    if made { 0 } else { 1 }
}
