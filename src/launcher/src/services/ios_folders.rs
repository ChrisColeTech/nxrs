//! iOS game folders on the Games drive (launcher contract v2, "iOS game folders"): the copy of a
//! built folder to the drive, and signing the folders there again. Both run on a thread of their
//! own and say what they do through `Step`s, which the flows drain each frame.

use super::files;
use super::run::run_captured;
use crate::constants::{ios as c, timing, words_ios as w};
use crate::model::fill::fill;
use crate::model::ios_build::{on_drive, resign_args};
use crate::model::path_text::{display, file_name, join};
use std::io::{Read, Write};
use std::time::Duration;

/// What a task on the Games drive says while it runs, and how it ended.
pub enum Step {
    /// bytes copied, bytes in all
    Progress(u64, u64),
    Line(String),
    /// the summary (shown at the end), or why it stopped
    Done(Result<String, String>),
}

/// The game folders in the Games drive folder (`*.nxrsgame`, not a copy still being written).
pub fn folders(games_dir: &str) -> Vec<String> {
    files::list(games_dir)
        .into_iter()
        .filter(|(name, dir)| *dir && name.ends_with(c::FOLDER_SUFFIX) && !name.starts_with('.'))
        .map(|(name, _)| join(games_dir, &name))
        .collect()
}

/// Every file under `dir` but those whose names begin with a dot (a Mac writes `._*` and
/// `.DS_Store` on a drive; they are no part of a game folder): (path below `dir`, bytes).
fn files_of(dir: &str, below: &str, out: &mut Vec<(String, u64)>) {
    for (name, is_dir) in files::list(&join(dir, below)) {
        if name.starts_with('.') {
            continue;
        }
        let rel = if below.is_empty() {
            name
        } else {
            format!("{below}/{name}")
        };
        if is_dir {
            files_of(dir, &rel, out);
        } else {
            out.push((rel.clone(), files::size(&join(dir, &rel))));
        }
    }
}

fn copy_one(from: &str, to: &str, mut moved: impl FnMut(u64)) -> std::io::Result<()> {
    let (mut source, mut target) = (std::fs::File::open(from)?, std::fs::File::create(to)?);
    let mut block = vec![0u8; 1 << 20];
    loop {
        let n = source.read(&mut block)?;
        if n == 0 {
            return target.flush();
        }
        target.write_all(&block[..n])?;
        moved(n as u64);
    }
}

/// Copies the built `folder` into `games_dir`: under `<name>.nxrsgame.part`, the entry's
/// `background` in as `background.jpg`, then renamed over the folder that was there. Returns the
/// folder on the drive.
pub fn copy_to_drive(
    folder: &str,
    games_dir: &str,
    background: &str,
    say: &dyn Fn(Step),
) -> Result<String, String> {
    let target = on_drive(folder, games_dir);
    let part = format!("{target}{}", c::PART_SUFFIX);
    if !files::is_dir(games_dir) {
        return Err(fill(w::DRIVE_MISSING, &[&display(games_dir)]));
    }
    say(Step::Line(fill(
        w::COPYING,
        &[&file_name(folder), &display(games_dir)],
    )));
    let mut list = Vec::new();
    files_of(folder, "", &mut list);
    let total: u64 = list.iter().map(|(_, bytes)| bytes).sum();
    let cannot = |what: &str| fill(w::CANNOT_WRITE, &[&display(what)]);
    files::remove_tree(&part);
    let (mut done, mut last) = (0u64, 0u64);
    for (rel, _) in &list {
        let to = join(&part, rel);
        if !files::make_dir(&crate::model::path_text::parent(&to)) {
            return Err(cannot(&to));
        }
        let moved = |n: u64| {
            done += n;
            // a line every 64 MB is enough for the bar
            if done - last >= 64 << 20 || done == total {
                last = done;
                say(Step::Progress(done, total));
            }
        };
        copy_one(&join(folder, rel), &to, moved).map_err(|e| format!("{}: {e}", cannot(&to)))?;
    }
    if files::is_file(background) {
        files::copy_file(background, &join(&part, c::BACKGROUND)).map_err(|_| cannot(&part))?;
    }
    // Read back before anything that was there is touched: a drive can take a file without an
    // error and hand back other bytes (seen on an exFAT stick, 2026-12-12).
    say(Step::Line(w::READING_BACK.into()));
    for (rel, _) in &list {
        if !same_bytes(&join(folder, rel), &join(&part, rel)) {
            return Err(fill(w::COPY_DIFFERS, &[rel]));
        }
    }
    // the folder that was there is moved aside, not removed, until the new one is in its place
    let old = format!("{target}{}", c::OLD_SUFFIX);
    files::remove_tree(&old);
    if files::exists(&target) && std::fs::rename(&target, &old).is_err() {
        return Err(cannot(&target));
    }
    if let Err(e) = std::fs::rename(&part, &target) {
        let _ = std::fs::rename(&old, &target);
        return Err(format!("{}: {e}", cannot(&target)));
    }
    files::remove_tree(&old);
    Ok(target)
}

/// Two files hold the same bytes (read in blocks; a file that cannot be read is not the same).
pub fn same_bytes(a: &str, b: &str) -> bool {
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let (Ok(n), Ok(m)) = (read_full(&mut a, &mut x), read_full(&mut b, &mut y)) else {
            return false;
        };
        if n != m || x[..n] != y[..m] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
}

/// Reads until the block is full or the file ends: how many bytes.
fn read_full(file: &mut std::fs::File, block: &mut [u8]) -> std::io::Result<usize> {
    let mut have = 0;
    while have < block.len() {
        match file.read(&mut block[have..])? {
            0 => break,
            n => have += n,
        }
    }
    Ok(have)
}

/// `ios-resign` on every game folder of the Games drive with the identity `sha1`. Returns how
/// many were signed; stops at the first the engine refuses, with what it said.
pub fn resign_all(
    nxrs_build: &str,
    env: &[(String, String)],
    games_dir: &str,
    sha1: &str,
    say: &dyn Fn(Step),
) -> Result<usize, String> {
    let found = folders(games_dir);
    if found.is_empty() {
        return Err(fill(w::DRIVE_EMPTY, &[&display(games_dir)]));
    }
    let limit = Duration::from_millis(timing::IOS_RESIGN_MS);
    for folder in &found {
        say(Step::Line(fill(w::RESIGNING, &[&file_name(folder)])));
        match run_captured(nxrs_build, &resign_args(folder, sha1), env, limit) {
            Some((0, _)) => {}
            Some((_, out)) => {
                let why = out.lines().last().unwrap_or_default();
                return Err(fill(w::RESIGN_FAILED, &[&file_name(folder), why]));
            }
            None => return Err(fill(w::RESIGN_FAILED, &[&file_name(folder), w::NO_ANSWER])),
        }
    }
    Ok(found.len())
}
