//! fs: FSUSER over the build's staged `romfs/` (read), a `<data>\save` folder (read/write) and a
//! synthetic empty `sdmc/` root. Command ids are the 3dbrew `Filesystem services` headers' high 16
//! bits (the full header's low bits are normal/translate counts). The all-zero 0xC-byte binary
//! file-lowpath is the RomFS IVFC image (3dbrew `RomFS`), served read-only from the dump range.

use crate::hle::{
    FileSource, Host, Reply, Request, R_END_OF_FILE, R_INVALID_ARCHIVE, R_INVALID_CMD, R_OK,
    R_PATH_NOT_FOUND,
};
use runtime3ds::Process3ds;
use std::path::{Component, Path, PathBuf};

/// 3dbrew `FS` result: a file or directory already exists at the path
pub const R_ALREADY_EXISTS: u32 = 0x0820_44BE;
/// 3dbrew `FS` result: the archive or file is not writable
pub const R_WRITE_DENIED: u32 = 0xE0E0_46BE;

pub const INITIALIZE: u32 = 0x0801;
pub const OPEN_FILE: u32 = 0x0802;
pub const OPEN_FILE_DIRECTLY: u32 = 0x0803;
pub const DELETE_FILE: u32 = 0x0804;
pub const RENAME_FILE: u32 = 0x0805;
pub const DELETE_DIRECTORY: u32 = 0x0806;
pub const CREATE_FILE: u32 = 0x0808;
pub const CREATE_DIRECTORY: u32 = 0x0809;
pub const RENAME_DIRECTORY: u32 = 0x080A;
pub const OPEN_DIRECTORY: u32 = 0x080B;
pub const OPEN_ARCHIVE: u32 = 0x080C;
pub const CONTROL_ARCHIVE: u32 = 0x080D;
pub const CLOSE_ARCHIVE: u32 = 0x080E;
pub const GET_FREE_BYTES: u32 = 0x0812;
pub const GET_SDMC_ARCHIVE_RESOURCE: u32 = 0x0814;
pub const IS_SDMC_DETECTED: u32 = 0x0817;
pub const IS_SDMC_WRITABLE: u32 = 0x0818;
/// FS:InitializeWithSdkVersion (0x08610042: SDK version, process-id descriptor), what newer SDKs
/// call instead of Initialize
pub const INITIALIZE_WITH_SDK_VERSION: u32 = 0x0861;
/// FS:SetPriority (0x08620040: priority) and FS:GetPriority (0x08630000 -> result, priority):
/// the session's I/O priority, which only orders requests inside the FS sysmodule
pub const SET_PRIORITY: u32 = 0x0862;
pub const GET_PRIORITY: u32 = 0x0863;
/// FS:GetFormatInfo (0x08450102: archive id, path type, path size, the path -> result, total size,
/// directories, files, duplicate data) and FS:FormatSaveData (0x084C0242: archive id, path type, path
/// size, block size, directories, files, directory buckets, file buckets, duplicate data, the path).
/// A title asks the first of its save data at boot and formats an unformatted one (3dbrew; Azahar's
/// `FS_USER::GetFormatInfo`/`FormatSaveData` over `ArchiveSource_SDSaveData`'s metadata file)
pub const GET_FORMAT_INFO: u32 = 0x0845;
pub const FORMAT_SAVEDATA: u32 = 0x084C;
/// 3dbrew `FS` result for save data that has never been formatted (Azahar `ResultNotFormatted`)
pub const R_NOT_FORMATTED: u32 = 0xC8A0_4554;
/// the save data's format, kept beside its files as the format info words (total size, directories,
/// files, duplicate data), as Azahar keeps a metadata file per save
const FORMAT_FILE: &str = ".nxrs-format";
/// the other archives that live under the save data root here, kept by a format
const SAVE_ROOT_KEEPS: [&str; 3] = [FORMAT_FILE, "extdata", "sysdata"];

/// FS:CreateExtSaveData (0x08510242: the ExtSaveDataInfo (media type word, save id u64, a word),
/// directories, files, size limit u64, SMDH size, the SMDH) and FS:DeleteExtSaveData (0x08520100: the
/// ExtSaveDataInfo). The ExtData archive is one folder here (`<save>\extdata`), so its format file says
/// whether the title created it (Azahar keeps a metadata file per ExtData the same way)
pub const CREATE_EXT_SAVEDATA: u32 = 0x0851;
pub const DELETE_EXT_SAVEDATA: u32 = 0x0852;

/// writes an archive's format file (the format info words)
fn write_format(root: &Path, words: [u32; 4]) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(root.join(FORMAT_FILE), bytes)
}

