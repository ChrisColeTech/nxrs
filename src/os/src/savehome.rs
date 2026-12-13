//! Where a game's save root is (SAVE-HOME, docs/waves/SAVE-HOME.md).
//!
//! `NXOS_SAVE` when set (tests, the harness): that folder, exactly. Otherwise `<data folder>/save` on Windows and
//! Linux, as ever, and on macOS a per-user folder a rebuild never touches (a macOS build is a `.app` that
//! `nxrs-build` replaces whole):
//!
//! ```text
//! <home>/games/<program id>/save
//! <home>         NXRS_DATA_DIR when set, else $HOME/Library/Application Support/nxrs (the launcher's data folder)
//! <program id>   16 lowercase hex digits, from <data folder>/exefs/main.npdm
//! ```
//!
//! nxnative keeps a Mac app's save in `~/Library/Application Support/nxnative/<title ID>/save` (`dm/mac/launcher.c`);
//! this is the same shape under nxrs's own data folder. Each program of a multi-program application has its own
//! id and so its own save, as each has its own data folder. A build without an id keeps its save in the data folder.
//!
//! A save still inside the build is moved out the first time (`migrate`): copied, compared byte for byte, and only
//! then retired by a rename in place. Nothing is deleted and nothing is overwritten; two saves that differ are both
//! kept and reported.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The folder of the per-title folders inside the data folder.
pub const GAMES: &str = "games";
/// The save root's name, in the data folder and in a title's home folder.
pub const SAVE: &str = "save";

pub use translator::package::apple::locate as program_paths;

/// The program id in `<data>/exefs/main.npdm` (META -> ACI0 + 0x10).
pub fn program_id(data: &Path) -> Option<u64> {
    let npdm = std::fs::read(data.join("exefs").join("main.npdm")).ok()?;
    if npdm.get(..4)? != b"META" {
        return None;
    }
    let aci = u32::from_le_bytes(npdm.get(0x70..0x74)?.try_into().ok()?) as usize;
    let aci0 = npdm.get(aci..aci.checked_add(0x18)?)?;
    if &aci0[..4] != b"ACI0" {
        return None;
    }
    let id = u64::from_le_bytes(aci0[0x10..0x18].try_into().ok()?);
    (id != 0).then_some(id)
}

/// The data folder all games' homes are under: `data_dir` (`NXRS_DATA_DIR`) when it names one, else
/// `<home>/Library/Application Support/nxrs`. None without either.
pub fn home_root(data_dir: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    if let Some(d) = data_dir.map(str::trim).filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    let home = home.filter(|h| !h.trim().is_empty())?;
    Some(
        Path::new(home)
            .join("Library")
            .join("Application Support")
            .join("nxrs"),
    )
}

/// A program's save root under the data folder `root`.
pub fn home_save(root: &Path, id: u64) -> PathBuf {
    root.join(GAMES).join(format!("{id:016x}")).join(SAVE)
}

/// Where the save root is, before anything is moved.
#[derive(Debug, PartialEq, Eq)]
pub enum Place {
    /// `NXOS_SAVE`: used as it is
    Given(PathBuf),
    /// the data folder's `save` (Windows, Linux; macOS when there is no id or no home: `why`)
    InBuild { save: PathBuf, why: Option<String> },
    /// the per-user place (macOS); `old` is the data folder's `save`, to migrate
    Home { save: PathBuf, old: PathBuf },
}

/// The rule, with everything it depends on given (`resolve` reads the process's).
pub fn place(given: Option<PathBuf>, per_user: bool, root: Option<PathBuf>, data: &Path) -> Place {
    if let Some(g) = given {
        return Place::Given(g);
    }
    let old = data.join(SAVE);
    if !per_user {
        return Place::InBuild {
            save: old,
            why: None,
        };
    }
    let Some(root) = root else {
        return Place::InBuild {
            save: old,
            why: Some("neither NXRS_DATA_DIR nor HOME names a folder".into()),
        };
    };
    match program_id(data) {
        Some(id) => Place::Home {
            save: home_save(&root, id),
            old,
        },
        None => Place::InBuild {
            save: old,
            why: Some(format!(
                "{} names no program id",
                data.join("exefs").join("main.npdm").display()
            )),
        },
    }
}

