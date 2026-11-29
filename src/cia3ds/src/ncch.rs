//! NCCH header and region parsing: flags, media unit, region map, ExeFS table
//! and the v0/v2 AES-CTR counters.
//!
//! This module is key-agnostic: it turns the plaintext 0x200-byte NCCH header
//! (and the decrypted 0x200-byte ExeFS header) into region ranges with a
//! [`KeyKind`] and a counter per region. [`crate::source::DecryptingSource`]
//! supplies the keys, resolves the seed and performs the decrypt-on-read.
//!
//! Scope is NCCH format versions 0 and 2 with `flags[6] = 0` (media unit
//! 0x200). Version 1 and a shifted media unit are named refusals, as are TWL
//! title families and malformed ExeFS tables.

use std::fmt;

/// Size of the plaintext NCCH header.
pub const NCCH_HEADER_SIZE: usize = 0x200;

/// Size of the encrypted ExHeader region at NCCH offset 0x200.
pub const EXHEADER_SIZE: u64 = 0x400;

/// Size of the ExeFS header at the ExeFS region start.
pub const EXEFS_HEADER_SIZE: u64 = 0x200;

/// Number of ExeFS entries in the header.
pub const EXEFS_ENTRIES: usize = 10;

/// The KeyX slot used for the primary key (ExHeader, ExeFS header, icon, banner).
pub const PRIMARY_KEY_SLOT: u8 = 0x2C;

/// The fixed AES key used by system titles when `flags[7] & 0x1` is set
/// (public, pinned in `docs/37-CIA-DECRYPT-PORT-PLAN.md`).
pub const SYSTEM_FIXED_KEY: [u8; 16] = [
    0x52, 0x7C, 0xE6, 0x30, 0xA9, 0xCA, 0x30, 0x5F, 0x36, 0x96, 0xF3, 0xCD, 0xE9, 0x54, 0x19, 0x4B,
];

/// CTR counter type byte: ExHeader.
pub const COUNTER_EXHEADER: u8 = 1;
/// CTR counter type byte: ExeFS.
pub const COUNTER_EXEFS: u8 = 2;
/// CTR counter type byte: RomFS.
pub const COUNTER_ROMFS: u8 = 3;

/// A typed NCCH parse failure. Messages name a field or a region, never a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NcchError {
    /// The header or ExeFS header is shorter than required.
    TooShort { len: usize, needed: usize },
    /// The header does not start with `NCCH` at 0x100.
    BadMagic,
    /// The format version is not 0 or 2 (version 1 is out of scope).
    UnsupportedVersion { version: u16 },
    /// `flags[6] != 0`: the media unit is not 0x200.
    UnsupportedMediaUnit { shift: u8 },
    /// A TWL (DSi) title family.
    TwlTitle { title_id: u64 },
    /// The ExHeader size is neither absent nor the pinned 0x400.
    UnsupportedExHeaderSize { size: u64 },
    /// `flags[3]` is not one of the four known secondary slots.
    UnknownSecondarySlot { value: u8 },
    /// An ExeFS/plain/RomFS range does not fit the NCCH content size.
    RegionOutOfBounds {
        region: &'static str,
        offset: u64,
        size: u64,
        content_size: u64,
    },
    /// The ExeFS hash region is larger than the ExeFS itself.
    ExeFsHashRegionTooLarge { hash_size: u64, size: u64 },
    /// An ExeFS entry extends past the ExeFS region.
    ExeFsEntryOutOfBounds {
        name: String,
        offset: u64,
        size: u64,
        region: u64,
    },
    /// An ExeFS entry offset is not 16-byte aligned, so its CTR offset has no
    /// whole block index.
    ExeFsEntryUnaligned { name: String, offset: u64 },
    /// Two ExeFS entries overlap.
    ExeFsEntryOverlap {
        first: String,
        second: String,
        offset: u64,
    },
    /// The ExeFS/plain region offset is zero while its size is not.
    MissingRegionOffset { region: &'static str },
}

