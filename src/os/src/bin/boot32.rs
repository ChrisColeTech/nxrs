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

use nxos::hle32;
use nxrt::a32::{self, code::CodeMap, run};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut seconds, mut plan_only) = (None, 30u64, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seconds" => seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(seconds),
            "--plan" => plan_only = true,
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: nxos-boot32 <dir from nxrs-build a32-build> [--seconds n] [--plan]");
        std::process::exit(2);
    };
    if plan_only {
        match plan_report(&dir) {
            Ok(text) => {
                print!("{text}");
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("nxos-boot32: {e}");
                std::process::exit(1);
            }
        }
    }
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
    // a raw image's symbols (the fixture): <name>.sym (address, name)
    let mut raw_symbols = vec![];
    for (name, _, _) in &raws {
        let syms = String::from_utf8_lossy(&read(dir.join(format!("{name}.sym")))?).into_owned();
        for l in syms.lines() {
            if let Some((a, n)) = l.split_once('\t') {
                if let Ok(a) = u32::from_str_radix(a.trim_start_matches("0x"), 16) {
                    raw_symbols.push((n.to_string(), a));
                }
            }
        }
    }
    // the os layer's host functions on the modules' names (hle32); imports that bind to the host get host slots
    let raw_names: Vec<String> = raw_symbols.iter().map(|s| s.0.clone()).collect();
    let bound = bind_names(dir, &files, &raw_names)?;
    let mut slots: HashMap<String, u32> = HashMap::new();
    let slot_names = bound
        .binds
        .iter()
        .filter(|b| b.how == hle32::How::Slot)
        .map(|b| b.name32.clone())
        .chain(bound.natives.iter().filter(|n| !n.2).map(|n| n.0.clone()))
        .chain(bound.unimpl.iter().cloned());
    for n in slot_names {
        let next = slots.len();
        slots.entry(n).or_insert_with(|| run::host_slot(next));
    }
    let mut loaded = a32::load_with(space, &files, &|s| slots.get(&s.name).copied())?;
    // a raw image (the fixture): loaded as it is
    for (name, base, bytes) in &raws {
        loaded.modules.push(a32::load_raw(space, name, *base, bytes)?);
    }
    loaded.symbols.extend(raw_symbols);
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
    // the host calls: a forced name's definition is taken over, an import reaches its slot; every one through its
    // AAPCS32 adapter (hle32)
    let mut hosts = vec![];
    for b in &bound.binds {
        let (name64, f, _) = bound.index.entry(b.entry);
        let at = match b.how {
            hle32::How::TakeOver => loaded.symbols.get(&b.name32).copied(),
            hle32::How::Slot => slots.get(&b.name32).copied(),
        };
        let Some(address) = at else { continue };
        let (adapter, _) = hle32::Adapter::new(&b.name32, name64);
        hosts.push(run::HostEntry { name: b.name32.clone(), address, call: hle32::host_call(adapter, f) });
    }
    for (name, kind, defined) in &bound.natives {
        let at = if *defined { loaded.symbols.get(name).copied() } else { slots.get(name).copied() };
        if let Some(address) = at {
            hosts.push(run::HostEntry { name: name.clone(), address, call: hle32::helper_call(name, *kind) });
        }
    }
    for name in &bound.unimpl {
        if let Some(&address) = slots.get(name) {
            hosts.push(run::HostEntry { name: name.clone(), address, call: hle32::unimpl(name) });
        }
    }
    // the NVN entry: where this boot ends (the graphics layer's procs on AAPCS32 are A32-W8)
    if let Some(&address) = loaded.symbols.get("nvnBootstrapLoader") {
        let call: run::HostCall = Box::new(|fr: &mut run::Frame32| {
            // SAFETY: the frame's own thread; r0 is the guest's name string
            let name = nxos::guest::cstr(unsafe { fr.r()[0] } as u64, 128);
            fr.stop(format!("nvnBootstrapLoader(\"{name}\") reached: NVN on AAPCS32 is A32-W8"));
        });
        hosts.push(run::HostEntry { name: "nvnBootstrapLoader".into(), address, call });
    }
    eprintln!(
        "[a32] host calls: {} bound ({} taking over a definition, {} through aliasing), {} run-time helpers (memcpy family, division), {} UNIMPL stubs",
        bound.binds.len(),
        bound.binds.iter().filter(|b| b.how == hle32::How::TakeOver).count(),
        bound.binds.iter().filter(|b| b.aliased).count(),
        bound.natives.len(),
        bound.unimpl.len()
    );
    nxos::hle::set_symbol_map(loaded.symbols.iter().map(|(n, a)| (n.clone(), *a as u64)).collect());
    let milestones = hosts.iter().map(|h| h.name.clone()).filter(|n| MILESTONES.iter().any(|m| n.contains(m))).collect();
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
        returns: vec![],
        symbols: {
            let mut s: Vec<(u32, String)> = loaded.symbols.iter().map(|(n, a)| (*a & !1, n.clone())).collect();
            s.sort();
            s
        },
        milestones,
    };
    eprintln!(
        "[a32] start {:#010x}; DT_INIT {}; watched {}",
        boot.start,
        boot.inits.iter().map(|(n, a)| format!("{n} {a:#010x}")).collect::<Vec<_>>().join(", "),
        boot.watch.iter().map(|(n, a)| format!("{n} {a:#010x}")).collect::<Vec<_>>().join(", ")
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
    let missed = run::install(code, &readable, &writable, boot, hosts);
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
    log.push_str("\nhost calls (32-bit name: calls):\n");
    for (n, c) in run::host_calls() {
        log.push_str(&format!("  {n}: {c}\n"));
    }
    log.push_str("\ngaps (UNIMPL):\n");
    for (kind, what, n) in nxos::log::gaps() {
        log.push_str(&format!("  {kind:?} {what}: {n}\n"));
    }
    eprint!("{log}");
    std::fs::write(dir.join("boot32.log"), &log).map_err(|e| e.to_string())?;
    Ok(())
}

