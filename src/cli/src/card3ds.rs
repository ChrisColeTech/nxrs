//! 3DS helpers outside the build pipeline: where a seed-crypto title's `seeddb.bin` is found, and
//! the `smdh` query (contract v2) that hands the launcher a dump's SMDH (its icons and titles) for
//! the library card. The launcher cannot read an encrypted dump itself (it never links an engine
//! crate), so it asks nxrs-build, which opens the dump exactly as a build does.

use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};
use translator3ds::cia3ds::seeddb::SeedDb;

/// The launcher's data folder: `NXRS_DATA_DIR` when set (non-empty), else `%LOCALAPPDATA%\nxrs`
/// (the launcher's own rule, `services/data_dir.rs`). None when neither is known.
fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("NXRS_DATA_DIR") {
        if !dir.to_string_lossy().trim().is_empty() {
            return Some(PathBuf::from(dir.to_string_lossy().trim()));
        }
    }
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("nxrs"))
}

/// The seeddb path: `NXRS_3DS_SEEDDB`, else `<data>\keys\seeddb.bin`; whether it was named
/// explicitly (an explicit path that does not exist is an error, the default one is optional).
fn seeddb_path() -> Option<(PathBuf, bool)> {
    if let Some(path) = std::env::var_os("NXRS_3DS_SEEDDB") {
        return Some((PathBuf::from(path), true));
    }
    data_dir().map(|dir| (dir.join("keys").join("seeddb.bin"), false))
}

/// `NXRS_3DS_SEEDDB`, else the launcher data folder's `keys\seeddb.bin` (honouring
/// `NXRS_DATA_DIR`); absent is fine. A seed is per-title data, not a key, and never replaces the
/// built-in key set.
pub fn seeddb() -> Result<Option<SeedDb>> {
    let Some((path, explicit)) = seeddb_path() else {
        return Ok(None);
    };
    if !path.is_file() {
        if explicit {
            bail!("the 3DS seeddb {} does not exist", path.display());
        }
        return Ok(None);
    }
    let bytes = std::fs::read(&path)
        .with_context(|| format!("reading the 3DS seeddb {}", path.display()))?;
    let db =
        SeedDb::parse(&bytes).map_err(|e| anyhow!("the 3DS seeddb {}: {e}", path.display()))?;
    Ok(Some(db))
}

/// `nxrs-build smdh <dump> --out <file>`: the dump's SMDH (the ExeFS `icon`) written to `out`,
/// read through the same open as a build (decrypted with the built-in keys when encrypted).
/// Prints `SMDH\t<out>`; a dump without an icon, or one that cannot be opened, is an error.
pub fn smdh(input: &Path, out: &Path) -> Result<()> {
    if !input.exists() {
        bail!("Cannot load the game: {} does not exist", input.display());
    }
    let keys = translator3ds::cia3ds::KeyBag::builtin()
        .map_err(|e| anyhow!("the built-in 3DS keys could not be read: {e}"))?;
    let seeds = seeddb()?;
    let game = translator3ds::title::open_with_seeddb(input, &keys, seeds.as_ref())
        .map_err(|e| anyhow!("Cannot load the game: {e}"))?;
    let icon = game
        .title
        .icon()
        .filter(|icon| icon.starts_with(b"SMDH"))
        .ok_or_else(|| anyhow!("{} carries no SMDH icon", input.display()))?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(out, &icon).with_context(|| format!("writing {}", out.display()))?;
    crate::out::line(&format!("SMDH\t{}", out.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the seeddb follows NXRS_DATA_DIR (the launcher's data folder), NXRS_3DS_SEEDDB wins over it
    #[test]
    fn the_seeddb_follows_the_data_folder() {
        // one test owns these variables: the others in this binary never read them
        let saved: Vec<_> = ["NXRS_3DS_SEEDDB", "NXRS_DATA_DIR"]
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect();
        std::env::remove_var("NXRS_3DS_SEEDDB");
        std::env::set_var("NXRS_DATA_DIR", r"D:\somewhere\data");
        assert_eq!(
            seeddb_path(),
            Some((
                PathBuf::from(r"D:\somewhere\data")
                    .join("keys")
                    .join("seeddb.bin"),
                false
            ))
        );
        std::env::set_var("NXRS_3DS_SEEDDB", r"E:\seeds.bin");
        assert_eq!(seeddb_path(), Some((PathBuf::from(r"E:\seeds.bin"), true)));
        assert!(
            seeddb().is_err(),
            "an explicit seeddb that does not exist is refused"
        );
        std::env::remove_var("NXRS_3DS_SEEDDB");
        std::env::set_var("NXRS_DATA_DIR", "  ");
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let expected = PathBuf::from(local)
                .join("nxrs")
                .join("keys")
                .join("seeddb.bin");
            assert_eq!(seeddb_path(), Some((expected, false)));
        }
        for (k, v) in saved {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}
