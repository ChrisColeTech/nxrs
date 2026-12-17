//! One complete program set, one signature boundary, one commit point.
use super::*;
use crate::{mac_publish, program_state, relink};
use package::apple;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::{self, File};

fn hash(file: &Path) -> Result<String> {
    ensure!(file.symlink_metadata()?.is_file(), "not a regular file: {}", file.display());
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(file)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}

fn inventory(dir: &Path, prefix: &str, entries: &mut Vec<(String, String)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let name = e.file_name().into_string().map_err(|_| anyhow::anyhow!("non-UTF8 resource"))?;
        let path = format!("{prefix}{name}");
        if e.file_type()?.is_dir() {
            inventory(&e.path(), &format!("{path}/"), entries)?;
        } else {
            entries.push((path, hash(&e.path())?));
        }
    }
    Ok(())
}

fn digest(entries: &[(String,String)]) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(entries)?)))
}

/// Only replace private staging files, never link runtime state or rely on a
/// clone for correctness. APFS clonefile will fail rather than copy across volumes.
fn share_equal(data: &Path, entries: &[(String, String)], seen: &mut std::collections::HashMap<String, PathBuf>) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    use std::ffi::CString;
    for (name, key) in entries {
        let path = data.join(name);
        let Some(first) = seen.get(key) else {
            seen.insert(key.clone(), path);
            continue;
        };
        if !first.exists() || path.metadata()?.len() == 0 {
            continue;
        }
        let temp = data.parent().context("missing generation")?.join(".equal-blob");
        let from = CString::new(first.as_os_str().as_bytes())?;
        let to = CString::new(temp.as_os_str().as_bytes())?;
        // SAFETY: both strings outlive clonefile, which requires a new destination.
        if unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            ensure!(hash(&temp)? == *key, "clone hash mismatch");
            fs::rename(temp, path)?;
        }
    }
    Ok(())
}

/// Bound staging to one source file at a time. Only the NSP determines
/// paths and bytes. Replace each completed file by a verified equal clone
/// before writing the next one; never mark an incomplete tree as current.
fn share_previous(active: &Path, data: &Path, romfs: &package::romfs::RomFs) -> Result<bool> {
    let leaf = data.file_name().context("missing staged data name")?;
    let prior = active.join("Contents/Resources").join(leaf).join("romfs");
    if !prior.try_exists()? {
        return Ok(false);
    }
    ensure!(prior.symlink_metadata()?.is_dir(), "unexpected prior RomFS link");
    let mut old = Vec::new();
    inventory(&prior, "", &mut old)?;
    let mut seen = old.into_iter().map(|(name, key)| (key, prior.join(name))).collect();
    let staged = data.join("romfs");
    fs::create_dir(data)?;
    fs::create_dir(&staged)?;
    let files = romfs.walk();
    program_state::check_names(files.iter().map(|(name,_)| name.as_str()))?;
    for (name, size) in files {
        use std::io::Write;
        let path = staged.join(&name);
        fs::create_dir_all(path.parent().context("no staging parent")?)?;
        let mut file = File::create_new(&path)?;
        let mut digest = Sha256::new();
        let mut pos = 0;
        while pos < size {
            let chunk = romfs.read(&name, pos, 4 << 20)?;
            ensure!(!chunk.is_empty(), "short RomFS read {name}");
            file.write_all(&chunk)?;
            digest.update(&chunk);
            pos += chunk.len() as u64;
        }
        drop(file);
        share_equal(&staged, &[(name, format!("{:x}", digest.finalize()))], &mut seen)?;
    }
    Ok(true)
}

