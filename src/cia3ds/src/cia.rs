//! CIA container parsing: the header, the 0x40-aligned section layout, the
//! TMD content records, the ticket title key and the content CBC layer.
//!
//! All multi-byte fields in a CIA are little-endian except the TMD/ticket
//! fields, which are big-endian. Section offsets are 64-byte aligned **from
//! file offset 0**, not added to the header size (the 0x2020 header is padded
//! to 0x2040), which is the layout the pinned facts and the Moon dump show.

use std::fmt;

use crate::keys::{KeyBag, KeyError};

/// The fixed CIA archive header size.
pub const CIA_HEADER_SIZE: u32 = 0x2020;

/// The alignment of every CIA section from file offset 0.
pub const SECTION_ALIGN: u64 = 0x40;

/// Offset of the first TMD content record after the TMD's signature block:
/// the 0xC4-byte TMD header, then 64 content-info records of 0x24 bytes.
pub const TMD_CONTENT_RECORDS_AFTER_SIGNATURE: usize = 0xC4 + 64 * 0x24;

/// Offset of the first TMD content record inside an RSA-2048 signed TMD (the
/// retail case: a 0x140-byte signature block).
pub const TMD_CONTENT_RECORDS_OFFSET: usize = 0x140 + TMD_CONTENT_RECORDS_AFTER_SIGNATURE;

/// Size of one TMD content record.
pub const TMD_CONTENT_RECORD_SIZE: usize = 0x30;

/// Offset of the ticket data inside an RSA-2048 signed ticket (the retail
/// case: a 0x140-byte signature block).
pub const TICKET_DATA_OFFSET: usize = 0x140;

/// The encrypted title key's offset inside the ticket data (3dbrew Ticket:
/// issuer 0x40, ECC public key 0x3C, version, CA CRL and signer CRL versions,
/// then the title key at 0x7F).
pub const TICKET_TITLE_KEY: usize = 0x7F;

/// The title id's offset inside the ticket data.
pub const TICKET_TITLE_ID: usize = 0x9C;

/// The common-keyY index's offset inside the ticket data.
pub const TICKET_COMMON_KEY_INDEX: usize = 0xB1;

/// The ticket data this parser reads: through the common-keyY index.
pub const TICKET_DATA_MIN: usize = TICKET_COMMON_KEY_INDEX + 1;

/// The smallest RSA-2048 signed ticket section this parser accepts.
pub const TICKET_MIN_SIZE: usize = TICKET_DATA_OFFSET + TICKET_DATA_MIN;

/// The length of a signature block (type, signature, padding to 0x40) for a
/// 3dbrew signature type (`0x0001000N`): RSA-4096 0x240, RSA-2048 0x140,
/// ECDSA 0x80; `None` for any other type.
pub fn signature_block_len(kind: u32) -> Option<usize> {
    match kind {
        0x0001_0000 | 0x0001_0003 => Some(0x240),
        0x0001_0001 | 0x0001_0004 => Some(0x140),
        0x0001_0002 | 0x0001_0005 => Some(0x80),
        _ => None,
    }
}

