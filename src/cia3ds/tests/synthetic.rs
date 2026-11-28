mod common;

use common::*;

use cia3ds::source::ContainerKind;
use cia3ds::{CiaError, DecryptingSource, NcchError, SourceError, MAX_READ};

fn open(fixture: &Fixture, keys: &cia3ds::KeyBag) -> DecryptingSource {
    let file = TempFile::new("fixture", &fixture.cia);
    DecryptingSource::open(file.path(), keys).expect("fixture opens and its hashes verify")
}

#[test]
fn cia_decrypts_on_read_at_absolute_offsets() {
    let fixture = build(Options::default());
    let keys = test_keys();
    let source = open(&fixture, &keys);
    let c0 = fixture.cia_ncch_offset;

    assert_eq!(source.container_kind(), ContainerKind::Cia);
    assert_eq!(source.content0_offset(), c0);
    assert_eq!(source.container_content_size(), 0x2600);
    assert_eq!(&source.ncch_header()[0x100..0x104], b"NCCH");

    assert_eq!(
        source.read_at(c0, 0x200).unwrap().as_slice(),
        &fixture.plain_ncch[..0x200]
    );
    assert_eq!(
        source.read_at(c0 + 0x200, 0x400).unwrap().as_slice(),
        &fixture.exheader[..]
    );
    assert_eq!(
        source.exefs_file(".code").unwrap().as_slice(),
        &fixture.plain_ncch[0x800..0xC00]
    );
    assert_eq!(
        source.exefs_file("banner").unwrap().as_slice(),
        &fixture.plain_ncch[0xD00..0xF00]
    );
    assert_eq!(
        source.icon().unwrap().as_slice(),
        &fixture.plain_ncch[0x1000..0x1300]
    );
    assert_eq!(
        source.smdh().unwrap().as_slice(),
        &fixture.plain_ncch[0x1000..0x1300]
    );
    assert_eq!(
        cia3ds::source::smdh(TempFile::new("smdh", &fixture.cia).path(), &keys)
            .unwrap()
            .as_slice(),
        &fixture.plain_ncch[0x1000..0x1300]
    );

    assert_eq!(
        source.read_at(c0, 0x2600).unwrap().as_slice(),
        &fixture.plain_ncch[..]
    );
    assert_eq!(
        source.read_at(c0 + 0x180, 0x2000).unwrap().as_slice(),
        &fixture.plain_ncch[0x180..0x2180]
    );
    assert_eq!(
        source.read_at(c0 + 0x803, 0x123).unwrap().as_slice(),
        &fixture.plain_ncch[0x803..0x926]
    );
    assert_eq!(
        source.read_at(c0 + 0x1500, 0x400).unwrap().as_slice(),
        &fixture.plain_ncch[0x1500..0x1900]
    );
    assert_eq!(
        source.read_at(0, 0x40).unwrap().as_slice(),
        &fixture.cia[..0x40]
    );

    let names: Vec<&str> = source
        .exefs()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, [".code", "banner", "icon"]);
    assert_eq!(source.exefs()[0].offset, 0);
    assert_eq!(source.exefs()[1].offset, 0x500);
    assert_eq!(source.exefs()[2].offset, 0x800);

    assert!(source.read_at(c0, 0).unwrap().is_empty());
    assert!(matches!(
        source.read_at(c0, MAX_READ + 1),
        Err(SourceError::ReadTooLarge { .. })
    ));
    assert!(matches!(
        source.read_at(c0 + 0x2600, 0x200),
        Err(SourceError::ReadOutOfRange { .. })
    ));
}

