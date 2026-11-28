#![cfg(test)]
//! encrypted 3DS fixtures for the engine hook tests: the W2 `cia3ds` fixture key set wrapped
//! around the translator's own plaintext `.cxi`, whose RomFS tree is real so `DumpFiles` and
//! staging are exercised (the W2 fixture's RomFS is a byte pattern, not a tree).

use cia3ds::crypto::ctr_xor;
use cia3ds::keys::KeyBag;
use cia3ds::ncch::add_blocks;
use sha2::{Digest, Sha256};

use crate::rom::tests::rom_bytes_icon;

#[path = "../../cia3ds/tests/common/mod.rs"]
pub mod cia;

/// the title id the fixtures are encrypted for
pub const TITLE_ID: u64 = cia::APPLICATION_TITLE;
/// the ExeFS starts right after the NCCH header and its 0x400-byte ExHeader
const EXEFS: u64 = 0x600;
/// the media unit the NCCH counts in
const UNIT: u64 = 0x200;

/// one title in its three containers, encrypted with the synthetic W2 key set
pub struct Encrypted {
    pub cxi: Vec<u8>,
    pub cia: Vec<u8>,
    pub ncsd: Vec<u8>,
    pub keys: KeyBag,
}

pub fn build(code: &[u8], files: &[(&str, &[u8])], icon: Option<&[u8]>) -> Encrypted {
    let mut ncch = rom_bytes_icon(code, files, icon);
    ncch.resize(ncch.len().next_multiple_of(UNIT as usize), 0);
    let has_romfs = u32_at(&ncch, 0x1B4) != 0;
    let romfs_at = if has_romfs {
        u32_at(&ncch, 0x1B0) as u64 * UNIT
    } else {
        0
    };
    // the stored RomFS hash covers 0x800 bytes; a tiny tree is padded so it can be checked
    if has_romfs && (ncch.len() as u64) < romfs_at + 0x800 {
        ncch.resize((romfs_at + 0x800) as usize, 0);
    }
    let romfs_len = if has_romfs {
        ncch.len() as u64 - romfs_at
    } else {
        0
    };
    let exefs_len = if has_romfs {
        romfs_at - EXEFS
    } else {
        ncch.len() as u64 - EXEFS
    };

    // the NCCH header fields the crate parses
    let content_units = (ncch.len() as u64 / UNIT) as u32;
    put32(&mut ncch, 0x104, content_units);
    put64(&mut ncch, 0x108, TITLE_ID);
    put16(&mut ncch, 0x112, 2);
    put64(&mut ncch, 0x118, TITLE_ID);
    ncch[..16].copy_from_slice(&cia::KEY_Y);
    ncch[0x18B] = 1;
    ncch[0x18F] = 0;
    put32(&mut ncch, 0x1A4, (exefs_len / UNIT) as u32);
    put32(&mut ncch, 0x1A8, 1);
    put32(&mut ncch, 0x180, 0x400);
    let exheader: [u8; 32] = Sha256::digest(&ncch[0x200..0x600]).into();
    ncch[0x160..0x180].copy_from_slice(&exheader);
    let exefs_hash: [u8; 32] = Sha256::digest(&ncch[EXEFS as usize..EXEFS as usize + 0x200]).into();
    ncch[0x1C0..0x1E0].copy_from_slice(&exefs_hash);
    if has_romfs {
        put32(&mut ncch, 0x1B4, (romfs_len / UNIT) as u32);
        put32(&mut ncch, 0x1B8, 4);
        let romfs_hash: [u8; 32] =
            Sha256::digest(&ncch[romfs_at as usize..romfs_at as usize + 0x800]).into();
        ncch[0x1E0..0x200].copy_from_slice(&romfs_hash);
    }

    let keys = cia::test_keys();
    let primary = keys.normal_key(0x2C, &cia::KEY_Y).expect("primary key");
    let secondary = keys.normal_key(0x25, &cia::KEY_Y).expect("secondary key");
    let mut cipher = ncch.clone();
    ctr_xor(&primary, &counter(1), &mut cipher[0x200..0x600]);
    ctr_xor(
        &primary,
        &counter(2),
        &mut cipher[EXEFS as usize..EXEFS as usize + 0x200],
    );
    for (name, offset, size) in entries(&ncch) {
        if size == 0 {
            continue;
        }
        let (key, blocks) = if name == ".code" || name == ".firm" {
            (secondary, (0x200 + offset) / 16)
        } else {
            (primary, (0x200 + offset) / 16)
        };
        let from = (EXEFS + 0x200 + offset) as usize;
        let mut stream = counter(2);
        stream = add_blocks(stream, blocks);
        ctr_xor(&key, &stream, &mut cipher[from..from + size as usize]);
    }
    if has_romfs {
        ctr_xor(&secondary, &counter(3), &mut cipher[romfs_at as usize..]);
    }

    Encrypted {
        cxi: cipher.clone(),
        cia: wrap_cia(&cipher),
        ncsd: wrap_ncsd(&cipher),
        keys,
    }
}

