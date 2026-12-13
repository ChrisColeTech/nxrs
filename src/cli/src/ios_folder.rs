//! The game folder (docs/48 §4.2): the second form of an iOS build, for the mobile launcher.
//!
//! `<name>.nxrsgame/` holds `game.json`, `cover.jpg`, `code/` (the engine as `engine.dylib`, a 32-bit title's
//! module libraries and their table `a32.tsv`), `data/` (what `<name>_data` holds in every other build) and
//! `legal/`. Nothing of it is an app: the launcher reads the code into its own storage, loads `engine.dylib` and
//! calls its entry (`nxrs_mobile.h`, docs/48 §4.3). So no provisioning profile is involved: each code library is
//! signed by itself, with the chosen identity for a device (an unsigned or ad-hoc library does not load there)
//! and ad-hoc for the simulator.
//!
//! `game.json` lists every code file with its size and SHA-256 **after** signing; the launcher checks them as it
//! reads the code in. `ios-resign` signs a folder's libraries again and rewrites those entries.

use crate::ios::{self, Target};
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folder layout's number and the entry's (docs/48 §4.1): raised only when an old reader would be wrong.
pub const FORMAT: u32 = 1;
pub const INTERFACE: u32 = 1;
/// A game folder's name ends with this.
pub const SUFFIX: &str = ".nxrsgame";

/// `--ios-layout`: the app (and a device's `.ipa`), as before, or the game folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    App,
    Folder,
    Portable,
}

impl Layout {
    pub fn parse(s: &str) -> Option<Layout> {
        match s {
            "app" => Some(Layout::App),
            "folder" => Some(Layout::Folder),
            "portable" => Some(Layout::Portable),
            _ => None,
        }
    }
}

/// What an engine library holds (the hosted start's `kind`, `front/src/hosted.rs`).
pub const KIND_PROBE: i32 = 0;
pub const KIND_A32: i32 = 32;

/// Whether the options of a folder build go together, before anything is built: a device folder needs an
/// identity (its libraries would not load unsigned or ad-hoc), and the layout is an iOS build's.
pub fn layout_goes_with(
    layout: Layout,
    target: Option<Target>,
    sign: Option<&str>,
) -> Result<(), String> {
    if layout == Layout::App {
        return Ok(());
    }
    if layout == Layout::Portable {
        if target != Some(Target::Device) {
            return Err("--ios-layout portable requires --target ios".into());
        }
        if sign.is_some_and(|s| !s.eq_ignore_ascii_case("none")) {
            return Err("--ios-layout portable exports data only; omit --sign <sha1>".into());
        }
        return Ok(());
    }
    match target {
        None => Err("--ios-layout folder goes with --target ios or ios-sim".into()),
        Some(Target::Sim) => Ok(()),
        Some(Target::Device) => match sign.filter(|s| !s.eq_ignore_ascii_case("none")) {
            Some(_) => Ok(()),
            None => Err("--ios-layout folder with --target ios needs --sign <sha1>: a device loads a game folder's code only when it is signed by the same team as the launcher (unsigned and ad-hoc libraries are refused); nxrs-build ios-identities lists the identities".into()),
        },
    }
}

/// The engine library's entry file: `nxrs_mobile_start` (docs/48 §4.3) enters the hosted start with what this
/// library holds. `nxrs_mobile_interface` and `nxrs_mobile_stop` are the engine's own.
pub fn entry_c(kind: i32) -> String {
    format!(
        "#include <stdint.h>\n\
         int32_t nxfront_hosted_start(const void *host, int kind);\n\
         __attribute__((visibility(\"default\"))) int32_t nxrs_mobile_start(const void *host) {{ return nxfront_hosted_start(host, {kind}); }}\n"
    )
}

/// The three names an engine library exports, and nothing else.
pub const EXPORTS: &[&str] = &[
    "_nxrs_mobile_interface",
    "_nxrs_mobile_start",
    "_nxrs_mobile_stop",
];

