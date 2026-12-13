//! nxos-boot32: the headless boot of a 32-bit (AArch32) Switch program (A32-W5), a developer tool like boot3ds_os.
//!
//!     nxrs-build a32-build <game.nsp> --out <dir>      the Switch32 C compiled into <dir>\<module>.dll
//!     nxos-boot32 <dir> [--seconds 30]                 the boot, with the SVC trace in <dir>\trace.log
//!     nxos-boot32 --portable <folder.nxrsgame>        NSOs only; logs and scratch save under build/play
//!
//! The boot is the os layer's (`nxos::boot32`) without the graphics layer: it ends at `nvnBootstrapLoader`. The tool
//! waits for the main thread to end or for the time limit, then writes `boot32.log` (milestones, stops, SVC counts)
//! and exits. No window, no graphics. A game runs the same boot with graphics through its executable
//! (`nxrs-build build`, `nxfront32_main`).

use nxos::{boot32, hle32};
use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut seconds, mut plan_only) = (None, 30u64, false);
    let mut portable = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(seconds),
            "--plan" => plan_only = true,
            "--portable" => portable = true,
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: nxos-boot32 <dir from nxrs-build a32-build> [--seconds n] [--plan]\n       nxos-boot32 --portable <folder.nxrsgame> [--seconds n]");
        std::process::exit(2);
    };
    let r = if portable {
        portable_boot(&dir, seconds)
    } else if plan_only {
        plan_report(&dir).map(|text| print!("{text}"))
    } else {
        boot(&dir, seconds)
    };
    if let Err(e) = r {
        eprintln!("nxos-boot32: {e}");
        std::process::exit(1);
    }
    std::process::exit(0)
}

fn layout(dir: &Path) -> boot32::Layout {
    boot32::Layout {
        table: dir.join("a32.tsv"),
        exefs: dir.join("exefs"),
        data: dir.join("data"),
        save: std::env::var("NXOS_SAVE").map(PathBuf::from).unwrap_or_else(|_| dir.join("save")),
        trace: dir.join("trace.log"),
        graphics: false,
    }
}

fn boot(dir: &Path, seconds: u64) -> Result<(), String> {
    run(dir, seconds, layout(dir), boot32::Execution::Native)
}

fn portable_boot(root: &Path, seconds: u64) -> Result<(), String> {
    let dir = PathBuf::from(format!("build/play/usb-boot-{}", std::process::id()));
    std::fs::create_dir_all("build/play").map_err(|e| e.to_string())?;
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let mut l = layout(&dir);
    l.save = dir.join("save");
    l.data = root.join("data");
    l.exefs = l.data.join("exefs");
    let mode = if root.join("program").exists() {
        l.table = root.join("program/a32.tsv");
        boot32::Execution::Portable
    } else {
        l.table = root.join("code/a32.tsv");
        boot32::Execution::PortableLegacyTable
    };
    eprintln!("portable boot: diagnostics and scratch save: {}", dir.display());
    run(&dir, seconds, l, mode)
}

fn run(dir: &Path, seconds: u64, l: boot32::Layout, mode: boot32::Execution) -> Result<(), String> {
    let space = mode.space()?;
    boot32::start(space, &l, mode)?;
    let began = std::time::Instant::now();
    let ended = nxrt::a32::run::wait_done(std::time::Duration::from_secs(seconds));
    let log = boot32::summary(&format!("nxos-boot32 {}", dir.display()), ended.as_deref(), began.elapsed().as_secs_f64());
    eprint!("{log}");
    std::fs::write(dir.join("boot32.log"), &log).map_err(|e| e.to_string())?;
    Ok(())
}

