//! The build step: the generated C compiled with clang at the measured game-code flag set, one object per chunk kept under a
//! content key (a changed chunk recompiles alone), then linked with the runtime (`nxrt.lib`, statically) into
//! `<name>_code.dll`, and the small loader `<name>.exe` that starts it.
//!
//! Why the runtime is linked statically into the code DLL, not built as `nxrt.dll`:
//! - the generated code calls `rt_dispatch` on every indirect branch and call outside its chunk; inside one image
//!   that is a direct call, across DLLs an import-table call;
//! - the code and the runtime it was built against can never be mismatched (no ABI check at load needed);
//! - the dispatch table and the fault handler see one PE image (the table's 32-bit slots need all lifted code within
//!   4 GiB, which one image guarantees);
//! - a runtime update relinks only: every chunk object is reused (seconds).
//!
//! The executable carries no runtime at all: it loads `<its name>_code.dll` from its folder and calls the DLL's one
//! export, `nxrs_game_main`, so the same small file serves every game.
//!
//! Linux (x86-64 and AArch64): the same split as `<name>` (an ELF loader, no extension) and `<name>_code.so`, built with clang for
//! `TARGET_LINUX` and linked by ld.lld: the objects position-independent (`-fPIC`), the shared object
//! linked `-Bsymbolic` (the generated code's calls into the runtime bind inside the image, no PLT on `rt_dispatch`)
//! and `--no-undefined`, with the engine's `libnxfront.a` / `libnxrt.a` beside nxrs-build. The loader raises its
//! stack limit to 16 MB and runs itself again when the limit was lower (the main thread's stack is sized at exec).

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// The target every object is built for with Visual Studio's libraries: the engine is an MSVC-ABI static library.
pub const TARGET: &str = "x86_64-pc-windows-msvc";
/// On a machine without Visual Studio: the bundled llvm-mingw and the engine built for `x86_64-pc-windows-gnullvm`
/// (`gnu\libnxfront.a`, `gnu\libnxrt.a`), linked against the UCRT that every Windows 10 has.
pub const TARGET_GNU: &str = "x86_64-w64-windows-gnu";
/// Linux: the system's C library, the engine built for the host (`libnxfront.a`, `libnxrt.a`); x86-64 or AArch64.
pub const TARGET_LINUX: &str = if cfg!(target_arch = "aarch64") {
    "aarch64-unknown-linux-gnu"
} else {
    "x86_64-unknown-linux-gnu"
};
/// macOS (Apple silicon): Apple clang, the system frameworks, the engine built for the host (`libnxfront.a`,
/// `libnxrt.a`). x86_64 macOS is best-effort only (docs/43 R12). Defined on every host, as `TARGET_LINUX` is: its
/// users are `cfg!(target_os = "macos")` branches, which every host compiles.
pub const TARGET_MACOS: &str = "aarch64-apple-darwin";

/// The game code's processor baseline: x86-64-v3 (AVX2, FMA, BMI2); AArch64 Linux: ARMv8.2-A with FP16, RCpc,
/// dot product and CRC32 (mkw-recomp's AArch64 baseline: Cortex-A76 / Neoverse N1 and later, Apple M1).
pub const MARCH: &str = if cfg!(target_arch = "aarch64") {
    "-march=armv8.2-a+fp16+rcpc+dotprod+crc"
} else {
    "-march=x86-64-v3"
};
/// macOS: Apple clang has no `-march=armv8.2-a+...` syntax; `-mcpu=apple-m1` is the accepted baseline (docs/43 §6.5).
pub const MARCH_MACOS: &str = "-mcpu=apple-m1";

/// The game-code flags: -O1 without the vectorizers, frame pointers or debug info (measured: fewer instructions than
/// either compiler's defaults), for `MARCH`. `-fms-runtime-lib=dll` matches the CRT the Rust
/// runtime links.
pub const GEN_FLAGS: &[&str] = &[
    "-std=gnu11",
    "-O1",
    "-fno-strict-aliasing",
    "-Wno-return-type",
    "-Wno-unused-label",
    "-fvisibility=hidden",
    MARCH,
    "-fno-vectorize",
    "-fno-slp-vectorize",
    "-fomit-frame-pointer",
    "-g0",
    "-fms-runtime-lib=dll",
    "-w",
];

/// The 3DS game-code flags (docs/36 §7): the generated code is the 3dsrecomp donor's C, compiled at the donor's
/// measured set (translator3ds compile.rs: floats round exactly like the interpreter, nothing fused into a
/// multiply-add), with the MSVC CRT the Rust engine links.
pub const GEN3DS_FLAGS: &[&str] = &[
    "-O2",
    "-ffp-contract=off",
    "-fno-math-errno",
    "-fms-runtime-lib=dll",
    "-w",
];

impl Clang {
    /// [`GEN3DS_FLAGS`] for this toolchain (the CRT choice only on the MSVC target; Linux objects position-independent)
    pub fn gen3ds_flags(&self) -> Vec<String> {
        let unix = cfg!(any(target_os = "linux", target_os = "macos"));
        let mut v: Vec<String> = GEN3DS_FLAGS
            .iter()
            .filter(|f| !((self.gnu || unix) && f.starts_with("-fms-runtime-lib")))
            .map(|s| s.to_string())
            .collect();
        if unix {
            v.push("-fPIC".into());
        }
        // an iOS target: its SDK, and the oldest supported chip as the macOS game code has it
        if let Some((_, sdk)) = &self.ios {
            v.extend(["-isysroot".into(), sdk.display().to_string(), MARCH_MACOS.into()]);
        }
        v
    }
}

/// The 3DS code library's entry file: `nxrs_game_main` (what the loader calls) enters the 3DS engine.
pub fn main3ds_c(windows: bool) -> String {
    let export = if windows {
        "__declspec(dllexport)"
    } else {
        "__attribute__((visibility(\"default\")))"
    };
    format!(
        "int nxfront3ds_main(int argc, char **argv);\n{export} int nxrs_game_main(int argc, char **argv) {{ return nxfront3ds_main(argc, argv); }}\n"
    )
}

/// A 32-bit Switch title's code library entry file (A32-W8): `nxrs_game_main` (what the loader calls) enters the
/// front end's 32-bit entry; the modules' code is in libraries of their own, loaded by the boot.
pub fn main32_c(windows: bool) -> String {
    let export = if windows {
        "__declspec(dllexport)"
    } else {
        "__attribute__((visibility(\"default\")))"
    };
    format!(
        "int nxfront32_main(int argc, char **argv);\n{export} int nxrs_game_main(int argc, char **argv) {{ return nxfront32_main(argc, argv); }}\n"
    )
}

/// The 3DS engine library a 3DS title's code DLL links (docs/36 §7): `NXRS_ENGINE3DS_LIB`, else `nxfront3ds.lib`
/// beside nxrs-build (`gnu\libnxfront3ds.a` for llvm-mingw, `libnxfront3ds.a` on Linux), the whole engine with
/// the front end (so the system libraries are the Switch engine's).
pub fn find_engine3ds(gnu: bool) -> Result<Engine> {
    if let Some(p) = std::env::var_os("NXRS_ENGINE3DS_LIB") {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(Engine { lib: p, front: true })
        } else {
            Err(anyhow!("NXRS_ENGINE3DS_LIB={} does not exist", p.display()))
        };
    }
    let here = std::env::current_exe()?.parent().unwrap().to_path_buf();
    let p = if cfg!(any(target_os = "linux", target_os = "macos")) {
        here.join("libnxfront3ds.a")
    } else if gnu {
        gnu_lib_dir()?.join("libnxfront3ds.a")
    } else {
        here.join("nxfront3ds.lib")
    };
    if p.is_file() {
        Ok(Engine { lib: p, front: true })
    } else {
        bail!("the 3DS engine library {} is missing (cargo build --release -p front3ds, or set NXRS_ENGINE3DS_LIB)", p.display())
    }
}

/// The web build's optimization level for the game code (`gen_flags`), in place of `GEN_FLAGS`' -O1.
const WEB_GEN_OPT: &str = "-O2";

/// Flags for the loader executable (ordinary C, size over speed).
const STUB_FLAGS: &[&str] = &["-std=gnu11", "-O2", "-fms-runtime-lib=dll", "-w"];

/// System libraries the Rust runtime needs (`cargo rustc -p runtime -- --print native-static-libs`), plus what the
/// loader uses. `NXRS_LINK_LIBS` (space-separated) adds more when a runtime crate starts needing them.
const SYS_LIBS: &[&str] = &[
    "-lkernel32",
    "-lntdll",
    "-luserenv",
    "-lws2_32",
    "-ldbghelp",
    "-ladvapi32",
    "-lbcrypt",
    "-lsynchronization",
    "-luser32",
];

#[derive(Debug, Clone)]
pub struct Clang {
    pub path: PathBuf,
    /// "clang version 21.1.8"
    pub version: String,
    /// What an object depends on of the compiler: `--version` without InstalledDir (a moved toolchain keeps its
    /// objects), and the target.
    pub id: String,
    /// llvm-mingw and the gnullvm engine (no Visual Studio), else clang with Visual Studio's libraries.
    pub gnu: bool,
    /// `--target web`: Emscripten's compiler driver instead of clang (`path` is then emsdk's Python).
    pub web: Option<Emsdk>,
    /// `--target ios` / `ios-sim` (docs/47 P6): Xcode's clang for that triple, with the SDK it compiles against.
    pub ios: Option<(crate::ios::Target, PathBuf)>,
}

/// A pinned Emscripten SDK (docs/35): emcc.py run by the SDK's own Python with its own config file, so nothing from
/// the user's environment leaks in.
#[derive(Debug, Clone)]
pub struct Emsdk {
    pub root: PathBuf,
    pub emcc_py: PathBuf,
    pub config: PathBuf,
}

/// The web build's flags on top of `GEN_FLAGS` (less `-march` and the MSVC CRT choice): 64-bit memory (a Switch
/// title's guest window does not fit 4 GiB: docs/35 W0(d)), shared-memory threads, wasm SIMD.
/// `-mtail-call`: the dispatch's tail calls (src/runtime/web/boundary.c), and the generated code's calls of it in tail
/// position, so guest indirect-branch chains keep the host stack flat.
/// `-mrelaxed-simd`: the FP helpers' fused multiply-add as the relaxed madd (src/translator/runtime/simd_fp.h `FFMA`)
/// instead of a software fmaf call (WEB-W8b); Chrome has relaxed SIMD since 114.
pub const WEB_FLAGS: &[&str] = &[
    "-sMEMORY64=1",
    "-pthread",
    "-msimd128",
    "-mrelaxed-simd",
    "-mtail-call",
];