/// Links `engine.dylib`: the entry file and the engine's static library, exporting the entry's three names.
pub fn link_engine(t: Target, kind: i32, work: &Path, out: &Path) -> Result<()> {
    let (clang, sdk) = ios::toolchain(t)?;
    let engine = ios::find_engine(t)?;
    std::fs::create_dir_all(work)?;
    let entry = work.join("nxrs_mobile_entry.c");
    crate::write_if_changed(&entry, entry_c(kind).as_bytes())?;
    let mut cmd = Command::new(&clang);
    cmd.arg("-target")
        .arg(t.triple())
        .arg("-isysroot")
        .arg(&sdk)
        .arg("-mcpu=apple-m1")
        .arg("-O1")
        .arg("-dynamiclib")
        .arg("-install_name")
        .arg("@rpath/engine.dylib");
    for name in EXPORTS {
        cmd.arg(format!("-Wl,-u,{name}"));
        cmd.arg(format!("-Wl,-exported_symbol,{name}"));
    }
    cmd.arg(&entry).arg(&engine).args(ios::LIBS);
    for f in ios::FRAMEWORKS {
        cmd.arg("-framework").arg(f);
    }
    cmd.arg("-o").arg(out);
    ios::run(&mut cmd, "the engine library's link")?;
    Ok(())
}

/// Who signs a folder's code.
pub enum Signer<'a> {
    /// the simulator: ad-hoc
    AdHoc,
    /// a device: exactly this identity
    Identity(&'a crate::iosident::Identity),
}

/// The identity `--sign <sha1>` names, from the keychain, or why nothing can be signed with it.
pub fn identity(sha1: &str) -> Result<crate::iosident::Identity> {
    let now = now();
    let keychain = crate::iosident::keychain()
        .map_err(|e| anyhow!("the keychain could not be read ({e}): nothing was signed"))?;
    ios::pick_identity(&keychain, sha1, &now).cloned()
}

fn now() -> String {
    crate::iosident::utc(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

/// Signs one code library where it lies, and reads the team back for an identity.
pub fn sign_code(lib: &Path, signer: &Signer) -> Result<()> {
    let _ = Command::new("xattr").arg("-c").arg(lib).status();
    let who = match signer {
        Signer::AdHoc => "-".to_string(),
        Signer::Identity(i) => i.sha1.clone(),
    };
    ios::run(
        Command::new("codesign")
            .args(["--force", "--sign", &who])
            .arg(lib),
        "codesign (a game folder's code library)",
    )?;
    if let Signer::Identity(i) = signer {
        let shown = Command::new("codesign").arg("-dv").arg(lib).output()?;
        let shown = String::from_utf8_lossy(&shown.stderr).into_owned();
        let team = shown
            .lines()
            .find_map(|l| l.strip_prefix("TeamIdentifier="))
            .unwrap_or_default();
        if team != i.team_id {
            bail!(
                "{}: the signed library's team reads back as {team:?}, not {}",
                lib.display(),
                i.team_id
            );
        }
    }
    Ok(())
}

/// A file's size and SHA-256 (lower-case hex), read in blocks.
pub fn digest(path: &Path) -> Result<(u64, String)> {
    digest_checked(path, |_| Ok(()))
}

/// Inspect the file prefix during hashing, without opening every RomFS file twice.
pub fn digest_checked(path: &Path, check: impl FnOnce(&[u8]) -> Result<()>) -> Result<(u64, String)> {
    let mut f = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    let mut prefix = Vec::with_capacity(8);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        prefix.extend_from_slice(&buf[..n.min(8 - prefix.len())]);
        h.update(&buf[..n]);
        bytes += n as u64;
    }
    check(&prefix)?;
    Ok((bytes, format!("{:x}", h.finalize())))
}

/// The files of `dir` and below, relative to `base` with `/`, sorted; names beginning with `.` are not part of a
/// folder (a Mac writes `._*` and `.DS_Store` on exFAT).
pub fn files_under(dir: &Path, base: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push((rel.to_string_lossy().replace('\\', "/"), p));
            }
        }
    }
    out.sort();
    out
}

