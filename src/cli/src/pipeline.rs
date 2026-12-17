//! `nxrs-build build`: package → data folder → C → shaders → code DLL + loader, in this output layout:
//!
//! ```text
//! <outdir>\<name>.exe            the loader (cc::STUB_C)
//! <outdir>\<name>_code.dll       the game's code, compiled, with the runtime linked in
//! <outdir>\<name>_data\          exefs\, romfs\ (the game's data, extracted) + romfs.source, control.nacp, the
//!                                icon; DLC (extracted too) and saves later
//! <outdir>\<name>.ini            written once, when missing
//! <outdir>\<name>_build[_v<N>|_base]\gen   the generated C (kept: a rebuild regenerates only what changed)
//!                                     \obj   one object per chunk under its content key, link.rsp
//! ```
//!
//! `<outdir>` defaults to `<the input's folder>\nxrs\<name>`, the folder the launcher builds into.

use crate::cc::{self, Clang, Unit};
use crate::out::Out;
use crate::relink::{Host, LinkRecord};
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use translator::aot::emit::EmitOptions;
use translator::aot::{generate, GenOptions};
use translator::package::{self, Applied, OpenOptions, UpdateChoice};

#[derive(Debug, Clone, Default)]
pub struct BuildArgs {
    pub input: PathBuf,
    pub name: Option<String>,
    pub outdir: Option<PathBuf>,
    pub jobs: usize,
    pub update: UpdateChoice,
    pub keys: Option<PathBuf>,
    /// `--cc`: used only when it names a clang
    pub cc: Option<String>,
    /// generate the C and stage the data folder, compile nothing
    pub no_build: bool,
    /// `--chunk`: about this many ARM instructions per C file (the legacy default was 30000); None: the translator's sizing
    pub chunk: Option<u64>,
    /// `--native`: compile for this processor (-march=native) instead of the baseline (`cc::MARCH`)
    pub native: bool,
    pub no_shaders: bool,
    /// v1: the DLC hint names `--install-dlc` (what a v1 caller passes); v2: `nxrs-build dlc install`
    pub v1: bool,
    /// v1: the legacy options that were passed and mean nothing here, said after the banner
    pub ignored: Option<String>,
    /// `--interp-only` (diagnostics): translate no function; the runtime interprets the whole game
    pub interp_only: bool,
    /// `--target web`: a browser build (docs/35): emcc instead of clang, `game.js` + `game.wasm` instead of the
    /// executable and code DLL, into `<input folder>\nxrs-web\<name>` by default
    pub web: bool,
    /// `--shaders-from <data folder>`: another build's translated shaders imported (`shaderimport`)
    pub shaders_from: Option<PathBuf>,
    /// `--target ios` / `ios-sim` (docs/47 P6): an app for a device (an unsigned `.ipa`) or for the simulator, into
    /// `<input folder>/nxrs-ios/<name>` or `nxrs-ios-sim/<name>` by default
    pub ios: Option<crate::ios::Target>,
    /// `--sign <sha1>|none` with `--target ios` (docs/LAUNCHER_CONTRACT.md, iOS builds): None or `none`, unsigned
    pub sign: Option<String>,
    /// `--ios-layout app|folder|portable` (docs/48 and 48A).
    pub ios_layout: crate::ios_folder::Layout,
    pub portable_dlc: Vec<PathBuf>,
}

/// What the build produced.
pub struct Built {
    pub exe: PathBuf,
    pub data: PathBuf,
    pub timings: Vec<(&'static str, f64)>,
}

/// The name of the executable, the code DLL and the data folder: ASCII letters, digits, '-', '_' and spaces, an
/// accented letter without its accent (NFKD, then the ASCII part), "Game" when nothing is left. The launcher names
/// builds the same way (library.cpp outputNameFor); the runtime and the tools pass these paths as bytes.
pub fn output_name(title: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let s: String = title
        .nfkd()
        .filter(|c| c.is_ascii() && (c.is_ascii_alphanumeric() || "-_ ".contains(*c)))
        .collect();
    let s = s.trim();
    if s.is_empty() {
        "Game".into()
    } else {
        s.into()
    }
}

/// The NPDM's program name (META +0x20, 16 bytes), unless it is the SDK's default "Application".
pub fn npdm_name(npdm: &[u8]) -> Option<String> {
    if npdm.len() < 0x30 || &npdm[..4] != b"META" {
        return None;
    }
    let raw = &npdm[0x20..0x30];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let s = String::from_utf8_lossy(&raw[..end]).trim().to_string();
    (!s.is_empty() && s != "Application").then_some(s)
}

/// A 32-bit (AArch32) program: META +0xC bit 0 (64-bit instructions) clear. Such a program's modules are A32/T32
/// code with 32-bit ELF dynamic sections, which the AArch64 translator cannot read (NSMBU Deluxe every version, MK8D
/// 1.0). None when there is no NPDM (homebrew, NRO).
pub fn npdm_is_32bit(npdm: &[u8]) -> Option<bool> {
    (npdm.len() >= 0x10 && &npdm[..4] == b"META").then(|| npdm[0xC] & 1 == 0)
}

/// A folder keeps its whole name ("Game v1.0" keeps ".0"), a file loses its extension.
pub(crate) fn source_name(input: &Path) -> String {
    let base = if input.is_file() {
        input.file_stem()
    } else {
        input.file_name()
    };
    base.map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Game".into())
}

/// The folder beside the input that holds its builds: `<the input's folder>\nxrs\<name>` (owner, 2026-11-26).
pub const BUILDS_FOLDER: &str = "nxrs";

pub fn default_outdir(input: &Path, name: &str) -> PathBuf {
    let abs = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    abs.parent()
        .unwrap_or(Path::new("."))
        .join(BUILDS_FOLDER)
        .join(name)
}

/// The folder beside the input that holds its web builds (`--target web`, docs/35): `<the input's folder>\nxrs-web\<name>`.
pub const WEB_BUILDS_FOLDER: &str = "nxrs-web";

pub fn default_web_outdir(input: &Path, name: &str) -> PathBuf {
    let abs = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    abs.parent()
        .unwrap_or(Path::new("."))
        .join(WEB_BUILDS_FOLDER)
        .join(name)
}

/// The folder beside the input that holds its iOS builds (`--target ios` / `ios-sim`, docs/47 P6):
/// `<the input's folder>/nxrs-ios/<name>` for a device, `nxrs-ios-sim/<name>` for the simulator.
pub fn default_ios_outdir(input: &Path, name: &str, t: crate::ios::Target) -> PathBuf {
    let abs = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    abs.parent()
        .unwrap_or(Path::new("."))
        .join(format!("nxrs-{}", t.folder()))
        .join(name)
}

/// The title's name in `<data>/control.nacp` (the first language entry that has one).
pub(crate) fn title_of_control(data: &Path) -> Option<String> {
    let n = std::fs::read(data.join("control.nacp")).ok()?;
    (0..16).find_map(|i| {
        let b = n.get(i * 0x300..i * 0x300 + 0x200)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        (end > 0).then(|| String::from_utf8_lossy(&b[..end]).into_owned())
    })
}

/// The title's display version in `<data>/control.nacp` (16 bytes at 0x3060), when it is digits and dots (what a
/// bundle's version may be).
pub(crate) fn control_version(data: &Path) -> Option<String> {
    let n = std::fs::read(data.join("control.nacp")).ok()?;
    let b = n.get(0x3060..0x3070)?;
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let v = String::from_utf8_lossy(&b[..end]).into_owned();
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.')).then_some(v)
}

/// The web build's entry (`int (int argc, char **argv, const RtModule *mods, int count)`), the web front's
/// `nxfront_main`; defined by the runtime once it is linked into the module (docs/35 W1/W2).
pub const WEB_ENTRY: &str = "nxweb_main";

/// A running game holds its executable and DLL open: say so before minutes of work, not after.
pub(crate) fn check_writable(paths: &[&Path]) -> Result<()> {
    for p in paths {
        if p.exists() && std::fs::OpenOptions::new().append(true).open(p).is_err() {
            bail!("{} is in use. Close the game and try again.", p.display());
        }
    }
    Ok(())
}

fn ini_text(title: &str) -> String {
    format!(
        "; {title} - settings\n; The launcher writes this game's settings here (renderer, display, controls); the game reads them at start.\n[Display]\nlanguage=1\n"
    )
}

/// Everything translation reads: the translator itself (this executable), the ExeFS, the patch table and the
/// options. While it matches, the generated C on disk is current and translation is skipped.
fn gen_key(exefs: &BTreeMap<String, Vec<u8>>, patches: &str, opts: &str) -> Result<String> {
    let mut h = Sha256::new();
    let exe = std::env::current_exe()?;
    h.update(std::fs::read(&exe).with_context(|| format!("reading {}", exe.display()))?);
    for (name, data) in exefs {
        h.update(name.as_bytes());
        h.update((data.len() as u64).to_le_bytes());
        h.update(data);
    }
    h.update(patches.as_bytes());
    h.update(opts.as_bytes());
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

struct ModLine {
    name: String,
    base: u64,
    text: usize,
    build_id: String,
}

fn module_lines(exefs: &BTreeMap<String, Vec<u8>>, first_base: u64) -> Result<Vec<ModLine>> {
    let mut nsos = BTreeMap::new();
    let names = translator::loader::layout::order_with(exefs.keys());
    for name in &names {
        if let Some(raw) = exefs.get(name) {
            nsos.insert(
                name.clone(),
                translator::loader::Nso::parse(raw).map_err(|e| anyhow!("{name}: {e}"))?,
            );
        }
    }
    let lay = translator::loader::layout::layout_names_at(
        &names,
        &|n: &str| nsos.get(n).map(|x| x.size),
        first_base,
    )
    .map_err(|e| anyhow!(e))?;
    Ok(lay
        .into_iter()
        .map(|m| {
            let n = &nsos[&m.name];
            ModLine {
                name: m.name.clone(),
                base: m.base,
                text: n.text.1,
                build_id: n.build_id.clone(),
            }
        })
        .collect())
}

/// Registered NROs no loose RomFS file holds: from the build's cache (`<build>\nro\<SHA-256>.nro`), else inside the
/// RomFS's archives (data.arc's index), else found by a scan of the RomFS's large files (once; then cached).
fn nros_beyond_files(
    romfs: &package::romfs::RomFs,
    missing: &[[u8; 32]],
    cache: &Path,
    captured: &Path,
    out: &Out,
) -> std::result::Result<Vec<(String, Vec<u8>)>, package::PackageError> {
    let hex = |h: &[u8; 32]| h.iter().map(|b| format!("{b:02x}")).collect::<String>();
    // the cache of earlier builds, and the images runs of the game captured (os ro: an NRO it decoded at run time)
    let mut got: Vec<(String, Vec<u8>)> = missing
        .iter()
        .filter_map(|h| {
            [cache, captured]
                .iter()
                .find_map(|d| std::fs::read(d.join(format!("{}.nro", hex(h)))).ok())
                .map(|d| (format!("cache {}", hex(h)), d))
        })
        .collect();
    if got.len() == missing.len() {
        return Ok(got);
    }
    let have = |got: &Vec<(String, Vec<u8>)>| -> Vec<[u8; 32]> {
        got.iter().map(|(_, d)| Sha256::digest(d).into()).collect()
    };
    let left: Vec<[u8; 32]> = {
        let h = have(&got);
        missing.iter().filter(|m| !h.contains(m)).copied().collect()
    };
    got.extend(archive_nros(romfs, &left));
    let left: Vec<[u8; 32]> = {
        let h = have(&got);
        missing.iter().filter(|m| !h.contains(m)).copied().collect()
    };
    if !left.is_empty() {
        out.say(&format!("NRO modules: scanning the RomFS for {} registered NROs no file holds (once; cached in {})", left.len(), cache.display()));
        got.extend(package::nro::scan(romfs, &left, &|l| {
            out.say(&format!("  {l}"))
        })?);
    }
    let _ = std::fs::create_dir_all(cache);
    for (_, d) in &got {
        let h: [u8; 32] = Sha256::digest(d).into();
        let p = cache.join(format!("{}.nro", hex(&h)));
        if !p.exists() {
            let _ = std::fs::write(&p, d);
        }
    }
    Ok(got)
}

/// NROs inside the RomFS's archives (Super Smash Bros. Ultimate's data.arc: its fighters' code). Members whose
/// inflated head is an NRO header, read through the archive's index; the registered ones (`want`: SHA-256s).
fn archive_nros(romfs: &package::romfs::RomFs, want: &[[u8; 32]]) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    for (p, size) in romfs.walk() {
        if size < 0x38
            || romfs.read(&p, 0, 8).ok().as_deref() != Some(&shaders::formats::smash::MAGIC[..])
        {
            continue;
        }
        let read = |o: u64, n: u64| romfs.read(&p, o, n).map_err(|e| e.to_string());
        let Ok(files) = shaders::formats::smash::files(&read, &p) else {
            continue;
        };
        for e in &files {
            if e.3 < 0x100 || e.3 > package::nro::MAX_NRO {
                continue;
            }
            let Ok(d) = read(e.1, e.2.min(0x4000)) else {
                continue;
            };
            let head = if d.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
                package::nro::zstd_head(&d, 0x20)
            } else {
                Some(d)
            };
            if head.as_deref().and_then(|h| h.get(0x10..0x14)) != Some(b"NRO0") {
                continue;
            }
            if let Ok(full) = shaders::formats::smash::read_file(&read, e, &p) {
                let n = full
                    .get(0x18..0x1c)
                    .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
                    .min(full.len());
                let h: [u8; 32] = Sha256::digest(&full[..n]).into();
                if want.contains(&h) {
                    out.push((format!("{p}#{:010x}", e.0), full[..n].to_vec()));
                    if out.len() >= want.len() {
                        return out;
                    }
                }
            }
        }
    }
    out
}