impl fmt::Display for NcchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort { len, needed } => write!(
                f,
                "the NCCH structure is {len} bytes; at least {needed} are required"
            ),
            Self::BadMagic => write!(f, "the NCCH header has no `NCCH` magic at 0x100"),
            Self::UnsupportedVersion { version } => write!(
                f,
                "NCCH format version {version} is unsupported (only versions 0 and 2 decrypt here)"
            ),
            Self::UnsupportedMediaUnit { shift } => write!(
                f,
                "NCCH flags[6] = {shift} shifts the media unit; only flags[6] = 0 (0x200) is supported"
            ),
            Self::TwlTitle { title_id } => write!(
                f,
                "title id 0x{title_id:016X} is a TWL (DSi) family; this reader refuses TWL CIAs"
            ),
            Self::UnsupportedExHeaderSize { size } => write!(
                f,
                "the NCCH ExHeader size is 0x{size:X}; only absent or 0x400 is supported"
            ),
            Self::UnknownSecondarySlot { value } => write!(
                f,
                "NCCH flags[3] = {value} does not map to a known secondary crypto slot"
            ),
            Self::RegionOutOfBounds {
                region,
                offset,
                size,
                content_size,
            } => write!(
                f,
                "the {region} region at 0x{offset:X} + 0x{size:X} does not fit the \
                 NCCH content size 0x{content_size:X}"
            ),
            Self::ExeFsHashRegionTooLarge { hash_size, size } => write!(
                f,
                "the ExeFS hash region is 0x{hash_size:X} bytes but the ExeFS is 0x{size:X}"
            ),
            Self::ExeFsEntryOutOfBounds {
                name,
                offset,
                size,
                region,
            } => write!(
                f,
                "the ExeFS file `{name}` at 0x{offset:X} + 0x{size:X} does not fit the \
                 ExeFS region 0x{region:X}"
            ),
            Self::ExeFsEntryUnaligned { name, offset } => write!(
                f,
                "the ExeFS file `{name}` offset 0x{offset:X} is not 16-byte aligned, so its \
                 CTR block index is undefined"
            ),
            Self::ExeFsEntryOverlap {
                first,
                second,
                offset,
            } => write!(
                f,
                "the ExeFS files `{first}` and `{second}` overlap at 0x{offset:X}"
            ),
            Self::MissingRegionOffset { region } => write!(
                f,
                "the NCCH {region} has a size but a zero offset"
            ),
        }
    }
}

impl std::error::Error for NcchError {}

/// Which derived key a region uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    /// `keygen(KeyX 0x2C, keyY)` (or the fixed key).
    Primary,
    /// `keygen(KeyX flags[3], keyY or seed-derived keyY)` (or the fixed key).
    Secondary,
}

/// How the NCCH regions are encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoMode {
    /// The normal two-keyslot scheme (`flags[7]` has neither fixed nor no-crypto).
    Normal,
    /// `flags[7] & 0x1`: a fixed AES key instead of the generated keys.
    FixedKey,
    /// `flags[7] & 0x4`: the regions are plaintext.
    None,
}

/// The named region map. Offsets are relative to the NCCH start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Region {
    /// The encrypted 0x400 ExHeader at 0x200.
    ExHeader { offset: u64, size: u64 },
    /// The encrypted 0x200 ExeFS header.
    ExeFsHeader { offset: u64, size: u64 },
    /// One encrypted ExeFS file.
    ExeFsFile {
        name: String,
        offset: u64,
        size: u64,
    },
    /// The encrypted RomFS region.
    RomFs { offset: u64, size: u64 },
    /// A plaintext span (NCCH header, plain region, logo, padding).
    Plain { offset: u64, size: u64 },
}

/// The kind of an [`EncryptedRegion`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegionKind {
    /// The ExHeader.
    ExHeader,
    /// The ExeFS header.
    ExeFsHeader,
    /// One named ExeFS file.
    ExeFsFile(String),
    /// ExeFS bytes not named by an entry (padding between files).
    ExeFsPadding,
    /// The RomFS.
    RomFs,
}

/// One encrypted span with the key it uses and the counter at its start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedRegion {
    /// Which part of the NCCH this is.
    pub kind: RegionKind,
    /// Start offset relative to the NCCH start.
    pub start: u64,
    /// Length in bytes.
    pub len: u64,
    /// The key slot this region uses.
    pub key: KeyKind,
    /// The 128-bit big-endian CTR counter at `start`.
    pub counter: [u8; 16],
}

impl EncryptedRegion {
    /// The end offset relative to the NCCH start.
    pub fn end(&self) -> u64 {
        self.start + self.len
    }
}

/// One ExeFS entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExeFsEntry {
    /// The entry name (`.code`, `banner`, `icon`, ...).
    pub name: String,
    /// Offset relative to `exefs + 0x200`.
    pub offset: u64,
    /// File length.
    pub size: u64,
    /// The stored per-file SHA-256 (`[0; 32]` when the repack zeroed it).
    pub hash: [u8; 32],
}

/// A parsed NCCH header plus, once [`Ncch::parse_exefs`] has run, the ExeFS
/// table and encrypted region list.
#[derive(Clone)]
pub struct Ncch {
    header: [u8; NCCH_HEADER_SIZE],
    media_unit: u64,
    title_id: u64,
    program_id: u64,
    content_size: u64,
    exheader_size: u64,
    exefs: Option<RegionSpan>,
    romfs: Option<RegionSpan>,
    exefs_entries: Vec<ExeFsEntry>,
    regions: Vec<EncryptedRegion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RegionSpan {
    offset: u64,
    size: u64,
    hash_size: u64,
}

impl fmt::Debug for Ncch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ncch")
            .field("title_id", &format_args!("0x{:016X}", self.title_id))
            .field("media_unit", &self.media_unit)
            .field("content_size", &self.content_size)
            .field("exheader_size", &self.exheader_size)
            .field("exefs", &self.exefs)
            .field("romfs", &self.romfs)
            .field("exefs_entries", &self.exefs_entries.len())
            .field("regions", &self.regions.len())
            .finish_non_exhaustive()
    }
}