/// `--plan`: the binding report, without loading or running: what of the registry the modules reach from 32-bit.
fn plan_report(dir: &Path) -> Result<String, String> {
    let read = |p: PathBuf| std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()));
    let table = String::from_utf8_lossy(&read(dir.join("a32.tsv"))?).into_owned();
    let mut files = vec![];
    for line in table.lines().filter(|l| !l.trim().is_empty() && !l.ends_with("\traw")) {
        let f: Vec<&str> = line.split('\t').collect();
        let base = u32::from_str_radix(f[1].trim_start_matches("0x"), 16).map_err(|e| format!("a32.tsv: {e}"))?;
        files.push((f[0].to_string(), base, read(dir.join("exefs").join(f[0]))?));
    }
    let l = layout(dir);
    nxos::boot::set_process(nxos::boot::Process {
        apple: None,
        data_dir: l.data.clone(),
        save_dir: l.save.clone(),
        display_version: "1.0.0".into(),
        modules: vec![],
    });
    let b = boot32::bind_names(&files, &[], false)?;
    let mut out = String::new();
    let (mut forced, mut forced_alias) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    let (mut hle, mut refused, mut fixes) = (0, vec![], 0);
    let mut aliased = vec![];
    for x in &b.binds {
        let (name64, _, kind) = b.index.entry(x.entry);
        match kind {
            nxos::hle::Kind::Force if x.aliased => {
                forced_alias.insert(name64.to_string());
            }
            nxos::hle::Kind::Force => {
                forced.insert(name64.to_string());
            }
            nxos::hle::Kind::Hle => hle += 1,
        }
        if x.aliased {
            aliased.push(format!("{} -> {name64}", x.name32));
        }
        let (a, why) = hle32::Adapter::new(&x.name32, name64);
        if let Some(why) = why {
            refused.push(format!("{}: {why}", x.name32));
        }
        if a.fixes() > 0 {
            fixes += 1;
        }
    }
    let forced_total = b.index.forced_names();
    out.push_str(&format!(
        "registry: {} forced names; reachable from 32-bit: {} ({} exact, {} through m/j l/i x aliasing)\n",
        forced_total,
        forced.len() + forced_alias.len(),
        forced.len(),
        forced_alias.len()
    ));
    out.push_str(&format!(
        "bound: {} names ({} take over a definition, {} host slots), {} HLE imports, {} with an output or input fix\n",
        b.binds.len(),
        b.binds.iter().filter(|x| x.how == hle32::How::TakeOver).count(),
        b.binds.iter().filter(|x| x.how == hle32::How::Slot).count(),
        hle,
        fixes
    ));
    out.push_str(&format!(
        "memcpy family: {}\n",
        b.natives.iter().map(|n| format!("{}{}", n.0, if n.2 { "" } else { " (import)" })).collect::<Vec<_>>().join(" ")
    ));
    out.push_str(&format!("\nsignatures the reader refuses (plain adapter): {}\n", refused.len()));
    for r in &refused {
        out.push_str(&format!("  {r}\n"));
    }
    out.push_str(&format!("\naliased names: {}\n", aliased.len()));
    for a in &aliased {
        out.push_str(&format!("  {a}\n"));
    }
    out.push_str(&format!("\nUNIMPL (strong imports nothing provides): {}\n", b.unimpl.len()));
    for u in &b.unimpl {
        out.push_str(&format!("  {u}\n"));
    }
    let members: Vec<String> = b
        .binds
        .iter()
        .filter_map(|x| {
            let q = nxos::mangle::parse(&x.name32).ok()?.name;
            hle32::is_member(&x.name32, &q).then_some(q)
        })
        .collect();
    out.push_str(&format!("\nmember functions (an implicit this in r0): {}\n", members.len()));
    for m in &members {
        out.push_str(&format!("  {m}\n"));
    }
    let mut names: Vec<&str> = b.binds.iter().map(|x| x.name32.as_str()).collect();
    names.sort_unstable();
    out.push_str(&format!("\nbound names: {}\n", names.len()));
    for n in names {
        out.push_str(&format!("  {n}\n"));
    }
    Ok(out)
}