/// The web build's allocator: mimalloc (WEB-W10e). Emscripten's default dlmalloc has one lock for every thread; MK8D's
/// translation lanes and replay thread spent most of their busy time waiting for it (`emscripten_futex_wake` under
/// malloc/free), and the race went from ~24 to ~34 FPS with mimalloc's per-thread heaps. `NXRS_WEB_MALLOC=dlmalloc`
/// (or another Emscripten `MALLOC` value) links that one instead.
fn web_malloc(switch: Option<&str>) -> String {
    let m = match switch {
        Some(m) if !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => m,
        _ => "mimalloc",
    };
    format!("-sMALLOC={m}")
}

/// The web build's boundary between generated code and Rust (asm.rs on the other hosts), compiled into each web link.
const WEB_BOUNDARY: &str = include_str!("../../runtime/web/boundary.c");
/// The engine's calls into the page (docs/35 W3), linked with `--js-library`.
const WEB_JS_LIBRARY: &str = include_str!("../../front/web/link/nxrs-lib.js");
/// The GPU's Emscripten JS library (docs/35 W4): starts the page's GPU worker, fetches shader files.
const WEB_GPU_LIB: &str = include_str!("../../front/web/link/nxgfx.lib.js");
/// The cold module's loader of a split build (docs/35 §4.6, WEB-W6), linked with `--pre-js`.
const WEB_SPLIT_JS: &str = include_str!("../../front/web/link/split.js");

impl Clang {
    /// The command that runs this compiler: clang itself, or emcc.py under emsdk's Python with its config.
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.path);
        if let Some(e) = &self.web {
            c.arg("-E").arg(&e.emcc_py).env("EM_CONFIG", &e.config);
            if let Some(cache) = em_cache() {
                c.env("EM_CACHE", cache);
            }
            // emcc builds missing system libraries with emcc.exe sub-processes, which find Python on PATH
            if let Some(py_dir) = self.path.parent() {
                let mut paths = vec![py_dir.to_path_buf()];
                paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
                if let Ok(p) = std::env::join_paths(paths) {
                    c.env("PATH", p);
                }
            }
        }
        c
    }

    /// This compiler for an iOS target: Xcode's own clang and the target's SDK; objects are keyed by the triple.
    pub fn for_ios(&self, t: crate::ios::Target) -> Result<Clang> {
        let (path, sdk) = crate::ios::toolchain(t)?;
        let (version, id) = version_of(&path)?;
        Ok(Clang {
            path,
            version,
            id: format!("{id}\ntarget {}", t.triple()),
            gnu: false,
            web: None,
            ios: Some((t, sdk)),
        })
    }

    pub fn target(&self) -> &'static str {
        if let Some((t, _)) = &self.ios {
            t.triple()
        } else if self.web.is_some() {
            "wasm64-unknown-emscripten"
        } else if cfg!(target_os = "linux") {
            TARGET_LINUX
        } else if cfg!(target_os = "macos") {
            TARGET_MACOS
        } else if self.gnu {
            TARGET_GNU
        } else {
            TARGET
        }
    }

    /// The game-code flags for this toolchain (the MSVC CRT choice only applies to the MSVC target; Linux objects go
    /// into a shared object: position-independent).
    pub fn gen_flags(&self) -> Vec<String> {
        if self.web.is_some() {
            // WEB-W8: the game code at -O2 on the web (the main game thread's guest code is the web frame's critical
            // path; -O1 is the native choice for x86 instruction counts)
            return GEN_FLAGS
                .iter()
                .filter(|f| **f != MARCH && !f.starts_with("-fms-runtime-lib"))
                .map(|f| if *f == "-O1" { &WEB_GEN_OPT } else { f })
                .chain(WEB_FLAGS)
                .map(|s| s.to_string())
                .collect();
        }
        let linux = cfg!(target_os = "linux");
        let macos = cfg!(target_os = "macos");
        let mut v: Vec<String> = GEN_FLAGS
            .iter()
            .filter(|f| {
                if macos {
                    // Apple clang has neither the CRT flag nor the Linux -march=...+feature syntax
                    !f.starts_with("-march") && !f.starts_with("-fms-runtime-lib")
                } else {
                    !((self.gnu || linux) && f.starts_with("-fms-runtime-lib"))
                }
            })
            .map(|s| s.to_string())
            .collect();
        if macos {
            v.push(MARCH_MACOS.into());
            v.push("-fPIC".into());
            if let Some((_, sdk)) = &self.ios {
                v.extend(["-isysroot".into(), sdk.display().to_string()]);
            }
        } else if linux {
            v.push("-fPIC".into());
        }
        v
    }
}

/// Whether Visual Studio's C++ build tools (the MSVC libraries the MSVC-ABI engine links) are installed: vswhere's
/// answer, or a developer prompt's `VCToolsInstallDir`.
pub fn have_visual_studio() -> bool {
    if cfg!(not(windows)) {
        return false;
    }
    if std::env::var_os("VCToolsInstallDir").is_some() {
        return true;
    }
    let vswhere =
        PathBuf::from(r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe");
    Command::new(vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// The bundled llvm-mingw's clang: `NXRS_LLVM_MINGW\bin`, beside nxrs (`llvm-mingw\bin`, `..\toolchain\llvm-mingw\bin`),
/// or a development checkout's `build\tools\llvm-mingw`.
pub fn llvm_mingw_clang() -> Option<PathBuf> {
    let mut v = vec![];
    if let Some(d) = std::env::var_os("NXRS_LLVM_MINGW") {
        v.push(Path::new(&d).join(r"bin\clang.exe"));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        v.push(dir.join(r"llvm-mingw\bin\clang.exe"));
        v.push(dir.join(r"..\toolchain\llvm-mingw\bin\clang.exe"));
        for up in dir.ancestors().take(5) {
            v.push(up.join(r"build\tools\llvm-mingw\bin\clang.exe"));
        }
    }
    v.into_iter().find(|p| p.is_file())
}

/// Which toolchain: `NXRS_TOOLCHAIN=msvc|gnu`, else MSVC when it can work here (Visual Studio installed, a clang
/// found, the MSVC engine library beside nxrs-build or `NXRS_ENGINE_LIB`), else the bundled llvm-mingw when it is
/// there. A release may ship only the gnullvm engine: then a machine with Visual Studio builds with llvm-mingw too.
pub fn use_gnu() -> bool {
    if cfg!(target_os = "linux") {
        return false; // one toolchain on Linux: the system's clang and lld
    }
    match std::env::var("NXRS_TOOLCHAIN")
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some("gnu") | Some("mingw") | Some("gnullvm") => true,
        Some("msvc") => false,
        _ => llvm_mingw_clang().is_some() && !msvc_ready(),
    }
}

/// Everything the MSVC toolchain needs: Visual Studio's libraries, a clang, and the MSVC engine library.
fn msvc_ready() -> bool {
    let lib = std::env::var_os("NXRS_ENGINE_LIB")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|d| d.join("nxfront.lib")))
        });
    lib.is_some_and(|l| l.is_file())
        && candidates(None).iter().any(|p| p.is_file())
        && have_visual_studio()
}

/// The folder of the gnullvm engine libraries: `NXRS_GNU_LIBS`, else `gnu\` beside nxrs.
pub fn gnu_lib_dir() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("NXRS_GNU_LIBS") {
        return Ok(PathBuf::from(d));
    }
    Ok(std::env::current_exe()?.parent().unwrap().join("gnu"))
}

fn version_of(path: &Path) -> Result<(String, String)> {
    let out = Command::new(path)
        .arg("--version")
        .output()
        .with_context(|| format!("starting {}", path.display()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let first = text.lines().next().unwrap_or("").to_string();
    let Some(at) = first.find("clang version ") else {
        bail!("{} is not clang: {first:?}", path.display())
    };
    let version = first[at..]
        .split_whitespace()
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    Ok((version, toolchain_id(&text)))
}

/// What an object depends on of `clang --version`: where the toolchain is unpacked is not (llvm-mingw and the bundled
/// Linux clang print their folder in InstalledDir and in their configuration file's path), so a moved release keeps
/// its objects.
fn toolchain_id(version_text: &str) -> String {
    version_text
        .lines()
        .filter(|l| !l.starts_with("InstalledDir:") && !l.starts_with("Configuration file:"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn which(exe: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join(exe))
            .find(|p| p.is_file())
    })
}

/// Where clang is looked for, in order: `NXRS_CLANG`; `--cc` when it names a clang; the bundled one beside nxrs
/// (`clang\bin`, `..\toolchain\clang\bin`); `NXRT_LLVM` (the runtime's own tools use it); LLVM's installer's folder;
/// PATH.
pub fn candidates(cc_hint: Option<&str>) -> Vec<PathBuf> {
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        return candidates_linux(cc_hint);
    }
    let mut v = vec![];
    if let Some(p) = std::env::var_os("NXRS_CLANG") {
        v.push(PathBuf::from(p));
    }
    if let Some(cc) = cc_hint {
        let name = Path::new(cc)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if name.contains("clang") {
            v.push(PathBuf::from(cc));
        }
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        v.push(dir.join(r"clang\bin\clang.exe"));
        v.push(dir.join(r"..\toolchain\clang\bin\clang.exe"));
    }
    if let Some(d) = std::env::var_os("NXRT_LLVM") {
        v.push(Path::new(&d).join("clang.exe"));
    }
    v.push(PathBuf::from(r"C:\Program Files\LLVM\bin\clang.exe"));
    if let Some(p) = which("clang.exe") {
        v.push(p);
    }
    v
}

/// Linux: `NXRS_CLANG`; `--cc` when it names a clang; the bundled one beside nxrs-build (`clang/bin/clang`,
/// `../toolchain/clang/bin/clang`); `NXRT_LLVM`; PATH's `clang`, then its versioned names (`clang-21` .. `clang-15`).
fn candidates_linux(cc_hint: Option<&str>) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(p) = std::env::var_os("NXRS_CLANG") {
        v.push(PathBuf::from(p));
    }
    if let Some(cc) = cc_hint {
        if Path::new(cc)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().contains("clang"))
        {
            v.push(PathBuf::from(cc));
        }
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        v.push(dir.join("clang/bin/clang"));
        v.push(dir.join("../toolchain/clang/bin/clang"));
    }
    if let Some(d) = std::env::var_os("NXRT_LLVM") {
        v.push(Path::new(&d).join("clang"));
    }
    for n in
        std::iter::once("clang".to_string()).chain((15..=21).rev().map(|k| format!("clang-{k}")))
    {
        if let Some(p) = which(&n) {
            v.push(p);
        }
    }
    v
}

/// The linker clang drives on Linux (`-fuse-ld=lld`): ld.lld beside that clang or on PATH.
pub fn find_lld(clang: &Clang) -> Option<PathBuf> {
    let beside = clang
        .path
        .parent()
        .map(|d| d.join("ld.lld"))
        .filter(|p| p.is_file());
    beside
        .or_else(|| which("ld.lld"))
        .or_else(|| (15..=21).rev().find_map(|k| which(&format!("ld.lld-{k}"))))
}