impl Ncch {
    /// Parses the plaintext 0x200-byte NCCH header. The ExeFS table needs the
    /// primary key first, so it is parsed separately by [`Ncch::parse_exefs`].
    pub fn parse(header: &[u8; NCCH_HEADER_SIZE]) -> Result<Self, NcchError> {
        if &header[0x100..0x104] != b"NCCH" {
            return Err(NcchError::BadMagic);
        }
        let version = u16_le(header, 0x112);
        if !matches!(version, 0 | 2) {
            return Err(NcchError::UnsupportedVersion { version });
        }
        let shift = header[0x18E];
        if shift != 0 {
            return Err(NcchError::UnsupportedMediaUnit { shift });
        }
        let media_unit = 1u64 << (u32::from(shift) + 9);
        let title_id = u64_le(header, 0x108);
        if is_twl_title(title_id) {
            return Err(NcchError::TwlTitle { title_id });
        }
        let content_size = u64::from(u32_le(header, 0x104)) * media_unit;
        if content_size == 0 {
            return Err(NcchError::RegionOutOfBounds {
                region: "content",
                offset: 0,
                size: 0,
                content_size,
            });
        }
        let exheader_size = u64::from(u32_le(header, 0x180));
        if !matches!(exheader_size, 0 | EXHEADER_SIZE) {
            return Err(NcchError::UnsupportedExHeaderSize {
                size: exheader_size,
            });
        }
        if exheader_size != 0 && content_size < 0x200 + EXHEADER_SIZE {
            return Err(NcchError::RegionOutOfBounds {
                region: "ExHeader",
                offset: 0x200,
                size: EXHEADER_SIZE,
                content_size,
            });
        }

        let exefs = parse_span(header, 0x1A0, media_unit, content_size, "ExeFS")?;
        let no_romfs = header[0x18F] & 0x2 != 0;
        let romfs = if no_romfs {
            None
        } else {
            parse_span(header, 0x1B0, media_unit, content_size, "RomFS")?
        };
        if let Some(span) = exefs {
            if span.hash_size > span.size {
                return Err(NcchError::ExeFsHashRegionTooLarge {
                    hash_size: span.hash_size,
                    size: span.size,
                });
            }
        }

        let mut ncch = Self {
            header: *header,
            media_unit,
            title_id,
            program_id: u64_le(header, 0x118),
            content_size,
            exheader_size,
            exefs,
            romfs,
            exefs_entries: Vec::new(),
            regions: Vec::new(),
        };
        ncch.rebuild_regions();
        Ok(ncch)
    }

    /// Parses the decrypted ExeFS header and rebuilds the region list.
    pub fn parse_exefs(
        &mut self,
        header: &[u8; EXEFS_HEADER_SIZE as usize],
    ) -> Result<(), NcchError> {
        let Some(span) = self.exefs else {
            return Ok(());
        };
        let mut entries = Vec::new();
        for index in 0..EXEFS_ENTRIES {
            let base = index * 16;
            let name_bytes = &header[base..base + 8];
            let name_len = name_bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(name_bytes.len());
            if name_len == 0 {
                continue;
            }
            let name = String::from_utf8_lossy(&name_bytes[..name_len]).into_owned();
            let offset = u64::from(u32_le(header, base + 8));
            let size = u64::from(u32_le(header, base + 12));
            if offset % 16 != 0 {
                return Err(NcchError::ExeFsEntryUnaligned { name, offset });
            }
            if EXEFS_HEADER_SIZE + offset + size > span.size {
                return Err(NcchError::ExeFsEntryOutOfBounds {
                    name,
                    offset,
                    size,
                    region: span.size,
                });
            }
            let mut hash = [0u8; 32];
            hash.copy_from_slice(&header[0xA0 + index * 32..0xA0 + index * 32 + 32]);
            entries.push(ExeFsEntry {
                name,
                offset,
                size,
                hash,
            });
        }
        entries.sort_by_key(|entry| entry.offset);
        for pair in entries.windows(2) {
            let first_end = EXEFS_HEADER_SIZE + pair[0].offset + pair[0].size;
            if EXEFS_HEADER_SIZE + pair[1].offset < first_end {
                return Err(NcchError::ExeFsEntryOverlap {
                    first: pair[0].name.clone(),
                    second: pair[1].name.clone(),
                    offset: EXEFS_HEADER_SIZE + pair[1].offset,
                });
            }
        }
        self.exefs_entries = entries;
        self.rebuild_regions();
        Ok(())
    }

