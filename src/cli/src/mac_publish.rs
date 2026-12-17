//! The signed app selects an immutable cache generation. Never move the
//! published app away first, even when resuming an interrupted exchange.
use anyhow::{ensure, Context, Result};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

fn codesign(path: &Path, args: &[&str]) -> Result<()> {
    let result = std::process::Command::new("/usr/bin/codesign")
        .args(args).arg(path).output()?;
    ensure!(result.status.success(), "codesign {}: {}", path.display(),
            String::from_utf8_lossy(&result.stderr));
    Ok(())
}

pub fn verify(app: &Path) -> Result<()> {
    codesign(app, &["--verify", "--deep", "--strict", "--verbose=2"])
}

pub fn seal(app: &Path, name: &str, base: u64, stems: &[&str]) -> Result<()> {
    ensure!(crate::pipeline::output_name(name) == name && stems.first() == Some(&name), "invalid primary");
    let contents = app.join("Contents");
    fs::write(contents.join("Info.plist"), format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>{name}</string>
<key>CFBundleIdentifier</key><string>com.nxrs.game-{base:016x}</string>
<key>CFBundleName</key><string>{name}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>14.4</string>
<key>NSDisablePersistence</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>NSPrincipalClass</key><string>NSApplication</string>
</dict></plist>"#))?;
    let mac = contents.join("MacOS");
    let sign = |path: &Path| codesign(path, &["--force", "--sign", "-", "--timestamp=none"]);
    for &stem in stems {
        ensure!(crate::pipeline::output_name(stem) == stem, "invalid loader name");
        sign(&mac.join(format!("{stem}_code.dylib")))?;
        if stem != name {
            sign(&mac.join(stem))?;
        }
    }
    sign(app)?;
    verify(app)
}

pub fn directory(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => File::open(path.parent().context("missing parent")?)?.sync_all()?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            ensure!(path.symlink_metadata()?.is_dir(), "not a private directory: {}", path.display());
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

fn rename(from: &Path, to: &Path, flags: u32) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = |p: &Path| CString::new(p.as_os_str().as_bytes());
    let (a, b) = (path(from)?, path(to)?);
    // SAFETY: both paths are live C strings. No delete-first fallback.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), flags) } != 0 {
        return Err(std::io::Error::last_os_error()).context("atomic app publication");
    }
    Ok(())
}

