//! The boot setup a 3DS title needs before its first instruction, shared by the built game
//! (`front3ds`) and the developer harness (`boot3ds_os`): the exe's segments mapped at the
//! exheader's addresses, the fixed regions (heap, LINEAR, stack, VRAM, MMIO, DSP, the config
//! pages), the config page words the SDK reads, and the dump's RomFS image range.

use runtime3ds::mem::{Kind, Memory, Perm, State};
use std::path::Path;
use translator3ds::image::Image;

/// the main thread's stack: its top and size (the SDK's crt0 reads them from the exheader;
/// retail titles take 0x4000 under 0x10000000)
pub const STACK_TOP: u32 = 0x1000_0000;
pub const STACK_SIZE: u32 = 0x4000;

/// maps the exe's text/rodata (read-only) and data + bss (read-write), loaded with the image's
/// bytes
pub fn map_image(memory: &Memory, image: &Image, bss: u32) -> Result<(), String> {
    let rounded = |bytes: u32| bytes.next_multiple_of(0x1000);
    for (base, bytes) in [(image.text.base, &image.text.bytes), (image.rodata.base, &image.rodata.bytes)] {
        memory
            .map(base, rounded(bytes.len() as u32).max(0x1000), Perm::R, State::Code, Kind::Exe)
            .map_err(|e| format!("{base:#x}: {e}"))?;
        memory.load_bytes(base, bytes);
    }
    let data_span = rounded(image.data.bytes.len() as u32 + bss);
    memory
        .map(image.data.base, data_span, Perm::Rw, State::Private, Kind::Exe)
        .map_err(|e| format!("{:#x}: {e}", image.data.base))?;
    memory.write_bytes(image.data.base, &image.data.bytes);
    Ok(())
}

/// the fixed regions of an application's address space and the config page words the SDK
/// reads at start (3dbrew `Memory layout`, `Configuration Memory`)
pub fn map_regions(memory: &Memory) -> Result<(), String> {
    for (base, size, perm, state, kind) in [
        (0x0800_0000, 0x0400_0000, Perm::Rw, State::Private, Kind::Heap),
        (0x1400_0000, 0x0800_0000, Perm::Rw, State::Continuous, Kind::Linear),
        (0x0FF0_0000, 0x0010_0000, Perm::Rw, State::Private, Kind::Stack),
        (0x1F00_0000, 0x0060_0000, Perm::Rw, State::Locked, Kind::Vram),
        (0x1EC0_0000, 0x0040_0000, Perm::Rw, State::Io, Kind::Mmio),
        (0x1FF0_0000, 0x0008_0000, Perm::Rw, State::Locked, Kind::Dsp),
        (0x1FF8_0000, 0x0000_1000, Perm::R, State::Static, Kind::Config),
        (0x1FF8_1000, 0x0000_1000, Perm::R, State::Static, Kind::SharedConfig),
    ] {
        memory.map(base, size, perm, state, kind).map_err(|e| format!("{base:#x}: {e}"))?;
    }
    let poke = |address: u32, value: u32| memory.load_bytes(address, &value.to_le_bytes());
    // APPMEMTYPE, APPMEMALLOC, SYSMEMALLOC, BASEMEMALLOC
    poke(0x1FF8_0030, 0);
    poke(0x1FF8_0040, 0x0400_0000);
    poke(0x1FF8_0044, 0x02C0_0000);
    poke(0x1FF8_0048, 0x0140_0000);
    Ok(())
}

/// the program id an exheader carries (ARM11 local system capabilities at 0x200, 3dbrew
/// `NCCH/Extended Header`)
pub fn exheader_program_id(exheader: &[u8]) -> u64 {
    exheader.get(0x200..0x208).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
}

/// the dump a build's data folder was staged from: `romfs.source`'s first line
pub fn staged_dump(data: &Path) -> Option<std::path::PathBuf> {
    let record = std::fs::read_to_string(data.join("romfs.source")).ok()?;
    let first = record.lines().next()?.trim();
    (!first.is_empty()).then(|| std::path::PathBuf::from(first))
}

/// the RomFS IVFC level-3 image: (offset in the dump, size). A cart's exe is partition 0; a bare
/// NCCH/CXI sits at 0. Mirrors 3dbrew `RomFS` (header 0x5C, level-3 logical offset/size at
/// 0x3C/0x44, block log2 at 0x4C) and translator3ds's `read_romfs`.
pub fn romfs_image_range(dump: &Path) -> Option<(u64, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(dump).ok()?;
    let mut head = [0u8; 0x200];
    file.read_exact(&mut head).ok()?;
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let ncch = if &head[0x100..0x104] == b"NCSD" {
        word(&head, 0x120) as u64 * 0x200
    } else if &head[0x100..0x104] == b"NCCH" {
        0
    } else {
        return None;
    };
    let mut ncch_header = [0u8; 0x200];
    file.seek(SeekFrom::Start(ncch)).ok()?;
    file.read_exact(&mut ncch_header).ok()?;
    if &ncch_header[0x100..0x104] != b"NCCH" {
        return None;
    }
    let romfs_offset = ncch + word(&ncch_header, 0x1B0) as u64 * 0x200;
    let mut ivfc = [0u8; 0x5C];
    file.seek(SeekFrom::Start(romfs_offset)).ok()?;
    file.read_exact(&mut ivfc).ok()?;
    if &ivfc[..4] != b"IVFC" {
        return None;
    }
    let u64_at = |at: usize| u64::from_le_bytes(ivfc[at..at + 8].try_into().unwrap());
    let master_hash = word(&ivfc, 0x08) as u64;
    let block = 1u64 << word(&ivfc, 0x4C).min(31);
    let level3 = romfs_offset + (0x60 + master_hash).next_multiple_of(block);
    let size = u64_at(0x44);
    (size > 0).then_some((level3, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_id_is_read_from_the_local_caps() {
        let mut exheader = vec![0u8; 0x400];
        exheader[0x200..0x208].copy_from_slice(&0x0004_0000_0011_2600u64.to_le_bytes());
        assert_eq!(exheader_program_id(&exheader), 0x0004_0000_0011_2600);
        assert_eq!(exheader_program_id(&[0u8; 0x10]), 0);
    }

    #[test]
    fn the_staged_dump_is_the_first_line_of_the_record() {
        let dir = std::env::temp_dir().join(format!("os3ds-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("romfs.source"), "P:\\x\\game.3ds\nmarker romfs.ds\n").unwrap();
        assert_eq!(staged_dump(&dir), Some(std::path::PathBuf::from("P:\\x\\game.3ds")));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(staged_dump(&dir), None);
    }

    #[test]
    fn regions_and_the_image_map_where_the_exheader_says() {
        let memory = Memory::new().unwrap();
        map_regions(&memory).unwrap();
        assert_eq!(memory.read32(0x1FF8_0040), 0x0400_0000);
        let image = Image {
            entry: 0x10_0000,
            text: translator3ds::image::Segment { base: 0x10_0000, bytes: vec![1, 2, 3, 4] },
            rodata: translator3ds::image::Segment { base: 0x10_1000, bytes: vec![5, 6, 7, 8] },
            data: translator3ds::image::Segment { base: 0x10_2000, bytes: vec![9, 9, 9, 9] },
        };
        map_image(&memory, &image, 0x10).unwrap();
        assert_eq!(memory.read32(0x10_0000), 0x0403_0201);
        assert_eq!(memory.read32(0x10_2000), 0x0909_0909);
    }
}
