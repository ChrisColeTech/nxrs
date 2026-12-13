//! Identity and writable locations of a signed multi-program Apple application.
//! Paths in the manifest are never used as filesystem paths. Derive siblings
//! from a validated stem and actual program indices.
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

fn bad() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid Apple program metadata")
}

fn word(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn id(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn section(bytes: &[u8], at: usize) -> Option<&[u8]> {
    let start = word(bytes, at)?;
    let len = word(bytes, at + 4)?;
    bytes.get(start..start.checked_add(len)?)
}

/// Only share when NACP names the application AND the successor's FS
/// access header grants both read and write for that exact owner.
pub fn save_owner(npdm: &[u8], nacp: &[u8], program: u64) -> Result<u64> {
    let aci = section(npdm, 0x70).ok_or_else(bad)?;
    if npdm.get(..4) != Some(b"META") || aci.get(..4) != Some(b"ACI0")
        || id(aci, 0x10) != Some(program) || program == 0 {
        return Err(bad());
    }
    let owner = id(nacp, 0x3078).ok_or_else(bad)?;
    if owner == program || owner == 0 {
        return Ok(program);
    }
    if owner != program & !0x1fff {
        return Err(bad());
    }
    let fah = section(aci, 0x20).ok_or_else(bad)?;
    let owners = section(fah, 0x14).ok_or_else(bad)?;
    let count = word(owners, 0).ok_or_else(bad)?;
    // Count, one accessibility byte per owner, padding to four bytes, ids.
    if count > owners.len() / 8 {
        return Err(bad());
    }
    let ids = (4 + count).next_multiple_of(4);
    if owners.len() < ids + count * 8 {
        return Err(bad());
    }
    for i in 0..count {
        if owners[4 + i] & 3 == 3 && id(owners, ids + 8 * i) == Some(owner) {
            return Ok(owner);
        }
    }
    Err(bad())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Paths {
    pub program: u64,
    pub owner: u64,
    pub application: u64,
    pub state: PathBuf,
    pub save: PathBuf,
    pub cache: PathBuf,
    pub dlc: PathBuf,
}

impl Paths {
    pub fn save_dir(&self, given: Option<std::ffi::OsString>) -> PathBuf {
        given.map(PathBuf::from).unwrap_or_else(|| self.save.clone())
    }

    pub fn new(root: &Path, caches: &Path, program: u64, owner: u64, build: &str) -> Result<Self> {
        let application = program & !0x1fff;
        if !root.is_absolute() || !caches.is_absolute() || application == 0
            || program - application > 255 || (owner != program && owner != application)
            || build.is_empty() || build.len() > 64 || !build.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let games = root.join("games");
        Ok(Self {
            application, program, owner,
            state: games.join(format!("{program:016x}")),
            save: games.join(format!("{owner:016x}")).join("save"),
            cache: caches.join(format!("{program:016x}")).join("v1").join(build),
            dlc: games.join(format!("{application:016x}")).join("content"),
        })
    }
}

pub fn build_id(bytes: &[u8]) -> Result<String> {
    let raw = super::nso_build_id(bytes).filter(|b| !b.is_empty()).ok_or_else(bad)?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// `root` is the savehome root, not a per-program path. A test override
/// isolates caches too. An iOS app's stub sets root to Documents.
pub fn roots() -> Result<(PathBuf, PathBuf)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let given = std::env::var_os("NXRS_DATA_DIR").filter(|p| !p.is_empty()).map(PathBuf::from);
    roots_for(home, given)
}

fn roots_for(home: Option<PathBuf>, given: Option<PathBuf>) -> Result<(PathBuf, PathBuf)> {
    let root = given.clone().or_else(|| home.as_ref().map(|p| p.join("Library/Application Support/nxrs")))
        .ok_or_else(bad)?;
    let caches = if given.is_some() && !cfg!(target_os = "ios") {
        root.join("Caches")
    } else {
        home.ok_or_else(bad)?.join("Library/Caches/nxrs")
    };
    Ok((root, caches))
}

pub fn locate(data: &Path) -> Result<Option<Paths>> {
    if !cfg!(target_vendor = "apple") {
        return Ok(None);
    }
    let Some(parent) = data.parent() else { return Ok(None) };
    let manifest = parent.join("programs.json");
    if !manifest.try_exists()? {
        return Ok(None);
    }
    let (root, caches) = roots()?;
    resolve(data, &std::fs::read(manifest)?, &root, &caches).map(Some)
}

/// Resolve a sibling by manifest index, never by splitting a possibly ambiguous
/// `_pN` suffix. Recheck both identities before opening code or mounting data.
pub fn sibling(data: &Path, index: u32) -> Result<(u32, PathBuf)> {
    let dir = data.parent().ok_or_else(bad)?;
    let bytes = std::fs::read(dir.join("programs.json"))?;
    let m: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let name = m["name"].as_str().ok_or_else(bad)?;
    let stem = if index == 0 { name.to_owned() } else { format!("{name}_p{index}") };
    let (root, caches) = roots()?;
    let current = resolve(data, &bytes, &root, &caches)?;
    let target = dir.join(format!("{stem}_data"));
    if index > 255 || !target.symlink_metadata()?.is_dir() {
        return Err(bad());
    }
    let next = resolve(&target, &bytes, &root, &caches)?;
    if next.program != current.application + u64::from(index) {
        return Err(bad());
    }
    Ok(((current.program - current.application) as u32, target))
}

fn resolve(data: &Path, manifest: &[u8], root: &Path, caches: &Path) -> Result<Paths> {
    use std::fs::read;
    let info: serde_json::Value = serde_json::from_slice(manifest).map_err(|_| bad())?;
    let name = info["name"].as_str().ok_or_else(bad)?;
    let base = info["application"].as_str().ok_or_else(bad)?;
    let base = u64::from_str_radix(base, 16).map_err(|_| bad())?;
    let generation = info["generation"].as_str().ok_or_else(bad)?;
    if generation.len() != 32 || !generation.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    if info["format"] != 1 || base & 0x1fff != 0 || name.trim().is_empty()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_ ".contains(&b)) {
        return Err(bad());
    }
    let mut previous = None;
    let mut current = None;
    for row in info["programs"].as_array().ok_or_else(bad)? {
        let i = row["index"].as_u64().ok_or_else(bad)?;
        if i > 255 || previous.map_or(i != 0, |last| i <= last) {
            return Err(bad());
        }
        previous = Some(i);
        let pid = base + i;
        if row["id"] != format!("{pid:016x}") {
            return Err(bad());
        }
        let stem = if i == 0 { name.to_owned() } else { format!("{name}_p{i}") };
        if row["loader"] != stem || row["code"] != format!("{stem}_code.dylib")
            || row["data"] != format!("{stem}_data") {
            return Err(bad());
        }
        let sibling = data.with_file_name(format!("{stem}_data"));
        if !sibling.symlink_metadata()?.is_dir() || read(sibling.join("generation"))? != generation.as_bytes() {
            return Err(bad());
        }
        if data.file_name().and_then(|s| s.to_str()) != Some(&format!("{stem}_data")) {
            continue;
        }
        let npdm = read(data.join("exefs/main.npdm"))?;
        let owner = save_owner(&npdm, &read(data.join("control.nacp"))?, pid)?;
        let mut header = [0; 0x60];
        std::io::Read::read_exact(&mut std::fs::File::open(data.join("exefs/main"))?, &mut header)?;
        let build = build_id(&header)?;
        if row["main"] != build || row["saveOwner"] != format!("{owner:016x}") {
            return Err(bad());
        }
        current = Some(Paths::new(root, caches, pid, owner, &build)?);
    }
    current.ok_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: u64 = 0x0100_0000_0000_2000;

    fn meta() -> (Vec<u8>, Vec<u8>) {
        let mut n = vec![0; 0x100];
        n[..4].copy_from_slice(b"META");
        n[0x70] = 0x80;
        n[0x74] = 0x80;
        n[0x80..0x84].copy_from_slice(b"ACI0");
        n[0x90..0x98].copy_from_slice(&(BASE + 1).to_le_bytes());
        n[0xa0] = 0x40;
        n[0xa4] = 44;
        n[0xd4] = 28;
        n[0xd8] = 16;
        n[0xdc] = 1;
        n[0xe0] = 3;
        n[0xe4..0xec].copy_from_slice(&BASE.to_le_bytes());
        let mut c = vec![0; 0x3080];
        c[0x3078..].copy_from_slice(&BASE.to_le_bytes());
        (n, c)
    }

    #[test]
    fn shared_save_requires_a_matching_grant() {
        let (mut n, mut c) = meta();
        assert_eq!(save_owner(&n, &c, BASE + 1).unwrap(), BASE);
        assert!(save_owner(&n, &c, BASE).is_err());
        for len in 0..n.len() {
            assert!(save_owner(&n[..len], &c, BASE + 1).is_err());
        }
        n[0xe0] = 1;
        assert!(save_owner(&n, &c, BASE + 1).is_err());
        c[0x3078..].copy_from_slice(&(BASE + 1).to_le_bytes());
        assert_eq!(save_owner(&n, &c, BASE + 1).unwrap(), BASE + 1);
        c[0x3078..].copy_from_slice(&(BASE + 0x2000).to_le_bytes());
        assert!(save_owner(&n, &c, BASE + 1).is_err());
    }

    #[test]
    fn manifest_binds_sibling_directory_to_its_npdm_and_main() {
        let root = std::env::temp_dir().join(format!("nxrs-apple-paths-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let data = root.join("Game_p1_data");
        std::fs::create_dir_all(data.join("exefs")).unwrap();
        let (n, c) = meta();
        std::fs::write(data.join("exefs/main.npdm"), n).unwrap();
        std::fs::write(data.join("control.nacp"), c).unwrap();
        let mut header = [0; 0x60];
        header[..4].copy_from_slice(b"NSO0");
        header[64] = 0xab;
        std::fs::write(data.join("exefs/main"), header).unwrap();
        let info = serde_json::json!({
            "format": 1, "name": "Game", "application": format!("{BASE:016x}"), "generation":"a".repeat(32),
            "programs": [
                {"id": format!("{BASE:016x}"), "index": 0, "loader":"Game","code":"Game_code.dylib","data":"Game_data"},
                {"id": format!("{:016x}", BASE + 1), "index": 1,
                 "loader":"Game_p1","code":"Game_p1_code.dylib","data":"Game_p1_data",
                 "main": "ab", "saveOwner": format!("{BASE:016x}")}
            ]
        });
        std::fs::create_dir(root.join("Game_data")).unwrap();
        for d in ["Game_data", "Game_p1_data"] {
            std::fs::write(root.join(d).join("generation"), "a".repeat(32)).unwrap();
        }
        let check = |m: &serde_json::Value| resolve(&data, &serde_json::to_vec(m).unwrap(), &root, &root);
        let mut mixed = info.clone();
        mixed["generation"] = "b".repeat(32).into();
        assert!(check(&mixed).is_err());
        assert_eq!(check(&info).unwrap().save, root.join(format!("games/{BASE:016x}/save")));
        for (key, value) in [("main", "bb"), ("saveOwner", "00"), ("id", "invalid")] {
            let mut bad = info.clone();
            bad["programs"][1][key] = value.into();
            assert!(check(&bad).is_err());
        }
        let mut bad = info.clone();
        bad["programs"][1]["index"] = 0.into();
        assert!(check(&bad).is_err());
        #[cfg(target_os = "macos")]
        {
            let mut info = info;
            info["programs"][0]["main"] = "ab".into();
            info["programs"][0]["saveOwner"] = format!("{BASE:016x}").into();
            let p0 = root.join("Game_data");
            std::fs::create_dir_all(p0.join("exefs")).unwrap();
            let (mut npdm, control) = meta();
            npdm[0x90..0x98].copy_from_slice(&BASE.to_le_bytes());
            std::fs::write(p0.join("exefs/main.npdm"), npdm).unwrap();
            std::fs::write(p0.join("exefs/main"), header).unwrap();
            std::fs::write(p0.join("control.nacp"), control).unwrap();
            std::fs::write(root.join("programs.json"), info.to_string()).unwrap();
            for (from, to, i, text) in [(&p0, &data, 1, "second"), (&data, &p0, 0, "first")] {
                std::fs::create_dir(to.join("romfs")).unwrap();
                std::fs::write(to.join("romfs/check"), text).unwrap();
                let (cur, dir) = sibling(from, i).unwrap();
                assert_eq!(cur, 1-i);
                assert_eq!(dir, *to);
                let rom = super::super::open_data_dir(&dir, None).unwrap();
                assert_eq!(rom.read("check", 0, 30).unwrap(), text.as_bytes());
                assert!(sibling(from, 2).is_err());
            }
            let initial = std::fs::metadata(&data).unwrap().permissions();
            let mut sealed = initial.clone();
            sealed.set_readonly(true);
            std::fs::set_permissions(&data, sealed).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "package::apple::tests::external_dlc", "--ignored"])
                .env("NXRS_DATA_DIR", root.join("user"))
                .env("NXRS_TEST_PROGRAM_DATA", &data)
                .status().unwrap();
            std::fs::set_permissions(&data, initial).unwrap();
            assert!(status.success());
            assert!(!data.join("dlc.manifest").exists());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "subprocess with private override roots"]
    fn external_dlc() {
        use crate::package::dlc;
        let data = PathBuf::from(std::env::var_os("NXRS_TEST_PROGRAM_DATA").unwrap());
        let paths = locate(&data).unwrap().unwrap();
        assert_eq!(paths.dlc, data.parent().unwrap().join(format!("user/games/{BASE:016x}/content")));
        std::fs::create_dir_all(&paths.dlc).unwrap();
        let entries = [(BASE + 0x1001, 1, "stub".into(), "missing".into())];
        dlc::write_manifest(&paths.dlc, &entries).unwrap();
        assert_eq!(dlc::describe(&data, &|_| {}), entries);
        assert_eq!(dlc::remove(&data, &format!("{:016x}", entries[0].0), &|_| {}).unwrap(), 1);
        dlc::write_manifest(&paths.dlc, &entries).unwrap();
        assert!(dlc::sync(&[], &data, &|_| {}, None).unwrap().0.is_empty());
        assert!(!dlc::manifest_path(&paths.dlc).exists());
    }

    #[test]
    fn shared_progress_does_not_share_program_caches_or_settings() {
        let root = std::env::temp_dir();
        let get = |i, build| Paths::new(&root, &root, BASE + i, BASE, build).unwrap();
        let (a, b) = (get(0, "aa"), get(1, "aa"));
        assert_eq!(a.save, b.save);
        assert_eq!(a.dlc, b.dlc);
        assert_ne!(a.state, b.state);
        assert_ne!(a.cache, b.cache);
        assert_ne!(a.cache, get(0, "bb").cache);
        assert_eq!(a.save_dir(None), a.save);
        assert_eq!(b.save_dir(Some("exact/path".into())), Path::new("exact/path"));
        assert!(roots_for(None, None).is_err());
        #[cfg(not(target_os = "ios"))]
        assert_eq!(roots_for(None, Some(root.clone())).unwrap(), (root.clone(), root.join("Caches")));
        assert!(Paths::new(&root, &root, BASE, BASE, "../").is_err());
    }
}