fn verify_resources(game: &Game, data: &Path, record: &Path) -> Result<String> {
    let mut entries = Vec::new();
    inventory(data, "", &mut entries)?;
    entries.sort();
    program_state::check_names(entries.iter().map(|(n,_)| n.as_str()))?;
    let files = game.romfs.walk();
    ensure!(entries.iter().filter(|(n,_)| n.starts_with("romfs/")).count() == files.len(),
            "RomFS inventory mismatch");
    for (name, size) in files {
        let file = data.join("romfs").join(&name);
        ensure!(file.metadata()?.len() == size, "short RomFS file {name}");
        let mut hash = Sha256::new();
        let mut pos = 0;
        while pos < size {
            let chunk = game.romfs.read(&name, pos, 4 << 20)?;
            ensure!(!chunk.is_empty(), "short RomFS read {name}");
            pos += chunk.len() as u64;
            hash.update(chunk);
        }
        let key = format!("romfs/{name}");
        let i = entries.binary_search_by(|(n,_)| n.cmp(&key)).map_err(|_| anyhow::anyhow!("missing {key}"))?;
        ensure!(format!("{:x}", hash.finalize()) == entries[i].1, "RomFS mismatch: {key}");
    }
    fs::write(record, serde_json::to_vec(&entries)?)?;
    digest(&entries)
}