pub fn find_clang(cc_hint: Option<&str>) -> Result<Clang> {
    if use_gnu() {
        let path = llvm_mingw_clang().ok_or_else(|| anyhow!("NXRS_TOOLCHAIN=gnu, but llvm-mingw is not bundled (llvm-mingw\\bin beside nxrs, or NXRS_LLVM_MINGW)"))?;
        let (version, id) = version_of(&path)?;
        return Ok(Clang {
            path,
            version,
            id: format!("{id}\ntarget {TARGET_GNU}"),
            gnu: true,
            web: None,
            ios: None,
        });
    }
    let tried = candidates(cc_hint);
    let target = if cfg!(target_os = "linux") {
        TARGET_LINUX
    } else if cfg!(target_os = "macos") {
        TARGET_MACOS
    } else {
        TARGET
    };
    for path in &tried {
        if path.is_file() {
            let (version, id) = version_of(path)?;
            return Ok(Clang {
                path: path.clone(),
                version,
                id: format!("{id}\ntarget {target}"),
                gnu: false,
                web: None,
                ios: None,
            });
        }
    }
    bail!(
        "clang not found (tried NXRS_CLANG, --cc, the bundled clang, NXRT_LLVM, LLVM's folder, PATH): {}",
        tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("; ")
    )
}

/// The Emscripten cache (system headers and libraries) emcc uses: the user's `EM_CACHE` when set, else
/// `<target>\emcache` when nxrs-build runs from a development tree's `target\<profile>` (`scripts/build/web.ps1` sets
/// the same folder). A development tree reaches emsdk through the shared `build\tools` junction, and emsdk's own
/// cache is keyed by that path: two worktrees cleared each other's (WEB-W5). A release (emsdk beside nxrs-build)
/// keeps emsdk's own.
pub fn em_cache() -> Option<PathBuf> {
    if let Some(c) = std::env::var_os("EM_CACHE").filter(|c| !c.is_empty()) {
        return Some(PathBuf::from(c));
    }
    let exe = std::env::current_exe().ok()?;
    em_cache_for(&exe)
}

/// `<target>\emcache` for an executable under a `target` folder.
fn em_cache_for(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .find(|d| d.file_name().is_some_and(|n| n == "target"))
        .map(|t| t.join("emcache"))
}

/// The Emscripten SDK for `--target web`: `NXRS_EMSDK`, else `emsdk` beside nxrs-build, else the development tree's
/// `build\tools\emsdk` (above `target\<profile>`). Run through its own Python and `.emscripten` config.
pub fn find_emcc() -> Result<Clang> {
    let here = std::env::current_exe()?.parent().unwrap().to_path_buf();
    let mut tried = vec![];
    if let Some(p) = std::env::var_os("NXRS_EMSDK") {
        tried.push(PathBuf::from(p));
    }
    tried.push(here.join("emsdk"));
    if let Some(repo) = here.ancestors().find(|d| d.join("build").join("tools").join("emsdk").is_dir()) {
        tried.push(repo.join("build").join("tools").join("emsdk"));
    }
    for root in &tried {
        let emcc_py = root.join("upstream").join("emscripten").join("emcc.py");
        let config = root.join(".emscripten");
        let python = std::fs::read_dir(root.join("python"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join(if cfg!(windows) { "python.exe" } else { "bin/python3" }))
            .find(|p| p.is_file());
        let (Some(python), true, true) = (python, emcc_py.is_file(), config.is_file()) else {
            continue;
        };
        let web = Emsdk {
            root: root.clone(),
            emcc_py,
            config,
        };
        let mut c = Clang {
            path: python,
            version: String::new(),
            id: String::new(),
            gnu: false,
            web: Some(web),
            ios: None,
        };
        let o = c.command().arg("--version").output().context("running emcc --version")?;
        let first = String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string();
        if !o.status.success() || first.is_empty() {
            bail!("emcc in {} does not run: {}", root.display(), String::from_utf8_lossy(&o.stderr).trim());
        }
        c.version = first.clone();
        c.id = format!("{first}\ntarget {}", c.target());
        return Ok(c);
    }
    bail!(
        "the Emscripten SDK was not found for --target web (tried NXRS_EMSDK, emsdk beside nxrs-build, build\\tools\\emsdk): {}",
        tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("; ")
    )
}

/// What the code DLL links: the whole engine (`nxfront.lib`: front end, os services, graphics and the runtime;
/// the game enters `nxfront_main`) for a title built on Nintendo's SDK, or the runtime alone (`nxrt.lib`,
/// `nxrt_main`) for homebrew that brings its own (the runtime's tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engine {
    pub lib: PathBuf,
    /// The front end (`nxfront_main`, the os layer's cpu.h overlay) or the runtime alone (`nxrt_main`).
    pub front: bool,
}

impl Engine {
    pub fn entry(&self) -> &'static str {
        if self.front {
            "nxfront_main"
        } else {
            "nxrt_main"
        }
    }
}

/// `nxfront.lib` beside nxrs (or `NXRS_ENGINE_LIB`; `gnu\libnxfront.a` for llvm-mingw) for an SDK title, else the
/// runtime (`find_runtime_lib`).
pub fn find_engine(sdk_title: bool, gnu: bool) -> Result<Engine> {
    if !sdk_title {
        return Ok(Engine {
            lib: find_runtime_lib(gnu)?,
            front: false,
        });
    }
    if let Some(p) = std::env::var_os("NXRS_ENGINE_LIB") {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(Engine {
                lib: p,
                front: true,
            })
        } else {
            Err(anyhow!("NXRS_ENGINE_LIB={} does not exist", p.display()))
        };
    }
    let here = std::env::current_exe()?.parent().unwrap().to_path_buf();
    let p = if cfg!(any(target_os = "linux", target_os = "macos")) {
        here.join("libnxfront.a")
    } else if gnu {
        gnu_lib_dir()?.join("libnxfront.a")
    } else {
        here.join("nxfront.lib")
    };
    if p.is_file() {
        Ok(Engine {
            lib: p,
            front: true,
        })
    } else {
        bail!("the engine library {} is missing (cargo build --release -p front, or set NXRS_ENGINE_LIB)", p.display())
    }
}

/// System libraries the whole engine needs on top of [`SYS_LIBS`]: COM, the window and its theme, the shell, audio
/// (WinMM), HID controllers (SetupAPI, HID), video recording (Media Foundation).
const ENGINE_LIBS: &[&str] = &[
    "-lole32",
    "-loleaut32",
    "-lgdi32",
    "-lshell32",
    "-ldwmapi",
    "-luxtheme",
    "-limm32",
    "-lcomctl32",
    "-lwinmm",
    "-lpropsys",
    "-llegacy_stdio_definitions",
    "-lsetupapi",
    "-lhid",
    "-lmfplat",
    "-lmfreadwrite",
    "-lmfuuid",
];

/// The runtime library the code DLL links: `NXRS_RUNTIME_LIB`, else `nxrt.lib` beside nxrs (`gnu\libnxrt.a`).
pub fn find_runtime_lib(gnu: bool) -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("NXRS_RUNTIME_LIB") {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(anyhow!("NXRS_RUNTIME_LIB={} does not exist", p.display()))
        };
    }
    let exe = std::env::current_exe()?;
    let p = if cfg!(any(target_os = "linux", target_os = "macos")) {
        exe.parent().unwrap().join("libnxrt.a")
    } else if gnu {
        gnu_lib_dir()?.join("libnxrt.a")
    } else {
        exe.parent().unwrap().join("nxrt.lib")
    };
    if p.is_file() {
        Ok(p)
    } else {
        bail!("the runtime library {} is missing (cargo build --release -p runtime, or set NXRS_RUNTIME_LIB)", p.display())
    }
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// One compile unit.
#[derive(Debug, Clone)]
pub struct Unit {
    pub src: PathBuf,
    pub obj: PathBuf,
    pub flags: Vec<String>,
    /// Header bytes the unit can include, already hashed (see [`headers_key`]).
    pub headers: String,
}

/// sha256 over the compiler id and every header (name and bytes): what all objects of a build depend on besides
/// their own C and flags.
pub fn headers_key(clang: &Clang, headers: &[PathBuf]) -> Result<String> {
    let mut h = Sha256::new();
    h.update(clang.id.as_bytes());
    let mut hs: Vec<&PathBuf> = headers.iter().collect();
    hs.sort();
    for p in hs {
        h.update(b"\0");
        h.update(p.file_name().unwrap().to_string_lossy().as_bytes());
        h.update(b"\0");
        h.update(std::fs::read(p).with_context(|| format!("reading {}", p.display()))?);
    }
    Ok(hex(&h.finalize()))
}

/// An object's key: the headers' key, its flags with the build folder's path taken out (a moved build keeps its
/// objects), and its C.
pub fn object_key(unit: &Unit, root: &Path) -> Result<String> {
    let mut h = Sha256::new();
    h.update(unit.headers.as_bytes());
    let root = root.display().to_string();
    for f in &unit.flags {
        h.update(f.replace(&root, "<build>").as_bytes());
        h.update(b"\0");
    }
    h.update(std::fs::read(&unit.src).with_context(|| format!("reading {}", unit.src.display()))?);
    Ok(hex(&h.finalize()))
}

fn stamp_of(obj: &Path) -> PathBuf {
    obj.with_extension("key")
}

/// A crash of the compiler itself (as opposed to an error in the source). This machine has been seen to crash
/// compilers at random under parallel load; a crash is retried, an error is not.
fn crashed(code: Option<i32>, stderr: &str) -> bool {
    stderr.contains("PLEASE submit a bug report")
        || stderr.contains("FILES TO THE BUG REPORT")
        || matches!(code, Some(c) if (c as u32) >= 0xC000_0000)
        || code.is_none()
}

fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    // A file just written is often held for a moment by antivirus or the indexer: a rename then fails with
    // ERROR_SHARING_VIOLATION / ACCESS_DENIED.
    let mut last = None;
    for k in 0..40 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(250 * (1 + k / 8)));
            }
        }
    }
    Err(last.unwrap())
}

