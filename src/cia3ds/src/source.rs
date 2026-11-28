//! The decrypt-on-read source: a `File`-backed reader over **absolute dump
//! offsets** that returns plaintext for CIA, `.3ds` (NCSD partition 0) and bare
//! NCCH images.
//!
//! `open` parses the container, the NCCH header and the ExeFS table, resolves
//! the primary/secondary keys (including seed crypto and the fixed-key and
//! no-crypto flags), verifies the three stored NCCH hashes (and non-zero
//! per-file ExeFS hashes) and then serves positional reads. Encrypted ranges
//! are decrypted inside the requested window (a 16-byte-aligned covering
//! window, then the requested slice), so unaligned reads and reads spanning
//! region boundaries are correct and memory stays bounded.

use std::fmt;
use std::fs::File;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::cia::{CiaError, CiaFormat};
use crate::crypto::{cbc_decrypt, ctr_xor, CryptoError};
use crate::keys::{KeyBag, KeyError};
use crate::ncch::{
    add_blocks, CryptoMode, ExeFsEntry, KeyKind, Ncch, NcchError, EXEFS_HEADER_SIZE, EXHEADER_SIZE,
    NCCH_HEADER_SIZE, PRIMARY_KEY_SLOT,
};
use crate::seeddb::{SeedDb, SeedDbError};

/// The largest single `read_at` request; W3 stages in chunks at or below it.
pub const MAX_READ: u64 = 16 * 1024 * 1024;

/// The NCSD partition-table media unit.
pub const NCSD_MEDIA_UNIT: u64 = 0x200;

/// The NCSD header bytes this reader needs (magic, title, partition table).
pub const NCSD_HEADER_SIZE: usize = 0x200;

/// Which container the file was detected as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerKind {
    /// A CIA archive.
    Cia,
    /// An NCSD (`.3ds`); partition 0 is the NCCH.
    Ncsd,
    /// A bare NCCH at file offset 0.
    Ncch,
}

