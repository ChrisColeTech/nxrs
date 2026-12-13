//! The boot of a 32-bit (AArch32) Switch program (A32-W5/W7/W8): a game's (`nxfront32_main`, with the graphics layer
//! on the real device) and the headless developer boot's (`nxos-boot32`, no graphics: it ends at
//! `nvnBootstrapLoader`).
//!
//! The os layer is set up as the 64-bit boot sets it up (the title's profile, os's SVC handlers, its memory, the
//! virtual cores), but on the 32-bit space (`nxrt::a32::space`, identity in the low 4 GiB); the modules are loaded and
//! relocated, their code libraries loaded (`a32.tsv`: module, base, library, [raw]), the registry's host functions
//! bound to the modules' 32-bit names through their AAPCS32 adapters (`hle32`), every NVN proc given a host slot
//! for its 32-bit wrapper, and the main thread runs nn::init::Start with the two callbacks (nxrt `a32::run`).

use crate::hle32;
use nxrt::a32::{self, code::CodeMap, run};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
mod portable;
static READ_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn read_only_data() -> bool {
    READ_ONLY.load(std::sync::atomic::Ordering::Acquire)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Execution {
    Native,
    Portable,
    /// Developer runner only: ignore the library column in an existing Mac export.
    PortableLegacyTable,
}

impl Execution {
    /// Reserve before graphics starts. Portable boots must never create a
    /// file-backed guest window, including under iOS memory pressure.
    pub fn space(self) -> Result<nxrt::mem::Space, String> {
        match self {
            Self::Native => a32::space(),
            Self::Portable | Self::PortableLegacyTable => a32::portable_space(),
        }
    }
}

/// Where a 32-bit program's files are.
pub struct Layout {
    /// `a32.tsv`; the code libraries it names are relative to its folder
    pub table: PathBuf,
    pub exefs: PathBuf,
    /// the os layer's data folder (RomFS, control.nacp, profile.tsv)
    pub data: PathBuf,
    pub save: PathBuf,
    /// the SVC and host-call trace
    pub trace: PathBuf,
    /// the graphics layer on the device (a game run); without it the boot ends at `nvnBootstrapLoader`
    pub graphics: bool,
}

/// Host slots kept for NVN names the graphics layer does not implement (the logging stub's).
const SPARE_NVN: usize = 256;

/// NVN proc name -> its host slot (the 32-bit wrapper's), and the spare slots handed out to unknown names.
struct NvnSlots {
    known: HashMap<&'static str, u32>,
    spare: Vec<u32>,
    given: Mutex<Vec<(u32, String)>>,
}
static NVN: OnceLock<NvnSlots> = OnceLock::new();

/// nvnBootstrapLoader / nvnDeviceGetProcAddress on a 32-bit program: the host slot of `name`'s 32-bit wrapper, or a
/// spare slot with the logging stub for a name graphics does not implement.
fn resolve32(name: &str) -> u64 {
    let Some(s) = NVN.get() else { return 0 };
    if !name.starts_with("nvn") {
        crate::log!("[RED] NVN proc lookup of {name:?}");
        return 0;
    }
    if let Some(&a) = s.known.get(name) {
        return a as u64;
    }
    let mut g = s.given.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((a, _)) = g.iter().find(|(_, n)| n == name) {
        return *a as u64;
    }
    match s.spare.get(g.len()) {
        Some(&a) => {
            g.push((a, name.to_string()));
            a as u64
        }
        None => {
            crate::log!("[RED] NVN: no spare host slot left for {name}");
            0
        }
    }
}

/// The spare slot's name, once handed out.
fn spare_name(a: u32) -> String {
    NVN.get()
        .and_then(|s| {
            let g = s.given.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            g.iter().find(|(x, _)| *x == a).map(|(_, n)| n.clone())
        })
        .unwrap_or_else(|| format!("nvn spare slot {a:#x}"))
}

/// `NXGFX_A32_CALLERS=<prefix>` (a diagnostic): whether a proc's callers are logged — its name starts with the
/// prefix (`nvnTexture` takes the texture, view, builder and pool procs; a full name takes one proc). An empty
/// prefix asks for nothing. A32-TARGETS found the game's texture-moving code with it: the call sites of
/// nvnTextureInitialize, Compare, Finalize and nvnTexturePoolRegisterTexture were four neighbouring functions.
fn callers_wanted(prefix: Option<&str>, name: &str) -> bool {
    prefix.is_some_and(|p| !p.is_empty() && name.starts_with(p))
}

/// Whether this (proc, caller) pair is seen for the first time (`NXGFX_A32_CALLERS`: one line per pair).
fn callers_first(name: &'static str, lr: u32) -> bool {
    static SEEN: Mutex<Option<std::collections::HashSet<(&'static str, u32)>>> = Mutex::new(None);
    SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Default::default).insert((name, lr))
}

/// The NVN object guard (`NXGFX_A32_GUARD`, a diagnostic for AARCH32-PLAN §2.6's in-place-offset risk): the host's
/// NVN objects live in the game's memory; a 32-bit SDK's inlined code may touch them at its own offsets.
/// - `1` (game writes): after each call on an object (r0) its bytes, as far as the host's layout goes, are kept; at
///   the next call they are compared, and each changed byte range is logged once per kind and offset with the caller.
/// - `hostwrite` (host writes, docs/46 F2): the object's bytes are kept before each call and compared after it, and
///   each range the host's own proc wrote is logged once per kind, proc and offset — the bytes the host owns.
/// - `all`: both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Guarded {
    kind: &'static str,
    size: usize,
}