    fn rebuild_regions(&mut self) {
        self.regions.clear();
        if self.crypto_mode() == CryptoMode::None {
            return;
        }
        if self.exheader_size == EXHEADER_SIZE {
            self.regions.push(EncryptedRegion {
                kind: RegionKind::ExHeader,
                start: 0x200,
                len: EXHEADER_SIZE,
                key: KeyKind::Primary,
                counter: self.base_counter(COUNTER_EXHEADER),
            });
        }
        if let Some(span) = self.exefs {
            self.regions.push(EncryptedRegion {
                kind: RegionKind::ExeFsHeader,
                start: span.offset,
                len: EXEFS_HEADER_SIZE,
                key: KeyKind::Primary,
                counter: self.base_counter(COUNTER_EXEFS),
            });
            let mut cursor = EXEFS_HEADER_SIZE;
            for entry in &self.exefs_entries {
                let file_start = EXEFS_HEADER_SIZE + entry.offset;
                if file_start > cursor {
                    self.regions.push(EncryptedRegion {
                        kind: RegionKind::ExeFsPadding,
                        start: span.offset + cursor,
                        len: file_start - cursor,
                        key: KeyKind::Secondary,
                        counter: self.exefs_counter(cursor - EXEFS_HEADER_SIZE),
                    });
                }
                let key = if matches!(entry.name.as_str(), ".code" | ".firm") {
                    KeyKind::Secondary
                } else {
                    KeyKind::Primary
                };
                self.regions.push(EncryptedRegion {
                    kind: RegionKind::ExeFsFile(entry.name.clone()),
                    start: span.offset + file_start,
                    len: entry.size,
                    key,
                    counter: self.exefs_counter(entry.offset),
                });
                cursor = file_start + entry.size;
            }
            if cursor < span.size {
                self.regions.push(EncryptedRegion {
                    kind: RegionKind::ExeFsPadding,
                    start: span.offset + cursor,
                    len: span.size - cursor,
                    key: KeyKind::Secondary,
                    counter: self.exefs_counter(cursor - EXEFS_HEADER_SIZE),
                });
            }
        }
        if let Some(span) = self.romfs {
            self.regions.push(EncryptedRegion {
                kind: RegionKind::RomFs,
                start: span.offset,
                len: span.size,
                key: KeyKind::Secondary,
                counter: self.base_counter(COUNTER_ROMFS),
            });
        }
        self.regions.sort_by_key(|region| region.start);
    }

    /// The plaintext NCCH header bytes.
    pub fn header(&self) -> &[u8; NCCH_HEADER_SIZE] {
        &self.header
    }

    /// The 16-byte keyY input: `signature[0x00..0x10]`.
    pub fn key_y(&self) -> &[u8; 16] {
        self.header[..16].try_into().expect("16-byte prefix")
    }

    /// The NCCH title id (partition id, 0x108, stored little-endian).
    pub fn title_id(&self) -> u64 {
        self.title_id
    }

    /// The program id (0x118, stored little-endian); the seeddb key.
    pub fn program_id(&self) -> u64 {
        self.program_id
    }

    /// The NCCH content size in bytes (`0x104` units x media unit).
    pub fn content_size(&self) -> u64 {
        self.content_size
    }

    /// The media unit (`1 << (flags[6] + 9)`).
    pub fn media_unit(&self) -> u64 {
        self.media_unit
    }

    /// The crypto mode from `flags[7]`.
    pub fn crypto_mode(&self) -> CryptoMode {
        let flags = self.header[0x18F];
        if flags & 0x4 != 0 {
            CryptoMode::None
        } else if flags & 0x1 != 0 {
            CryptoMode::FixedKey
        } else {
            CryptoMode::Normal
        }
    }

    /// Whether `flags[7] & 0x20` asks for seed crypto.
    pub fn seed_required(&self) -> bool {
        self.header[0x18F] & 0x20 != 0
    }

    /// The seed check word at 0x114 (big-endian u32).
    pub fn seed_check_word(&self) -> u32 {
        u32::from_be_bytes([
            self.header[0x114],
            self.header[0x115],
            self.header[0x116],
            self.header[0x117],
        ])
    }

    /// The fixed AES key for `flags[7] & 0x1`: the public system constant for
    /// system titles (the title id's system bit), zero for every other title.
    pub fn fixed_key(&self) -> [u8; 16] {
        if is_system_title(self.title_id) {
            SYSTEM_FIXED_KEY
        } else {
            [0u8; 16]
        }
    }

    /// The KeyX slot for the secondary key from `flags[3]` (3dbrew NCCH: 0x00
    /// original, 0x01 7.0.0, 0x0A New 3DS 9.3.0, 0x0B New 3DS 9.6.0).
    pub fn secondary_slot(&self) -> Result<u8, NcchError> {
        match self.header[0x18B] {
            0x00 => Ok(0x2C),
            0x01 => Ok(0x25),
            0x0A => Ok(0x18),
            0x0B => Ok(0x1B),
            value => Err(NcchError::UnknownSecondarySlot { value }),
        }
    }