static CAPTURE_BOOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long the capture boot waits for the game to load the NROs it decodes (nxnative NRO_CAPTURE_SECS: Mario Tennis
/// Fever decodes its 24.7 MB NRO in under a second).
const CAPTURE_SECS: u64 = 120;

/// Boots the built game with `NXRS_NRO_CAPTURE` (os ro: the image of a LoadModule with no built copy is written to
/// `dir\<sha256>.nro` and the run ends) until an NRO of `missing` is there, the game exits or the time is up.
/// Returns how many of `missing` were captured.
fn capture_boot(exe: &Path, dir: &Path, missing: &[[u8; 32]], out: &Out) -> Result<usize> {
    let hex = |h: &[u8; 32]| h.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let have = || {
        missing
            .iter()
            .filter(|h| dir.join(format!("{}.nro", hex(h))).is_file())
            .count()
    };
    std::fs::create_dir_all(dir)?;
    out.say(&format!(
        "NRO modules: {} registered NRO(s) in no file; booting the game once to capture what it decodes at run time (up to {CAPTURE_SECS} s)",
        missing.len()
    ));
    let mut child = std::process::Command::new(exe)
        .env("NXRS_NRO_CAPTURE", std::path::absolute(dir)?)
        .env("NXRS_NO_ACTIVATE", "1")
        .env("NXRS_KEEP_FOCUS", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", exe.display()))?;
    let t0 = Instant::now();
    while have() == 0 && t0.elapsed().as_secs() < CAPTURE_SECS {
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if child.try_wait()?.is_none() {
        let _ = child.kill(); // this child only, by its handle
        let _ = child.wait();
    }
    let n = have();
    if n == 0 {
        out.say("NRO modules: the capture boot loaded none of them; the game runs without them (their loads fail)");
    }
    Ok(n)
}

/// The modules layout.json lists, as (name, base, size) strings.
fn layout_modules(gen: &Path) -> Result<Vec<(String, String, String)>> {
    let text = std::fs::read_to_string(gen.join("layout.json"))
        .with_context(|| format!("{}", gen.join("layout.json").display()))?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let mut out = vec![];
    for m in v
        .as_array()
        .ok_or_else(|| anyhow!("layout.json: not a list"))?
    {
        let f = |k: &str| {
            m.get(k)
                .and_then(|x| x.as_str())
                .map(String::from)
                .ok_or_else(|| anyhow!("layout.json: no {k}"))
        };
        out.push((f("name")?, f("base")?, f("size")?));
    }
    Ok(out)
}

/// modules.c: the module table for the engine and the DLL's entry point, which calls `entry` (`nxfront_main` or
/// `nxrt_main`, both `int (int argc, char **argv, const RtModule *mods, int count)`).
pub fn modules_c(mods: &[(String, String, String)], entry: &str, web: bool) -> String {
    let mut s = String::from(
        "// Written by nxrs: the translated modules for nxrt_main, and the entry the loader calls.\n#include <stdlib.h>\n#include \"nxrt.h\"\n#include \"patches.h\"\n\n\
         volatile int g_fnprof __attribute__((visibility(\"hidden\")));\n\
         uint8_t rt_patch_on[256] __attribute__((visibility(\"hidden\")));\n\
         int nxfront_main(int argc, char **argv, const RtModule *mods, int count);\n\
         int nxweb_main(int argc, char **argv, const RtModule *mods, int count);\n\n\
         // A patch set is on by its default; its environment switch set to 0 turns it off, to anything else on.\n\
         static void nxrs_patch_sets(void) {\n\
         #define NXRS_SET(i, name, env, def) { const char *v = getenv(env); rt_patch_on[i] = (v && v[0]) ? (v[0] != '0') : (def); }\n\
         \x20   RT_PATCH_SETS(NXRS_SET)\n\
         #undef NXRS_SET\n\
         }\n\n",
    );
    if web {
        // the mod markers find the executable's folder through the OS; a web build has neither (its data, mods
        // included, is packaged by docs/35 W3/W5)
        s.push_str(
            "#include <stdio.h>\n#include <string.h>\nstatic void nxrs_mod_markers(void) {}\n\n",
        );
    } else {
        s.push_str(crate::mods::C_DECLS);
        s.push_str(&crate::mods::c_code());
    }
    for (n, _, _) in mods {
        s.push_str(&format!(
            "extern const uint64_t {n}_fn_addrs[];\nextern const GuestFn {n}_fn_ptrs[];\nextern const uint64_t {n}_fn_count;\n"
        ));
    }
    // the code library's one export: dllexport on Windows, default visibility in the Linux shared object, a kept
    // default-visibility symbol in the web module (emcc exports it by name)
    let export = if web {
        "__attribute__((used, visibility(\"default\")))"
    } else if cfg!(windows) {
        "__declspec(dllexport)"
    } else {
        "__attribute__((visibility(\"default\")))"
    };
    // the sets' switch names by index: with the switch table they go to the runtime, so the host can flip a set while
    // the game runs (a code cheat's toggle)
    s.push_str("\nstatic const char *const nxrs_patch_envs[] = {\n#define NXRS_ENV(i, name, env, def) [i] = env,\n    RT_PATCH_SETS(NXRS_ENV)\n#undef NXRS_ENV\n    0};\n");
    s.push_str(&format!(
        "\n{export} int nxrs_game_main(int argc, char **argv) {{\n    nxrs_patch_sets();\n    {{ const char *fp = getenv(\"NXRS_FNPROF\"); g_fnprof = fp && fp[0]; }}\n    nxrs_mod_markers();\n    nxrt_patch_table(rt_patch_on, nxrs_patch_envs, RT_PATCH_COUNT);\n    RtModule mods[] = {{\n"
    ));
    for (n, b, z) in mods {
        s.push_str(&format!(
            "        {{\"{n}\", {b}ull, {z}ull, {n}_fn_addrs, {n}_fn_ptrs, 0}},\n"
        ));
    }
    s.push_str("    };\n");
    for (i, (n, _, _)) in mods.iter().enumerate() {
        s.push_str(&format!("    mods[{i}].count = {n}_fn_count;\n"));
    }
    s.push_str(&format!(
        "    return {entry}(argc, argv, mods, {});\n}}\n",
        mods.len()
    ));
    s
}

/// The runtime's C interface (src/runtime/include/nxrt.h), carried by nxrs so a release needs only the libraries.
pub(crate) const NXRT_H: &str = include_str!("../../runtime/include/nxrt.h");

/// The compile units of a generated tree: every chunk and table of the modules in layout.json, and modules.c.
pub fn units(
    clang: &Clang,
    gen: &Path,
    obj: &Path,
    mods: &[(String, String, String)],
    entry: &str,
) -> Result<Vec<Unit>> {
    let include = gen.join("include");
    let mut headers: Vec<PathBuf> = std::fs::read_dir(&include)
        .with_context(|| format!("{}", include.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "h"))
        .collect();
    for h in ["layout.h", "patches.h"] {
        if gen.join(h).is_file() {
            headers.push(gen.join(h));
        }
    }
    let hk = cc::headers_key(clang, &headers)?;
    let gen_flags: Vec<String> = clang
        .gen_flags()
        .into_iter()
        .chain([
            format!("-I{}", include.display()),
            format!("-I{}", gen.display()),
        ])
        .collect();
    let mut v = vec![];
    for (m, _, _) in mods {
        let dir = gen.join(m);
        let mut srcs: Vec<PathBuf> = std::fs::read_dir(&dir)
            .with_context(|| format!("{}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|x| x == "c")
                    && !p.file_name().unwrap().to_string_lossy().starts_with('.')
            })
            .collect();
        srcs.sort();
        for src in srcs {
            let stem = src.file_stem().unwrap().to_string_lossy().into_owned();
            v.push(Unit {
                obj: obj.join(format!("{stem}.o")),
                src,
                flags: gen_flags.clone(),
                headers: hk.clone(),
            });
        }
    }
    crate::write_if_changed(&obj.join("nxrt.h"), NXRT_H.as_bytes())?;
    crate::write_if_changed(
        &obj.join("modules.c"),
        modules_c(mods, entry, clang.web.is_some()).as_bytes(),
    )?;
    let mut h2 = headers.clone();
    h2.push(obj.join("nxrt.h"));
    v.push(Unit {
        src: obj.join("modules.c"),
        obj: obj.join("modules.o"),
        flags: clang
            .gen_flags()
            .into_iter()
            .chain([
                format!("-I{}", obj.display()),
                format!("-I{}", include.display()),
                format!("-I{}", gen.display()),
            ])
            .collect(),
        headers: cc::headers_key(clang, &h2)?,
    });
    Ok(v)
}

/// The shader step: every shader the game ships, found and translated to SPIR-V into `<data>\shaders\`
/// (`shaders::prebuild_data`: the ExeFS, the RomFS the marker names and the add-on content installed there), and the
/// profile's shader tables (nxnative's prewarm seed, pairs and translation answers) into `<data>\shaders\profile\`.
/// A rebuild reuses every translated shader whose inputs and tools are unchanged. It runs beside the compile
/// (at most 4 translators so the compile keeps the CPU). Native builds warn and can translate live.
/// Portable exports must report a failed prebuild or requested import to the caller.
pub(crate) fn shaders_step(
    out: &Out,
    data: &Path,
    profile: Option<&str>,
    exact_profile_build: bool,
    a: &BuildArgs,
) -> Result<()> {
    prebuild_shaders(out, data, profile, exact_profile_build, a, false)
}

fn prebuild_shaders(
    out: &Out,
    data: &Path,
    profile: Option<&str>,
    exact_profile_build: bool,
    a: &BuildArgs,
    staged: bool,
) -> Result<()> {
    if a.no_shaders {
        if staged && !data.join("shaders/manifest.tsv").is_file() {
            bail!("--no-shaders requires compatible staged shaders");
        }
        out.say("shaders: not translated (--no-shaders); a game built so draws only the shaders an earlier build left in its data folder");
        return Ok(());
    }
    out.progress("shaders", 0, 0);
    if let Err(e) = shader_tables(out, data, profile, exact_profile_build) {
        out.say(&format!("shaders: the profile's tables not written ({e}); the game runs without its prewarm seed"));
    }
    // the profile's shader_key_skip: the keys the build writes are the ones the game's graphics computes
    shaders::nvn::set_key_skip(
        profile
            .and_then(profiles::get)
            .and_then(|p| p.settings.shader_key_skip),
    );
    let opts = shaders::Options {
        keys: a.keys.clone(),
        jobs: a.jobs.clamp(1, 4),
        ..shaders::Options::default()
    };
    // the prebuild's own lines give the real counts: `@progress shaders <done> <found>` as they are translated
    let counts = std::sync::Mutex::new(ShaderCounts::default());
    let say = |m: &str| {
        out.say(&format!("  {m}"));
        if let Some((d, n)) = counts.lock().unwrap().line(m) {
            out.progress("shaders", d, n);
        }
    };
    out.say(if a.ios_layout == crate::ios_folder::Layout::Portable {
        "Translating the shaders..."
    } else {
        "Translating the shaders (beside the compile)..."
    });
    match shaders::prebuild_data(data, &opts, &say) {
        Ok(rep) => {
            match promote_live_shaders(&data.join("shaders")) {
                Ok(n) if n > 0 => out.say(&format!(
                    "shaders: promoted {n} runtime-derived variants into the build library"
                )),
                Ok(_) => {}
                Err(e) => out.say(&format!(
                    "shaders: runtime-derived variants not promoted ({e})"
                )),
            }
            if let Some(from) = &a.shaders_from {
                match crate::shaderimport::import(from, data) {
                    Ok(r) => out.say(&format!(
                        "shaders: {} imported from {} ({} already here, {} pair rows)",
                        r.shaders,
                        from.display(),
                        r.present,
                        r.pairs
                    )),
                    Err(e) if staged || a.ios_layout == crate::ios_folder::Layout::Portable => return Err(e),
                    Err(e) => out.say(&format!("shaders: none imported ({e:#})")),
                }
            }
            match reconcile_shader_pairs(data) {
                Ok(removed) if removed > 0 => out.say(&format!(
                    "shaders: removed {removed} profile pairs absent from this build's manifest"
                )),
                Ok(_) => {}
                Err(e) => out.say(&format!("shaders: profile pairs not reconciled ({e})")),
            }
            let done = rep.translated + rep.reused + rep.in_library;
            if staged && (rep.failed != 0 || !data.join("shaders/manifest.tsv").is_file()) {
                bail!("Incomplete shader prebuild in {} ({} failed)", data.display(), rep.failed);
            }
            out.progress("shaders", done, rep.found);
            out.say(&format!(
                "shaders: {} found, {} translated, {} reused, {} failed ({:.1}s)",
                rep.found, rep.translated, rep.reused, rep.failed, rep.total_seconds
            ));
        }
        Err(e) if staged || a.ios_layout == crate::ios_folder::Layout::Portable => bail!("Shader export: {e}"),
        Err(e) => out.say(&format!(
            "shaders: not translated at build time ({e}); the game translates them while it runs"
        )),
    }
    Ok(())
}

/// Runtime translation is a durable derivation cache for shader variants generated by an engine at run time (Unity
/// is the current case). A later build promotes complete records into the normal library instead of reporting the same
/// keys missing forever. Incomplete/failed live attempts have no SPIR-V plus reflection pair and are ignored.
fn promote_live_shaders(root: &Path) -> Result<usize> {
    let live = root.join("live");
    if !live.is_dir() {
        return Ok(0);
    }
    let out_spv = root.join("spv");
    std::fs::create_dir_all(&out_spv)?;
    let mut manifest = std::fs::read_to_string(root.join("manifest.tsv"))
        .unwrap_or_else(|_| "# nxshaders 1\nkey\tstage\n".into());
    let mut pairs = std::fs::read_to_string(root.join("pairs.tsv"))
        .unwrap_or_else(|_| "# nxshaders pairs 1\n".into());
    let mut keys: std::collections::HashSet<String> = manifest
        .lines()
        .filter_map(|l| l.split_once('\t').map(|x| x.0.to_string()))
        .collect();
    let mut pair_rows: std::collections::HashSet<String> =
        pairs.lines().map(str::to_string).collect();
    let mut promoted = 0;
    for entry in std::fs::read_dir(&live)? {
        let dir = entry?.path();
        let Some(key) = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        let spv = dir.join("spv").join(format!("{key}.spv"));
        let json = dir.join("spv").join(format!("{key}.json"));
        if !spv.is_file() || !json.is_file() {
            continue;
        }
        std::fs::copy(&spv, out_spv.join(format!("{key}.spv")))?;
        std::fs::copy(&json, out_spv.join(format!("{key}.json")))?;
        if keys.insert(key.to_string()) {
            if let Ok(rows) = std::fs::read_to_string(dir.join("manifest.tsv")) {
                for row in rows.lines().filter(|l| l.starts_with(key)) {
                    manifest.push_str(row);
                    manifest.push('\n');
                }
            }
            promoted += 1;
        }
        if let Ok(rows) = std::fs::read_to_string(dir.join("pairs.tsv")) {
            for row in rows
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
            {
                if pair_rows.insert(row.to_string()) {
                    pairs.push_str(row);
                    pairs.push('\n');
                }
            }
        }
    }
    std::fs::write(root.join("manifest.tsv"), manifest)?;
    std::fs::write(root.join("pairs.tsv"), pairs)?;
    Ok(promoted)
}

/// Progress read from the shader prebuild's lines (`shaders: N found in ...`, `shaders: translating N ...`,
/// `shaders: translated D of T ...`): every shader found and not in this round's work is already done (reused or in
/// the library), so done = found - T + D.
#[derive(Default)]
struct ShaderCounts {
    found: usize,
}

impl ShaderCounts {
    fn line(&mut self, m: &str) -> Option<(usize, usize)> {
        let rest = m.strip_prefix("shaders: ")?;
        let num = |s: &str| {
            s.split_whitespace()
                .next()
                .and_then(|w| w.parse::<usize>().ok())
        };
        if let Some(n) = rest.split_once(" found in ").and_then(|(n, _)| num(n)) {
            self.found = n;
            return Some((0, n));
        }
        let t = rest
            .strip_prefix("translating ")
            .and_then(num)
            .map(|t| (0, t));
        let t = t.or_else(|| {
            let (d, r) = rest.strip_prefix("translated ")?.split_once(" of ")?;
            Some((num(d)?, num(r)?))
        })?;
        let total = self.found.max(t.1);
        Some((total - t.1 + t.0, total))
    }
}

fn shader_table_allowed(name: &str, exact_profile_build: bool) -> bool {
    exact_profile_build || name.starts_with("shader_facts")
}

fn reconciled_pairs(manifest: &str, pairs: &str) -> (String, usize) {
    let keys: std::collections::HashSet<&str> = manifest
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split('\t').next())
        .filter(|key| key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    let mut removed = 0;
    let mut out = String::new();
    for line in pairs.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if !line.starts_with('#')
            && fields.len() >= 2
            && !(keys.contains(fields[0]) && keys.contains(fields[1]))
        {
            removed += 1;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, removed)
}

fn reconcile_shader_pairs(data: &Path) -> Result<usize> {
    let shaders = data.join("shaders");
    let pairs_path = shaders.join("profile").join("shader_pairs.tsv");
    if !pairs_path.is_file() {
        return Ok(0);
    }
    let manifest = std::fs::read_to_string(shaders.join("manifest.tsv"))?;
    let pairs = std::fs::read_to_string(&pairs_path)?;
    let (filtered, removed) = reconciled_pairs(&manifest, &pairs);
    if removed > 0 {
        crate::write_if_changed(&pairs_path, filtered.as_bytes())?;
    }
    Ok(removed)
}

fn shader_tables(
    out: &Out,
    data: &Path,
    profile: Option<&str>,
    exact_profile_build: bool,
) -> Result<()> {
    let Some(id) = profile else { return Ok(()) };
    let prof_dir = data.join("shaders").join("profile");
    let tables: Vec<_> = profiles::shader_tables(id)
        .map_err(|e| anyhow!(e))?
        .into_iter()
        .filter(|(name, _)| shader_table_allowed(name, exact_profile_build))
        .collect();
    if !exact_profile_build {
        for name in ["pso_manifest.tsv", "pso_pairs.tsv", "shader_pairs.tsv"] {
            match std::fs::remove_file(prof_dir.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    if !tables.is_empty() {
        std::fs::create_dir_all(&prof_dir)?;
        for (name, text) in &tables {
            crate::write_if_changed(&prof_dir.join(name), text.as_bytes())?;
        }
        let names: Vec<&str> = tables.iter().map(|(n, _)| n.as_str()).collect();
        out.say(&format!(
            "shaders: the profile's tables ({}) in {}",
            names.join(", "),
            prof_dir.display()
        ));
    }
    Ok(())
}

/// `NXRS_PROBE=<module>:<offset>[,...]` (nxnative's DM_PROBE syntax, hex offsets): the patch table's `probe` lines.
pub fn probe_lines(spec: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    for p in spec
        .split([',', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let (m, o) = p
            .split_once(':')
            .ok_or_else(|| anyhow!("NXRS_PROBE: {p:?} is not <module>:<offset>"))?;
        let off = u64::from_str_radix(o.trim_start_matches("0x"), 16)
            .map_err(|_| anyhow!("NXRS_PROBE: {p:?}: the offset is not hex"))?;
        if off % 4 != 0 {
            bail!("NXRS_PROBE: {p:?}: not an instruction (4-byte aligned)");
        }
        out.push(format!("probe {m} {off:#x}"));
    }
    Ok(out)
}
/// `NXRS_CFLAGS`: extra compiler flags for the game code, split on white space (e.g. `-march`
/// for another machine's processor). They join the object keys, so changing them recompiles.
pub fn extra_cflags(env: Option<&str>) -> Vec<String> {
    env.map(|s| s.split_whitespace().map(String::from).collect())
        .unwrap_or_default()
}

/// `--jobs` when none is given: the processor count, 4 if it cannot be read.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// A 3DS dump's magic: NCSD at 0x100 (a .3ds cart image), NCCH at 0x100 (a .cxi, or a bare .app
/// content file), or a CIA header size of 0x2020 at 0. The Switch package reader must not see
/// these bytes, so this runs before `package::open_game`.
pub(crate) fn is_3ds(input: &Path) -> Result<bool> {
    if input.is_dir() {
        return Ok(false);
    }
    let head = head_of(input, 0x200)?;
    Ok(translator3ds::title::kind_of(&head).is_ok())
}

/// the first `len` bytes of a file (short when the file is), nothing more is ever read
fn head_of(input: &Path, len: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(input).map_err(|e| anyhow!("{}: {e}", input.display()))?;
    let mut head = Vec::new();
    f.take(len as u64)
        .read_to_end(&mut head)
        .map_err(|e| anyhow!("{}: {e}", input.display()))?;
    Ok(head)
}

/// `nxrs-build a32-info`: each module of a 32-bit program at its place in the a32 layout, its Elf32 symbols and
/// relocations, then translator3ds' Switch32 discovery: functions, text reached, tables, and where the named
/// symbols (`find`, default the boot entry points) are and whether a function starts there (A32-W1).
/// Then the lowering census (A32-W2): every instruction lowered under the 3DS lowering (Ctr, what the code had before
/// the Switch32 lowering) and under Switch32, INTERPRET and UNDEFINED32 sites by class, NEON apart; with `gen`, each
/// module's Switch32 C is written under `gen\<module>` and its INTERPRET/UNDEFINED32 lines counted.
pub fn a32_info(
    input: &Path,
    update: &UpdateChoice,
    keys: Option<PathBuf>,
    find: &[String],
    gen: Option<&Path>,
) -> Result<()> {
    use translator::loader::elf32::*;
    let game = package::open_game(
        input,
        &OpenOptions {
            keys,
            update: update.clone(),
        },
    )?;
    let files = &game.exefs.files;
    if let Some(npdm) = files.get("main.npdm") {
        println!(
            "main.npdm flags {:#04x}: {}",
            npdm.get(0xC).copied().unwrap_or(0),
            match npdm_is_32bit(npdm) {
                Some(true) => "32-bit",
                Some(false) => "64-bit",
                None => "unreadable",
            }
        );
    }
    let mut nsos = BTreeMap::new();
    for (name, raw) in files {
        if let Ok(n) = translator::loader::Nso::parse(raw) {
            nsos.insert(name.clone(), n);
        }
    }
    let layout = translator::loader::layout::layout_a32(&|n: &str| {
        nsos.get(n).filter(|m| m.is_a32()).map(|m| m.size)
    })
    .map_err(|e| anyhow!(e))?;
    let wanted: Vec<String> = if find.is_empty() {
        vec!["_ZN2nn4init5StartEjjPFvvES2_".into(), "nninitStartup".into()]
    } else {
        find.to_vec()
    };
    let mut found = vec![];
    for m in &layout {
        let nso = &nsos[&m.name];
        let d = nso.dyn32.as_ref().expect("a32 layout holds a32 modules");
        let base = m.base as u32;
        let count = |t: u32| d.rels.iter().filter(|r| r.typ == t).count();
        let program = translator3ds::switch32::program(nso, base).map_err(|e| anyhow!("{}: {e}", m.name))?;
        let t = Instant::now();
        let a = translator3ds::discover::analyze_for(&program, translator3ds::Target::Switch32);
        let text = program.text.bytes.len();
        let (code, literal) = (
            a.count(translator3ds::discover::Byte::Code),
            a.count(translator3ds::discover::Byte::Literal),
        );
        let pct = |n: usize| 100.0 * n as f64 / text.max(1) as f64;
        println!(
            "{} at {base:#010x}: text {text} bytes; {} symbols ({} defined STT_FUNC); {} relocations (RELATIVE {}, \
             ABS32 {}, GLOB_DAT {}, JUMP_SLOT {})",
            m.name,
            d.syms.len(),
            d.syms.iter().filter(|s| s.defined() && s.kind() == STT_FUNC).count(),
            d.rels.len(),
            count(R_ARM_RELATIVE),
            count(R_ARM_ABS32),
            count(R_ARM_GLOB_DAT),
            count(R_ARM_JUMP_SLOT),
        );
        println!(
            "  {} seeds; {} functions; code {code} bytes ({:.1}%), literals {literal} ({:.1}%), together {:.1}%; \
             {} jump tables, {} indirect sites, {} svc sites, {} dead ends ({:.1}s)",
            program.seeds.len(),
            a.functions.len(),
            pct(code),
            pct(literal),
            pct(code + literal),
            a.jump_tables,
            a.indirect_sites,
            a.svc_sites,
            a.dead_ends,
            t.elapsed().as_secs_f64()
        );
        let mut by_source = BTreeMap::new();
        for f in a.functions.values() {
            *by_source.entry(format!("{:?}", f.source)).or_insert(0usize) += 1;
        }
        println!("  functions by how they were found: {by_source:?}");
        a32_census(&m.name, &program, &a, gen)?;
        for (name, addr) in translator3ds::switch32::symbol_addresses(nso, base) {
            if wanted.contains(&name) {
                let starts = a.functions.contains_key(&(addr & !1));
                println!("  {name} at {addr:#010x}: {}", if starts { "a function starts there" } else { "NO function there" });
                found.push((name, starts));
            }
        }
    }
    for w in &wanted {
        if !found.iter().any(|(n, starts)| n == w && *starts) {
            bail!("{w}: not found as a function");
        }
    }
    Ok(())
}

/// `a32-info`'s lowering census of one module under the Ctr and the Switch32 lowering, and its Switch32 C in
/// `gen\<module>` when asked (A32-W2)
fn a32_census(
    module: &str,
    program: &translator3ds::discover::Program,
    analysis: &translator3ds::discover::Analysis,
    gen: Option<&Path>,
) -> Result<()> {
    use translator3ds::codegen::census;
    let mut neon_words = BTreeMap::new();
    for (label, target) in [
        ("before (3DS lowering)", translator3ds::Target::Ctr),
        ("after (Switch32 lowering)", translator3ds::Target::Switch32),
    ] {
        let t = Instant::now();
        let c = census::census(program, analysis, target);
        println!(
            "  census {label}: {} instructions; INTERPRET outside NEON {}, NEON {}; UNDEFINED32 {} ({:.1}s)",
            c.sites(),
            c.interpreted_outside_neon(),
            c.interpreted_neon(),
            c.undefined(),
            t.elapsed().as_secs_f64()
        );
        for (class, n) in &c.classes {
            if *class == "base" && n.interpreted == 0 && n.undefined == 0 {
                continue;
            }
            let examples: Vec<String> = c
                .examples
                .get(class)
                .into_iter()
                .flatten()
                .map(|(at, op)| format!("{at:08x}:{op:08x}"))
                .collect();
            println!(
                "    {class}: {} sites, {} INTERPRET, {} UNDEFINED32{}",
                n.sites,
                n.interpreted,
                n.undefined,
                if examples.is_empty() { String::new() } else { format!(" (e.g. {})", examples.join(" ")) }
            );
        }
        if target == translator3ds::Target::Switch32 {
            neon_words = c.neon_words;
        }
    }
    let Some(gen) = gen else { return Ok(()) };
    let dir = gen.join(module);
    std::fs::create_dir_all(&dir).map_err(|e| anyhow!("{}: {e}", dir.display()))?;
    // the NEON words the Switch32 lowering still interprets, w/ their sites (A32-W4's histogram)
    let list: String = neon_words.iter().map(|(op, n)| format!("{op:08x}\t{n}\n")).collect();
    let tsv = dir.join("neon-interpreted.tsv");
    std::fs::write(&tsv, list).map_err(|e| anyhow!("{}: {e}", tsv.display()))?;
    let t = Instant::now();
    let units = [translator3ds::codegen::Unit { module: None, program, analysis }];
    let files = translator3ds::codegen::generate_for(&units, &[], translator3ds::Target::Switch32);
    let (mut interpret, mut undefined, mut bytes) = (0usize, 0usize, 0usize);
    for (name, text) in &files {
        if name.starts_with("code_") {
            interpret += text.matches("INTERPRET(").count();
            undefined += text.matches("UNDEFINED32(").count();
        }
        bytes += text.len();
        std::fs::write(dir.join(name), text).map_err(|e| anyhow!("{name}: {e}"))?;
    }
    println!(
        "  gen {}: {} files, {} MB; INTERPRET lines {interpret}, UNDEFINED32 lines {undefined} ({:.1}s)",
        dir.display(),
        files.len(),
        bytes >> 20,
        t.elapsed().as_secs_f64()
    );
    Ok(())
}

/// `nxrs-build a32-build <input> --out <dir>` (development, A32-W5): a 32-bit program's modules at their a32 layout
/// places, each module's Switch32 C under `<dir>\gen\<module>`, compiled with the normal toolchain at the flag set
/// the translator3ds C is written for (`cc::GEN3DS_FLAGS`, objects kept under their content key in
/// `<dir>\obj\<module>`) and linked as `<dir>\<module>.dll`; the ExeFS staged in `<dir>\exefs` and the module list in
/// `<dir>\a32.tsv` (name, base, library) for the headless runner `nxos-boot32 <dir>`.
pub fn a32_build(input: &Path, update: &UpdateChoice, keys: Option<PathBuf>, out_dir: &Path, cc_hint: Option<&str>, jobs: usize) -> Result<()> {
    let clang = cc::find_clang(cc_hint)?;
    // the link runs in the object folder: every path absolute
    let out_dir = &std::path::absolute(out_dir)?;
    let game = package::open_game(input, &OpenOptions { keys, update: update.clone() })?;
    let files = &game.exefs.files;
    let mut nsos = BTreeMap::new();
    for (name, raw) in files {
        if let Ok(n) = translator::loader::Nso::parse(raw) {
            nsos.insert(name.clone(), n);
        }
    }
    let layout = translator::loader::layout::layout_a32(&|n: &str| nsos.get(n).filter(|m| m.is_a32()).map(|m| m.size))
        .map_err(|e| anyhow!(e))?;
    if layout.is_empty() {
        bail!("{}: no 32-bit modules", input.display());
    }
    let exefs = out_dir.join("exefs");
    std::fs::create_dir_all(&exefs)?;
    for m in layout.iter().map(|m| m.name.as_str()).chain(["main.npdm"]) {
        if let Some(raw) = files.get(m) {
            crate::write_if_changed(&exefs.join(m), raw)?;
        }
    }
    // the data folder nxos-boot32 gives the os layer (A32-W7): the RomFS marker (the package's RomFS, read in place,
    // not extracted) and control.nacp
    let data = out_dir.join("data");
    std::fs::create_dir_all(&data)?;
    if game.marker.0 != package::marker::NONE {
        crate::write_if_changed(&data.join(game.marker.0), game.marker.1.as_bytes())?;
    }
    if let Some(nacp) = game.control.get("control.nacp") {
        crate::write_if_changed(&data.join("control.nacp"), nacp)?;
    }
    let mut table = String::new();
    for m in &layout {
        let nso = &nsos[&m.name];
        let base = m.base as u32;
        let t = Instant::now();
        let program = translator3ds::switch32::program(nso, base).map_err(|e| anyhow!("{}: {e}", m.name))?;
        let analysis = translator3ds::discover::analyze_for(&program, translator3ds::Target::Switch32);
        let units = [translator3ds::codegen::Unit { module: None, program: &program, analysis: &analysis }];
        let generated = translator3ds::codegen::generate_for(&units, &[], translator3ds::Target::Switch32);
        let gen = out_dir.join("gen").join(&m.name);
        std::fs::create_dir_all(&gen)?;
        let mut bytes = 0usize;
        for (name, text) in &generated {
            bytes += text.len();
            crate::write_if_changed(&gen.join(name), text.as_bytes())?;
        }
        println!(
            "{} at {base:#010x}: {} functions, {} files, {} MB of C ({:.1}s)",
            m.name,
            analysis.functions.len(),
            generated.len(),
            bytes >> 20,
            t.elapsed().as_secs_f64()
        );
        let obj = out_dir.join("obj").join(&m.name);
        std::fs::create_dir_all(&obj)?;
        let t = Instant::now();
        let units: Vec<cc::Unit> = units3ds(&clang, &gen, &obj)?
            .into_iter()
            .filter(|u| u.src.file_name().is_some_and(|n| n != "nxrs_main3ds.c"))
            .collect();
        let rep = cc::compile(&clang, &units, &out_dir.join("_build"), jobs.max(1), &|line: &str| {
            if line.trim().starts_with("compiled ") && !line.contains("/0") {
                println!("  {}", line.trim());
            }
        })?;
        cc::remove_stale_objects(&obj, &units);
        let dll = out_dir.join(format!("{}.dll", m.name));
        let objs: Vec<PathBuf> = units.iter().map(|u| u.obj.clone()).collect();
        cc::link_code_dll(&clang, &objs, &obj, &dll)?;
        println!(
            "  {}: {} of {} units compiled, the rest reused; linked ({:.1}s)",
            dll.display(),
            rep.compiled,
            rep.units,
            t.elapsed().as_secs_f64()
        );
        table.push_str(&format!("{}\t{:#x}\t{}.dll\n", m.name, m.base, m.name));
    }
    crate::write_if_changed(&out_dir.join("a32.tsv"), table.as_bytes())?;
    println!("a32.tsv: {} modules; run nxos-boot32 {}", layout.len(), out_dir.display());
    Ok(())
}

/// `nxrs-build a32-build --fixture --out <dir>` (development, A32-W5): the host's end-to-end fixture
/// (`a32fixture.c`, a freestanding ARMv8-A A32 program) compiled for ARM with the same clang, linked at the code
/// region's base (ld.lld, one segment), its image and symbols taken out (llvm-objcopy, llvm-nm), then translated
/// with translator3ds (Switch32, seeds = its functions) and compiled into `<dir>\fixture.dll` as a game module is.
/// `<dir>\a32.tsv` names it as a raw image: no NSO, no relocations.
pub fn a32_fixture(out_dir: &Path, cc_hint: Option<&str>, jobs: usize) -> Result<()> {
    let clang = cc::find_clang(cc_hint)?;
    let out_dir = &std::path::absolute(out_dir)?;
    let base: u32 = translator::loader::layout::a32::CODE_BASE as u32;
    let tool = |name: &str| clang.path.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let run = |cmd: &mut std::process::Command| -> Result<Vec<u8>> {
        let o = cmd.output().with_context(|| format!("{:?}", cmd.get_program()))?;
        if !o.status.success() {
            bail!("{:?} failed:\n{}{}", cmd.get_program(), String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
        Ok(o.stdout)
    };
    let arm = out_dir.join("arm");
    std::fs::create_dir_all(&arm)?;
    let src = arm.join("fixture.c");
    crate::write_if_changed(&src, include_str!("a32fixture.c").as_bytes())?;
    let (obj, elf, bin) = (arm.join("fixture.o"), arm.join("fixture.elf"), arm.join("fixture.bin"));
    run(std::process::Command::new(&clang.path)
        // softfp: the core-register calling convention, with VFP for the one AAPCS-VFP (`pcs`) call the host-function
        // checks make; no vectorizing (no NEON)
        .args(["--target=armv8a-none-eabi", "-marm", "-mfloat-abi=softfp", "-O1", "-ffreestanding", "-fno-builtin", "-fno-pic"])
        .args(["-fno-vectorize", "-fno-slp-vectorize"])
        .args(["-fno-exceptions", "-fno-unwind-tables", "-fno-asynchronous-unwind-tables", "-c"])
        .arg(&src)
        .arg("-o")
        .arg(&obj))?;
    run(std::process::Command::new(tool("ld.lld"))
        .args(["-N", "-static", "--no-pie", "-e", "_ZN2nn4init5StartEjjPFvvES2_"])
        .arg(format!("-Ttext={base:#x}"))
        .arg(&obj)
        .arg("-o")
        .arg(&elf))?;
    run(std::process::Command::new(tool("llvm-objcopy")).args(["-O", "binary"]).arg(&elf).arg(&bin))?;
    let nm = String::from_utf8_lossy(&run(std::process::Command::new(tool("llvm-nm")).arg(&elf))?).into_owned();
    let mut functions = vec![];
    let mut symbols = String::new();
    let mut end = 0u32;
    for l in nm.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let [addr, kind, name] = f[..] else { continue };
        let Ok(a) = u32::from_str_radix(addr, 16) else { continue };
        if name == "_end" {
            end = a;
        }
        if kind.eq_ignore_ascii_case("t") {
            functions.push(a);
        }
        symbols.push_str(&format!("{a:#x}\t{name}\n"));
    }
    let mut image = std::fs::read(&bin)?;
    if end < base + image.len() as u32 {
        bail!("{}: no _end symbol past the image", elf.display());
    }
    image.resize(((end - base) as usize).next_multiple_of(0x1000), 0);
    let exefs = out_dir.join("exefs");
    std::fs::create_dir_all(&exefs)?;
    crate::write_if_changed(&exefs.join("fixture"), &image)?;
    crate::write_if_changed(&out_dir.join("fixture.sym"), symbols.as_bytes())?;
    let program = translator3ds::discover::Program {
        text: translator3ds::image::Segment { base, bytes: image },
        seeds: functions.iter().map(|&a| (a, translator3ds::discover::Source::Export)).collect(),
        slots: None,
    };
    let analysis = translator3ds::discover::analyze_for(&program, translator3ds::Target::Switch32);
    let units = [translator3ds::codegen::Unit { module: None, program: &program, analysis: &analysis }];
    let generated = translator3ds::codegen::generate_for(&units, &[], translator3ds::Target::Switch32);
    let gen = out_dir.join("gen").join("fixture");
    std::fs::create_dir_all(&gen)?;
    for (name, text) in &generated {
        crate::write_if_changed(&gen.join(name), text.as_bytes())?;
    }
    let obj_dir = out_dir.join("obj").join("fixture");
    std::fs::create_dir_all(&obj_dir)?;
    let units: Vec<cc::Unit> = units3ds(&clang, &gen, &obj_dir)?
        .into_iter()
        .filter(|u| u.src.file_name().is_some_and(|n| n != "nxrs_main3ds.c"))
        .collect();
    cc::compile(&clang, &units, &out_dir.join("_build"), jobs.max(1), &|_| {})?;
    let dll = out_dir.join("fixture.dll");
    cc::link_code_dll(&clang, &units.iter().map(|u| u.obj.clone()).collect::<Vec<_>>(), &obj_dir, &dll)?;
    crate::write_if_changed(&out_dir.join("a32.tsv"), format!("fixture\t{base:#x}\tfixture.dll\traw\n").as_bytes())?;
    println!(
        "fixture: {} functions ({} found), {} bytes at {base:#x}; {}; run nxos-boot32 {}",
        functions.len(),
        analysis.functions.len(),
        end - base,
        dll.display(),
        out_dir.display()
    );
    Ok(())
}

/// `nxrs-build build` of a 32-bit (AArch32) Switch program (A32-W8), as `build_3ds` and the 64-bit build lay a title
/// out: each module's Switch32 C (translator3ds) under `<name>_build\gen32\<module>`, compiled at the flag set that C
/// is written for (objects kept under their content key in `obj32\<module>`) into a code library per module in the
/// data folder (`code32\<module>.dll`, listed in `a32.tsv`); the data folder written as for a 64-bit title (ExeFS,
/// RomFS, control data) and its shaders translated beside the compile; `<name>_code.dll` = an entry file + the whole
/// engine (`nxfront.lib`, entering `nxfront32_main`), and the usual loader `<name>.exe`.
fn build_a32(
    a: &BuildArgs,
    out: &Out,
    game: &package::Game,
    clang: Option<&Clang>,
    t_all: Instant,
) -> Result<Built> {
    let mut timings = vec![];
    let files = &game.exefs.files;
    let portable = a.ios_layout == crate::ios_folder::Layout::Portable;
    let order = translator::loader::layout::order();
    let mut nsos = BTreeMap::new();
    for (name, raw) in files {
        if portable {
            if !order.contains(name) {
                continue;
            }
            crate::ios_portable::check_header(name, raw)?;
        }
        if let Ok(n) = translator::loader::Nso::parse(raw) {
            nsos.insert(name.clone(), n);
        }
        if portable && !nsos.get(name).is_some_and(|n| n.is_a32()) {
            bail!("Cannot export {name}: not a valid A32 NSO");
        }
    }
    let layout = translator::loader::layout::layout_a32(&|n: &str| {
        nsos.get(n).filter(|m| m.is_a32()).map(|m| m.size)
    })
    .map_err(|e| anyhow!("Cannot load the game: {e}"))?;
    if layout.is_empty() {
        bail!("Cannot load the game: {}: its NPDM says 32-bit, but no module is", a.input.display());
    }
    if portable {
        out.say("Exporting a 32-bit (AArch32) program for the standalone player");
    } else {
        out.say("A 32-bit (AArch32) program: translated by the A32 lane (Switch32 C), run by the A32 host");
    }
    for m in &layout {
        out.say(&format!(
            "  {:<8} {:08X}  {:.1} MB",
            m.name,
            m.base,
            m.size as f64 / 1048576.0
        ));
    }
    let title = a
        .name
        .clone()
        .or_else(|| files.get("main.npdm").and_then(|n| npdm_name(n)))
        .unwrap_or_else(|| source_name(&a.input));
    let name = output_name(&title);
    if portable {
        drop(nsos);
        let mut built = crate::ios_portable::export(a, out, game, &layout, &name, &title)?;
        built.timings.push(("total", t_all.elapsed().as_secs_f64()));
        return Ok(built);
    }
    // an iOS build (docs/47 P6) has a folder of its own beside the native one, as a web build has
    // (`<input folder>/nxrs-ios/<name>` for a device, `nxrs-ios-sim/<name>` for the simulator), and everything the
    // app carries is made inside the app from the start: `<app>/<name>` (the one executable), `<app>/<name>_data`
    let outdir = std::path::absolute(a.outdir.clone().unwrap_or_else(|| match a.ios {
        Some(t) => default_ios_outdir(&a.input, &name, t),
        None => default_outdir(&a.input, &name),
    }))?;
    std::fs::create_dir_all(&outdir).with_context(|| format!("creating {}", outdir.display()))?;
    // the game folder form (docs/48 §4.2): `<name>.nxrsgame` with `code/` and `data/`, no app around it
    let ios_folder = match (a.ios, a.ios_layout) {
        (Some(t), crate::ios_folder::Layout::Folder) => {
            crate::ios_folder::layout_goes_with(a.ios_layout, Some(t), a.sign.as_deref()).map_err(|e| anyhow!(e))?;
            Some(outdir.join(format!("{name}{}", crate::ios_folder::SUFFIX)))
        }
        _ => None,
    };
    let ios_app = match &ios_folder {
        Some(_) => None,
        None => a.ios.map(|t| crate::ios::app_dir(t, &outdir, &name)),
    };
    if let Some(app) = &ios_app {
        std::fs::create_dir_all(app).with_context(|| format!("creating {}", app.display()))?;
    }
    if let Some(folder) = &ios_folder {
        if folder.join("program").try_exists()? {
            bail!("{} contains a portable export; choose another --outdir", folder.display());
        }
        std::fs::create_dir_all(folder.join("code")).with_context(|| format!("creating {}", folder.display()))?;
    }
    let base = match &ios_app {
        Some(app) => app.join(&name),
        None => outdir.join(&name),
    };
    let with = |suffix: &str| PathBuf::from(format!("{}{suffix}", base.display()));
    let (exe, dll, data) = match &ios_folder {
        Some(folder) => (
            folder.join("code").join("engine.dylib"),
            with(&format!("_code.{}", dll_ext())),
            folder.join("data"),
        ),
        None => (
            with(exe_ext()),
            with(&format!("_code.{}", dll_ext())),
            with("_data"),
        ),
    };
    if !a.no_build {
        check_writable(&[&exe, &dll])?;
    }
    let build_dir = match &game.applied {
        // (an iOS build's generated C and objects stay outside the app)
        // (the app and the folder form share it: a second form of the same title costs the link and the data)
        _ if a.ios.is_some() => outdir.join(format!("{name}_build")),
        Applied::Separate(_) => with(&format!("_build_v{}", game.exefs.version.unwrap_or(0))),
        Applied::LeftOut => with("_build_base"),
        _ => with("_build"),
    };
    let (gen_root, obj_root) = (build_dir.join("gen32"), build_dir.join("obj32"));

    // ---- translate: each module's Switch32 C, kept while its bytes, base and the generator's C layout are the same
    let t = Instant::now();
    out.say("Analyzing the code...");
    out.progress("analyze", 0, 0);
    out.say("Translating ARM32 to C...");
    // this translator: its discovery can change without the C layout changing (the build of nxrs-build itself)
    let translator = std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| format!("{}:{:?}", m.len(), m.modified().ok()))
        .unwrap_or_default();
    for (i, m) in layout.iter().enumerate() {
        let nso = &nsos[&m.name];
        let gen = gen_root.join(&m.name);
        std::fs::create_dir_all(&gen)?;
        let mut key = Sha256::new();
        key.update(&files[&m.name]);
        key.update(format!("|base:{:#x}|layout:{}|translator:{translator}", m.base, translator3ds::codegen::LAYOUT));
        let key = format!("{:x}", key.finalize());
        let stamp = gen.join("nxrs.gen.key");
        if std::fs::read_to_string(&stamp).ok().as_deref() == Some(key.as_str()) {
            out.say(&format!("  {}: C unchanged since the last build", m.name));
        } else {
            let _ = std::fs::remove_file(&stamp);
            crate::relink::forget(&build_dir);
            let t_gen = Instant::now();
            let program = translator3ds::switch32::program(nso, m.base as u32).map_err(|e| anyhow!("{}: {e}", m.name))?;
            let analysis = translator3ds::discover::analyze_for(&program, translator3ds::Target::Switch32);
            let units = [translator3ds::codegen::Unit { module: None, program: &program, analysis: &analysis }];
            let generated = translator3ds::codegen::generate_for(&units, &[], translator3ds::Target::Switch32);
            let mut bytes = 0usize;
            for (file, text) in &generated {
                bytes += text.len();
                crate::write_if_changed(&gen.join(file), text.as_bytes())?;
            }
            // files are named after their functions' content: a previous translation's are not this one's
            for e in std::fs::read_dir(&gen)?.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if (n.ends_with(".c") || n.ends_with(".h")) && !generated.iter().any(|(f, _)| *f == n) {
                    std::fs::remove_file(e.path())?;
                }
            }
            out.say(&format!(
                "  {}: {} functions, {} files, {:.1} MB of C ({:.0}s)",
                m.name,
                analysis.functions.len(),
                generated.len(),
                bytes as f64 / 1e6,
                t_gen.elapsed().as_secs_f64()
            ));
            std::fs::write(&stamp, &key)?;
        }
        out.progress("translate", i + 1, layout.len());
    }
    timings.push(("translate", t.elapsed().as_secs_f64()));

    // ---- data folder
    let t = Instant::now();
    out.progress("data", 0, 0);
    let said_at = std::cell::Cell::new(Instant::now());
    let progress = |done: u64, total: u64| {
        let mb = |b: u64| (b >> 20) as usize;
        out.progress("data", mb(done), mb(total));
        if said_at.get().elapsed().as_secs() >= 5 && done < total {
            out.say(&format!("RomFS: {} of {} MB written", mb(done), mb(total)));
            said_at.set(Instant::now());
        }
    };
    game.write_data_with(&data, &|m: &str| out.say(m), &progress)?;
    // a game folder's table lies beside the libraries it names, in `code/` (docs/48 §4.2)
    let code_folder = if ios_folder.is_some() {
        "."
    } else if ios_app.is_some() {
        crate::ios::CODE_FOLDER
    } else {
        "code32"
    };
    let table: String = layout
        .iter()
        // an iOS app keeps its code libraries where every signing tool looks for nested code, `<app>/Frameworks`
        // (the table's paths are relative to its folder, the data folder inside the app)
        .map(|m| format!("{}\t{:#x}\t{code_folder}/{}.{}\n", m.name, m.base, m.name, dll_ext()))
        .collect();
    match &ios_folder {
        Some(folder) => {
            crate::write_if_changed(&folder.join("code").join("a32.tsv"), table.as_bytes())?;
            // (a folder written before the table moved)
            let _ = std::fs::remove_file(data.join("a32.tsv"));
        }
        None => {
            crate::write_if_changed(&data.join("a32.tsv"), table.as_bytes())?;
        }
    }
    let ini = with(".ini");
    // (an iOS app's settings file is made in its Documents folder at the first start: the bundle is read-only)
    if !ini.exists() && a.ios.is_none() {
        std::fs::write(&ini, ini_text(&name))?;
    }
    timings.push(("data", t.elapsed().as_secs_f64()));
    out.progress("data", 1, 1);
    if a.no_build {
        return Ok(Built { exe, data, timings });
    }
    let clang = clang.ok_or_else(|| anyhow!("no compiler"))?;
    let ios_clang = match a.ios {
        Some(t) => Some(clang.for_ios(t)?),
        None => None,
    };
    let clang = ios_clang.as_ref().unwrap_or(clang);
    // the host's engine library; an iOS build links the target's own (`ios::link_exe` finds it)
    let engine = match a.ios {
        Some(t) => cc::Engine { lib: crate::ios::find_engine(t)?, front: true },
        None => cc::find_engine(true, clang.gnu)?,
    };

    // ---- shaders (beside the compile), compile and link
    let compile_link = |timings: &mut Vec<(&'static str, f64)>| -> Result<()> {
        let t = Instant::now();
        // the link record (`relink`) describes a finished build: gone until this one's link succeeds
        crate::relink::forget(&build_dir);
        out.say(&format!(
            "Compiling with {} {} ({}, {} at a time)...",
            clang.path.file_name().unwrap().to_string_lossy(),
            clang.version.trim_start_matches("clang version "),
            cc::GEN3DS_FLAGS[..3].join(" "),
            a.jobs.max(1)
        ));
        let code = match (&ios_folder, &ios_app) {
            (Some(folder), _) => folder.join("code"),
            (None, Some(app)) => {
                // (a build from before the libraries moved left them in the data folder)
                let _ = std::fs::remove_dir_all(data.join("code32"));
                app.join("Frameworks")
            }
            (None, None) => data.join("code32"),
        };
        std::fs::create_dir_all(&code)?;
        let (mut compiled, mut total) = (0, 0);
        for m in &layout {
            let (gen, obj) = (gen_root.join(&m.name), obj_root.join(&m.name));
            std::fs::create_dir_all(&obj)?;
            let units: Vec<cc::Unit> = units3ds(clang, &gen, &obj)?
                .into_iter()
                .filter(|u| u.src.file_name().is_some_and(|n| n != "nxrs_main3ds.c"))
                .collect();
            let n = units.len();
            let rep = cc::compile(clang, &units, &build_dir, a.jobs.max(1), &|line: &str| {
                out.say(&format!("  {}: {}", m.name, line.trim()));
                if let Some((d, _)) = line
                    .trim()
                    .strip_prefix("compiled ")
                    .and_then(|r| r.split_once(' '))
                    .and_then(|(dn, _)| dn.split_once('/'))
                {
                    out.progress("compile", total + d.parse().unwrap_or(0), total + n);
                }
            })?;
            cc::remove_stale_objects(&obj, &units);
            compiled += rep.compiled;
            total += rep.units;
            let lib = code.join(format!("{}.{}", m.name, dll_ext()));
            let objs: Vec<PathBuf> = units.iter().map(|u| u.obj.clone()).collect();
            cc::link_code_dll(clang, &objs, &obj, &lib)?;
            // iOS loads only signed code: each module library gets an ad-hoc signature where it lies in the app
            // (a game folder's libraries are stripped and signed when the folder is finished)
            if ios_app.is_some() {
                crate::ios::sign_library(&lib)?;
            }
            out.say(&format!("  {}: {} of {} units compiled, the rest reused; {}", m.name, rep.compiled, rep.units, lib.display()));
        }
        out.say(&format!("  compile: {compiled} of {total} units compiled, the rest reused ({:.1}s)", t.elapsed().as_secs_f64()));
        timings.push(("compile", t.elapsed().as_secs_f64()));
        let t = Instant::now();
        let linked = if a.ios.is_some() { &exe } else { &dll };
        out.say(&format!("Linking {} ...", linked.file_name().unwrap().to_string_lossy()));
        out.progress("link", 0, 0);
        out.say(&format!("  with {} (nxfront32_main)", engine.lib.file_name().unwrap().to_string_lossy()));
        let obj = Host::Front32.obj_dir(&build_dir);
        std::fs::create_dir_all(&obj)?;
        // a game folder: the engine as a library of its own, entered through `nxrs_mobile_start` (docs/48 §4.3)
        if let (Some(target), Some(_)) = (a.ios, &ios_folder) {
            crate::ios_folder::link_engine(target, crate::ios_folder::KIND_A32, &obj, &exe)?;
            out.progress("link", 1, 1);
            timings.push(("link", t.elapsed().as_secs_f64()));
            return Ok(());
        }
        let src = obj.join("nxrs_main32.c");
        crate::write_if_changed(&src, cc::main32_c(cfg!(windows)).as_bytes())?;
        let unit = cc::Unit {
            obj: obj.join("nxrs_main32.o"),
            src,
            flags: clang.gen3ds_flags(),
            headers: cc::headers_key(clang, &[])?,
        };
        cc::compile(clang, std::slice::from_ref(&unit), &build_dir, 1, &|_| {})?;
        let objs = std::slice::from_ref(&unit.obj);
        // iOS: one executable (the entry file, the engine, the app's `main`), no code library and no loader, and no
        // link record (`relink` is not offered for iOS, docs/47 P6)
        if let Some(target) = a.ios {
            crate::ios::link_exe(target, "nxrs_game_main", objs, &obj, &exe)?;
            out.progress("link", 1, 1);
            timings.push(("link", t.elapsed().as_secs_f64()));
            return Ok(());
        }
        cc::link_dll(clang, objs, &engine, &obj, &dll)?;
        cc::link_exe(clang, &obj, &exe)?;
        LinkRecord::of(&name, clang, Host::Front32, objs).write(&build_dir)?;
        out.progress("link", 1, 1);
        timings.push(("link", t.elapsed().as_secs_f64()));
        Ok(())
    };
    let (built, shader_secs) = std::thread::scope(|s| {
        let data = &data;
        let sh = std::thread::Builder::new()
            .name("shader prebuild".into())
            .spawn_scoped(s, move || {
                let t = Instant::now();
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shaders_step(out, data, None, false, a))).is_err() {
                    out.say("shaders: not translated at build time (the prebuild stopped); the game translates them while it runs");
                }
                t.elapsed().as_secs_f64()
            })
            .expect("shader prebuild thread");
        let r = compile_link(&mut timings);
        if r.is_ok() && !sh.is_finished() {
            out.say("The game is built; its shaders are still being translated...");
        }
        (r, sh.join().unwrap_or(0.0))
    });
    built?;
    timings.push(("shaders", shader_secs));
    timings.push(("total", t_all.elapsed().as_secs_f64()));
    out.say(&format!("Built {}", exe.display()));
    // iOS, the game folder: cover, notices, the libraries stripped and signed, `game.json`
    if let (Some(target), Some(folder)) = (a.ios, &ios_folder) {
        let version = control_version(&data).unwrap_or_else(|| "1.0".into());
        let shown = title_of_control(&data).unwrap_or_else(|| title.clone());
        let id = match a.sign.as_deref().filter(|s| !s.eq_ignore_ascii_case("none")) {
            Some(sha1) if target == crate::ios::Target::Device => Some(crate::ios_folder::identity(sha1)?),
            _ => None,
        };
        let signer = id
            .as_ref()
            .map_or(crate::ios_folder::Signer::AdHoc, crate::ios_folder::Signer::Identity);
        let meta = crate::ios_folder::Meta {
            title: &shown,
            title_id: game.exefs.title_id.unwrap_or(0),
            version: &version,
            name: &name,
            arch: "a32",
            update: game.exefs.version.map(|v| format!("{version} (v{v})")),
            dlc: vec![],
        };
        out.say(&format!("Finishing {} ...", folder.display()));
        let json = crate::ios_folder::finish(target, folder, &meta, &signer, &|m: &str| out.say(m))?;
        match &id {
            Some(i) => out.say(&format!("  code signed as {} ({})", i.team_name, i.team_id)),
            None => out.say("  code signed ad-hoc (the simulator's)"),
        }
        out.say(&format!("  {}", json.display()));
        std::fs::write(outdir.join("build.json"), crate::ios_folder::build_json(target, folder, &meta, &signer))?;
        return Ok(Built { exe, data, timings });
    }
    // iOS: the app around the executable (plist, icon, notices, the ad-hoc signature), and a device build's `.ipa`
    if let (Some(target), Some(app)) = (a.ios, &ios_app) {
        let libraries = crate::ios::library_paths(layout.iter().map(|m| m.name.as_str()));
        let exe = finish_ios(a, out, target, app, &data, &outdir, &name, &title, game.exefs.title_id, &libraries)?;
        return Ok(Built { exe, data, timings });
    }
    // macOS: the same `.app` bundle as a 64-bit build (the launcher and the player resolve it there)
    #[cfg(target_os = "macos")]
    {
        let ini = with(".ini");
        let (exe, data) = package_macos(&name, &outdir, &exe, &dll, &data, &ini, out)?;
        return Ok(Built { exe, data, timings });
    }
    #[allow(unreachable_code)]
    Ok(Built { exe, data, timings })
}

#[allow(clippy::too_many_arguments)]
fn finish_ios(
    a: &BuildArgs, out: &Out, target: crate::ios::Target, app: &Path, data: &Path,
    outdir: &Path, name: &str, title: &str, title_id: Option<u64>, libraries: &[String],
) -> Result<PathBuf> {
    let version = control_version(data).unwrap_or_else(|| "1.0".into());
    let prefix = crate::ios::bundle_prefix(std::env::var("NXRS_IOS_BUNDLE_PREFIX").ok().as_deref())
        .map_err(|e| anyhow!(e))?;
    let bundle_id = crate::ios::title_bundle_id_under(&prefix, title_id.unwrap_or(0));
    let info = crate::ios::AppInfo {
        exe: name,
        bundle_id: &bundle_id,
        display: &title_of_control(data).unwrap_or_else(|| title.to_owned()),
        version: &version,
    };
    if !crate::ios::add_icon(app, &data.join("icon_AmericanEnglish.dat"))? {
        out.say("  no icon in the title's control data: the app has none");
    }
    crate::ios::finish_app(target, app, &info, crate::ios::device_entitlements(libraries))?;
    // A requested identity is exact: no fallback to another identity or an unsigned package.
    let signed = match a.sign.as_deref().filter(|s| !s.eq_ignore_ascii_case("none")) {
        Some(sha1) if target == crate::ios::Target::Device => {
            let s = crate::ios::sign_app(app, sha1, &bundle_id, libraries, None)?;
            out.say(&format!("  signed as {} ({}), profile {}", s.team_name, s.team_id, s.profile.display()));
            Some(s)
        }
        Some(_) => bail!("--sign with an identity is for --target ios (a simulator app is ad-hoc signed)"),
        None => None,
    };
    let ipa = if target == crate::ios::Target::Device {
        let ipa = outdir.join(format!("{name}.ipa"));
        out.say(&format!("Packing {} ...", ipa.display()));
        let bytes = crate::ios::write_ipa(app, &ipa)?;
        out.say(&format!(
            "  {} MB, {}",
            bytes >> 20,
            if signed.is_some() { "signed" } else { "unsigned (ad-hoc signature)" }
        ));
        if !crate::ios::ipa_is_whole(&ipa, bytes) {
            bail!("{} is not a whole .ipa", ipa.display());
        }
        Some((ipa, bytes))
    } else {
        None
    };
    // The `.ipa` is the deliverable: once it is whole, `Payload/` (a second full copy of the game) goes, after
    // `build.json` says so (docs/waves/BUILD-CLEANUP2.md; `NXRS_KEEP_PAYLOAD=1` keeps it).
    let drop_app = ipa.is_some() && !crate::ios::keep_payload();
    let json = |kept: bool| {
        crate::ios::build_json_with(
            target, &info, app, ipa.as_ref().map(|i| i.0.as_path()), libraries, signed.as_ref(), kept,
        )
    };
    std::fs::write(outdir.join("build.json"), json(!drop_app))?;
    if let (true, Some((ipa, bytes))) = (drop_app, &ipa) {
        match crate::ios::drop_payload(app, ipa, *bytes) {
            Ok(true) => out.say("  Payload/ removed (the .ipa holds the app); NXRS_KEEP_PAYLOAD=1 keeps it"),
            Ok(false) => {}
            Err(e) => {
                out.say(&format!("  Payload/ could not be removed: {e:#}"));
                std::fs::write(outdir.join("build.json"), json(true))?;
            }
        }
    }
    Ok(match ipa {
        Some((ipa, _)) => ipa,
        None => app.to_path_buf(),
    })
}

/// the built-in 3DS retail key set. There is no key-file override: `--keys` stays the Switch
/// `prod.keys`, and a 3DS title is always decrypted with the keys compiled into the engine.
fn builtin_3ds_keys() -> Result<translator3ds::cia3ds::KeyBag> {
    translator3ds::cia3ds::KeyBag::builtin()
        .map_err(|e| anyhow!("the built-in 3DS keys could not be read: {e}"))
}

/// `NXRS_3DS_SEEDDB`, else the launcher data folder's `keys\seeddb.bin` (honouring
/// `NXRS_DATA_DIR`, `card3ds::seeddb`); absent is fine. A seed is per-title data, not a key, and
/// never replaces the built-in key set.
fn three_ds_seeddb() -> Result<Option<translator3ds::cia3ds::seeddb::SeedDb>> {
    crate::card3ds::seeddb()
}

/// the data file the 3DS runtime's interpreter writes its interpreted addresses to (3DS-W2);
/// this build reads them back as function starts when a previous run left them
const HINTS_FILE: &str = "discovered.tsv";

/// `nxrs-build build <game>.3ds|.cia|.cxi`: open, translate (exe + CRO programs as C), stage the
/// data folder (programs, romfs/, control.smdh, romfs.source), then (without `--no-build`) compile
/// the C at the 3DS flags and link `<name>_code.dll` with nxfront3ds.lib and the loader
/// `<name>.exe` (3DS-RUN).
fn build_3ds(a: &BuildArgs, out: &Out) -> Result<Built> {
    let mut timings = vec![];
    if a.web {
        bail!(
            "the 3DS web lane is a later wave (3DS-W7): build this title with --no-build for now"
        );
    }
    if a.interp_only {
        bail!("--interp-only is the Switch interpreter's diagnostic; the 3DS one is a later wave (3DS-W2)");
    }
    if matches!(a.update, UpdateChoice::Package(_)) {
        bail!("update CIAs are a later wave for 3DS titles: build the game alone for now");
    }
    if a.chunk.is_some() {
        out.say("nxrs-build: ignored (--chunk: the 3DS translator sizes its chunks itself)");
    }
    out.say("nxrs - use your own copy of the game. No games included; Switch titles need your own prod.keys. Encrypted 3DS dumps are read with the built-in keys.");
    if let Some(i) = &a.ignored {
        out.say(i);
    }
    out.progress("open", 0, 0);
    let keys = builtin_3ds_keys()?;
    let seeddb = three_ds_seeddb()?;
    let game = translator3ds::title::open_with_seeddb(&a.input, &keys, seeddb.as_ref())
        .map_err(|e| anyhow!("Cannot load the game: {e}"))?;
    if game.title.is_encrypted() {
        out.say("3DS keys: builtin");
    }
    let mods = translator3ds::Mods::default();
    // module lines: the exe and every CRO the RomFS carries, where each runs and how big it is
    let programs = translator3ds::programs(&game.title, mods)
        .map_err(|e| anyhow!("Cannot read the game's code: {e}"))?;
    for (name, program) in &programs {
        out.say(&format!(
            "  {:<10} {:08X}  code {:.1} MB",
            name,
            program.text.base,
            program.text.bytes.len() as f64 / 1048576.0
        ));
    }
    let title = a.name.clone().unwrap_or_else(|| source_name(&a.input));
    let name = output_name(&title);
    let outdir = std::path::absolute(
        a.outdir
            .clone()
            .unwrap_or_else(|| default_outdir(&a.input, &name)),
    )?;
    std::fs::create_dir_all(&outdir).with_context(|| format!("creating {}", outdir.display()))?;
    let base = outdir.join(&name);
    let with = |suffix: &str| PathBuf::from(format!("{}{suffix}", base.display()));
    let data = with("_data");
    let (gen, obj) = (with("_build").join("gen"), with("_build").join("obj"));
    std::fs::create_dir_all(&obj)?;
    // the code a previous run's interpreter had to reach starts new functions (3DS-W2 writes the file)
    let hints = translator3ds::hints::read_hints(
        &std::fs::read_to_string(data.join(HINTS_FILE)).unwrap_or_default(),
    );
    // the gen key: the programs' bytes and the options; an unchanged title is not translated again
    let mut key = Sha256::new();
    for (name, program) in &programs {
        key.update(name.as_bytes());
        key.update(&program.text.bytes);
    }
    key.update(format!("|hints:{hints:?}"));
    // and the generator's C layout, so a translator that writes other C does not reuse the last one's
    key.update(format!("|layout:{}", translator3ds::codegen::LAYOUT));
    let key = format!("{:x}", key.finalize());
    let stamp = gen.join("nxrs.gen.key");
    let reuse = std::fs::read_to_string(&stamp).ok().as_deref() == Some(key.as_str())
        && gen.join("recomp.h").is_file();
    let t = Instant::now();
    out.say("Analyzing the code...");
    out.progress("analyze", 0, 0);
    let functions = std::sync::atomic::AtomicUsize::new(0);
    let chunks;
    if reuse {
        chunks = std::fs::read_dir(&gen)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".c"))
            .count();
    } else {
        let _ = std::fs::remove_file(&stamp);
        crate::relink::forget(&with("_build"));
        let t_gen = Instant::now();
        let generated = translator3ds::gen::generate(
            &game.title,
            mods,
            translator3ds::gen::GenOptions3ds {
                dir: &gen,
                overrides: None,
                hints,
            },
            &|event| match event {
                translator3ds::gen::Event::Generated { functions: fns, .. } => {
                    functions.store(fns, std::sync::atomic::Ordering::Relaxed);
                }
                translator3ds::gen::Event::Note(line) => out.say(&format!("  {line}")),
            },
        )
        .map_err(|e| anyhow!("Cannot translate the game: {e}"))?;
        chunks = generated
            .sources
            .iter()
            .filter(|name| name.ends_with(".c"))
            .count();
        let bytes = generated
            .sources
            .iter()
            .filter_map(|name| std::fs::metadata(gen.join(name)).ok())
            .map(|m| m.len())
            .sum::<u64>();
        out.say("Translating ARM11/Thumb to C...");
        out.say(&format!(
            "  C generated: {chunks}/{chunks} chunks ({:.0}s)",
            t_gen.elapsed().as_secs_f64()
        ));
        out.progress("translate", chunks, chunks);
        out.say(&format!(
            "C code: {} files, {:.1} MB, {} functions",
            generated.sources.len(),
            bytes as f64 / 1e6,
            functions.load(std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&stamp, &key)?;
    }
    if reuse {
        out.say("Translating ARM11/Thumb to C...");
        out.say(&format!(
            "  C generated: {chunks}/{chunks} chunks (unchanged since the last build)"
        ));
        out.progress("translate", chunks, chunks);
    }
    timings.push(("translate", t.elapsed().as_secs_f64()));

    // ---- data folder (the RomFS is written into it: @progress in MB, a RomFS: line every few seconds)
    let t = Instant::now();
    out.progress("data", 0, 0);
    let said_at = std::cell::Cell::new(Instant::now());
    let progress = |done: u64, total: u64| {
        let mb = |b: u64| (b >> 20) as usize;
        out.progress("data", mb(done), mb(total));
        if said_at.get().elapsed().as_secs() >= 5 && done < total {
            out.say(&format!("RomFS: {} of {} MB written", mb(done), mb(total)));
            said_at.set(Instant::now());
        }
    };
    game.write_data_with(&data, &|m: &str| out.say(m), &progress)?;
    let ini = with(".ini");
    if !ini.exists() {
        std::fs::write(&ini, ini_text(&name))?;
    }
    timings.push(("data", t.elapsed().as_secs_f64()));
    out.progress("data", 1, 1);
    if a.no_build {
        return Ok(Built {
            exe: with(".exe"),
            data,
            timings,
        });
    }
    // ---- compile and link (docs/36 §7): the generated C at the 3DS flag set, one object per file kept under its
    // content key, then `<name>_code.dll` = the objects + the 3DS engine (nxfront3ds.lib) + nxrs_game_main, and the
    // same loader `<name>.exe` the Switch games have
    let clang = cc::find_clang(a.cc.as_deref())?;
    let engine = cc::find_engine3ds(clang.gnu)?;
    // the loader's name: the same `<name>` the Switch builds emit (macOS's is inside the .app-less flat folder;
    // Windows keeps `.exe`)
    let (exe, dll) = (with(exe_ext()), with(&format!("_code.{}", dll_ext())));
    let t = Instant::now();
    // the link record (`relink`) describes a finished build: gone until this one's link succeeds
    crate::relink::forget(&with("_build"));
    let units = units3ds(&clang, &gen, &obj)?;
    out.say(&format!(
        "Compiling with {} {} ({}, {} at a time)...",
        clang.path.file_name().unwrap().to_string_lossy(),
        clang.version.trim_start_matches("clang version "),
        cc::GEN3DS_FLAGS[..3].join(" "),
        a.jobs.max(1)
    ));
    let total = units.len();
    let rep = cc::compile(&clang, &units, &with("_build"), a.jobs.max(1), &|line: &str| {
        out.say(line);
        if let Some((d, n)) = line
            .trim()
            .strip_prefix("compiled ")
            .and_then(|r| r.split_once(' '))
            .and_then(|(dn, _)| dn.split_once('/'))
        {
            out.progress("compile", d.parse().unwrap_or(0), n.parse().unwrap_or(total));
        }
    })?;
    cc::remove_stale_objects(&obj, &units);
    out.say(&format!(
        "  compile: {} of {} units compiled, the rest reused ({:.1}s)",
        rep.compiled, rep.units, rep.seconds
    ));
    timings.push(("compile", t.elapsed().as_secs_f64()));
    let t = Instant::now();
    out.say(&format!("Linking {} ...", dll.file_name().unwrap().to_string_lossy()));
    out.progress("link", 0, 0);
    out.say(&format!(
        "  with {} (nxfront3ds_main)",
        engine.lib.file_name().unwrap().to_string_lossy()
    ));
    let objs: Vec<PathBuf> = units.iter().map(|u| u.obj.clone()).collect();
    cc::link_dll(&clang, &objs, &engine, &obj, &dll)?;
    cc::link_exe(&clang, &obj, &exe)?;
    LinkRecord::of(&name, &clang, Host::Front3ds, &objs).write(&with("_build"))?;
    out.progress("link", 1, 1);
    timings.push(("link", t.elapsed().as_secs_f64()));
    out.say(&format!("Built {}", exe.display()));
    Ok(Built { exe, data, timings })
}

/// the code library's extension on this host
fn dll_ext() -> &'static str {
    if cfg!(target_os = "linux") {
        "so"
    } else if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "dll"
    }
}

/// the loader's extension on this host (empty on macOS: the loader is `<name>` inside the `.app` bundle)
fn exe_ext() -> &'static str {
    if cfg!(target_os = "macos") {
        ""
    } else if cfg!(target_os = "linux") {
        ""
    } else {
        ".exe"
    }
}

/// The compile units of a generated 3DS tree: every `.c` translator3ds wrote under `gen` (each keyed by the
/// headers it includes) and the entry file `nxrs_main3ds.c`, each into `obj` at the 3DS flags.
fn units3ds(clang: &cc::Clang, gen: &Path, obj: &Path) -> Result<Vec<cc::Unit>> {
    let mut sources: Vec<PathBuf> = vec![];
    for e in std::fs::read_dir(gen).with_context(|| format!("{}", gen.display()))?.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("c") {
            sources.push(p);
        }
    }
    sources.sort();
    let main = obj.join("nxrs_main3ds.c");
    crate::write_if_changed(&main, cc::main3ds_c(cfg!(windows)).as_bytes())?;
    sources.push(main);
    let flags: Vec<String> = clang
        .gen3ds_flags()
        .into_iter()
        .chain([format!("-I{}", gen.display())])
        .collect();
    // each object is keyed by the generated headers its own file reaches (3DS-MOON2, C-18): a code file
    // includes recomp.h only, so a function a hints build adds (a new prototype in functions.h) no longer
    // misses every object; entries.c and the overrides, which include the function headers, still see it
    let mut keys: std::collections::HashMap<Vec<PathBuf>, String> = Default::default();
    let mut units = vec![];
    for src in sources {
        let reached = included_headers(&src, gen);
        let key = match keys.get(&reached) {
            Some(key) => key.clone(),
            None => {
                let key = cc::headers_key(clang, &reached)?;
                keys.insert(reached, key.clone());
                key
            }
        };
        units.push(cc::Unit {
            obj: obj.join(src.file_name().unwrap()).with_extension("o"),
            src,
            flags: flags.clone(),
            headers: key,
        });
    }
    Ok(units)
}