fn compile_one(clang: &Clang, unit: &Unit, key: &str) -> Result<(), String> {
    let tmp = unit.obj.with_extension("o.part");
    let mut last = String::new();
    for attempt in 0..3 {
        let mut cmd = clang.command();
        // emcc picks the wasm target from its own settings (-sMEMORY64); clang is told the triple
        if clang.web.is_none() {
            cmd.arg(format!("--target={}", clang.target()));
        }
        let out = cmd
            .args(&unit.flags)
            .arg("-c")
            .arg(&unit.src)
            .arg("-o")
            .arg(&tmp)
            .output()
            .map_err(|e| format!("starting {}: {e}", clang.path.display()))?;
        if out.status.success() {
            rename_retry(&tmp, &unit.obj).map_err(|e| format!("{}: {e}", unit.obj.display()))?;
            std::fs::write(stamp_of(&unit.obj), key)
                .map_err(|e| format!("{}: {e}", unit.obj.display()))?;
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        last = format!(
            "{}: {}",
            unit.src.file_name().unwrap().to_string_lossy(),
            tail(&err, 3000)
        );
        if !crashed(out.status.code(), &err) {
            break;
        }
        eprintln!(
            "compile: {}: the compiler crashed (attempt {}), trying again",
            unit.src.display(),
            attempt + 1
        );
    }
    Err(last)
}

fn tail(s: &str, n: usize) -> &str {
    let s = s.trim();
    if s.len() <= n {
        return s;
    }
    let mut at = s.len() - n;
    while !s.is_char_boundary(at) {
        at += 1;
    }
    &s[at..]
}

#[derive(Debug, Default, Clone)]
pub struct CompileReport {
    pub units: usize,
    pub compiled: usize,
    pub seconds: f64,
}

/// Compiles every unit whose object is missing or stale, `jobs` at a time, the largest first; `say` gets
/// "compiled n/m (Ns)" every ten units and at the end.
pub fn compile(
    clang: &Clang,
    units: &[Unit],
    root: &Path,
    jobs: usize,
    say: &(dyn Fn(&str) + Sync),
) -> Result<CompileReport> {
    let t0 = Instant::now();
    let mut order: Vec<(u64, usize)> = units
        .iter()
        .enumerate()
        .map(|(i, u)| (std::fs::metadata(&u.src).map(|m| m.len()).unwrap_or(0), i))
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let compiled = AtomicUsize::new(0);
    let error: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(&(_, ui)) = order.get(i) else { break };
                if error.lock().unwrap().is_some() {
                    break;
                }
                let unit = &units[ui];
                let r = (|| -> Result<(), String> {
                    let key = object_key(unit, root).map_err(|e| e.to_string())?;
                    let fresh = unit.obj.is_file()
                        && std::fs::read_to_string(stamp_of(&unit.obj)).ok().as_deref()
                            == Some(key.as_str());
                    if fresh {
                        return Ok(());
                    }
                    let _ = std::fs::remove_file(stamp_of(&unit.obj));
                    compiled.fetch_add(1, Ordering::Relaxed);
                    compile_one(clang, unit, &key)
                })();
                if let Err(e) = r {
                    error.lock().unwrap().get_or_insert(e);
                    break;
                }
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                if n % 10 == 0 || n == units.len() {
                    say(&format!(
                        "  compiled {n}/{} ({:.0}s)",
                        units.len(),
                        t0.elapsed().as_secs_f64()
                    ));
                }
            });
        }
    });
    if let Some(e) = error.into_inner().unwrap() {
        bail!("Compilation failed:\n{e}");
    }
    Ok(CompileReport {
        units: units.len(),
        compiled: compiled.into_inner(),
        seconds: t0.elapsed().as_secs_f64(),
    })
}