/// What the guard watches (`NXGFX_A32_GUARD`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GuardMode {
    game: bool,
    host: bool,
}

fn guard_mode(v: Option<&str>) -> Option<GuardMode> {
    match v? {
        "1" => Some(GuardMode { game: true, host: false }),
        "hostwrite" => Some(GuardMode { game: false, host: true }),
        "all" => Some(GuardMode { game: true, host: true }),
        _ => None,
    }
}

/// The object a proc acts on is its first argument (r0); its kind is the type its name carries, the longest name
/// first: `nvnTextureView*` acts on a texture view (16 bytes, often on the game's stack), `nvnTexturePool*` on a
/// descriptor pool, `nvnTexture*` on a texture (docs/46 F2: the prefix match once filed all three as textures).
/// Builders are not watched (their state is the host's at Initialize).
fn guarded_kind(name: &str) -> Option<Guarded> {
    use core::mem::size_of;
    use nxgfx::nvn::obj::*;
    // longest family first, so a family that is a prefix of another (Texture / TextureView) never takes its procs
    let families: [(&str, Option<(&'static str, usize)>); 23] = [
        ("CommandBuffer", Some(("NVNcommandBuffer", size_of::<cmd_t>()))),
        ("MemoryPoolBuilder", None),
        ("SamplerBuilder", None),
        ("TextureBuilder", None),
        ("ProgramBuilder", None),
        ("WindowBuilder", None),
        ("BufferBuilder", None),
        ("DeviceBuilder", None),
        ("EventBuilder", None),
        ("QueueBuilder", None),
        ("SamplerPool", Some(("NVNsamplerPool", size_of::<dpool_t>()))),
        ("TexturePool", Some(("NVNtexturePool", size_of::<dpool_t>()))),
        ("TextureView", Some(("NVNtextureView", size_of::<view_t>()))),
        ("MemoryPool", Some(("NVNmemoryPool", size_of::<pool_t>()))),
        ("Texture", Some(("NVNtexture", size_of::<tex_t>()))),
        ("Sampler", Some(("NVNsampler", size_of::<samp_t>()))),
        ("Program", Some(("NVNprogram", size_of::<prog_t>()))),
        ("Buffer", Some(("NVNbuffer", size_of::<buf_t>()))),
        ("Device", Some(("NVNdevice", size_of::<dev_t>()))),
        ("Window", Some(("NVNwindow", size_of::<win_t>()))),
        ("Event", Some(("NVNevent", size_of::<ev_t>()))),
        ("Queue", Some(("NVNqueue", size_of::<queue_t>()))),
        ("Sync", Some(("NVNsync", size_of::<sync_t>()))),
    ];
    let rest = name.strip_prefix("nvn")?;
    for (family, kind) in families {
        let Some(verb) = rest.strip_prefix(family) else { continue };
        // the family ends where the verb starts (`nvnTextureGetWidth`, not a longer type's name)
        if !verb.starts_with(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        return kind.map(|(kind, size)| Guarded { kind, size });
    }
    None
}

/// The byte ranges `[start, end)` where `a` and `b` differ.
fn changed_ranges(a: &[u8], b: &[u8]) -> Vec<(usize, usize)> {
    let n = a.len().min(b.len());
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if a[i] == b[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && a[i] != b[i] {
            i += 1;
        }
        out.push((start, i));
    }
    out
}

/// Kept bytes per (kind, object): a view and a texture may share an address on the game's stack at different times.
static GUARD: Mutex<Option<HashMap<(&'static str, u32), Vec<u8>>>> = Mutex::new(None);

/// The full byte image of the first object of each kind, before and after the game's own writes: the 32-bit SDK's
/// layout to map the host's fields against (`NXGFX_A32_GUARD_DUMP=<path>`).
static DUMP_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static DUMPED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn dump_path() -> Option<&'static PathBuf> {
    DUMP_PATH
        .get_or_init(|| {
            std::env::var("NXGFX_A32_GUARD_DUMP")
                .ok()
                .map(PathBuf::from)
        })
        .as_ref()
}

unsafe fn guard_dump(k: Guarded, obj: u32, before: &[u8], now: &[u8]) {
    let Some(p) = dump_path() else { return };
    let mut d = DUMPED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if d.len() > 24 {
        return;
    }
    let key = format!("{} {obj:#x}", k.kind);
    if d.iter().any(|s| *s == key) {
        return;
    }
    d.push(leak_key(&key));
    let text = format!(
        "{} {obj:#x} {} bytes\n before: {}\n after:  {}\n",
        k.kind,
        k.size,
        before.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        now.iter().map(|b| format!("{b:02x}")).collect::<String>(),
    );
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = f.write_all(text.as_bytes());
    }
    crate::log!("a32 guard dump: {} {obj:#x} -> {}", k.kind, p.display());
}

/// The dump log's keys outlive the run's map (`DUMPED` holds them).
fn leak_key(s: &str) -> &'static str {
    static LEAKED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut v = LEAKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    v.push(leaked);
    leaked
}

/// The object's bytes as far as the host's layout goes, when they are mapped.
unsafe fn guard_bytes(k: Guarded, obj: u32) -> Option<Vec<u8>> {
    if obj == 0 || !run::mapped(obj, k.size as u32, false) {
        return None;
    }
    Some(core::slice::from_raw_parts(nxrt::a32::host_of(obj as u64) as *const u8, k.size).to_vec())
}

/// `hostwrite`: the ranges the host's own proc wrote into the object (its bytes before the call against after it),
/// once per kind, proc and offset — the evidence for which bytes the host owns on the 32-bit lane (docs/46 F2/F6).
unsafe fn guard_host_writes(k: Guarded, obj: u32, name: &'static str, before: &[u8]) {
    let Some(after) = guard_bytes(k, obj) else { return };
    for (start, end) in changed_ranges(before, &after) {
        static SAID: Mutex<Vec<(&'static str, &'static str, usize)>> = Mutex::new(Vec::new());
        let mut s = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !s.contains(&(k.kind, name, start)) {
            s.push((k.kind, name, start));
            crate::log!(
                "[RED] a32 guard hostwrite: {} {obj:#x} +{start:#x}..+{end:#x} written by the host in {name} ({:02x?} -> {:02x?})",
                k.kind,
                &before[start..end],
                &after[start..end]
            );
        }
    }
}

unsafe fn guard_snapshot(k: Guarded, obj: u32, name: &str) {
    if obj == 0 || !run::mapped(obj, k.size as u32, false) {
        return;
    }
    let mut g = GUARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let m = g.get_or_insert_with(HashMap::new);
    if name.ends_with("Finalize") {
        m.remove(&(k.kind, obj));
    } else {
        m.insert(
            (k.kind, obj),
            core::slice::from_raw_parts(nxrt::a32::host_of(obj as u64) as *const u8, k.size).to_vec(),
        );
    }
}

unsafe fn guard_check(k: Guarded, obj: u32, name: &str, lr: u32) {
    if obj == 0 || name.ends_with("Initialize") || !run::mapped(obj, k.size as u32, false) {
        return;
    }
    let g = GUARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(before) = g.as_ref().and_then(|m| m.get(&(k.kind, obj))) else { return };
    let now = core::slice::from_raw_parts(nxrt::a32::host_of(obj as u64) as *const u8, k.size);
    let ranges = changed_ranges(before, now);
    if !ranges.is_empty() {
        guard_dump(k, obj, before, now);
    }
    for (start, i) in ranges {
        static SAID: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());
        let mut s = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !s.contains(&(k.kind, start)) {
            s.push((k.kind, start));
            crate::log!(
                "[RED] a32 guard: {} {obj:#x} +{start:#x}..+{i:#x} changed outside the host since its last call ({:02x?} -> {:02x?}), seen at {name} from lr {lr:#010x}",
                k.kind,
                &before[start..i],
                &now[start..i]
            );
        }
    }
}

