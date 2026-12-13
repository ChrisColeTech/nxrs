//! macOS: the player's files of the previous `<name>.app` go into the new one (SAVE-HOME, docs/waves/SAVE-HOME.md).
//!
//! A macOS build is a bundle that is replaced whole, and until this existed the player's files inside it went with
//! the old one: the save (ledger A6: Sonic's, twice), the SD card folder, the cheats and the settings `.ini`, which
//! came back as the build's stub. On Windows and Linux the build folder is flat and a rebuild leaves them alone;
//! this gives macOS the same result. Each file or folder is carried by one rename (the bundles are siblings, so
//! the same volume); nothing is copied, merged or deleted, and what is already in the new bundle is not replaced
//! (the `.ini` stub excepted: that is the point).

use anyhow::{Context, Result};
use std::path::Path;

/// The player's folders of a data folder (`docs/LAUNCHER_CONTRACT.md`: save, SD card, cheats).
pub const PLAYER_FOLDERS: [&str; 3] = ["save", "sdmc", "cheats"];

/// A player's folder, or one kept beside it under its name and a dot: `save.moved-<time>` and its `.txt` (a save
/// the engine moved out of the build, os `savehome`), `save.previous-build-<n>` (below).
fn is_players(name: &str) -> bool {
    PLAYER_FOLDERS.iter().any(|f| {
        name == *f
            || name
                .strip_prefix(f)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Carries `<old>/<name>.ini` and the player's entries of `<old>/<name>_data` into `new` (both are a bundle's
/// `Contents/MacOS`). Returns what was carried, for the build's output. An error leaves the rest in `old`.
pub fn carry(old: &Path, new: &Path, name: &str) -> Result<Vec<String>> {
    let mut carried = Vec::new();
    let mv = |from: &Path, to: &Path| -> Result<()> {
        std::fs::rename(from, to).with_context(|| {
            format!(
                "keeping the player's {} -> {}",
                from.display(),
                to.display()
            )
        })
    };
    let ini = format!("{name}.ini");
    if old.join(&ini).is_file() {
        mv(&old.join(&ini), &new.join(&ini))?;
        carried.push(ini);
    }
    let (old_data, new_data) = (
        old.join(format!("{name}_data")),
        new.join(format!("{name}_data")),
    );
    let Ok(entries) = std::fs::read_dir(&old_data) else {
        return Ok(carried);
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_players(n))
        .collect();
    names.sort();
    for entry in names {
        std::fs::create_dir_all(&new_data)
            .with_context(|| format!("creating {}", new_data.display()))?;
        let mut to = new_data.join(&entry);
        // an empty folder in the new bundle gives way; anything else stays, and the old one comes in beside it
        if to.is_dir() && std::fs::read_dir(&to).is_ok_and(|mut d| d.next().is_none()) {
            std::fs::remove_dir(&to)
                .with_context(|| format!("replacing the empty {}", to.display()))?;
        }
        let mut n = 1;
        while to.symlink_metadata().is_ok() {
            to = new_data.join(format!("{entry}.previous-build-{n}"));
            n += 1;
        }
        mv(&old_data.join(&entry), &to)?;
        carried.push(
            match to.file_name().map(|f| f.to_string_lossy().into_owned()) {
                Some(f) if f != entry => {
                    format!("{name}_data/{entry} (as {f}: the new build has one of its own)")
                }
                _ => format!("{name}_data/{entry}"),
            },
        );
    }
    Ok(carried)
}

/// A single-program carry cannot inventory a nested successor's writable files.
/// Check even interrupted swaps before deleting staging or moving either bundle.
pub fn require_single(bundle: &Path) -> Result<()> {
    use std::fs;
    let present = |path: &Path| -> Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(m) => {
                anyhow::ensure!(!m.is_symlink(), "refusing linked bundle path {}", path.display());
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    };
    if !present(bundle)? || !present(&bundle.join("Contents"))? {
        return Ok(());
    }
    let resources = bundle.join("Contents/Resources");
    let mac = bundle.join("Contents/MacOS");
    let mut multiple = present(&resources)? && present(&resources.join("programs.json"))?;
    if present(&mac)? {
        for entry in fs::read_dir(mac)? {
            let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
            multiple |= name.ends_with(".app") || name.ends_with(".app.old")
                || name.ends_with(".app.tmp") || name == "programs.json";
        }
    }
    anyhow::ensure!(!multiple, "single-program writer cannot replace {}; preserve all programs", bundle.display());
    Ok(())
}

/// The swap of a rebuilt bundle: `bundle` (the previous build, when there is one) steps aside as `previous`,
/// `staging` (whole and signed) becomes `bundle`, the player's files are carried from `previous` into it, and only
/// then `previous` is removed: what is removed holds build output alone. Killed at any point, the player's files
/// are in `bundle` or in `previous`, and the next build's `finish_interrupted` goes on from there. Returns what
/// was carried.
pub fn swap_in(staging: &Path, bundle: &Path, previous: &Path, name: &str) -> Result<Vec<String>> {
    require_single(staging)?;
    require_single(bundle)?;
    require_single(previous)?;
    let mut carried = finish_interrupted(bundle, previous, name)?;
    if bundle.exists() {
        std::fs::rename(bundle, previous)
            .with_context(|| format!("{} -> {}", bundle.display(), previous.display()))?;
    }
    std::fs::rename(staging, bundle)
        .with_context(|| format!("{} -> {}", staging.display(), bundle.display()))?;
    carried.extend(finish_interrupted(bundle, previous, name)?);
    Ok(carried)
}

/// What a swap leaves to do when `previous` exists: without a `bundle` the previous build comes back as it was;
/// with one, the player's files are carried into it and `previous` is removed.
pub fn finish_interrupted(bundle: &Path, previous: &Path, name: &str) -> Result<Vec<String>> {
    if !previous.exists() {
        return Ok(Vec::new());
    }
    if !bundle.exists() {
        std::fs::rename(previous, bundle)
            .with_context(|| format!("{} -> {}", previous.display(), bundle.display()))?;
        return Ok(Vec::new());
    }
    let inside = |b: &Path| b.join("Contents").join("MacOS");
    let carried = carry(&inside(previous), &inside(bundle), name)?;
    std::fs::remove_dir_all(previous)
        .with_context(|| format!("removing {}", previous.display()))?;
    Ok(carried)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nxrs-carry-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A bundle's Contents/MacOS as a build leaves it (`stub`) or as a player left it.
    fn bundle(dir: &Path, played: bool) -> PathBuf {
        let m = dir.join("Contents/MacOS");
        fs::create_dir_all(m.join("Kart_data/romfs")).unwrap();
        fs::write(m.join("Kart"), b"loader").unwrap();
        fs::write(m.join("Kart_data/romfs/file"), b"game data").unwrap();
        fs::write(
            m.join("Kart.ini"),
            if played {
                "[Display]\nfullscreen=1\n"
            } else {
                "; stub\n"
            },
        )
        .unwrap();
        if played {
            fs::create_dir_all(m.join("Kart_data/save/user1")).unwrap();
            fs::write(m.join("Kart_data/save/user1/progress"), b"100 hours").unwrap();
            fs::create_dir_all(m.join("Kart_data/save.moved-20261211-120000")).unwrap();
            fs::write(m.join("Kart_data/save.moved-20261211-120000/old"), b"moved").unwrap();
            fs::write(m.join("Kart_data/save.moved-20261211-120000.txt"), b"note").unwrap();
            fs::create_dir_all(m.join("Kart_data/sdmc/shots")).unwrap();
            fs::write(m.join("Kart_data/sdmc/shots/1.jpg"), b"jpg").unwrap();
            fs::create_dir_all(m.join("Kart_data/cheats")).unwrap();
            fs::write(m.join("Kart_data/cheats/ABCD.txt"), b"[cheat]").unwrap();
            fs::write(m.join("Kart_data/pipeline-cache.bin"), b"cache").unwrap();
        }
        m
    }

    /// The save, a save moved out earlier with its note, the SD card, the cheats and the settings go into the new
    /// bundle with their bytes; the build's own output (RomFS, caches, the loader) is not carried.
    #[test]
    fn legacy_swap_cannot_discard_a_second_program() {
        let root = tmp("protected-programs");
        let active = root.join("Kart.app");
        let prior = root.join("Kart.app.old");
        let staging = root.join("Kart.app.tmp");
        bundle(&active, true);
        bundle(&staging, false);
        let nested = active.join("Contents/MacOS/Kart_p1.app/Contents/MacOS");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("Kart_p1.ini"), "personal").unwrap();
        assert!(swap_in(&staging, &active, &prior, "Kart").is_err());
        assert_eq!(fs::read(nested.join("Kart_p1.ini")).unwrap(), b"personal");
        fs::rename(&active, &prior).unwrap();
        bundle(&active, false);
        assert!(swap_in(&staging, &active, &prior, "Kart").is_err());
        assert!(prior.exists() && staging.exists());
        let resources = active.join("Contents/Resources");
        fs::create_dir(&resources).unwrap();
        fs::write(resources.join("programs.json"), "{}").unwrap();
        assert!(require_single(&active).is_err());
        fs::create_dir(staging.join("Contents/MacOS/Kart_p1.app.tmp")).unwrap();
        assert!(require_single(&staging).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_players_files_go_into_the_new_bundle() {
        let d = tmp("all");
        let (old, new) = (
            bundle(&d.join("Kart.app.old"), true),
            bundle(&d.join("Kart.app"), false),
        );
        let carried = carry(&old, &new, "Kart").unwrap();
        assert_eq!(
            carried,
            [
                "Kart.ini",
                "Kart_data/cheats",
                "Kart_data/save",
                "Kart_data/save.moved-20261211-120000",
                "Kart_data/save.moved-20261211-120000.txt",
                "Kart_data/sdmc"
            ]
        );
        assert_eq!(
            fs::read(new.join("Kart_data/save/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/save.moved-20261211-120000/old")).unwrap(),
            b"moved"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/sdmc/shots/1.jpg")).unwrap(),
            b"jpg"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/cheats/ABCD.txt")).unwrap(),
            b"[cheat]"
        );
        assert_eq!(
            fs::read_to_string(new.join("Kart.ini")).unwrap(),
            "[Display]\nfullscreen=1\n"
        );
        assert!(!new.join("Kart_data/pipeline-cache.bin").exists());
        assert!(old.join("Kart_data/pipeline-cache.bin").exists() && old.join("Kart").exists());
        assert!(!old.join("Kart_data/save").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A rebuild's swap: the new bundle is in place with the player's files, the previous bundle and the staging
    /// folder are gone; a first build (no previous bundle) just moves in.
    #[test]
    fn a_rebuild_keeps_the_players_files() {
        let d = tmp("swap");
        let (bundle_dir, staging, previous) = (
            d.join("Kart.app"),
            d.join("Kart.app.tmp"),
            d.join("Kart.app.old"),
        );
        bundle(&staging, false);
        assert!(swap_in(&staging, &bundle_dir, &previous, "Kart")
            .unwrap()
            .is_empty());
        assert!(bundle_dir.join("Contents/MacOS/Kart").is_file() && !staging.exists());
        fs::remove_dir_all(&bundle_dir).unwrap();
        bundle(&bundle_dir, true);
        bundle(&staging, false);
        let carried = swap_in(&staging, &bundle_dir, &previous, "Kart").unwrap();
        assert_eq!(carried.len(), 6, "{carried:?}");
        let m = bundle_dir.join("Contents/MacOS");
        assert_eq!(
            fs::read(m.join("Kart_data/save/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert_eq!(
            fs::read_to_string(m.join("Kart.ini")).unwrap(),
            "[Display]\nfullscreen=1\n"
        );
        assert!(
            !m.join("Kart_data/pipeline-cache.bin").exists(),
            "the new bundle is the new build"
        );
        assert!(!previous.exists() && !staging.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A swap that was killed is finished by the next build: after the previous bundle stepped aside and before the
    /// new one moved in, the previous build comes back whole; after the new one moved in and before the player's
    /// files were carried, they are carried then. Either way the following rebuild keeps them.
    #[test]
    fn an_interrupted_swap_loses_nothing() {
        let d = tmp("cut");
        let (bundle_dir, staging, previous) = (
            d.join("Kart.app"),
            d.join("Kart.app.tmp"),
            d.join("Kart.app.old"),
        );
        // killed between the two renames
        bundle(&previous, true);
        bundle(&staging, false);
        let carried = swap_in(&staging, &bundle_dir, &previous, "Kart").unwrap();
        assert_eq!(carried.len(), 6, "{carried:?}");
        let m = bundle_dir.join("Contents/MacOS");
        assert_eq!(
            fs::read(m.join("Kart_data/save/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert!(!previous.exists());
        // killed after the new bundle moved in, before the carry
        fs::remove_dir_all(&bundle_dir).unwrap();
        bundle(&bundle_dir, false);
        bundle(&previous, true);
        assert_eq!(
            finish_interrupted(&bundle_dir, &previous, "Kart")
                .unwrap()
                .len(),
            6
        );
        assert_eq!(
            fs::read(m.join("Kart_data/save/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert!(!previous.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A previous bundle without player files (a first rebuild, or none at all) carries nothing and the stub stays.
    #[test]
    fn nothing_to_carry_is_not_an_error() {
        let d = tmp("none");
        let new = bundle(&d.join("Kart.app"), false);
        assert!(carry(&d.join("Kart.app.old/Contents/MacOS"), &new, "Kart")
            .unwrap()
            .is_empty());
        let old = d.join("Other.app/Contents/MacOS");
        fs::create_dir_all(old.join("Kart_data/romfs")).unwrap();
        assert!(carry(&old, &new, "Kart").unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(new.join("Kart.ini")).unwrap(),
            "; stub\n"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// What the new bundle already holds is never replaced: an empty folder gives way, a folder with files stays
    /// and the old one comes in under another name.
    #[test]
    fn a_folder_of_the_new_bundle_is_not_replaced() {
        let d = tmp("clash");
        let (old, new) = (
            bundle(&d.join("Kart.app.old"), true),
            bundle(&d.join("Kart.app"), false),
        );
        fs::create_dir_all(new.join("Kart_data/sdmc")).unwrap();
        fs::create_dir_all(new.join("Kart_data/save/user1")).unwrap();
        fs::write(new.join("Kart_data/save/user1/progress"), b"newer").unwrap();
        let carried = carry(&old, &new, "Kart").unwrap();
        assert!(
            carried
                .iter()
                .any(|c| c.starts_with("Kart_data/save (as save.previous-build-1")),
            "{carried:?}"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/save/user1/progress")).unwrap(),
            b"newer"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/save.previous-build-1/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert_eq!(
            fs::read(new.join("Kart_data/sdmc/shots/1.jpg")).unwrap(),
            b"jpg"
        );
        // and the next rebuild carries the one set beside, too
        let next = bundle(&d.join("Kart.app.next"), false);
        let carried = carry(&new, &next, "Kart").unwrap();
        assert!(
            carried.contains(&"Kart_data/save.previous-build-1".to_string()),
            "{carried:?}"
        );
        assert_eq!(
            fs::read(next.join("Kart_data/save.previous-build-1/user1/progress")).unwrap(),
            b"100 hours"
        );
        assert_eq!(
            fs::read(next.join("Kart_data/save/user1/progress")).unwrap(),
            b"newer"
        );
        let _ = fs::remove_dir_all(&d);
    }
}