/// Removes what a Mac leaves in a folder that is no part of it (`._*`, `.DS_Store`); returns how many.
pub fn remove_dot_files(dir: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                stack.push(p);
            } else if name.starts_with("._") || name == ".DS_Store" {
                n += std::fs::remove_file(&p).is_ok() as usize;
            }
        }
    }
    n
}

/// What `game.json` says besides what is read off the folder itself.
pub struct Meta<'a> {
    pub title: &'a str,
    pub title_id: u64,
    pub version: &'a str,
    pub name: &'a str,
    /// "a32" (a 32-bit title: its modules beside the engine) or "probe"
    pub arch: &'a str,
    pub update: Option<String>,
    pub dlc: Vec<String>,
}

/// The add-on content installed in a data folder, as `game.json` names it: `<title id> <version>` for every
/// line `<id16> <version> …` of its `dlc.manifest` (none when there is no manifest).
pub fn dlc_of(data: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(data.join("dlc.manifest")) else {
        return vec![];
    };
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let (id, version) = (words.next()?, words.next()?);
            let ok = id.len() == 16
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && !version.is_empty()
                && version.bytes().all(|b| b.is_ascii_digit());
            ok.then(|| format!("{} {version}", id.to_ascii_lowercase()))
        })
        .collect()
}

/// The `code` entries of a folder: every file of `code/`, with its size and SHA-256 as it is now.
fn code_entries(folder: &Path) -> Result<Vec<serde_json::Value>> {
    files_under(&folder.join("code"), folder)
        .into_iter()
        .map(|(rel, path)| {
            let (bytes, sha) = digest(&path)?;
            Ok(serde_json::json!({"path": rel, "bytes": bytes, "sha256": sha}))
        })
        .collect()
}

fn signing_json(signer: &Signer) -> serde_json::Value {
    match signer {
        Signer::AdHoc => serde_json::Value::Null,
        Signer::Identity(i) => {
            serde_json::json!({"teamId": i.team_id, "teamName": i.team_name, "notAfter": i.not_after})
        }
    }
}