/// Host calls whose first call is a boot milestone (W7's proof list).
const MILESTONES: &[&str] = &[
    "2fs8MountRom",
    "2fs8OpenFile",
    "2fs8ReadFile",
    "2fs13MountSaveData",
    "2fs15EnsureSaveData",
    "3hid14InitializeNpad",
    "3hid22SetSupportedNpadIdType",
    "2vi10Initialize",
    "2vi18OpenDefaultDisplay",
    "2vi11CreateLayer",
    "nvnBootstrapLoader",
];

/// The os layer's host functions bound to the modules' names (hle32).
struct Bound {
    index: hle32::Index,
    binds: Vec<hle32::Bind>,
    /// (name, kind, a module defines it)
    natives: Vec<(String, hle32::Helper, bool)>,
    unimpl: Vec<String>,
}

/// Sets the process (the data folder a32-build staged beside the modules, a save folder beside it), registers
/// everything the 64-bit boot registers, and binds it to the modules' names.
fn bind_names(dir: &Path, files: &[(String, u32, Vec<u8>)], raw_names: &[String]) -> Result<Bound, String> {
    let save = std::env::var("NXOS_SAVE").map(PathBuf::from).unwrap_or_else(|_| dir.join("save"));
    nxos::boot::set_process(nxos::boot::Process {
        data_dir: dir.join("data"),
        save_dir: save,
        display_version: "1.0.0".into(),
        modules: vec![],
    });
    // the services' registrations; not the NVN layer's (`nvn::finish_registration` starts the graphics device and
    // its window: NVN on AAPCS32 is A32-W8, and this tool runs headless)
    let mut reg = nxos::hle::Registry::default();
    nxos::services::register(&mut reg);
    // the nv driver glue under NVN (recording only, no device)
    nxos::nvn::nv::register_nv(&mut reg);
    let index = hle32::Index::new(&reg);
    let (mut defined, imports) = a32::names(files)?;
    defined.extend(raw_names.iter().cloned());
    let (mut binds, mut unimpl) = hle32::plan(&index, &defined, &imports);
    let mut natives = vec![];
    for (name, kind) in hle32::helpers() {
        let d = defined.iter().any(|n| n == name);
        if d || imports.iter().any(|i| i.0 == name) {
            natives.push((name.to_string(), kind, d));
        }
    }
    binds.retain(|b| !natives.iter().any(|n| n.0 == b.name32));
    unimpl.retain(|u| !natives.iter().any(|n| n.0 == *u));
    Ok(Bound { index, binds, natives, unimpl })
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
    let b = bind_names(dir, &files, &[])?;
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
    let mut names: Vec<&str> = b.binds.iter().map(|x| x.name32.as_str()).collect();
    names.sort_unstable();
    out.push_str(&format!("\nbound names: {}\n", names.len()));
    for n in names {
        out.push_str(&format!("  {n}\n"));
    }
    Ok(out)
}