/// A typed CIA parse failure.
#[derive(Debug)]
pub enum CiaError {
    /// The header is shorter than 0x20 bytes.
    HeaderTooShort { len: usize },
    /// The archive header size is not 0x2020.
    BadHeaderSize { size: u32 },
    /// A section (or the TMD table) does not fit the prefix/file it was parsed
    /// from.
    SectionOutOfBounds {
        section: &'static str,
        offset: u64,
        size: u64,
        limit: u64,
    },
    /// The TMD is too short for its declared content count.
    TmdTooShort { len: usize, needed: usize },
    /// A ticket or TMD signature type that is not one of the six 3dbrew types.
    UnknownSignature { section: &'static str, kind: u32 },
    /// The content index bitmap does not mark content 0.
    MissingContentZero,
    /// The TMD has no record for content index 0.
    MissingContentRecord { index: u16 },
    /// Content 0 has a zero size.
    EmptyContent { index: u16 },
    /// The content 0 range does not fit the file.
    ContentOutOfBounds {
        offset: u64,
        size: u64,
        file_len: u64,
    },
    /// A TWL (DSi) title family.
    TwlTitle { title_id: u64 },
    /// The ticket is too short for its title-key fields.
    TicketTooShort { len: usize, needed: usize },
    /// Content 0 sets the CBC bit but the CIA has no ticket.
    MissingTicketForCbc,
    /// A key operation failed.
    Key(KeyError),
}

impl fmt::Display for CiaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HeaderTooShort { len } => write!(
                f,
                "the CIA header is {len} bytes; at least 0x20 are required"
            ),
            Self::BadHeaderSize { size } => write!(
                f,
                "the CIA archive header size is 0x{size:X}; expected 0x2020"
            ),
            Self::SectionOutOfBounds {
                section,
                offset,
                size,
                limit,
            } => write!(
                f,
                "the CIA {section} section at 0x{offset:X} + 0x{size:X} exceeds 0x{limit:X}"
            ),
            Self::TmdTooShort { len, needed } => write!(
                f,
                "the CIA TMD is {len} bytes; its content records need {needed}"
            ),
            Self::UnknownSignature { section, kind } => write!(
                f,
                "the CIA {section} has an unknown signature type 0x{kind:08X}"
            ),
            Self::MissingContentZero => write!(
                f,
                "the CIA content index does not mark content 0 (the executable)"
            ),
            Self::MissingContentRecord { index } => {
                write!(f, "the CIA TMD has no content record for index {index}")
            }
            Self::EmptyContent { index } => {
                write!(f, "the CIA content record {index} has size 0")
            }
            Self::ContentOutOfBounds {
                offset,
                size,
                file_len,
            } => write!(
                f,
                "the CIA content 0 at 0x{offset:X} + 0x{size:X} exceeds the file (0x{file_len:X})"
            ),
            Self::TwlTitle { title_id } => write!(
                f,
                "title id 0x{title_id:016X} is a TWL (DSi) family; this reader refuses TWL CIAs"
            ),
            Self::TicketTooShort { len, needed } => write!(
                f,
                "the CIA ticket is {len} bytes; its title-key fields need {needed}"
            ),
            Self::MissingTicketForCbc => write!(
                f,
                "CIA content 0 sets the CBC layer bit but the CIA has no ticket, so the title \
                 key is unavailable"
            ),
            Self::Key(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CiaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Key(error) => Some(error),
            _ => None,
        }
    }
}

impl From<KeyError> for CiaError {
    fn from(error: KeyError) -> Self {
        Self::Key(error)
    }
}

/// One TMD content record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentRecord {
    /// The content id (big-endian u32).
    pub id: u32,
    /// The content index.
    pub index: u16,
    /// The content type; bit 0 is the extra AES-CBC layer.
    pub kind: u16,
    /// The stored content size in bytes.
    pub size: u64,
    /// The stored content SHA-256 (not verified here; the NCCH hashes are the
    /// gate).
    pub hash: [u8; 32],
}

impl ContentRecord {
    /// Whether this content carries the extra AES-CBC layer.
    pub fn cbc_layer(&self) -> bool {
        self.kind & 1 != 0
    }
}

/// The ticket fields the decrypt path needs. The title key is decrypted only
/// when content 0 asks for the CBC layer.
#[derive(Clone)]
pub struct Ticket {
    title_id: u64,
    common_key_index: u8,
    encrypted_title_key: [u8; 16],
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("title_id", &format_args!("0x{:016X}", self.title_id))
            .field("common_key_index", &self.common_key_index)
            .finish_non_exhaustive()
    }
}

impl Ticket {
    /// The ticket title id (big-endian at data + 0x9C).
    pub fn title_id(&self) -> u64 {
        self.title_id
    }

    /// The common-keyY index at data + 0xB1.
    pub fn common_key_index(&self) -> u8 {
        self.common_key_index
    }

    /// Decrypts the stored title key: `keygen(KeyX 0x3D, common<index>)` in
    /// AES-CBC with `IV = title id big-endian, 8 zero bytes`.
    pub fn title_key(&self, keys: &KeyBag) -> Result<[u8; 16], CiaError> {
        let decrypted = keys.title_key_decrypt(
            &self.encrypted_title_key,
            self.common_key_index,
            self.title_id,
        )?;
        Ok(decrypted.try_into().expect("title key is one block"))
    }
}