#[test]
fn ncsd_partition_zero_and_bare_ncch_containers() {
    let fixture = build(Options::default());
    let keys = test_keys();

    let ncsd = TempFile::new("ncsd", &fixture.ncsd);
    let source = DecryptingSource::open(ncsd.path(), &keys).expect("NCSD opens");
    assert_eq!(source.container_kind(), ContainerKind::Ncsd);
    assert_eq!(source.content0_offset(), fixture.ncsd_ncch_offset);
    assert_eq!(
        source
            .read_at(fixture.ncsd_ncch_offset + 0x200, 0x400)
            .unwrap()
            .as_slice(),
        &fixture.exheader[..]
    );

    let bare = TempFile::new("ncch", &fixture.ncch_cipher);
    let source = DecryptingSource::open(bare.path(), &keys).expect("bare NCCH opens");
    assert_eq!(source.container_kind(), ContainerKind::Ncch);
    assert_eq!(source.content0_offset(), 0);
    assert_eq!(
        source.read_at(0x1600, 0x200).unwrap().as_slice(),
        &fixture.romfs[..0x200]
    );
}

#[test]
fn hashes_name_the_region_and_wrong_keys_fail() {
    let fixture = build(Options::default());
    let keys = test_keys();
    let c0 = fixture.cia_ncch_offset;

    for (offset, expected_region) in [
        (c0 + 0x200, "ExHeader"),
        (c0 + 0x600, "ExeFS"),
        (c0 + 0x1600, "RomFS"),
        (c0 + 0x800, "ExeFS file .code"),
        (c0 + 0xD00, "ExeFS file banner"),
    ] {
        let mut tampered = fixture.cia.clone();
        tampered[offset as usize] ^= 0x01;
        let file = TempFile::new("tampered", &tampered);
        let Err(error) = DecryptingSource::open(file.path(), &keys) else {
            panic!("a tampered dump must not open");
        };
        match error {
            SourceError::HashMismatch { region, .. } => assert_eq!(region, expected_region),
            other => panic!("expected a hash mismatch, got {other}"),
        }
    }

    let good = TempFile::new("good", &fixture.cia);
    let Err(error) = DecryptingSource::open(good.path(), &wrong_primary_keys()) else {
        panic!("the wrong primary key must fail");
    };
    assert!(matches!(
        error,
        SourceError::HashMismatch { ref region, .. } if region == "ExHeader"
    ));

    let Err(error) = DecryptingSource::open(good.path(), &wrong_secondary_keys()) else {
        panic!("the wrong secondary key must fail");
    };
    assert!(matches!(
        error,
        SourceError::HashMismatch { ref region, .. } if region == "RomFS"
    ));
}

#[test]
fn zeroed_per_file_hashes_are_not_checked() {
    let fixture = build(Options {
        per_file_hashes: false,
        ..Options::default()
    });
    let mut tampered = fixture.cia.clone();
    let at = (fixture.cia_ncch_offset + 0x800) as usize;
    tampered[at] ^= 0x01;
    let file = TempFile::new("zero-hash", &tampered);
    let source = DecryptingSource::open(file.path(), &test_keys())
        .expect("a zero per-file hash is not a gate");
    let code = source.exefs_file(".code").expect(".code is present");
    assert_ne!(code.as_slice(), &fixture.plain_ncch[0x800..0xC00]);
}

#[test]
fn seed_crypto_uses_the_seeddb_and_check_word() {
    let seed = [0x33u8; 16];
    let fixture = build(Options {
        seed: Some(seed),
        ..Options::default()
    });
    let keys = test_keys();
    let file = TempFile::new("seed", &fixture.cia);

    let seeddb = seeddb_for(&fixture).expect("fixture has a seed");
    let source =
        DecryptingSource::open_with_seeddb(file.path(), &keys, Some(&seeddb)).expect("seed opens");
    assert_eq!(
        source
            .read_at(fixture.cia_ncch_offset, 0x2600)
            .unwrap()
            .as_slice(),
        &fixture.plain_ncch[..]
    );

    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a seed title without a seeddb must refuse");
    };
    assert!(matches!(
        error,
        SourceError::MissingSeed { program_id, .. } if program_id == fixture.program_id
    ));

    let wrong = seeddb_with_wrong_seed(&fixture);
    let Err(error) = DecryptingSource::open_with_seeddb(file.path(), &keys, Some(&wrong)) else {
        panic!("a wrong seed must refuse");
    };
    assert!(matches!(error, SourceError::Seed(_)));
}