fn identity(p: &Path) -> Result<Option<u64>> {
    match p.symlink_metadata() {
        Ok(m) => {
            ensure!(m.is_dir(), "unexpected bundle path {}", p.display());
            Ok(Some(m.ino()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn idle(app: &Path) -> Result<()> {
    let mut pids = vec![0i32; 4096];
    loop {
        let len = (pids.len() * 4) as i32;
        // SAFETY: buffer capacity is len bytes, PROC_ALL_PIDS returns bytes.
        let bytes = unsafe { libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), len) };
        ensure!(bytes > 0, "cannot enumerate running games");
        if bytes < len {
            pids.truncate(bytes as usize / 4);
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    for pid in pids {
        // SAFETY: libproc writes at most the supplied byte count.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n > 0 {
            use std::os::unix::ffi::OsStrExt;
            let path = Path::new(std::ffi::OsStr::from_bytes(&buf[..n as usize]));
            ensure!(!path.starts_with(app), "close the running game (PID {pid})");
        }
    }
    Ok(())
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub struct Publication {
    _locks: [File; 2],
    pub active: PathBuf,
    pub root: PathBuf,
    pub id: String,
    pub stage: PathBuf,
    old: Option<u64>,
}

impl Drop for Publication {
    fn drop(&mut self) {
        // A parallel fork can briefly retain the open description until exec.
        // Release our build locks explicitly, in reverse acquisition order.
        for f in self._locks.iter().rev() {
            let _ = f.unlock();
        }
    }
}

impl Publication {
    pub fn begin(output: &Path, name: &str, home: &Path) -> Result<Self> {
        Self::resume(output, name, home, verify)
    }

    fn resume(output: &Path, name: &str, home: &Path, verify_active: impl Fn(&Path) -> Result<()>) -> Result<Self> {
        ensure!(crate::pipeline::output_name(name) == name, "unsafe app name");
        let lock = |dir: &Path| -> Result<File> {
            fs::create_dir_all(dir)?;
            ensure!(dir.symlink_metadata()?.is_dir(), "unexpected link at {}", dir.display());
            let f = File::open(dir)?;
            f.try_lock().with_context(|| format!("build or game in use: {}", dir.display()))?;
            Ok(f)
        };
        let locks = [lock(output)?, lock(home)?];
        let output = output.canonicalize()?;
        let active = output.join(format!("{name}.app"));
        idle(&active)?;
        let store = output.join(".nxrs");
        directory(&store)?;
        recover(&active, &store, verify_active)?;
        let old = identity(&active)?;
        let id = format!("{:032x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?.as_nanos());
        let root = store.join(&id);
        fs::DirBuilder::new().mode(0o700).create(&root)?;
        File::open(&store)?.sync_all()?;
        let stage = root.join("candidate.app");
        Ok(Self { _locks: locks, active, root, stage, id, old })
    }

    pub fn publish(&self, verify: impl Fn(&Path) -> Result<()>) -> Result<()> {
        self.exchange(verify, |_| Ok(()))?;
        // The new app is verified and the journal retired: the previous app and every older generation are
        // dead weight (a full copy of the game each). `NXRS_KEEP_ROLLBACK=1` keeps them for debugging.
        if std::env::var_os("NXRS_KEEP_ROLLBACK").is_none() {
            self.prune();
        }
        Ok(())
    }

    /// After a build that failed: removes this generation (a staged copy of the game, its objects and data), so a
    /// failure leaves no full copy behind. Never when the exchange journal exists (recovery may need the
    /// generation's apps), never the generation the active app was published from, and not with
    /// `NXRS_KEEP_ROLLBACK=1`. Best effort.
    pub fn discard(&self) {
        if std::env::var_os("NXRS_KEEP_ROLLBACK").is_some() || !valid_id(&self.id) {
            return;
        }
        let Some(store) = self.root.parent() else { return };
        if store.join("publishing").exists() || store.file_name().is_none_or(|n| n != ".nxrs") {
            return;
        }
        let manifest = self.active.join("Contents/Resources/programs.json");
        let active_id = fs::read(manifest)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|m| m["generation"].as_str().map(str::to_owned));
        if active_id.as_deref() == Some(self.id.as_str()) {
            return;
        }
        let _ = fs::remove_dir_all(&self.root);
    }

    /// Best effort, after a successful publication: removes this generation's `rollback` and every other
    /// generation directory. Never touches the journal, the active app or this generation's other files.
    fn prune(&self) {
        let store = match self.root.parent() {
            Some(s) => s,
            None => return,
        };
        if store.join("publishing").exists() {
            return;
        }
        let _ = fs::remove_dir_all(self.root.join("rollback"));
        let Ok(entries) = fs::read_dir(store) else { return };
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(id) = name.to_str() else { continue };
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir && valid_id(id) && id != self.id {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }

    fn exchange(&self, verify: impl Fn(&Path) -> Result<()>, checkpoint: impl Fn(&str) -> Result<()>) -> Result<()> {
        verify(&self.stage)?;
        idle(&self.active)?;
        ensure!(identity(&self.active)? == self.old, "active app changed during build");
        let store = self.root.parent().context("missing generation store")?;
        let new = identity(&self.stage)?.context("no candidate app")?;
        let record = serde_json::json!({"format":1,"generation":self.id,"old":self.old,
            "new":new,"app":self.active.file_name().and_then(|n| n.to_str())});
        let mut f = File::create_new(self.root.join("transition.json"))?;
        f.write_all(record.to_string().as_bytes())?;
        f.sync_all()?;
        checkpoint("prepared")?;
        File::open(&self.root)?.sync_all()?;
        fs::hard_link(self.root.join("transition.json"), store.join("publishing"))?;
        File::open(store)?.sync_all()?;
        checkpoint("journal")?;
        let mode = if self.old.is_some() { libc::RENAME_SWAP } else { libc::RENAME_EXCL };
        rename(&self.stage, &self.active, mode)?;
        checkpoint("exchanged")?;
        if let Err(err) = verify(&self.active) {
            ensure!(identity(&self.active)? == Some(new) && identity(&self.stage)? == self.old,
                    "publication changed; manual recovery required");
            rename(&self.active, &self.stage, mode)?;
            recover(&self.active, store, verify)?;
            return Err(err.context("verification failed; publication reversed"));
        }
        checkpoint("verified")?;
        // The active signature and manifest were checked just above.
        recover(&self.active, store, |_| Ok(()))
    }
}

fn recover(active: &Path, store: &Path, verify_active: impl Fn(&Path) -> Result<()>) -> Result<()> {
    let journal = store.join("publishing");
    let meta = match journal.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.is_file(), "invalid publication journal");
    let r: serde_json::Value = serde_json::from_slice(&fs::read(&journal)?)?;
    let id = r["generation"].as_str().context("no generation")?;
    ensure!(valid_id(id) && r["format"] == 1 && r["app"].as_str() == active.file_name().and_then(|s| s.to_str()),
            "foreign publication journal");
    let root = store.join(id);
    ensure!(root.symlink_metadata()?.is_dir() && root.join("transition.json").symlink_metadata()?.ino() == meta.ino()
            && meta.nlink() == 2,
            "stale publication journal");
    ensure!(r.get("old").is_some(), "missing previous identity");
    let old: Option<u64> = serde_json::from_value(r["old"].clone())?;
    let new = Some(r["new"].as_u64().context("no candidate identity")?);
    let stage = root.join("candidate.app");
    let rollback = root.join("rollback");
    let current = identity(active)?;
    if current == new {
        // A crash after exchange can precede the post-exchange signature check.
        // Keep both identities and the journal if validation cannot finish.
        verify_active(active)?;
        let m: serde_json::Value = serde_json::from_slice(&fs::read(active.join("Contents/Resources/programs.json"))?)?;
        ensure!(m["generation"] == id, "wrong active generation");
        if old.is_some() && identity(&stage)? == old {
            rename(&stage, &rollback, libc::RENAME_EXCL)?;
        }
        ensure!(identity(&rollback)? == old && identity(&stage)?.is_none(), "rollback mismatch");
    } else {
        ensure!(current == old && identity(&stage)? == new && identity(&rollback)?.is_none(),
                "ambiguous publication; kept both");
    }
    File::open(&root)?.sync_all()?;
    File::open(active.parent().context("missing output")?)?.sync_all()?;
    fs::remove_file(journal)?;
    File::open(store)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_siblings_and_exclusive_launch() -> Result<()> {
        use std::process::Command;
        let root = std::env::temp_dir().canonicalize()?.join(format!("signed-siblings-{}", std::process::id()));
        fs::create_dir(&root)?;
        let app = root.join("Two Programs.app");
        let mac = app.join("Contents/MacOS");
        let resources = app.join("Contents/Resources");
        fs::create_dir_all(&mac)?;
        fs::create_dir(&resources)?;
        fs::write(resources.join("programs.json"), "{}")?;
        let stub = root.join("code.c");
        fs::write(&stub, r#"#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int nxrs_game_main(int argc, char **argv) {
    if (strcmp(getenv("NXRS_NAME"), STEM) || getenv("NXRS_HANDOFF_INDEX")) return 7;
    puts(getenv("NXRT_EXEFS"));
    const char *next = getenv("NEXT_LOADER");
    if (next) {
        char pid[32];
        snprintf(pid, sizeof pid, "%d", getpid());
        char *loader = strdup(next);
        unsetenv("NEXT_LOADER");
        if (getenv("NEXT_INDEX")) setenv("NXRS_HANDOFF_INDEX", getenv("NEXT_INDEX"), 1);
        setenv("NXRS_HANDOFF_PID", pid, 1);
        fflush(stdout);
        pid_t child = fork();
        if (child < 0) return 3;
        if (!child) {
            execl(loader, loader, "--test", "stale", "other", (char *)NULL);
            _exit(4);
        }
        return 0;
    }
    return argc == 1 || (argc == 4 && !strcmp(argv[1], "--test") &&
        !strcmp(argv[2], getenv("NXRS_DATA")) && !strcmp(argv[3], "other")) ? 0 : 2;
}"#)?;
        let clang = crate::cc::find_clang(None)?;
        let stems = ["Two Programs", "Two Programs_p1"];
        for (i, stem) in stems.iter().enumerate() {
            let obj = root.join(format!("obj{i}"));
            fs::create_dir(&obj)?;
            fs::create_dir(resources.join(format!("{stem}_data")))?;
            crate::cc::link_program(&clang, &obj, &mac.join(stem), Some(0x2000+i as u64))?;
            ensure!(Command::new("clang").arg("-dynamiclib").arg(format!("-DSTEM=\"{stem}\"")).arg(&stub).arg("-o")
                .arg(mac.join(format!("{stem}_code.dylib"))).status()?.success(), "link fixture");
        }
        seal(&app, stems[0], 0x2000, &stems)?;
        for index in ["0", "1", "01", "2", "256", "-1", "../", ""] {
            let output = Command::new(mac.join(stems[0]))
                .env("NXRS_DATA_DIR", root.join("home"))
                .env("NEXT_LOADER", mac.join(stems[0])).env("NEXT_INDEX", index).output()?;
            let text = String::from_utf8(output.stdout)?;
            if matches!(index, "0" | "1") {
                let stem = stems[index.parse::<usize>()?];
                assert_eq!(text.lines().count(), 2);
                assert_eq!(text.lines().last().map(PathBuf::from),
                           Some(resources.join(format!("{stem}_data/exefs"))));
                assert!(output.stderr.is_empty());
            } else {
                assert_eq!(text.lines().count(), 1);
                assert!(!output.stderr.is_empty());
            }
        }
        assert!(!Command::new(mac.join(stems[0])).env("NXRS_HANDOFF_INDEX", "1")
            .env("NXRS_DATA_DIR", root.join("home")).output()?.status.success());
        for (from, to) in [(0, 1), (1, 0), (0, 0)] {
            let output = Command::new(mac.join(stems[from]))
                .env("NXRS_DATA_DIR", root.join("home"))
                .env("NEXT_LOADER", mac.join(stems[to])).output()?;
            ensure!(output.status.success() && output.stderr.is_empty(), "{output:?}");
            let expected = [from, to].map(|i| resources.join(format!("{}_data/exefs", stems[i])));
            let text = String::from_utf8(output.stdout)?;
            assert_eq!(text.lines().map(PathBuf::from).collect::<Vec<_>>(), expected);
        }
        for stem in stems {
            let mut run = Command::new(mac.join(stem));
            run.env("NXRS_DATA_DIR", root.join("home")).env("NXRT_EXEFS", "stale");
            for args in [&[][..], &["--test", "old", "other"]] {
                let result = run.args(args).output()?;
                ensure!(result.status.success(), "{result:?}");
                assert_eq!(String::from_utf8(result.stdout)?.trim(),
                    resources.join(format!("{stem}_data/exefs")).to_str().unwrap());
            }
            for path in [root.clone(), root.join("home/games/0000000000002000")] {
                let lock = File::open(path)?;
                lock.try_lock()?;
                assert!(!run.output()?.status.success());
                lock.unlock()?;
            }
        }
        verify(&app)?;
        fs::write(resources.join("programs.json"), "changed")?;
        assert!(verify(&app).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn interruption_on_each_side_of_commit() -> Result<()> {
        for stop in ["prepared", "journal", "exchanged", "verified"] {
            let dir = std::env::temp_dir().canonicalize()?.join(format!("sxsg-cut-{stop}-{}", std::process::id()));
            fs::create_dir(&dir)?;
            let app = dir.join("Game.app");
            fs::create_dir(&app)?;
            fs::write(app.join("player"), "retained")?;
            let p = Publication::begin(&dir, "Game", &dir.join("home"))?;
            let res = p.stage.join("Contents/Resources");
            fs::create_dir_all(&res)?;
            fs::write(res.join("programs.json"), serde_json::json!({"generation":p.id}).to_string())?;
            let rollback = p.root.join("rollback");
            let fail = |phase: &str| {
                if stop == phase {
                    return Err(std::io::Error::from_raw_os_error(libc::ENOSPC).into());
                }
                Ok(())
            };
            assert!(p.exchange(|_| Ok(()), fail).is_err());
            drop(p);
            if matches!(stop, "exchanged" | "verified") {
                assert!(Publication::begin(&dir, "Game", &dir.join("home")).is_err());
                assert!(dir.join(".nxrs/publishing").is_file());
                assert!(!rollback.exists());
            }
            let next = Publication::resume(&dir, "Game", &dir.join("home"), |_| Ok(()))?;
            let prior = if matches!(stop, "exchanged" | "verified") { &rollback } else { &app };
            assert_eq!(fs::read(prior.join("player"))?, b"retained");
            assert!(app.is_dir());
            assert!(!dir.join(".nxrs/publishing").exists());
            drop(next);
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    #[test]
    fn exchange_and_recovery_never_lose_the_last_app() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("nxrs-publish-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let home = dir.join("home");
        let begin = || Publication::begin(&dir, "Game", &home);
        let stage = |p: &Publication| -> Result<()> {
            let resources = p.stage.join("Contents/Resources");
            fs::create_dir_all(&resources)?;
            fs::write(resources.join("programs.json"), serde_json::json!({"generation":p.id}).to_string())?;
            Ok(())
        };
        let first = begin()?;
        assert!(begin().is_err());
        stage(&first)?;
        first.publish(|_| Ok(()))?;
        let before = identity(&first.active)?;
        drop(first);
        let next = begin()?;
        stage(&next)?;
        for fail_at in [&next.stage, &next.active] {
            assert!(next.publish(|p| { ensure!(p != fail_at, "denied signing"); Ok(()) }).is_err());
            assert_eq!(identity(&next.active)?, before);
        }
        drop(next);
        let last = begin()?;
        stage(&last)?;
        last.exchange(|_| Ok(()), |_| Ok(()))?;
        assert_eq!(identity(&last.root.join("rollback"))?, before);
        let store = last.root.parent().unwrap();
        fs::hard_link(last.root.join("transition.json"), store.join("publishing"))?;
        recover(&last.active, store, |_| Ok(()))?;
        fs::copy(last.root.join("transition.json"), store.join("publishing"))?;
        assert!(recover(&last.active, store, |_| Ok(())).is_err());
        fs::write(store.join("publishing"), b"{}")?;
        assert!(recover(&last.active, store, |_| Ok(())).is_err());
        assert_eq!(identity(&last.root.join("rollback"))?, before);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn a_verified_publication_prunes_the_rollback_and_older_generations() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("nxrs-prune-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let home = dir.join("home");
        let mut roots = vec![];
        for _ in 0..3 {
            let p = Publication::begin(&dir, "Game", &home)?;
            let resources = p.stage.join("Contents/Resources");
            fs::create_dir_all(&resources)?;
            fs::write(resources.join("programs.json"), serde_json::json!({"generation":p.id}).to_string())?;
            p.publish(|_| Ok(()))?;
            roots.push(p.root.clone());
            assert!(!p.root.join("rollback").exists());
            assert!(p.active.is_dir() && p.root.join("transition.json").is_file());
        }
        assert!(!roots[0].exists() && !roots[1].exists() && roots[2].is_dir());
        assert!(!dir.join(".nxrs/publishing").exists());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn a_failed_build_removes_its_own_generation_and_nothing_else() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("nxrs-discard-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let home = dir.join("home");
        let stage = |p: &Publication| -> Result<()> {
            let resources = p.stage.join("Contents/Resources");
            fs::create_dir_all(&resources)?;
            fs::write(resources.join("programs.json"), serde_json::json!({"generation":p.id}).to_string())?;
            Ok(())
        };
        let good = Publication::begin(&dir, "Game", &home)?;
        stage(&good)?;
        good.publish(|_| Ok(()))?;
        // the active generation is never discarded
        good.discard();
        assert!(good.root.is_dir() && good.active.is_dir());
        drop(good);
        // a build that fails before the exchange: its generation (a staged copy) goes, the app stays
        let failed = Publication::begin(&dir, "Game", &home)?;
        stage(&failed)?;
        fs::write(failed.root.join("staged-game-data"), "x")?;
        let before = identity(&failed.active)?;
        assert!(failed.publish(|_| anyhow::bail!("denied signing")).is_err());
        failed.discard();
        assert!(!failed.root.exists(), "the failed generation is removed");
        assert_eq!(identity(&failed.active)?, before, "the previous app is intact");
        drop(failed);
        // with a journal present recovery may need the generation: kept
        let held = Publication::begin(&dir, "Game", &home)?;
        fs::write(held.root.parent().unwrap().join("publishing"), "j")?;
        held.discard();
        assert!(held.root.is_dir());
        fs::remove_file(held.root.parent().unwrap().join("publishing"))?;
        drop(held);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
