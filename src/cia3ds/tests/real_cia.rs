use std::fs;
use std::path::PathBuf;

use cia3ds::{DecryptingSource, KeyBag, MAX_READ};
use sha2::{Digest, Sha256};

fn existing_env(name: &str) -> Option<PathBuf> {
    let value = std::env::var_os(name)?;
    let path = PathBuf::from(value);
    path.exists().then_some(path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn stream_hash(source: &DecryptingSource, offset: u64, len: u64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    let mut position = 0u64;
    while position < len {
        let chunk = (len - position).min(MAX_READ);
        hasher.update(
            source
                .read_at(offset + position, chunk)
                .expect("bounded read"),
        );
        position += chunk;
    }
    hasher.finalize().into()
}

#[test]
fn real_moon_cia_decrypts_and_verifies() {
    let Some(path) = existing_env("NXRS_3DS_REAL_CIA") else {
        println!("skipped: set NXRS_3DS_REAL_CIA to the Pokemon Moon .cia to run this test");
        return;
    };
    let keys = KeyBag::builtin().expect("the built-in keys decode");
    let source = DecryptingSource::open(&path, &keys)
        .expect("the real dump opens: ExHeader, ExeFS and RomFS hashes verify");
    let ncch = source.ncch();

    println!("container: {:?}", source.container_kind());
    println!("content0: 0x{:X}", source.content0_offset());
    println!("title id: 0x{:016X}", ncch.title_id());
    println!("NCCH content size: 0x{:X}", ncch.content_size());
    println!(
        "ExHeader stored hash: {}",
        hex(&ncch.exheader_hash().expect("has"))
    );
    println!(
        "ExeFS stored hash: {}",
        hex(&ncch.exefs_hash().expect("has"))
    );
    println!(
        "RomFS stored hash: {}",
        hex(&ncch.romfs_hash().expect("has"))
    );
    for entry in source.exefs() {
        println!(
            "ExeFS {} offset 0x{:X} size 0x{:X}",
            entry.name, entry.offset, entry.size
        );
    }

    let icon = source.smdh().expect("the icon is an SMDH");
    println!("icon bytes: {} (magic {})", icon.len(), hex(&icon[..4]));
    assert_eq!(&icon[..4], b"SMDH");

    if let Some(dump) = existing_env("NXRS_3DS_EXEFS_DUMP") {
        let bytes = fs::read(&dump).expect("the decrypted ExeFS dump is readable");
        println!("ctrtool ExeFS dump bytes: 0x{:X}", bytes.len());
        let mut compared = 0usize;
        for name in [".code", "banner", "icon"] {
            let entry = source
                .exefs()
                .iter()
                .find(|entry| entry.name == name)
                .expect("the ExeFS entry exists");
            let ours = source.exefs_file(name).expect("the file decrypts");
            let start = 0x200 + entry.offset as usize;
            let expected = &bytes[start..start + ours.len()];
            assert_eq!(
                ours.as_slice(),
                expected,
                "{name} is byte-identical to ctrtool's dump"
            );
            compared += ours.len();
            println!("{name}: {} bytes identical", ours.len());
        }
        println!("total bytes compared: {compared}");
    } else {
        println!("skipped byte-compare: set NXRS_3DS_EXEFS_DUMP to ctrtool's decrypted ExeFS");
    }

    let romfs_at = source.content0_offset() + ncch.romfs_offset().expect("RomFS present");
    let romfs_size = ncch.romfs_size().expect("RomFS present");
    let sample = 64 * 1024 * 1024u64;
    let first_len = sample.min(romfs_size);
    let first = stream_hash(&source, romfs_at, first_len);
    println!("RomFS first {first_len} bytes: sha256 {}", hex(&first));
    assert_eq!(&source.read_at(romfs_at, 4).expect("read"), b"IVFC");
    if romfs_size > sample {
        let last = stream_hash(&source, romfs_at + romfs_size - sample, sample);
        println!("RomFS last {sample} bytes: sha256 {}", hex(&last));
    }
    println!("RomFS size: 0x{:X}", romfs_size);
}
