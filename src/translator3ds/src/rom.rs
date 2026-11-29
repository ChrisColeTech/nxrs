//! reads a decrypted dump (.3ds cart image, .cia or bare .cxi) for what recompiling needs
//! the code and its layout from the exe partition, the modules and their descriptions from RomFS
//! only what's needed gets loaded, dumps can be gigabytes
//! reads go through [`Blob`], the positional seek/read the Switch package's readers use
//! (`package::io::Blob`, public since 3DS-W1), so one open path serves both consoles and no read
//! holds a lock

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use cia3ds::keys::KeyBag;
use cia3ds::seeddb::SeedDb;
use cia3ds::{DecryptingSource, SourceError};
use sha2::{Digest, Sha256};

pub use translator::package::io::Blob;

/// NCSD and NCCH header offsets and sizes count in these
const MEDIA_UNIT: u64 = 0x200;
const NCCH_HEADER_SIZE: u64 = 0x200;
const EXEFS_HEADER_SIZE: u64 = 0x200;
/// RomFS tables' mark for no entry
const NONE: u32 = 0xFFFF_FFFF;

/// a positional reader a title reads its dump through: the plaintext `Blob`, or the decrypting
/// source for an encrypted dump. Reads carry an absolute dump offset, so the title's arithmetic
/// is the same for both.
pub trait ReadAt: Send + Sync {
    fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, Error>;
}

impl ReadAt for Blob {
    fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        Ok(Blob::read_at(self, offset, len)?)
    }
}

/// the decrypting source behind the reader `Title` stores; a read over the crate's cap is split
struct Decrypted {
    source: DecryptingSource,
}

impl ReadAt for Decrypted {
    fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(len as usize);
        let mut done = 0;
        while done < len {
            let chunk = (len - done).min(cia3ds::MAX_READ);
            let bytes = self
                .source
                .read_at(offset + done, chunk)
                .map_err(|error| Error(error.to_string()))?;
            out.extend_from_slice(&bytes);
            done += chunk;
        }
        Ok(out)
    }
}

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Error {
        Error(error.to_string())
    }
}

impl From<String> for Error {
    fn from(message: String) -> Error {
        Error(message)
    }
}

/// the Switch package's errors carry a path; this crate's refusals keep their own verbatim text
impl From<translator::package::PackageError> for Error {
    fn from(error: translator::package::PackageError) -> Error {
        Error(error.to_string())
    }
}

impl From<cia3ds::KeyError> for Error {
    fn from(error: cia3ds::KeyError) -> Error {
        Error(error.to_string())
    }
}

