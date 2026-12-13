//! Import mutable files from legacy Apple programs. Never rename anything out of the
//! playable generation. A collision is either identical or requires explicit recovery.
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use translator::package::apple::Paths;
use unicode_normalization::UnicodeNormalization;

fn folded(name: &str) -> String {
    name.nfd().flat_map(char::to_uppercase).flat_map(char::to_lowercase).nfd().collect()
}

/// Reject collisions at *every* path level, including differently cased parent
/// directories that would coalesce silently on the default Mac filesystem.
pub fn check_names<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut seen = BTreeMap::new();
    for path in paths {
        let mut prefix = String::new();
        for part in path.split('/') {
            ensure!(!matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\0']),
                    "unsafe path {path:?}");
            prefix.push('/');
            prefix.push_str(part);
            if let Some(old) = seen.insert(folded(&prefix), prefix.clone()) {
                ensure!(old == prefix, "colliding Apple paths {old:?} and {prefix:?}");
            }
        }
    }
    Ok(())
}

fn entries(dir: &Path) -> Result<Vec<String>> {
    let mut names = fs::read_dir(dir)?.map(|e| {
        e?.file_name().into_string().map_err(|_| anyhow::anyhow!("non-UTF8 state in {}", dir.display()))
    }).collect::<Result<Vec<_>>>()?;
    check_names(names.iter().map(String::as_str))?;
    names.sort();
    Ok(names)
}

fn kind(path: &Path) -> Result<Option<bool>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() || m.is_dir() => Ok(Some(m.is_dir())),
        Ok(_) => bail!("link or special file at {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn check_parents(path: &Path) -> Result<()> {
    ensure!(path.is_absolute() && !path.components().any(|c| c == std::path::Component::ParentDir),
            "expected absolute path without traversal: {}", path.display());
    for parent in path.ancestors().skip(1).collect::<Vec<_>>().into_iter().rev() {
        ensure!(kind(parent)? != Some(false), "not a folder: {}", parent.display());
    }
    Ok(())
}

