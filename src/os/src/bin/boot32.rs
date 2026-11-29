//! nxos-boot32: the headless boot of a 32-bit (AArch32) Switch program (A32-W5), a developer tool like boot3ds_os.
//!
//!     nxrs-build a32-build <game.nsp> --out <dir>      the Switch32 C compiled into <dir>\<module>.dll
//!     nxos-boot32 <dir> [--seconds 30]                 the boot, with the SVC trace in <dir>\trace.log
//!
//! The os layer is set up as a game's boot sets it up (the title's profile, os's SVC handlers, its memory on the
//! runtime's space), but on the 32-bit space (`nxrt::a32::space`); the modules are loaded and relocated, their code
//! libraries loaded, and the main thread runs nn::init::Start with the two callbacks (nxrt `a32::run`). The tool
//! waits for the main thread to end or for the time limit, then writes `boot32.log` (milestones, stops, SVC counts)
//! and exits. No window, no graphics.

use nxrt::a32::{self, code::CodeMap, run};
use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut seconds) = (None, 30u64);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(seconds),
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: nxos-boot32 <dir from nxrs-build a32-build> [--seconds n]");
        std::process::exit(2);
    };
    match boot(&dir, seconds) {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("nxos-boot32: {e}");
            std::process::exit(1);
        }
    }
}