/// A typed open/read failure. No message prints a key value.
#[derive(Debug)]
pub enum SourceError {
    /// The underlying file could not be read.
    Io(io::Error),
    /// The file is smaller than any supported container header.
    ContainerTooShort { len: u64 },
    /// The first bytes are neither a CIA header nor NCSD/NCCH magic.
    UnknownContainer,
    /// The NCSD header does not describe partition 0.
    NcsdMissingPartitionZero,
    /// The NCSD partition 0 range does not fit the file.
    NcsdPartitionOutOfBounds {
        offset: u64,
        size: u64,
        file_len: u64,
    },
    /// The CIA parser refused the file.
    Cia(CiaError),
    /// The NCCH parser refused the file.
    Ncch(NcchError),
    /// A key operation failed.
    Key(KeyError),
    /// The seed database refused the lookup or check.
    Seed(SeedDbError),
    /// A seed-crypto title needs a seed but no seeddb was supplied.
    MissingSeed { program_id: u64, check: u32 },
    /// The NCCH content size does not fit the container span.
    ContentSizeMismatch { ncch: u64, container: u64 },
    /// The content CBC layer's length is not a whole number of blocks.
    CbcSizeUnaligned { size: u64 },
    /// An AES primitive refused its input.
    Crypto(CryptoError),
    /// A stored hash did not verify: wrong keys or a damaged dump.
    HashMismatch {
        region: String,
        expected: [u8; 32],
        computed: [u8; 32],
    },
    /// A read extends past the end of the file.
    ReadOutOfRange {
        offset: u64,
        len: u64,
        file_len: u64,
    },
    /// A read is larger than [`MAX_READ`].
    ReadTooLarge { len: u64, max: u64 },
    /// The ExeFS has no such file.
    MissingExeFsFile { name: String },
    /// The `icon` file does not start with the SMDH magic.
    BadSmdh,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "the 3DS dump could not be read: {error}"),
            Self::ContainerTooShort { len } => write!(
                f,
                "the file is {len} bytes; a CIA/NCSD/NCCH header needs at least 0x200"
            ),
            Self::UnknownContainer => write!(
                f,
                "the file is not a CIA (no 0x2020 header size), an NCSD (`.3ds`, no NCSD magic) \
                 or a bare NCCH (no NCCH magic at 0x100)"
            ),
            Self::NcsdMissingPartitionZero => write!(
                f,
                "the `.3ds` NCSD header has no partition 0 (the executable NCCH)"
            ),
            Self::NcsdPartitionOutOfBounds {
                offset,
                size,
                file_len,
            } => write!(
                f,
                "the `.3ds` partition 0 at 0x{offset:X} + 0x{size:X} exceeds the file \
                 (0x{file_len:X})"
            ),
            Self::Cia(error) => error.fmt(f),
            Self::Ncch(error) => error.fmt(f),
            Self::Key(error) => error.fmt(f),
            Self::Seed(error) => error.fmt(f),
            Self::MissingSeed { program_id, check } => write!(
                f,
                "title 0x{program_id:016X} uses seed crypto (header check 0x{check:08X}) but no \
                 seed is available; provide a seeddb.bin (NXRS_3DS_SEEDDB or the keys folder)"
            ),
            Self::ContentSizeMismatch { ncch, container } => write!(
                f,
                "the NCCH content size 0x{ncch:X} exceeds its container span 0x{container:X}"
            ),
            Self::CbcSizeUnaligned { size } => write!(
                f,
                "the CIA content CBC layer is 0x{size:X} bytes, not a whole number of 16-byte blocks"
            ),
            Self::Crypto(error) => error.fmt(f),
            Self::HashMismatch {
                region,
                expected,
                computed,
            } => write!(
                f,
                "the {region} SHA-256 does not verify (stored {}, computed {}); the dump is \
                 encrypted with a different 3DS key set (pass --3ds-keys <aes_keys.txt|boot9.bin>) \
                 or is damaged",
                hex32(expected),
                hex32(computed)
            ),
            Self::ReadOutOfRange {
                offset,
                len,
                file_len,
            } => write!(
                f,
                "the read at 0x{offset:X} + 0x{len:X} exceeds the file (0x{file_len:X})"
            ),
            Self::ReadTooLarge { len, max } => write!(
                f,
                "the read is 0x{len:X} bytes; a single read is capped at 0x{max:X}"
            ),
            Self::MissingExeFsFile { name } => {
                write!(f, "the ExeFS has no `{name}` file")
            }
            Self::BadSmdh => write!(
                f,
                "the ExeFS `icon` file does not start with the `SMDH` magic"
            ),
        }
    }
}