/// `game.json` of a finished folder (docs/48 §4.2), from the files as they lie.
pub fn game_json(t: Target, folder: &Path, m: &Meta, signer: &Signer) -> Result<String> {
    let data: Vec<(String, PathBuf)> = files_under(&folder.join("data"), folder);
    let data_bytes: u64 = data
        .iter()
        .map(|(_, p)| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let mut v = metadata(t, folder, m, data_bytes, data.len());
    v["format"] = FORMAT.into();
    v["interface"] = INTERFACE.into();
    v["entry"] = "code/engine.dylib".into();
    v["code"] = code_entries(folder)?.into();
    v["signing"] = signing_json(signer);
    Ok(serde_json::to_string_pretty(&v)? + "\n")
}

/// Title and data fields shared by native and standalone game folders.
pub fn metadata(t: Target, folder: &Path, m: &Meta, bytes: u64, files: usize) -> serde_json::Value {
    let has = |f: &str| folder.join(f).is_file();
    serde_json::json!({
        "title": m.title,
        "titleId": format!("{:016x}", m.title_id),
        "version": m.version,
        "name": m.name,
        "platform": t.folder(),
        "arch": m.arch,
        "minimumOS": ios::IOS_MIN,
        "built": now(),
        "builder": format!("nxrs-build {}", env!("CARGO_PKG_VERSION")),
        "data": {"path": "data", "bytes": bytes, "files": files},
        "update": m.update,
        "dlc": if m.dlc.is_empty() { dlc_of(&folder.join("data")) } else { m.dlc.clone() },
        "artwork": {
            "cover": has("cover.jpg").then_some("cover.jpg"),
            "background": has("background.jpg").then_some("background.jpg"),
        },
    })
}

/// The symbols of a library the loader does not need are removed (`strip -x`: local symbols; the exported names
/// stay, the module tables the engine looks up among them). Returns the bytes before and after.
pub fn strip_local(lib: &Path) -> Result<(u64, u64)> {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let before = size(lib);
    ios::run(
        Command::new("xcrun").args(["strip", "-x"]).arg(lib),
        "strip -x",
    )?;
    Ok((before, size(lib)))
}

pub fn cover_and_notices(folder: &Path) -> Result<()> {
    let icon = folder.join("data").join("icon_AmericanEnglish.dat");
    if icon.try_exists()? {
        std::fs::copy(&icon, folder.join("cover.jpg"))?;
    }
    ios::copy_legal(&folder.join("legal"))
}

/// Finishes a folder whose `code/` and `data/` are in place: the cover (the title's own icon), the notices, the
/// libraries stripped and signed, what a Mac left removed, then `game.json`. `say` gets a line per step.
pub fn finish(
    t: Target,
    folder: &Path,
    m: &Meta,
    signer: &Signer,
    say: &dyn Fn(&str),
) -> Result<PathBuf> {
    cover_and_notices(folder)?;
    for (rel, path) in files_under(&folder.join("code"), folder) {
        if path.extension().is_some_and(|x| x == "dylib") {
            let (before, after) = strip_local(&path)?;
            say(&format!(
                "  {rel}: {:.1} MB, {:.1} MB without its local symbols",
                before as f64 / 1e6,
                after as f64 / 1e6
            ));
            sign_code(&path, signer)?;
        }
    }
    let removed = remove_dot_files(folder);
    if removed > 0 {
        say(&format!("  {removed} dot file(s) removed from the folder"));
    }
    let json = folder.join("game.json");
    std::fs::write(&json, game_json(t, folder, m, signer)?)?;
    let n = write_checksums(folder)?;
    say(&format!("  {CHECKSUMS}: {n} files"));
    Ok(json)
}

/// The optional list of every file's SHA-256 (docs/48 §4.2): what a copy of the folder is verified against, on
/// the Mac (`shasum -a 256 -c checksums.sha256` in the folder) and by the launcher (Verify game files).
pub const CHECKSUMS: &str = "checksums.sha256";

pub fn checksum_line(sha: &str, rel: &str) -> String {
    format!("{sha}  ./{rel}\n")
}

/// Writes `checksums.sha256`: one `shasum` line per file of the folder but itself, sorted by path, taken after
/// signing and after `game.json` is written. Returns how many files it lists.
pub fn write_checksums(folder: &Path) -> Result<usize> {
    let mut text = String::new();
    let mut n = 0;
    for (rel, path) in files_under(folder, folder) {
        if rel == CHECKSUMS {
            continue;
        }
        text.push_str(&checksum_line(&digest(&path)?.1, &rel));
        n += 1;
    }
    std::fs::write(folder.join(CHECKSUMS), text)?;
    Ok(n)
}

/// After some files changed (signing again): their lines of an existing `checksums.sha256` replaced, every
/// other line kept; a folder without the list gets none (its data would have to be read whole).
pub fn refresh_checksums(folder: &Path, changed: &[String]) -> Result<bool> {
    let list = folder.join(CHECKSUMS);
    let Ok(text) = std::fs::read_to_string(&list) else {
        return Ok(false);
    };
    let mut out = String::new();
    for line in text.lines() {
        let rel = line.get(66..).map(|p| p.trim_start_matches("./"));
        match rel.filter(|r| changed.iter().any(|c| c == r)) {
            Some(rel) => out.push_str(&checksum_line(&digest(&folder.join(rel))?.1, rel)),
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    std::fs::write(&list, out)?;
    Ok(true)
}

/// `build.json` beside a game folder.
pub fn build_json(t: Target, folder: &Path, m: &Meta, signer: &Signer) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "contract": crate::CONTRACT,
        "target": t.folder(),
        "triple": t.triple(),
        "minimum_ios": ios::IOS_MIN,
        "layout": "folder",
        "folder": folder.display().to_string(),
        "game_json": folder.join("game.json").display().to_string(),
        "name": m.title,
        "version": m.version,
        "signature": match signer {
            Signer::AdHoc => serde_json::json!("ad-hoc (no identity)"),
            Signer::Identity(i) => serde_json::json!({"identity": i.sha1, "teamId": i.team_id, "teamName": i.team_name}),
        },
    }))
    .unwrap_or_default()
        + "\n"
}