fn boot(dir: &Path, seconds: u64) -> Result<(), String> {
    let read = |p: PathBuf| std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()));
    let table = String::from_utf8_lossy(&read(dir.join("a32.tsv"))?).into_owned();
    // main.npdm (a game's; the fixture has none: program 0, the default main thread)
    let npdm = read(dir.join("exefs").join("main.npdm")).ok();
    let id = npdm.as_deref().and_then(nxrt::process::npdm_program_id).unwrap_or(0);
    nxrt::process::set_program(nxrt::process::Program { program_id: id });
    let prof = nxos::profile::set(nxos::profile::Profile::load(npdm.as_deref(), None));
    nxos::svc::install();
    eprintln!(
        "[a32] {} ({:016X}): pool {:#x}, counter {} Hz, core mask {:#x}",
        prof.name, prof.program_id, prof.pool, prof.tick_hz, prof.core_mask
    );
    let mut space = a32::space()?;
    // the pool a 32-bit process sees: at most what its heap region holds beside the memory in use. nninitStartup
    // sets the heap to (TotalMemorySize - UsedMemorySize) & ~2 MiB (NSMBU: 0xc9400000 of the 3285 MB pool), and the
    // identity layout's heap region is 0x7fe00000 (the low 2 GiB hold code, stacks, TLS and Windows' shared page)
    let pool = prof.pool.min(space.heap.size + prof.used_beside_heap);
    space.pool = pool;
    let space: &'static nxrt::mem::Space = Box::leak(Box::new(space));
    nxos::mem::init(
        space,
        nxos::mem::Figures { pool, used_beside_heap: prof.used_beside_heap, sys_resource: prof.sys_resource },
    );
    eprintln!("[a32] pool {pool:#x} (the heap region {:#x} beside {:#x} in use)", space.heap.size, prof.used_beside_heap);
    nxos::mem::install_fault_handler();

    // the modules and their code
    let (mut files, mut raws) = (vec![], vec![]);
    let mut code = CodeMap::default();
    for line in table.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let (name, base, lib, raw) = match f[..] {
            [name, base, lib] => (name, base, lib, false),
            [name, base, lib, "raw"] => (name, base, lib, true),
            _ => return Err(format!("a32.tsv: {line}")),
        };
        let base = u32::from_str_radix(base.trim_start_matches("0x"), 16).map_err(|e| format!("a32.tsv: {e}"))?;
        let bytes = read(dir.join("exefs").join(name))?;
        if raw {
            raws.push((name.to_string(), base, bytes));
        } else {
            files.push((name.to_string(), base, bytes));
        }
        code.load(name, &dir.join(lib))?;
    }
    let mut loaded = a32::load(space, &files)?;
    // a raw image (the fixture): loaded as it is, its symbols from <name>.sym (address, name)
    for (name, base, bytes) in &raws {
        loaded.modules.push(a32::load_raw(space, name, *base, bytes)?);
        let syms = String::from_utf8_lossy(&read(dir.join(format!("{name}.sym")))?).into_owned();
        for l in syms.lines() {
            if let Some((a, n)) = l.split_once('\t') {
                if let Ok(a) = u32::from_str_radix(a.trim_start_matches("0x"), 16) {
                    loaded.symbols.insert(n.to_string(), a);
                }
            }
        }
    }
    for (name, n) in &code.libraries {
        eprintln!("[a32] {name}: {n} code entries");
    }
    eprintln!(
        "[a32] loaded {}; {} relocations; unresolved imports: {}",
        loaded.modules.iter().map(|m| format!("{} {:#x}+{:#x}", m.name, m.base, m.size)).collect::<Vec<_>>().join(", "),
        loaded.relocations,
        if loaded.unresolved.is_empty() { "none".to_string() } else { loaded.unresolved.join(" ") }
    );
    let sym = |n: &str| loaded.symbols.get(n).copied().ok_or_else(|| format!("the modules do not define {n}"));
    let mut watch = vec![];
    for n in ["nninitStartup", "nnMain", "nninitInitializeSdkModule", "nnosInitialize", "_init_libc0", "_init_libc1", "_init_libc2"] {
        if let Ok(a) = sym(n) {
            watch.push((n.to_string(), a));
        }
    }
    // os's init takeovers (services/sdkinit.rs): argument-less functions that return at once on the host, the same
    // names in a 32-bit SDK (no size_t or long in them); os's other takeovers need the AAPCS32 reader (W7)
    let mut reg = nxos::hle::Registry::default();
    nxos::services::sdkinit::register(&mut reg);
    let returns: Vec<(String, u32)> = reg.names().filter_map(|n| sym(n).ok().map(|a| (n.to_string(), a))).collect();
    let boot = run::Boot {
        start: sym("_ZN2nn4init5StartEjjPFvvES2_")?,
        // DT_INIT of each module; a raw image (the fixture) names its own as `_init`
        inits: loaded
            .modules
            .iter()
            .filter_map(|m| {
                let raw = raws.iter().any(|r| r.0 == m.name);
                let init = if raw { loaded.symbols.get("_init").copied() } else { m.init() };
                init.map(|a| (m.name.clone(), a))
            })
            .collect(),
        watch,
        returns: returns.clone(),
        symbols: {
            let mut s: Vec<(u32, String)> = loaded.symbols.iter().map(|(n, a)| (*a & !1, n.clone())).collect();
            s.sort();
            s
        },
    };
    eprintln!(
        "[a32] start {:#010x}; DT_INIT {}; watched {}",
        boot.start,
        boot.inits.iter().map(|(n, a)| format!("{n} {a:#010x}")).collect::<Vec<_>>().join(", "),
        boot.watch.iter().map(|(n, a)| format!("{n} {a:#010x}")).collect::<Vec<_>>().join(", ")
    );
    eprintln!(
        "[a32] init takeovers (return at once): {}",
        returns.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(" ")
    );
    // identity pages: the module images (text and rodata read-only), the stack, kernel and heap regions
    use a32::regions::*;
    let mut readable = vec![(STACK_BASE, STACK_END - STACK_BASE), (KERNEL_BASE, KERNEL_END - KERNEL_BASE), (HEAP_BASE, HEAP_END - HEAP_BASE)];
    let mut writable = readable.clone();
    for m in &loaded.modules {
        readable.push((m.base as u64, m.size as u64));
        writable.push((m.base as u64 + m.image.data.0, m.size as u64 - m.image.data.0));
    }
    run::set_trace_file(&dir.join("trace.log")).map_err(|e| e.to_string())?;
    let missed = run::install(code, &readable, &writable, boot);
    if !missed.is_empty() {
        eprintln!("[a32] takeovers with no generated function at their address: {}", missed.join(" "));
    }

    // the kernel, the counter's rate, the main thread at the boot
    let k = nxrt::kernel::init(space);
    nxos::svc::set_tick_hz(prof.tick_hz);
    let (prio, core, stack_size) = nxrt::loader::npdm_main_thread(npdm.as_deref());
    let stack = space.alloc_stack(stack_size)?;
    let top = stack + nxrt::mem::align_up(stack_size, nxrt::mem::PAGE);
    eprintln!("[a32] main thread: priority {prio}, core {core}, stack {stack:#x}+{stack_size:#x}");
    k.create_main(run::BOOT as u64, top, prio, core);
    let began = std::time::Instant::now();
    let ended = run::wait_done(std::time::Duration::from_secs(seconds));
    let (counts, reached, stops) = run::summary();
    let mut log = format!("nxos-boot32 {}\n", dir.display());
    log.push_str(&format!(
        "main thread: {} after {:.1}s\n\nreached:\n",
        ended.as_deref().unwrap_or("still running at the time limit"),
        began.elapsed().as_secs_f64()
    ));
    for r in &reached {
        log.push_str(&format!("  {r}\n"));
    }
    log.push_str("\nthread stops:\n");
    for s in &stops {
        log.push_str(&format!("  {s}\n"));
    }
    log.push_str("\nsvcs:\n");
    for (n, c) in &counts {
        let name = a32::svc::row(*n).map_or("UNKNOWN", |r| r.name);
        log.push_str(&format!("  {n:#04x} {name}: {c}\n"));
    }
    eprint!("{log}");
    std::fs::write(dir.join("boot32.log"), &log).map_err(|e| e.to_string())?;
    Ok(())
}