/// Deletes objects (and their keys) in `dir` that no unit produces any more (chunks an earlier version had).
pub fn remove_stale_objects(dir: &Path, units: &[Unit]) -> usize {
    let keep: std::collections::HashSet<&Path> = units.iter().map(|u| u.obj.as_path()).collect();
    let mut n = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "o") && !keep.contains(p.as_path()) {
            let _ = std::fs::remove_file(stamp_of(&p));
            if std::fs::remove_file(&p).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Response-file text: one quoted path a line, forward slashes (lld-link and the clang driver read both).
pub fn response_file(objs: &[PathBuf]) -> String {
    objs.iter()
        .map(|o| format!("\"{}\"\n", o.display().to_string().replace('\\', "/")))
        .collect()
}

fn run_link(clang: &Clang, args: &[String], cwd: &Path) -> Result<()> {
    let sysroot: Vec<String> = match &clang.ios {
        Some((_, sdk)) => vec!["-isysroot".into(), sdk.display().to_string()],
        None => vec![],
    };
    let out = Command::new(&clang.path)
        .arg(format!("--target={}", clang.target()))
        .args(&sysroot)
        .args(args)
        .current_dir(cwd)
        .output()
        .with_context(|| format!("starting {}", clang.path.display()))?;
    if !out.status.success() {
        bail!(
            "Linking failed:\n{}{}",
            tail(&String::from_utf8_lossy(&out.stdout), 2000),
            tail(&String::from_utf8_lossy(&out.stderr), 4000)
        );
    }
    Ok(())
}

/// What the gnullvm engine adds (`--print native-static-libs`): the windows crate's import library (shipped in
/// `gnu\`) and LLVM's unwinder, linked statically so the game needs no llvm-mingw DLL.
const GNU_LIBS: &[&str] = &[
    "-lwindows.0.52.0",
    "-Wl,-Bstatic",
    "-lunwind",
    "-Wl,-Bdynamic",
];

fn extra_libs(front: bool, gnu: bool) -> Vec<String> {
    let mut v: Vec<String> = SYS_LIBS.iter().map(|s| s.to_string()).collect();
    if front {
        // the MinGW CRT has the stdio functions MSVC keeps in legacy_stdio_definitions
        v.extend(
            ENGINE_LIBS
                .iter()
                .filter(|l| !(gnu && l.contains("legacy_stdio")))
                .map(|s| s.to_string()),
        );
    }
    if gnu {
        if let Ok(d) = gnu_lib_dir() {
            v.push(format!("-L{}", d.display()));
        }
        v.extend(GNU_LIBS.iter().map(|s| s.to_string()));
    }
    if let Ok(more) = std::env::var("NXRS_LINK_LIBS") {
        v.extend(more.split_whitespace().map(String::from));
    }
    v
}

/// `<dll>`: every object and the runtime library, through a response file (hundreds of objects pass the command
/// line's limit). Written as `<dll>.part` and renamed, so a failed link leaves the previous DLL whole.
/// Linux: what the engine's static libraries need of the system (`cargo rustc --crate-type staticlib --
/// --print native-static-libs`): the runtime's, and for the whole engine ALSA (cpal's sound), the codec libraries
/// (opus, libvpx, dav1d) and FFmpeg's libavcodec / libavutil (H.264 and AAC). A release builds the engine with
/// `NXRS_CODECS` (scripts/build/linux-deps.sh): the codecs are then inside `libnxfront.a` and only ALSA is linked.
const LINUX_SYS_LIBS: &[&str] = &[
    "-lgcc_s",
    "-lutil",
    "-lrt",
    "-lpthread",
    "-lm",
    "-ldl",
    "-lc",
];
const LINUX_ENGINE_LIBS: &[&str] = if STATIC_CODECS {
    &["-lasound"]
} else {
    &[
        "-lopus",
        "-lvpx",
        "-ldav1d",
        "-lavcodec",
        "-lavutil",
        "-lasound",
    ]
};

/// System libraries the engine's Rust static library needs on macOS (`cargo rustc --crate-type staticlib --
/// --print native-static-libs`): libSystem (which Apple clang links anyway), the resolver (`lookup_host`), the C
/// math and pthread aliases, and dl for the loader's dlopen.
const MACOS_SYS_LIBS: &[&str] = &[
    "-lSystem",
    "-lresolv",
    "-lc",
    "-lm",
    "-lpthread",
    "-ldl",
    "-liconv",
    "-lobjc",
];

/// The frameworks the whole engine's static library references on macOS. The front end (AppKit window, Metal,
/// QuartzCore), the sound and media (AudioToolbox, AVFoundation, VideoToolbox) and the OS (IOKit for power/battery)
/// are all in the system SDK; cpal's CoreAudio and CoreFoundation come via the `-framework` list too. No codec
/// library is named: opus, libvpx and dav1d are inside the engine's static library (src/os/build.rs, the arm64
/// archives of src/os/third_party), so a built game loads nothing but the system's libraries.
const MACOS_ENGINE_LIBS: &[&str] = &[
    "-framework",
    "AppKit",
    "-framework",
    "Metal",
    "-framework",
    "QuartzCore",
    "-framework",
    "Foundation",
    "-framework",
    "CoreFoundation",
    "-framework",
    "AudioToolbox",
    "-framework",
    "CoreAudio",
    "-framework",
    "AVFoundation",
    "-framework",
    "VideoToolbox",
    "-framework",
    "IOKit",
    "-framework",
    "CoreVideo",
    "-framework",
    "CoreMedia",
    // winit's keyboard layout and key mapping (Carbon's HIToolbox)
    "-framework",
    "Carbon",
    // controllers and their rumble (os/src/input/gc_apple.m)
    "-framework",
    "GameController",
    "-framework",
    "CoreHaptics",
];

/// Whether this engine was built with the codecs inside it (`NXRS_CODECS` when nxrs-build and the engine libraries
/// were built, one cargo run: src/os/build.rs links them statically then).
pub const STATIC_CODECS: bool = option_env!("NXRS_CODECS").is_some();

/// `<name>_code.so` on Linux: every object and the engine library, `-Bsymbolic`, nothing left undefined.
fn link_so(
    clang: &Clang,
    objs: &[PathBuf],
    engine: &Engine,
    obj_dir: &Path,
    so: &Path,
) -> Result<()> {
    let rsp = obj_dir.join("link.rsp");
    std::fs::write(&rsp, response_file(objs))?;
    let part = so.with_file_name(format!(
        "{}.part",
        so.file_name().unwrap().to_string_lossy()
    ));
    let mut args: Vec<String> = vec![
        "-shared".into(),
        "-fuse-ld=lld".into(),
        "-o".into(),
        part.display().to_string(),
        format!("@{}", rsp.display()),
        engine.lib.display().to_string(),
        "-Wl,-Bsymbolic".into(),
        "-Wl,--no-undefined".into(),
        "-Wl,-z,noexecstack".into(),
        format!("-Wl,-soname,{}", so.file_name().unwrap().to_string_lossy()),
    ];
    if engine.front {
        args.extend(LINUX_ENGINE_LIBS.iter().map(|s| s.to_string()));
    }
    args.extend(LINUX_SYS_LIBS.iter().map(|s| s.to_string()));
    if let Ok(more) = std::env::var("NXRS_LINK_LIBS") {
        args.extend(more.split_whitespace().map(String::from));
    }
    run_link(clang, &args, obj_dir)?;
    rename_retry(&part, so)
        .with_context(|| format!("{} is in use. Close the game and try again.", so.display()))?;
    Ok(())
}

/// `<name>_code.dylib` on macOS: every object and the engine library as a dynamic library. `-install_name
/// @rpath/<name>_code.dylib` lets the loader find it beside itself; the generated code's calls into the runtime
/// bind inside the image with `-Bind_at_load` off and the runtime's own symbol visibility (as `-Bsymbolic` does on
/// Linux). Ad-hoc signing (`codesign -s -`) happens after the bundle is assembled (pipeline.rs).
/// Compiled on every host (as `link_so` is): `link_dll` calls it from a `cfg!(target_os = "macos")` branch.
fn link_dylib(
    clang: &Clang,
    objs: &[PathBuf],
    engine: &Engine,
    obj_dir: &Path,
    dylib: &Path,
) -> Result<()> {
    let rsp = obj_dir.join("link.rsp");
    std::fs::write(&rsp, response_file(objs))?;
    let part = dylib.with_file_name(format!(
        "{}.part",
        dylib.file_name().unwrap().to_string_lossy()
    ));
    let name = dylib.file_name().unwrap().to_string_lossy().into_owned();
    let mut args: Vec<String> = vec![
        "-dynamiclib".into(),
        "-o".into(),
        part.display().to_string(),
        format!("@{}", rsp.display()),
        engine.lib.display().to_string(),
        "-install_name".into(),
        format!("@rpath/{name}"),
        "-Wl,-dead_strip".into(),
    ];
    if engine.front {
        args.extend(MACOS_ENGINE_LIBS.iter().map(|s| s.to_string()));
    }
    args.extend(MACOS_SYS_LIBS.iter().map(|s| s.to_string()));
    if let Ok(more) = std::env::var("NXRS_LINK_LIBS") {
        args.extend(more.split_whitespace().map(String::from));
    }
    run_link(clang, &args, obj_dir)?;
    rename_retry(&part, dylib).with_context(|| {
        format!(
            "{} is in use. Close the game and try again.",
            dylib.display()
        )
    })?;
    Ok(())
}

pub fn link_dll(
    clang: &Clang,
    objs: &[PathBuf],
    engine: &Engine,
    obj_dir: &Path,
    dll: &Path,
) -> Result<()> {
    if cfg!(target_os = "linux") {
        return link_so(clang, objs, engine, obj_dir, dll);
    }
    if cfg!(target_os = "macos") {
        return link_dylib(clang, objs, engine, obj_dir, dll);
    }
    let rsp = obj_dir.join("link.rsp");
    std::fs::write(&rsp, response_file(objs))?;
    let part = dll.with_file_name(format!(
        "{}.part",
        dll.file_name().unwrap().to_string_lossy()
    ));
    let args = dll_link_args(clang.gnu, engine, obj_dir, &rsp, &part);
    run_link(clang, &args, obj_dir)?;
    rename_retry(&part, dll)
        .with_context(|| format!("{} is in use. Close the game and try again.", dll.display()))?;
    Ok(())
}

/// The Windows code DLL's link command after the compiler and its target: what a full build and `relink` both run
/// (the one place its flags are spelled, so the two cannot differ).
pub fn dll_link_args(gnu: bool, engine: &Engine, obj_dir: &Path, rsp: &Path, part: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec!["-shared".into(), "-fuse-ld=lld".into()];
    if !gnu {
        args.push("-fms-runtime-lib=dll".into());
    }
    args.extend([
        "-o".into(),
        part.display().to_string(),
        format!("@{}", rsp.display()),
        engine.lib.display().to_string(),
        // the import library and export file stay with the objects, not beside the game
        if gnu {
            format!("-Wl,--out-implib,{}", obj_dir.join("code.dll.a").display())
        } else {
            format!("-Wl,/implib:{}", obj_dir.join("code.lib").display())
        },
    ]);
    if gnu {
        // compiler-rt's builtins, statically: no llvm-mingw DLL beside the game
        args.extend(["-static-libgcc".into(), "--rtlib=compiler-rt".into()]);
    }
    args.extend(extra_libs(engine.front, gnu));
    args
}

/// A code library with no engine in it (A32-W5): a 32-bit Switch module's generated C, which needs only the C
/// runtime, linked as a DLL the host loads and reads the recomp.h tables of (`recomp_entries`).
pub fn link_code_dll(clang: &Clang, objs: &[PathBuf], obj_dir: &Path, dll: &Path) -> Result<()> {
    // macOS: the same dylib form as `link_dylib` but with no engine in it — the A32/Switch32 modules' generated C
    // (A32-W5) links only the C runtime; the host reads their recomp tables. Apple clang has no `-fuse-ld=lld` and
    // no import library: the module's symbols are exported from the dylib itself.
    if cfg!(target_os = "macos") {
        let rsp = obj_dir.join("link.rsp");
        std::fs::write(&rsp, response_file(objs))?;
        let part =
            dll.with_file_name(format!("{}.part", dll.file_name().unwrap().to_string_lossy()));
        let args: Vec<String> = vec![
            "-dynamiclib".into(),
            "-o".into(),
            part.display().to_string(),
            format!("@{}", rsp.display()),
            "-install_name".into(),
            format!("@rpath/{}", dll.file_name().unwrap().to_string_lossy()),
            "-Wl,-dead_strip".into(),
        ];
        run_link(clang, &args, obj_dir)?;
        return rename_retry(&part, dll)
            .with_context(|| format!("{} is in use", dll.display()));
    }
    let rsp = obj_dir.join("link.rsp");
    std::fs::write(&rsp, response_file(objs))?;
    let part = dll.with_file_name(format!("{}.part", dll.file_name().unwrap().to_string_lossy()));
    let mut args: Vec<String> = vec!["-shared".into(), "-fuse-ld=lld".into()];
    if !clang.gnu {
        args.push("-fms-runtime-lib=dll".into());
    }
    args.extend([
        "-o".into(),
        part.display().to_string(),
        format!("@{}", rsp.display()),
        if clang.gnu {
            format!("-Wl,--out-implib,{}", obj_dir.join("code.dll.a").display())
        } else {
            format!("-Wl,/implib:{}", obj_dir.join("code.lib").display())
        },
    ]);
    if clang.gnu {
        args.extend(["-static-libgcc".into(), "--rtlib=compiler-rt".into()]);
    }
    run_link(clang, &args, obj_dir)?;
    rename_retry(&part, dll).with_context(|| format!("{} is in use", dll.display()))?;
    Ok(())
}

/// The loader: `<name>.exe` loads `<name>_code.dll` beside it and calls `nxrs_game_main(argc, argv)`. Its data
/// folder `<name>_data` is handed over as NXRS_DATA, and its `exefs` as NXRT_EXEFS (the runtime's module folder),
/// unless the environment sets them already.
pub const STUB_C: &str = r#"#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

typedef int (*nxrs_entry)(int argc, char **argv);

/* Hybrid systems otherwise put this unknown executable on the integrated GPU. These exports are the documented
   NVIDIA / AMD application hints (read from the executable, not a DLL) and do nothing on systems without switchable
   graphics. */
__declspec(dllexport) DWORD NvOptimusEnablement = 1;
__declspec(dllexport) int AmdPowerXpressRequestHighPerformance = 1;

/* A windowed program: a failure before the game's own log exists goes to stderr when it is redirected, and to a message
   box for a player who started the game from the launcher or the Explorer. */
static void fail(const wchar_t *what, const wchar_t *path, DWORD err) {
    wchar_t msg[4200];
    _snwprintf(msg, 4200, L"%ls: %ls (error %lu)", what, path, (unsigned long)err);
    msg[4199] = 0;
    HANDLE e = GetStdHandle(STD_ERROR_HANDLE);
    if (e && e != INVALID_HANDLE_VALUE && GetFileType(e) != FILE_TYPE_UNKNOWN) fwprintf(stderr, L"%ls\n", msg);
    else MessageBoxW(NULL, msg, L"nxrs", MB_OK | MB_ICONERROR);
}

int main(int argc, char **argv) {
    static wchar_t self[32768], dll[32768], data[32768], exefs[32768];
    DWORD n = GetModuleFileNameW(NULL, self, 32768);
    if (n == 0 || n >= 32768) { fail(L"cannot read the executable's path", L"", GetLastError()); return 1; }
    size_t len = wcslen(self);
    if (len > 4 && _wcsicmp(self + len - 4, L".exe") == 0) self[len - 4] = 0;
    if (_snwprintf(dll, 32768, L"%ls_code.dll", self) < 0 || _snwprintf(data, 32768, L"%ls_data", self) < 0
        || _snwprintf(exefs, 32768, L"%ls_data\\exefs", self) < 0) { fail(L"path too long", self, 0); return 1; }
    if (!GetEnvironmentVariableW(L"NXRS_DATA", NULL, 0)) SetEnvironmentVariableW(L"NXRS_DATA", data);
    if (!GetEnvironmentVariableW(L"NXRT_EXEFS", NULL, 0)) SetEnvironmentVariableW(L"NXRT_EXEFS", exefs);
    HMODULE code = LoadLibraryExW(dll, NULL, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!code) { fail(L"cannot load the game code", dll, GetLastError()); return 1; }
    nxrs_entry entry = (nxrs_entry)(void *)GetProcAddress(code, "nxrs_game_main");
    if (!entry) { fail(L"the game code has no nxrs_game_main (rebuild the game)", dll, GetLastError()); return 1; }
    return entry(argc, argv);
}
"#;

/// The loader on Linux: `<name>` loads `<name>_code.so` beside it (dlopen) and calls `nxrs_game_main(argc, argv)`,
/// with `NXRS_DATA` / `NXRT_EXEFS` set as on Windows. The main thread's stack is 16 MB as there: a lower limit is raised
/// and the loader runs itself again (the main stack is sized when a program starts). A failure before the game's
/// own log exists goes to stderr and, without a terminal, to the desktop's message box (zenity / kdialog).
pub const STUB_C_LINUX: &str = r#"#define _GNU_SOURCE
#include <dlfcn.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <spawn.h>
#include <unistd.h>

extern char **environ;
typedef int (*nxrs_entry)(int argc, char **argv);

static void fail(const char *what, const char *path, const char *why) {
    char msg[8192];
    snprintf(msg, sizeof msg, "%s: %s (%s)", what, path, why ? why : "");
    fprintf(stderr, "%s\n", msg);
    if (!isatty(2) && (getenv("DISPLAY") || getenv("WAYLAND_DISPLAY"))) {
        char *z[] = {"zenity", "--error", "--no-markup", "--title=nxrs", "--text", msg, NULL};
        char *k[] = {"kdialog", "--title", "nxrs", "--error", msg, NULL};
        pid_t pid;
        if (!posix_spawnp(&pid, z[0], NULL, NULL, z, environ) || !posix_spawnp(&pid, k[0], NULL, NULL, k, environ)) {
            int st;
            waitpid(pid, &st, 0);
        }
    }
}

int main(int argc, char **argv) {
    static char self[PATH_MAX], lib[PATH_MAX + 16], data[PATH_MAX + 16], exefs[PATH_MAX + 32];
    ssize_t n = readlink("/proc/self/exe", self, sizeof self - 1);
    if (n <= 0) { fail("cannot read the executable's path", "/proc/self/exe", NULL); return 1; }
    self[n] = 0;
    /* the game's start-up runs on the main thread: 16 MB of stack, as the Windows loader links it */
    struct rlimit rl;
    const rlim_t want = 16u << 20;
    if (!getrlimit(RLIMIT_STACK, &rl) && rl.rlim_cur != RLIM_INFINITY && rl.rlim_cur < want && !getenv("NXRS_STACK_SET")) {
        rl.rlim_cur = (rl.rlim_max == RLIM_INFINITY || rl.rlim_max >= want) ? want : rl.rlim_max;
        if (!setrlimit(RLIMIT_STACK, &rl)) {
            setenv("NXRS_STACK_SET", "1", 1);
            execv(self, argv);
        }
    }
    unsetenv("NXRS_STACK_SET");
    snprintf(lib, sizeof lib, "%s_code.so", self);
    snprintf(data, sizeof data, "%s_data", self);
    snprintf(exefs, sizeof exefs, "%s_data/exefs", self);
    setenv("NXRS_DATA", data, 0);
    setenv("NXRT_EXEFS", exefs, 0);
    void *code = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
    if (!code) { fail("cannot load the game code", lib, dlerror()); return 1; }
    nxrs_entry entry = (nxrs_entry)dlsym(code, "nxrs_game_main");
    if (!entry) { fail("the game code has no nxrs_game_main (rebuild the game)", lib, dlerror()); return 1; }
    return entry(argc, argv);
}
"#;

/// The loader on macOS: `<name>` (inside `<name>.app/Contents/MacOS`) loads `<name>_code.dylib` beside it (dlopen)
/// and calls `nxrs_game_main(argc, argv)`, with `NXRS_DATA` / `NXRT_EXEFS` set as on the other hosts. The guest's
/// main runs on a 16 MiB worker the front end spawns, so the main thread — the AppKit event loop — needs no stack
/// raise here (unlike the Linux loader). A failure before the game's own log exists goes to stderr (the launcher
/// captures it into the build log).
pub const STUB_C_MACOS: &str = r#"#include <dlfcn.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifdef NXRS_PROGRAM
#include <sys/file.h>
#include <sys/stat.h>
#include <errno.h>
// Inherit the open descriptions across ExecuteProgram. Verify the inode and
// take the lock even for inherited descriptors, so env alone cannot bypass it.
static int lock_dir(const char *path, const char *key, int inherited) {
    int fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
    if (fd < 0) return -1;
    if (inherited) {
        const char *v = getenv(key);
        int old = v ? atoi(v) : -1;
        struct stat a, b;
        if (old < 3 || old == fd || fstat(old, &a) || fstat(fd, &b) ||
            a.st_dev != b.st_dev || a.st_ino != b.st_ino) return -1;
        close(fd);
        fd = old;
    }
    char value[32];
    snprintf(value, sizeof value, "%d", fd);
    return flock(fd, LOCK_EX | LOCK_NB) || setenv(key, value, 1) ? -1 : 0;
}
static int managed(char *self, char *data, char *lib, int argc, char **argv) {
    char dir[PATH_MAX], output[PATH_MAX], root[PATH_MAX], state[PATH_MAX], mods[PATH_MAX];
    if (strlcpy(dir, self, sizeof dir) >= sizeof dir) return -1;
    char *name = strrchr(dir, '/');
    if (!name) return -1;
    *name++ = 0;
    const char *parent = getenv("NXRS_HANDOFF_PID");
    int inherited = parent != NULL;
    if (parent) {
        int pid = atoi(parent);
        if (pid <= 1) return -1;
        for (int i = 0; i < 1500 && getppid() == pid; i++) usleep(10000);
        if (getppid() == pid) return -1;
        unsetenv("NXRS_HANDOFF_PID");
    }
    if (snprintf(output, sizeof output, "%s/../../..", dir) >= sizeof output ||
        lock_dir(output, "NXRS_OUTPUT_FD", inherited)) return -1;
    // The parent checked the manifest, NPDM and generation of both programs.
    // Accept only a canonical decimal index on an inherited primary launch;
    // never take a pathname from the environment.
    unsigned long long program = NXRS_PROGRAM;
    const char *index = getenv("NXRS_HANDOFF_INDEX");
    char selected[PATH_MAX];
    if (index) {
        if (!inherited || (program & 8191ULL) || !*index || strlen(index) > 3 ||
            (index[0] == '0' && index[1]) || strspn(index, "0123456789") != strlen(index)) return -1;
        unsigned n = (unsigned)atoi(index);
        if (n > 255) return -1;
        if (n) {
            if (snprintf(selected, sizeof selected, "%s_p%u", name, n) >= sizeof selected) return -1;
            name = selected;
            program += n;
        }
        unsetenv("NXRS_HANDOFF_INDEX");
    }
    if (snprintf(lib, PATH_MAX, "%s/%s_code.dylib", dir, name) >= PATH_MAX) return -1;
    char path[PATH_MAX];
    if (snprintf(path, sizeof path, "%s/../Resources/%s_data", dir, name) >= sizeof path ||
        !realpath(path, data)) return -1;
    if (snprintf(path, sizeof path, "%s/../Resources/programs.json", dir) >= sizeof path ||
        access(path, R_OK)) return -1;
    const char *given = getenv("NXRS_DATA_DIR"), *home = getenv("HOME");
    if (given && *given) {
        if (strlcpy(root, given, sizeof root) >= sizeof root) return -1;
    } else if (!home || snprintf(root, sizeof root, "%s/Library/Application Support/nxrs", home) >= sizeof root) return -1;
    if (root[0] != '/') return -1;
    if (snprintf(path, sizeof path, "%s/games/%016llx", root, NXRS_PROGRAM & ~8191ULL) >= sizeof path) return -1;
    for (char *p = path + 1; ; p++) {
        if (*p && *p != '/') continue;
        char c = *p;
        *p = 0;
        if (mkdir(path, 0700) && errno != EEXIST) return -1;
        *p = c;
        if (!c) break;
    }
    if (lock_dir(path, "NXRS_HOME_FD", inherited)) return -1;
    if (snprintf(state, sizeof state, "%s/games/%016llx", root, program) >= sizeof state ||
        snprintf(mods, sizeof mods, "%s/mods", state) >= sizeof mods) return -1;
    if (getenv("NXRS_DEFAULT_MODS") || !getenv("NXRS_MODS")) {
        if (setenv("NXRS_MODS", mods, 1) || setenv("NXRS_DEFAULT_MODS", "1", 1)) return -1;
    }
    for (int i = 1; i < argc; i++) {
        if (argv[i][0] != '-') { argv[i] = data; break; }
    }
    unsetenv("NXOS_DATA");
    if (setenv("NXRS_NAME", name, 1)) return -1;
    return setenv("NXRS_DATA", data, 1);
}
#endif

typedef int (*nxrs_entry)(int argc, char **argv);

int main(int argc, char **argv) {
    char self[PATH_MAX], lib[PATH_MAX + 16], data[PATH_MAX + 16], exefs[PATH_MAX + 32];
    uint32_t size = sizeof self;
    if (_NSGetExecutablePath(self, &size) != 0) {
        fprintf(stderr, "cannot read the executable's path\n");
        return 1;
    }
    snprintf(lib, sizeof lib, "%s_code.dylib", self);
#ifdef NXRS_PROGRAM
    if (managed(self, data, lib, argc, argv)) {
        fprintf(stderr, "cannot open managed program (invalid layout or game/build in use): %s\n", self);
        return 1;
    }
    snprintf(exefs, sizeof exefs, "%s/exefs", data);
    setenv("NXRT_EXEFS", exefs, 1);
#else
    snprintf(data, sizeof data, "%s_data", self);
    snprintf(exefs, sizeof exefs, "%s_data/exefs", self);
    setenv("NXRS_DATA", data, 0);
    setenv("NXRT_EXEFS", exefs, 0);
#endif
    void *code = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
    if (!code) { fprintf(stderr, "cannot load the game code: %s (%s)\n", lib, dlerror()); return 1; }
    nxrs_entry entry = (nxrs_entry)dlsym(code, "nxrs_game_main");
    if (!entry) { fprintf(stderr, "the game code has no nxrs_game_main (rebuild the game): %s\n", dlerror()); return 1; }
    return entry(argc, argv);
}
"#;

/// Builds the loader into `exe` (the object is cached under its key in `obj_dir`).
/// Compiles one empty unit with the web flags before the parallel compile: emcc builds its system headers and
/// libraries into its cache on first use, and two dozen emcc processes doing that at once failed at random (W0).
pub fn warm_emcc(clang: &Clang, obj_dir: &Path) -> Result<()> {
    let c = obj_dir.join("warm.c");
    std::fs::write(&c, "#include <math.h>\n#include <string.h>\nint nxrs_warm(void) { return 0; }\n")?;
    let o = clang
        .command()
        .args(clang.gen_flags())
        .arg("-c")
        .arg(&c)
        .arg("-o")
        .arg(obj_dir.join("warm.o"))
        .output()
        .context("running emcc")?;
    let _ = std::fs::remove_file(&c);
    let _ = std::fs::remove_file(obj_dir.join("warm.o"));
    if !o.status.success() {
        bail!("emcc does not compile: {}", tail(&String::from_utf8_lossy(&o.stderr), 3000));
    }
    Ok(())
}

/// The web engine (`libnxos.a` built for wasm64 by `scripts/build/web.ps1`: the os layer with the runtime and
/// graphics): `NXRS_WEB_LIB`, else `web\libnxos.a` beside nxrs-build, else the development tree's
/// `target\wasm64-unknown-emscripten\release\libnxos.a`. None when there is none yet.
pub fn find_web_lib() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NXRS_WEB_LIB") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let here = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let beside = here.join("web").join("libnxos.a");
    if beside.is_file() {
        return Some(beside);
    }
    here.ancestors()
        .map(|d| d.join("target").join("wasm64-unknown-emscripten").join("release").join("libnxos.a"))
        .find(|p| p.is_file())
}