#[test]
fn content_cbc_layer_decrypts_on_read() {
    let fixture = build(Options {
        content_cbc: true,
        ..Options::default()
    });
    let keys = test_keys();
    let file = TempFile::new("cbc", &fixture.cia);
    let source = DecryptingSource::open(file.path(), &keys).expect("CBC content opens");
    let c0 = fixture.cia_ncch_offset;

    assert_eq!(
        source.read_at(c0, 0x2600).unwrap().as_slice(),
        &fixture.plain_ncch[..]
    );
    assert_eq!(
        source.read_at(c0 + 0x180, 0x2000).unwrap().as_slice(),
        &fixture.plain_ncch[0x180..0x2180]
    );
    assert_eq!(
        source.read_at(c0 + 0x807, 0x101).unwrap().as_slice(),
        &fixture.plain_ncch[0x807..0x908]
    );
    assert_eq!(
        source.smdh().unwrap().as_slice(),
        &fixture.plain_ncch[0x1000..0x1300]
    );

    let missing = build(Options {
        content_cbc: true,
        omit_ticket: true,
        ..Options::default()
    });
    let file = TempFile::new("cbc-no-ticket", &missing.cia);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a CBC content without a ticket must refuse");
    };
    assert!(matches!(
        error,
        SourceError::Cia(CiaError::MissingTicketForCbc)
    ));
}

#[test]
fn fixed_key_and_no_crypto_need_no_keygen() {
    let keys = empty_keys();

    let fixed = build(Options {
        fixed_key: true,
        ..Options::default()
    });
    let file = TempFile::new("fixed-app", &fixed.cia);
    let source = DecryptingSource::open(file.path(), &keys).expect("fixed app key needs no keygen");
    assert_eq!(
        source
            .read_at(fixed.cia_ncch_offset, 0x2600)
            .unwrap()
            .as_slice(),
        &fixed.plain_ncch[..]
    );

    let system = build(Options {
        fixed_key: true,
        title_id: SYSTEM_TITLE,
        ..Options::default()
    });
    let file = TempFile::new("fixed-system", &system.cia);
    let source =
        DecryptingSource::open(file.path(), &keys).expect("fixed system key needs no keygen");
    assert_eq!(
        source
            .read_at(system.cia_ncch_offset, 0x2600)
            .unwrap()
            .as_slice(),
        &system.plain_ncch[..]
    );

    let plain = build(Options {
        no_crypto: true,
        ..Options::default()
    });
    let file = TempFile::new("no-crypto", &plain.cia);
    let source = DecryptingSource::open(file.path(), &keys).expect("no-crypto needs no keys");
    assert_eq!(
        source.read_at(0, 0x2020).unwrap().as_slice(),
        &plain.cia[..0x2020]
    );
    assert_eq!(
        source
            .read_at(plain.cia_ncch_offset + 0x200, 0x400)
            .unwrap()
            .as_slice(),
        &plain.exheader[..]
    );
}

#[test]
fn secondary_slot_mapping_selects_the_key_x() {
    for slot in [0x00u8, 0x01, 0x0A, 0x0B] {
        let fixture = build(Options {
            secondary_slot: slot,
            ..Options::default()
        });
        let source = open(&fixture, &test_keys());
        assert_eq!(
            source
                .read_at(fixture.cia_ncch_offset, 0x2600)
                .unwrap()
                .as_slice(),
            &fixture.plain_ncch[..],
            "secondary slot {slot}"
        );
    }
}