/// empties an archive folder but for the names it keeps
fn empty_archive(root: &Path, keeps: &[&str]) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if keeps.contains(&entry.file_name().to_string_lossy().as_ref()) {
            continue;
        }
        let path = entry.path();
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
}

/// an archive's format info: the format file's words, else (one written before the format file
/// existed) the files' own count as formatted, else None (never formatted)
fn save_format(root: &Path) -> Option<[u32; 4]> {
    if let Ok(bytes) = std::fs::read(root.join(FORMAT_FILE)) {
        if bytes.len() >= 16 {
            let word = |i: usize| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
            return Some([word(0), word(1), word(2), word(3)]);
        }
    }
    let files = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !SAVE_ROOT_KEEPS.contains(&e.file_name().to_string_lossy().as_ref()))
        .count() as u32;
    (files > 0).then_some([0x10_0000, files, files, 0])
}

// file-session commands
pub const FILE_READ: u32 = 0x0802;
pub const FILE_WRITE: u32 = 0x0803;
pub const FILE_GET_SIZE: u32 = 0x0804;
pub const FILE_SET_SIZE: u32 = 0x0805;
pub const FILE_GET_ATTRIBUTES: u32 = 0x0806;
pub const FILE_CLOSE: u32 = 0x0808;
pub const FILE_FLUSH: u32 = 0x0809;
/// FSFile:OpenLinkFile (0x080C0000 -> result, a move-handle descriptor, a new session to the
/// same file; 3dbrew `File Service`). Pokémon Moon links its RomFS file this way at boot
pub const FILE_OPEN_LINK: u32 = 0x080C;
/// FSFile:SetPriority (0x080A0040: priority) and GetPriority (0x080B0000 -> result, priority)
pub const FILE_SET_PRIORITY: u32 = 0x080A;
pub const FILE_GET_PRIORITY: u32 = 0x080B;

// directory-session commands
pub const DIR_READ: u32 = 0x0801;
pub const DIR_CLOSE: u32 = 0x0802;

// archive ids (3dbrew `Filesystem services` §Archives)
pub const ARCHIVE_SELF_NCCH: u32 = 0x0000_0003;
pub const ARCHIVE_SAVEDATA: u32 = 0x0000_0004;
pub const ARCHIVE_EXTDATA: u32 = 0x0000_0006;
pub const ARCHIVE_SHARED_EXTDATA: u32 = 0x0000_0007;
pub const ARCHIVE_SYSTEM_SAVEDATA: u32 = 0x0000_0008;
pub const ARCHIVE_SDMC: u32 = 0x0000_0009;
/// another title's NCCH (system data, shared fonts, the bad-word list): a binary lowpath of the
/// title id (u64), media type and a reserved word (Azahar `NCCHArchivePath`, 0x10 bytes)
pub const ARCHIVE_NCCH: u32 = 0x2345_678A;

/// an NCCH archive names a title this console does not have installed: the dump is one title and
/// no NAND or system titles are staged, so every title is missing, and FS answers as for a
/// missing title, NotFound (Azahar `NCCHArchive::OpenFile`'s `ResultNotFound`, FS / NotFound /
/// Status, description 120 = 0xC8804478). 3DS-MOON5 (C-39): Moon's bad-word list
/// (`000400DB00010302`) was refused as an invalid archive (0xC8804476), which no console says
fn ncch_title_missing(host: &Host, archive_path: &str) -> Reply {
    let title = u64::from_str_radix(archive_path.get(..16).unwrap_or(""), 16)
        .map(|le| format!("{:016X}", le.swap_bytes()))
        .unwrap_or_else(|_| archive_path.to_owned());
    host.gap(format!("fs: NCCH archive of title {title}: not installed (no system titles staged) -> NotFound"));
    Reply::err(R_PATH_NOT_FOUND)
}

/// archives that keep their bytes in the W3 save root (writable)
fn is_writable(kind: u32) -> bool {
    matches!(
        kind,
        ARCHIVE_SAVEDATA | ARCHIVE_EXTDATA | ARCHIVE_SHARED_EXTDATA | ARCHIVE_SYSTEM_SAVEDATA | ARCHIVE_SDMC
    )
}