/// The development tree a web library found there belongs to (`<root>\target\wasm64-unknown-emscripten\release\
/// libnxos.a` with `<root>\scripts\build\web.ps1`); None for a shipped library or one `NXRS_WEB_LIB` names.
pub fn web_lib_dev_tree(lib: &Path) -> Option<PathBuf> {
    if std::env::var_os("NXRS_WEB_LIB").is_some() {
        return None;
    }
    let release = lib.parent()?;
    let triple = release.parent()?;
    let target = triple.parent()?;
    let named = |p: &Path, n: &str| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n));
    if !(named(release, "release") && named(triple, "wasm64-unknown-emscripten") && named(target, "target")) {
        return None;
    }
    let root = target.parent()?;
    root.join("scripts").join("build").join("web.ps1").is_file().then(|| root.to_path_buf())
}

/// Brings a development tree's web library up to date with its sources (`scripts/build/web.ps1 -Crates os`; cargo
/// decides what is stale, a current library costs a few seconds). WEB-W10-MK8D: nothing rebuilt the library when web
/// waves were merged, so the launcher linked one from before the I/O worker with the current page, and the game
/// died at its first read. Returns the seconds it took.
pub fn refresh_web_lib(root: &Path) -> Result<f64> {
    let t = Instant::now();
    let script = root.join("scripts").join("build").join("web.ps1");
    let mut last = String::new();
    for shell in ["pwsh", "powershell"] {
        let o = match Command::new(shell)
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .args(["-Crates", "os"])
            .current_dir(root)
            .output()
        {
            Ok(o) => o,
            Err(e) => {
                last = format!("{shell}: {e}");
                continue;
            }
        };
        if !o.status.success() {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            bail!(
                "the web engine library could not be brought up to date ({} -Crates os): {}",
                script.display(),
                tail(&text, 3000)
            );
        }
        return Ok(t.elapsed().as_secs_f64());
    }
    bail!("the web engine library could not be brought up to date: no PowerShell to run {} ({last})", script.display())
}