impl std::error::Error for SourceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Cia(error) => Some(error),
            Self::Ncch(error) => Some(error),
            Self::Key(error) => Some(error),
            Self::Seed(error) => Some(error),
            Self::Crypto(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for SourceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<CiaError> for SourceError {
    fn from(error: CiaError) -> Self {
        Self::Cia(error)
    }
}

impl From<NcchError> for SourceError {
    fn from(error: NcchError) -> Self {
        Self::Ncch(error)
    }
}

impl From<KeyError> for SourceError {
    fn from(error: KeyError) -> Self {
        Self::Key(error)
    }
}

impl From<SeedDbError> for SourceError {
    fn from(error: SeedDbError) -> Self {
        Self::Seed(error)
    }
}

impl From<CryptoError> for SourceError {
    fn from(error: CryptoError) -> Self {
        Self::Crypto(error)
    }
}

#[derive(Clone, Copy)]
struct ContentCbc {
    key: [u8; 16],
    iv: [u8; 16],
    size: u64,
}

struct AbsoluteRegion {
    start: u64,
    end: u64,
    key: [u8; 16],
    counter: [u8; 16],
}

/// A decrypt-on-read source over one 3DS dump. It owns its `File` and derived
/// keys; it is `Send + Sync` and intentionally has no `Debug` (which would
/// print key material).
pub struct DecryptingSource {
    file: File,
    file_len: u64,
    kind: ContainerKind,
    content0_offset: u64,
    container_content_size: u64,
    ncch: Ncch,
    primary_key: [u8; 16],
    secondary_key: [u8; 16],
    regions: Vec<AbsoluteRegion>,
    cbc: Option<ContentCbc>,
}

impl DecryptingSource {
    /// Opens a CIA, `.3ds` (NCSD partition 0) or bare NCCH dump. Seed-crypto
    /// titles are refused with a named error because no seeddb is supplied;
    /// use [`DecryptingSource::open_with_seeddb`] for those.
    pub fn open(path: &Path, keys: &KeyBag) -> Result<Self, SourceError> {
        Self::open_with_seeddb(path, keys, None)
    }

    /// Opens a dump and resolves a seed-crypto title's secondary key from
    /// `seeddb`.
    pub fn open_with_seeddb(
        path: &Path,
        keys: &KeyBag,
        seeddb: Option<&SeedDb>,
    ) -> Result<Self, SourceError> {
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if file_len < 0x200 {
            return Err(SourceError::ContainerTooShort { len: file_len });
        }
        let head = read_file_at(&file, 0, NCSD_HEADER_SIZE)?;
        let (kind, content0_offset, container_content_size, cbc) =
            detect_container(&file, file_len, &head, keys)?;

        let ncch_header = read_ncch_header(&file, content0_offset, cbc.as_ref())?;
        let ncch = Ncch::parse(&ncch_header)?;
        if ncch.content_size() > container_content_size {
            return Err(SourceError::ContentSizeMismatch {
                ncch: ncch.content_size(),
                container: container_content_size,
            });
        }

        let (primary_key, secondary_key) = resolve_keys(&ncch, keys, seeddb)?;
        let mut source = Self {
            file,
            file_len,
            kind,
            content0_offset,
            container_content_size,
            ncch,
            primary_key,
            secondary_key,
            regions: Vec::new(),
            cbc,
        };
        source.rebuild_absolute_regions();
        source.verify_exheader()?;
        source.parse_exefs()?;
        source.rebuild_absolute_regions();
        source.verify_hashes()?;
        Ok(source)
    }

    fn rebuild_absolute_regions(&mut self) {
        self.regions = self
            .ncch
            .encrypted_regions()
            .iter()
            .map(|region| AbsoluteRegion {
                start: self.content0_offset + region.start,
                end: self.content0_offset + region.end(),
                key: match region.key {
                    KeyKind::Primary => self.primary_key,
                    KeyKind::Secondary => self.secondary_key,
                },
                counter: region.counter,
            })
            .collect();
    }

    fn parse_exefs(&mut self) -> Result<(), SourceError> {
        let Some(exefs_offset) = self.ncch.exefs_offset() else {
            return Ok(());
        };
        let start = self.content0_offset + exefs_offset;
        let raw = self.read_pre_ctr(start, start + EXEFS_HEADER_SIZE)?;
        let header = if self.ncch.crypto_mode() == CryptoMode::None {
            raw
        } else {
            let mut header = raw;
            ctr_xor(
                &self.primary_key,
                &self.ncch.base_counter(crate::ncch::COUNTER_EXEFS),
                &mut header,
            );
            header
        };
        let header: [u8; EXEFS_HEADER_SIZE as usize] = header.try_into().map_err(|_| {
            SourceError::Ncch(NcchError::TooShort {
                len: EXEFS_HEADER_SIZE as usize,
                needed: EXEFS_HEADER_SIZE as usize,
            })
        })?;
        self.ncch.parse_exefs(&header)?;
        Ok(())
    }

    /// Reads `len` bytes of plaintext at the absolute dump `offset`.
    pub fn read_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, SourceError> {
        if len > MAX_READ {
            return Err(SourceError::ReadTooLarge { len, max: MAX_READ });
        }
        let end = offset.checked_add(len).ok_or(SourceError::ReadOutOfRange {
            offset,
            len,
            file_len: self.file_len,
        })?;
        if end > self.file_len {
            return Err(SourceError::ReadOutOfRange {
                offset,
                len,
                file_len: self.file_len,
            });
        }
        if len == 0 {
            return Ok(Vec::new());
        }
        let mut out = self.read_pre_ctr(offset, end)?;
        for region in &self.regions {
            let start = offset.max(region.start);
            let finish = end.min(region.end);
            if start >= finish {
                continue;
            }
            let window_start = start & !15;
            let window_end = ((finish + 15) & !15).min(self.file_len);
            let mut window = if window_start >= offset && window_end <= end {
                out[(window_start - offset) as usize..(window_end - offset) as usize].to_vec()
            } else {
                self.read_pre_ctr(window_start, window_end)?
            };
            let blocks = (window_start - region.start) / 16;
            let counter = add_blocks(region.counter, blocks);
            ctr_xor(&region.key, &counter, &mut window);
            let from = (start - window_start) as usize;
            let to = from + (finish - start) as usize;
            out[(start - offset) as usize..(finish - offset) as usize]
                .copy_from_slice(&window[from..to]);
        }
        Ok(out)
    }

    fn read_pre_ctr(&self, start: u64, end: u64) -> Result<Vec<u8>, SourceError> {
        let Some(cbc) = self.cbc else {
            return Ok(read_file_at(&self.file, start, (end - start) as usize)?);
        };
        let content_end = self.content0_offset + cbc.size;
        let mut out = Vec::with_capacity((end - start) as usize);
        let mut position = start;
        while position < end {
            if position < self.content0_offset {
                let segment_end = end.min(self.content0_offset);
                out.extend_from_slice(&read_file_at(
                    &self.file,
                    position,
                    (segment_end - position) as usize,
                )?);
                position = segment_end;
            } else if position < content_end {
                let segment_end = end.min(content_end);
                out.extend_from_slice(&self.cbc_read(cbc, position, segment_end)?);
                position = segment_end;
            } else {
                out.extend_from_slice(&read_file_at(
                    &self.file,
                    position,
                    (end - position) as usize,
                )?);
                position = end;
            }
        }
        Ok(out)
    }

    fn cbc_read(&self, cbc: ContentCbc, start: u64, end: u64) -> Result<Vec<u8>, SourceError> {
        let block_start = start & !15;
        let block_end = (end + 15) & !15;
        let iv = if block_start == self.content0_offset {
            cbc.iv
        } else {
            read_file_at(&self.file, block_start - 16, 16)?
                .try_into()
                .expect("one CBC block")
        };
        let ciphertext = read_file_at(&self.file, block_start, (block_end - block_start) as usize)?;
        let plaintext = cbc_decrypt(&cbc.key, &iv, &ciphertext)?;
        Ok(plaintext[(start - block_start) as usize..(end - block_start) as usize].to_vec())
    }

    fn verify_exheader(&self) -> Result<(), SourceError> {
        if let Some(expected) = self.ncch.exheader_hash() {
            self.verify_region(
                "ExHeader",
                self.content0_offset + 0x200,
                EXHEADER_SIZE,
                expected,
            )?;
        }
        Ok(())
    }

    fn verify_hashes(&self) -> Result<(), SourceError> {
        if let (Some(expected), Some(offset), Some(size)) = (
            self.ncch.exefs_hash(),
            self.ncch.exefs_offset(),
            self.ncch.exefs_hash_size(),
        ) {
            self.verify_region("ExeFS", self.content0_offset + offset, size, expected)?;
        }
        if let (Some(expected), Some(offset), Some(size)) = (
            self.ncch.romfs_hash(),
            self.ncch.romfs_offset(),
            self.ncch.romfs_hash_size(),
        ) {
            self.verify_region("RomFS", self.content0_offset + offset, size, expected)?;
        }
        if let Some(exefs_offset) = self.ncch.exefs_offset() {
            for entry in self.ncch.exefs() {
                if entry.hash == [0u8; 32] {
                    continue;
                }
                let region = format!("ExeFS file {}", entry.name);
                self.verify_region(
                    &region,
                    self.content0_offset + exefs_offset + EXEFS_HEADER_SIZE + entry.offset,
                    entry.size,
                    entry.hash,
                )?;
            }
        }
        Ok(())
    }

    fn verify_region(
        &self,
        region: &str,
        offset: u64,
        len: u64,
        expected: [u8; 32],
    ) -> Result<(), SourceError> {
        let computed = self.hash_at(offset, len)?;
        if computed != expected {
            return Err(SourceError::HashMismatch {
                region: region.to_owned(),
                expected,
                computed,
            });
        }
        Ok(())
    }

    fn hash_at(&self, offset: u64, len: u64) -> Result<[u8; 32], SourceError> {
        let mut hasher = Sha256::new();
        let mut position = 0u64;
        while position < len {
            let chunk = (len - position).min(MAX_READ);
            hasher.update(self.read_at(offset + position, chunk)?);
            position += chunk;
        }
        Ok(hasher.finalize().into())
    }

    /// Which container the file was detected as.
    pub fn container_kind(&self) -> ContainerKind {
        self.kind
    }

    /// The absolute offset of the NCCH (content 0).
    pub fn content0_offset(&self) -> u64 {
        self.content0_offset
    }

    /// The container's content 0 span (the TMD record size for a CIA, the
    /// partition size for an NCSD, the file length for a bare NCCH).
    pub fn container_content_size(&self) -> u64 {
        self.container_content_size
    }

    /// The plaintext NCCH header.
    pub fn ncch_header(&self) -> &[u8; NCCH_HEADER_SIZE] {
        self.ncch.header()
    }

    /// The parsed NCCH (regions, ExeFS entries, hash targets).
    pub fn ncch(&self) -> &Ncch {
        &self.ncch
    }

    /// The ExeFS entries (name, offset relative to `exefs + 0x200`, size).
    pub fn exefs(&self) -> &[ExeFsEntry] {
        self.ncch.exefs()
    }

    /// One decrypted ExeFS file by name.
    pub fn exefs_file(&self, name: &str) -> Result<Vec<u8>, SourceError> {
        let exefs_offset =
            self.ncch
                .exefs_offset()
                .ok_or_else(|| SourceError::MissingExeFsFile {
                    name: name.to_owned(),
                })?;
        let entry = self
            .ncch
            .exefs()
            .iter()
            .find(|entry| entry.name == name)
            .ok_or_else(|| SourceError::MissingExeFsFile {
                name: name.to_owned(),
            })?;
        self.read_at(
            self.content0_offset + exefs_offset + EXEFS_HEADER_SIZE + entry.offset,
            entry.size,
        )
    }

    /// The decrypted ExeFS `icon` bytes (an SMDH image).
    pub fn icon(&self) -> Result<Vec<u8>, SourceError> {
        self.exefs_file("icon")
    }

    /// The decrypted `icon` bytes after checking the `SMDH` magic.
    pub fn smdh(&self) -> Result<Vec<u8>, SourceError> {
        let icon = self.icon()?;
        if icon.len() < 4 || &icon[..4] != b"SMDH" {
            return Err(SourceError::BadSmdh);
        }
        Ok(icon)
    }
}

/// Opens `path` and returns its `SMDH` icon, the artwork convenience a future
/// caller can use.
pub fn smdh(path: &Path, keys: &KeyBag) -> Result<Vec<u8>, SourceError> {
    DecryptingSource::open(path, keys)?.smdh()
}

fn detect_container(
    file: &File,
    file_len: u64,
    head: &[u8],
    keys: &KeyBag,
) -> Result<(ContainerKind, u64, u64, Option<ContentCbc>), SourceError> {
    if file_len >= 4 && u32_le(head, 0) == crate::cia::CIA_HEADER_SIZE {
        let prefix_len = CiaFormat::prefix_len(head)?;
        if prefix_len > file_len {
            return Err(SourceError::Cia(CiaError::SectionOutOfBounds {
                section: "prefix",
                offset: prefix_len,
                size: 0,
                limit: file_len,
            }));
        }
        let prefix = read_file_at(file, 0, prefix_len as usize)?;
        let cia = CiaFormat::parse(&prefix, file_len, keys)?;
        let cbc = match cia.content_cbc() {
            Some(key) => {
                let size = cia.content_size();
                if size % 16 != 0 {
                    return Err(SourceError::CbcSizeUnaligned { size });
                }
                Some(ContentCbc {
                    key,
                    iv: [0u8; 16],
                    size,
                })
            }
            None => None,
        };
        return Ok((
            ContainerKind::Cia,
            cia.content0_offset(),
            cia.content_size(),
            cbc,
        ));
    }
    if &head[0x100..0x104] == b"NCSD" {
        let offset_units = u64::from(u32_le(head, 0x120));
        let size_units = u64::from(u32_le(head, 0x124));
        if offset_units == 0 || size_units == 0 {
            return Err(SourceError::NcsdMissingPartitionZero);
        }
        let offset = offset_units * NCSD_MEDIA_UNIT;
        let size = size_units * NCSD_MEDIA_UNIT;
        if offset + size > file_len {
            return Err(SourceError::NcsdPartitionOutOfBounds {
                offset,
                size,
                file_len,
            });
        }
        return Ok((ContainerKind::Ncsd, offset, size, None));
    }
    if &head[0x100..0x104] == b"NCCH" {
        return Ok((ContainerKind::Ncch, 0, file_len, None));
    }
    Err(SourceError::UnknownContainer)
}

fn read_ncch_header(
    file: &File,
    content0_offset: u64,
    cbc: Option<&ContentCbc>,
) -> Result<[u8; NCCH_HEADER_SIZE], SourceError> {
    let raw = read_file_at(file, content0_offset, NCCH_HEADER_SIZE)?;
    let header = if let Some(cbc) = cbc {
        cbc_decrypt(&cbc.key, &cbc.iv, &raw)?
    } else {
        raw
    };
    header.try_into().map_err(|_| {
        SourceError::Ncch(NcchError::TooShort {
            len: NCCH_HEADER_SIZE,
            needed: NCCH_HEADER_SIZE,
        })
    })
}

fn resolve_keys(
    ncch: &Ncch,
    keys: &KeyBag,
    seeddb: Option<&SeedDb>,
) -> Result<([u8; 16], [u8; 16]), SourceError> {
    match ncch.crypto_mode() {
        CryptoMode::None => Ok(([0u8; 16], [0u8; 16])),
        CryptoMode::FixedKey => {
            let key = ncch.fixed_key();
            Ok((key, key))
        }
        CryptoMode::Normal => {
            let key_y = *ncch.key_y();
            let primary = keys.normal_key(PRIMARY_KEY_SLOT, &key_y)?;
            let secondary_key_y = if ncch.seed_required() {
                let program_id = ncch.program_id();
                let check = ncch.seed_check_word();
                let seeddb = seeddb.ok_or(SourceError::MissingSeed { program_id, check })?;
                let seed = seeddb.verified_seed(program_id, check)?;
                let mut hasher = Sha256::new();
                hasher.update(key_y);
                hasher.update(seed);
                let digest = hasher.finalize();
                let mut derived = [0u8; 16];
                derived.copy_from_slice(&digest[..16]);
                derived
            } else {
                key_y
            };
            let secondary = keys.normal_key(ncch.secondary_slot()?, &secondary_key_y)?;
            Ok((primary, secondary))
        }
    }
}

fn read_file_at(file: &File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut buffer = vec![0u8; len];
    let mut filled = 0usize;
    while filled < len {
        let read = read_into_at(file, &mut buffer[filled..], offset + filled as u64)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short read at a 3DS dump offset",
            ));
        }
        filled += read;
    }
    Ok(buffer)
}

#[cfg(windows)]
fn read_into_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buffer, offset)
}

#[cfg(unix)]
fn read_into_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buffer, offset)
}

fn u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn hex32(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<DecryptingSource>();
    }

    #[test]
    fn hex32_is_lower_case_and_full_length() {
        let text = hex32(&[0xABu8; 32]);
        assert_eq!(text.len(), 64);
        assert_eq!(&text[..4], "abab");
    }
}