/// `nxrs-build ios-resign <folder> --sign <sha1>`: a device folder's libraries signed again (a renewed
/// certificate) without rebuilding; `game.json`'s `code` hashes and `signing` rewritten, every other key kept.
pub fn resign(folder: &Path, sha1: &str) -> Result<Vec<String>> {
    let json = folder.join("game.json");
    let text =
        std::fs::read_to_string(&json).with_context(|| format!("reading {}", json.display()))?;
    let mut v: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("{}: not a game.json", json.display()))?;
    if v["format"].as_u64() != Some(FORMAT as u64) {
        bail!(
            "{}: folder format {} (this nxrs-build writes and signs format {FORMAT})",
            json.display(),
            v["format"]
        );
    }
    if v["platform"].as_str() != Some("ios") {
        bail!(
            "{}: built for {}; only a device folder is signed with an identity",
            folder.display(),
            v["platform"]
        );
    }
    let id = identity(sha1)?;
    let signer = Signer::Identity(&id);
    let mut signed = vec![];
    for (rel, path) in files_under(&folder.join("code"), folder) {
        if path.extension().is_some_and(|x| x == "dylib") {
            sign_code(&path, &signer)?;
            signed.push(rel);
        }
    }
    remove_dot_files(folder);
    v["code"] = serde_json::Value::Array(code_entries(folder)?);
    v["signing"] = signing_json(&signer);
    std::fs::write(&json, serde_json::to_string_pretty(&v)? + "\n")?;
    let mut changed = signed.clone();
    changed.push("game.json".into());
    refresh_checksums(folder, &changed)?;
    Ok(signed)
}

