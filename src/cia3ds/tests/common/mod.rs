#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use cia3ds::crypto::{cbc_encrypt, ctr_xor};
use cia3ds::keys::{parse_aes_keys, KeyBag};
use cia3ds::ncch::{add_blocks, SYSTEM_FIXED_KEY};
use cia3ds::seeddb::{seed_check, SeedDb};
use sha2::{Digest, Sha256};

pub const TEST_KEY_TEXT: &str = "\
:AES
generatorConstant=00112233445566778899aabbccddeeff
slot0x2CKeyX=101112131415161718191a1b1c1d1e1f
slot0x25KeyX=202122232425262728292a2b2c2d2e2f
slot0x18KeyX=303132333435363738393a3b3c3d3e3f
slot0x1BKeyX=404142434445464748494a4b4c4d4e4f
slot0x3DKeyX=505152535455565758595a5b5c5d5e5f
common0=606162636465666768696a6b6c6d6e6f
common1=707172737475767778797a7b7c7d7e7f
";

pub const WRONG_PRIMARY_KEY_TEXT: &str = "\
:AES
generatorConstant=00112233445566778899aabbccddeeff
slot0x2CKeyX=ffffffffffffffffffffffffffffffff
slot0x25KeyX=202122232425262728292a2b2c2d2e2f
slot0x18KeyX=303132333435363738393a3b3c3d3e3f
slot0x1BKeyX=404142434445464748494a4b4c4d4e4f
slot0x3DKeyX=505152535455565758595a5b5c5d5e5f
common0=606162636465666768696a6b6c6d6e6f
";

pub const WRONG_SECONDARY_KEY_TEXT: &str = "\
:AES
generatorConstant=00112233445566778899aabbccddeeff
slot0x2CKeyX=101112131415161718191a1b1c1d1e1f
slot0x25KeyX=ffffffffffffffffffffffffffffffff
slot0x18KeyX=303132333435363738393a3b3c3d3e3f
slot0x1BKeyX=404142434445464748494a4b4c4d4e4f
slot0x3DKeyX=505152535455565758595a5b5c5d5e5f
common0=606162636465666768696a6b6c6d6e6f
";

pub const EMPTY_KEY_TEXT: &str = ":AES\ncommon0=606162636465666768696a6b6c6d6e6f\n";

pub const KEY_Y: [u8; 16] = [
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0x9B, 0x9C, 0x9D, 0x9E, 0x9F,
];

pub const APPLICATION_TITLE: u64 = 0x0004_0000_0012_3456;
pub const SYSTEM_TITLE: u64 = 0x0004_0010_0012_3456;

pub fn test_keys() -> KeyBag {
    parse_aes_keys(TEST_KEY_TEXT).expect("synthetic test keys parse")
}

pub fn wrong_primary_keys() -> KeyBag {
    parse_aes_keys(WRONG_PRIMARY_KEY_TEXT).expect("synthetic wrong-primary keys parse")
}

pub fn wrong_secondary_keys() -> KeyBag {
    parse_aes_keys(WRONG_SECONDARY_KEY_TEXT).expect("synthetic wrong-secondary keys parse")
}