/// The regular files under `root` (relative path -> size) and its folders. A link is refused: a save has none,
/// and following one could copy or compare something else.
fn tree(root: &Path) -> std::io::Result<(BTreeMap<PathBuf, u64>, Vec<PathBuf>)> {
    fn walk(
        root: &Path,
        rel: &Path,
        files: &mut BTreeMap<PathBuf, u64>,
        dirs: &mut Vec<PathBuf>,
    ) -> std::io::Result<()> {
        for e in std::fs::read_dir(root.join(rel))? {
            let e = e?;
            let r = rel.join(e.file_name());
            let m = std::fs::symlink_metadata(e.path())?;
            if m.file_type().is_symlink() {
                return Err(std::io::Error::other(format!(
                    "{} is a link",
                    e.path().display()
                )));
            } else if m.is_dir() {
                dirs.push(r.clone());
                walk(root, &r, files, dirs)?;
            } else {
                files.insert(r, m.len());
            }
        }
        Ok(())
    }
    let (mut files, mut dirs) = (BTreeMap::new(), Vec::new());
    walk(root, Path::new(""), &mut files, &mut dirs)?;
    Ok((files, dirs))
}

/// Whether a folder holds at least one regular file at any depth (a missing folder holds none).
pub fn has_save(dir: &Path) -> bool {
    dir.is_dir() && tree(dir).map(|(f, _)| !f.is_empty()).unwrap_or(true)
}

/// The first difference between two folders' files (names, sizes, bytes), None when they are the same.
fn difference(a: &Path, b: &Path) -> std::io::Result<Option<String>> {
    let ((fa, _), (fb, _)) = (tree(a)?, tree(b)?);
    for (rel, size) in &fa {
        match fb.get(rel) {
            None => {
                return Ok(Some(format!(
                    "{} is only in {}",
                    rel.display(),
                    a.display()
                )))
            }
            Some(s) if s != size => {
                return Ok(Some(format!(
                    "{} is {size} bytes in {} and {s} in {}",
                    rel.display(),
                    a.display(),
                    b.display()
                )))
            }
            Some(_) if std::fs::read(a.join(rel))? != std::fs::read(b.join(rel))? => {
                return Ok(Some(format!(
                    "{} has other bytes in {}",
                    rel.display(),
                    b.display()
                )))
            }
            Some(_) => {}
        }
    }
    Ok(fb
        .keys()
        .find(|rel| !fa.contains_key(*rel))
        .map(|rel| format!("{} is only in {}", rel.display(), b.display())))
}

/// (files, bytes) of a folder.
fn count(dir: &Path) -> (usize, u64) {
    tree(dir)
        .map(|(f, _)| (f.len(), f.values().sum()))
        .unwrap_or((0, 0))
}

/// Copies `from` to the new folder `to` (folders, files with their bytes flushed and their modification times).
fn copy_out(from: &Path, to: &Path) -> std::io::Result<()> {
    let (files, dirs) = tree(from)?;
    std::fs::create_dir(to)?;
    for d in &dirs {
        std::fs::create_dir_all(to.join(d))?;
    }
    for rel in files.keys() {
        std::fs::copy(from.join(rel), to.join(rel))?;
        let f = std::fs::OpenOptions::new().write(true).open(to.join(rel))?;
        if let Ok(t) = std::fs::metadata(from.join(rel)).and_then(|m| m.modified()) {
            let _ = f.set_modified(t);
        }
        f.sync_all()?;
    }
    Ok(())
}

/// Removes a folder tree that holds no file: folders only (`remove_dir` refuses anything else).
fn remove_empty_tree(dir: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        remove_empty_tree(&e?.path())?;
    }
    std::fs::remove_dir(dir)
}

