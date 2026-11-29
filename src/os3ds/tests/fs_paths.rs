//! FSUSER over a staged tree: save-data create/open/write/delete/rename, the open flags, the
//! read-only RomFS (SelfNCCH) served from an image range

mod common;

use common::{process, staged, HEAP, TLS};
use os3ds::hle::{Request, Service, R_OK, R_PATH_NOT_FOUND};
use os3ds::services::fs;
use os3ds::Host;
use std::sync::Arc;

fn request(cmd: u32, params: Vec<u32>, translated: Vec<u32>) -> Request {
    Request { cmd, normal: params.len(), translate: translated.len(), params, translated }
}

/// OpenArchive(id) with an empty path; the archive handle. Save data is formatted first when it never
/// was (a fresh save does not open until the title formats it, as on the hardware)
fn open_archive(host: &Host, process: &runtime3ds::Process3ds, id: u32) -> u32 {
    if id == fs::ARCHIVE_SAVEDATA {
        let info = fs::command(host, process, TLS, &request(fs::GET_FORMAT_INFO, vec![id, 1, 0], vec![0, 0]));
        if info.words[0] == fs::R_NOT_FORMATTED {
            let format = vec![id, 1, 0, 0x80, 10, 20, 10, 20, 0];
            assert_eq!(fs::command(host, process, TLS, &request(fs::FORMAT_SAVEDATA, format, vec![0, 0])).words[0], R_OK);
        }
    }
    let reply = fs::command(host, process, TLS, &request(fs::OPEN_ARCHIVE, vec![id, 1, 0], vec![0, 0]));
    assert_eq!(reply.words[0], R_OK);
    reply.words[1]
}

/// an ASCII path at HEAP; (type, size, pointer)
fn path(process: &runtime3ds::Process3ds, at: u32, text: &str) -> (u32, u32, u32) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    process.memory.write_bytes(at, &bytes);
    (3, bytes.len() as u32, at)
}

fn open_file(host: &Host, process: &runtime3ds::Process3ds, archive: u32, text: &str, flags: u32) -> (u32, Option<u32>) {
    let (kind, size, at) = path(process, HEAP, text);
    let reply = fs::command(
        host,
        process,
        TLS,
        &request(fs::OPEN_FILE, vec![0, archive, 0, kind, size, flags, 0], vec![(size << 14) | 2, at]),
    );
    (reply.words[0], (reply.words[0] == R_OK).then(|| reply.words[2]))
}

fn file_id(host: &Host, handle: u32) -> u32 {
    match host.service_of(handle) {
        Some(Service::File(id)) => id,
        other => panic!("not a file session: {other:?}"),
    }
}

fn save_host(name: &str) -> (std::path::PathBuf, Arc<Host>) {
    let dir = staged(name);
    let host = Host::new(&dir, Vec::new());
    (dir, host)
}