/// A parsed CIA container.
#[derive(Clone)]
pub struct CiaFormat {
    header_size: u32,
    cert_offset: u64,
    cert_size: u64,
    ticket_offset: u64,
    ticket_size: u64,
    tmd_offset: u64,
    tmd_size: u64,
    meta_size: u64,
    header_content_size: u64,
    content0_offset: u64,
    content_size: u64,
    title_id: u64,
    contents: Vec<ContentRecord>,
    ticket: Option<Ticket>,
    content_cbc: Option<[u8; 16]>,
}

impl fmt::Debug for CiaFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CiaFormat")
            .field("header_size", &format_args!("0x{:X}", self.header_size))
            .field(
                "cert",
                &format_args!("0x{:X}+0x{:X}", self.cert_offset, self.cert_size),
            )
            .field(
                "ticket",
                &format_args!("0x{:X}+0x{:X}", self.ticket_offset, self.ticket_size),
            )
            .field(
                "tmd",
                &format_args!("0x{:X}+0x{:X}", self.tmd_offset, self.tmd_size),
            )
            .field(
                "content0",
                &format_args!("0x{:X}+0x{:X}", self.content0_offset, self.content_size),
            )
            .field("contents", &self.contents.len())
            .field("meta_size", &self.meta_size)
            .field("header_content_size", &self.header_content_size)
            .field("ticket_present", &self.ticket.is_some())
            .field("content_cbc", &self.content_cbc.is_some())
            .finish_non_exhaustive()
    }
}

impl CiaFormat {
    /// The number of bytes a parse needs from the start of the file: through
    /// the aligned end of the TMD.
    pub fn prefix_len(header: &[u8]) -> Result<u64, CiaError> {
        if header.len() < 0x20 {
            return Err(CiaError::HeaderTooShort { len: header.len() });
        }
        let header_size = u32_le(header, 0);
        if header_size != CIA_HEADER_SIZE {
            return Err(CiaError::BadHeaderSize { size: header_size });
        }
        Ok(section_layout(header)?.3)
    }

    /// The TMD section's (offset, size) from the header's first 0x20 bytes.
    pub fn tmd_section(header: &[u8]) -> Result<(u64, u64), CiaError> {
        Self::prefix_len(header)?;
        let (_, _, tmd, _) = section_layout(header)?;
        Ok((tmd, u64::from(u32_le(header, 0x10))))
    }

    /// Parses a CIA from `prefix` (at least [`CiaFormat::prefix_len`] bytes of
    /// the file) and the full file length. `keys` is used only when content 0
    /// declares the CBC layer.
    pub fn parse(prefix: &[u8], file_len: u64, keys: &KeyBag) -> Result<Self, CiaError> {
        let mut cia = Self::parse_layout(prefix, file_len)?;
        if cia.content0_cbc_layer() {
            let ticket = cia.ticket.as_ref().ok_or(CiaError::MissingTicketForCbc)?;
            cia.content_cbc = Some(ticket.title_key(keys)?);
        }
        Ok(cia)
    }