/// the generated headers a C file reaches through its `#include "..."` lines (and theirs), sorted; quoted
/// includes resolve against the file's own folder, then `gen` (the -I the units compile with)
fn included_headers(src: &Path, gen: &Path) -> Vec<PathBuf> {
    let mut found: std::collections::BTreeSet<PathBuf> = Default::default();
    let mut pending = vec![src.to_path_buf()];
    while let Some(file) = pending.pop() {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        for line in text.lines().map(str::trim_start).filter(|l| l.starts_with("#include")) {
            let Some(name) = line.split('"').nth(1) else { continue };
            let near = file.parent().map(|d| d.join(name));
            let Some(path) = near.filter(|p| p.is_file()).or_else(|| Some(gen.join(name)).filter(|p| p.is_file()))
            else {
                continue;
            };
            if found.insert(path.clone()) {
                pending.push(path);
            }
        }
    }
    found.into_iter().collect()
}

/// An application assembler needs linked programs before signing or swapping the bundle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Product {
    Standalone,
    Stage,
}

pub fn build(a: &BuildArgs, out: &Out, selected: Option<&package::Game>, product: Product) -> Result<Built> {
    let t_all = Instant::now();
    let mut timings = vec![];
    let portable = a.ios_layout == crate::ios_folder::Layout::Portable;
    if portable {
        crate::ios_folder::layout_goes_with(a.ios_layout, a.ios, a.sign.as_deref()).map_err(|e| anyhow!(e))?;
    }
    if !a.input.exists() {
        bail!("Cannot load the game: {} does not exist", a.input.display());
    }
    // the container family first: a 3DS dump (.3ds cart image, .cia or .cxi/.app) never enters the
    // Switch flow below (its package reader would refuse it)
    if is_3ds(&a.input)? {
        if portable {
            bail!("--ios-layout portable needs a 32-bit Switch program, not a 3DS dump");
        }
        return build_3ds(a, out);
    }
    // the compiler and the runtime are checked first, not after minutes of translation
    let clang = if a.no_build || portable {
        None
    } else if a.web {
        Some(cc::find_emcc()?)
    } else {
        Some(cc::find_clang(a.cc.as_deref())?)
    };
    out.say("nxrs - use your own copy of the game. No games included; Switch titles need your own prod.keys. Encrypted 3DS dumps are read with the built-in keys.");
    if let Some(i) = &a.ignored {
        out.say(i);
    }
    out.progress("open", 0, 0);
    let opened;
    let game = if let Some(game) = selected {
        game
    } else {
        opened = package::open_game(
            &a.input,
            &OpenOptions {
                keys: a.keys.clone(),
                update: a.update.clone(),
            },
        )
        .map_err(|e| anyhow!("Cannot load the game: {e}"))?;
        &opened
    };
    if game.exefs.files.is_empty() {
        bail!(
            "Cannot load the game: {} has no ExeFS modules",
            a.input.display()
        );
    }
    if game
        .exefs
        .files
        .get("main.npdm")
        .and_then(|n| npdm_is_32bit(n))
        == Some(true)
    {
        // the web build and the interpreter diagnostic have no 32-bit form yet (the A32 host is native, and there is
        // no A32 interpreter)
        if a.web || a.interp_only {
            bail!(
                "Cannot build {} for {}: it is a 32-bit (AArch32) program, which nxrs builds natively only",
                a.input.display(),
                if a.web { "the web" } else { "--interp-only" }
            );
        }
        if a.ios.is_some() && !portable && !cfg!(target_os = "macos") {
            bail!("Cannot build {} for iOS here: an iOS app is built on a Mac with Xcode's iOS platform", a.input.display());
        }
        if product == Product::Stage {
            bail!("Multi-program Apple staging requires AArch64");
        }
        return build_a32(a, out, game, clang.as_ref(), t_all);
    }
    let clang = if let Some(t) = a.ios {
        if a.ios_layout != crate::ios_folder::Layout::App {
            bail!("64-bit iOS programs require --ios-layout app; folder and portable require AArch32");
        }
        if !cfg!(target_os = "macos") {
            bail!("An iOS app is built on a Mac with Xcode's iOS platform");
        }
        if !game.exefs.files.contains_key("sdk") || !game.exefs.files.contains_key("main.npdm") {
            bail!("A native 64-bit iOS app needs an SDK title with main.npdm");
        }
        clang.map(|c| c.for_ios(t)).transpose()?
    } else {
        clang
    };
    // a title on Nintendo's SDK runs on the whole engine; homebrew brings its own and gets the runtime alone
    let engine = match (&clang, a.ios) {
        // the web build links no engine library yet: its runtime joins the module in docs/35 W1
        (Some(c), _) if c.web.is_some() => None,
        (Some(_), Some(t)) => Some(cc::Engine {
            lib: crate::ios::find_engine(t)?,
            front: true,
        }),
        // a retail title (Nintendo's rtld and an NPDM beside its sdk); the runtime's own homebrew has neither
        (Some(c), None) => Some(cc::find_engine(
            game.exefs.files.contains_key("sdk")
                && (game.exefs.files.contains_key("rtld")
                    || game.exefs.files.contains_key("main.npdm")),
            c.gnu,
        )?),
        (None, _) => None,
    };
    let first_base = if let Some(t) = a.ios {
        crate::ios_layout::first(t == crate::ios::Target::Sim)
    } else if a.web {
        translator::loader::layout::WEB_FIRST_BASE
    } else {
        translator::loader::layout::FIRST_BASE
    };
    for m in module_lines(&game.exefs.files, first_base)? {
        out.say(&format!(
            "  {:<8} {:010X}  code {:.1} MB  build id {}",
            m.name,
            m.base,
            m.text as f64 / 1048576.0,
            m.build_id
        ));
    }
    let builds = crate::profile::module_builds(&game.exefs.files);
    let prof = crate::profile::find(game.exefs.title_id, &builds);
    out.say(&crate::profile::line(&prof, game.exefs.title_id, &builds));
    let patch_text = crate::profile::patch_table(&builds, out)?;
    let mut stub_facts: Option<String> = None;
    let patch_text =
        if std::env::var("NXRS_NO_PROFILE_PATCHES").is_ok_and(|v| !v.is_empty() && v != "0") {
            patch_text
        } else {
            let (sites, said) = crate::profile::match_sites(&prof, &game.exefs.files, &builds);
            for l in &said {
                out.say(&format!("patch matched: {l}"));
            }
            let text = crate::profile::with_match_sites(patch_text, &sites);
            let st = crate::profile::stubs(&prof, &game.exefs.files, &builds);
            for l in &st.said {
                out.say(&format!("patch stub: {l}"));
            }
            stub_facts = Some(st.facts());
            let (fence, said) = crate::profile::trinity_sites(&game.exefs.files, &builds);
            for l in &said {
                out.say(&format!("patch: {l}"));
            }
            crate::profile::with_lines(crate::profile::with_lines(text, &st.lines), &fence)
        };
    // NXRS_PROBE=<module>:<offset>,...: probe points the translator places (rt_probe logs the registers there)
    let probes = probe_lines(&std::env::var("NXRS_PROBE").unwrap_or_default())?;
    for l in &probes {
        out.say(&format!("probe: {l}"));
    }
    let patch_text = crate::profile::with_lines(patch_text, &probes);
    let title = a
        .name
        .clone()
        .or_else(|| game.exefs.files.get("main.npdm").and_then(|n| npdm_name(n)))
        .unwrap_or_else(|| source_name(&a.input));
    let name = output_name(&title);
    let web_title_id = game.exefs.title_id;
    let outdir = std::path::absolute(a.outdir.clone().unwrap_or_else(|| {
        if let Some(t) = a.ios {
            default_ios_outdir(&a.input, &name, t)
        } else if a.web {
            default_web_outdir(&a.input, &name)
        } else {
            default_outdir(&a.input, &name)
        }
    }))?;
    std::fs::create_dir_all(&outdir).with_context(|| format!("creating {}", outdir.display()))?;
    let ios_app = a.ios.map(|t| crate::ios::app_dir(t, &outdir, &name));
    if let Some(app) = &ios_app {
        std::fs::create_dir_all(app)?;
    }
    let base = ios_app.as_ref().unwrap_or(&outdir).join(&name);
    let with = |suffix: &str| PathBuf::from(format!("{}{suffix}", base.display()));
    // Linux: `<name>` and `<name>_code.so`; macOS: `<name>` and `<name>_code.dylib` (inside the `.app` after the
    // build); web: `game.js` and `game.wasm` (the folder is the game's)
    let (exe, dll, data) = if a.web {
        (
            outdir.join("game.js"),
            outdir.join("game.wasm"),
            with("_data"),
        )
    } else {
        (
            with(exe_ext()),
            with(&format!("_code.{}", dll_ext())),
            with("_data"),
        )
    };
    #[cfg(target_os = "macos")]
    if product == Product::Standalone && !a.web && a.ios.is_none() {
        for suffix in [".app", ".app.old", ".app.tmp"] {
            crate::carry::require_single(&outdir.join(format!("{name}{suffix}")))?;
        }
    }
    // the player's mods: their code patches join the profile's table, their data bytes and RomFS go to the run
    let state = if product == Product::Stage && a.ios.is_none() {
        let (root, _) = package::apple::roots()?;
        let id = game.exefs.title_id.context("missing staged program ID")?;
        Some(root.join(format!("games/{id:016x}")))
    } else {
        None
    };
    let patch_text = crate::mods::prepare(state.as_ref().unwrap_or(&outdir), &game.exefs.files, &data, patch_text, out)?;
    // the code cheats of main's build: a patch set each, switched by the cheat's toggle at run time
    let patch_text = crate::cheats::prepare(&game.exefs.files, state.as_ref().unwrap_or(&data), patch_text, out)?;
    if !a.no_build {
        check_writable(&[&exe, &dll])?;
    }
    // another program (a separate update applied, or the one a package holds left out) gets a build folder of its
    // own, so switching back and forth compiles each once and afterwards only links
    let build_dir = match &game.applied {
        _ if a.ios.is_some() => outdir.join(format!("{name}_build")),
        Applied::Separate(_) => with(&format!("_build_v{}", game.exefs.version.unwrap_or(0))),
        Applied::LeftOut => with("_build_base"),
        _ => with("_build"),
    };
    let (gen, obj) = (build_dir.join("gen"), build_dir.join("obj"));
    std::fs::create_dir_all(&obj)?;

    // NRO modules the game loads at run time: translated with the ExeFS at bases after it (package::nro)
    let nros = package::nro::collect_with(&game.romfs, &|missing| {
        nros_beyond_files(
            &game.romfs,
            missing,
            &build_dir.join("nro"),
            &data.join("nro"),
            out,
        )
    })
    .map_err(|e| anyhow!("Cannot read the game's NRO modules: {e}"))?;
    let mut code = game.exefs.files.clone();
    for n in &nros.nros {
        code.insert(n.name.clone(), n.bytes.clone());
    }
    if nros.registered > 0 {
        out.say(&format!(
            "NRO modules: {} of the {} the game's {} NRR files register, loaded by the game at run time{}{}",
            nros.nros.len(),
            nros.registered,
            nros.nrrs,
            if nros.refused.is_empty() { String::new() } else { format!("; {} online SDKs left out", nros.refused.len()) },
            if nros.missing.is_empty() { String::new() } else { format!("; {} not found in the RomFS", nros.missing.len()) },
        ));
    }

    // ---- translate
    let t = Instant::now();
    out.say("Analyzing the code...");
    out.progress("analyze", 0, 0);
    let patches = match &patch_text {
        Some(t) => {
            let p = build_dir.join("patches.txt");
            crate::write_if_changed(&p, t.as_bytes())?;
            Some(p)
        }
        None => None,
    };
    let mut opts = GenOptions {
        out: gen.clone(),
        jobs: a.jobs.max(1),
        emit: EmitOptions::default(),
        patches,
        first_base,
        ..GenOptions::default()
    };
    if let Some(n) = a.chunk.filter(|&n| n > 0) {
        // `--chunk` counts ARM instructions per C file; the translator sizes chunks by the C they make
        opts.chunk_bytes = n as i64 * translator::aot::discover::EST_INT;
        opts.chunk_fns = usize::MAX;
    }
    // execution hints: the code earlier runs reached that this build had not translated (the runtime's interpreter
    // wrote them to <data>\discovered.tsv); each becomes a function start when its module still has its words
    let hints_text =
        std::fs::read_to_string(state.as_ref().unwrap_or(&data).join(translator::aot::hints::FILE)).unwrap_or_default();
    opts.hints = translator::aot::hints::parse(&hints_text);
    opts.interp_only = a.interp_only;
    let mut key_opts = format!(
        "base:{first_base:x}|{:?}{:?}",
        (opts.chunk_fns, opts.chunk_bytes, opts.big_fn),
        (opts.emit.reg_locals, opts.emit.callee_saved)
    );
    if !opts.hints.is_empty() {
        key_opts.push_str(&format!("|hints:{:?}", opts.hints));
    }
    if product == Product::Stage {
        key_opts.push_str(&format!(
            "|a64-program-v1:{:?}:{:?}:{:?}:{:?}",
            game.exefs.title_id, game.exefs.version, game.applied, clang.as_ref().map(cc::Clang::target)
        ));
    }
    if a.interp_only {
        key_opts.push_str("|interp-only");
    }
    let key = gen_key(&code, patch_text.as_deref().unwrap_or(""), &key_opts)?;
    let stamp = gen.join("nxrs.gen.key");
    let reuse = std::fs::read_to_string(&stamp).ok().as_deref() == Some(key.as_str())
        && gen.join("layout.json").is_file();
    if reuse {
        let mods = layout_modules(&gen)?;
        let chunks: usize = mods
            .iter()
            .map(|(m, _, _)| {
                std::fs::read_dir(gen.join(m))
                    .map(|d| {
                        d.flatten()
                            .filter(|e| e.file_name().to_string_lossy().ends_with(".c"))
                            .count()
                    })
                    .unwrap_or(0)
            })
            .sum();
        out.say("Translating ARM64 to C...");
        out.say(&format!(
            "  C generated: {chunks}/{chunks} chunks (unchanged since the last build)"
        ));
    } else {
        let _ = std::fs::remove_file(&stamp);
        // new C: the kept objects are no longer this build's until it has compiled and linked
        crate::relink::forget(&build_dir);
        let started = std::sync::atomic::AtomicBool::new(false);
        let t_gen = Instant::now();
        let report = generate(&code, &opts, &|line: &str| {
            if let Some(rest) = line.strip_prefix("C generated: ") {
                if !started.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    out.say("Translating ARM64 to C...");
                }
                out.say(&format!(
                    "  C generated: {rest} chunks ({:.0}s)",
                    t_gen.elapsed().as_secs_f64()
                ));
                if let Some((d, n)) = rest.split_once('/') {
                    out.progress(
                        "translate",
                        d.trim().parse().unwrap_or(0),
                        n.trim().parse().unwrap_or(0),
                    );
                }
            } else {
                out.say(&format!("  {line}"));
            }
        })?;
        translator::aot::runtime_headers::write(&gen)?;
        let fns: usize = report.modules.iter().map(|m| m.functions).sum();
        let bytes: usize = report.modules.iter().map(|m| m.c_bytes).sum();
        let files: usize = report.modules.iter().map(|m| m.chunks + 1).sum();
        out.say(&format!(
            "C code: {files} files, {:.1} MB, {fns} functions",
            bytes as f64 / 1e6
        ));
        if report.hints_used > 0 || report.hints_dropped > 0 {
            out.say(&format!(
                "Execution hints: {} function(s) earlier runs had to interpret are translated now{}",
                report.hints_used,
                if report.hints_dropped > 0 { format!("; {} left out (another version of the program)", report.hints_dropped) } else { String::new() }
            ));
        }
        if a.interp_only {
            out.say("--interp-only: no function translated; the game runs entirely in the interpreter (diagnostics)");
        }
        std::fs::write(&stamp, &key)?;
    }
    timings.push(("translate", t.elapsed().as_secs_f64()));

    if let Some(t) = a.ios {
        let (mut start, mut end) = (u64::MAX, 0);
        for (_, b, z) in layout_modules(&gen)? {
            let hex = |s: &str| u64::from_str_radix(s.trim_start_matches("0x"), 16);
            let base = hex(&b)?;
            start = start.min(base);
            end = end.max(base.checked_add(hex(&z)?).context("iOS module address overflow")?);
        }
        crate::ios_layout::check(t == crate::ios::Target::Sim, start, end).map_err(|e| anyhow!(e))?;
        out.say(&format!("iOS A64: modules {start:#x}..{end:#x}"));
    }

    // ---- data folder
    let t = Instant::now();
    out.progress("data", 0, 0);
    let v1 = a.v1;
    // the RomFS is written into the data folder: @progress in MB, and a RomFS: line every few seconds
    let said_at = std::cell::Cell::new(Instant::now());
    let progress = |done: u64, total: u64| {
        let mb = |b: u64| (b >> 20) as usize;
        out.progress("data", mb(done), mb(total));
        if said_at.get().elapsed().as_secs() >= 5 && done < total {
            out.say(&format!("RomFS: {} of {} MB written", mb(done), mb(total)));
            said_at.set(Instant::now());
        }
    };
    game.write_data_with(
        &data,
        &|m: &str| {
            // the hint names the option the caller's contract has
            if v1 {
                out.say(&m.replace(
                    "install it with nxrs dlc install (the launcher does)",
                    "install it with --install-dlc (the launcher does)",
                ));
            } else {
                out.say(&m.replace(
                    "install it with nxrs dlc install",
                    "install it with nxrs-build dlc install",
                ));
            }
        },
        &progress,
    )?;
    // the frame step's facts for the host (its state page writer); none: no frame-step patches
    let fs_txt = data.join("frame_step.txt");
    match stub_facts.as_deref().filter(|f| f.contains("frame_step 1")) {
        Some(f) => std::fs::write(&fs_txt, f).with_context(|| format!("{}", fs_txt.display()))?,
        None => {
            let _ = std::fs::remove_file(&fs_txt);
        }
    }
    // the engines' frame-rate places in main (Unity, Unreal, Monolith) for the host's frame lock
    let fl_txt = data.join("fps_lock.txt");
    let found = game
        .exefs
        .files
        .get("main")
        .and_then(|r| translator::loader::nso::Nso::parse(r).ok())
        .map(|n| crate::fpsfind::find_all(&n));
    match found {
        Some((lines, said)) if !lines.is_empty() || !said.is_empty() => {
            for l in &said {
                out.say(&format!("fps lock: {l}"));
            }
            let text = format!("# Written by nxrs: engine frame-rate places in main (os fpslock writes fps_target there).
{}", lines.iter().map(|l| format!("{l}
")).collect::<String>());
            std::fs::write(&fl_txt, text).with_context(|| format!("{}", fl_txt.display()))?;
        }
        _ => {
            let _ = std::fs::remove_file(&fl_txt);
        }
    }
    let nro_tsv = data.join("nro.tsv");
    if nros.nros.is_empty() && nros.refused.is_empty() {
        let _ = std::fs::remove_file(&nro_tsv);
    } else {
        let lay: Vec<(String, u64, u64)> = layout_modules(&gen)?
            .into_iter()
            .map(|(n, b, z)| {
                let h = |v: &str| u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0);
                (n, h(&b), h(&z))
            })
            .collect();
        crate::write_if_changed(&nro_tsv, package::nro::tsv(&nros, &lay).as_bytes())?;
    }
    let ini = with(".ini");
    // the web build has no executable to read an ini; its settings come with the host (docs/35 W5)
    if product == Product::Standalone && !a.web && a.ios.is_none() && !ini.exists() {
        std::fs::write(&ini, ini_text(&name))?;
    }
    timings.push(("data", t.elapsed().as_secs_f64()));
    out.progress("data", 1, 1);
    if a.no_build {
        return Ok(Built { exe, data, timings });
    }
    let clang = clang.unwrap();
    let entry = engine.as_ref().map_or(WEB_ENTRY, |e| e.entry());

    // ---- shaders (on a thread beside the compile) and compile and link
    let profile_id = prof.as_ref().map(|m| m.profile.id.as_str());
    let exact_profile_build = prof.as_ref().is_some_and(|m| m.how == profiles::How::Build);
    let compile_link = |timings: &mut Vec<(&'static str, f64)>| -> Result<()> {
        let t = Instant::now();
        // the link record (`relink`) describes a finished build: gone until this one's link succeeds
        crate::relink::forget(&build_dir);
        let mods = layout_modules(&gen)?;
        let mut units = units(&clang, &gen, &obj, &mods, entry)?;
        let extra = extra_cflags(std::env::var("NXRS_CFLAGS").ok().as_deref());
        if clang.web.is_some() {
            cc::warm_emcc(&clang, &obj)?;
        }
        for u in &mut units {
            for f in &mut u.flags {
                if a.native && f == crate::cc::MARCH {
                    *f = "-march=native".into();
                }
            }
            u.flags.extend(extra.iter().cloned());
        }
        let (cc_name, cc_version) = match &clang.web {
            Some(e) => (
                format!("emcc from {}", e.root.display()),
                clang.version.clone(),
            ),
            None => (
                clang
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                clang
                    .version
                    .trim_start_matches("clang version ")
                    .to_string(),
            ),
        };
        out.say(&format!(
            "Compiling with {} {} (-O1{}{}, {} at a time)...",
            cc_name,
            cc_version,
            if a.native { ", -march=native" } else { "" },
            if extra.is_empty() {
                String::new()
            } else {
                format!(", NXRS_CFLAGS {}", extra.join(" "))
            },
            a.jobs.max(1)
        ));
        let total = units.len();
        let rep = cc::compile(&clang, &units, &build_dir, a.jobs.max(1), &|line: &str| {
            out.say(line);
            if let Some((d, n)) = line
                .trim()
                .strip_prefix("compiled ")
                .and_then(|r| r.split_once(' '))
                .and_then(|(dn, _)| dn.split_once('/'))
            {
                out.progress(
                    "compile",
                    d.parse().unwrap_or(0),
                    n.parse().unwrap_or(total),
                );
            }
        })?;
        cc::remove_stale_objects(&obj, &units);
        out.say(&format!(
            "  compile: {} of {} units compiled, the rest reused ({:.1}s)",
            rep.compiled, rep.units, rep.seconds
        ));
        timings.push(("compile", t.elapsed().as_secs_f64()));
        let t = Instant::now();
        let linked = if a.ios.is_some() { &exe } else { &dll };
        out.say(&format!("Linking {} ...", linked.file_name().unwrap().to_string_lossy()));
        out.progress("link", 0, 0);
        let objs: Vec<PathBuf> = units.iter().map(|u| u.obj.clone()).collect();
        match (&engine, a.ios) {
            (_, Some(t)) => {
                crate::ios::link_exe(t, "nxrs_game_main", &objs, &obj, &exe)?;
            }
            (Some(engine), None) => {
                out.say(&format!(
                    "  with {} ({})",
                    engine.lib.file_name().unwrap().to_string_lossy(),
                    engine.entry()
                ));
                cc::link_dll(&clang, &objs, engine, &obj, &dll)?;
                let program = (product == Product::Stage && cfg!(target_os = "macos"))
                    .then_some(game.exefs.title_id).flatten();
                cc::link_program(&clang, &obj, &exe, program)?;
                // what `nxrs-build relink` links again after an engine change, without the source
                let host = if engine.front { Host::Front } else { Host::Runtime };
                LinkRecord::of(&name, &clang, host, &objs).write(&build_dir)?;
            }
            (None, None) => {
                // the hot/cold split (websplit.rs) when the data folder has a recorded hot set and NXRS_WEB_SPLIT=1:
                // opt-in: with pthreads every engine thread instantiates the hot module's ~290k placeholder imports
                // (~140 MiB each) and Chrome's renderer is killed at ~16.6 GB (docs/waves/WEB-W6b.md §1)
                let hot = crate::websplit::hot_set(&data)
                    .filter(|_| std::env::var("NXRS_WEB_SPLIT").as_deref() == Ok("1"));
                match cc::find_web_lib() {
                    Some(lib) => {
                        if let Some(root) = cc::web_lib_dev_tree(&lib) {
                            let secs = cc::refresh_web_lib(&root)?;
                            out.say(&format!(
                                "  web engine library brought up to date with {} ({secs:.1}s)",
                                root.display()
                            ));
                        }
                        cc::check_web_lib(&lib)?;
                        out.say(&format!("  with {} ({WEB_ENTRY})", lib.display()));
                        cc::link_web(&clang, &objs, Some(&lib), &obj, &exe, hot.is_some())?;
                    }
                    None => {
                        out.say("  no web engine library (scripts/build/web.ps1 -Crates os): the runtime's symbols are imports");
                        cc::link_web(&clang, &objs, None, &obj, &exe, hot.is_some())?;
                    }
                }
                let dir = exe.parent().unwrap_or(Path::new("."));
                match (&hot, &clang.web) {
                    (Some(h), Some(e)) => {
                        timings.push(("link", t.elapsed().as_secs_f64()));
                        let t = Instant::now();
                        for l in crate::websplit::split(
                            dir,
                            &e.root,
                            h,
                            translator::loader::layout::FIRST_BASE,
                            translator::loader::layout::WEB_FIRST_BASE,
                        )? {
                            out.say(&l);
                        }
                        timings.push(("split", t.elapsed().as_secs_f64()));
                        return Ok(());
                    }
                    (_, e) => {
                        crate::websplit::clean_unsplit(dir);
                        out.say(&format!(
                            "  one module (split: a {} in the data folder and NXRS_WEB_SPLIT=1)",
                            crate::websplit::HOTSET
                        ));
                        // identical functions folded (WEB-W11)
                        if let Some(e) = e.as_ref().filter(|_| crate::websplit::fold_on()) {
                            out.say(&crate::websplit::fold(dir, &e.root)?);
                        }
                    }
                }
            }
        }
        timings.push(("link", t.elapsed().as_secs_f64()));
        Ok(())
    };
    let (built, shader_secs) = std::thread::scope(|s| {
        let data = &data;
        let web = a.web;
        let sh = std::thread::Builder::new()
            .name("shader prebuild".into())
            .spawn_scoped(s, move || {
                let t = Instant::now();
                // the web build translates them too: its GPU turns each module the replay makes from them into WGSL
                // when it is created (src/graphics/src/web), the page serves them on first use (docs/35 W4)
                let _ = web;
                let staged = product == Product::Stage;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    prebuild_shaders(out, data, profile_id, exact_profile_build, a, staged)
                })).unwrap_or_else(|_| Err(anyhow!("shader prebuild panicked")));
                if staged {
                    result?;
                } else if result.is_err() {
                    out.say("shaders: not translated at build time (the prebuild stopped); the game translates them while it runs");
                }
                Ok(t.elapsed().as_secs_f64())
            })
            .expect("shader prebuild thread");
        let r = compile_link(&mut timings);
        if r.is_ok() && !sh.is_finished() {
            out.say("The game is built; its shaders are still being translated...");
        }
        (r, sh.join().unwrap_or_else(|_| Err(anyhow!("shader worker failed"))))
    });
    built?;
    let shader_secs = shader_secs?;
    if a.web {
        // the shared-font fallback is the engine's built-in OFL font on the web (os services/misc.rs `fallback_ttf`;
        // its license goes beside the page, webhost.rs). Builds before WEB-W6 copied this machine's system font
        // here, which may not be redistributed: removed
        let stale = data.join("fonts").join("fallback.ttf");
        if stale.is_file() {
            std::fs::remove_file(&stale)?;
            let _ = std::fs::remove_dir(data.join("fonts"));
            out.say("  removed fonts\\fallback.ttf (a system font an older web build copied; the engine has its own)");
        }
        // what the page streams and prefetches (docs/35 W3)
        out.say(&crate::webpack::write(&outdir, &data, &name)?);
        // the recorded run's shader modules as a few packs the page fetches whole (webshaders.rs, WEB-W6b)
        out.say(&crate::webshaders::write(&outdir, &data)?);
        // gzip copies of the modules and descriptions, sent with Content-Encoding (webzip.rs)
        let t = Instant::now();
        let mut zipped = vec![];
        for f in [
            "game.wasm",
            crate::websplit::COLD,
            "game.js",
            crate::webpack::MANIFEST,
        ] {
            match crate::webzip::gzip_file(&outdir.join(f))? {
                Some((raw, z)) => zipped.push(format!(
                    "{f} {:.1} -> {:.1} MiB",
                    raw as f64 / 1048576.0,
                    z as f64 / 1048576.0
                )),
                None => {
                    let _ = std::fs::remove_file(crate::webzip::gz_path(&outdir.join(f)));
                }
            }
        }
        out.say(&format!(
            "Web gzip copies: {} ({:.1}s)",
            zipped.join(", "),
            t.elapsed().as_secs_f64()
        ));
        // the page, its workers and build.json: the folder is complete for any COOP/COEP server (docs/35 W5)
        out.say(&crate::webhost::write(&outdir, &data, &name, web_title_id)?);
    }
    timings.push(("shaders", shader_secs));
    if product == Product::Stage {
        if !nros.missing.is_empty() {
            bail!("Cannot stage {name}: unresolved NROs require a capture boot");
        }
        // The source record contains private package paths. Keep it with this
        // program's external objects, never among the signed resources.
        let source = data.join(package::marker::SOURCE);
        if source.try_exists()? {
            std::fs::rename(source, build_dir.join(package::marker::SOURCE))?;
        }
        return Ok(Built { exe, data, timings });
    }
    timings.push(("total", t_all.elapsed().as_secs_f64()));
    if let (Some(target), Some(app)) = (a.ios, &ios_app) {
        let exe = finish_ios(a, out, target, app, &data, &outdir, &name, &title, web_title_id, &[])?;
        return Ok(Built { exe, data, timings });
    }
    // NROs the game's NRRs register and no file holds: the game decodes them at run time. Boot it once to capture
    // them (nxnative's capture boot), then build again with them
    if !a.web
        && !nros.missing.is_empty()
        && std::env::var_os("NXRS_NO_CAPTURE_BOOT").is_none()
        && !CAPTURE_BOOTED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        let got = capture_boot(&exe, &build_dir.join("nro"), &nros.missing, out)?;
        if got > 0 {
            out.say(&format!(
                "NRO modules: {got} captured; building again with them"
            ));
            return build(a, out, selected, product);
        }
    }
    #[cfg(target_os = "macos")]
    {
        // assemble the `.app`: the launcher runs the loader from `<name>.app/Contents/MacOS`, with the code dylib,
        // data folder and ini beside it. The `_build*` folder and build log stay flat in the build folder.
        let (exe, data) = package_macos(&name, &outdir, &exe, &dll, &data, &ini, out)?;
        return Ok(Built { exe, data, timings });
    }
    #[allow(unreachable_code)]
    Ok(Built { exe, data, timings })
}

