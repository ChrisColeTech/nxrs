//! `nxrs-build relink`: a built game's code DLL linked again with the engine libraries beside nxrs-build, and its
//! loader refreshed, from the chunk objects the last full build kept. Nothing is opened, translated or compiled
//! (the loader's one small unit aside, which is cached too), so a change to the host (runtime, os, graphics,
//! front end) reaches a game in the time of one link, with its source package offline.
//!
//! What makes that safe is the link record a full build writes into its build folder once its link succeeded
//! (`<name>_build\nxrs.link.json`): the objects in link order, the target they were compiled for, which engine
//! library they link, and the key of the headers the generated code was compiled against (`cpu.h`, `simd.h`,
//! `simd_fp.h`, `nxrt.h`: the generated code's ABI with the runtime). A full build removes the record before it
//! compiles, so a build that stopped half way leaves none. `relink` refuses by name when the record is missing,
//! when an object is, or when the target or the headers differ: then only a full build is right.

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

/// What the last successful full build linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRecord {
    pub name: String,
    /// The target the objects were compiled for (`Clang::target`).
    pub target: String,
    /// The compiler that made them ("clang version 21.1.8"); said when another one links, never a refusal.
    pub compiler: String,
    /// The whole engine (`nxfront.lib`, `nxfront_main`) or the runtime alone (`nxrt.lib`).
    pub front: bool,
    /// [`abi_key`] when the objects were compiled.
    pub abi: String,
    /// The objects' file names in `obj\`, in link order.
    pub objects: Vec<String>,
    /// `NXRS_LINK_LIBS` of the full build (extra libraries on its link line).
    pub link_libs: String,
}

/// The generated code's ABI with the runtime: the headers every chunk and modules.c were compiled against, as this
/// nxrs-build writes them. A change to any of them means the kept objects no longer match the engine libraries.
pub fn abi_key() -> String {
    let mut h = Sha256::new();
    for (name, text) in translator::aot::runtime_headers::HEADERS {
        h.update(name.as_bytes());
        h.update(b"\0");
        h.update(text.as_bytes());
        h.update(b"\0");
    }
    h.update(crate::pipeline::NXRT_H.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl LinkRecord {
    pub fn of(name: &str, clang: &Clang, engine: &Engine, objs: &[PathBuf]) -> LinkRecord {
        LinkRecord {
            name: name.to_string(),
            target: clang.target().to_string(),
            compiler: clang.version.clone(),
            front: engine.front,
            abi: abi_key(),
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
            "engine": if self.front { "nxfront" } else { "nxrt" },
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
        let front = match s("engine")?.as_str() {
            "nxfront" => true,
            "nxrt" => false,
            other => bail!("its engine is \"{other}\""),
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
            front,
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
                "Cannot relink {}: the engine's generated-code headers (cpu.h, simd.h, simd_fp.h, nxrt.h) changed since it was built, so its kept objects no longer match the engine. {FULL}.",
                self.name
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
        // builds relink does not cover are named, not left to the generic sentence
        if outdir.join(format!("{name}_data")).join("control.smdh").is_file() {
            bail!("Cannot relink {name}: it is a 3DS build, which relink does not cover yet. An engine change reaches it by a full build.");
        }
        if dirs.iter().any(|d| d.join("gen32").is_dir()) {
            bail!("Cannot relink {name}: it is a 32-bit (AArch32) build, which relink does not cover yet. An engine change reaches it by a full build.");
        }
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
    let obj = build_dir.join("obj");
    let objs = rec.objects_for(clang.target(), &abi_key(), &obj)?;
    crate::pipeline::check_writable(&[&exe, &dll])?;
    // the full build's extra libraries, not this run's
    if std::env::var("NXRS_LINK_LIBS").unwrap_or_default() != rec.link_libs {
        out.say(&format!("  NXRS_LINK_LIBS as the full build had it: \"{}\"", rec.link_libs));
        std::env::set_var("NXRS_LINK_LIBS", &rec.link_libs);
    }
    let engine = cc::find_engine(rec.front, clang.gnu)?;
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
        engine.entry()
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
            front: true,
            abi: abi_key(),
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
    fn three_ds_and_32_bit_builds_are_refused_by_name() {
        let d = folder("kinds");
        std::fs::create_dir_all(d.join("Kart_build").join("gen32")).unwrap();
        assert!(refusal(find_record(&d, "Kart")).contains("32-bit (AArch32) build"));
        std::fs::write(d.join("Kart_data").join("control.smdh"), b"SMDH").unwrap();
        assert!(refusal(find_record(&d, "Kart")).contains("3DS build"));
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
        let e = refusal(rec.objects_for(cc::TARGET, &abi_key(), &obj));
        assert!(e.contains("1 of its 3 objects are missing") && e.contains("modules.o"), "{e}");
        std::fs::write(obj.join("modules.o"), b"o").unwrap();
        let objs = rec.objects_for(cc::TARGET, &abi_key(), &obj).unwrap();
        assert_eq!(objs, [obj.join("main_0000.o"), obj.join("main_0001.o"), obj.join("modules.o")]);
        let e = refusal(rec.objects_for(cc::TARGET, "another", &obj));
        assert!(e.contains("generated-code headers") && e.contains("Build the game in full once"), "{e}");
        let e = refusal(rec.objects_for(cc::TARGET_GNU, &abi_key(), &obj));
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
