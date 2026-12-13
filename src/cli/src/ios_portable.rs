//! Standalone player (docs/48A): guest modules as data, no host executable.
use crate::ios::Target;
use crate::ios_folder::{self, Meta};
use crate::out::Out;
use crate::pipeline::{self, BuildArgs, Built};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::fs;
use std::path::Path;
use translator::loader::layout::{a32, ModLayout};
use translator::package::{dlc, Applied, Game};

mod inventory;

const ENTRY: &str = "program/a32.tsv";

/// Check segment extents before the loader allocates the image from the last segment.
pub fn check_header(name: &str, raw: &[u8]) -> Result<()> {
    ensure!(
        raw.len() >= 0x100 && raw.starts_with(b"NSO0"),
        "{name}: expected an NSO0 header"
    );
    let word = |i: usize| u32::from_le_bytes([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]]) as u64;
    let mut end = 0;
    for i in 0..3 {
        let at = 0x10 + i * 0x10;
        let (offset, base, size, stored) =
            (word(at), word(at + 4), word(at + 8), word(0x60 + i * 4));
        ensure!(
            base >= end && offset + stored <= raw.len() as u64,
            "{name}: invalid NSO segment {i}"
        );
        ensure!(
            word(12) & (1 << i) != 0 || size == stored,
            "{name}: invalid NSO segment size"
        );
        end = base + size;
    }
    ensure!(
        word(0x18) > 0 && end + word(0x3c) <= a32::CODE_END - a32::CODE_BASE,
        "{name}: invalid A32 image size"
    );
    Ok(())
}

pub fn export(
    a: &BuildArgs,
    out: &Out,
    game: &Game,
    layout: &[ModLayout],
    name: &str,
    title: &str,
) -> Result<Built> {
    ensure!(
        layout.first().is_some_and(|m| m.name == "main"),
        "Missing A32 main NSO"
    );
    let title_id = game
        .exefs
        .title_id
        .or_else(|| {
            game.exefs
                .files
                .get("main.npdm")
                .and_then(|n| crate::cheats::program_id(n))
        })
        .filter(|&id| id != 0)
        .context("Cannot export without a stable title ID")?;
    let outdir = std::path::absolute(a.outdir.clone().unwrap_or_else(|| {
        a.input
            .parent()
            .unwrap_or(Path::new("."))
            .join("nxrs-ios-portable")
            .join(name)
    }))?;
    fs::create_dir_all(&outdir)?;
    let folder = outdir.join(format!("{name}{}", ios_folder::SUFFIX));
    // Never merge with an old native folder, a partial copy or stale assets.
    fs::create_dir(&folder)
        .with_context(|| format!("creating {}; select a fresh --outdir", folder.display()))?;
    let data = folder.join("data");
    let result = (|| -> Result<()> {
        out.progress("data", 0, 0);
        game.write_data_with(&data, &|m| out.say(m), &|done, total| {
            out.progress("data", (done >> 20) as usize, (total >> 20) as usize)
        })?;
        // write_data_with normalizes ZBIC for the native loader. Format 2 keeps the package bytes.
        for (module, bytes) in &game.exefs.files {
            if bytes.starts_with(b"NSO0") {
                crate::write_if_changed(&data.join("exefs").join(module), bytes)?;
            }
        }
        let table: String = layout
            .iter()
            .map(|m| format!("{}\t{:#x}\n", m.name, m.base))
            .collect();
        fs::create_dir(folder.join("program"))?;
        fs::write(folder.join(ENTRY), table)?;
        let mut packages = a.portable_dlc.clone();
        if !game.addons.is_empty() {
            packages.insert(0, a.input.clone());
        }
        let mut addons = vec![];
        if !packages.is_empty() {
            let (installed, errors) =
                dlc::install(&packages, &data, &|m| out.say(m), a.keys.as_deref(), false)?;
            if !errors.is_empty() {
                bail!("DLC export: {}", errors.join("; "));
            }
            ensure!(
                game.addons.iter().all(|id| installed.contains(id)),
                "Missing embedded DLC"
            );
            addons = ios_folder::dlc_of(&data);
            ensure!(
                !installed.is_empty() && installed.iter().all(|id| {
                    let prefix = format!("{id:016x} ");
                    addons.iter().any(|row| row.starts_with(&prefix))
                }),
                "Incomplete DLC manifest"
            );
        }
        out.progress("data", 1, 1);
        pipeline::shaders_step(out, &data, None, false, a)?;
        ios_folder::cover_and_notices(&folder)?;
        let version = pipeline::control_version(&data).unwrap_or_else(|| "1.0".into());
        let shown = pipeline::title_of_control(&data).unwrap_or_else(|| title.into());
        let meta = Meta {
            title: &shown,
            title_id,
            version: &version,
            name,
            arch: "a32",
            update: match game.applied {
                Applied::Separate(_) | Applied::Embedded => {
                    game.exefs.version.map(|v| format!("{version} (v{v})"))
                }
                _ => None,
            },
            dlc: addons,
        };
        let n = finish(&folder, &meta)?;
        out.say(&format!("  {}: {n} files", ios_folder::CHECKSUMS));
        let record = json!({
            "contract": crate::CONTRACT, "target": "ios", "layout": "portable",
            "folder": folder, "game_json": folder.join("game.json"), "name": shown, "version": version,
        });
        fs::write(
            outdir.join("build.json"),
            serde_json::to_string_pretty(&record)? + "\n",
        )?;
        Ok(())
    })();
    if let Err(e) = result {
        if let Err(err) = fs::remove_dir_all(&folder) {
            out.say(&format!("Incomplete export at {}: {err}", folder.display()));
        }
        return Err(e);
    }
    Ok(Built {
        exe: folder,
        data,
        timings: vec![],
    })
}

fn finish(folder: &Path, meta: &Meta) -> Result<usize> {
    let mut files = inventory::collect(folder)?;
    for required in [ENTRY, "data/exefs/main", "data/exefs/main.npdm"] {
        ensure!(
            files.get(required).is_some_and(|(len, _)| *len > 0),
            "Missing or empty {required}"
        );
    }
    let mut bytes = 0;
    let mut count = 0;
    for (path, (size, _)) in &files {
        if path.starts_with("data/") {
            bytes += size;
            count += 1;
        }
    }
    let mut v = ios_folder::metadata(Target::Device, folder, meta, bytes, count);
    v["format"] = 2.into();
    v["interface"] = 2.into();
    v["programVersion"] = 1.into();
    v["entry"] = ENTRY.into();
    v["requiredFeatures"] = json!(["a32-nso"]);
    let path = folder.join("game.json");
    fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    files.insert("game.json".into(), ios_folder::digest(&path)?);
    inventory::write(folder, &files)
}