/// Refuses a web library built for another page interface than this nxrs-build's host files
/// (`translator::loader::layout::WEB_HOST_PROTOCOL`, which the library carries as bytes).
pub fn check_web_lib(lib: &Path) -> Result<()> {
    let bytes = std::fs::read(lib).with_context(|| format!("reading {}", lib.display()))?;
    match web_lib_protocol(&bytes) {
        Some(p) if p == translator::loader::layout::WEB_HOST_PROTOCOL => Ok(()),
        found => bail!(
            "the web engine library {} was built for another page ({}; this nxrs-build's page is {}): rebuild it \
             (scripts/build/web.ps1 -Crates os) or name the right one with NXRS_WEB_LIB",
            lib.display(),
            found.unwrap_or("no protocol mark: older than the I/O worker"),
            translator::loader::layout::WEB_HOST_PROTOCOL
        ),
    }
}

/// The protocol mark (`nxrs-web-host-protocol=<n>;`) a web library's bytes carry, if any.
fn web_lib_protocol(bytes: &[u8]) -> Option<&str> {
    const KEY: &[u8] = b"nxrs-web-host-protocol=";
    let at = bytes.windows(KEY.len()).position(|w| w == KEY)?;
    let end = bytes[at..].iter().take(64).position(|&b| b == b';')?;
    std::str::from_utf8(&bytes[at..at + end + 1]).ok()
}

/// The web build's `main`: the game's entry (modules.c) with the page's arguments, on a thread of its own
/// (`-sPROXY_TO_PTHREAD`), so it may block as the native one does.
const WEB_MAIN: &str = "// Written by nxrs: the web build's main.\n\
int nxrs_game_main(int argc, char **argv);\n\
int main(int argc, char **argv) { return nxrs_game_main(argc, argv); }\n";

/// The runtime's variables the generated code reads (wasm imports functions, never data). The runtime defines them
/// once it is linked into the web module (docs/35 W2); until then the web link compiles these definitions.
const WEB_RUNTIME_DATA: &str = "// Written by nxrs: the runtime's data the generated code reads, until the runtime joins the web module.\n\
#include <stdint.h>\n\
uint64_t rt_guest_off;\n\
uint32_t *rt_excl_mon;\n";

/// Links the web build's objects into `js` (and the `.wasm` beside it): one 64-bit, shared-memory module whose
/// export is `nxrs_game_main` (modules.c). With `runtime` (the runtime crates' static library) the module is
/// complete; without it the runtime's functions stay undefined and become imports of the module, and its data is
/// defined here (`WEB_RUNTIME_DATA`).
/// `split`: link for the hot/cold split (websplit.rs): function names kept and a symbol map written for wasm-split,
/// Emscripten's split-module loader with ours (`src/front/web/link/split.js`) in front.
pub fn link_web(
    clang: &Clang,
    objs: &[PathBuf],
    runtime: Option<&Path>,
    obj_dir: &Path,
    js: &Path,
    split: bool,
) -> Result<()> {
    // the generated tree's headers (cpu.h): <build>\gen\include beside <build>\obj
    let include = obj_dir.parent().unwrap_or(obj_dir).join("gen").join("include");
    let compile = |name: &str, text: &str, extra: &[&str]| -> Result<PathBuf> {
        let c = obj_dir.join(format!("{name}.c"));
        let o = obj_dir.join(format!("{name}.o"));
        std::fs::write(&c, text)?;
        let out = clang
            .command()
            .args(clang.gen_flags())
            .args(extra)
            .arg(format!("-I{}", include.display()))
            .arg("-c")
            .arg(&c)
            .arg("-o")
            .arg(&o)
            .output()?;
        if !out.status.success() {
            bail!("{name}.c: {}", tail(&String::from_utf8_lossy(&out.stderr), 2000));
        }
        Ok(o)
    };
    let mut all = objs.to_vec();
    all.push(compile("web_main", WEB_MAIN, &[])?);
    match runtime {
        Some(lib) => {
            all.push(compile("boundary", WEB_BOUNDARY, &["-sSUPPORT_LONGJMP=wasm", "-fwasm-exceptions"])?);
            all.push(lib.to_path_buf());
        }
        None => all.push(compile("runtime_data", WEB_RUNTIME_DATA, &[])?),
    }
    let rsp = obj_dir.join("link-web.rsp");
    std::fs::write(&rsp, response_file(&all))?;
    // the engine's calls into the page (shared blocks for the I/O worker, the audio ring, the input block)
    let js_lib = obj_dir.join("nxrs-lib.js");
    std::fs::write(&js_lib, WEB_JS_LIBRARY)?;
    // the GPU's (docs/35 W4)
    let gpu_lib = obj_dir.join("nxgfx.lib.js");
    std::fs::write(&gpu_lib, WEB_GPU_LIB)?;
    // NXRS_WEB_LINK_FLAGS: more emcc link flags (development: -sNODERAWFS=1 runs the module under Node on the real
    // data folder)
    let mut extra: Vec<String> = std::env::var("NXRS_WEB_LINK_FLAGS")
        .unwrap_or_default()
        .split_whitespace()
        .map(String::from)
        .collect();
    if split {
        let pre = obj_dir.join("split.js");
        std::fs::write(&pre, WEB_SPLIT_JS)?;
        extra.extend([
            "-sSPLIT_MODULE=1".to_string(),
            "--profiling-funcs".to_string(),
            "--emit-symbol-map".to_string(),
            format!("--pre-js={}", pre.display()),
        ]);
    }
    let o = clang
        .command()
        .args(["-O1"])
        .args(WEB_FLAGS)
        .args([
            "-sPROXY_TO_PTHREAD=1",
            "-sEXIT_RUNTIME=1",
            // the Rust code's unwinding and the runtime's setjmp/longjmp use wasm exception handling (not JS invoke_*)
            "-fwasm-exceptions",
            "-sSUPPORT_LONGJMP=wasm",
            "-sALLOW_MEMORY_GROWTH=1",
            "-sINITIAL_MEMORY=256MB",
            "-sMAXIMUM_MEMORY=16GB",
            "-sPTHREAD_POOL_SIZE=16",
        ])
        .arg(web_malloc(std::env::var("NXRS_WEB_MALLOC").ok().as_deref()))
        .args([
            // guest calls nest on the host stack: as deep as the native build's 8 MiB thread stacks
            "-sSTACK_SIZE=8MB",
            "-sDEFAULT_PTHREAD_STACK_SIZE=8MB",
            "-sERROR_ON_UNDEFINED_SYMBOLS=0",
            "-sWARN_ON_UNDEFINED_SYMBOLS=0",
            // the page (src/front/web/page/boot.js) puts the host files and the restored saves into the file system before
            // main, and the engine's variables (?env=) into its environment
            "-sEXPORTED_RUNTIME_METHODS=FS,ENV,addRunDependency,removeRunDependency",
        ])
        .arg(format!("--js-library={}", js_lib.display()))
        .arg(format!("--js-library={}", gpu_lib.display()))
        .args(&extra)
        .arg(format!("@{}", rsp.display()))
        .arg("-o")
        .arg(js)
        .current_dir(obj_dir)
        .output()
        .context("running emcc")?;
    if !o.status.success() {
        bail!("Linking failed:\n{}", tail(&String::from_utf8_lossy(&o.stderr), 4000));
    }
    Ok(())
}

pub fn link_exe(clang: &Clang, obj_dir: &Path, exe: &Path) -> Result<()> {
    link_program(clang, obj_dir, exe, None)
}

