//! The boot setup a 3DS title needs before its first instruction, shared by the built game
//! (`front3ds`) and the developer harness (`boot3ds_os`): the exe's segments mapped at the
//! exheader's addresses, the fixed regions (heap, LINEAR, stack, VRAM, MMIO, DSP, the config
//! pages), the config page words the SDK reads, and the dump's RomFS image range.

use crate::hle::{FileImage, ImageReader};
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

/// the memory split a title's Old 3DS system mode asks for: (APPMEMTYPE, APPMEMALLOC,
/// SYSMEMALLOC); BASEMEMALLOC is 0x01400000 in every mode and the three add up to 128 MiB.
/// The mode is the high nibble of ARM11 local caps flag0 (exheader 0x20E; 3dbrew `NCCH/Extended
/// Header`): 0 Prod 64 MiB, 2 Dev1 96 MiB, 3 Dev2 80 MiB, 4 Dev3 72 MiB, 5 Dev4 32 MiB (3dbrew
/// `Memory layout`, `Configuration Memory` APPMEMTYPE). Pokémon Sun/Moon ask for Dev2.
pub fn memory_mode(exheader: &[u8]) -> (u32, u32, u32) {
    match exheader.get(0x20E).map_or(0, |flags| flags >> 4) {
        2 => (2, 0x0600_0000, 0x00C0_0000),
        3 => (3, 0x0500_0000, 0x01C0_0000),
        4 => (4, 0x0480_0000, 0x0240_0000),
        5 => (5, 0x0200_0000, 0x04C0_0000),
        _ => (0, 0x0400_0000, 0x02C0_0000),
    }
}

/// the kernel version an exheader's ARM11 kernel capabilities declare (the descriptor with
/// prefix 0b1111110 at 0x370..0x3F0: major in bits 15:8, minor in 7:0; 3dbrew `NCCH/Extended
/// Header`), 0 if none
pub fn kernel_version(exheader: &[u8]) -> u32 {
    (0..28)
        .filter_map(|i| exheader.get(0x370 + 4 * i..0x374 + 4 * i))
        .map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default()))
        .find(|d| d & 0xFE00_0000 == 0xFC00_0000)
        .map_or(0, |d| d & 0xFFFF)
}

/// where a title's LINEAR window lives: titles built for kernel 2.44 (system 8.0) or later see
/// FCRAM at 0x30000000 and their SDK converts only that window to physical addresses; older
/// ones at 0x14000000 (Azahar `Process::GetLinearHeapAreaAddress`). Pokémon Moon declares 2.50
/// and writes its 0x14000000 virtual addresses into the GPU's registers unconverted (3DS-MOON3).
pub fn linear_base(exheader: &[u8]) -> u32 {
    if kernel_version(exheader) >= 0x22C {
        runtime3ds::mem::LINEAR_NEW
    } else {
        runtime3ds::mem::LINEAR_OLD
    }
}