    /// The ExeFS region span (offset from the NCCH start).
    pub fn exefs_offset(&self) -> Option<u64> {
        self.exefs.map(|span| span.offset)
    }

    /// The ExeFS region size in bytes.
    pub fn exefs_size(&self) -> Option<u64> {
        self.exefs.map(|span| span.size)
    }

    /// The ExeFS hash region size in bytes.
    pub fn exefs_hash_size(&self) -> Option<u64> {
        self.exefs.map(|span| span.hash_size)
    }

    /// The RomFS region span (offset from the NCCH start).
    pub fn romfs_offset(&self) -> Option<u64> {
        self.romfs.map(|span| span.offset)
    }

    /// The RomFS region size in bytes.
    pub fn romfs_size(&self) -> Option<u64> {
        self.romfs.map(|span| span.size)
    }

    /// The RomFS hash region size in bytes.
    pub fn romfs_hash_size(&self) -> Option<u64> {
        self.romfs.map(|span| span.hash_size)
    }

    /// The stored ExHeader SHA-256 (0x160), when an ExHeader exists.
    pub fn exheader_hash(&self) -> Option<[u8; 32]> {
        if self.exheader_size == EXHEADER_SIZE {
            Some(self.header[0x160..0x180].try_into().expect("32 bytes"))
        } else {
            None
        }
    }

    /// The stored ExeFS hash-region SHA-256 (0x1C0), when the hash region is
    /// non-empty.
    pub fn exefs_hash(&self) -> Option<[u8; 32]> {
        self.exefs
            .filter(|span| span.hash_size != 0)
            .map(|_| self.header[0x1C0..0x1E0].try_into().expect("32 bytes"))
    }

    /// The stored RomFS hash-region SHA-256 (0x1E0), when the hash region is
    /// non-empty.
    pub fn romfs_hash(&self) -> Option<[u8; 32]> {
        self.romfs
            .filter(|span| span.hash_size != 0)
            .map(|_| self.header[0x1E0..0x200].try_into().expect("32 bytes"))
    }

    /// The parsed ExeFS entries.
    pub fn exefs(&self) -> &[ExeFsEntry] {
        &self.exefs_entries
    }

    /// The encrypted regions with their key kind and counter.
    pub fn encrypted_regions(&self) -> &[EncryptedRegion] {
        &self.regions
    }

    /// The named region map in offset order. ExeFS padding between files is
    /// not a data region and is not listed.
    pub fn region_map(&self) -> Vec<Region> {
        let mut named: Vec<&EncryptedRegion> = self
            .regions
            .iter()
            .filter(|region| !matches!(region.kind, RegionKind::ExeFsPadding))
            .collect();
        named.sort_by_key(|region| region.start);
        let mut out = Vec::with_capacity(named.len() + 2);
        let mut cursor = 0u64;
        for region in named {
            if region.start > cursor {
                out.push(Region::Plain {
                    offset: cursor,
                    size: region.start - cursor,
                });
            }
            out.push(match &region.kind {
                RegionKind::ExHeader => Region::ExHeader {
                    offset: region.start,
                    size: region.len,
                },
                RegionKind::ExeFsHeader => Region::ExeFsHeader {
                    offset: region.start,
                    size: region.len,
                },
                RegionKind::ExeFsFile(name) => Region::ExeFsFile {
                    name: name.clone(),
                    offset: region.start,
                    size: region.len,
                },
                RegionKind::RomFs => Region::RomFs {
                    offset: region.start,
                    size: region.len,
                },
                RegionKind::ExeFsPadding => continue,
            });
            cursor = region.end();
        }
        if cursor < self.content_size {
            out.push(Region::Plain {
                offset: cursor,
                size: self.content_size - cursor,
            });
        }
        out
    }

    /// The v0/v2 base counter for a region type at the region start.
    pub fn base_counter(&self, region_type: u8) -> [u8; 16] {
        let mut counter = [0u8; 16];
        counter[..8].copy_from_slice(&self.title_id.to_be_bytes());
        counter[8] = region_type;
        counter
    }

    /// The CTR counter for an ExeFS file at `entry_offset` (relative to
    /// `exefs + 0x200`): the ExeFS stream advanced `(0x200 + offset) / 16`
    /// blocks.
    pub fn exefs_counter(&self, entry_offset: u64) -> [u8; 16] {
        add_blocks(
            self.base_counter(COUNTER_EXEFS),
            (EXEFS_HEADER_SIZE + entry_offset) / 16,
        )
    }
}