    /// Parses the CIA layout without any key: the sections, the TMD records,
    /// content 0's place and the ticket fields. [`CiaFormat::content_cbc`] is
    /// `None` here; [`CiaFormat::parse`] adds the title key when content 0 asks
    /// for the CBC layer. Every signature type of the ticket and TMD is read by
    /// its size, and content 0's offset is the TMD-order walk over the contents
    /// the header's bitmap marks present (each 0x40-aligned).
    pub fn parse_layout(prefix: &[u8], file_len: u64) -> Result<Self, CiaError> {
        if prefix.len() < 0x20 {
            return Err(CiaError::HeaderTooShort { len: prefix.len() });
        }
        let header_size = u32_le(prefix, 0);
        if header_size != CIA_HEADER_SIZE {
            return Err(CiaError::BadHeaderSize { size: header_size });
        }
        let (cert, ticket_offset, tmd, contents_start) = section_layout(prefix)?;
        let limit = prefix.len() as u64;
        if contents_start > limit {
            return Err(CiaError::SectionOutOfBounds {
                section: "prefix",
                offset: contents_start,
                size: 0,
                limit,
            });
        }
        let cert_size = u64::from(u32_le(prefix, 0x08));
        let ticket_size = u64::from(u32_le(prefix, 0x0C));
        let tmd_size = u64::from(u32_le(prefix, 0x10));

        let tmd_data = slice(prefix, tmd, tmd_size, "TMD", limit)?;
        let (title_id, contents) = parse_tmd(tmd_data)?;
        if crate::ncch::is_twl_title(title_id) {
            return Err(CiaError::TwlTitle { title_id });
        }

        if !content_present(prefix, 0) {
            return Err(CiaError::MissingContentZero);
        }
        // contents follow the TMD in record order, only those the bitmap marks present
        let mut content0 = contents_start;
        let mut found = None;
        for record in &contents {
            if !content_present(prefix, usize::from(record.index)) {
                continue;
            }
            if record.index == 0 {
                found = Some(record);
                break;
            }
            content0 = align64(content0.saturating_add(record.size));
        }
        let record = found.ok_or(CiaError::MissingContentRecord { index: 0 })?;
        if record.size == 0 {
            return Err(CiaError::EmptyContent { index: 0 });
        }
        if content0.saturating_add(record.size) > file_len {
            return Err(CiaError::ContentOutOfBounds {
                offset: content0,
                size: record.size,
                file_len,
            });
        }

        let ticket = if ticket_size == 0 {
            None
        } else {
            let data = slice(prefix, ticket_offset, ticket_size, "ticket", limit)?;
            Some(parse_ticket(data)?)
        };

        Ok(Self {
            header_size,
            cert_offset: cert,
            cert_size,
            ticket_offset,
            ticket_size,
            tmd_offset: tmd,
            tmd_size,
            meta_size: u64::from(u32_le(prefix, 0x14)),
            header_content_size: u64::from_le_bytes([
                prefix[0x18],
                prefix[0x19],
                prefix[0x1A],
                prefix[0x1B],
                prefix[0x1C],
                prefix[0x1D],
                prefix[0x1E],
                prefix[0x1F],
            ]),
            content0_offset: content0,
            content_size: record.size,
            title_id,
            contents: contents.clone(),
            ticket,
            content_cbc: None,
        })
    }

    /// The absolute offset of the executable content (content 0).
    pub fn content0_offset(&self) -> u64 {
        self.content0_offset
    }

    /// The size of content 0 in bytes.
    pub fn content_size(&self) -> u64 {
        self.content_size
    }

    /// Whether content 0's TMD record sets the CBC layer bit.
    pub fn content0_cbc_layer(&self) -> bool {
        self.contents
            .iter()
            .find(|record| record.index == 0)
            .is_some_and(ContentRecord::cbc_layer)
    }

    /// The title key of the content CBC layer, when content 0 asks for it.
    pub fn content_cbc(&self) -> Option<[u8; 16]> {
        self.content_cbc
    }

    /// The declared archive header size (0x2020 for a supported CIA).
    pub fn header_size(&self) -> u32 {
        self.header_size
    }

    /// The TMD content records.
    pub fn contents(&self) -> &[ContentRecord] {
        &self.contents
    }

    /// The ticket, when the CIA has one.
    pub fn ticket(&self) -> Option<&Ticket> {
        self.ticket.as_ref()
    }

    /// The TMD title id.
    pub fn title_id(&self) -> u64 {
        self.title_id
    }

    /// The certificate section offset.
    pub fn cert_offset(&self) -> u64 {
        self.cert_offset
    }

    /// The certificate section size.
    pub fn cert_size(&self) -> u64 {
        self.cert_size
    }

    /// The ticket section offset.
    pub fn ticket_offset(&self) -> u64 {
        self.ticket_offset
    }

    /// The ticket section size.
    pub fn ticket_size(&self) -> u64 {
        self.ticket_size
    }

    /// The TMD section offset.
    pub fn tmd_offset(&self) -> u64 {
        self.tmd_offset
    }

    /// The TMD section size.
    pub fn tmd_size(&self) -> u64 {
        self.tmd_size
    }

    /// The declared meta section size.
    pub fn meta_size(&self) -> u64 {
        self.meta_size
    }

    /// The header's total content-size field (all enabled contents).
    pub fn header_content_size(&self) -> u64 {
        self.header_content_size
    }
}