/// macOS: assemble `<name>.app` from the flat build output, write its `Info.plist`, and ad-hoc sign it
/// (`codesign -s -`), so the loader runs on arm64 (docs/43 C12, R13). The loader, code dylib, data folder and ini move
/// into `Contents/MacOS`; the launcher resolves them there. Returns the bundle's loader and data paths.
#[cfg(target_os = "macos")]
fn package_macos(
    name: &str,
    outdir: &Path,
    exe: &Path,
    dll: &Path,
    data: &Path,
    ini: &Path,
    out: &Out,
) -> Result<(PathBuf, PathBuf)> {
    let bundle = outdir.join(format!("{name}.app"));
    // assembled as `<name>.app.tmp` and swapped in whole: a rebuild's rename cannot replace the
    // previous bundle's non-empty folders (os error 66), and a half-moved bundle would mix builds
    let staging = outdir.join(format!("{name}.app.tmp"));
    crate::carry::require_single(&staging)?;
    let _ = std::fs::remove_dir_all(&staging);
    let macos_dir = staging.join("Contents").join("MacOS");
    std::fs::create_dir_all(&macos_dir)
        .with_context(|| format!("creating {}", macos_dir.display()))?;
    let (bundle_exe, bundle_dll, bundle_data, bundle_ini) = (
        macos_dir.join(name),
        macos_dir.join(format!("{name}_code.dylib")),
        macos_dir.join(format!("{name}_data")),
        macos_dir.join(format!("{name}.ini")),
    );
    let mv = |from: &Path, to: &Path| -> Result<()> {
        std::fs::rename(from, to)
            .with_context(|| format!("{} -> {}", from.display(), to.display()))
    };
    mv(exe, &bundle_exe)?;
    mv(dll, &bundle_dll)?;
    mv(data, &bundle_data)?;
    if ini.exists() {
        mv(ini, &bundle_ini)?;
    }
    std::fs::write(
        staging.join("Contents").join("Info.plist"),
        // NSHighResolutionCapable and the minimum system version (docs/43 D-M5): a built game runs on macOS 14.4+.
        // NSDisablePersistence: a game's window state is the engine's business — and without it, a run that
        // crashed fullscreen leaves its saved state behind and the NEXT launch stops in AppKit's modal
        // "ignore persistent state?" prompt before the event loop ever resumes (NSMBU on the backed 32-bit
        // map, docs/43 R19).
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\
         <key>CFBundleExecutable</key><string>NAME</string>\n\
         <key>CFBundleIdentifier</key><string>com.nxrs.NAME</string>\n\
         <key>CFBundleName</key><string>NAME</string>\n\
         <key>CFBundlePackageType</key><string>APPL</string>\n\
         <key>LSMinimumSystemVersion</key><string>14.4</string>\n\
         <key>NSDisablePersistence</key><true/>\n\
         <key>NSHighResolutionCapable</key><true/>\n\
         <key>NSPrincipalClass</key><string>NSApplication</string>\n\
         </dict>\n</plist>\n"
            .replace("NAME", name),
    )?;
    // ad-hoc signature (the linker already ad-hoc signed the loader and dylib; the bundle is signed again as a unit)
    let status = std::process::Command::new("codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(&staging)
        .status()
        .with_context(|| "running codesign")?;
    if !status.success() {
        // the staged bundle holds the data folder, moved in: a failed build leaves no copy of the game behind
        let _ = std::fs::remove_dir_all(&staging);
        bail!("codesign failed: {status}");
    }
    // the swap: the previous bundle goes only after the new one is whole and signed, and after the player's files
    // in it (the settings, a save not yet moved out, the SD card folder, the cheats) are in the new one (carry.rs;
    // until SAVE-HOME they were deleted with it, ledger A6)
    let previous = outdir.join(format!("{name}.app.old"));
    let carried = crate::carry::swap_in(&staging, &bundle, &previous, name)?;
    if !carried.is_empty() {
        out.say(&format!(
            "Kept from the previous build: {}",
            carried.join(", ")
        ));
    }
    let macos = bundle.join("Contents").join("MacOS");
    Ok((macos.join(name), macos.join(format!("{name}_data"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `.c`/`.h` files of a gen folder as a multiset of content hashes (hash -> count): file names follow
    /// function content (3DS-MOON2), so two generates are compared as sets, not file by file.
    fn content_hashes(dir: &Path) -> std::collections::BTreeMap<String, usize> {
        let mut set = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_file() && (name.ends_with(".c") || name.ends_with(".h")) {
                let hash = format!("{:x}", Sha256::digest(std::fs::read(entry.path()).unwrap()));
                *set.entry(hash).or_insert(0) += 1;
            }
        }
        set
    }

    fn set_digest(set: &std::collections::BTreeMap<String, usize>) -> String {
        let mut h = Sha256::new();
        for (hash, n) in set {
            h.update(format!("{hash} {n}\n"));
        }
        format!("{:x}", h.finalize())
    }

    /// A32-W5 (opt-in: it needs clang and the release `nxos-boot32` beside the test binary's target folder): the
    /// host's fixture (`a32fixture.c`) is compiled for ARM, translated, compiled into fixture.dll and booted headless;
    /// every check it makes passes (GetInfo, SetHeapSize, QueryMemory, TLS, the counter, CreateThread/StartThread,
    /// ArbitrateLock/Unlock under contention, the condition variable, WaitForAddress/SignalToAddress and its
    /// timeout, events, WaitSynchronization on a thread's end, the exclusive monitor) and nn::init::Start returns 0.
    /// `cargo build --release -p os --bin nxos-boot32; cargo test --release -p nxrs-cli a32_fixture -- --ignored`
    #[test]
    #[ignore]
    fn a32_fixture_boots_and_passes_every_check() {
        // target\release: the boot tool is there, the fixture goes beside it
        let release = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().to_path_buf();
        let dir = release.join("a32-fixture");
        a32_fixture(&dir, None, 4).expect("the fixture builds");
        let exe = release.join("nxos-boot32.exe");
        let out = std::process::Command::new(&exe).arg(&dir).args(["--seconds", "30"]).output().expect("nxos-boot32 runs");
        let log = String::from_utf8_lossy(&out.stderr).into_owned();
        let trace = std::fs::read_to_string(dir.join("trace.log")).unwrap_or_default();
        assert!(log.contains("main thread: nn::init::Start returned r0 0x0"), "{log}");
        assert!(trace.contains("fixture: all checks passed"), "{trace}");
        assert!(!trace.contains("FAIL") && !trace.contains("UNKNOWN"), "{trace}");
        // the os layer's host functions through their AAPCS32 adapters (A32-W7)
        for c in ["host-size_t-out", "host-hidden-result", "host-pointer-out", "host-float-result", "host-calendar"] {
            assert!(trace.contains(&format!("check {c} ok")), "{c}: {trace}");
        }
        for svc in ["0x1a ArbitrateLock", "0x1b ArbitrateUnlock", "0x1c WaitProcessWideKeyAtomic", "0x34 WaitForAddress"] {
            assert!(log.contains(svc), "{svc} ran: {log}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A32-W1 (opt-in, heavy): the 3DS titles' generated C is unchanged. For each library title named in
    /// `NXRS_3DS_GEN_TITLES` (`|`-separated; default Sonic Generations and Pokemon Moon), regenerate it from its
    /// `builtSource` with the hints its data folder holds, into `NXRS_3DS_GEN_CHECK\<outputName>\gen`, and compare
    /// the whole set of files with the library build folder's `gen` (read only) and, with `NXRS_3DS_GEN_REFERENCE`,
    /// with an earlier run's folder. `cargo test --release -p nxrs-cli real_3ds -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_3ds_generated_c_matches_the_library() {
        let Some(out) = std::env::var_os("NXRS_3DS_GEN_CHECK").map(PathBuf::from) else {
            eprintln!("skipped: set NXRS_3DS_GEN_CHECK to a scratch folder");
            return;
        };
        let data_dir = std::env::var_os("NXRS_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("nxrs"));
        let library: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(data_dir.join("library.json")).unwrap(),
        )
        .unwrap();
        let reference = std::env::var_os("NXRS_3DS_GEN_REFERENCE").map(PathBuf::from);
        let titles = std::env::var("NXRS_3DS_GEN_TITLES")
            .unwrap_or_else(|_| "Sonic Generations (USA) Decrypted|Pokémon Moon".into());
        let keys = builtin_3ds_keys().unwrap();
        let seeddb = three_ds_seeddb().unwrap();
        let mut failed = vec![];
        for wanted in titles.split('|') {
            let game = library["games"]
                .as_array()
                .unwrap()
                .iter()
                .find(|g| g["title"].as_str() == Some(wanted))
                .unwrap_or_else(|| panic!("{wanted}: not in the library"));
            let text = |key: &str| game[key].as_str().unwrap_or_default().to_owned();
            let (build_dir, name) = (PathBuf::from(text("buildDir")), text("outputName"));
            let source = Some(text("builtSource"))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| text("source"));
            let library_gen = build_dir.join(format!("{name}_build")).join("gen");
            let hints = translator3ds::hints::read_hints(
                &std::fs::read_to_string(build_dir.join(format!("{name}_data")).join(HINTS_FILE))
                    .unwrap_or_default(),
            );
            let opened =
                translator3ds::title::open_with_seeddb(Path::new(&source), &keys, seeddb.as_ref())
                    .unwrap();
            let gen = out.join(&name).join("gen");
            std::fs::create_dir_all(&gen).unwrap();
            let t = Instant::now();
            translator3ds::gen::generate(
                &opened.title,
                translator3ds::Mods::default(),
                translator3ds::gen::GenOptions3ds {
                    dir: &gen,
                    overrides: None,
                    hints,
                },
                &|_| {},
            )
            .unwrap();
            let ours = content_hashes(&gen);
            let count = |s: &std::collections::BTreeMap<String, usize>| s.values().sum::<usize>();
            println!(
                "{wanted}: generated {} files in {:.0}s, set {}",
                count(&ours),
                t.elapsed().as_secs_f64(),
                set_digest(&ours)
            );
            let mut against = vec![("library", library_gen)];
            if let Some(r) = &reference {
                against.push(("reference", r.join(&name).join("gen")));
            }
            for (what, dir) in against {
                let theirs = content_hashes(&dir);
                let only = |a: &std::collections::BTreeMap<String, usize>,
                            b: &std::collections::BTreeMap<String, usize>| {
                    a.iter()
                        .map(|(h, n)| n.saturating_sub(*b.get(h).unwrap_or(&0)))
                        .sum::<usize>()
                };
                let same = ours == theirs;
                println!(
                    "  vs {what} {} ({} files, set {}): {} (only ours {}, only theirs {})",
                    dir.display(),
                    count(&theirs),
                    set_digest(&theirs),
                    if same { "IDENTICAL" } else { "DIFFERENT" },
                    only(&ours, &theirs),
                    only(&theirs, &ours)
                );
                if !same {
                    failed.push(format!("{wanted} vs {what}"));
                }
            }
        }
        assert!(failed.is_empty(), "generated C differs: {failed:?}");
    }

    /// C-18: a 3DS code file's object key follows the headers it includes, not every generated header
    #[test]
    fn a_3ds_code_file_reaches_only_its_own_headers() {
        let gen = std::env::temp_dir().join(format!("nxrs-3ds-includes-{}", std::process::id()));
        std::fs::create_dir_all(&gen).unwrap();
        let write = |name: &str, text: &str| std::fs::write(gen.join(name), text).unwrap();
        write("recomp.h", "/* abi */\n");
        write("functions.h", "uint32_t f_00100000(Context *ctx);\n");
        write("overrides.h", "#include \"recomp.h\"\n#include \"functions.h\"\n");
        write("code_00100000.c", "#include \"recomp.h\"\n\nuint32_t f_00100000(Context *ctx);\n");
        write("natives.c", "#include \"overrides.h\"\n");
        let names = |src: &str| -> Vec<String> {
            included_headers(&gen.join(src), &gen)
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names("code_00100000.c"), ["recomp.h"]);
        assert_eq!(names("natives.c"), ["functions.h", "overrides.h", "recomp.h"]);
        std::fs::remove_dir_all(&gen).unwrap();
    }

    #[test]
    fn output_names_are_ascii() {
        assert_eq!(
            output_name("Pokémon Legends: Arceus"),
            "Pokemon Legends Arceus"
        );
        assert_eq!(output_name("  ★★  "), "Game");
        assert_eq!(
            output_name("Mario Kart 8 Deluxe 1G1U1D"),
            "Mario Kart 8 Deluxe 1G1U1D"
        );
        assert_eq!(output_name("Zelda_x-y (v1.0)"), "Zelda_x-y v10");
    }

    #[test]
    fn npdm_names() {
        let mut n = vec![0u8; 0x80];
        n[..4].copy_from_slice(b"META");
        n[0x20..0x2b].copy_from_slice(b"Application");
        assert_eq!(npdm_name(&n), None);
        n[0x20..0x30].fill(0);
        n[0x20..0x24].copy_from_slice(b"Game");
        assert_eq!(npdm_name(&n).as_deref(), Some("Game"));
    }

    /// META +0xC: NSMBU Deluxe and MK8D 1.0 have 0x4 (32-bit address space, A32 code), MK8D's update 0x7
    #[test]
    fn npdm_says_a_32bit_program() {
        let mut n = vec![0u8; 0x80];
        n[..4].copy_from_slice(b"META");
        n[0xC] = 0x4;
        assert_eq!(npdm_is_32bit(&n), Some(true));
        n[0xC] = 0x7;
        assert_eq!(npdm_is_32bit(&n), Some(false));
        assert_eq!(npdm_is_32bit(b"META"), None);
        assert_eq!(npdm_is_32bit(&[0u8; 0x80]), None);
    }

    /// the 3DS family is detected by magic before the Switch package reader sees the bytes, and
    /// every Switch shape stays out of it
    #[test]
    fn the_3ds_family_is_detected_by_magic() {
        let mk = |name: &str, bytes: &[u8]| {
            let p = std::env::temp_dir().join(format!("nxrs-build-{name}-{}", std::process::id()));
            std::fs::write(&p, bytes).unwrap();
            p
        };
        for (name, bytes) in [
            ("cart", {
                let mut b = vec![0u8; 0x600];
                b[0x100..0x104].copy_from_slice(b"NCSD");
                b
            }),
            ("cxi", {
                let mut b = vec![0u8; 0x600];
                b[0x100..0x104].copy_from_slice(b"NCCH");
                b
            }),
            ("cia", {
                let mut b = vec![0u8; 0x2020];
                b[..4].copy_from_slice(&0x2020u32.to_le_bytes());
                b
            }),
        ] {
            let p = mk(name, &bytes);
            assert!(is_3ds(&p).unwrap(), "{name}");
            std::fs::remove_file(&p).unwrap();
        }
        for (name, bytes) in [
            ("nsp", b"PFS0fixture".to_vec()),
            ("nup", b"NUP\x01fixture".to_vec()),
            ("empty", Vec::new()),
        ] {
            let p = mk(name, &bytes);
            assert!(!is_3ds(&p).unwrap(), "{name}");
            std::fs::remove_file(&p).unwrap();
        }
    }

    #[test]
    fn default_outdir_is_beside_the_input() {
        #[cfg(windows)]
        let (input, want) = (r"P:\Dumps\X\x.nsp", r"P:\Dumps\X\nxrs\X");
        #[cfg(not(windows))]
        let (input, want) = ("/dumps/X/x.nsp", "/dumps/X/nxrs/X");
        assert_eq!(default_outdir(Path::new(input), "X"), PathBuf::from(want));
    }

    /// `--jobs` defaults to the CPU count; NXRS_CFLAGS adds white-space separated flags.
    #[test]
    fn nxrs_cflags_and_default_jobs() {
        assert_eq!(
            extra_cflags(Some(" -march=znver4  -mtune=znver4\t")),
            vec!["-march=znver4", "-mtune=znver4"]
        );
        assert!(extra_cflags(None).is_empty() && extra_cflags(Some("  ")).is_empty());
        assert_eq!(
            default_jobs(),
            std::thread::available_parallelism().unwrap().get()
        );
    }

    /// 6d04b3b: the shader step reports real counts from the prebuild's own lines (found, then translated D of T
    /// with the reused ones counted done).
    #[test]
    fn shader_progress_from_prebuild_lines() {
        let mut c = ShaderCounts::default();
        assert_eq!(
            c.line("shaders: 11609 found in 13.0 s (3 files, 12 MB read, 0 problems)"),
            Some((0, 11609))
        );
        assert_eq!(
            c.line("shaders: translating 11608 (1 reused) with 4 processes"),
            Some((1, 11609))
        );
        assert_eq!(
            c.line("shaders: translated 500 of 11608 (40 a second)"),
            Some((501, 11609))
        );
        assert_eq!(
            c.line("shaders: translated 11608 of 11608 (44 a second)"),
            Some((11609, 11609))
        );
        assert_eq!(c.line("shaders: 11609 found, 11608 translated (1 reused), 0 failed, 0 skipped; 263 s"), None);
    }

    #[test]
    fn mismatched_profile_build_keeps_facts_but_not_prewarm_tables() {
        assert!(shader_table_allowed("pso_manifest.tsv", true));
        assert!(shader_table_allowed("pso_pairs.tsv", true));
        assert!(shader_table_allowed("shader_pairs.tsv", true));
        assert!(shader_table_allowed("shader_facts.tsv", true));
        assert!(!shader_table_allowed("pso_manifest.tsv", false));
        assert!(!shader_table_allowed("pso_pairs.tsv", false));
        assert!(!shader_table_allowed("shader_pairs.tsv", false));
        assert!(shader_table_allowed("shader_facts.tsv", false));
        assert!(shader_table_allowed("shader_facts_manual.tsv", false));
    }

    #[test]
    fn profile_pairs_are_limited_to_the_actual_build_manifest() {
        let manifest = "# nxshaders 1\nkey\tstage\n1111111111111111\tvs\n2222222222222222\tps\n";
        let pairs = "# vertex / pixel\n1111111111111111\t2222222222222222\n1111111111111111\t3333333333333333\n";
        let (filtered, removed) = reconciled_pairs(manifest, pairs);
        assert_eq!(removed, 1);
        assert!(filtered.contains("1111111111111111\t2222222222222222"));
        assert!(!filtered.contains("3333333333333333"));
    }

    #[test]
    fn complete_live_variants_are_promoted_but_failed_attempts_are_not() {
        let root = std::env::temp_dir().join(format!("nxrs-live-promote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let good = root.join("live/0123456789abcdef");
        let bad = root.join("live/fedcba9876543210");
        std::fs::create_dir_all(good.join("spv")).unwrap();
        std::fs::create_dir_all(bad.join("spv")).unwrap();
        std::fs::write(root.join("manifest.tsv"), "# nxshaders 1\nkey\tstage\n").unwrap();
        std::fs::write(root.join("pairs.tsv"), "# nxshaders pairs 1\n").unwrap();
        std::fs::write(good.join("spv/0123456789abcdef.spv"), b"spv").unwrap();
        std::fs::write(good.join("spv/0123456789abcdef.json"), b"{}").unwrap();
        std::fs::write(good.join("manifest.tsv"), "0123456789abcdef\tps\n").unwrap();
        std::fs::write(
            good.join("pairs.tsv"),
            "0123456789abcdef\t1111111111111111\n",
        )
        .unwrap();
        std::fs::write(bad.join("spv/fedcba9876543210.json"), b"{}").unwrap();
        assert_eq!(super::promote_live_shaders(&root).unwrap(), 1);
        assert!(root.join("spv/0123456789abcdef.spv").is_file());
        assert!(!root.join("spv/fedcba9876543210.spv").is_file());
        assert!(std::fs::read_to_string(root.join("manifest.tsv"))
            .unwrap()
            .contains("0123456789abcdef\tps"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// nxnative DM_PROBE's syntax: <module>:<offset> pairs, hex; a probe line each for the translator.
    #[test]
    fn probe_points_from_the_environment() {
        assert_eq!(
            probe_lines("main:0x1234, sdk:abc0").unwrap(),
            vec!["probe main 0x1234", "probe sdk 0xabc0"]
        );
        assert!(probe_lines("").unwrap().is_empty());
        assert!(
            probe_lines("main:0x1235").is_err()
                && probe_lines("main").is_err()
                && probe_lines("main:zz").is_err()
        );
    }

    #[test]
    fn modules_c_exports_the_entry() {
        let s = modules_c(
            &[("main".into(), "0x7000000000".into(), "0x1000".into())],
            "nxrt_main",
            false,
        );
        assert!(s.contains(if cfg!(windows) {
            "__declspec(dllexport) int nxrs_game_main"
        } else {
            "__attribute__((visibility(\"default\"))) int nxrs_game_main"
        }));
        assert!(
            s.contains("{\"main\", 0x7000000000ull, 0x1000ull, main_fn_addrs, main_fn_ptrs, 0}")
        );
        assert!(s.contains("mods[0].count = main_fn_count;"));
        let w = modules_c(
            &[("main".into(), "0x7000000000".into(), "0x1000".into())],
            WEB_ENTRY,
            true,
        );
        assert!(w.contains("__attribute__((used, visibility(\"default\"))) int nxrs_game_main"));
        assert!(w.contains("return nxweb_main(argc, argv, mods, 1);"));
    }

    #[test]
    fn web_builds_go_beside_the_input() {
        let input = if cfg!(windows) {
            r"P:\Games\x\game.nsp"
        } else {
            "/games/x/game.nsp"
        };
        let want = if cfg!(windows) {
            r"P:\Games\x\nxrs-web\X"
        } else {
            "/games/x/nxrs-web/X"
        };
        assert_eq!(
            default_web_outdir(Path::new(input), "X"),
            PathBuf::from(want)
        );
    }
}