fn parse_span(
    header: &[u8; NCCH_HEADER_SIZE],
    base: usize,
    media_unit: u64,
    content_size: u64,
    region: &'static str,
) -> Result<Option<RegionSpan>, NcchError> {
    let offset_units = u64::from(u32_le(header, base));
    let size_units = u64::from(u32_le(header, base + 4));
    let hash_units = u64::from(u32_le(header, base + 8));
    if size_units == 0 {
        return Ok(None);
    }
    if offset_units == 0 {
        return Err(NcchError::MissingRegionOffset { region });
    }
    let offset = offset_units * media_unit;
    let size = size_units * media_unit;
    if offset + size > content_size {
        return Err(NcchError::RegionOutOfBounds {
            region,
            offset,
            size,
            content_size,
        });
    }
    Ok(Some(RegionSpan {
        offset,
        size,
        hash_size: hash_units * media_unit,
    }))
}

/// Adds a block count to a 128-bit big-endian CTR counter.
pub fn add_blocks(base: [u8; 16], blocks: u64) -> [u8; 16] {
    let mut out = base;
    let mut remaining = u128::from(blocks);
    for byte in out.iter_mut().rev() {
        if remaining == 0 {
            break;
        }
        let add = (remaining & 0xFF) as u16;
        remaining >>= 8;
        let sum = u16::from(*byte) + add;
        *byte = sum as u8;
        if sum > 0xFF {
            remaining += 1;
        }
    }
    out
}

/// Whether a title id is in a TWL (DSi) family refused by this reader.
pub fn is_twl_title(title_id: u64) -> bool {
    matches!(
        (title_id >> 32) as u32,
        0x0004_8004 | 0x0004_8005 | 0x0004_800F
    )
}

/// Whether a title id is a system title: the category's system bit (0x10 of
/// the high word's low half, e.g. `0004_0010` system applications, `0004_0030`
/// system applets). The fixed-key flag means the system fixed key for these
/// and the zero key for every other title (applications, DLP children, demos,
/// patches, DLC), as 3dbrew's NCCH and docs/37 section 3.2 give it.
pub fn is_system_title(title_id: u64) -> bool {
    (title_id >> 32) & 0x10 != 0
}