/// `ios-probe --ios-layout folder`: the probe as a game folder (an engine library that holds no game, an empty
/// `data/`): the first thing a launcher or the reference host can run.
pub fn probe(t: Target, outdir: &Path, sign: Option<&str>) -> Result<PathBuf> {
    layout_goes_with(Layout::Folder, Some(t), sign).map_err(|e| anyhow!(e))?;
    let folder = outdir.join(format!("nxrs-probe{SUFFIX}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("code"))?;
    std::fs::create_dir_all(folder.join("data"))?;
    link_engine(
        t,
        KIND_PROBE,
        &outdir.join("obj"),
        &folder.join("code").join("engine.dylib"),
    )?;
    let id = match (t, sign) {
        (Target::Device, Some(s)) => Some(identity(s)?),
        _ => None,
    };
    let signer = id.as_ref().map_or(Signer::AdHoc, Signer::Identity);
    let meta = Meta {
        title: "nxrs probe",
        title_id: 0,
        version: env!("CARGO_PKG_VERSION"),
        name: "nxrs-probe",
        arch: "probe",
        update: None,
        dlc: vec![],
    };
    finish(t, &folder, &meta, &signer, &|_| {})?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nxrs-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn stand_in(dir: &Path) -> PathBuf {
        let folder = dir.join(format!("Game{SUFFIX}"));
        std::fs::create_dir_all(folder.join("code")).unwrap();
        std::fs::create_dir_all(folder.join("data/romfs/sub")).unwrap();
        std::fs::write(folder.join("code/engine.dylib"), b"engine").unwrap();
        std::fs::write(folder.join("code/main.dylib"), b"main module").unwrap();
        std::fs::write(folder.join("code/a32.tsv"), "main\t0x200000\tmain.dylib\n").unwrap();
        std::fs::write(folder.join("code/._main.dylib"), b"mac").unwrap();
        std::fs::write(folder.join("data/romfs/sub/a.bin"), [0u8; 100]).unwrap();
        std::fs::write(folder.join("data/control.nacp"), [0u8; 20]).unwrap();
        std::fs::write(folder.join("data/.DS_Store"), b"mac").unwrap();
        std::fs::write(folder.join("cover.jpg"), b"jpeg").unwrap();
        folder
    }

    const META: Meta = Meta {
        title: "A Game",
        title_id: 0x0100_ea80_032e_a000,
        version: "1.0.2",
        name: "Game",
        arch: "a32",
        update: None,
        dlc: vec![],
    };

    /// game.json read back: the numbers, the title's fields, every code file with its size and hash, the data's
    /// size and count, no signing for the simulator, the cover named, and no dot file counted anywhere.
    #[test]
    fn a_folders_game_json_lists_its_code_with_hashes_and_its_data() {
        let dir = temp("json");
        let folder = stand_in(&dir);
        let text = game_json(Target::Sim, &folder, &META, &Signer::AdHoc).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["format"], 1);
        assert_eq!(v["interface"], 1);
        assert_eq!(v["titleId"], "0100ea80032ea000");
        assert_eq!(v["platform"], "ios-sim");
        assert_eq!(v["arch"], "a32");
        assert_eq!(v["minimumOS"], ios::IOS_MIN);
        assert_eq!(v["entry"], "code/engine.dylib");
        assert!(v["signing"].is_null());
        let code = v["code"].as_array().unwrap();
        let paths: Vec<&str> = code.iter().map(|c| c["path"].as_str().unwrap()).collect();
        assert_eq!(
            paths,
            ["code/a32.tsv", "code/engine.dylib", "code/main.dylib"]
        );
        assert_eq!(code[1]["bytes"], 6);
        // sha256("engine")
        assert_eq!(
            code[1]["sha256"],
            format!("{:x}", Sha256::digest(b"engine"))
        );
        assert_eq!(v["data"]["bytes"], 120);
        assert_eq!(v["data"]["files"], 2);
        assert_eq!(v["artwork"]["cover"], "cover.jpg");
        assert!(v["artwork"]["background"].is_null());
        assert_eq!(v["dlc"].as_array().unwrap().len(), 0);
        // installed add-on content is named from the data folder's manifest
        std::fs::write(
            folder.join("data/dlc.manifest"),
            "# comment\n0100EA80032EB001 65536 data pack.nsp\n0100ea80032eb002 0 stub\nnot a line\n",
        )
        .unwrap();
        let text = game_json(Target::Sim, &folder, &META, &Signer::AdHoc).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v["dlc"],
            serde_json::json!(["0100ea80032eb001 65536", "0100ea80032eb002 0"])
        );
        std::fs::remove_file(folder.join("data/dlc.manifest")).unwrap();
        assert_eq!(remove_dot_files(&folder), 2);
        assert!(!folder.join("code/._main.dylib").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// checksums.sha256 lists every file but itself and the dot files, in `shasum` lines sorted by path; after a
    /// file changes, refreshing rewrites that file's line alone; a folder without the list gets none.
    #[test]
    fn the_checksum_list_names_every_file_and_is_refreshed_line_by_line() {
        let dir = temp("sums");
        let folder = stand_in(&dir);
        std::fs::write(folder.join("game.json"), "{}").unwrap();
        assert!(!refresh_checksums(&folder, &["game.json".into()]).unwrap());
        assert_eq!(write_checksums(&folder).unwrap(), 7);
        let text = std::fs::read_to_string(folder.join(CHECKSUMS)).unwrap();
        let paths: Vec<&str> = text.lines().map(|l| &l[64..]).collect();
        assert_eq!(
            paths,
            [
                "  ./code/a32.tsv",
                "  ./code/engine.dylib",
                "  ./code/main.dylib",
                "  ./cover.jpg",
                "  ./data/control.nacp",
                "  ./data/romfs/sub/a.bin",
                "  ./game.json"
            ]
        );
        let engine = format!("{:x}  ./code/engine.dylib", Sha256::digest(b"engine"));
        assert!(text.lines().any(|l| l == engine), "{text}");
        // writing it again does not list itself
        assert_eq!(write_checksums(&folder).unwrap(), 7);
        std::fs::write(folder.join("code/engine.dylib"), b"signed again").unwrap();
        assert!(refresh_checksums(&folder, &["code/engine.dylib".into()]).unwrap());
        let after = std::fs::read_to_string(folder.join(CHECKSUMS)).unwrap();
        let again = format!("{:x}  ./code/engine.dylib", Sha256::digest(b"signed again"));
        assert!(after.lines().any(|l| l == again), "{after}");
        let same = |t: &str| {
            t.lines()
                .filter(|l| !l.ends_with("engine.dylib"))
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(same(&text), same(&after));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A device folder is refused without an identity, before anything is built; the simulator's needs none;
    /// the layout without an iOS target is refused; the app layout asks nothing new.
    #[test]
    fn a_device_folder_needs_an_identity_and_the_layout_an_ios_target() {
        use Layout::*;
        assert!(layout_goes_with(App, None, None).is_ok());
        assert!(layout_goes_with(App, Some(Target::Device), None).is_ok());
        assert!(layout_goes_with(Folder, Some(Target::Sim), None).is_ok());
        assert!(layout_goes_with(Folder, Some(Target::Device), Some("AAAA")).is_ok());
        for sign in [None, Some("none"), Some("NONE")] {
            let e = layout_goes_with(Folder, Some(Target::Device), sign).unwrap_err();
            assert!(e.contains("--sign <sha1>") && e.contains("refused"), "{e}");
        }
        assert!(layout_goes_with(Folder, None, None)
            .unwrap_err()
            .contains("--target ios"));
        assert_eq!(Layout::parse("folder"), Some(Folder));
        assert_eq!(Layout::parse("app"), Some(App));
        assert_eq!(Layout::parse("ipa"), None);
    }

    /// The entry file exports `nxrs_mobile_start` and names what the library holds.
    #[test]
    fn the_entry_file_enters_the_hosted_start_with_its_kind() {
        let c = entry_c(KIND_A32);
        assert!(c.contains("nxrs_mobile_start(const void *host)"));
        assert!(c.contains("nxfront_hosted_start(host, 32)"));
        assert!(entry_c(KIND_PROBE).contains("nxfront_hosted_start(host, 0)"));
        assert_eq!(EXPORTS.len(), 3);
    }

    /// Signing again with a fingerprint no certificate has fails by name and leaves game.json as it was; a
    /// simulator folder and an unknown format are refused before the keychain is asked.
    #[test]
    fn resign_refuses_what_it_cannot_sign_and_changes_nothing() {
        let dir = temp("resign");
        let folder = stand_in(&dir);
        let none = "0123456789ABCDEF0123456789ABCDEF01234567";
        let write = |platform: &str, format: u32| {
            let mut v: serde_json::Value = serde_json::from_str(
                &game_json(Target::Sim, &folder, &META, &Signer::AdHoc).unwrap(),
            )
            .unwrap();
            v["platform"] = platform.into();
            v["format"] = format.into();
            let text = serde_json::to_string_pretty(&v).unwrap();
            std::fs::write(folder.join("game.json"), &text).unwrap();
            text
        };
        write("ios-sim", 1);
        assert!(resign(&folder, none)
            .unwrap_err()
            .to_string()
            .contains("only a device folder"));
        write("ios", 2);
        assert!(resign(&folder, none)
            .unwrap_err()
            .to_string()
            .contains("folder format 2"));
        let before = write("ios", 1);
        if cfg!(target_os = "macos") {
            let e = resign(&folder, none).unwrap_err().to_string();
            assert!(e.contains("nothing was signed"), "{e}");
        }
        assert!(resign(&folder, "not a fingerprint").is_err());
        assert_eq!(
            std::fs::read_to_string(folder.join("game.json")).unwrap(),
            before
        );
        assert_eq!(
            std::fs::read(folder.join("code/main.dylib")).unwrap(),
            b"main module"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