/// a path string from the request (3dbrew PathType: 1 empty, 2 binary, 3 ASCII, 4 UTF-16LE)
fn read_path(process: &Process3ds, path_type: u32, size: u32, address: u32) -> String {
    if path_type == 1 {
        return String::new();
    }
    let size = size.min(0x400) as usize;
    let mut bytes = Vec::with_capacity(size);
    for i in 0..size {
        bytes.push(process.memory.read8(address.wrapping_add(i as u32)));
    }
    if path_type == 2 {
        // a binary lowpath is per-archive; a hex name keeps each one distinct host-side
        return bytes.iter().map(|b| format!("{b:02x}")).collect();
    }
    if path_type == 4 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

/// strips a `x:/` prefix and normalises separators, refusing `..`
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let mut relative = path.trim_start_matches('/').replace('\\', "/");
    if let Some((_prefix, rest)) = relative.split_once(':') {
        relative = rest.trim_start_matches('/').to_owned();
    }
    let mut out = root.to_path_buf();
    for component in Path::new(&relative).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// the names in a hosted directory, sorted (the save data's format file is the host's, not the title's)
/// one 0x228-byte directory entry (3dbrew `FS:Directory Read`): the UTF-16 name, the 8.3 short
/// name and extension (upper case), 0x21A always 1, 0x21C is-directory, 0x21E is-archive, the file
/// size at 0x220
pub fn dir_entry(name: &str, meta: Option<std::fs::Metadata>) -> Vec<u8> {
    let mut entry = vec![0u8; 0x228];
    let units: Vec<u16> = name.encode_utf16().take(0x106 - 1).collect();
    for (i, unit) in units.iter().enumerate() {
        entry[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    for (i, b) in stem.bytes().take(8).enumerate() {
        entry[0x20C + i] = b.to_ascii_uppercase();
    }
    for (i, b) in ext.bytes().take(3).enumerate() {
        entry[0x216 + i] = b.to_ascii_uppercase();
    }
    entry[0x21A] = 1;
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    entry[0x21C] = is_dir as u8;
    entry[0x21E] = !is_dir as u8;
    let size = meta.filter(|m| m.is_file()).map_or(0, |m| m.len());
    entry[0x220..0x228].copy_from_slice(&size.to_le_bytes());
    entry
}

fn list_dir(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .map(|dir| dir.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.retain(|name| name != FORMAT_FILE);
    names.sort();
    names
}

fn archive_root(host: &Host, kind: u32) -> Option<PathBuf> {
    Some(match kind {
        ARCHIVE_SELF_NCCH => host.romfs_dir.clone(),
        ARCHIVE_SAVEDATA => host.save_dir.clone(),
        ARCHIVE_EXTDATA | ARCHIVE_SHARED_EXTDATA => host.save_dir.join("extdata"),
        ARCHIVE_SYSTEM_SAVEDATA => host.save_dir.join("sysdata"),
        ARCHIVE_SDMC => host.sdmc_dir.clone(),
        _ => return None,
    })
}

fn archive_kind_of_path(path: &str) -> Option<u32> {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("romfs") {
        Some(ARCHIVE_SELF_NCCH)
    } else if lower.starts_with("sdmc") {
        Some(ARCHIVE_SDMC)
    } else if lower.starts_with("save") {
        Some(ARCHIVE_SAVEDATA)
    } else {
        None
    }
}

/// FS open flags (3dbrew `FS:OpenFile`): bit 0 read, bit 1 write, bit 2 create
pub const OPEN_WRITE: u32 = 1 << 1;
pub const OPEN_CREATE: u32 = 1 << 2;

/// opens a file from an archive kind, streaming the bytes into the session; a missing file is
/// created only when the open flags ask for it on a writable archive
fn open_file(host: &Host, kind: u32, path: &str, flags: u32) -> Option<(u32, u32)> {
    let root = archive_root(host, kind)?;
    let full = resolve(&root, path)?;
    let display = full.display().to_string();
    let writable = is_writable(kind) && flags & OPEN_WRITE != 0;
    match std::fs::read(&full) {
        Ok(bytes) => Some(host.open_file_session(FileSource::Memory(bytes), display, writable)),
        Err(_) => {
            if writable && flags & OPEN_CREATE != 0 {
                if let Some(parent) = full.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                Some(host.open_file_session(FileSource::Memory(Vec::new()), display, true))
            } else {
                None
            }
        }
    }
}

/// SelfNCCH (archive 3) file lowpaths are binary, 0xC bytes (3dbrew `Filesystem services`
/// §SelfNCCH): word 0 = 0 names this title's RomFS, served as the dump's IVFC level-3 image
/// (the SDK parses the RomFS itself). Other kinds (ExeFS sections, update RomFS) are refused.
fn open_self_ncch(host: &Host, path_type: u32, lowpath: &[u8]) -> Reply {
    let romfs = path_type == 2 && lowpath.len() >= 4 && lowpath[..4] == [0, 0, 0, 0];
    if !romfs {
        host.gap(format!("fs: SelfNCCH lowpath {lowpath:02x?} (type {path_type}) is not served"));
        return Reply::err(R_PATH_NOT_FOUND);
    }
    let Some((image, base, size)) = host.romfs_image() else {
        host.gap("fs: SelfNCCH RomFS requested but the dump's RomFS image was not found");
        return Reply::err(R_PATH_NOT_FOUND);
    };
    let (handle, _id) = host.open_image_session(image, base, size);
    host.say(format!("fs: SelfNCCH RomFS -> image file {handle:#x} ({size:#x} bytes)"));
    Reply::new(vec![R_OK, 0x10, handle], 2)
}

/// the archive kind behind an archive handle, refused unless the archive is open and writable
fn writable_archive(host: &Host, archive: u32) -> Result<u32, Reply> {
    let kind = host.state.lock().unwrap().archives.get(&archive).map(|a| a.kind);
    match kind {
        None => Err(Reply::err(R_INVALID_ARCHIVE)),
        Some(kind) if !is_writable(kind) => {
            host.gap(format!("fs: a write to the read-only archive {kind:#x} refused"));
            Err(Reply::err(R_WRITE_DENIED))
        }
        Some(kind) => Ok(kind),
    }
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    match request.cmd {
        INITIALIZE => Reply::ok(),
        INITIALIZE_WITH_SDK_VERSION => {
            host.say(format!("fs: InitializeWithSdkVersion {:#010x}", request.word(0)));
            Reply::ok()
        }
        // the priority is kept and read back; requests here are served in order anyway
        SET_PRIORITY => {
            host.state.lock().unwrap().fs_priority = request.word(0);
            Reply::ok()
        }
        GET_PRIORITY => Reply::new(vec![R_OK, host.state.lock().unwrap().fs_priority], 0),
        OPEN_ARCHIVE => {
            let kind = request.word(0);
            if archive_root(host, kind).is_none() {
                host.gap(format!("fs: OpenArchive id {kind:#x} is not served"));
                return Reply::err(R_INVALID_ARCHIVE);
            }
            // save data never formatted and ExtData never created do not open (Azahar's SaveData
            // and ExtSaveData factories: NotFormatted, NotFound); the title formats/creates them
            // first. One written before the format file counts as made (save_format). 3DS-MOON2
            let root = archive_root(host, kind).unwrap_or_default();
            if kind == ARCHIVE_SAVEDATA && save_format(&root).is_none() {
                host.say("fs: OpenArchive save data: not formatted".to_string());
                return Reply::err(R_NOT_FORMATTED);
            }
            if kind == ARCHIVE_EXTDATA && save_format(&root).is_none() {
                host.say("fs: OpenArchive ExtData: not created".to_string());
                return Reply::err(R_PATH_NOT_FOUND);
            }
            let _ = std::fs::create_dir_all(&root);
            let path_type = request.word(1);
            let path_size = request.word(2);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, path_type, path_size, path_ptr);
            let mut state = host.state.lock().unwrap();
            let handle = state.fresh_handle();
            state.archives.insert(handle, crate::hle::Archive { kind });
            drop(state);
            host.say(format!("fs: OpenArchive id {kind:#x} {path:?} -> {handle:#x}"));
            Reply::new(vec![R_OK, handle, 0], 0)
        }
        CONTROL_ARCHIVE => {
            // 3dbrew FS:ControlArchive (0x080D0144): archive handle (u64), action, input size,
            // output size; action 0 commits the save data. Every save write here lands in the
            // host file when it is made (FILE_WRITE), so a commit has nothing left to write.
            let (handle, action) = (request.word(0), request.word(2));
            let known = host.state.lock().unwrap().archives.contains_key(&handle);
            match (known, action) {
                (true, 0) => {
                    host.say(format!("fs: ControlArchive {handle:#x} commit (writes already on disk)"));
                    Reply::ok()
                }
                (false, _) => Reply::err(R_INVALID_ARCHIVE),
                (true, other) => {
                    host.gap(format!("fs: ControlArchive action {other} not implemented"));
                    Reply::err(R_INVALID_CMD)
                }
            }
        }
        CLOSE_ARCHIVE => {
            let handle = request.word(0);
            host.state.lock().unwrap().archives.remove(&handle);
            Reply::ok()
        }
        OPEN_FILE => {
            let archive = request.word(1);
            let path_type = request.word(3);
            let path_size = request.word(4);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, path_type, path_size, path_ptr);
            let kind = host.state.lock().unwrap().archives.get(&archive).map(|a| a.kind);
            let Some(kind) = kind else {
                host.gap(format!("fs: OpenFile on an unknown archive {archive:#x}"));
                return Reply::err(R_INVALID_ARCHIVE);
            };
            if kind == ARCHIVE_SELF_NCCH {
                let mut lowpath = vec![0u8; path_size.min(32) as usize];
                process.memory.read_bytes(path_ptr, &mut lowpath);
                return open_self_ncch(host, path_type, &lowpath);
            }
            match open_file(host, kind, &path, request.word(5)) {
                Some((handle, _id)) => {
                    host.say(format!("fs: OpenFile {path:?} -> {handle:#x}"));
                    Reply::new(vec![R_OK, 0, handle], 2)
                }
                None => {
                    host.say(format!("fs: OpenFile {path:?}: not found"));
                    Reply::err(R_PATH_NOT_FOUND)
                }
            }
        }
        OPEN_FILE_DIRECTLY => {
            let archive_id = request.word(1);
            let archive_type = request.word(2);
            let archive_size = request.word(3);
            let file_type = request.word(4);
            let file_size = request.word(5);
            let archive_ptr = request.translated.get(1).copied().unwrap_or(0);
            let file_ptr = request.translated.get(3).copied().unwrap_or(0);
            let archive_path = read_path(process, archive_type, archive_size, archive_ptr);
            let file_path = read_path(process, file_type, file_size, file_ptr);
            let mut file_bytes = vec![0u8; file_size.min(32) as usize];
            process.memory.read_bytes(file_ptr, &mut file_bytes);
            host.say(format!(
                "fs: OpenFileDirectly id {archive_id:#x} archive {archive_path:?} file {file_path:?} ({file_size} bytes)"
            ));
            let kind = archive_kind_of_path(&archive_path)
                .or_else(|| archive_kind_of_path(&file_path))
                .unwrap_or(archive_id);
            if kind == ARCHIVE_NCCH {
                return ncch_title_missing(host, &archive_path);
            }
            if archive_root(host, kind).is_none() {
                host.gap(format!("fs: OpenFileDirectly archive id {kind:#x} is not served"));
                return Reply::err(R_INVALID_ARCHIVE);
            }
            if kind == ARCHIVE_SELF_NCCH {
                return open_self_ncch(host, file_type, &file_bytes);
            }
            match open_file(host, kind, &file_path, request.word(6)) {
                Some((handle, _id)) => {
                    host.say(format!("fs: OpenFileDirectly {file_path:?} -> {handle:#x}"));
                    Reply::new(vec![R_OK, 0, handle], 2)
                }
                None => {
                    host.say(format!("fs: OpenFileDirectly {file_path:?}: not found"));
                    Reply::err(R_PATH_NOT_FOUND)
                }
            }
        }
        OPEN_DIRECTORY => {
            // 3dbrew FS:OpenDirectory (0x080B0102): words 1-2 archive handle, 3 path type, 4 path
            // size (no transaction word, unlike OpenFile); 3DS-MOON3: reading the handle from
            // word 2 refused every OpenDirectory as an invalid archive, and Pokémon Moon took that
            // for "The SD Card couldn't be recognized"
            let archive = request.word(0);
            let path_type = request.word(2);
            let path_size = request.word(3);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, path_type, path_size, path_ptr);
            let kind = host.state.lock().unwrap().archives.get(&archive).map(|a| a.kind);
            let Some(kind) = kind else {
                host.say(format!("fs: OpenDirectory {path:?}: archive {archive:#x} not open"));
                return Reply::err(R_INVALID_ARCHIVE);
            };
            let root = archive_root(host, kind).unwrap_or_default();
            let full = resolve(&root, &path).unwrap_or_default();
            // a missing directory is not found (Azahar `SDMCArchive::OpenDirectory`)
            if !full.is_dir() {
                host.say(format!("fs: OpenDirectory {path:?}: not found"));
                return Reply::err(R_PATH_NOT_FOUND);
            }
            let names = list_dir(&full);
            let (handle, _id) = host.open_dir_session(full.clone(), names);
            host.say(format!("fs: OpenDirectory {path:?} -> {handle:#x}"));
            Reply::new(vec![R_OK, 0, handle], 2)
        }
        CREATE_DIRECTORY => {
            let archive = request.word(1);
            let path_type = request.word(3);
            let path_size = request.word(4);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, path_type, path_size, path_ptr);
            let kind = match writable_archive(host, archive) {
                Ok(kind) => kind,
                Err(reply) => return reply,
            };
            let Some(full) = archive_root(host, kind).and_then(|root| resolve(&root, &path)) else {
                return Reply::err(R_PATH_NOT_FOUND);
            };
            if full.exists() {
                return Reply::err(R_ALREADY_EXISTS);
            }
            match std::fs::create_dir_all(&full) {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_PATH_NOT_FOUND),
            }
        }
        CREATE_FILE => {
            // 3dbrew FS:CreateFile: word2-3 archive, word4 path type, word5 path size,
            // word6 attributes, word7-8 zero-fill size, translate = path
            let archive = request.word(1);
            let path_type = request.word(3);
            let path_size = request.word(4);
            let zero_fill = (request.word(6) as u64) | ((request.word(7) as u64) << 32);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, path_type, path_size, path_ptr);
            host.say(format!(
                "fs: CreateFile archive {archive:#x} {path:?} ({path_size} bytes, type {path_type}, fill {zero_fill})"
            ));
            let kind = match writable_archive(host, archive) {
                Ok(kind) => kind,
                Err(reply) => return reply,
            };
            let Some(full) = archive_root(host, kind).and_then(|root| resolve(&root, &path)) else {
                return Reply::err(R_PATH_NOT_FOUND);
            };
            if full.exists() {
                return Reply::err(R_ALREADY_EXISTS);
            }
            if let Some(parent) = full.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&full, vec![0u8; zero_fill.min(0x1000_0000) as usize]) {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_PATH_NOT_FOUND),
            }
        }
        DELETE_FILE | DELETE_DIRECTORY => {
            // 3dbrew FS:DeleteFile/DeleteDirectory: word 2-3 archive, word 4 path type, word 5
            // path size; translate = the path
            let archive = request.word(1);
            let path_ptr = request.translated.get(1).copied().unwrap_or(0);
            let path = read_path(process, request.word(3), request.word(4), path_ptr);
            let kind = match writable_archive(host, archive) {
                Ok(kind) => kind,
                Err(reply) => return reply,
            };
            let Some(full) = archive_root(host, kind).and_then(|root| resolve(&root, &path)) else {
                return Reply::err(R_PATH_NOT_FOUND);
            };
            let removed = if request.cmd == DELETE_FILE {
                std::fs::remove_file(&full)
            } else {
                std::fs::remove_dir(&full)
            };
            host.say(format!("fs: delete {path:?} -> {}", removed.is_ok()));
            match removed {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_PATH_NOT_FOUND),
            }
        }
        RENAME_FILE | RENAME_DIRECTORY => {
            // 3dbrew FS:RenameFile: words 2-3 source archive, 4/5 source path type/size, 6-7
            // destination archive, 8/9 its path type/size; translate = both paths
            let (source_archive, target_archive) = (request.word(1), request.word(5));
            let source_ptr = request.translated.get(1).copied().unwrap_or(0);
            let target_ptr = request.translated.get(3).copied().unwrap_or(0);
            let source = read_path(process, request.word(3), request.word(4), source_ptr);
            let target = read_path(process, request.word(7), request.word(8), target_ptr);
            let kinds = (writable_archive(host, source_archive), writable_archive(host, target_archive));
            let (source_kind, target_kind) = match kinds {
                (Ok(a), Ok(b)) => (a, b),
                (Err(reply), _) | (_, Err(reply)) => return reply,
            };
            let from = archive_root(host, source_kind).and_then(|root| resolve(&root, &source));
            let to = archive_root(host, target_kind).and_then(|root| resolve(&root, &target));
            let (Some(from), Some(to)) = (from, to) else {
                return Reply::err(R_PATH_NOT_FOUND);
            };
            if to.exists() {
                return Reply::err(R_ALREADY_EXISTS);
            }
            match std::fs::rename(&from, &to) {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_PATH_NOT_FOUND),
            }
        }
        GET_FREE_BYTES => Reply::new(vec![R_OK, 0, 0x4000_0000], 0),
        // 3dbrew FS:GetSdmcArchiveResource (0x08140000 -> result, sector bytes, cluster bytes,
        // capacity in clusters, free clusters); Azahar's 512-byte sectors, 16 KiB clusters, 8 GiB
        // free (`ArchiveManager::GetArchiveResource`). 3DS-MOON3: the old reply led with a sector
        // size of 0 and carried a sixth word
        GET_SDMC_ARCHIVE_RESOURCE => Reply::new(vec![R_OK, 512, 0x4000, 0x8_0000, 0x8_0000], 0),
        IS_SDMC_DETECTED | IS_SDMC_WRITABLE => Reply::new(vec![R_OK, 1], 0),
        GET_FORMAT_INFO => {
            let kind = request.word(0);
            if kind != ARCHIVE_SAVEDATA && kind != ARCHIVE_EXTDATA {
                host.gap(format!("fs: GetFormatInfo of archive {kind:#x} not implemented"));
                return Reply::new(vec![R_INVALID_CMD, 0, 0, 0, 0], 0);
            }
            let root = archive_root(host, kind).unwrap_or_default();
            match save_format(&root) {
                Some([size, dirs, files, duplicate]) => {
                    host.say(format!("fs: GetFormatInfo {kind:#x}: {size:#x} bytes, {dirs} dirs, {files} files"));
                    Reply::new(vec![R_OK, size, dirs, files, (duplicate != 0) as u32], 0)
                }
                None => {
                    host.say(format!("fs: GetFormatInfo {kind:#x}: not formatted"));
                    Reply::new(vec![R_NOT_FORMATTED, 0, 0, 0, 0], 0)
                }
            }
        }
        CREATE_EXT_SAVEDATA => {
            let (media, id) = (request.word(0) & 0xFF, (request.word(1) as u64) | (request.word(2) as u64) << 32);
            let (dirs, files) = (request.word(4), request.word(5));
            let root = host.save_dir.join("extdata");
            host.say(format!("fs: CreateExtSaveData media {media} id {id:#x}: {dirs} dirs, {files} files"));
            empty_archive(&root, &[]);
            match write_format(&root, [0, dirs, files, 0]) {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_WRITE_DENIED),
            }
        }
        DELETE_EXT_SAVEDATA => {
            let root = host.save_dir.join("extdata");
            host.say(format!("fs: DeleteExtSaveData id {:#x}", (request.word(1) as u64) | (request.word(2) as u64) << 32));
            empty_archive(&root, &[]);
            Reply::ok()
        }
        FORMAT_SAVEDATA => {
            let (kind, path_type) = (request.word(0), request.word(1));
            if kind != ARCHIVE_SAVEDATA || path_type != 1 {
                host.gap(format!("fs: FormatSaveData of archive {kind:#x} (path type {path_type}) refused"));
                return Reply::err(R_INVALID_CMD);
            }
            let (blocks, dirs, files, duplicate) =
                (request.word(3), request.word(4), request.word(5), request.word(8) & 0xFF);
            // a format empties the save data (not the other archives kept under its folder here)
            empty_archive(&host.save_dir, &SAVE_ROOT_KEEPS);
            host.say(format!("fs: FormatSaveData {blocks} blocks, {dirs} dirs, {files} files"));
            match write_format(&host.save_dir, [blocks.wrapping_mul(512), dirs, files, duplicate]) {
                Ok(()) => Reply::ok(),
                Err(_) => Reply::err(R_WRITE_DENIED),
            }
        }
        other => {
            host.gap(format!("fs: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

pub fn file_command(
    host: &Host,
    process: &Process3ds,
    _tls: u32,
    id: u32,
    request: &Request,
) -> Reply {
    match request.cmd {
        FILE_SET_PRIORITY | FILE_GET_PRIORITY => {
            let mut state = host.state.lock().unwrap();
            let Some(file) = state.files.get_mut(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            if request.cmd == FILE_SET_PRIORITY {
                file.priority = request.word(0);
                Reply::ok()
            } else {
                Reply::new(vec![R_OK, file.priority], 0)
            }
        }
        FILE_OPEN_LINK => {
            // a read-only file (the RomFS image, a read-only open) gets a session of its own over
            // the same bytes; a writable one would need shared contents between two sessions
            let linked = {
                let state = host.state.lock().unwrap();
                state.files.get(&id).map(|file| match (&file.source, file.writable) {
                    (FileSource::Image { reader, base, size }, _) => Some(FileSource::Image { reader: reader.clone(), base: *base, size: *size }),
                    (FileSource::Memory(bytes), false) => Some(FileSource::Memory(bytes.clone())),
                    (FileSource::Memory(_), true) => None,
                }).map(|source| (source, state.files[&id].path.clone()))
            };
            match linked {
                None => Reply::err(R_INVALID_ARCHIVE),
                Some((None, path)) => {
                    host.gap(format!("fs: OpenLinkFile of the writable file {path:?} not built"));
                    Reply::err(R_INVALID_CMD)
                }
                Some((Some(source), path)) => {
                    let (handle, _) = host.open_file_session(source, path, false);
                    Reply::new(vec![R_OK, 0x10, handle], 2)
                }
            }
        }
        FILE_READ => {
            // 3dbrew FSFile:Read: words 1-2 = offset, word 3 = size, translate = buffer
            let offset = (request.word(0) as u64) | ((request.word(1) as u64) << 32);
            let size = request.word(2) as usize;
            let buffer = request.translated.get(1).copied().unwrap_or(0);
            let state = host.state.lock().unwrap();
            let Some(file) = state.files.get(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            if offset > file.source.len() {
                return Reply::err(R_END_OF_FILE);
            }
            let chunk = file.source.read(offset, size);
            process.memory.write_bytes(buffer, &chunk);
            // 3DS-W5b: the reads are named (bounded) so loaded data can be traced to its bytes
            static READS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 300 {
                host.say(format!("fs: read file {id:#x} offset {offset:#x} size {size:#x} -> {buffer:#x} ({} bytes)", chunk.len()));
            }
            Reply::new(vec![R_OK, chunk.len() as u32], 0)
        }
        FILE_WRITE => {
            // 3dbrew FSFile:Write: words 1-2 = offset, word 3 = size, word 4 = option, translate
            let offset = (request.word(0) as u64) | ((request.word(1) as u64) << 32);
            let size = request.word(2) as usize;
            let buffer = request.translated.get(1).copied().unwrap_or(0);
            let mut state = host.state.lock().unwrap();
            let Some(file) = state.files.get_mut(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            if !file.writable {
                return Reply::err(R_WRITE_DENIED);
            }
            let mut chunk = vec![0u8; size];
            process.memory.read_bytes(buffer, &mut chunk);
            if file.write(offset as usize, &chunk) {
                file.pos = offset + size as u64;
                // response: result, bytes written
                Reply::new(vec![R_OK, size as u32], 0)
            } else {
                Reply::err(R_INVALID_ARCHIVE)
            }
        }
        FILE_GET_SIZE => {
            let state = host.state.lock().unwrap();
            let Some(file) = state.files.get(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            let size = file.source.len();
            Reply::new(vec![R_OK, size as u32, (size >> 32) as u32], 0)
        }
        FILE_SET_SIZE => {
            let size = ((request.word(0) as u64) | ((request.word(1) as u64) << 32)) as usize;
            let mut state = host.state.lock().unwrap();
            let Some(file) = state.files.get_mut(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            file.set_size(size);
            Reply::ok()
        }
        FILE_GET_ATTRIBUTES => Reply::new(vec![R_OK, 0], 0),
        FILE_FLUSH => {
            let mut state = host.state.lock().unwrap();
            if let Some(file) = state.files.get_mut(&id) {
                if file.dirty {
                    if let FileSource::Memory(bytes) = &file.source {
                        let _ = std::fs::write(&file.path, bytes);
                    }
                    file.dirty = false;
                }
            }
            Reply::ok()
        }
        FILE_CLOSE => {
            let mut state = host.state.lock().unwrap();
            if let Some(file) = state.files.remove(&id) {
                if file.dirty {
                    if let FileSource::Memory(bytes) = &file.source {
                        let _ = std::fs::write(&file.path, bytes);
                    }
                }
            }
            state.sessions.retain(|_, service| *service != crate::hle::Service::File(id));
            Reply::ok()
        }
        other => {
            host.gap(format!("fs: file command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

pub fn dir_command(
    host: &Host,
    process: &Process3ds,
    _tls: u32,
    id: u32,
    request: &Request,
) -> Reply {
    match request.cmd {
        DIR_READ => {
            // request: word1 = max entries; translate: static buffer descriptor + pointer
            // 3dbrew Directory:Read (0x08010042): word 1 entry count, then a mapped write buffer
            // ((size << 4) | 0xC, pointer). 3DS-MOON3: the size was read as a static buffer's
            // (`>> 14`), so a mapped buffer of fewer than 30 entries took none
            let max = request.word(0) as usize;
            let descriptor = request.translated.first().copied().unwrap_or(0);
            let buffer = request.translated.get(1).copied().unwrap_or(0);
            let bytes = if descriptor & 0xF == 0x2 { descriptor >> 14 } else { descriptor >> 4 };
            let buffer_entries = bytes as usize / 0x228;
            let take = if max == 0 { buffer_entries } else { max.min(buffer_entries) };
            let mut state = host.state.lock().unwrap();
            let Some(dir) = state.dirs.get_mut(&id) else {
                return Reply::err(R_INVALID_ARCHIVE);
            };
            let start = dir.index;
            let end = (start + take).min(dir.entries.len());
            let names: Vec<String> = dir.entries[start..end].to_vec();
            let folder = dir.path.clone();
            dir.index = end;
            let count = names.len();
            drop(state);
            for (slot, name) in names.iter().enumerate() {
                let at = buffer + (slot * 0x228) as u32;
                process.memory.write_bytes(at, &dir_entry(name, std::fs::metadata(folder.join(name)).ok()));
            }
            Reply::new(vec![R_OK, count as u32], 0)
        }
        DIR_CLOSE => {
            host.state.lock().unwrap().dirs.remove(&id);
            Reply::ok()
        }
        other => {
            host.gap(format!("fs: directory command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_parent_dirs_is_refused() {
        let root = Path::new("C:/data");
        assert!(resolve(root, "System/hello.bin").is_some());
        assert!(resolve(root, "../escape").is_none());
        assert!(resolve(root, "/System/x").is_some());
    }
}