fn entries(ncch: &[u8]) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for index in 0..10 {
        let entry = &ncch[(EXEFS as usize) + index * 16..(EXEFS as usize) + index * 16 + 16];
        let end = entry[..8].iter().position(|&b| b == 0).unwrap_or(8);
        if end == 0 {
            continue;
        }
        let name = String::from_utf8_lossy(&entry[..end]).into_owned();
        out.push((name, u32_at(entry, 8) as u64, u32_at(entry, 12) as u64));
    }
    out
}

fn counter(kind: u8) -> [u8; 16] {
    let mut counter = [0u8; 16];
    counter[..8].copy_from_slice(&TITLE_ID.to_be_bytes());
    counter[8] = kind;
    counter
}

fn wrap_cia(content: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 0x2020];
    out[..4].copy_from_slice(&0x2020u32.to_le_bytes());
    out[0x20] = 0x80;
    let tmd_at = 0x2040usize;
    let signature = 0x140;
    let record = tmd_at + signature + 0xC4 + 64 * 0x24;
    let tmd_size = record + 0x30 - tmd_at;
    let content_at = (tmd_at + tmd_size).next_multiple_of(0x40);
    out.resize(content_at + content.len(), 0);
    out[0x10..0x14].copy_from_slice(&(tmd_size as u32).to_le_bytes());
    out[0x18..0x20].copy_from_slice(&(content.len() as u64).to_le_bytes());
    out[tmd_at..tmd_at + 4].copy_from_slice(&0x0001_0004u32.to_be_bytes());
    let title_id_at = tmd_at + signature + 0x4C;
    out[title_id_at..title_id_at + 8].copy_from_slice(&TITLE_ID.to_be_bytes());
    let count_at = tmd_at + signature + 0x9E;
    out[count_at..count_at + 2].copy_from_slice(&1u16.to_be_bytes());
    out[record + 4..record + 6].copy_from_slice(&0u16.to_be_bytes());
    out[record + 8..record + 16].copy_from_slice(&(content.len() as u64).to_be_bytes());
    out[content_at..].copy_from_slice(content);
    out
}

fn wrap_ncsd(content: &[u8]) -> Vec<u8> {
    let at = 0x400u64;
    let mut out = vec![0u8; 0x200];
    out[0x100..0x104].copy_from_slice(b"NCSD");
    out[0x104..0x108].copy_from_slice(&(((at + content.len() as u64) / UNIT) as u32).to_le_bytes());
    out[0x108..0x110].copy_from_slice(&TITLE_ID.to_le_bytes());
    out[0x120..0x124].copy_from_slice(&((at / UNIT) as u32).to_le_bytes());
    out[0x124..0x128].copy_from_slice(&((content.len() as u64 / UNIT) as u32).to_le_bytes());
    out.resize(at as usize, 0);
    out.extend_from_slice(content);
    out
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// a temporary file over `bytes` (removed on drop)
pub struct Temp {
    path: std::path::PathBuf,
}

impl Temp {
    pub fn new(name: &str, bytes: &[u8]) -> Temp {
        let path = std::env::temp_dir().join(format!(
            "translator3ds-w3-{name}-{}.bin",
            std::process::id()
        ));
        std::fs::write(&path, bytes).expect("fixture writes");
        Temp { path }
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