/// Boots the program on `space` (reserved by the caller, before anything else took the low 4 GiB): installs the
/// process and starts its main thread; returns once it runs.
pub fn boot(space: nxrt::mem::Space, l: &Layout) -> Result<(), String> {
    start(space, l, Execution::Native)
}

pub fn start(space: nxrt::mem::Space, l: &Layout, execution: Execution) -> Result<(), String> {
    crate::log::secs();
    let portable = execution != Execution::Native;
    READ_ONLY.store(portable, std::sync::atomic::Ordering::Release);
    let read = |p: PathBuf| {
        if portable {
            portable::read(&p, 1 << 20)
        } else {
            std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))
        }
    };
    let table = if portable {
        String::new()
    } else {
        String::from_utf8_lossy(&read(l.table.clone())?).into_owned()
    };
    let libs = l.table.parent().map(PathBuf::from).unwrap_or_default();
    // main.npdm (a game's; the fixture has none: program 0, the default main thread)
    let npdm = read(l.exefs.join("main.npdm")).ok();
    let id = npdm.as_deref().and_then(nxrt::process::npdm_program_id).unwrap_or(0);
    nxrt::process::set_program(nxrt::process::Program { program_id: id });
    let over = read(l.data.join("profile.tsv")).ok().and_then(|b| String::from_utf8(b).ok());
    let prof = crate::profile::set(crate::profile::Profile::load(npdm.as_deref(), over.as_deref()));
    crate::svc::install();
    crate::log!(
        "{} ({:016X}), a 32-bit program: pool {:#x}, counter {} Hz, core mask {:#x}",
        prof.name,
        prof.program_id,
        prof.pool,
        prof.tick_hz,
        prof.core_mask
    );
    crate::input::rumble::set_program(prof.program_id);
    let mut space = space;
    // the pool a 32-bit process sees: at most what its heap region holds beside the memory in use. nninitStartup
    // sets the heap to (TotalMemorySize - UsedMemorySize) & ~2 MiB (NSMBU: 0xc9400000 of the 3285 MB pool), and the
    // identity layout's heap region is 0x7fe00000 (the low 2 GiB hold code, stacks, TLS and Windows' shared page)
    let pool = prof.pool.min(space.heap.size + prof.used_beside_heap);
    space.pool = pool;
    let space: &'static nxrt::mem::Space = Box::leak(Box::new(space));
    crate::mem::init(
        space,
        crate::mem::Figures { pool, used_beside_heap: prof.used_beside_heap, sys_resource: prof.sys_resource },
    );
    crate::log!("a32: pool {pool:#x} (the heap region {:#x} beside {:#x} in use)", space.heap.size, prof.used_beside_heap);
    crate::mem::install_fault_handler();

    // the modules and their code
    let (mut files, mut raws) = (vec![], vec![]);
    let mut code = CodeMap::default();
    if portable {
        files = portable::files(l, execution == Execution::PortableLegacyTable)?;
        crate::log!("a32: portable execution from {} (original NSOs)", l.table.display());
    }
    for line in table.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let (name, base, lib, raw) = match f[..] {
            [name, base, lib] => (name, base, lib, false),
            [name, base, lib, "raw"] => (name, base, lib, true),
            _ => return Err(format!("a32.tsv: {line}")),
        };
        let base = u32::from_str_radix(base.trim_start_matches("0x"), 16).map_err(|e| format!("a32.tsv: {e}"))?;
        // a Windows-written table's separators: the reader joins on this host
        let lib = lib.replace('\\', "/");
        let bytes = read(l.exefs.join(name))?;
        if raw {
            raws.push((name.to_string(), base, bytes));
        } else {
            files.push((name.to_string(), base, bytes));
        }
        code.load(name, &libs.join(lib))?;
    }
    // a raw image's symbols (the fixture): <name>.sym (address, name) beside the table
    let mut raw_symbols = vec![];
    for (name, _, _) in &raws {
        let syms = String::from_utf8_lossy(&read(libs.join(format!("{name}.sym")))?).into_owned();
        for line in syms.lines() {
            if let Some((a, n)) = line.split_once('\t') {
                if let Ok(a) = u32::from_str_radix(a.trim_start_matches("0x"), 16) {
                    raw_symbols.push((n.to_string(), a));
                }
            }
        }
    }
    let version = read(l.data.join("control.nacp")).ok().and_then(|n| crate::boot::nacp_version(&n));
    match &version {
        Some(v) => crate::log!("title: version {v} (control.nacp)"),
        None => crate::log!("title: no version (no control.nacp in {})", l.data.display()),
    }
    crate::boot::set_process(crate::boot::Process {
        apple: None,
        data_dir: l.data.clone(),
        save_dir: l.save.clone(),
        display_version: version.unwrap_or_else(|| "1.0.0".into()),
        modules: vec![],
    });
    // the os layer's host functions on the modules' names (hle32); imports that bind to the host get host slots
    let raw_names: Vec<String> = raw_symbols.iter().map(|s| s.0.clone()).collect();
    let bound = bind_names(&files, &raw_names, l.graphics)?;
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
    if portable {
        code = CodeMap::portable(&loaded.modules);
    }
    for (name, base, bytes) in &raws {
        loaded.modules.push(a32::load_raw(space, name, *base, bytes)?);
    }
    loaded.symbols.extend(raw_symbols);
    for (name, n) in &code.libraries {
        crate::log!("a32: {name}: {n} code entries");
    }
    crate::log!(
        "a32: loaded {}; {} relocations; unresolved imports: {}",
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
    // NVN: every proc's 32-bit wrapper at a host slot after the others, the spare slots after them
    if l.graphics {
        let mut next = slots.len();
        let mut take = || {
            next += 1;
            run::host_slot(next - 1)
        };
        let mut known = HashMap::new();
        let switch = std::env::var("NXGFX_A32_GUARD").ok();
        let mode = guard_mode(switch.as_deref());
        if let Some(m) = mode {
            crate::log!(
                "a32: NVN object guard on (NXGFX_A32_GUARD={}): {}",
                switch.as_deref().unwrap_or_default(),
                match (m.game, m.host) {
                    (true, false) => "bytes the game changes in the host's objects between calls are logged",
                    (false, true) => "bytes the host's procs write into the game's objects are logged",
                    _ => "bytes the game changes between calls and bytes the host's procs write are logged",
                }
            );
        } else if let Some(v) = switch.as_deref() {
            crate::log!("[RED] a32: NXGFX_A32_GUARD={v} is not a guard mode (1, hostwrite, all) — the guard stays off");
        }
        let callers = std::env::var("NXGFX_A32_CALLERS").ok();
        if let Some(p) = callers.as_deref() {
            crate::log!("a32: each distinct caller of the NVN procs named {p}* is logged once (NXGFX_A32_CALLERS)");
        }
        for e in nxgfx::nvn::procs32() {
            let address = take();
            known.insert(e.name, address);
            let f = e.f;
            let kind = mode.and_then(|_| guarded_kind(e.name));
            let (game, host) = mode.map_or((false, false), |m| (m.game, m.host));
            let name = e.name;
            let traced = callers_wanted(callers.as_deref(), name);
            let call: run::HostCall = Box::new(move |fr: &mut run::Frame32| {
                // SAFETY: the frame's own thread; the wrapper reads its arguments before any guest call it makes
                unsafe {
                    let r: *mut [u32; 16] = fr.r();
                    let v: *mut [u32; 64] = fr.vfp();
                    let (obj, lr) = ((*r)[0], (*r)[14]);
                    if traced && callers_first(name, lr) {
                        crate::log!(
                            "a32 callers: {name} from lr {lr:#010x} (r0 {:#010x} r1 {:#010x} r2 {:#010x} r3 {:#010x})",
                            (*r)[0],
                            (*r)[1],
                            (*r)[2],
                            (*r)[3]
                        );
                    }
                    let mut before = None;
                    if let Some(k) = kind {
                        if game {
                            guard_check(k, obj, name, lr);
                        }
                        if host {
                            before = guard_bytes(k, obj);
                        }
                    }
                    f(r, v);
                    if let Some(k) = kind {
                        if let Some(b) = before.as_deref() {
                            guard_host_writes(k, obj, name, b);
                        }
                        if game {
                            guard_snapshot(k, obj, name);
                        }
                    }
                }
            });
            hosts.push(run::HostEntry { name: format!("nvn:{}", e.name), address, call });
        }
        let spare: Vec<u32> = (0..SPARE_NVN).map(|_| take()).collect();
        for &address in &spare {
            let call: run::HostCall = Box::new(move |fr: &mut run::Frame32| {
                // SAFETY: the frame's own thread
                let r = unsafe { fr.r() };
                crate::nvn::count32(&spare_name(address), false, &[r[0], r[1], r[2], r[3]]);
                r[0] = 0;
                r[1] = 0;
            });
            hosts.push(run::HostEntry { name: format!("nvn spare {address:#x}"), address, call });
        }
        let _ = NVN.set(NvnSlots { known, spare, given: Mutex::new(vec![]) });
    }
    // the NVN entry: a game's procs; the headless boot ends here
    if let Some(&address) = loaded.symbols.get("nvnBootstrapLoader") {
        let graphics = l.graphics;
        let call: run::HostCall = Box::new(move |fr: &mut run::Frame32| {
            // SAFETY: the frame's own thread; r0 is the guest's name string
            let name = crate::guest::cstr(unsafe { fr.r()[0] } as u64, 128);
            if graphics {
                crate::log_once!(format!("bootstrap {name}"), "nvnBootstrapLoader({name})");
                let a = resolve32(&name) as u32;
                // SAFETY: as above
                unsafe { fr.r()[0] = a };
            } else {
                fr.stop(format!("nvnBootstrapLoader(\"{name}\") reached: the headless boot has no graphics"));
            }
        });
        hosts.push(run::HostEntry { name: "nvnBootstrapLoader".into(), address, call });
    }
    crate::log!(
        "a32: host calls: {} bound ({} taking over a definition, {} through aliasing), {} run-time helpers (memcpy family, division), {} UNIMPL stubs{}",
        bound.binds.len(),
        bound.binds.iter().filter(|b| b.how == hle32::How::TakeOver).count(),
        bound.binds.iter().filter(|b| b.aliased).count(),
        bound.natives.len(),
        bound.unimpl.len(),
        if l.graphics { format!(", {} NVN procs", nxgfx::nvn::procs32().len()) } else { String::new() }
    );
    crate::hle::set_symbol_map(loaded.symbols.iter().map(|(n, a)| (n.clone(), *a as u64)).collect());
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
    crate::log!(
        "a32: start {:#010x}; DT_INIT {}; watched {}",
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
    run::set_trace_file(&l.trace).map_err(|e| format!("{}: {e}", l.trace.display()))?;
    run::set_token_resolver(hle32::untoken);
    let missed = run::install(code, &readable, &writable, boot, hosts);
    if !missed.is_empty() {
        crate::log!("a32: takeovers with no generated function at their address: {}", missed.join(" "));
    }

    // the kernel, the counter's rate, the virtual cores, the main thread at the boot (as process::start_main)
    nxrt::fault::install();
    crate::mem::install_fault_handler();
    let k = nxrt::kernel::init(space);
    crate::svc::set_tick_hz(prof.tick_hz);
    let (prio, core, stack_size) = nxrt::loader::npdm_main_thread(npdm.as_deref());
    crate::sched::init(prof.core_mask);
    crate::sched::set_main(prio, core);
    let stack = space.alloc_stack(stack_size)?;
    let top = stack + nxrt::mem::align_up(stack_size, nxrt::mem::PAGE);
    crate::log!("a32: main thread: priority {prio}, core {core}, stack {stack:#x}+{stack_size:#x}");
    k.create_main(run::BOOT as u64, top, prio, core);
    Ok(())
}

/// What the boot reached, its threads' stops, the SVCs, host calls and gaps (`boot32.log`).
pub fn summary(title: &str, ended: Option<&str>, secs: f64) -> String {
    let (counts, reached, stops) = run::summary();
    let mut log = format!("{title}\n");
    log.push_str(&format!(
        "main thread: {} after {secs:.1}s\n\nreached:\n",
        ended.unwrap_or("still running at the time limit")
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
    for (kind, what, n) in crate::log::gaps() {
        log.push_str(&format!("  {kind:?} {what}: {n}\n"));
    }
    log
}

/// Host calls whose first call is a boot milestone.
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
    "nvn:nvnDeviceInitialize",
    "nvn:nvnQueueSubmitCommands",
    "nvn:nvnQueuePresentTexture",
];

/// The os layer's host functions bound to the modules' names (hle32).
pub struct Bound {
    pub index: hle32::Index,
    pub binds: Vec<hle32::Bind>,
    /// (name, kind, a module defines it)
    pub natives: Vec<(String, hle32::Helper, bool)>,
    pub unimpl: Vec<String>,
}

/// Registers everything the 64-bit boot registers (with the graphics layer when `graphics`; else the nv glue alone,
/// recording only) and binds it to the modules' names.
pub fn bind_names(files: &[(String, u32, Vec<u8>)], raw_names: &[String], graphics: bool) -> Result<Bound, String> {
    let mut reg = crate::hle::Registry::default();
    crate::services::register(&mut reg);
    if graphics {
        crate::nvn::finish_registration32(&mut reg, resolve32);
    } else {
        crate::nvn::nv::register_nv(&mut reg);
    }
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

#[cfg(test)]
mod guard_tests {
    use super::*;

    /// `NXGFX_A32_CALLERS`: a proc is traced when its name starts with the prefix; unset or empty traces nothing; a
    /// (proc, caller) pair is reported once.
    #[test]
    fn callers_are_chosen_by_prefix_and_reported_once() {
        assert!(callers_wanted(Some("nvnTexture"), "nvnTextureInitialize"));
        assert!(callers_wanted(Some("nvnTexture"), "nvnTexturePoolRegisterTexture"));
        assert!(callers_wanted(Some("nvnTextureInitialize"), "nvnTextureInitialize"));
        assert!(!callers_wanted(Some("nvnTextureInitialize"), "nvnTextureFinalize"));
        assert!(!callers_wanted(Some("nvnTexture"), "nvnBufferInitialize"));
        assert!(!callers_wanted(Some(""), "nvnTextureInitialize"), "an empty prefix asks for nothing");
        assert!(!callers_wanted(None, "nvnTextureInitialize"));
        assert!(callers_first("nvnTestOnlyProc", 0x00b2_0c5c));
        assert!(!callers_first("nvnTestOnlyProc", 0x00b2_0c5c), "the same pair again says nothing");
        assert!(callers_first("nvnTestOnlyProc", 0x00b2_0994), "another caller of the same proc is new");
    }

    /// docs/46 F2: a proc's object kind is its family, the longest name first — views and pools are not textures.
    #[test]
    fn procs_are_classed_by_their_family() {
        let kind = |n: &str| guarded_kind(n).map(|g| g.kind);
        assert_eq!(kind("nvnTextureViewSetLevels"), Some("NVNtextureView"));
        assert_eq!(kind("nvnTextureViewSetDefaults"), Some("NVNtextureView"));
        assert_eq!(kind("nvnTexturePoolRegisterTexture"), Some("NVNtexturePool"));
        assert_eq!(kind("nvnSamplerPoolRegisterSampler"), Some("NVNsamplerPool"));
        assert_eq!(kind("nvnTextureWriteTexels"), Some("NVNtexture"));
        assert_eq!(kind("nvnTextureGetWidth"), Some("NVNtexture"));
        assert_eq!(kind("nvnSamplerInitialize"), Some("NVNsampler"));
        assert_eq!(kind("nvnMemoryPoolGetBufferAddress"), Some("NVNmemoryPool"));
        assert_eq!(kind("nvnBufferGetAddress"), Some("NVNbuffer"));
        assert_eq!(kind("nvnCommandBufferSetRenderTargets"), Some("NVNcommandBuffer"));
        assert_eq!(kind("nvnQueueSubmitCommands"), Some("NVNqueue"));
        assert_eq!(kind("nvnSyncWait"), Some("NVNsync"));
        assert_eq!(kind("nvnWindowAcquireTexture"), Some("NVNwindow"));
        assert_eq!(kind("nvnTextureBuilderSetFormat"), None, "builders are not watched");
        assert_eq!(kind("nvnQueueBuilderSetDevice"), None);
        assert_eq!(kind("nvnBlendStateSetDefaults"), None, "a state struct is no watched object");
        assert_eq!(guarded_kind("nvnTextureViewSetLevels").map(|g| g.size), Some(16));
        // every proc graphics implements classes to one kind at most, and the 32-bit table has views and pools
        let kinds: Vec<_> = nxgfx::nvn::procs32().iter().filter_map(|e| guarded_kind(e.name)).map(|g| g.kind).collect();
        assert!(kinds.contains(&"NVNtextureView") && kinds.contains(&"NVNtexturePool"));
    }

    #[test]
    fn guard_modes() {
        assert_eq!(guard_mode(None), None);
        assert_eq!(guard_mode(Some("0")), None);
        assert_eq!(guard_mode(Some("1")), Some(GuardMode { game: true, host: false }));
        assert_eq!(guard_mode(Some("hostwrite")), Some(GuardMode { game: false, host: true }));
        assert_eq!(guard_mode(Some("all")), Some(GuardMode { game: true, host: true }));
    }

    #[test]
    fn changed_ranges_are_maximal_runs() {
        assert_eq!(changed_ranges(&[0, 0, 0, 0], &[0, 0, 0, 0]), vec![]);
        assert_eq!(changed_ranges(&[0, 1, 2, 3, 4], &[9, 1, 8, 8, 4]), vec![(0, 1), (2, 4)]);
        assert_eq!(changed_ranges(&[0, 0], &[1, 1]), vec![(0, 2)]);
    }
}
