//! `nxrs-build relink`: a built game's code DLL linked again with the engine libraries beside nxrs-build, and its
//! loader refreshed, from the chunk objects the last full build kept. Nothing is opened, translated or compiled
//! (the loader's one small unit aside, which is cached too), so a change to the host (runtime, os, graphics,
//! front end) reaches a game in the time of one link, with its source package offline.
//!
//! What makes that safe is the link record a full build writes into its build folder once its link succeeded
//! (`<name>_build\nxrs.link.json`): the objects in link order, the target they were compiled for, which engine
//! library they link ([`Host`]), and the key of the headers the generated code was compiled against (its ABI with
//! that engine). A full build removes the record before it compiles, so a build that stopped half way leaves none.
//! `relink` refuses by name when the record is missing, when an object is, or when the target or the headers
//! differ: then only a full build is right.
//!
//! A 32-bit title's code is in module libraries of its own (`code32\`, listed in `a32.tsv`) that hold no engine:
//! only the entry file is linked with the engine, so a relink leaves those libraries as they are.

use crate::cc::{self, Clang, Engine};
use crate::out::Out;
use crate::pipeline::Built;
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The record's file name inside a build folder.
pub const RECORD: &str = "nxrs.link.json";
const FORMAT: u64 = 1;
const FULL: &str = "Build the game in full once (Build, or nxrs-build build <source>)";

/// The engine a build's code is linked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// The whole engine (`nxfront.lib`, `nxfront_main`).
    Front,
    /// The runtime alone (`nxrt.lib`).
    Runtime,
    /// A 32-bit (AArch32) title: the whole engine, entered at `nxfront32_main`.
    Front32,
    /// A 3DS title: the 3DS engine (`nxfront3ds.lib`).
    Front3ds,
}

impl Host {
    const ALL: [Host; 4] = [Host::Front, Host::Runtime, Host::Front32, Host::Front3ds];