pub fn empty_keys() -> KeyBag {
    parse_aes_keys(EMPTY_KEY_TEXT).expect("synthetic minimal keys parse")
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

#[derive(Clone)]
pub struct Options {
    pub seed: Option<[u8; 16]>,
    pub content_cbc: bool,
    pub omit_ticket: bool,
    pub no_crypto: bool,
    pub fixed_key: bool,
    pub title_id: u64,
    pub secondary_slot: u8,
    pub per_file_hashes: bool,
    pub icon_smdh: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            seed: None,
            content_cbc: false,
            omit_ticket: false,
            no_crypto: false,
            fixed_key: false,
            title_id: APPLICATION_TITLE,
            secondary_slot: 1,
            per_file_hashes: true,
            icon_smdh: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyClass {
    Primary,
    Secondary,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: &'static str,
    pub offset: u64,
    pub size: u64,
    pub key: KeyClass,
}

pub struct Fixture {
    pub options: Options,
    pub plain_ncch: Vec<u8>,
    pub ncch_cipher: Vec<u8>,
    pub cia: Vec<u8>,
    pub cia_ncch_offset: u64,
    pub cia_tmd_offset: u64,
    pub ncsd: Vec<u8>,
    pub ncsd_ncch_offset: u64,
    pub exheader: Vec<u8>,
    pub exefs: Vec<u8>,
    pub romfs: Vec<u8>,
    pub entries: Vec<Entry>,
    pub title_key: [u8; 16],
    pub program_id: u64,
}

const EXEFS_OFFSET: u64 = 0x600;
const EXEFS_SIZE: u64 = 0x1000;
const ROMFS_OFFSET: u64 = 0x1600;
const ROMFS_SIZE: u64 = 0x1000;
const ROMFS_HASH_SIZE: u64 = 0x800;
const NCCH_SIZE: u64 = 0x2600;

pub fn build(options: Options) -> Fixture {
    let keys = test_keys();
    let title_id = options.title_id;
    let program_id = title_id;
    // 3dbrew NCCH: the fixed key is the system key when the title id's category has the system
    // bit (0x10), else the zero key
    let fixed = if (title_id >> 32) & 0x10 != 0 {
        SYSTEM_FIXED_KEY
    } else {
        [0u8; 16]
    };
    let primary = if options.fixed_key {
        fixed
    } else {
        keys.normal_key(0x2C, &KEY_Y).expect("slot 0x2C present")
    };
    let secondary_key_y = match options.seed {
        Some(seed) => {
            let mut hasher = Sha256::new();
            hasher.update(KEY_Y);
            hasher.update(seed);
            let digest = hasher.finalize();
            let mut derived = [0u8; 16];
            derived.copy_from_slice(&digest[..16]);
            derived
        }
        None => KEY_Y,
    };
    // 3dbrew NCCH flags[3]: 0x00 original, 0x01 7.x, 0x0A New 3DS 9.3, 0x0B New 3DS 9.6
    let secondary_slot = match options.secondary_slot {
        0x00 => 0x2C,
        0x01 => 0x25,
        0x0A => 0x18,
        0x0B => 0x1B,
        other => panic!("bad secondary slot option {other}"),
    };
    let secondary = if options.fixed_key {
        fixed
    } else {
        keys.normal_key(secondary_slot, &secondary_key_y)
            .expect("secondary slot present")
    };

    let exheader = pattern(0x400, 0x11);
    let mut code = pattern(0x400, 0x03);
    code[..4].copy_from_slice(b"CODE");
    let mut banner = pattern(0x200, 0x07);
    banner[..4].copy_from_slice(b"BANR");
    let mut icon = pattern(0x300, 0x0B);
    icon[..4].copy_from_slice(if options.icon_smdh { b"SMDH" } else { b"XXXX" });

    let entries = vec![
        Entry {
            name: ".code",
            offset: 0,
            size: code.len() as u64,
            key: KeyClass::Secondary,
        },
        Entry {
            name: "banner",
            offset: 0x500,
            size: banner.len() as u64,
            key: KeyClass::Primary,
        },
        Entry {
            name: "icon",
            offset: 0x800,
            size: icon.len() as u64,
            key: KeyClass::Primary,
        },
    ];
    let files: [(&str, &Vec<u8>); 3] = [(".code", &code), ("banner", &banner), ("icon", &icon)];

    let mut exefs = vec![0u8; EXEFS_SIZE as usize];
    for (index, entry) in entries.iter().enumerate() {
        let base = index * 16;
        let name = entry.name.as_bytes();
        exefs[base..base + name.len()].copy_from_slice(name);
        exefs[base + 8..base + 12].copy_from_slice(&(entry.offset as u32).to_le_bytes());
        exefs[base + 12..base + 16].copy_from_slice(&(entry.size as u32).to_le_bytes());
        let hash = if options.per_file_hashes {
            sha256(files[index].1)
        } else {
            [0u8; 32]
        };
        exefs[0xA0 + index * 32..0xC0 + index * 32].copy_from_slice(&hash);
        let start = (0x200 + entry.offset) as usize;
        exefs[start..start + files[index].1.len()].copy_from_slice(files[index].1);
    }

    let mut romfs = pattern(ROMFS_SIZE as usize, 0x22);
    empty_romfs(&mut romfs);
    let romfs_hash = sha256(&romfs[..ROMFS_HASH_SIZE as usize]);

    let mut header = [0u8; 0x200];
    header[..16].copy_from_slice(&KEY_Y);
    header[16..0x100].fill(0x5A);
    header[0x100..0x104].copy_from_slice(b"NCCH");
    let content_units = (NCCH_SIZE / 0x200) as u32;
    header[0x104..0x108].copy_from_slice(&content_units.to_le_bytes());
    header[0x108..0x110].copy_from_slice(&title_id.to_le_bytes());
    header[0x110..0x112].copy_from_slice(b"00");
    header[0x112..0x114].copy_from_slice(&2u16.to_le_bytes());
    header[0x118..0x120].copy_from_slice(&program_id.to_le_bytes());
    header[0x150..0x158].copy_from_slice(b"CTR-TEST");
    header[0x160..0x180].copy_from_slice(&sha256(&exheader));
    header[0x180..0x184].copy_from_slice(&0x400u32.to_le_bytes());
    header[0x188] = 0;
    header[0x189] = 0;
    header[0x18A] = 0;
    header[0x18B] = options.secondary_slot;
    header[0x18C] = 0;
    header[0x18D] = 0;
    header[0x18E] = 0;
    header[0x18F] = (if options.seed.is_some() { 0x20 } else { 0 })
        | (if options.no_crypto { 0x4 } else { 0 })
        | (if options.fixed_key { 0x1 } else { 0 });
    header[0x1A0..0x1A4].copy_from_slice(&((EXEFS_OFFSET / 0x200) as u32).to_le_bytes());
    header[0x1A4..0x1A8].copy_from_slice(&((EXEFS_SIZE / 0x200) as u32).to_le_bytes());
    header[0x1A8..0x1AC].copy_from_slice(&1u32.to_le_bytes());
    header[0x1B0..0x1B4].copy_from_slice(&((ROMFS_OFFSET / 0x200) as u32).to_le_bytes());
    header[0x1B4..0x1B8].copy_from_slice(&((ROMFS_SIZE / 0x200) as u32).to_le_bytes());
    header[0x1B8..0x1BC].copy_from_slice(&((ROMFS_HASH_SIZE / 0x200) as u32).to_le_bytes());
    header[0x1C0..0x1E0].copy_from_slice(&sha256(&exefs[..0x200]));
    header[0x1E0..0x200].copy_from_slice(&romfs_hash);
    if let Some(seed) = options.seed {
        header[0x114..0x118].copy_from_slice(&seed_check(&seed, program_id).to_be_bytes());
    }

    let mut plain_ncch = Vec::with_capacity(NCCH_SIZE as usize);
    plain_ncch.extend_from_slice(&header);
    plain_ncch.extend_from_slice(&exheader);
    plain_ncch.extend_from_slice(&exefs);
    plain_ncch.extend_from_slice(&romfs);
    assert_eq!(plain_ncch.len(), NCCH_SIZE as usize);

    let mut ncch_cipher = plain_ncch.clone();
    if !options.no_crypto {
        let exheader_counter = base_counter(title_id, 1);
        ctr_xor(&primary, &exheader_counter, &mut ncch_cipher[0x200..0x600]);
        encrypt_exefs(&mut ncch_cipher, title_id, &primary, &secondary);
        let romfs_counter = base_counter(title_id, 3);
        ctr_xor(
            &secondary,
            &romfs_counter,
            &mut ncch_cipher[ROMFS_OFFSET as usize..NCCH_SIZE as usize],
        );
    }

    let title_key = [0x77u8; 16];
    let content = if options.content_cbc {
        cbc_encrypt(&title_key, &[0u8; 16], &ncch_cipher).expect("content is block aligned")
    } else {
        ncch_cipher.clone()
    };

    let mut ticket = vec![0u8; 0x350];
    ticket[0..4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
    ticket[0x140 + 0x9C..0x140 + 0xA4].copy_from_slice(&title_id.to_be_bytes());
    ticket[0x140 + 0xB1] = 0;
    let title_keygen = keys
        .normal_key(0x3D, keys.common_key_y(0).expect("common0 present"))
        .expect("slot 0x3D present");
    let mut iv = [0u8; 16];
    iv[..8].copy_from_slice(&title_id.to_be_bytes());
    let encrypted_title_key =
        cbc_encrypt(&title_keygen, &iv, &title_key).expect("title key is one block");
    // 3dbrew Ticket: the encrypted title key at ticket data + 0x7F
    ticket[0x140 + 0x7F..0x140 + 0x8F].copy_from_slice(&encrypted_title_key);

    // an RSA-2048 (SHA-256) signed TMD: signature type 0x00010004, header at 0x140
    let mut tmd = vec![0u8; 0xB04 + 0x30];
    tmd[0..4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
    tmd[0x18C..0x194].copy_from_slice(&title_id.to_be_bytes());
    tmd[0x1DE..0x1E0].copy_from_slice(&1u16.to_be_bytes());
    tmd[0xB04 + 6..0xB04 + 8]
        .copy_from_slice(&(if options.content_cbc { 1u16 } else { 0u16 }).to_be_bytes());
    tmd[0xB04 + 8..0xB04 + 16].copy_from_slice(&(content.len() as u64).to_be_bytes());

    let header_size = 0x2020u64;
    let ticket_size = if options.omit_ticket {
        0u64
    } else {
        ticket.len() as u64
    };
    let tmd_size = tmd.len() as u64;
    let cert_offset = align64(header_size);
    let ticket_offset = align64(cert_offset);
    let tmd_offset = align64(ticket_offset + ticket_size);
    let content_offset = align64(tmd_offset + tmd_size);

    let mut cia = vec![0u8; header_size as usize];
    cia[0..4].copy_from_slice(&0x2020u32.to_le_bytes());
    cia[0x08..0x0C].copy_from_slice(&0u32.to_le_bytes());
    cia[0x0C..0x10].copy_from_slice(&(ticket_size as u32).to_le_bytes());
    cia[0x10..0x14].copy_from_slice(&(tmd_size as u32).to_le_bytes());
    cia[0x14..0x18].copy_from_slice(&0u32.to_le_bytes());
    cia[0x18..0x20].copy_from_slice(&(content.len() as u64).to_le_bytes());
    cia[0x20] = 0x80;
    cia.resize(cert_offset as usize, 0);
    if !options.omit_ticket {
        cia.extend_from_slice(&ticket);
    }
    cia.resize(tmd_offset as usize, 0);
    cia.extend_from_slice(&tmd);
    cia.resize(content_offset as usize, 0);
    cia.extend_from_slice(&content);

    let ncsd_offset = 0x400u64;
    let mut ncsd = vec![0u8; 0x200];
    ncsd[..0x100].fill(0x5A);
    ncsd[0x100..0x104].copy_from_slice(b"NCSD");
    let total = ncsd_offset + ncch_cipher.len() as u64;
    ncsd[0x104..0x108].copy_from_slice(&((total / 0x200) as u32).to_le_bytes());
    ncsd[0x108..0x110].copy_from_slice(&title_id.to_le_bytes());
    ncsd[0x120..0x124].copy_from_slice(&((ncsd_offset / 0x200) as u32).to_le_bytes());
    ncsd[0x124..0x128].copy_from_slice(&((ncch_cipher.len() as u64 / 0x200) as u32).to_le_bytes());
    ncsd.resize(ncsd_offset as usize, 0);
    ncsd.extend_from_slice(&ncch_cipher);

    Fixture {
        options,
        plain_ncch,
        ncch_cipher,
        cia,
        cia_ncch_offset: content_offset,
        cia_tmd_offset: tmd_offset,
        ncsd,
        ncsd_ncch_offset: ncsd_offset,
        exheader,
        exefs,
        romfs,
        entries,
        title_key,
        program_id,
    }
}

fn encrypt_exefs(ncch: &mut [u8], title_id: u64, primary: &[u8; 16], secondary: &[u8; 16]) {
    let exefs_base = EXEFS_OFFSET as usize;
    let header_counter = base_counter(title_id, 2);
    ctr_xor(
        primary,
        &header_counter,
        &mut ncch[exefs_base..exefs_base + 0x200],
    );
    let regions: [(u64, u64, KeyClass); 6] = [
        (0x200, 0x400, KeyClass::Secondary),
        (0x600, 0x100, KeyClass::Secondary),
        (0x700, 0x200, KeyClass::Primary),
        (0x900, 0x100, KeyClass::Secondary),
        (0xA00, 0x300, KeyClass::Primary),
        (0xD00, 0x300, KeyClass::Secondary),
    ];
    for (start, len, class) in regions {
        if len == 0 {
            continue;
        }
        let key = match class {
            KeyClass::Primary => primary,
            KeyClass::Secondary => secondary,
        };
        let entry_offset = start - 0x200;
        let counter = exefs_counter(title_id, entry_offset);
        let from = exefs_base + start as usize;
        ctr_xor(key, &counter, &mut ncch[from..from + len as usize]);
    }
}

fn base_counter(title_id: u64, region_type: u8) -> [u8; 16] {
    let mut counter = [0u8; 16];
    counter[..8].copy_from_slice(&title_id.to_be_bytes());
    counter[8] = region_type;
    counter
}

fn exefs_counter(title_id: u64, entry_offset: u64) -> [u8; 16] {
    add_blocks(base_counter(title_id, 2), (0x200 + entry_offset) / 16)
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|index| (index as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

/// A real (empty) RomFS at the start of `out`, as 3dbrew's RomFS page lays it out: the IVFC
/// header (magic, magic id 0x10000, master hash size, three level descriptors of 0x18 bytes, the
/// header size 0x5C), level 3 after the header and master hash aligned to its block size
/// (2^7 here), then the level-3 header (0x28) naming a one-bucket directory hash table, the root
/// directory entry (no siblings, children or files), an empty file hash bucket and no files.
fn empty_romfs(out: &mut [u8]) {
    let put =
        |out: &mut [u8], at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    out[..0x100].fill(0);
    put(out, 0x00, b"IVFC");
    put(out, 0x04, &0x1_0000u32.to_le_bytes());
    put(out, 0x08, &0x20u32.to_le_bytes()); // master hash size
    for level in 0..3usize {
        put(out, 0x0C + level * 0x18 + 0x10, &7u32.to_le_bytes()); // block size log2
    }
    put(out, 0x54, &0x5Cu32.to_le_bytes());
    let level3 = 0x80; // (0x60 + 0x20) aligned to 0x80
    let none = 0xFFFF_FFFFu32.to_le_bytes();
    let header: [(usize, u32); 10] = [
        (0x00, 0x28), // header length
        (0x04, 0x28), // directory hash table offset, length
        (0x08, 4),
        (0x0C, 0x2C), // directory metadata table offset, length
        (0x10, 0x18),
        (0x14, 0x44), // file hash table offset, length
        (0x18, 4),
        (0x1C, 0x48), // file metadata table offset, length
        (0x20, 0),
        (0x24, 0x48), // file data offset
    ];
    for (at, value) in header {
        put(out, level3 + at, &value.to_le_bytes());
    }
    put(out, level3 + 0x28, &0u32.to_le_bytes()); // the bucket holds the root at 0
    let root = level3 + 0x2C;
    put(out, root, &0u32.to_le_bytes()); // parent: itself
    for field in [4, 8, 12, 16] {
        put(out, root + field, &none); // sibling, child, first file, next in bucket
    }
    put(out, root + 20, &0u32.to_le_bytes()); // name length
    put(out, level3 + 0x44, &none); // the file bucket is empty
}

fn align64(value: u64) -> u64 {
    (value + 0x3F) & !0x3F
}

pub fn seeddb_for(fixture: &Fixture) -> Option<SeedDb> {
    fixture.options.seed.map(|seed| {
        SeedDb::parse(&seeddb_file(fixture.program_id, seed)).expect("one seeddb record parses")
    })
}

pub fn seeddb_with_wrong_seed(fixture: &Fixture) -> SeedDb {
    SeedDb::parse(&seeddb_file(fixture.program_id, [0xEEu8; 16])).expect("one seeddb record parses")
}

/// a one-record seeddb.bin as 3dbrew lays it out: a 0x10-byte header (u32 count + padding),
/// then the 0x20-byte record (program id LE, seed, 8 padding bytes)
pub fn seeddb_file(program_id: u64, seed: [u8; 16]) -> Vec<u8> {
    let mut out = 1u32.to_le_bytes().to_vec();
    out.extend_from_slice(&[0u8; 12]);
    out.extend_from_slice(&program_id.to_le_bytes());
    out.extend_from_slice(&seed);
    out.extend_from_slice(&[0u8; 8]);
    out
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    pub fn new(name: &str, bytes: &[u8]) -> Self {
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "cia3ds-w2-{}-{}-{}.bin",
            std::process::id(),
            name,
            sequence
        ));
        fs::write(&path, bytes).expect("temp fixture writes");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