#[test]
fn refusals_are_named() {
    let keys = test_keys();

    let unknown = TempFile::new("unknown", &[0u8; 0x200]);
    let Err(error) = DecryptingSource::open(unknown.path(), &keys) else {
        panic!("random bytes must refuse");
    };
    assert!(matches!(error, SourceError::UnknownContainer));

    let short = TempFile::new("short", &[0u8; 0x100]);
    let Err(error) = DecryptingSource::open(short.path(), &keys) else {
        panic!("a short file must refuse");
    };
    assert!(matches!(
        error,
        SourceError::ContainerTooShort { len: 0x100 }
    ));

    let twl = build(Options {
        title_id: 0x0004_8004_1234_5678,
        ..Options::default()
    });
    let file = TempFile::new("twl", &twl.cia);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a TWL title must refuse");
    };
    assert!(error.to_string().contains("TWL"));

    let fixture = build(Options::default());
    let mut version = fixture.ncch_cipher.clone();
    version[0x112..0x114].copy_from_slice(&1u16.to_le_bytes());
    let file = TempFile::new("version", &version);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("version 1 must refuse");
    };
    assert!(matches!(
        error,
        SourceError::Ncch(NcchError::UnsupportedVersion { version: 1 })
    ));

    let mut shifted = fixture.ncch_cipher.clone();
    shifted[0x18E] = 1;
    let file = TempFile::new("shifted", &shifted);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a shifted media unit must refuse");
    };
    assert!(matches!(
        error,
        SourceError::Ncch(NcchError::UnsupportedMediaUnit { shift: 1 })
    ));

    let mut bad_slot = fixture.ncch_cipher.clone();
    bad_slot[0x18B] = 7;
    let file = TempFile::new("bad-slot", &bad_slot);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("an unknown secondary slot must refuse");
    };
    assert!(matches!(
        error,
        SourceError::Ncch(NcchError::UnknownSecondarySlot { value: 7 })
    ));

    let mut bad_exefs = fixture.ncch_cipher.clone();
    bad_exefs[0x1A4..0x1A8].copy_from_slice(&1u32.to_le_bytes());
    let file = TempFile::new("bad-exefs", &bad_exefs);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("an out-of-bounds ExeFS must refuse");
    };
    assert!(matches!(
        error,
        SourceError::Ncch(NcchError::ExeFsEntryOutOfBounds { .. })
    ));

    let mut mismatch = fixture.cia.clone();
    let at = (fixture.cia_ncch_offset + 0x104) as usize;
    mismatch[at..at + 4].copy_from_slice(&0x100u32.to_le_bytes());
    let file = TempFile::new("content-size", &mismatch);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a content size larger than the container must refuse");
    };
    assert!(matches!(error, SourceError::ContentSizeMismatch { .. }));

    let mut truncated = fixture.cia.clone();
    truncated.truncate(0x1000);
    let file = TempFile::new("truncated", &truncated);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("a truncated CIA must refuse");
    };
    assert!(matches!(error, SourceError::Cia(_)));

    let cbc = build(Options {
        content_cbc: true,
        ..Options::default()
    });
    let mut unaligned = cbc.cia.clone();
    let size_at = (cbc.cia_tmd_offset + 0xB04 + 8) as usize;
    let size = (cbc.cia.len() as u64 - cbc.cia_ncch_offset) + 1;
    unaligned[size_at..size_at + 8].copy_from_slice(&size.to_be_bytes());
    unaligned.push(0);
    let file = TempFile::new("cbc-unaligned", &unaligned);
    let Err(error) = DecryptingSource::open(file.path(), &keys) else {
        panic!("an unaligned CBC content must refuse");
    };
    assert!(matches!(error, SourceError::CbcSizeUnaligned { .. }));

    let bad_icon = build(Options {
        icon_smdh: false,
        ..Options::default()
    });
    let source = open(&bad_icon, &keys);
    assert!(matches!(source.smdh(), Err(SourceError::BadSmdh)));
    assert!(matches!(
        source.exefs_file("nope"),
        Err(SourceError::MissingExeFsFile { .. })
    ));
}