fn section_layout(header: &[u8]) -> Result<(u64, u64, u64, u64), CiaError> {
    let cert_size = u64::from(u32_le(header, 0x08));
    let ticket_size = u64::from(u32_le(header, 0x0C));
    let tmd_size = u64::from(u32_le(header, 0x10));
    let cert = align64(u64::from(CIA_HEADER_SIZE));
    let ticket = align64(cert + cert_size);
    let tmd = align64(ticket + ticket_size);
    let content0 = align64(tmd + tmd_size);
    Ok((cert, ticket, tmd, content0))
}

/// Whether the `index`-th content bitmap bit is set. The bitmap is read
/// **most-significant-bit first**: bit 0 is `0x80` of byte 0 (the Moon dump's
/// `0xC0` marks contents 0 and 1).
pub fn content_present(header: &[u8], index: usize) -> bool {
    let byte_index = 0x20 + index / 8;
    byte_index < header.len() && header[byte_index] & (0x80 >> (index % 8)) != 0
}

/// The signature block's length at the start of a ticket or TMD.
fn signature_len(data: &[u8], section: &'static str) -> Result<usize, CiaError> {
    if data.len() < 4 {
        return Err(if section == "TMD" {
            CiaError::TmdTooShort {
                len: data.len(),
                needed: 4,
            }
        } else {
            CiaError::TicketTooShort {
                len: data.len(),
                needed: 4,
            }
        });
    }
    let kind = be_u32(data, 0);
    signature_block_len(kind).ok_or(CiaError::UnknownSignature { section, kind })
}

/// The TMD's title id and content records, after a signature block of any
/// 3dbrew type (title id at header + 0x4C, content count at + 0x9E).
pub fn parse_tmd(tmd: &[u8]) -> Result<(u64, Vec<ContentRecord>), CiaError> {
    let header = signature_len(tmd, "TMD")?;
    let records = header + TMD_CONTENT_RECORDS_AFTER_SIGNATURE;
    if tmd.len() < records {
        return Err(CiaError::TmdTooShort {
            len: tmd.len(),
            needed: records,
        });
    }
    let title_id = be_u64(tmd, header + 0x4C);
    let count = usize::from(be_u16(tmd, header + 0x9E));
    let needed = records + count * TMD_CONTENT_RECORD_SIZE;
    if tmd.len() < needed {
        return Err(CiaError::TmdTooShort {
            len: tmd.len(),
            needed,
        });
    }
    let mut contents = Vec::with_capacity(count);
    for index in 0..count {
        let offset = records + index * TMD_CONTENT_RECORD_SIZE;
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&tmd[offset + 16..offset + 48]);
        contents.push(ContentRecord {
            id: be_u32(tmd, offset),
            index: be_u16(tmd, offset + 4),
            kind: be_u16(tmd, offset + 6),
            size: be_u64(tmd, offset + 8),
            hash,
        });
    }
    Ok((title_id, contents))
}

/// The ticket fields after a signature block of any 3dbrew type: the
/// encrypted title key at data + 0x7F, the title id at + 0x9C and the
/// common-keyY index at + 0xB1.
fn parse_ticket(ticket: &[u8]) -> Result<Ticket, CiaError> {
    let data = signature_len(ticket, "ticket")?;
    let needed = data + TICKET_DATA_MIN;
    if ticket.len() < needed {
        return Err(CiaError::TicketTooShort {
            len: ticket.len(),
            needed,
        });
    }
    let key = data + TICKET_TITLE_KEY;
    let mut encrypted_title_key = [0u8; 16];
    encrypted_title_key.copy_from_slice(&ticket[key..key + 16]);
    Ok(Ticket {
        title_id: be_u64(ticket, data + TICKET_TITLE_ID),
        common_key_index: ticket[data + TICKET_COMMON_KEY_INDEX],
        encrypted_title_key,
    })
}