pub(super) fn build(programs: &[Program], out: &Out) -> Result<Built> {
    let start = std::time::Instant::now();
    let first = programs.first().context("missing program zero")?;
    let name = first.args.name.as_deref().context("missing name")?;
    let base = first.game.exefs.title_id.context("missing ID")?;
    let output = first.args.outdir.clone().unwrap_or_else(|| pipeline::default_outdir(&first.args.input, name));
    let (home, caches) = apple::roots()?;
    let mut identities = Vec::new();
    for p in programs {
        let ex = &p.game.exefs;
        let pid = ex.title_id.context("missing program ID")?;
        let owner = apple::save_owner(ex.files.get("main.npdm").context("missing NPDM")?,
            p.game.control.get("control.nacp").context("missing control")?, pid)?;
        let build = apple::build_id(ex.files.get("main").context("missing main")?)?;
        program_state::check_names(p.game.romfs.walk().iter().map(|(n,_)| n.as_str()))?;
        identities.push((p.args.name.as_deref().context("missing stem")?,
            apple::Paths::new(&home, &caches, pid, owner, &build)?, build));
    }
    let tx = mac_publish::Publication::begin(&output, name, &identities[0].1.state)?;
    // A build that fails before the exchange removes its own generation: it holds a staged copy of the game.
    let result = (|| -> Result<Built> {
    let output = tx.active.parent().context("no output")?;
    let previous = tx.active.join("Contents/Resources/programs.json");
    let managed = previous.try_exists()?;
    if managed {
        mac_publish::verify(&tx.active)?;
        let m: serde_json::Value = serde_json::from_slice(&fs::read(previous)?)?;
        ensure!(m["name"] == name && m["application"] == format!("{base:016x}"), "different active application");
    } else if tx.active.try_exists()? {
        ensure!(tx.active.join(format!("Contents/MacOS/{name}_data/exefs/main.npdm")).is_file(),
                "unrecognized existing bundle; preserve it");
    }
    for (stem, paths, _) in &identities {
        program_state::migrate(output, name, stem, paths)?;
    }
    out.say(&format!("Preparing managed generation {}", tx.id));
    let built = prepare(programs, &tx.root, |args, game, product| {
        if managed {
            let stem = args.name.as_deref().context("missing program name")?;
            let data = tx.root.join(format!("{stem}_data"));
            if share_previous(&tx.active, &data, &game.romfs)? {
                fs::write(data.join(package::marker::SOURCE), game.romfs_record(package::marker::FOLDER))?;
                out.say(&format!("Staged {stem} RomFS from source with verified equality clones"));
            }
        }
        pipeline::build(args, out, Some(game), product)
    })?;
    let mac = tx.stage.join("Contents/MacOS");
    let resources = tx.stage.join("Contents/Resources");
    fs::create_dir_all(&mac)?;
    fs::create_dir(&resources)?;
    let mut rows = Vec::new();
    let mut timings = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for ((p, artifact), (stem, paths, main)) in programs.iter().zip(built).zip(&identities) {
        let (dir, rec) = relink::find_record(&tx.root, stem)?;
        ensure!(rec.name == *stem && rec.host == relink::Host::Front, "wrong link record");
        let obj = rec.host.obj_dir(&dir);
        let objects = rec.objects_for(&rec.target, &rec.host.abi_key(), &obj)?;
        let hashes = rec.objects.iter().zip(objects).map(|(n,f)| Ok((n.clone(),hash(&f)?)))
            .collect::<Result<Vec<_>>>()?;
        fs::write(dir.join("objects.json"), serde_json::to_vec(&hashes)?)?;
        out.say(&format!("Checking program {} against source", p.index));
        let fingerprint = verify_resources(&p.game, &artifact.data, &dir.join("resources.json"))?;
        let data = format!("{stem}_data");
        let lib = format!("{stem}_code.dylib");
        fs::rename(artifact.exe, mac.join(stem))?;
        fs::rename(tx.root.join(&lib), mac.join(&lib))?;
        fs::rename(artifact.data, resources.join(&data))?;
        fs::write(resources.join(&data).join("generation"), &tx.id)?;
        let entries: Vec<(String,String)> = serde_json::from_slice(&fs::read(dir.join("resources.json"))?)?;
        share_equal(&resources.join(&data), &entries, &mut seen)?;
        rows.push(json!({"index": p.index, "id": format!("{:016x}", paths.program),
            "saveOwner":format!("{:016x}", paths.owner), "main":main, "version":p.game.exefs.version,
            "loader":stem, "code":lib, "data":data, "cache":dir.file_name().and_then(|n| n.to_str()),
            "resources":fingerprint,"objects":digest(&hashes)?, "link":hash(&dir.join(relink::RECORD))?,
            "layout":hash(&dir.join("gen/layout.json"))?, "source":hash(&dir.join(package::marker::SOURCE))?}));
        timings.extend(artifact.timings);
    }
    let manifest = json!({"format":1,"generation":tx.id,"name":name,
        "application":format!("{base:016x}"),"programs":rows});
    fs::write(resources.join("programs.json"), serde_json::to_vec_pretty(&manifest)?)?;
    let stems: Vec<_> = identities.iter().map(|t| t.0).collect();
    for stem in &stems {
        apple::locate(&resources.join(format!("{stem}_data")))?.context("missing managed data")?;
    }
    mac_publish::seal(&tx.stage, name, base, &stems)?;
    tx.publish(|app| {
        mac_publish::verify(app)?;
        let current: serde_json::Value = serde_json::from_slice(&fs::read(app.join("Contents/Resources/programs.json"))?)?;
        ensure!(current == manifest, "mixed program generation");
        Ok(())
    })?;
    timings.push(("total", start.elapsed().as_secs_f64()));
    Ok(Built { exe: tx.active.join("Contents/MacOS").join(name),
        data: tx.active.join(format!("Contents/Resources/{name}_data")), timings })
    })();
    if result.is_err() {
        tx.discard();
    }
    result
}

#[test]
fn sharing_never_replaces_new_bytes_or_links_old_writes() -> Result<()> {
    let root = std::env::temp_dir().join(format!("sxsg-share-{}", std::process::id()));
    fs::create_dir(&root)?;
    let old = root.join("Contents/Resources/G_data/romfs");
    let data = root.join("G_data");
    let new = data.join("romfs");
    let source = root.join("source");
    for dir in [&old, &source] {
        fs::create_dir_all(dir)?;
        fs::write(dir.join("same"), "identical")?;
    }
    fs::write(old.join("changed"), "old")?;
    fs::write(source.join("changed"), "new")?;
    let romfs = package::romfs::RomFs::from_folder(&source)?;
    assert!(share_previous(&root, &data, &romfs)?);
    assert_eq!(fs::read(new.join("same"))?, b"identical");
    fs::write(new.join("same"), "edited")?;
    assert_eq!(fs::read(old.join("same"))?, b"identical");
    assert_eq!(fs::read(new.join("changed"))?, b"new");
    fs::remove_dir_all(root)?;
    Ok(())
}
