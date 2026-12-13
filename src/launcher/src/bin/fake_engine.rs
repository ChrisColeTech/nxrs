//! Answers like nxrs-build (contract v2) for the process and CLI tests, as the Qt test binary did:
//! `contract` (never answers), `doctor` (one check fails, running.rs), `update-info` (all but
//! "other game" are 1.1.1), `dlc sync` (all but "refused" listed), `build`, `shader-xlate`,
//! `relink` (relink.rs), `pad-bridge`, `smdh`, `icon` (card.rs), `ios-identities` and
//! `--target ios` (ios.rs); copied as `psxrs-build`: psxrs.rs.
//! `FAKE_LINES`, `FAKE_SLEEP_MS`, `FAKE_FAIL`, `FAKE_CHILD` shape a build (stream, cancel tests).

use std::io::Write;
use std::path::Path;

fn arg_after(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

/// The packages: what is not a flag or a flag's value.
fn packages(args: &[String], from: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = from;
    while let Some(a) = args.get(i) {
        if a == "--keys" || a == "--game" || a == "--datadir" {
            i += 2;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    out
}

fn env_num(name: &str) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn update_info(args: &[String]) -> i32 {
    let mut failed = 0;
    for p in packages(args, 1) {
        if p.contains("other game") {
            println!("UPDATE error: other game.nsp: this update is for another game");
            failed = 1;
        } else {
            println!("UPDATE\t{p}\t0100aaaa0000c000\t262144\t1.1.1");
        }
    }
    failed
}

fn dlc_sync(args: &[String]) -> i32 {
    let Some(data) = arg_after(args, "--datadir") else {
        return 2;
    };
    let mut manifest = String::new();
    let mut failed = 0;
    for p in packages(args, 2) {
        if p.contains("refused") {
            println!("DLC error: refused.nsp: the ticket is bound to one console");
            failed = 1;
        } else {
            manifest += &format!("0100152000023001 65536 data {p}\n");
            println!("DLC: installed 0100152000023001 v65536");
        }
    }
    if std::fs::write(Path::new(&data).join("dlc.manifest"), manifest).is_err() {
        return 3;
    }
    failed
}

fn build(args: &[String]) -> i32 {
    let (Some(dir), Some(name)) = (arg_after(args, "--outdir"), arg_after(args, "-o")) else {
        return 2;
    };
    if std::env::var("FAKE_CHILD").is_ok()
        && let Ok(me) = std::env::current_exe()
    {
        let _ = std::process::Command::new(me).arg("sleep").spawn();
    }
    println!("nxrs - use your own copy of the game");
    let lines = env_num("FAKE_LINES").max(3);
    let sleep = env_num("FAKE_SLEEP_MS");
    for i in 0..lines {
        println!("@progress\tcompile\t{}\t{lines}", i + 1);
        println!("compile unit {i}");
        let _ = std::io::stdout().flush();
        if sleep > 0 {
            std::thread::sleep(std::time::Duration::from_millis(sleep));
        }
    }
    if std::env::var("FAKE_FAIL").is_ok() {
        println!("@result\terror\tfailed on purpose");
        return 1;
    }
    let root = Path::new(&dir);
    if args.windows(2).any(|a| a[0] == "--target" && a[1] == "web") {
        return web_build(root, &name);
    }
    if args.windows(2).any(|a| a[0] == "--target" && a[1] == "ios") {
        return ios::build(
            root,
            &name,
            arg_after(args, "--sign"),
            arg_after(args, "--ios-layout"),
        );
    }
    // the same layout the launcher expects: the loader, code module, data folder and INI where its
    // model places them (macOS inside `<name>.app/Contents/MacOS`, elsewhere in the build folder)
    let game = nxrs_launcher::model::game::Game {
        build_dir: dir.clone(),
        output_name: name.clone(),
        ..Default::default()
    };
    let made = std::fs::create_dir_all(game.data_dir()).is_ok()
        && std::fs::create_dir_all(root.join(format!("{name}_build/gen"))).is_ok()
        && std::fs::write(game.executable(), b"fake build").is_ok()
        && std::fs::write(game.code_module(), b"fake module").is_ok()
        && std::fs::write(root.join(format!("{name}_build/gen/nxrs.gen.key")), b"k").is_ok()
        && std::fs::write(
            root.join(format!("{name}_build")).join(relink::RECORD),
            b"{}",
        )
        .is_ok()
        && std::fs::write(game.ini_path(), b"[Graphics]\nrenderer=vulkan\n").is_ok();
    println!("@result\tok\t{name}");
    if made { 0 } else { 1 }
}

/// `--target web`: a web folder as nxrs-build writes it (page, module, `build.json`, data folder).
fn web_build(root: &Path, name: &str) -> i32 {
    let json = format!(
        r#"{{"format":1,"kind":"nxrs-web","title":"{name}","entry":"index.html","data":"{name}_data"}}"#
    );
    let made = std::fs::create_dir_all(root.join(format!("{name}_data/romfs"))).is_ok()
        && std::fs::write(root.join(format!("{name}_data/romfs/a.bin")), b"0123456789").is_ok()
        && std::fs::write(root.join("index.html"), b"<!doctype html>fake page").is_ok()
        && std::fs::write(root.join("game.wasm"), b"\0asm fake").is_ok()
        && std::fs::write(root.join("build.json"), json).is_ok();
    println!("@result\tok\t{}", root.join("game.js").display());
    if made { 0 } else { 1 }
}

/// `shader-xlate <shaders>`: stdin is `u32 ctl length | ctl | code`; a code that is a 16-hex key is
/// "translated" (the ctl as its SPIR-V) into `<shaders>/live/<key>/spv/`, anything else refused.
fn shader_xlate(args: &[String]) -> i32 {
    use std::io::Read;
    let (Some(shaders), mut body) = (args.get(1), Vec::new()) else {
        return 2;
    };
    if std::io::stdin().read_to_end(&mut body).is_err() || body.len() < 4 {
        return 2;
    }
    let n = u32::from_le_bytes([body[0], body[1], body[2], body[3]]) as usize;
    let (ctl, code) = body[4..].split_at(n.min(body.len() - 4));
    let key = String::from_utf8_lossy(code).to_string();
    if key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        eprintln!("fake translator: refused {key}");
        return 1;
    }
    let dir = Path::new(shaders).join("live").join(&key).join("spv");
    let made = std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(dir.join(format!("{key}.spv")), ctl).is_ok()
        && std::fs::write(dir.join(format!("{key}.json")), b"{}").is_ok();
    println!("{key}");
    if made { 0 } else { 1 }
}

#[path = "fake_engine/card.rs"]
mod card;
#[path = "fake_engine/ios.rs"]
mod ios;
#[path = "fake_engine/psxrs.rs"]
mod psxrs;
#[path = "fake_engine/relink.rs"]
mod relink;
#[path = "fake_engine/running.rs"]
mod running;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if psxrs::named() {
        std::process::exit(psxrs::main(&args));
    }
    let code = match args.first().map(String::as_str) {
        // an engine whose contract answer never comes: the launcher must not ask (LAUNCH-ENGINES)
        Some("contract") => running::sleep(),
        Some("doctor") => running::doctor(),
        Some("ios-identities") => ios::identities(),
        Some("ios-resign") => ios::resign(args.get(1), arg_after(&args, "--sign")),
        Some("update-info") => update_info(&args),
        Some("dlc") if args.get(1).is_some_and(|a| a == "sync") => dlc_sync(&args),
        Some("build") => build(&args),
        Some("relink") => relink::relink(&args),
        Some("shader-xlate") => shader_xlate(&args),
        Some("smdh") => card::smdh(&args),
        Some("icon") => card::icon(&args),
        Some("pad-bridge") => running::pad_bridge(),
        Some("sleep") => running::sleep(),
        _ => 2,
    };
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}