/// What `migrate` found and did.
#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    /// the build holds no save: nothing to do
    Nothing,
    /// the build's save is now the home's; the build's was renamed to `retired` (None: the rename failed, `why`)
    Out {
        files: usize,
        bytes: u64,
        retired: Option<PathBuf>,
        why: Option<String>,
    },
    /// both held the same save; the build's was renamed to `retired`
    Same {
        files: usize,
        bytes: u64,
        retired: Option<PathBuf>,
        why: Option<String>,
    },
    /// both hold a save and they differ: neither was touched
    Both {
        old: (usize, u64),
        new: (usize, u64),
        first: String,
    },
    /// the copy or its check failed: the build's save is untouched and stays the one in use
    Failed(String),
}

/// Renames the build's save to `save.moved-<stamp>` beside itself, with a note of where it went.
fn retire(old: &Path, new: &Path, stamp: &str) -> Result<PathBuf, String> {
    let mut to = old.with_file_name(format!("{SAVE}.moved-{stamp}"));
    let mut n = 1;
    while to.exists() {
        n += 1;
        to = old.with_file_name(format!("{SAVE}.moved-{stamp}-{n}"));
    }
    std::fs::rename(old, &to)
        .map_err(|e| format!("renaming {} to {}: {e}", old.display(), to.display()))?;
    let note = format!(
        "This game's save is no longer in the build: it is in\n  {}\nwhich a rebuild does not touch. The folder beside this note,\n  {}\nis the save as it was in the build when it was moved (nothing was deleted). It is not read any more.\nTo undo: quit the game, rename that folder back to \"{SAVE}\" and move the folder named first away.\n",
        new.display(),
        to.display()
    );
    let name = to
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let _ = std::fs::write(to.with_file_name(format!("{name}.txt")), note);
    Ok(to)
}

/// Moves a save inside the build (`old`) to the home (`new`): only when `new` holds no file; copied beside `new`,
/// compared, renamed into place, and only then `old` is renamed aside. Nothing is deleted but the engine's own
/// unfinished copy and empty folders.
pub fn migrate(old: &Path, new: &Path, stamp: &str) -> Moved {
    if !has_save(old) {
        return Moved::Nothing;
    }
    let retired = |r: Result<PathBuf, String>| match r {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e)),
    };
    if has_save(new) {
        return match difference(old, new) {
            Ok(None) => {
                let (files, bytes) = count(new);
                let (retired, why) = retired(retire(old, new, stamp));
                Moved::Same {
                    files,
                    bytes,
                    retired,
                    why,
                }
            }
            Ok(Some(first)) => Moved::Both {
                old: count(old),
                new: count(new),
                first,
            },
            Err(e) => Moved::Both {
                old: count(old),
                new: count(new),
                first: format!("they could not be compared: {e}"),
            },
        };
    }
    let Some(parent) = new.parent() else {
        return Moved::Failed(format!("{} has no folder above it", new.display()));
    };
    let incoming = parent.join(format!("{SAVE}.incoming-{}", std::process::id()));
    let copied = (|| -> Result<(), String> {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("creating {}: {e}", parent.display()))?;
        // an unfinished copy of an earlier start (the save it was copied from is still in the build)
        for e in std::fs::read_dir(parent)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            if e.file_name()
                .to_string_lossy()
                .starts_with(&format!("{SAVE}.incoming-"))
            {
                std::fs::remove_dir_all(e.path())
                    .map_err(|x| format!("removing {}: {x}", e.path().display()))?;
            }
        }
        copy_out(old, &incoming).map_err(|e| format!("copying to {}: {e}", incoming.display()))?;
        match difference(old, &incoming).map_err(|e| format!("comparing the copy: {e}"))? {
            Some(d) => return Err(format!("the copy is not the save ({d})")),
            None => {}
        }
        if new.exists() {
            remove_empty_tree(new)
                .map_err(|e| format!("removing the empty {}: {e}", new.display()))?;
        }
        std::fs::rename(&incoming, new)
            .map_err(|e| format!("renaming {} to {}: {e}", incoming.display(), new.display()))
    })();
    if let Err(e) = copied {
        if incoming.exists() {
            let _ = std::fs::remove_dir_all(&incoming);
        }
        return Moved::Failed(e);
    }
    let (files, bytes) = count(new);
    let (retired, why) = retired(retire(old, new, stamp));
    Moved::Out {
        files,
        bytes,
        retired,
        why,
    }
}