fn equal(from: &Path, dest: &Path) -> Result<bool> {
    match (kind(from)?, kind(dest)?) {
        (Some(true), Some(true)) => {
            let names = entries(from)?;
            if names != entries(dest)? {
                return Ok(false);
            }
            for name in names {
                if !equal(&from.join(&name), &dest.join(name))? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        (Some(false), Some(false)) => {
            let (mut src, mut dst) = (File::open(from)?, File::open(dest)?);
            if src.metadata()?.len() != dst.metadata()?.len() {
                return Ok(false);
            }
            let (mut a, mut b) = (vec![0; 65536], vec![0; 65536]);
            loop {
                let n = src.read(&mut a)?;
                if n == 0 {
                    return Ok(dst.read(&mut b)? == 0);
                }
                dst.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] {
                    return Ok(false);
                }
            }
        }
        _ => Ok(false),
    }
}

fn copy(from: &Path, dest: &Path) -> Result<()> {
    if kind(from)?.context("state disappeared during import")? {
        fs::create_dir(dest)?;
        for name in entries(from)? {
            copy(&from.join(&name), &dest.join(name))?;
        }
        File::open(dest)?.sync_all()?;
    } else {
        let mut src = File::open(from)?;
        let mut dst = File::create_new(dest)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()?;
    }
    Ok(())
}

/// The caller holds the application's build/play exclusion. Do not replace
/// even an empty existing directory or overwrite a prior interrupted copy.
fn import(from: &Path, dest: &Path) -> Result<()> {
    check_parents(from)?;
    if kind(from)?.is_none() {
        return Ok(());
    }
    check_parents(dest)?;
    if kind(dest)?.is_some() {
        if !equal(from, dest)? {
            let recovery = dest.with_file_name(format!(".nxrs-recovery-{}",
                dest.file_name().and_then(|s| s.to_str()).context("missing recovery name")?));
            if kind(&recovery)?.is_none() {
                install(from, &recovery)?;
            }
            bail!("conflicting state: {} and {}; kept both, inspect {} before building",
                from.display(), dest.display(), recovery.display());
        }
        return Ok(());
    }
    install(from, dest)
}

fn install(from: &Path, dest: &Path) -> Result<()> {
    let parent = dest.parent().context("missing state parent")?;
    fs::create_dir_all(parent)?;
    let work = parent.join(format!(".nxrs-import-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    copy(from, &work)?;
    ensure!(equal(from, &work)?, "state changed while copying {}", from.display());
    exclusive(&work, dest)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn exclusive(from: &Path, dest: &Path) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let a = CString::new(from.as_os_str().as_bytes())?;
    let b = CString::new(dest.as_os_str().as_bytes())?;
    // SAFETY: both paths are live NUL-terminated strings, used only during this call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn migrate(output: &Path, name: &str, stem: &str, paths: &Paths) -> Result<()> {
    ensure!(crate::pipeline::output_name(name) == name && crate::pipeline::output_name(stem) == stem,
            "invalid program stem");
    check_parents(&output.join(name))?;
    let bundle = output.join(format!("{name}.app"));
    let mac = bundle.join("Contents/MacOS");
    let mut parents = vec![output.to_owned(), mac.clone()];
    if stem != name {
        for dir in [output, &mac] {
            parents.push(dir.join(format!("{stem}.app/Contents/MacOS")));
        }
    }
    for (dir, app) in [(output, name), (output, stem), (mac.as_path(), stem)] {
        check_parents(&dir.join(app))?;
        for suffix in [".app.old", ".app.tmp"] {
            let pending = dir.join(format!("{app}{suffix}"));
            ensure!(kind(&pending)?.is_none(),
                    "unresolved legacy {}; inspect both programs first", pending.display());
        }
    }
    // A previously independent program may have a legacy per-program home.
    // A grant to share the application save does not warrant merging two saves.
    if paths.owner != paths.program {
        import(&paths.state.join("save"), &paths.save)?;
    }
    for dir in parents {
        let data = dir.join(format!("{stem}_data"));
        check_parents(&data)?;
        let ini = format!("{stem}.ini");
        if kind(&data)?.is_none() {
            ensure!(kind(&dir.join(&ini))?.is_none(), "unidentified settings {}", dir.join(ini).display());
            continue;
        }
        let npdm = data.join("exefs/main.npdm");
        check_parents(&npdm)?;
        ensure!(kind(&npdm)? == Some(false)
            && crate::cheats::program_id(&fs::read(&npdm)?) == Some(paths.program),
            "wrong program in {}", data.display());
        let main = data.join("exefs/main");
        let mut header = [0; 0x60];
        ensure!(kind(&main)? == Some(false), "missing main in {}", data.display());
        File::open(main)?.read_exact(&mut header)?;
        let build = translator::package::apple::build_id(&header)?;
        let compatible = paths.cache.file_name() == Some(build.as_ref());
        import(&dir.join(&ini), &paths.state.join(&ini))?;
        import(&dir.join("mods"), &paths.state.join("mods"))?;
        for entry in entries(&data)? {
            let src = data.join(&entry);
            if !compatible && matches!(entry.as_str(), "pipeline-cache.bin" | "astc_bc7.idx"
                | "astc_bc7.pack" | "shader-variants.tsv" | "shaders" | "pipeline-keys.bin") {
                continue;
            }
            let dest = match entry.as_str() {
                "save" => paths.save.clone(),
                "dlc" | "dlc.manifest" => paths.dlc.join(&entry),
                "pipeline-keys.bin" | "pipeline-crashed.bin" | "pipeline-compiling.bin" =>
                    paths.state.join("pipelines").join(&entry),
                "pipeline-cache.bin" | "astc_bc7.idx" | "astc_bc7.pack" | "shader-variants.tsv" =>
                    paths.cache.join(&entry),
                "shaders" => {
                    import(&src.join("live"), &paths.cache.join("live"))?;
                    continue;
                }
                "sdmc" | "cheats" | "discovered.tsv" => paths.state.join(&entry),
                n if ["save.", "sdmc.", "cheats."].iter().any(|prefix| n.starts_with(prefix)) =>
                    paths.state.join(&entry),
                _ => continue, // original generation retained, never delete unknown data
            };
            import(&src, &dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn path_aliases() {
        for pair in [["a/B", "A/c"], ["é/file", "e\u{301}/file"], ["ß", "SS"], ["a", "../b"]] {
            assert!(check_names(pair).is_err());
        }
        check_names(["a/b", "a/c"]).unwrap();
    }

    #[test]
    fn nested_successor_import_is_lossless_and_resumable() -> Result<()> {
        let root = std::env::temp_dir().canonicalize()?.join(format!("nxrs-migrate-{}", std::process::id()));
        fs::create_dir(&root)?;
        let base = 0x0100_0000_0000_2000u64;
        let p = Paths::new(&root, &root.join("Caches"), base+1, base, "ab")?;
        let dir = root.join("Game.app/Contents/MacOS/Game_p1.app/Contents/MacOS");
        let data = dir.join("Game_p1_data");
        fs::create_dir_all(data.join("exefs"))?;
        fs::create_dir_all(data.join("save/empty"))?;
        fs::write(dir.join("Game_p1.ini"), "sonic")?;
        fs::write(data.join("save/data"), "one")?;
        fs::write(data.join("pipeline-cache.bin"), "warm")?;
        let mut n = [0; 0x98];
        n[..4].copy_from_slice(b"META");
        n[0x70] = 0x80;
        n[0x80..0x84].copy_from_slice(b"ACI0");
        let run = || migrate(&root, "Game", "Game_p1", &p);
        fs::write(data.join("exefs/main.npdm"), n)?;
        assert!(run().is_err());
        assert!(!p.state.exists());
        n[0x90..].copy_from_slice(&(base+1).to_le_bytes());
        fs::write(data.join("exefs/main.npdm"), n)?;
        let mut main = [0; 0x60];
        main[..4].copy_from_slice(b"NSO0");
        main[64] = 0xab;
        fs::write(data.join("exefs/main"), main)?;
        fs::create_dir_all(p.save.parent().unwrap())?;
        let interrupted = p.save.with_file_name(".nxrs-import-interrupted");
        fs::write(&interrupted, "partial")?;
        // The directory copy has already written "data" when it encounters
        // the final invalid entry. Nothing partial may appear at the save path.
        let unsafe_entry = data.join("save/z-link");
        symlink(&interrupted, &unsafe_entry)?;
        assert!(run().is_err());
        assert!(!p.save.exists());
        fs::remove_file(unsafe_entry)?;
        run()?;
        run()?;
        assert_eq!(fs::read(interrupted)?, b"partial");
        assert_eq!(fs::read(p.state.join("Game_p1.ini"))?, b"sonic");
        assert_eq!(fs::read(p.cache.join("pipeline-cache.bin"))?, b"warm");
        assert!(equal(&data.join("save"), &p.save)?);
        let old = root.join("Game.app/Contents/MacOS/Game_p1.app.old");
        fs::create_dir(&old)?;
        assert!(run().is_err());
        fs::remove_dir(old)?;
        let newer = Paths::new(&root, &root.join("Caches"), base+1, base, "cd")?;
        migrate(&root, "Game", "Game_p1", &newer)?;
        assert!(!newer.cache.exists());
        fs::create_dir_all(p.state.join("save"))?;
        fs::write(p.state.join("save/data"), "two")?;
        assert!(run().is_err());
        assert_eq!(fs::read(p.save.join("data"))?, b"one");
        assert_eq!(fs::read(p.save.with_file_name(".nxrs-recovery-save/data"))?, b"two");
        symlink(&p.save, root.join("link"))?;
        assert!(import(&root.join("link/data"), &root.join("target")).is_err());
        assert!(import(&data.join("save"), &root.join("link")).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