pub fn link_program(clang: &Clang, obj_dir: &Path, exe: &Path, program: Option<u64>) -> Result<()> {
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        let src = obj_dir.join("nxrs_loader.c");
        let managed;
        let stub = if let Some(id) = program {
            managed = format!("#define NXRS_PROGRAM 0x{id:016x}ULL\n{STUB_C_MACOS}");
            managed.as_str()
        } else if cfg!(target_os = "macos") {
            STUB_C_MACOS
        } else {
            STUB_C_LINUX
        };
        crate::write_if_changed(&src, stub.as_bytes())?;
        let unit = Unit {
            src,
            obj: obj_dir.join("nxrs_loader.o"),
            flags: vec!["-std=gnu11".into(), "-O2".into(), "-w".into()],
            headers: headers_key(clang, &[])?,
        };
        compile(clang, std::slice::from_ref(&unit), obj_dir, 1, &|_| {})?;
        let part = exe.with_file_name(format!(
            "{}.part",
            exe.file_name().unwrap().to_string_lossy()
        ));
        let mut args: Vec<String> = vec![
            "-o".into(),
            part.display().to_string(),
            unit.obj.display().to_string(),
        ];
        // Apple clang links the loader against libSystem (dlopen/dlsym included); the other Unix hosts link libdl
        if !cfg!(target_os = "macos") {
            args.push("-fuse-ld=lld".into());
            args.push("-ldl".into());
        }
        run_link(clang, &args, obj_dir)?;
        rename_retry(&part, exe).with_context(|| {
            format!("{} is in use. Close the game and try again.", exe.display())
        })?;
        return Ok(());
    }
    let src = obj_dir.join("nxrs_loader.c");
    crate::write_if_changed(&src, STUB_C.as_bytes())?;
    let unit = Unit {
        src,
        obj: obj_dir.join("nxrs_loader.o"),
        flags: STUB_FLAGS
            .iter()
            .filter(|f| !(clang.gnu && f.starts_with("-fms-runtime-lib")))
            .map(|s| s.to_string())
            .collect(),
        headers: headers_key(clang, &[])?,
    };
    compile(clang, std::slice::from_ref(&unit), obj_dir, 1, &|_| {})?;
    let part = exe.with_file_name(format!(
        "{}.part",
        exe.file_name().unwrap().to_string_lossy()
    ));
    let mut args: Vec<String> = vec![
        "-fuse-ld=lld".into(),
        "-o".into(),
        part.display().to_string(),
        unit.obj.display().to_string(),
        "-lkernel32".into(),
        "-luser32".into(),
    ];
    if clang.gnu {
        // a windowed program (mainCRTStartup calls main), the engine's start-up on a 16 MB main stack
        args.extend([
            "-mwindows".into(),
            "-static-libgcc".into(),
            "--rtlib=compiler-rt".into(),
            "-Wl,--stack,0x1000000".into(),
        ]);
    } else {
        args.extend([
            "-fms-runtime-lib=dll".into(),
            // a windowed program: no console opens beside the game (the front end writes <name>.log)
            "-Wl,/SUBSYSTEM:WINDOWS".into(),
            "-Wl,/ENTRY:mainCRTStartup".into(),
            // the engine's start-up runs on the process's main thread
            "-Wl,/STACK:0x1000000".into(),
        ]);
    }
    run_link(clang, &args, obj_dir)?;
    rename_retry(&part, exe)
        .with_context(|| format!("{} is in use. Close the game and try again.", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_web_build_links_mimalloc_unless_told_otherwise() {
        assert_eq!(web_malloc(None), "-sMALLOC=mimalloc");
        assert_eq!(web_malloc(Some("")), "-sMALLOC=mimalloc");
        assert_eq!(web_malloc(Some("dlmalloc")), "-sMALLOC=dlmalloc");
        assert_eq!(web_malloc(Some("x -o y")), "-sMALLOC=mimalloc", "not a setting value: the default");
    }

    #[test]
    fn emscripten_cache_is_the_worktrees_own() {
        let wt = Path::new("D:/Projects/wt");
        let exe = wt.join("target").join("release").join("nxrs-build.exe");
        assert_eq!(em_cache_for(&exe), Some(wt.join("target").join("emcache")));
        // a release keeps emsdk's own (no target folder above it)
        let release = Path::new("C:/nxrs").join("nxrs-engine").join("nxrs-build.exe");
        assert_eq!(em_cache_for(&release), None);
    }

    /// WEB-W10-MK8D: a library without this nxrs-build's page protocol (one from before the I/O worker, or another
    /// number) is refused; the current one passes.
    #[test]
    fn web_library_protocol_is_checked() {
        let cur = translator::loader::layout::WEB_HOST_PROTOCOL;
        let mut lib = b"!<arch>\n....unknown title....".to_vec();
        assert_eq!(web_lib_protocol(&lib), None);
        let d = std::env::temp_dir().join(format!("nxrs-weblib-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("libnxos.a");
        std::fs::write(&p, &lib).unwrap();
        assert!(check_web_lib(&p).unwrap_err().to_string().contains("older than the I/O worker"));
        std::fs::write(&p, b"..nxrs-web-host-protocol=1;..").unwrap();
        assert!(check_web_lib(&p).unwrap_err().to_string().contains("protocol=1;"));
        lib.extend_from_slice(cur.as_bytes());
        lib.extend_from_slice(b"\0tail");
        assert_eq!(web_lib_protocol(&lib), Some(cur));
        std::fs::write(&p, &lib).unwrap();
        assert!(check_web_lib(&p).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Only a development tree's target library is refreshed (by its own web.ps1), never a shipped one.
    #[test]
    fn web_library_dev_tree() {
        let d = std::env::temp_dir().join(format!("nxrs-webtree-{}", std::process::id()));
        let lib = d.join("target").join("wasm64-unknown-emscripten").join("release").join("libnxos.a");
        assert_eq!(web_lib_dev_tree(&lib), None);
        std::fs::create_dir_all(d.join("scripts").join("build")).unwrap();
        std::fs::write(d.join("scripts").join("build").join("web.ps1"), "").unwrap();
        if std::env::var_os("NXRS_WEB_LIB").is_none() {
            assert_eq!(web_lib_dev_tree(&lib), Some(d.clone()));
        }
        assert_eq!(web_lib_dev_tree(&d.join("nxrs-engine").join("web").join("libnxos.a")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn fake_clang() -> Clang {
        Clang {
            path: "clang".into(),
            version: "clang version 0".into(),
            id: "clang version 0\ntarget x".into(),
            gnu: false,
            web: None,
            ios: None,
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ios_a64_objects_use_the_selected_sdk_and_triple() {
        let mut clang = fake_clang();
        assert!(!clang.gen_flags().iter().any(|s| s == "-isysroot"));
        for t in [crate::ios::Target::Device, crate::ios::Target::Sim] {
            clang.ios = Some((t, PathBuf::from("SDK with spaces")));
            assert_eq!(clang.target(), t.triple());
            assert!(clang.gen_flags().windows(2).any(|w| w == ["-isysroot", "SDK with spaces"]));
        }
    }

    #[test]
    fn web_game_code_is_optimized_at_web_gen_opt_and_native_keeps_o1() {
        let mut c = fake_clang();
        assert!(c.gen_flags().iter().any(|f| f == "-O1"));
        c.web = Some(Emsdk { root: "e".into(), emcc_py: "e/emcc.py".into(), config: "e/.emscripten".into() });
        let f = c.gen_flags();
        assert!(f.iter().any(|f| f == WEB_GEN_OPT), "{f:?}");
        assert!(!f.iter().any(|f| f == "-O1"), "{f:?}");
        assert!(f.iter().any(|f| f == "-sMEMORY64=1"), "{f:?}");
        // WEB-W8b: the FP helpers' fused multiply-add needs relaxed SIMD on the web, never natively
        assert!(f.iter().any(|f| f == "-mrelaxed-simd"), "{f:?}");
        c.web = None;
        assert!(!c.gen_flags().iter().any(|f| f.contains("relaxed")));
    }

    #[test]
    fn object_key_follows_source_flags_and_headers_but_not_the_build_folder() {
        let d = std::env::temp_dir().join(format!("nxrs-cc-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        for sub in ["a", "b"] {
            std::fs::write(d.join(sub).join("x.c"), "int x;").unwrap();
            std::fs::write(d.join(sub).join("cpu.h"), "// h").unwrap();
        }
        let c = fake_clang();
        let unit = |sub: &str, flag: &str| Unit {
            src: d.join(sub).join("x.c"),
            obj: d.join(sub).join("x.o"),
            flags: vec![
                format!("-I{}", d.join(sub).join("include").display()),
                flag.into(),
            ],
            headers: headers_key(&c, &[d.join(sub).join("cpu.h")]).unwrap(),
        };
        let ka = object_key(&unit("a", "-O1"), &d.join("a")).unwrap();
        let kb = object_key(&unit("b", "-O1"), &d.join("b")).unwrap();
        assert_eq!(ka, kb, "the same C in another build folder keeps its key");
        assert_ne!(
            ka,
            object_key(&unit("a", "-O2"), &d.join("a")).unwrap(),
            "flags are in the key"
        );
        std::fs::write(d.join("a").join("cpu.h"), "// changed").unwrap();
        assert_ne!(
            ka,
            object_key(&unit("a", "-O1"), &d.join("a")).unwrap(),
            "headers are in the key"
        );
        std::fs::write(d.join("b").join("x.c"), "int y;").unwrap();
        assert_ne!(
            kb,
            object_key(&unit("b", "-O1"), &d.join("b")).unwrap(),
            "the C is in the key"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn toolchain_id_leaves_out_where_the_toolchain_is_unpacked() {
        let at = |dir: &str| {
            format!(
                "clang version 23.1.5 (https://github.com/llvm/llvm-project.git 392dfff)\nTarget: x86_64-w64-windows-gnu\n\
                 Thread model: posix\nInstalledDir: {dir}/bin\nConfiguration file: {dir}/bin/x86_64-w64-windows-gnu.cfg\n"
            )
        };
        let a = toolchain_id(&at("C:/a/nxrs/toolchain/llvm-mingw"));
        assert_eq!(a, toolchain_id(&at("D:/elsewhere/llvm-mingw")));
        assert!(a.contains("clang version 23.1.5") && a.contains("x86_64-w64-windows-gnu"));
        assert!(!a.contains("toolchain"));
    }

    #[test]
    fn crash_detection() {
        assert!(crashed(Some(0xC0000005u32 as i32), ""));
        assert!(crashed(Some(1), "PLEASE submit a bug report to ..."));
        assert!(!crashed(Some(1), "x.c:1:1: error: unknown type name"));
    }

    #[test]
    fn response_file_quotes_with_forward_slashes() {
        assert_eq!(
            response_file(&[PathBuf::from(r"C:\a b\c.o")]),
            "\"C:/a b/c.o\"\n"
        );
    }

    /// The names a PE image exports (its export directory).
    #[cfg(windows)]
    fn pe_exports(d: &[u8]) -> Vec<String> {
        let u16_at = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as usize;
        let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3c);
        let (nsec, optsz, opt) = (u16_at(pe + 6), u16_at(pe + 20), pe + 24);
        let exp_rva = u32_at(opt + 112);
        let off = |rva: usize| {
            (0..nsec).find_map(|i| {
                let s = opt + optsz + 40 * i;
                let (vs, va, rs, rp) = (
                    u32_at(s + 8),
                    u32_at(s + 12),
                    u32_at(s + 16),
                    u32_at(s + 20),
                );
                (va <= rva && rva < va + vs.max(rs)).then(|| rva - va + rp)
            })
        };
        let Some(e) = (exp_rva != 0).then(|| off(exp_rva)).flatten() else {
            return vec![];
        };
        let (n, names) = (u32_at(e + 24), off(u32_at(e + 32)).unwrap());
        (0..n)
            .map(|i| {
                let o = off(u32_at(names + 4 * i)).unwrap();
                String::from_utf8_lossy(&d[o..o + d[o..].iter().position(|&c| c == 0).unwrap()])
                    .into_owned()
            })
            .collect()
    }

    /// The game's executable exports NvOptimusEnablement and AmdPowerXpressRequestHighPerformance, so a
    /// hybrid laptop runs it on the discrete GPU. Built with the clang a build would use (skipped without one).
    #[cfg(windows)]
    #[test]
    fn loader_exports_the_gpu_hints() {
        assert!(STUB_C.contains("__declspec(dllexport) DWORD NvOptimusEnablement = 1;"));
        assert!(
            STUB_C.contains("__declspec(dllexport) int AmdPowerXpressRequestHighPerformance = 1;")
        );
        let Ok(clang) = find_clang(None) else {
            eprintln!("no clang: the link is not checked");
            return;
        };
        let d = std::env::temp_dir().join(format!("nxrs-loader-exports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("game.exe");
        link_exe(&clang, &d, &exe).unwrap();
        let names = pe_exports(&std::fs::read(&exe).unwrap());
        let _ = std::fs::remove_dir_all(&d);
        assert!(
            names.iter().any(|n| n == "NvOptimusEnablement")
                && names
                    .iter()
                    .any(|n| n == "AmdPowerXpressRequestHighPerformance"),
            "{names:?}"
        );
    }
}
