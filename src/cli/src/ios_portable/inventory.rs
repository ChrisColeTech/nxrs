//! Unlike the optional native inventory, every file must be readable and representable.
use crate::ios_folder::{checksum_line, digest_checked, CHECKSUMS};
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

type Files = BTreeMap<String, (u64, String)>;

fn mach_o(prefix: &[u8]) -> bool {
    let Some(magic) = prefix.first_chunk::<4>() else {
        return false;
    };
    [u32::from_be_bytes(*magic), u32::from_le_bytes(*magic)]
        .iter()
        .any(|&m| matches!(m, 0xfeedface | 0xfeedfacf | 0xcafebabe | 0xcafebabf))
}

pub(super) fn collect(root: &Path) -> Result<Files> {
    let mut files = Files::new();
    let mut dirs = vec![(String::new(), root.to_owned())];
    while let Some((prefix, dir)) = dirs.pop() {
        for entry in fs::read_dir(&dir).with_context(|| format!("listing {}", dir.display()))? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("non-UTF-8 export path"))?;
            ensure!(
                !name.contains('\\') && !name.chars().any(char::is_control),
                "Invalid export path: {name:?}"
            );
            let rel = format!("{prefix}{name}");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push((format!("{rel}/"), entry.path()));
                continue;
            }
            ensure!(kind.is_file(), "Not a regular file: {rel}");
            ensure!(
                rel != CHECKSUMS && rel != "game.json",
                "Unexpected file: {rel}"
            );
            let digest = digest_checked(&entry.path(), |head| {
                ensure!(
                    !mach_o(head) && !name.to_ascii_lowercase().ends_with(".dylib"),
                    "Native code in portable export: {rel}"
                );
                Ok(())
            })?;
            ensure!(digest.0 == entry.metadata()?.len(), "Short read: {rel}");
            files.insert(rel, digest);
        }
    }
    ensure!(!files.is_empty(), "Empty portable inventory");
    Ok(files)
}

pub(super) fn write(folder: &Path, files: &Files) -> Result<usize> {
    ensure!(!files.is_empty(), "Empty portable inventory");
    let text: String = files
        .iter()
        .map(|(rel, (_, sha))| checksum_line(sha, rel))
        .collect();
    let path = folder.join(CHECKSUMS);
    fs::write(&path, &text)?;
    ensure!(
        fs::read_to_string(path)? == text,
        "Failed to read back {CHECKSUMS}"
    );
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_empty_inventory_or_silent_omissions() {
        let root = std::env::temp_dir().join(format!("nxrs-inventory-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        assert!(collect(&root).is_err());
        assert!(write(&root, &Files::new()).is_err());
        assert!(!root.join(CHECKSUMS).exists());
        fs::write(root.join(".asset"), b"data").unwrap();
        assert_eq!(collect(&root).unwrap()[".asset"].0, 4);
        assert!(collect(&root.join(".asset")).is_err());
        #[cfg(unix)]
        {
            let invalid = root.join("bad\nrow");
            fs::write(&invalid, b"data").unwrap();
            assert!(collect(&root).is_err());
            fs::remove_file(invalid).unwrap();
            std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
            assert!(collect(&root).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