    /// Its name in the record's "engine".
    fn word(self) -> &'static str {
        match self {
            Host::Front => "nxfront",
            Host::Runtime => "nxrt",
            Host::Front32 => "nxfront32",
            Host::Front3ds => "nxfront3ds",
        }
    }

    /// The folder of a build folder its link's objects are in.
    pub fn obj_dir(self, build_dir: &Path) -> PathBuf {
        match self {
            Host::Front32 => build_dir.join("obj32").join("_entry"),
            _ => build_dir.join("obj"),
        }
    }

    fn engine(self, gnu: bool) -> Result<Engine> {
        match self {
            Host::Front | Host::Front32 => cc::find_engine(true, gnu),
            Host::Runtime => cc::find_engine(false, gnu),
            Host::Front3ds => cc::find_engine3ds(gnu),
        }
    }

    fn entry(self, engine: &Engine) -> &'static str {
        match self {
            Host::Front32 => "nxfront32_main",
            Host::Front3ds => "nxfront3ds_main",
            _ => engine.entry(),
        }
    }

    /// The headers its generated code is compiled against, as this nxrs-build writes them.
    fn headers(self) -> Vec<(&'static str, &'static str)> {
        let recomp = ("recomp.h", translator3ds::abi::HEADER);
        match self {
            Host::Front | Host::Runtime => translator::aot::runtime_headers::HEADERS
                .iter()
                .map(|(n, t)| (*n, *t))
                .chain([("nxrt.h", crate::pipeline::NXRT_H)])
                .collect(),
            Host::Front3ds => vec![recomp],
            Host::Front32 => vec![recomp, ("switch32.h", translator3ds::abi::SWITCH32_HEADER)],
        }
    }

    /// The generated code's ABI with the engine: a change to any of its headers means the kept code no longer
    /// matches the engine libraries.
    pub fn abi_key(self) -> String {
        let mut h = Sha256::new();
        for (name, text) in self.headers() {
            // nxrt.h goes in without its name, as in the first records (they stay valid)
            if name != "nxrt.h" {
                h.update(name.as_bytes());
                h.update(b"\0");
            }
            h.update(text.as_bytes());
            if name != "nxrt.h" {
                h.update(b"\0");
            }
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// What the last successful full build linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRecord {
    pub name: String,
    /// The target the objects were compiled for (`Clang::target`).
    pub target: String,
    /// The compiler that made them ("clang version 21.1.8"); said when another one links, never a refusal.
    pub compiler: String,
    pub host: Host,
    /// [`Host::abi_key`] when the code was compiled.
    pub abi: String,
    /// The objects' file names in [`Host::obj_dir`], in link order.
    pub objects: Vec<String>,
    /// `NXRS_LINK_LIBS` of the full build (extra libraries on its link line).
    pub link_libs: String,
}

impl LinkRecord {
    pub fn of(name: &str, clang: &Clang, host: Host, objs: &[PathBuf]) -> LinkRecord {
        LinkRecord {
            name: name.to_string(),
            target: clang.target().to_string(),
            compiler: clang.version.clone(),
            host,
            abi: host.abi_key(),
            objects: objs
                .iter()
                .filter_map(|o| o.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .collect(),
            link_libs: std::env::var("NXRS_LINK_LIBS").unwrap_or_default(),
        }
    }

    pub fn to_json(&self) -> String {
        let v = serde_json::json!({
            "format": FORMAT,
            "name": self.name,
            "target": self.target,
            "compiler": self.compiler,
            "engine": self.host.word(),
            "abi": self.abi,
            "linkLibs": self.link_libs,
            "objects": self.objects,
        });
        serde_json::to_string_pretty(&v).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<LinkRecord> {
        let v: serde_json::Value = serde_json::from_str(text)?;
        let format = v["format"].as_u64().unwrap_or(0);
        if format != FORMAT {
            bail!("its format is {format}, this nxrs-build reads {FORMAT}");
        }
        let s = |k: &str| -> Result<String> {
            v[k].as_str().map(String::from).ok_or_else(|| anyhow!("it has no \"{k}\""))
        };
        let word = s("engine")?;
        let Some(host) = Host::ALL.into_iter().find(|h| h.word() == word) else {
            bail!("its engine is \"{word}\"");
        };
        let objects: Vec<String> = v["objects"]
            .as_array()
            .ok_or_else(|| anyhow!("it has no \"objects\""))?
            .iter()
            .filter_map(|o| o.as_str().map(String::from))
            .collect();
        Ok(LinkRecord {
            name: s("name")?,
            target: s("target")?,
            compiler: s("compiler")?,
            host,
            abi: s("abi")?,
            objects,
            link_libs: s("linkLibs")?,
        })
    }

    /// Written once the full build's link succeeded (always written: its time says which build folder is current).
    pub fn write(&self, build_dir: &Path) -> Result<()> {
        let p = build_dir.join(RECORD);
        std::fs::write(&p, self.to_json()).with_context(|| format!("writing {}", p.display()))
    }

    /// The refusals a record alone decides, then the objects in link order.
    pub fn objects_for(&self, target: &str, abi: &str, obj_dir: &Path) -> Result<Vec<PathBuf>> {
        if self.target != target {
            bail!(
                "Cannot relink {}: its objects were compiled for {}, and this nxrs-build links for {target}. {FULL}.",
                self.name,
                self.target
            );
        }
        if self.abi != abi {
            bail!(
                "Cannot relink {}: the engine's generated-code headers ({}) changed since it was built, so its kept objects no longer match the engine. {FULL}.",
                self.name,
                self.host.headers().iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
            );
        }
        if self.objects.is_empty() {
            bail!("Cannot relink {}: its link record lists no objects. {FULL}.", self.name);
        }
        let objs: Vec<PathBuf> = self.objects.iter().map(|o| obj_dir.join(o)).collect();
        let missing: Vec<&PathBuf> = objs.iter().filter(|o| !o.is_file()).collect();
        if let Some(first) = missing.first() {
            bail!(
                "Cannot relink {}: {} of its {} objects are missing (first: {}). {FULL}.",
                self.name,
                missing.len(),
                objs.len(),
                first.display()
            );
        }
        Ok(objs)
    }
}

/// A 32-bit build's module libraries (`a32.tsv`: name, address, library), which a relink keeps: all must be there.
fn check_modules(name: &str, data: &Path) -> Result<()> {
    let table = data.join("a32.tsv");
    let text = std::fs::read_to_string(&table)
        .map_err(|e| anyhow!("Cannot relink {name}: {} cannot be read ({e}). {FULL}.", table.display()))?;
    let libs: Vec<&str> = text.lines().filter_map(|l| l.split('\t').nth(2)).collect();
    if libs.is_empty() {
        bail!("Cannot relink {name}: {} lists no modules. {FULL}.", table.display());
    }
    if let Some(gone) = libs.iter().find(|l| !data.join(l).is_file()) {
        bail!("Cannot relink {name}: its module library {} is missing. {FULL}.", data.join(gone).display());
    }
    Ok(())
}

/// A full build is starting in `build_dir`: its record goes, so a build that stops half way cannot be relinked.
pub fn forget(build_dir: &Path) {
    let _ = std::fs::remove_file(build_dir.join(RECORD));
}

/// The build folder to relink: the one of `<name>_build`, `<name>_build_v<N>`, `<name>_build_base` whose record is
/// newest (the last full build's; a game built with and without an update keeps a folder for each).
pub fn find_record(outdir: &Path, name: &str) -> Result<(PathBuf, LinkRecord)> {
    let base = format!("{name}_build");
    if !outdir.join(format!("{name}_data")).is_dir() {
        bail!("Cannot relink {name}: {} holds no build of it ({name}_data is missing)", outdir.display());
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(outdir)
        .with_context(|| format!("{}", outdir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            n == base || n == format!("{base}_base") || n.strip_prefix(&format!("{base}_v")).is_some_and(|v| v.parse::<u32>().is_ok())
        })
        .collect();
    dirs.sort();
    let newest = dirs
        .iter()
        .filter_map(|d| Some((std::fs::metadata(d.join(RECORD)).ok()?.modified().ok()?, d)))
        .max_by_key(|(t, _)| *t);
    let Some((_, dir)) = newest else {
        if dirs.is_empty() {
            bail!("Cannot relink {name}: {} has no {base} folder (its objects were not kept). {FULL}.", outdir.display());
        }
        bail!(
            "Cannot relink {name}: {} has no link record ({RECORD}); it was built before relink existed, or its last build did not finish. {FULL}; after that, relink works.",
            dirs[0].display()
        );
    };
    let p = dir.join(RECORD);
    let text = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    let rec = LinkRecord::from_json(&text)
        .map_err(|e| anyhow!("Cannot relink {name}: {} cannot be used ({e}). {FULL}.", p.display()))?;
    Ok((dir.clone(), rec))
}

/// The other programs of a multi-program application built beside `name` (`<name>_p<N>`, each with its own code).
pub fn other_programs(outdir: &Path, name: &str) -> Vec<String> {
    let prefix = format!("{name}_p");
    let mut v: Vec<(u32, String)> = std::fs::read_dir(outdir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let i: u32 = n.strip_prefix(&prefix)?.strip_suffix("_data")?.parse().ok()?;
            Some((i, format!("{prefix}{i}")))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

pub struct RelinkArgs {
    pub outdir: PathBuf,
    pub name: String,
    pub cc: Option<String>,
}

/// Links `<outdir>\<name>_code.dll` from the kept objects and the current engine library, and the loader.
pub fn relink(a: &RelinkArgs, out: &Out) -> Result<Built> {
    let t_all = Instant::now();
    if cfg!(target_os = "linux") {
        bail!("Cannot relink {}: relink is built for Windows builds so far. {FULL}.", a.name);
    }
    let outdir = std::path::absolute(&a.outdir)?;
    let name = &a.name;
    let (build_dir, rec) = find_record(&outdir, name)?;
    let with = |suffix: &str| outdir.join(format!("{name}{suffix}"));
    let (exe, dll, data) = (with(".exe"), with("_code.dll"), with("_data"));
    let clang = cc::find_clang(a.cc.as_deref())?;
    let obj = rec.host.obj_dir(&build_dir);
    let objs = rec.objects_for(clang.target(), &rec.host.abi_key(), &obj)?;
    if rec.host == Host::Front32 {
        check_modules(name, &data)?;
    }
    crate::pipeline::check_writable(&[&exe, &dll])?;
    // the full build's extra libraries, not this run's
    if std::env::var("NXRS_LINK_LIBS").unwrap_or_default() != rec.link_libs {
        out.say(&format!("  NXRS_LINK_LIBS as the full build had it: \"{}\"", rec.link_libs));
        std::env::set_var("NXRS_LINK_LIBS", &rec.link_libs);
    }
    let engine = rec.host.engine(clang.gnu)?;
    out.say(&format!(
        "Relinking {name}: {} kept objects from {} (nothing is translated or compiled)",
        objs.len(),
        build_dir.display()
    ));
    if clang.version != rec.compiler {
        out.say(&format!("  the objects were compiled by {}; {} links them", rec.compiler, clang.version));
    }
    out.say(&format!("Linking {} ...", dll.file_name().unwrap_or_default().to_string_lossy()));
    out.progress("link", 0, 1);
    out.say(&format!(
        "  with {} ({})",
        engine.lib.file_name().unwrap_or_default().to_string_lossy(),
        rec.host.entry(&engine)
    ));
    let t = Instant::now();
    cc::link_dll(&clang, &objs, &engine, &obj, &dll)?;
    cc::link_exe(&clang, &obj, &exe)?;
    out.progress("link", 1, 1);
    Ok(Built {
        exe,
        data,
        timings: vec![("link", t.elapsed().as_secs_f64()), ("total", t_all.elapsed().as_secs_f64())],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nxrs-relink-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Kart_data")).unwrap();
        d
    }

    fn record() -> LinkRecord {
        LinkRecord {
            name: "Kart".into(),
            target: cc::TARGET.into(),
            compiler: "clang version 21.1.8".into(),
            host: Host::Front,
            abi: Host::Front.abi_key(),
            objects: vec!["main_0000.o".into(), "main_0001.o".into(), "modules.o".into()],
            link_libs: String::new(),
        }
    }

    fn refusal<T>(r: Result<T>) -> String {
        match r {
            Ok(_) => panic!("not refused"),
            Err(e) => format!("{e:#}"),
        }
    }

    #[test]
    fn a_build_from_before_relink_is_refused_by_name() {
        let d = folder("old");
        let e = refusal(find_record(&d, "Kart"));
        assert!(e.contains("Kart") && e.contains("no Kart_build folder"), "{e}");
        std::fs::create_dir_all(d.join("Kart_build").join("obj")).unwrap();
        let e = refusal(find_record(&d, "Kart"));
        assert!(e.contains("no link record") && e.contains("Build the game in full once"), "{e}");
        // a full build that started and did not finish has forgotten its record
        record().write(&d.join("Kart_build")).unwrap();
        forget(&d.join("Kart_build"));
        assert!(refusal(find_record(&d, "Kart")).contains("no link record"));
        let e = refusal(find_record(&d, "Other"));
        assert!(e.contains("holds no build of it"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn each_host_keeps_its_own_objects_and_checks_its_own_headers() {
        let d = folder("kinds");
        let build = d.join("Kart_build");
        std::fs::create_dir_all(&build).unwrap();
        for host in Host::ALL {
            let rec = LinkRecord { host, abi: host.abi_key(), ..record() };
            rec.write(&build).unwrap();
            assert_eq!(find_record(&d, "Kart").unwrap().1, rec);
        }
        // a 3DS or 32-bit record is never right for another kind's code
        let keys = [Host::Front, Host::Front32, Host::Front3ds].map(Host::abi_key);
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
        assert_eq!(Host::Front3ds.obj_dir(&build), build.join("obj"));
        assert_eq!(Host::Front32.obj_dir(&build), build.join("obj32").join("_entry"));
        let rec = LinkRecord { host: Host::Front32, ..record() };
        let e = refusal(rec.objects_for(cc::TARGET, "another", &build));
        assert!(e.contains("(recomp.h, switch32.h) changed"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_32_bit_build_without_one_of_its_module_libraries_is_refused() {
        let d = folder("modules");
        let data = d.join("Kart_data");
        assert!(refusal(check_modules("Kart", &data)).contains("a32.tsv cannot be read"));
        std::fs::create_dir_all(data.join("code32")).unwrap();
        std::fs::write(data.join("code32").join("rtld.dll"), b"d").unwrap();
        let table = format!("rtld\t0x200000\t{0}rtld.dll\nmain\t0x204000\t{0}main.dll\n", "code32/");
        std::fs::write(data.join("a32.tsv"), table).unwrap();
        assert!(refusal(check_modules("Kart", &data)).contains("main.dll is missing"));
        std::fs::write(data.join("code32").join("main.dll"), b"d").unwrap();
        check_modules("Kart", &data).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_objects_a_changed_abi_and_another_target_are_refused() {
        let d = folder("objs");
        let obj = d.join("Kart_build").join("obj");
        std::fs::create_dir_all(&obj).unwrap();
        let rec = record();
        for o in &rec.objects[..2] {
            std::fs::write(obj.join(o), b"o").unwrap();
        }
        let key = rec.host.abi_key();
        let e = refusal(rec.objects_for(cc::TARGET, &key, &obj));
        assert!(e.contains("1 of its 3 objects are missing") && e.contains("modules.o"), "{e}");
        std::fs::write(obj.join("modules.o"), b"o").unwrap();
        let objs = rec.objects_for(cc::TARGET, &key, &obj).unwrap();
        assert_eq!(objs, [obj.join("main_0000.o"), obj.join("main_0001.o"), obj.join("modules.o")]);
        let e = refusal(rec.objects_for(cc::TARGET, "another", &obj));
        assert!(e.contains("generated-code headers") && e.contains("Build the game in full once"), "{e}");
        let e = refusal(rec.objects_for(cc::TARGET_GNU, &key, &obj));
        assert!(e.contains(cc::TARGET) && e.contains(cc::TARGET_GNU), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_record_of_another_format_or_without_its_fields_is_refused() {
        assert!(refusal(LinkRecord::from_json(r#"{"format": 2}"#)).contains("format is 2"));
        assert!(refusal(LinkRecord::from_json(r#"{"format": 1, "name": "Kart"}"#)).contains("engine"));
        let d = folder("bad");
        std::fs::create_dir_all(d.join("Kart_build")).unwrap();
        std::fs::write(d.join("Kart_build").join(RECORD), "{").unwrap();
        assert!(refusal(find_record(&d, "Kart")).contains("cannot be used"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