/// the fixed regions of an application's address space and the config page words the SDK
/// reads at start (3dbrew `Memory layout`, `Configuration Memory`), for the exheader's memory mode
/// and kernel version
pub fn map_regions(memory: &Memory, exheader: &[u8]) -> Result<(), String> {
    let (app_type, app_alloc, sys_alloc) = memory_mode(exheader);
    let linear = linear_base(exheader);
    memory.set_linear_base(linear);
    for (base, size, perm, state, kind) in [
        (0x0800_0000, app_alloc, Perm::Rw, State::Private, Kind::Heap),
        (linear, runtime3ds::mem::LINEAR_SIZE, Perm::Rw, State::Continuous, Kind::Linear),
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
    poke(0x1FF8_0030, app_type);
    poke(0x1FF8_0040, app_alloc);
    poke(0x1FF8_0044, sys_alloc);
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

/// the RomFS IVFC level-3 image of a plaintext dump: (offset in the dump, size). A cart's exe is
/// partition 0; a bare NCCH/CXI sits at 0. An encrypted dump (or a CIA) has no plaintext IVFC
/// here: its reader decrypts, and `romfs_range_at` takes the NCCH offset from it.
pub fn romfs_image_range(dump: &Path) -> Option<(u64, u64)> {
    let file = FileImage(dump.to_path_buf());
    let mut head = [0u8; 0x200];
    if !file.read_at(0, &mut head) {
        return None;
    }
    let ncch = if &head[0x100..0x104] == b"NCSD" {
        u32::from_le_bytes(head[0x120..0x124].try_into().unwrap()) as u64 * 0x200
    } else if &head[0x100..0x104] == b"NCCH" {
        0
    } else {
        return None;
    };
    romfs_range_at(&file, ncch)
}

/// the RomFS IVFC level-3 image of the NCCH at `ncch` in what `reader` reads (plaintext): its
/// (offset, size). Mirrors 3dbrew `RomFS` (header 0x5C, level-3 logical offset/size at
/// 0x3C/0x44, block log2 at 0x4C) and translator3ds's `read_romfs`.
pub fn romfs_range_at(reader: &dyn ImageReader, ncch: u64) -> Option<(u64, u64)> {
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let mut ncch_header = [0u8; 0x200];
    if !reader.read_at(ncch, &mut ncch_header) || &ncch_header[0x100..0x104] != b"NCCH" {
        return None;
    }
    let romfs_offset = ncch + word(&ncch_header, 0x1B0) as u64 * 0x200;
    let mut ivfc = [0u8; 0x5C];
    if !reader.read_at(romfs_offset, &mut ivfc) || &ivfc[..4] != b"IVFC" {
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
    fn the_memory_mode_comes_from_the_exheader() {
        // Pokémon Moon's local caps flag0 is 0x34: Old 3DS mode 3 (Dev2), 80 MiB
        let mut exheader = vec![0u8; 0x400];
        exheader[0x20E] = 0x34;
        assert_eq!(memory_mode(&exheader), (3, 0x0500_0000, 0x01C0_0000));
        let memory = Memory::new().unwrap();
        map_regions(&memory, &exheader).unwrap();
        assert_eq!(memory.read32(0x1FF8_0030), 3, "APPMEMTYPE");
        assert_eq!(memory.read32(0x1FF8_0040), 0x0500_0000, "APPMEMALLOC");
        assert_eq!(memory.read32(0x1FF8_0044) + memory.read32(0x1FF8_0048) + 0x0500_0000, 0x0800_0000);
        assert_eq!((memory.query(0x0C80_0000).base, memory.query(0x0C80_0000).size), (0x0800_0000, 0x0500_0000));
        assert_eq!(memory.query(0x0D00_0000).state, State::Free, "the heap spans APPMEMALLOC");
        for (flag0, alloc) in [(0x00, 0x0400_0000), (0x20, 0x0600_0000), (0x40, 0x0480_0000), (0x50, 0x0200_0000)] {
            exheader[0x20E] = flag0 | 0x3;
            let (_, app, sys) = memory_mode(&exheader);
            assert_eq!((app, app + sys + 0x0140_0000), (alloc, 0x0800_0000), "flag0 {flag0:#x}");
        }
    }

    #[test]
    fn the_linear_window_follows_the_kernel_version() {
        // Pokémon Moon: kernel 2.50 among its other descriptors; Sonic Generations: 2.30
        let mut exheader = vec![0xFFu8; 0x400];
        for (i, d) in [0xF0FA_9F4Eu32, 0xFF81_FF50, 0xFE00_0200, 0xFC00_0232].iter().enumerate() {
            exheader[0x370 + 4 * i..0x374 + 4 * i].copy_from_slice(&d.to_le_bytes());
        }
        assert_eq!(kernel_version(&exheader), 0x232);
        assert_eq!(linear_base(&exheader), 0x3000_0000);
        let memory = Memory::new().unwrap();
        map_regions(&memory, &exheader).unwrap();
        assert_eq!(memory.linear_base(), 0x3000_0000);
        assert_eq!(memory.query(0x3020_D780).state, State::Continuous, "LINEAR at 0x30000000");
        assert_eq!(memory.query(0x1420_D780).state, State::Free, "nothing at the old window");
        assert_eq!(memory.fcram_to_virt(0x2020_D780), Some(0x3020_D780));
        // the GPU reads the title's texture bytes at the physical address its SDK computed
        memory.write_bytes(0x3020_D780, &[1, 2, 3, 4]);
        let mut texels = [0u8; 4];
        gpu3ds::Guest::read(&crate::services::gsp::Phys(&memory), 0x2020_D780, &mut texels);
        assert_eq!(texels, [1, 2, 3, 4]);
        assert_eq!(crate::services::gsp::virt_to_phys(0x3020_D780), 0x2020_D780);

        exheader[0x37C..0x380].copy_from_slice(&0xFC00_021Eu32.to_le_bytes());
        assert_eq!(linear_base(&exheader), 0x1400_0000);
        let memory = Memory::new().unwrap();
        map_regions(&memory, &exheader).unwrap();
        assert_eq!(memory.query(0x1400_0000).state, State::Continuous);
        assert_eq!(memory.fcram_to_virt(0x20EE_5E80), Some(0x14EE_5E80));
        assert_eq!(linear_base(&[0u8; 0x400]), 0x1400_0000, "no descriptor: the old window");
    }

    /// an NCCH at 0x4000 of a reader: RomFS at media unit 2 of it, IVFC with a 0x20 master hash
    /// and 4 KiB blocks, level 3 of 0x1234 bytes
    struct Plain(Vec<u8>);
    impl ImageReader for Plain {
        fn read_at(&self, offset: u64, out: &mut [u8]) -> bool {
            let start = offset as usize;
            match self.0.get(start..start + out.len()) {
                Some(bytes) => {
                    out.copy_from_slice(bytes);
                    true
                }
                None => false,
            }
        }
    }

    #[test]
    fn the_romfs_range_reads_through_a_reader_at_the_ncch() {
        let mut bytes = vec![0u8; 0x8000];
        let ncch = 0x4000usize;
        bytes[ncch + 0x100..ncch + 0x104].copy_from_slice(b"NCCH");
        bytes[ncch + 0x1B0..ncch + 0x1B4].copy_from_slice(&2u32.to_le_bytes());
        let romfs = ncch + 0x400;
        bytes[romfs..romfs + 4].copy_from_slice(b"IVFC");
        bytes[romfs + 0x08..romfs + 0x0C].copy_from_slice(&0x20u32.to_le_bytes());
        bytes[romfs + 0x44..romfs + 0x4C].copy_from_slice(&0x1234u64.to_le_bytes());
        bytes[romfs + 0x4C..romfs + 0x50].copy_from_slice(&12u32.to_le_bytes());
        let reader = Plain(bytes);
        assert_eq!(romfs_range_at(&reader, ncch as u64), Some((romfs as u64 + 0x1000, 0x1234)));
        assert_eq!(romfs_range_at(&reader, 0), None, "no NCCH at 0");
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
        map_regions(&memory, &[0u8; 0x400]).unwrap();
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