#[test]
fn a_save_file_is_created_written_and_read_back() {
    let (dir, host) = save_host("fs-save");
    let process = process();
    let archive = open_archive(&host, &process, fs::ARCHIVE_SAVEDATA);
    // without the create flag a missing file is not found
    let (result, _) = open_file(&host, &process, archive, "/slot1.sav", 0b011);
    assert_eq!(result, R_PATH_NOT_FOUND);
    let (result, handle) = open_file(&host, &process, archive, "/slot1.sav", 0b111);
    assert_eq!(result, R_OK);
    let id = file_id(&host, handle.unwrap());
    process.memory.write_bytes(HEAP + 0x100, b"save!");
    let write = request(fs::FILE_WRITE, vec![0, 0, 5, 0], vec![(5 << 4) | 0xA, HEAP + 0x100]);
    assert_eq!(fs::file_command(&host, &process, TLS, id, &write).words, vec![R_OK, 5]);
    let close = request(fs::FILE_CLOSE, vec![], vec![]);
    fs::file_command(&host, &process, TLS, id, &close);
    assert_eq!(std::fs::read(dir.join("save/slot1.sav")).unwrap(), b"save!");
    // reopened read-only: the bytes and the size
    let (_, handle) = open_file(&host, &process, archive, "/slot1.sav", 0b001);
    let id = file_id(&host, handle.unwrap());
    let size = fs::file_command(&host, &process, TLS, id, &request(fs::FILE_GET_SIZE, vec![], vec![]));
    assert_eq!(size.words, vec![R_OK, 5, 0]);
    let read = request(fs::FILE_READ, vec![1, 0, 3], vec![(3 << 4) | 0xC, HEAP + 0x200]);
    assert_eq!(fs::file_command(&host, &process, TLS, id, &read).words, vec![R_OK, 3]);
    let mut out = [0u8; 3];
    process.memory.read_bytes(HEAP + 0x200, &mut out);
    assert_eq!(&out, b"ave");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn delete_and_rename_change_the_save_tree() {
    let (dir, host) = save_host("fs-rename");
    let process = process();
    std::fs::write(dir.join("save/a.bin"), b"a").unwrap();
    let archive = open_archive(&host, &process, fs::ARCHIVE_SAVEDATA);
    let (_, ss, sp) = path(&process, HEAP, "/a.bin");
    let (_, ts, tp) = path(&process, HEAP + 0x80, "/b.bin");
    let rename = request(
        fs::RENAME_FILE,
        vec![0, archive, 0, 3, ss, archive, 0, 3, ts],
        vec![(ss << 14) | 2, sp, (ts << 14) | 0x402, tp],
    );
    assert_eq!(fs::command(&host, &process, TLS, &rename).words[0], R_OK);
    assert!(dir.join("save/b.bin").exists() && !dir.join("save/a.bin").exists());
    let delete = request(fs::DELETE_FILE, vec![0, archive, 0, 3, ts], vec![(ts << 14) | 2, tp]);
    assert_eq!(fs::command(&host, &process, TLS, &delete).words[0], R_OK);
    assert!(!dir.join("save/b.bin").exists());
    // deleting it again is a not-found, never a silent success
    assert_eq!(fs::command(&host, &process, TLS, &delete).words[0], R_PATH_NOT_FOUND);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_path_cannot_climb_out_of_its_archive() {
    let (dir, host) = save_host("fs-escape");
    let process = process();
    let archive = open_archive(&host, &process, fs::ARCHIVE_SAVEDATA);
    let (result, _) = open_file(&host, &process, archive, "/../escape.bin", 0b111);
    assert_eq!(result, R_PATH_NOT_FOUND);
    assert!(!dir.join("escape.bin").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// 3DS-W5b: ControlArchive action 0 (commit save data) succeeds on an open archive (the writes
/// are already on disk), an unknown action is a gap, an unknown archive is refused
/// 3DS-MOON: Moon's SDK opens fs:USER with InitializeWithSdkVersion and sets the session
/// priority; both were refused and the title threw a fatal err:f (result 0xD8E007F0)
#[test]
fn initialize_with_sdk_version_and_the_priority_answer() {
    let (dir, host) = save_host("fs-init");
    let process = process();
    let call = |cmd: u32, params: Vec<u32>, translated: Vec<u32>| {
        fs::command(&host, &process, TLS, &request(cmd, params, translated)).words
    };
    assert_eq!(call(fs::INITIALIZE_WITH_SDK_VERSION, vec![0x0B00_02C8], vec![0x20, 0]), vec![R_OK]);
    assert_eq!(call(fs::GET_PRIORITY, vec![], vec![]), vec![R_OK, 0]);
    assert_eq!(call(fs::SET_PRIORITY, vec![4], vec![]), vec![R_OK]);
    assert_eq!(call(fs::GET_PRIORITY, vec![], vec![]), vec![R_OK, 4], "the priority reads back");
    assert!(host.gaps().is_empty(), "nothing refused");
    let _ = std::fs::remove_dir_all(dir);
}

/// C-27 (Moon): a fresh save reads as not formatted, FormatSaveData formats it (and empties it, keeping
/// extdata), after which GetFormatInfo answers what the format asked; a save from before reads formatted
#[test]
fn save_data_formats_and_tells_its_format() {
    let (dir, host) = save_host("fs-format");
    let process = process();
    let call = |cmd: u32, params: Vec<u32>| fs::command(&host, &process, TLS, &request(cmd, params, vec![0, 0])).words;
    let _ = std::fs::remove_dir_all(&host.save_dir);
    std::fs::create_dir_all(host.save_dir.join("extdata")).unwrap();
    let info = |call: &dyn Fn(u32, Vec<u32>) -> Vec<u32>| call(fs::GET_FORMAT_INFO, vec![fs::ARCHIVE_SAVEDATA, 1, 0]);
    assert_eq!(info(&call), vec![fs::R_NOT_FORMATTED, 0, 0, 0, 0]);
    // neither opens before the title formats/creates it
    assert_eq!(call(fs::OPEN_ARCHIVE, vec![fs::ARCHIVE_SAVEDATA, 1, 0])[0], fs::R_NOT_FORMATTED);
    assert_eq!(call(fs::OPEN_ARCHIVE, vec![fs::ARCHIVE_EXTDATA, 2, 12])[0], os3ds::hle::R_PATH_NOT_FOUND);
    std::fs::write(host.save_dir.join("old"), b"stale").unwrap();
    // archive, path type empty, size 0, 0x80 blocks, 10 dirs, 20 files, buckets, duplicate data
    let format = vec![fs::ARCHIVE_SAVEDATA, 1, 0, 0x80, 10, 20, 10, 20, 1];
    assert_eq!(call(fs::FORMAT_SAVEDATA, format), vec![R_OK]);
    assert_eq!(info(&call), vec![R_OK, 0x80 * 512, 10, 20, 1]);
    assert!(!host.save_dir.join("old").exists(), "a format empties the save");
    assert!(host.save_dir.join("extdata").is_dir(), "and keeps the other archives");
    // a save written before the format file reads as formatted
    std::fs::remove_file(host.save_dir.join(".nxrs-format")).unwrap();
    std::fs::write(host.save_dir.join("main"), b"save").unwrap();
    assert_eq!(info(&call)[0], R_OK);
    // ExtData: not formatted until CreateExtSaveData (media 1, id 0x1648, 8 dirs, 16 files) made it
    let ext = |call: &dyn Fn(u32, Vec<u32>) -> Vec<u32>| call(fs::GET_FORMAT_INFO, vec![fs::ARCHIVE_EXTDATA, 2, 12]);
    assert_eq!(ext(&call)[0], fs::R_NOT_FORMATTED);
    assert_eq!(call(fs::CREATE_EXT_SAVEDATA, vec![1, 0x1648, 0, 0, 8, 16, 0, 0, 0x36C0]), vec![R_OK]);
    assert_eq!(ext(&call), vec![R_OK, 0, 8, 16, 0]);
    assert_eq!(call(fs::DELETE_EXT_SAVEDATA, vec![1, 0x1648, 0, 0]), vec![R_OK]);
    assert_eq!(ext(&call)[0], fs::R_NOT_FORMATTED);
    assert!(host.gaps().is_empty(), "nothing refused");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn control_archive_commits_the_save_data() {
    let (dir, host) = save_host("fs-commit");
    let process = process();
    let archive = open_archive(&host, &process, fs::ARCHIVE_SAVEDATA);
    let control = |handle: u32, action: u32| {
        fs::command(&host, &process, TLS, &request(fs::CONTROL_ARCHIVE, vec![handle, 0, action, 0, 0], vec![0, 0, 0, 0]))
            .words[0]
    };
    assert_eq!(control(archive, 0), R_OK);
    assert_ne!(control(archive, 1), R_OK);
    assert_eq!(host.gaps().len(), 1);
    assert_ne!(control(archive + 0x100, 0), R_OK);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_self_ncch_romfs_reads_the_image_range_and_refuses_writes() {
    let (dir, host) = save_host("fs-romfs");
    let process = process();
    // an "image" whose RomFS level 3 starts at 0x10
    let image = dir.join("image.bin");
    let mut bytes = vec![0xEEu8; 0x10];
    bytes.extend_from_slice(b"IVFC-level-3 data");
    std::fs::write(&image, &bytes).unwrap();
    host.set_romfs_image(std::sync::Arc::new(os3ds::hle::FileImage(image.clone())), 0x10, 17);
    // OpenFileDirectly(SelfNCCH, empty archive path, the 0xC-byte all-zero binary lowpath)
    process.memory.write_bytes(HEAP, &[0u8; 0xC]);
    let open = request(
        fs::OPEN_FILE_DIRECTLY,
        vec![0, fs::ARCHIVE_SELF_NCCH, 1, 0, 2, 0xC, 1, 0],
        vec![2, 0, (0xC << 14) | 0x402, HEAP],
    );
    let reply = fs::command(&host, &process, TLS, &open);
    assert_eq!(reply.words[0], R_OK, "{:?}", host.gaps());
    let id = file_id(&host, reply.words[2]);
    let read = request(fs::FILE_READ, vec![0, 0, 4], vec![(4 << 4) | 0xC, HEAP + 0x100]);
    assert_eq!(fs::file_command(&host, &process, TLS, id, &read).words, vec![R_OK, 4]);
    let mut out = [0u8; 4];
    process.memory.read_bytes(HEAP + 0x100, &mut out);
    assert_eq!(&out, b"IVFC");
    // 3DS-MOON3: OpenLinkFile hands a second session over the same image (Moon at boot)
    let link = fs::file_command(&host, &process, TLS, id, &request(fs::FILE_OPEN_LINK, vec![], vec![]));
    assert_eq!((link.words[0], link.words[1]), (R_OK, 0x10));
    let linked = file_id(&host, link.words[2]);
    assert_ne!(linked, id);
    let read_at_5 = request(fs::FILE_READ, vec![5, 0, 5], vec![(5 << 4) | 0xC, HEAP + 0x180]);
    assert_eq!(fs::file_command(&host, &process, TLS, linked, &read_at_5).words, vec![R_OK, 5]);
    let mut level = [0u8; 5];
    process.memory.read_bytes(HEAP + 0x180, &mut level);
    assert_eq!(&level, b"level");
    // and its session priority (Moon sets it on the linked file next)
    let set = request(fs::FILE_SET_PRIORITY, vec![3], vec![]);
    assert_eq!(fs::file_command(&host, &process, TLS, linked, &set).words, vec![R_OK]);
    let get = request(fs::FILE_GET_PRIORITY, vec![], vec![]);
    assert_eq!(fs::file_command(&host, &process, TLS, linked, &get).words, vec![R_OK, 3]);
    let write = request(fs::FILE_WRITE, vec![0, 0, 1, 0], vec![(1 << 4) | 0xA, HEAP]);
    assert_eq!(fs::file_command(&host, &process, TLS, id, &write).words[0], fs::R_WRITE_DENIED);
    // an ASCII path on SelfNCCH is not a RomFS lowpath
    let archive = open_archive(&host, &process, fs::ARCHIVE_SELF_NCCH);
    let (result, _) = open_file(&host, &process, archive, "/System/hello.bin", 1);
    assert_eq!(result, R_PATH_NOT_FOUND);
    let _ = std::fs::remove_dir_all(dir);
}

/// 3DS-MOON5 (C-39): another title's NCCH (Moon's bad-word list, system data 000400DB00010302)
/// is a title this console lacks: NotFound (0xC8804478) as the hardware says for a missing
/// title, with a gap line naming it, not an invalid archive
#[test]
fn a_missing_system_title_is_not_found() {
    let (dir, host) = save_host("fs-ncch");
    let process = process();
    let mut lowpath = 0x0004_00DB_0001_0302u64.to_le_bytes().to_vec();
    lowpath.extend_from_slice(&[0u8; 8]);
    process.memory.write_bytes(HEAP, &lowpath);
    process.memory.write_bytes(HEAP + 0x40, &[0u8; 0x14]);
    let open = request(
        fs::OPEN_FILE_DIRECTLY,
        vec![0, fs::ARCHIVE_NCCH, 2, 0x10, 2, 0x14, 1, 0],
        vec![(0x10 << 14) | 0x2, HEAP, (0x14 << 14) | 0x402, HEAP + 0x40],
    );
    assert_eq!(fs::command(&host, &process, TLS, &open).words, vec![R_PATH_NOT_FOUND]);
    assert_eq!(R_PATH_NOT_FOUND, 0xC880_4478);
    let gaps = host.gaps();
    assert!(gaps.iter().any(|(line, _)| line.contains("000400DB00010302") && line.contains("NotFound")), "{gaps:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// 3DS-MOON3: OpenDirectory carries the archive handle in words 1-2 (no transaction word);
/// reading it from word 2 refused every call as an invalid archive and Pokémon Moon showed "The
/// SD Card couldn't be recognized". A missing directory is not found; Read fills a mapped buffer
/// with each entry's kind and size; GetSdmcArchiveResource answers Azahar's four words
#[test]
fn a_directory_opens_by_its_archive_handle_and_reads_its_entries() {
    let (dir, host) = save_host("fs-dir");
    let process = process();
    let archive = open_archive(&host, &process, fs::ARCHIVE_SAVEDATA);
    std::fs::create_dir_all(dir.join("save/box/inner")).unwrap();
    std::fs::write(dir.join("save/box/data.bin"), [7u8; 5]).unwrap();
    let open = |text: &str| {
        let (kind, size, at) = path(&process, HEAP, text);
        fs::command(&host, &process, TLS, &request(fs::OPEN_DIRECTORY, vec![archive, 0, kind, size], vec![(size << 14) | 2, at]))
    };
    assert_eq!(open("/nothing").words[0], R_PATH_NOT_FOUND);
    let reply = open("/box");
    assert_eq!(reply.words[0], R_OK, "{:?}", host.log());
    let id = match host.service_of(reply.words[2]) {
        Some(Service::Dir(id)) => id,
        other => panic!("not a directory session: {other:?}"),
    };
    // a mapped write buffer for 4 entries
    let read = request(fs::DIR_READ, vec![4], vec![((4 * 0x228) << 4) | 0xC, HEAP + 0x1000]);
    assert_eq!(fs::dir_command(&host, &process, TLS, id, &read).words, vec![R_OK, 2]);
    let mut entries = vec![0u8; 2 * 0x228];
    process.memory.read_bytes(HEAP + 0x1000, &mut entries);
    let (first, second) = entries.split_at(0x228);
    assert_eq!(&first[..6], &[b'd', 0, b'a', 0, b't', 0], "data.bin first");
    assert_eq!((first[0x21C], first[0x220]), (0, 5), "a 5-byte file");
    assert_eq!(&second[..4], &[b'i', 0, b'n', 0]);
    assert_eq!(second[0x21C], 1, "inner is a directory");
    assert_eq!(fs::dir_command(&host, &process, TLS, id, &read).words, vec![R_OK, 0], "then no more");
    let resource = fs::command(&host, &process, TLS, &request(fs::GET_SDMC_ARCHIVE_RESOURCE, vec![], vec![]));
    assert_eq!(resource.words, vec![R_OK, 512, 0x4000, 0x8_0000, 0x8_0000]);
    let _ = std::fs::remove_dir_all(dir);
}