fn slice<'a>(
    data: &'a [u8],
    offset: u64,
    size: u64,
    section: &'static str,
    limit: u64,
) -> Result<&'a [u8], CiaError> {
    if offset + size > limit {
        return Err(CiaError::SectionOutOfBounds {
            section,
            offset,
            size,
            limit,
        });
    }
    let start = usize::try_from(offset).map_err(|_| CiaError::SectionOutOfBounds {
        section,
        offset,
        size,
        limit,
    })?;
    let end = usize::try_from(offset + size).map_err(|_| CiaError::SectionOutOfBounds {
        section,
        offset,
        size,
        limit,
    })?;
    Ok(&data[start..end])
}

fn align64(value: u64) -> u64 {
    (value + (SECTION_ALIGN - 1)) & !(SECTION_ALIGN - 1)
}

fn u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn be_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([data[offset], data[offset + 1]])
}

fn be_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn be_u64(data: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..offset + 8]);
    u64::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<u8> {
        let mut header = vec![0u8; 0x2020];
        header[0..4].copy_from_slice(&0x2020u32.to_le_bytes());
        header[0x08..0x0C].copy_from_slice(&0xA00u32.to_le_bytes());
        header[0x0C..0x10].copy_from_slice(&0x350u32.to_le_bytes());
        header[0x10..0x14].copy_from_slice(&0xB64u32.to_le_bytes());
        header[0x14..0x18].copy_from_slice(&0u32.to_le_bytes());
        header[0x18..0x20].copy_from_slice(&0xBEFD0000u64.to_le_bytes());
        header[0x20] = 0xC0;
        header
    }

    #[test]
    fn section_layout_aligns_from_file_zero() {
        let header = header();
        let len = CiaFormat::prefix_len(&header).expect("header parses");
        assert_eq!(len, 0x3940);
        let mut short = header.clone();
        short.truncate(0x10);
        assert!(matches!(
            CiaFormat::prefix_len(&short),
            Err(CiaError::HeaderTooShort { len: 0x10 })
        ));
        let mut bad = header;
        bad[0..4].copy_from_slice(&0x2040u32.to_le_bytes());
        assert!(matches!(
            CiaFormat::prefix_len(&bad),
            Err(CiaError::BadHeaderSize { size: 0x2040 })
        ));
    }

    #[test]
    fn content_bitmap_is_most_significant_bit_first() {
        let header = header();
        assert!(content_present(&header, 0));
        assert!(content_present(&header, 1));
        assert!(!content_present(&header, 6));
        assert!(!content_present(&header, 7));
        let mut only_zero = header;
        only_zero[0x20] = 0x80;
        assert!(content_present(&only_zero, 0));
        assert!(!content_present(&only_zero, 1));
    }

    /// A ticket laid out field by field as 3dbrew's Ticket page gives it: the
    /// signature block, then the ticket data (issuer 0x40, ECC public key 0x3C,
    /// version, CA CRL version, signer CRL version, title key 0x10 at 0x7F,
    /// reserved, ticket id, console id, title id at 0x9C, ..., common-keyY
    /// index at 0xB1).
    fn ticket(signature: u32, block: usize, title_key: &[u8; 16]) -> Vec<u8> {
        let mut out = signature.to_be_bytes().to_vec();
        out.resize(block, 0);
        let mut data = b"Root-CA00000003-XS0000000c".to_vec();
        data.resize(0x40, 0); // issuer
        data.extend_from_slice(&[0u8; 0x3C]); // ECC public key
        data.extend_from_slice(&[1, 0, 0]); // version, CA CRL, signer CRL
        assert_eq!(data.len(), 0x7F);
        data.extend_from_slice(title_key);
        data.push(0); // reserved
        data.extend_from_slice(&0x0123_4567_89AB_CDEFu64.to_be_bytes()); // ticket id
        data.extend_from_slice(&0u32.to_be_bytes()); // console id
        assert_eq!(data.len(), 0x9C);
        data.extend_from_slice(&0x0004_0000_0017_5E00u64.to_be_bytes());
        data.resize(0xB1, 0);
        data.push(2); // common keyY index
        data.resize(0x210, 0);
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn ticket_fields_are_at_the_3dbrew_offsets() {
        let key = *b"RikuKH3**RikuKH3";
        let retail = ticket(0x0001_0004, 0x140, &key);
        // the title key sits at ticket + 0x1BF in an RSA-2048 ticket (Moon's placeholder)
        assert_eq!(&retail[0x1BF..0x1CF], &key);
        let parsed = parse_ticket(&retail).expect("ticket parses");
        assert_eq!(parsed.title_id(), 0x0004_0000_0017_5E00);
        assert_eq!(parsed.common_key_index(), 2);
        assert_eq!(parsed.encrypted_title_key, key);
        for (signature, block) in [(0x0001_0003, 0x240), (0x0001_0005, 0x80)] {
            let other = parse_ticket(&ticket(signature, block, &key)).expect("any signature");
            assert_eq!(
                other.encrypted_title_key, key,
                "signature 0x{signature:08X}"
            );
            assert_eq!(other.common_key_index(), 2);
        }
        assert!(matches!(
            parse_ticket(&retail[..0x100]),
            Err(CiaError::TicketTooShort { .. })
        ));
        let mut unknown = retail;
        unknown[0..4].copy_from_slice(&0x0002_0000u32.to_be_bytes());
        assert!(matches!(
            parse_ticket(&unknown),
            Err(CiaError::UnknownSignature { .. })
        ));
    }

    /// A TMD signed with `signature` (block length `block`), naming `title_id`
    /// and the records (index, type, size) in that order.
    fn tmd(signature: u32, block: usize, title_id: u64, records: &[(u16, u16, u64)]) -> Vec<u8> {
        let mut out = signature.to_be_bytes().to_vec();
        out.resize(block, 0);
        let header = out.len();
        out.resize(header + TMD_CONTENT_RECORDS_AFTER_SIGNATURE, 0);
        out[header + 0x4C..header + 0x54].copy_from_slice(&title_id.to_be_bytes());
        out[header + 0x9E..header + 0xA0].copy_from_slice(&(records.len() as u16).to_be_bytes());
        for (n, &(index, kind, size)) in records.iter().enumerate() {
            let mut record = vec![0u8; TMD_CONTENT_RECORD_SIZE];
            record[..4].copy_from_slice(&(n as u32).to_be_bytes());
            record[4..6].copy_from_slice(&index.to_be_bytes());
            record[6..8].copy_from_slice(&kind.to_be_bytes());
            record[8..16].copy_from_slice(&size.to_be_bytes());
            out.extend_from_slice(&record);
        }
        out
    }

    /// A CIA prefix: the header with `bitmap` byte 0, a ticket, the TMD, padded to the contents.
    fn prefix_with(bitmap: u8, ticket_bytes: &[u8], tmd_bytes: &[u8]) -> Vec<u8> {
        let mut prefix = vec![0u8; 0x2020];
        prefix[0..4].copy_from_slice(&0x2020u32.to_le_bytes());
        prefix[0x0C..0x10].copy_from_slice(&(ticket_bytes.len() as u32).to_le_bytes());
        prefix[0x10..0x14].copy_from_slice(&(tmd_bytes.len() as u32).to_le_bytes());
        prefix[0x20] = bitmap;
        prefix.resize(0x2040, 0);
        prefix.extend_from_slice(ticket_bytes);
        prefix.resize(align64(prefix.len() as u64) as usize, 0);
        prefix.extend_from_slice(tmd_bytes);
        prefix.resize(align64(prefix.len() as u64) as usize, 0);
        prefix
    }

    #[test]
    fn every_signature_type_and_content_order_locate_content_zero() {
        let id = 0x0004_0000_0017_5E00u64;
        let key = [0u8; 16];
        for (signature, block) in [
            (0x0001_0000, 0x240),
            (0x0001_0004, 0x140),
            (0x0001_0005, 0x80),
        ] {
            // content 1 (the manual) first in the TMD and present, content 0 after it
            let t = tmd(signature, block, id, &[(1, 0, 0x1F9010), (0, 0, 0x2600)]);
            let prefix = prefix_with(0xC0, &ticket(signature, block, &key), &t);
            let start = prefix.len() as u64;
            let cia = CiaFormat::parse_layout(&prefix, start + 0x400000).expect("parses");
            assert_eq!(cia.title_id(), id, "signature 0x{signature:08X}");
            assert_eq!(cia.content0_offset(), start + align64(0x1F9010));
            assert_eq!(cia.content_size(), 0x2600);
            // content 1 absent from the bitmap: content 0 starts the contents
            let absent = prefix_with(0x80, &ticket(signature, block, &key), &t);
            let cia = CiaFormat::parse_layout(&absent, start + 0x400000).expect("parses");
            assert_eq!(cia.content0_offset(), start);
        }
    }

    #[test]
    fn a_short_or_unsigned_tmd_is_an_error_not_a_panic() {
        let t = tmd(0x0001_0004, 0x140, 0x0004_0000_0017_5E00, &[(0, 0, 0x2600)]);
        for cut in [0, 3, 0x100, 0x1D0, t.len() - 1] {
            assert!(
                matches!(parse_tmd(&t[..cut]), Err(CiaError::TmdTooShort { .. })),
                "cut at {cut}"
            );
        }
        let mut unsigned = t;
        unsigned[0..4].copy_from_slice(&[0; 4]);
        assert!(matches!(
            parse_tmd(&unsigned),
            Err(CiaError::UnknownSignature { section: "TMD", .. })
        ));
    }

    #[test]
    fn parse_reads_header_sizes_and_content_zero() {
        use crate::keys::parse_aes_keys;

        let title_id = 0x0004_0000_0017_5E00u64;
        let mut prefix = header();
        prefix.resize(0x2040, 0);
        prefix.resize(0x2A40, 0);
        prefix.extend(ticket(0x0001_0004, 0x140, &[0u8; 16]));
        prefix.resize(0x2DC0, 0);
        let mut tmd = vec![0u8; 0xB64];
        tmd[0..4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
        tmd[0x18C..0x194].copy_from_slice(&title_id.to_be_bytes());
        tmd[0x1DE..0x1E0].copy_from_slice(&1u16.to_be_bytes());
        tmd[0xB04 + 4..0xB04 + 6].copy_from_slice(&0u16.to_be_bytes());
        tmd[0xB04 + 8..0xB04 + 16].copy_from_slice(&0x2600u64.to_be_bytes());
        prefix.extend(tmd);
        prefix.resize(0x3940, 0);

        let keys = parse_aes_keys(":AES\ncommon0=606162636465666768696a6b6c6d6e6f\n")
            .expect("minimal key set parses");
        let cia = CiaFormat::parse(&prefix, 0x5F40, &keys).expect("synthetic CIA parses");
        assert_eq!(cia.header_size(), 0x2020);
        assert_eq!(cia.cert_size(), 0xA00);
        assert_eq!(cia.ticket_size(), 0x350);
        assert_eq!(cia.tmd_size(), 0xB64);
        assert_eq!(cia.meta_size(), 0);
        assert_eq!(cia.header_content_size(), 0xBEFD0000);
        assert_eq!(cia.title_id(), title_id);
        assert_eq!(cia.content0_offset(), 0x3940);
        assert_eq!(cia.content_size(), 0x2600);
        assert_eq!(cia.contents().len(), 1);
        assert!(cia.ticket().is_some());
        assert!(cia.content_cbc().is_none());
    }

    #[test]
    fn content_records_use_the_pinned_offset_and_big_endian_fields() {
        let mut tmd = vec![0u8; TMD_CONTENT_RECORDS_OFFSET + TMD_CONTENT_RECORD_SIZE];
        tmd[0..4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
        tmd[0x1DE..0x1E0].copy_from_slice(&1u16.to_be_bytes());
        let offset = TMD_CONTENT_RECORDS_OFFSET;
        tmd[offset..offset + 4].copy_from_slice(&7u32.to_be_bytes());
        tmd[offset + 4..offset + 6].copy_from_slice(&7u16.to_be_bytes());
        tmd[offset + 6..offset + 8].copy_from_slice(&1u16.to_be_bytes());
        tmd[offset + 8..offset + 16].copy_from_slice(&0xBEDD7000u64.to_be_bytes());
        let (_, records) = parse_tmd(&tmd).expect("records parse");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, 7);
        assert_eq!(records[0].index, 7);
        assert!(records[0].cbc_layer());
        assert_eq!(records[0].size, 0xBEDD7000);
        assert_eq!(records[0].hash, [0u8; 32]);
        let mut short = tmd;
        short.truncate(0x1D0);
        assert!(matches!(
            parse_tmd(&short),
            Err(CiaError::TmdTooShort { .. })
        ));
    }
}