fn u16_le(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn u64_le(data: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..offset + 8]);
    u64::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE_ID: u64 = 0x0004_0000_0012_3456;

    fn header() -> [u8; NCCH_HEADER_SIZE] {
        let mut header = [0u8; NCCH_HEADER_SIZE];
        header[..16].copy_from_slice(&[0xA0u8; 16]);
        header[0x100..0x104].copy_from_slice(b"NCCH");
        header[0x104..0x108].copy_from_slice(&0x40u32.to_le_bytes());
        header[0x108..0x110].copy_from_slice(&TITLE_ID.to_le_bytes());
        header[0x112..0x114].copy_from_slice(&2u16.to_le_bytes());
        header[0x118..0x120].copy_from_slice(&TITLE_ID.to_le_bytes());
        header[0x160..0x180].copy_from_slice(&[0x11; 32]);
        header[0x180..0x184].copy_from_slice(&0x400u32.to_le_bytes());
        header[0x188..0x190].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
        header[0x1A0..0x1A4].copy_from_slice(&3u32.to_le_bytes());
        header[0x1A4..0x1A8].copy_from_slice(&0x10u32.to_le_bytes());
        header[0x1A8..0x1AC].copy_from_slice(&1u32.to_le_bytes());
        header[0x1B0..0x1B4].copy_from_slice(&0x13u32.to_le_bytes());
        header[0x1B4..0x1B8].copy_from_slice(&0x10u32.to_le_bytes());
        header[0x1B8..0x1BC].copy_from_slice(&4u32.to_le_bytes());
        header[0x1C0..0x1E0].copy_from_slice(&[0x22; 32]);
        header[0x1E0..0x200].copy_from_slice(&[0x33; 32]);
        header
    }

    #[test]
    fn parses_the_pinned_fields() {
        let ncch = Ncch::parse(&header()).expect("synthetic header parses");
        assert_eq!(ncch.title_id(), TITLE_ID);
        assert_eq!(ncch.program_id(), TITLE_ID);
        assert_eq!(ncch.media_unit(), 0x200);
        assert_eq!(ncch.content_size(), 0x40 * 0x200);
        assert_eq!(ncch.exheader_hash(), Some([0x11; 32]));
        assert_eq!(ncch.exefs_hash(), Some([0x22; 32]));
        assert_eq!(ncch.romfs_hash(), Some([0x33; 32]));
        assert_eq!(ncch.exefs_offset(), Some(0x600));
        assert_eq!(ncch.exefs_size(), Some(0x2000));
        assert_eq!(ncch.exefs_hash_size(), Some(0x200));
        assert_eq!(ncch.romfs_offset(), Some(0x2600));
        assert_eq!(ncch.romfs_size(), Some(0x2000));
        assert_eq!(ncch.secondary_slot(), Ok(0x25));
        assert_eq!(ncch.crypto_mode(), CryptoMode::Normal);
        assert!(!ncch.seed_required());
        assert_eq!(ncch.key_y(), &[0xA0u8; 16]);
    }

    #[test]
    fn refuses_out_of_scope_versions_units_and_twl() {
        let mut version_one = header();
        version_one[0x112..0x114].copy_from_slice(&1u16.to_le_bytes());
        assert!(matches!(
            Ncch::parse(&version_one),
            Err(NcchError::UnsupportedVersion { version: 1 })
        ));

        let mut shifted = header();
        shifted[0x18E] = 1;
        assert!(matches!(
            Ncch::parse(&shifted),
            Err(NcchError::UnsupportedMediaUnit { shift: 1 })
        ));

        let mut twl = header();
        let twl_id = 0x0004_8004_1234_5678u64;
        twl[0x108..0x110].copy_from_slice(&twl_id.to_le_bytes());
        assert!(matches!(
            Ncch::parse(&twl),
            Err(NcchError::TwlTitle { title_id }) if title_id == twl_id
        ));

        let mut bad_magic = header();
        bad_magic[0x100..0x104].copy_from_slice(b"XCCH");
        assert!(matches!(Ncch::parse(&bad_magic), Err(NcchError::BadMagic)));

        let mut bad_exheader = header();
        bad_exheader[0x180..0x184].copy_from_slice(&0x200u32.to_le_bytes());
        assert!(matches!(
            Ncch::parse(&bad_exheader),
            Err(NcchError::UnsupportedExHeaderSize { size: 0x200 })
        ));
    }

    #[test]
    fn counters_match_the_format_table() {
        let ncch = Ncch::parse(&header()).expect("header parses");
        let mut expected = [0u8; 16];
        expected[..8].copy_from_slice(&TITLE_ID.to_be_bytes());
        expected[8] = COUNTER_EXEFS;
        assert_eq!(ncch.base_counter(COUNTER_EXEFS), expected);
        let file = ncch.exefs_counter(0);
        let mut expected_file = expected;
        expected_file[15] = 0x20;
        assert_eq!(file, expected_file, "0x200/16 = 32 blocks");
        let advanced = ncch.exefs_counter(0x1000);
        let mut expected_advanced = expected;
        expected_advanced[14] = 0x01;
        expected_advanced[15] = 0x20;
        assert_eq!(advanced, expected_advanced, "0x1200/16 = 0x120 blocks");
    }

    #[test]
    fn add_blocks_carries_and_wraps() {
        let mut base = [0u8; 16];
        base[15] = 0xFF;
        let one = add_blocks(base, 1);
        assert_eq!(one[15], 0);
        assert_eq!(one[14], 1);
        let mut almost = [0xFFu8; 16];
        almost[15] = 0xF8;
        let wrapped = add_blocks(almost, 0x08);
        assert_eq!(wrapped, [0u8; 16]);
    }

    #[test]
    fn fixed_key_follows_the_title_family() {
        let application = Ncch::parse(&header()).expect("header parses");
        assert_eq!(application.fixed_key(), [0u8; 16]);
        assert!(!is_system_title(TITLE_ID));

        let with_id = |id: u64| {
            let mut h = header();
            h[0x108..0x110].copy_from_slice(&id.to_le_bytes());
            Ncch::parse(&h).expect("header parses").fixed_key()
        };
        // system applications and applets carry the system bit
        for system in [0x0004_0010_0002_0000u64, 0x0004_0030_0000_8102] {
            assert!(is_system_title(system));
            assert_eq!(with_id(system), SYSTEM_FIXED_KEY, "{system:016X}");
        }
        // applications, DLP children, demos, patches and DLC use the zero key
        for other in [
            0x0004_0000_0012_3456u64,
            0x0004_0001_0012_3456,
            0x0004_0002_0012_3456,
            0x0004_000E_0012_3456,
            0x0004_008C_0012_3456,
        ] {
            assert!(!is_system_title(other));
            assert_eq!(with_id(other), [0u8; 16], "{other:016X}");
        }
    }

    #[test]
    fn new_3ds_secondary_slots_follow_3dbrew_flag_values() {
        let with_flag = |value: u8| {
            let mut h = header();
            h[0x18B] = value;
            Ncch::parse(&h).expect("header parses").secondary_slot()
        };
        assert_eq!(with_flag(0x00), Ok(0x2C));
        assert_eq!(with_flag(0x01), Ok(0x25));
        assert_eq!(with_flag(0x0A), Ok(0x18));
        assert_eq!(with_flag(0x0B), Ok(0x1B));
        for wrong in [0x02u8, 0x03, 0x0C] {
            assert_eq!(
                with_flag(wrong),
                Err(NcchError::UnknownSecondarySlot { value: wrong })
            );
        }
    }

    fn exefs_header() -> [u8; 0x200] {
        let mut header = [0u8; 0x200];
        header[0..8].copy_from_slice(b".code\0\0\0");
        header[8..12].copy_from_slice(&0u32.to_le_bytes());
        header[12..16].copy_from_slice(&0x400u32.to_le_bytes());
        header[16..24].copy_from_slice(b"banner\0\0");
        header[24..28].copy_from_slice(&0x500u32.to_le_bytes());
        header[28..32].copy_from_slice(&0x200u32.to_le_bytes());
        header[0xA0..0xC0].copy_from_slice(&[0x44; 32]);
        header
    }

    #[test]
    fn parse_exefs_builds_the_region_split() {
        let mut ncch = Ncch::parse(&header()).expect("header parses");
        ncch.parse_exefs(&exefs_header()).expect("ExeFS parses");
        assert_eq!(ncch.exefs().len(), 2);
        assert_eq!(ncch.exefs()[0].name, ".code");
        assert_eq!(ncch.exefs()[1].name, "banner");
        assert_eq!(ncch.exefs()[0].hash, [0x44; 32]);
        assert_eq!(ncch.exefs()[1].hash, [0u8; 32]);

        let regions = ncch.encrypted_regions();
        assert_eq!(regions[0].kind, RegionKind::ExHeader);
        assert_eq!((regions[0].start, regions[0].len), (0x200, 0x400));
        assert_eq!(regions[1].kind, RegionKind::ExeFsHeader);
        assert_eq!(regions[1].start, 0x600);
        assert_eq!(regions[2].kind, RegionKind::ExeFsFile(".code".into()));
        assert_eq!(regions[2].key, KeyKind::Secondary);
        assert_eq!(regions[2].start, 0x800);
        assert_eq!(regions[3].kind, RegionKind::ExeFsPadding);
        assert_eq!((regions[3].start, regions[3].len), (0xC00, 0x100));
        assert_eq!(regions[4].kind, RegionKind::ExeFsFile("banner".into()));
        assert_eq!(regions[4].key, KeyKind::Primary);
        assert_eq!(regions[4].start, 0xD00);
        assert_eq!(regions[5].kind, RegionKind::ExeFsPadding);
        assert_eq!(regions[6].kind, RegionKind::RomFs);
        assert_eq!(regions[6].key, KeyKind::Secondary);
        assert_eq!(regions[6].start, 0x2600);
        for pair in regions.windows(2) {
            assert!(pair[0].end() <= pair[1].start, "regions do not overlap");
        }
    }

    #[test]
    fn parse_exefs_refuses_bad_tables() {
        let mut ncch = Ncch::parse(&header()).expect("header parses");
        let mut unaligned = exefs_header();
        unaligned[24..28].copy_from_slice(&0x505u32.to_le_bytes());
        assert!(matches!(
            ncch.parse_exefs(&unaligned),
            Err(NcchError::ExeFsEntryUnaligned { .. })
        ));

        let mut out_of_bounds = exefs_header();
        out_of_bounds[24..28].copy_from_slice(&0x1F00u32.to_le_bytes());
        assert!(matches!(
            ncch.parse_exefs(&out_of_bounds),
            Err(NcchError::ExeFsEntryOutOfBounds { .. })
        ));

        let mut overlap = exefs_header();
        overlap[24..28].copy_from_slice(&0x100u32.to_le_bytes());
        assert!(matches!(
            ncch.parse_exefs(&overlap),
            Err(NcchError::ExeFsEntryOverlap { .. })
        ));
    }

    #[test]
    fn region_map_has_no_overlap_and_names_the_files() {
        let mut ncch = Ncch::parse(&header()).expect("header parses");
        ncch.parse_exefs(&exefs_header()).expect("ExeFS parses");
        let map = ncch.region_map();
        assert_eq!(
            map.first(),
            Some(&Region::Plain {
                offset: 0,
                size: 0x200
            })
        );
        assert!(map.iter().any(|region| matches!(
            region,
            Region::ExeFsFile { name, .. } if name == ".code"
        )));
        for (index, region) in map.iter().enumerate() {
            if let Some(next) = map.get(index + 1) {
                let end = region_offset(region) + region_size(region);
                assert!(end <= region_offset(next), "map is ordered and disjoint");
            }
        }
    }

    fn region_offset(region: &Region) -> u64 {
        match region {
            Region::ExHeader { offset, .. }
            | Region::ExeFsHeader { offset, .. }
            | Region::ExeFsFile { offset, .. }
            | Region::RomFs { offset, .. }
            | Region::Plain { offset, .. } => *offset,
        }
    }

    fn region_size(region: &Region) -> u64 {
        match region {
            Region::ExHeader { size, .. }
            | Region::ExeFsHeader { size, .. }
            | Region::ExeFsFile { size, .. }
            | Region::RomFs { size, .. }
            | Region::Plain { size, .. } => *size,
        }
    }
}