pub(crate) fn error<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn ascii(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// where one code segment gets mapped, from the exheader
#[derive(Debug, Clone, Copy)]
pub struct CodeSetInfo {
    pub address: u32,
    /// pages it's mapped in
    pub num_pages: u32,
    /// bytes it really has
    pub size: u32,
}

impl CodeSetInfo {
    fn read(bytes: &[u8], offset: usize) -> CodeSetInfo {
        CodeSetInfo {
            address: u32_at(bytes, offset),
            num_pages: u32_at(bytes, offset + 4),
            size: u32_at(bytes, offset + 8),
        }
    }
}

/// the exheader bits recompiling cares about
#[derive(Debug, Clone)]
pub struct ExHeader {
    pub title: String,
    /// ExeFS .code is compressed
    pub compress_code: bool,
    pub text: CodeSetInfo,
    pub rodata: CodeSetInfo,
    pub data: CodeSetInfo,
    pub bss_size: u32,
}

impl ExHeader {
    /// the exheader bits read from its first 0x400 bytes
    pub fn read(ex: &[u8]) -> ExHeader {
        ExHeader {
            title: ascii(&ex[..8]),
            compress_code: ex[0x0D] & 1 != 0,
            text: CodeSetInfo::read(ex, 0x10),
            rodata: CodeSetInfo::read(ex, 0x20),
            data: CodeSetInfo::read(ex, 0x30),
            bss_size: u32_at(ex, 0x3C),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DirEntry {
    first_child: u32,
    first_file: u32,
    next_sibling: u32,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    next_sibling: u32,
    /// where its bytes start in the file data
    data_offset: u64,
    pub data_size: u64,
    pub name: String,
}

impl FileEntry {
    /// where its bytes start in the RomFS file data
    pub(crate) fn data_offset(&self) -> u64 {
        self.data_offset
    }
}

/// a RomFS dir tree, tables read in, files left in the dump
pub struct RomFs {
    /// where file data starts in the dump
    data: u64,
    dirs: Vec<u8>,
    files: Vec<u8>,
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16_lossy(&units)
}

impl RomFs {
    /// where file data starts in the dump
    pub(crate) fn data_offset(&self) -> u64 {
        self.data
    }

    fn dir(&self, offset: u32) -> Option<DirEntry> {
        let at = offset as usize;
        let entry = self.dirs.get(at..at + 0x18)?;
        let length = u32_at(entry, 0x14) as usize;
        Some(DirEntry {
            next_sibling: u32_at(entry, 0x04),
            first_child: u32_at(entry, 0x08),
            first_file: u32_at(entry, 0x0C),
            name: utf16(self.dirs.get(at + 0x18..at + 0x18 + length)?),
        })
    }

    fn file(&self, offset: u32) -> Option<FileEntry> {
        let at = offset as usize;
        let entry = self.files.get(at..at + 0x20)?;
        let length = u32_at(entry, 0x1C) as usize;
        Some(FileEntry {
            next_sibling: u32_at(entry, 0x04),
            data_offset: u64_at(entry, 0x08),
            data_size: u64_at(entry, 0x10),
            name: utf16(self.files.get(at + 0x20..at + 0x20 + length)?),
        })
    }

    pub fn root(&self) -> Result<DirEntry, Error> {
        self.dir(0).ok_or(Error("the RomFS has no root".into()))
    }

    /// folders in dir, w/ their spot in the table
    pub fn subdirs(&self, dir: &DirEntry) -> Vec<(u32, DirEntry)> {
        let mut out = Vec::new();
        let mut cursor = dir.first_child;
        while cursor != NONE {
            let Some(entry) = self.dir(cursor) else { break };
            let next = entry.next_sibling;
            out.push((cursor, entry));
            cursor = next;
        }
        out
    }

    /// files in dir, w/ their spot in the table
    pub fn files(&self, dir: &DirEntry) -> Vec<(u32, FileEntry)> {
        let mut out = Vec::new();
        let mut cursor = dir.first_file;
        while cursor != NONE {
            let Some(entry) = self.file(cursor) else {
                break;
            };
            let next = entry.next_sibling;
            out.push((cursor, entry));
            cursor = next;
        }
        out
    }

    /// a file by its / separated path, case ignored
    pub fn lookup(&self, path: &str) -> Result<FileEntry, Error> {
        let missing = || Error(format!("{path} is not in the RomFS"));
        let mut dir = self.root()?;
        // contents hang off a nameless folder under the root that no path spells out
        if let Some((_, nameless)) = self
            .subdirs(&dir)
            .into_iter()
            .find(|(_, d)| d.name.is_empty())
        {
            dir = nameless;
        }
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let name = parts.pop().ok_or_else(missing)?;
        for part in parts {
            dir = self
                .subdirs(&dir)
                .into_iter()
                .find(|(_, d)| d.name.eq_ignore_ascii_case(part))
                .map(|(_, d)| d)
                .ok_or_else(missing)?;
        }
        self.files(&dir)
            .into_iter()
            .find(|(_, f)| f.name.eq_ignore_ascii_case(name))
            .map(|(_, f)| f)
            .ok_or_else(missing)
    }
}

/// a .cia's header size, also its first field
pub(crate) const CIA_HEADER_SIZE: u32 = 0x2020;

/// where a .cia's executable content starts, and what its TMD says about it
#[derive(Debug, Clone, Copy)]
pub(crate) struct CiaExecutable {
    /// absolute dump offset of content 0 (the NCCH)
    pub offset: u64,
    /// the TMD's title id
    pub title_id: u64,
    /// content 0 carries the extra AES-CBC layer (the ticket's title key opens it)
    pub content_cbc: bool,
}

/// where a .cia's exe content starts: the one CIA walker (`cia3ds::CiaFormat::parse_layout`, which
/// the decrypting source also uses), so both agree on every signature type and content order;
/// a short or damaged header/TMD is an error, never a panic
fn cia_executable(blob: &Blob) -> Result<CiaExecutable, Error> {
    let head = blob.read_at(0, 0x20.min(blob.size))?;
    let refused = |e: cia3ds::CiaError| Error(format!("the .cia cannot be read: {e}"));
    let prefix_len = cia3ds::CiaFormat::prefix_len(&head).map_err(refused)?;
    if prefix_len > blob.size {
        return error(format!(
            "the .cia is cut short: its header and TMD need 0x{prefix_len:X} bytes, the file has 0x{:X}",
            blob.size
        ));
    }
    let prefix = blob.read_at(0, prefix_len)?;
    // the title id first, so an update or DLC .cia is named before any content check
    let (tmd_offset, tmd_size) = cia3ds::CiaFormat::tmd_section(&prefix).map_err(refused)?;
    let tmd = prefix
        .get(tmd_offset as usize..(tmd_offset + tmd_size) as usize)
        .ok_or_else(|| Error("the .cia's TMD does not fit its header".into()))?;
    let (title_id, _) = cia3ds::cia::parse_tmd(tmd).map_err(refused)?;
    match title_id >> 32 {
        0x0004_000E => return error("this .cia is an update, not a game"),
        0x0004_008C => return error("this .cia is downloadable content, not a game"),
        _ => {}
    }
    let cia = cia3ds::CiaFormat::parse_layout(&prefix, blob.size).map_err(|e| match e {
        cia3ds::CiaError::MissingContentZero | cia3ds::CiaError::MissingContentRecord { .. } => {
            Error("the .cia has no executable".into())
        }
        other => refused(other),
    })?;
    Ok(CiaExecutable {
        offset: cia.content0_offset(),
        title_id,
        content_cbc: cia.content0_cbc_layer(),
    })
}

/// a game's exe partition
pub struct Title {
    /// the dump's reader: the plaintext blob or the decrypting source
    source: Arc<dyn ReadAt>,
    program_id: u64,
    pub exheader: ExHeader,
    /// the exheader's first 0x400 bytes, as the dump carries them (staged beside the code)
    pub exheader_raw: Vec<u8>,
    /// where .code sits in the dump, and its size
    code: (u64, u64),
    /// where the ExeFS `icon` (an SMDH) sits, and its size
    icon: Option<(u64, u64)>,
    pub romfs: Option<RomFs>,
    /// read through the decrypting source (its hashes verified at open)
    encrypted: bool,
    /// a token over the decrypted bytes, so changing keys/seed re-extracts `romfs/`
    key_token: Option<String>,
}

impl Title {
    pub fn load(path: impl AsRef<Path>) -> Result<Title, Error> {
        Title::load_with(path, &KeyBag::builtin()?)
    }

    pub fn load_with(path: impl AsRef<Path>, keys: &KeyBag) -> Result<Title, Error> {
        Title::open_with(Blob::open(path.as_ref())?, keys)
    }

    pub fn load_with_seeddb(
        path: impl AsRef<Path>,
        keys: &KeyBag,
        seeddb: Option<&SeedDb>,
    ) -> Result<Title, Error> {
        Title::open_with_seeddb(Blob::open(path.as_ref())?, keys, seeddb)
    }

    /// which of the three containers the blob holds, then its exe partition
    pub fn open(blob: Blob) -> Result<Title, Error> {
        Title::open_with(blob, &KeyBag::builtin()?)
    }

    pub fn open_with(blob: Blob, keys: &KeyBag) -> Result<Title, Error> {
        Title::open_with_seeddb(blob, keys, None)
    }

    pub fn open_with_seeddb(
        blob: Blob,
        keys: &KeyBag,
        seeddb: Option<&SeedDb>,
    ) -> Result<Title, Error> {
        // a cart image has the exe as its first partition, a .cia as its first content, a .cxi is just that partition
        let start = blob.read_at(0, 0x200)?;
        let ncch = match &start[0x100..0x104] {
            b"NCSD" => u32_at(&start, 0x120) as u64 * MEDIA_UNIT,
            b"NCCH" => 0,
            _ if u32_at(&start, 0) == CIA_HEADER_SIZE => {
                let exe = cia_executable(&blob)?;
                if exe.content_cbc {
                    // the content layer hides the NCCH header; the source decrypts it
                    let source = DecryptingSource::open_with_seeddb(&blob.path, keys, seeddb)
                        .map_err(|error| open_error(error, true))?;
                    if source.content0_offset() != exe.offset {
                        return error(format!(
                            "the .cia's content 0 is at 0x{:X} by the TMD but 0x{:X} by the reader",
                            exe.offset,
                            source.content0_offset()
                        ));
                    }
                    if source.ncch().title_id() != exe.title_id {
                        return error("the .cia's TMD title id does not match its content 0");
                    }
                    return Title::from_decrypted(source);
                }
                exe.offset
            }
            _ => return error("not a 3DS cartridge image, .cia or executable"),
        };
        Title::from_ncch_with_seeddb(blob, ncch, keys, seeddb)
    }

    /// the exe partition whose NCCH header sits at ncch in the blob, decrypted dumps only
    /// (what `open` runs after its detection, and what a bare `.app` content file goes through)
    pub fn from_ncch(blob: Blob, ncch: u64) -> Result<Title, Error> {
        Title::from_ncch_with(blob, ncch, &KeyBag::builtin()?)
    }

    pub fn from_ncch_with(blob: Blob, ncch: u64, keys: &KeyBag) -> Result<Title, Error> {
        Title::from_ncch_with_seeddb(blob, ncch, keys, None)
    }

    pub fn from_ncch_with_seeddb(
        blob: Blob,
        ncch: u64,
        keys: &KeyBag,
        seeddb: Option<&SeedDb>,
    ) -> Result<Title, Error> {
        let header = blob.read_at(ncch, NCCH_HEADER_SIZE)?;
        let magic = &header[0x100..0x104] == b"NCCH";
        let no_crypto = header[0x18F] & 0x04 != 0;
        let probed = magic && stored_exheader_hash(&header).is_some();
        // the ExHeader hash is the probe: it matches only when the ExHeader is already plaintext
        if magic && (no_crypto || exheader_matches(&blob, ncch, &header)?) {
            return Title::from_source(Arc::new(blob), ncch, &header, false);
        }
        let source = match DecryptingSource::open_with_seeddb(&blob.path, keys, seeddb) {
            Ok(source) => source,
            Err(SourceError::UnknownContainer) if !magic => {
                return error("the executable partition has no NCCH header");
            }
            Err(error) => return Err(open_error(error, probed)),
        };
        if source.content0_offset() != ncch {
            return error(format!(
                "the NCCH is at 0x{ncch:X} but the reader's content 0 is at 0x{:X}",
                source.content0_offset()
            ));
        }
        Title::from_decrypted(source)
    }

    /// the title behind a decrypting source whose hashes already verified at open
    fn from_decrypted(source: DecryptingSource) -> Result<Title, Error> {
        let ncch = source.content0_offset();
        let header = *source.ncch_header();
        Title::from_source(Arc::new(Decrypted { source }), ncch, &header, true)
    }

    /// the exe partition read through source, whose plaintext NCCH header is header
    fn from_source(
        source: Arc<dyn ReadAt>,
        ncch: u64,
        header: &[u8],
        encrypted: bool,
    ) -> Result<Title, Error> {
        if &header[0x100..0x104] != b"NCCH" {
            return error("the executable partition has no NCCH header");
        }
        let flags = &header[0x188..0x190];
        let program_id = u64_at(header, 0x118);
        let exefs = ncch + u32_at(header, 0x1A0) as u64 * MEDIA_UNIT;
        let romfs_offset = ncch + u32_at(header, 0x1B0) as u64 * MEDIA_UNIT;
        let has_romfs = u32_at(header, 0x1B4) != 0 && flags[7] & 0x02 == 0;

        let exheader_raw = source.read_at(ncch + NCCH_HEADER_SIZE, 0x400)?;
        let exheader = ExHeader::read(&exheader_raw);

        // ten files, a name, offset past the header and size each
        let table = source.read_at(exefs, EXEFS_HEADER_SIZE)?;
        let entry = |name: &str| {
            table
                .as_chunks::<16>()
                .0
                .iter()
                .take(10)
                .find(|entry| ascii(&entry[..8]) == name)
                .map(|entry| {
                    (
                        exefs + EXEFS_HEADER_SIZE + u32_at(entry, 8) as u64,
                        u32_at(entry, 12) as u64,
                    )
                })
        };
        let code = entry(".code").ok_or_else(|| Error("the ExeFS has no .code".into()))?;
        let icon = entry("icon").or_else(|| entry(".icon"));

        // a RomFS the header declares but that does not parse is a damaged (or mis-decrypted)
        // dump: refused by name, never staged as "no RomFS"
        let romfs = if has_romfs {
            Some(read_romfs(source.as_ref(), romfs_offset).map_err(|e| {
                Error(format!(
                    "the dump's RomFS (at 0x{romfs_offset:X}) cannot be read: {e}"
                ))
            })?)
        } else {
            None
        };
        let mut title = Title {
            source,
            program_id,
            exheader,
            exheader_raw,
            code,
            icon,
            romfs,
            encrypted,
            key_token: None,
        };
        if encrypted {
            title.key_token = Some(title.decryption_token());
        }
        Ok(title)
    }

    /// the reader this title was opened through (shared by `DumpFiles`, never re-opened)
    pub fn source(&self) -> Arc<dyn ReadAt> {
        Arc::clone(&self.source)
    }

    /// whether the dump was encrypted and read through the decrypting source
    pub fn is_encrypted(&self) -> bool {
        self.encrypted
    }

    /// a token over the decrypted bytes for encrypted dumps (none for plaintext ones)
    pub fn key_token(&self) -> Option<&str> {
        self.key_token.as_deref()
    }

    fn decryption_token(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(&self.exheader_raw);
        if let Some(romfs) = &self.romfs {
            if let Ok(first) = self.read(romfs.data, 0x200) {
                hasher.update(&first);
            }
        }
        let digest = hasher.finalize();
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn program_id(&self) -> u64 {
        self.program_id
    }

    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, Error> {
        self.source.read_at(offset, len as u64)
    }

    /// the code, all three segments back to back, decompressed
    pub fn code(&self) -> Result<Vec<u8>, Error> {
        let raw = self.read(self.code.0, self.code.1 as usize)?;
        if self.exheader.compress_code {
            decompress(&raw)
        } else {
            Ok(raw)
        }
    }

    /// up to len bytes of a RomFS file from offset
    pub fn read_romfs(&self, file: &FileEntry, offset: u64, len: usize) -> Option<Vec<u8>> {
        let romfs = self.romfs.as_ref()?;
        let len = len.min(file.data_size.saturating_sub(offset) as usize);
        self.read(romfs.data + file.data_offset + offset, len).ok()
    }

    /// the ExeFS `icon` (an SMDH: the card's icons and titles), when the title carries one
    /// (the ExeFS names it `icon`; some tools spell it `.icon`)
    pub fn icon(&self) -> Option<Vec<u8>> {
        let (offset, size) = self.icon?;
        self.read(offset, size as usize).ok()
    }
}

/// the stored ExHeader SHA-256, unless the header carries none
fn stored_exheader_hash(header: &[u8]) -> Option<[u8; 32]> {
    let stored: [u8; 32] = header[0x160..0x180].try_into().ok()?;
    (stored != [0u8; 32]).then_some(stored)
}

/// whether the ExHeader is already plaintext: its bytes hash to the stored digest
fn exheader_matches(source: &dyn ReadAt, ncch: u64, header: &[u8]) -> Result<bool, Error> {
    let Some(expected) = stored_exheader_hash(header) else {
        return Ok(false);
    };
    let exheader = source.read_at(ncch + NCCH_HEADER_SIZE, 0x400)?;
    Ok(Sha256::digest(&exheader)[..] == expected)
}

/// an encrypted dump the built-in keys cannot open: the failing region, or the donor's line
/// when there was no ExHeader digest to probe with
fn open_error(error: SourceError, probed: bool) -> Error {
    let line = |reason: String| {
        if probed {
            Error(format!(
                "the built-in 3DS key set cannot decrypt this title ({reason})"
            ))
        } else {
            Error(format!(
                "the dump is encrypted, it has to be decrypted first ({reason})"
            ))
        }
    };
    match &error {
        SourceError::HashMismatch { region, .. } => line(format!("{region} SHA-256 mismatch")),
        SourceError::Key(_) => line(error.to_string()),
        _ => Error(error.to_string()),
    }
}

/// level 3 tables of the RomFS whose IVFC header sits at offset
fn read_romfs(source: &dyn ReadAt, offset: u64) -> Result<RomFs, Error> {
    let ivfc = source.read_at(offset, 0x60)?;
    if &ivfc[..4] != b"IVFC" {
        return error("the RomFS has no IVFC header");
    }
    // level 3 starts after the header and master hash, aligned to its own block size
    let master_hash = u32_at(&ivfc, 0x08) as u64;
    let block = 1u64 << u32_at(&ivfc, 0x0C + 2 * 0x18 + 0x10).min(31);
    let level3 = offset + (0x60 + master_hash).next_multiple_of(block);
    let header = source.read_at(level3, 0x28)?;
    if u32_at(&header, 0) != 0x28 {
        return error("the RomFS level 3 header is not 0x28 bytes");
    }
    let table = |at: usize| -> Result<Vec<u8>, Error> {
        source.read_at(
            level3 + u32_at(&header, at) as u64,
            u32_at(&header, at + 4) as u64,
        )
    };
    Ok(RomFs {
        dirs: table(0x0C)?,
        files: table(0x1C)?,
        data: level3 + u32_at(&header, 0x24) as u64,
    })
}

/// undoes the backwards LZSS the SDK packs .code with, it works from the end of the buffer to the start (nintendo pls)
pub fn decompress(compressed: &[u8]) -> Result<Vec<u8>, Error> {
    let size = compressed.len();
    if size < 8 {
        return error("compressed code shorter than its footer");
    }
    let out_size = size + u32_at(compressed, size - 4) as usize;
    let footer = u32_at(compressed, size - 8);
    // high byte counts footer plus padding, the rest how far back the compressed part starts
    let footer_size = (footer >> 24) as usize;
    let span = (footer & 0x00FF_FFFF) as usize;
    if footer_size > size || span > size {
        return error("the compressed code's footer points outside it");
    }

    let mut out = vec![0u8; out_size];
    out[..size].copy_from_slice(compressed);
    let mut index = size - footer_size;
    let stop = size - span;
    let mut cursor = out_size;
    while index > stop {
        index -= 1;
        let mut control = compressed[index];
        for _ in 0..8 {
            if index <= stop || index == 0 || cursor == 0 {
                break;
            }
            if control & 0x80 != 0 {
                if index < 2 {
                    return error("a back reference is cut short");
                }
                index -= 2;
                let pair = u16_at(compressed, index) as usize;
                // runs are never shorter than 3 or closer than 2
                let (length, distance) = ((pair >> 12) + 3, (pair & 0xFFF) + 2);
                if cursor < length {
                    return error("a run goes past the start");
                }
                for _ in 0..length {
                    let from = cursor + distance;
                    let byte = *out
                        .get(from)
                        .ok_or(Error("a run reads past the end".into()))?;
                    cursor -= 1;
                    out[cursor] = byte;
                }
            } else {
                index -= 1;
                cursor -= 1;
                out[cursor] = compressed[index];
            }
            control <<= 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// title id for test titles, no real game has it
    const PROGRAM_ID: u64 = 0x0004_0000_0FF3_DE00;

    fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
        out[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// writes a decrypted .cxi named after test and returns its path
    /// code is all text at 0x00100000, a RomFS holds files at their paths if there are any
    pub(crate) fn rom(test: &str, code: &[u8], files: &[(&str, &[u8])]) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("3dsrecomp-{test}-{}.cxi", std::process::id()));
        std::fs::write(&path, rom_bytes(code, files)).unwrap();
        path
    }

    /// the bytes of that .cxi (the title.rs fixtures build containers around them)
    pub(crate) fn rom_bytes(code: &[u8], files: &[(&str, &[u8])]) -> Vec<u8> {
        rom_bytes_icon(code, files, None)
    }

    /// the same .cxi with an ExeFS `.icon` (an SMDH) beside the `.code` when there is one
    pub(crate) fn rom_bytes_icon(
        code: &[u8],
        files: &[(&str, &[u8])],
        icon: Option<&[u8]>,
    ) -> Vec<u8> {
        // NCCH header (never encrypted), exheader after it, ExeFS at 0x600 w/ .code as its only file
        let mut out = vec![0; 0x800];
        put(&mut out, 0x100, b"NCCH");
        put(&mut out, 0x118, &PROGRAM_ID.to_le_bytes());
        out[0x18F] = 0x04;
        put(&mut out, 0x1A0, &3u32.to_le_bytes());
        put(&mut out, 0x200, b"test");
        let text = [
            0x0010_0000,
            code.len().div_ceil(0x1000) as u32,
            code.len() as u32,
        ];
        put(&mut out, 0x210, &text.map(u32::to_le_bytes).concat());
        // the stored ExHeader digest, so the probe reads the fixture as plaintext even without NoCrypto
        let exheader: [u8; 32] = Sha256::digest(&out[0x200..0x600]).into();
        put(&mut out, 0x160, &exheader);
        put(&mut out, 0x600, b".code");
        put(&mut out, 0x60C, &(code.len() as u32).to_le_bytes());
        out.extend_from_slice(code);
        if let Some(icon) = icon {
            // the .icon goes in the ExeFS's second slot, its bytes after the .code's
            let at = out.len().next_multiple_of(0x40);
            put(&mut out, 0x610, b".icon");
            put(&mut out, 0x618, &((at - 0x800) as u32).to_le_bytes());
            put(&mut out, 0x61C, &(icon.len() as u32).to_le_bytes());
            out.resize(at, 0);
            out.extend_from_slice(icon);
        }
        if !files.is_empty() {
            let (at, romfs) = (
                out.len().next_multiple_of(MEDIA_UNIT as usize),
                romfs(files),
            );
            put(
                &mut out,
                0x1B0,
                &((at as u64 / MEDIA_UNIT) as u32).to_le_bytes(),
            );
            put(
                &mut out,
                0x1B4,
                &((romfs.len() as u64).div_ceil(MEDIA_UNIT) as u32).to_le_bytes(),
            );
            out.resize(at, 0);
            out.extend(romfs);
        }
        out
    }

    /// a RomFS w/o hashes, IVFC header then level 3, files at their paths in whatever folders those need
    fn romfs(files: &[(&str, &[u8])]) -> Vec<u8> {
        // every folder's path and parent (root first) and every file's folder, name and bytes
        let mut dirs: Vec<(String, usize)> = vec![(String::new(), 0)];
        let mut leaves = Vec::new();
        for &(path, bytes) in files {
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let (mut parent, mut at) = (0, String::new());
            for part in folder.split('/').filter(|part| !part.is_empty()) {
                at = if at.is_empty() {
                    part.to_owned()
                } else {
                    format!("{at}/{part}")
                };
                parent = match dirs.iter().position(|(known, _)| *known == at) {
                    Some(index) => index,
                    None => {
                        dirs.push((at.clone(), parent));
                        dirs.len() - 1
                    }
                };
            }
            leaves.push((parent, name, bytes));
        }
        let utf16 =
            |name: &str| -> Vec<u8> { name.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let dir_names: Vec<Vec<u8>> = dirs
            .iter()
            .map(|(path, _)| utf16(path.rsplit('/').next().unwrap_or("")))
            .collect();
        let file_names: Vec<Vec<u8>> = leaves.iter().map(|(_, name, _)| utf16(name)).collect();
        // where each entry starts in its table
        let offsets = |names: &[Vec<u8>], header: usize| -> Vec<u32> {
            let mut end = 0;
            names
                .iter()
                .map(|name| {
                    let at = end;
                    end += header + name.len().next_multiple_of(4);
                    at as u32
                })
                .collect()
        };
        let (dir_at, file_at) = (offsets(&dir_names, 0x18), offsets(&file_names, 0x20));
        let first = |found: Option<usize>, at: &[u32]| found.map_or(NONE, |index| at[index]);

        let mut dir_table = Vec::new();
        for (index, &(_, parent)) in dirs.iter().enumerate() {
            let next = if index == 0 {
                None
            } else {
                (index + 1..dirs.len()).find(|&other| dirs[other].1 == parent)
            };
            let child = (1..dirs.len()).find(|&other| dirs[other].1 == index);
            let file = (0..leaves.len()).find(|&other| leaves[other].0 == index);
            let name = &dir_names[index];
            let words = [
                dir_at[parent],
                first(next, &dir_at),
                first(child, &dir_at),
                first(file, &file_at),
                NONE,
                name.len() as u32,
            ];
            dir_table.extend(words.iter().flat_map(|word| word.to_le_bytes()));
            dir_table.extend_from_slice(name);
            dir_table.resize(dir_table.len().next_multiple_of(4), 0);
        }
        let (mut file_table, mut data) = (Vec::new(), Vec::new());
        for (index, &(parent, _, bytes)) in leaves.iter().enumerate() {
            data.resize(data.len().next_multiple_of(16), 0);
            let next = (index + 1..leaves.len()).find(|&other| leaves[other].0 == parent);
            let name = &file_names[index];
            file_table.extend(
                [dir_at[parent], first(next, &file_at)]
                    .iter()
                    .flat_map(|word| word.to_le_bytes()),
            );
            file_table.extend(
                [data.len() as u64, bytes.len() as u64]
                    .iter()
                    .flat_map(|word| word.to_le_bytes()),
            );
            file_table.extend(
                [NONE, name.len() as u32]
                    .iter()
                    .flat_map(|word| word.to_le_bytes()),
            );
            file_table.extend_from_slice(name);
            file_table.resize(file_table.len().next_multiple_of(4), 0);
            data.extend_from_slice(bytes);
        }

        // IVFC header w/ no master hash and 16 byte level 3 blocks right after
        // then level 3, its header, the tables minus hash tables, and the file data
        let mut out = vec![0; 0x60];
        put(&mut out, 0, b"IVFC");
        out[0x4C] = 4;
        let (dirs_at, files_at) = (0x28, 0x28 + dir_table.len());
        let data_at = (files_at + file_table.len()).next_multiple_of(16);
        let header = [
            0x28,
            dirs_at,
            0,
            dirs_at,
            dir_table.len(),
            files_at,
            0,
            files_at,
            file_table.len(),
            data_at,
        ];
        out.extend(header.iter().flat_map(|&word| (word as u32).to_le_bytes()));
        out.extend(dir_table);
        out.extend(file_table);
        out.resize(0x60 + data_at, 0);
        out.extend(data);
        out
    }

    /// a tiny SMDH: one title (short, long, publisher, UTF-16) and a 48x48 RGB565 icon of one colour
    pub(crate) fn smdh(short: &str, long: &str, publisher: &str, pixel: u16) -> Vec<u8> {
        let utf16 =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let mut out = vec![0u8; 0x36C0];
        put(&mut out, 0, b"SMDH");
        put(&mut out, 0x10, &utf16(short));
        put(&mut out, 0x50, &utf16(long));
        put(&mut out, 0xD0, &utf16(publisher));
        let icon: Vec<u8> = (0..48 * 48).flat_map(|_| pixel.to_le_bytes()).collect();
        put(&mut out, 0x2480, &icon);
        out
    }

    /// the ExeFS `.icon` (an SMDH) reads back whole when the fixture carries one, and a title
    /// without one says so
    #[test]
    fn the_exefs_icon_reads_back() {
        let icon = smdh("Fixture", "Fixture Long", "nxrs", 0xF800);
        let path =
            std::env::temp_dir().join(format!("3dsrecomp-icon-fixture-{}.cxi", std::process::id()));
        std::fs::write(
            &path,
            rom_bytes_icon(&[1, 2, 3, 4], &[("static.crs", b"crs")], Some(&icon)),
        )
        .unwrap();
        let title = Title::load(&path).unwrap();
        assert_eq!(title.icon().unwrap(), icon);
        assert_eq!(title.code().unwrap(), [1, 2, 3, 4]);
        drop(title);
        std::fs::remove_file(path).unwrap();

        // no .icon entry: none comes back
        let path = rom("no-icon", &[1], &[]);
        let title = Title::load(&path).unwrap();
        assert!(title.icon().is_none());
        drop(title);
        std::fs::remove_file(path).unwrap();
    }

    /// the fixture reads back as the title it describes
    #[test]
    fn a_title_made_for_tests_reads_back() {
        let path = rom(
            "fixture",
            &[1, 2, 3, 4],
            &[
                ("static.crs", b"crs"),
                ("cro/Battle.cro", b"battle"),
                ("cro/Field.cro", b"field"),
            ],
        );
        let title = Title::load(&path).unwrap();
        assert_eq!(title.program_id(), PROGRAM_ID);
        assert_eq!(title.code().unwrap(), [1, 2, 3, 4]);
        assert_eq!(title.exheader.text.address, 0x0010_0000);
        let romfs = title.romfs.as_ref().unwrap();
        let read = |path: &str| {
            let file = romfs.lookup(path).unwrap();
            title.read_romfs(&file, 0, file.data_size as usize).unwrap()
        };
        assert_eq!(read("static.crs"), b"crs");
        assert_eq!(read("cro/Battle.cro"), b"battle");
        assert_eq!(read("CRO/field.cro"), b"field");
        drop(title);
        std::fs::remove_file(path).unwrap();
    }

    /// the ExHeader hash is the probe: a dump decrypted w/o fixing its flags still loads, an
    /// ExeFS whose table is unreadable is told straight, and a real encrypted dump names the keys
    #[test]
    fn the_exheader_hash_decides_plaintext() {
        let path = rom("flags-left", &[1, 2, 3, 4], &[]);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0x18F] = 0;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(Title::load(&path).unwrap().code().unwrap(), [1, 2, 3, 4]);
        // the ExeFS as a botched decryption leaves it, garbage where the names were
        put(
            &mut bytes,
            0x600,
            &[0x8F, 0x13, 0xA2, 0x07, 0x51, 0xE4, 0x3C, 0x90],
        );
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            Title::load(&path).err().unwrap().to_string(),
            "the ExeFS has no .code"
        );
        std::fs::remove_file(path).unwrap();
    }

    /// an encrypted `.cxi` reads with the synthetic keys, and the built-in or a wrong key bag
    /// is refused by name
    #[test]
    fn an_encrypted_cxi_names_the_keys() {
        let fixture = crate::testfix::build(&[1, 2, 3, 4], &[("static.crs", b"crs")], None);
        let path = crate::testfix::Temp::new("encrypted-cxi", &fixture.cxi);
        let title = Title::load_with(path.path(), &fixture.keys).unwrap();
        assert!(title.is_encrypted());
        assert!(title.key_token().is_some());
        assert_eq!(title.code().unwrap(), [1, 2, 3, 4]);
        let romfs = title.romfs.as_ref().unwrap();
        let file = romfs.lookup("static.crs").unwrap();
        assert_eq!(
            title.read_romfs(&file, 0, file.data_size as usize).unwrap(),
            b"crs"
        );
        drop(title);

        let builtin = Title::load(path.path()).err().unwrap().to_string();
        assert_eq!(
            builtin,
            "the built-in 3DS key set cannot decrypt this title (ExHeader SHA-256 mismatch)"
        );
        let wrong = Title::load_with(path.path(), &crate::testfix::cia::wrong_primary_keys());
        let wrong = wrong.err().unwrap().to_string();
        assert_eq!(wrong, builtin);
    }

    /// an encrypted `.cxi` with no stored ExHeader digest has nothing to probe: the donor refusal
    /// line is kept
    #[test]
    fn a_dump_without_a_stored_exheader_digest_keeps_the_donor_line() {
        let fixture = crate::testfix::build(&[1, 2, 3, 4], &[], None);
        let mut bytes = fixture.cxi.clone();
        bytes[0x160..0x180].fill(0);
        let path = crate::testfix::Temp::new("no-probe", &bytes);
        let message = Title::load(path.path()).err().unwrap().to_string();
        assert!(
            message.starts_with("the dump is encrypted, it has to be decrypted first"),
            "{message}"
        );
        assert!(message.contains("ExHeader SHA-256 mismatch"), "{message}");
    }

    /// a literal and a run, the tiniest stream that hits both
    #[test]
    fn backwards_lzss_decompresses() {
        // output ends in "abcabc", three literals then a run of three copying them from 3 bytes further on
        let mut stream = vec![0xFF, 0xFF];
        // the run, length and offset both 0, the shortest one there is
        stream.extend_from_slice(&0x0000u16.to_le_bytes());
        stream.extend_from_slice(b"abc");
        // control, three literals then a run, read from the high bit
        stream.push(0b0001_0000);
        // footer, 8 footer bytes, the compressed part covers all but the 2 filler bytes, and 3 more bytes come out
        let span = (stream.len() + 8 - 2) as u32;
        stream.extend_from_slice(&((8u32 << 24) | span).to_le_bytes());
        stream.extend_from_slice(&3u32.to_le_bytes());
        let out = decompress(&stream).unwrap();
        assert_eq!(&out[out.len() - 6..], b"abcabc");
    }
}