/// `YYYYMMDD-HHMMSS` (UTC) of a time in seconds since 1970.
pub fn stamp(secs: u64) -> String {
    let (days, rem) = (secs / 86400, secs % 86400);
    // civil date from days (Howard Hinnant's algorithm)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The save root of the game whose data folder is `data`, for this run: decided (`place`), a save inside the
/// build moved out (`migrate`), and said in the log. Windows and Linux: `NXOS_SAVE`, else `<data>/save`, nothing
/// logged, as before.
pub fn resolve(data: &Path) -> PathBuf {
    let given = std::env::var("NXOS_SAVE").map(PathBuf::from).ok();
    let root = home_root(
        std::env::var("NXRS_DATA_DIR").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    );
    match place(given, cfg!(target_vendor = "apple"), root, data) {
        Place::Given(save) => save,
        Place::InBuild { save, why } => {
            if let Some(why) = why {
                crate::log!("save: {} (inside the build: {why})", save.display());
            }
            save
        }
        Place::Home { save, old } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            settle(migrate(&old, &save, &stamp(now)), old, save)
        }
    }
}

/// The folder to use after `migrate`, with its log lines.
fn settle(moved: Moved, old: PathBuf, save: PathBuf) -> PathBuf {
    let aside = |retired: &Option<PathBuf>, why: &Option<String>| match (retired, why) {
        (Some(r), _) => format!("the build's copy is kept as {}", r.display()),
        (None, Some(e)) => {
            format!("[RED] the build's copy could not be renamed aside ({e}); it is no longer read")
        }
        (None, None) => String::new(),
    };
    match moved {
        Moved::Nothing => crate::log!("save: {}", save.display()),
        Moved::Out { files, bytes, retired, why } => crate::log!(
            "save: moved out of the build: {} -> {} ({files} files, {bytes} bytes, compared byte for byte); {}",
            old.display(),
            save.display(),
            aside(&retired, &why)
        ),
        Moved::Same { files, bytes, retired, why } => crate::log!(
            "save: {} is the same as {} ({files} files, {bytes} bytes); using the latter; {}",
            old.display(),
            save.display(),
            aside(&retired, &why)
        ),
        Moved::Both { old: o, new: n, first } => crate::log!(
            "[RED] save: two saves that differ: {} ({} files, {} bytes) and {} ({} files, {} bytes); the first difference: {first}. Using {}; the one in the build is left as it is (nothing was moved, merged or deleted). Keep the one you want: move the other away",
            old.display(), o.0, o.1, save.display(), n.0, n.1, save.display()
        ),
        Moved::Failed(e) => {
            crate::log!(
                "[RED] save: could not move {} to {}: {e}. Using the save inside the build for this run",
                old.display(),
                save.display()
            );
            return old;
        }
    }
    save
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nxos-savehome-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A data folder whose `exefs/main.npdm` names `id` (META, the ACI0 offset at 0x70, the id at ACI0 + 0x10).
    fn data_with_id(dir: &Path, name: &str, id: u64) -> PathBuf {
        let data = dir.join(name);
        fs::create_dir_all(data.join("exefs")).unwrap();
        let mut npdm = vec![0u8; 0x80];
        npdm[..4].copy_from_slice(b"META");
        npdm[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
        npdm.extend_from_slice(b"ACI0");
        npdm.extend_from_slice(&[0; 12]);
        npdm.extend_from_slice(&id.to_le_bytes());
        fs::write(data.join("exefs/main.npdm"), npdm).unwrap();
        data
    }

    /// A save as a game leaves it: a committed user folder, its work folder, a marker, an empty folder.
    fn write_save(save: &Path, byte: u8) {
        fs::create_dir_all(save.join("user1/sub")).unwrap();
        fs::create_dir_all(save.join("user1.work")).unwrap();
        fs::create_dir_all(save.join("cache0")).unwrap();
        fs::write(save.join("user1/a.dat"), [byte; 1000]).unwrap();
        fs::write(save.join("user1/sub/b.dat"), [byte, 2, 3]).unwrap();
        fs::write(save.join("user1.work/a.dat"), [byte; 1000]).unwrap();
        fs::write(save.join("user2.registered"), b"").unwrap();
    }

    fn listing(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let (files, _) = tree(dir).unwrap();
        files
            .keys()
            .map(|r| (r.clone(), fs::read(dir.join(r)).unwrap()))
            .collect()
    }

    /// The id is read from main.npdm; a folder without one, a file that is not an NPDM, or a cut one gives none.
    #[test]
    fn the_program_id_comes_from_the_npdm() {
        let d = tmp("id");
        let data = data_with_id(&d, "Game_data", 0x0100_ea80_032e_a000);
        assert_eq!(program_id(&data), Some(0x0100_ea80_032e_a000));
        assert_eq!(program_id(&d.join("none_data")), None);
        fs::write(data.join("exefs/main.npdm"), b"METAshort").unwrap();
        assert_eq!(program_id(&data), None);
        fs::write(data.join("exefs/main.npdm"), [0u8; 0x100]).unwrap();
        assert_eq!(program_id(&data), None);
        let _ = fs::remove_dir_all(&d);
    }

    /// NXRS_DATA_DIR wins over HOME; without either there is no home; the default is Application Support/nxrs.
    #[test]
    fn the_home_is_the_data_folder_or_application_support() {
        assert_eq!(
            home_root(Some("/d"), Some("/Users/p")),
            Some(PathBuf::from("/d"))
        );
        assert_eq!(
            home_root(Some("  "), Some("/Users/p")),
            Some(PathBuf::from("/Users/p/Library/Application Support/nxrs"))
        );
        assert_eq!(
            home_root(None, Some("/Users/p")),
            Some(PathBuf::from("/Users/p/Library/Application Support/nxrs"))
        );
        assert_eq!(home_root(None, None), None);
        assert_eq!(home_root(None, Some("")), None);
        assert_eq!(
            home_save(Path::new("/h"), 0x0100_ea80_032e_a000),
            PathBuf::from("/h/games/0100ea80032ea000/save")
        );
    }

    /// The override wins everywhere; Windows and Linux keep `<data>/save` whatever else is set; macOS takes the
    /// home, keyed by the id, and falls back to the build (with the reason) without an id or a home.
    #[test]
    fn the_place_by_platform_override_and_id() {
        let d = tmp("place");
        let data = data_with_id(&d, "Game_data", 0x0100_ea80_032e_a000);
        let root = Some(d.join("home"));
        let given = Some(PathBuf::from("/x/save"));
        assert_eq!(
            place(given.clone(), true, root.clone(), &data),
            Place::Given("/x/save".into())
        );
        assert_eq!(
            place(given, false, root.clone(), &data),
            Place::Given("/x/save".into())
        );
        assert_eq!(
            place(None, false, root.clone(), &data),
            Place::InBuild {
                save: data.join("save"),
                why: None
            }
        );
        assert_eq!(
            place(None, true, root.clone(), &data),
            Place::Home {
                save: d.join("home/games/0100ea80032ea000/save"),
                old: data.join("save")
            }
        );
        assert!(
            matches!(place(None, true, None, &data), Place::InBuild { save, why: Some(_) } if save == data.join("save"))
        );
        let no_id = d.join("Homebrew_data");
        fs::create_dir_all(&no_id).unwrap();
        assert!(
            matches!(place(None, true, root, &no_id), Place::InBuild { save, why: Some(_) } if save == no_id.join("save"))
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// Program 1 of a multi-program application has its own id (title id + 1) and so its own save folder; two
    /// builds of one title (other names, other folders) share one.
    #[test]
    fn programs_have_their_own_save_and_builds_of_a_title_share_one() {
        let d = tmp("programs");
        let root = Some(d.join("home"));
        let p0 = data_with_id(&d, "Sonic_data", 0x0100_5ea0_1c0f_c000);
        let p1 = data_with_id(&d, "Sonic_p1_data", 0x0100_5ea0_1c0f_c001);
        let other = data_with_id(&d.join("elsewhere"), "Sonic v2_data", 0x0100_5ea0_1c0f_c000);
        let save = |data: &Path| match place(None, true, root.clone(), data) {
            Place::Home { save, .. } => save,
            p => panic!("{p:?}"),
        };
        assert_eq!(save(&p0), d.join("home/games/01005ea01c0fc000/save"));
        assert_eq!(save(&p1), d.join("home/games/01005ea01c0fc001/save"));
        assert_eq!(save(&other), save(&p0));
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 1: no save in the build (missing, or folders only): nothing happens to either side.
    #[test]
    fn no_save_in_the_build_moves_nothing() {
        let d = tmp("m1");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        assert_eq!(migrate(&old, &new, "s"), Moved::Nothing);
        fs::create_dir_all(old.join("user1")).unwrap();
        assert_eq!(migrate(&old, &new, "s"), Moved::Nothing);
        assert!(old.join("user1").is_dir() && !new.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 2: a save in the build and none in the home: the home gets every file and folder, byte for byte; the
    /// build's is renamed aside whole with a note, not deleted; a second start finds nothing to do.
    #[test]
    fn a_save_in_the_build_moves_to_an_empty_home() {
        let d = tmp("m2");
        let (old, new) = (d.join("b/Game_data/save"), d.join("h/games/id/save"));
        write_save(&old, 7);
        let before = listing(&old);
        let got = migrate(&old, &new, "20261211-120000");
        let aside = d.join("b/Game_data/save.moved-20261211-120000");
        assert_eq!(
            got,
            Moved::Out {
                files: 4,
                bytes: 2003,
                retired: Some(aside.clone()),
                why: None
            }
        );
        assert_eq!(listing(&new), before);
        assert_eq!(
            listing(&aside),
            before,
            "the build's save is kept whole under its new name"
        );
        assert!(new.join("cache0").is_dir(), "empty folders come too");
        assert!(!old.exists());
        let note =
            fs::read_to_string(d.join("b/Game_data/save.moved-20261211-120000.txt")).unwrap();
        assert!(note.contains(&new.display().to_string()) && note.contains("To undo"));
        assert!(
            fs::read_dir(d.join("h/games/id")).unwrap().count() == 1,
            "no incoming folder is left"
        );
        assert_eq!(migrate(&old, &new, "20261211-120001"), Moved::Nothing);
        assert_eq!(listing(&new), before);
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 2 with a home that exists but holds only empty folders (a first start made them), and with an
    /// unfinished copy of an earlier start: both give way, the save moves.
    #[test]
    fn an_empty_home_and_an_unfinished_copy_give_way() {
        let d = tmp("m2b");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        write_save(&old, 9);
        fs::create_dir_all(new.join("user1")).unwrap();
        fs::create_dir_all(d.join("h/save.incoming-1")).unwrap();
        fs::write(d.join("h/save.incoming-1/half"), b"x").unwrap();
        let before = listing(&old);
        assert!(matches!(
            migrate(&old, &new, "s"),
            Moved::Out { files: 4, .. }
        ));
        assert_eq!(listing(&new), before);
        assert!(!d.join("h/save.incoming-1").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 3: both hold the same save: nothing is copied, the home's is untouched, the build's is renamed aside.
    #[test]
    fn the_same_save_in_both_retires_the_builds() {
        let d = tmp("m3");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        write_save(&old, 5);
        write_save(&new, 5);
        let before = listing(&new);
        let got = migrate(&old, &new, "s");
        assert_eq!(
            got,
            Moved::Same {
                files: 4,
                bytes: 2003,
                retired: Some(d.join("b/save.moved-s")),
                why: None
            }
        );
        assert_eq!(listing(&new), before);
        assert_eq!(listing(&d.join("b/save.moved-s")), before);
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 4: both hold a save and they differ (other bytes, another size, a file only on one side): neither is
    /// touched, at this start or the next, and the difference is named.
    #[test]
    fn two_saves_that_differ_are_both_kept() {
        let d = tmp("m4");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        write_save(&old, 1);
        write_save(&new, 2);
        let (o, n) = (listing(&old), listing(&new));
        for _ in 0..2 {
            match migrate(&old, &new, "s") {
                Moved::Both {
                    old: oc,
                    new: nc,
                    first,
                } => {
                    assert_eq!((oc, nc), ((4, 2003), (4, 2003)));
                    assert!(first.contains("a.dat"), "{first}");
                }
                m => panic!("{m:?}"),
            }
            assert_eq!((listing(&old), listing(&new)), (o.clone(), n.clone()));
        }
        assert_eq!(
            fs::read_dir(d.join("b")).unwrap().count(),
            1,
            "nothing renamed, no note"
        );
        fs::write(new.join("user1/a.dat"), [1u8; 999]).unwrap();
        assert!(
            matches!(migrate(&old, &new, "s"), Moved::Both { first, .. } if first.contains("bytes in"))
        );
        write_save(&new, 1);
        fs::write(new.join("extra"), b"x").unwrap();
        assert!(
            matches!(migrate(&old, &new, "s"), Moved::Both { first, .. } if first.contains("only in"))
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// Branch 5: the home cannot be made (a file is in the way): the build's save is untouched and is the one
    /// used; no partial copy stays behind.
    #[test]
    fn a_failed_move_leaves_the_builds_save_in_use() {
        let d = tmp("m5");
        let (old, new) = (d.join("b/save"), d.join("h/games/id/save"));
        write_save(&old, 3);
        let before = listing(&old);
        fs::create_dir_all(d.join("h")).unwrap();
        fs::write(d.join("h/games"), b"a file where the folder would be").unwrap();
        let got = migrate(&old, &new, "s");
        assert!(matches!(got, Moved::Failed(_)), "{got:?}");
        assert_eq!(listing(&old), before);
        assert_eq!(settle(got, old.clone(), new.clone()), old);
        assert_eq!(settle(Moved::Nothing, old.clone(), new.clone()), new);
        let _ = fs::remove_dir_all(&d);
    }

    /// A link inside the build's save is not followed: nothing moves, the save stays in use.
    #[cfg(unix)]
    #[test]
    fn a_save_with_a_link_is_not_moved() {
        let d = tmp("m6");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        write_save(&old, 3);
        std::os::unix::fs::symlink(d.join("b"), old.join("user1/link")).unwrap();
        assert!(matches!(migrate(&old, &new, "s"), Moved::Failed(e) if e.contains("is a link")));
        assert!(old.join("user1/a.dat").is_file() && !new.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A second retirement at the same second takes another name instead of meeting the first.
    #[test]
    fn a_retired_folder_is_never_replaced() {
        let d = tmp("m7");
        let (old, new) = (d.join("b/save"), d.join("h/save"));
        write_save(&old, 1);
        assert!(matches!(migrate(&old, &new, "s"), Moved::Out { .. }));
        write_save(&old, 1);
        assert_eq!(
            migrate(&old, &new, "s"),
            Moved::Same {
                files: 4,
                bytes: 2003,
                retired: Some(d.join("b/save.moved-s-2")),
                why: None
            }
        );
        assert!(d.join("b/save.moved-s").is_dir() && d.join("b/save.moved-s-2").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_stamp_is_a_utc_date() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_797_000_000), "20261211-144000");
        assert_eq!(stamp(951_782_400), "20000229-000000");
    }
}
