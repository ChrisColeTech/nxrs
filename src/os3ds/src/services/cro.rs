//! CRO modules at run time (3dbrew `CRO0` and `RO Services`): a loaded module is rebased to its
//! address, its relocations applied, linked with the static module (CRS) and the other auto-link
//! modules both ways, put on the module list and fixed. Every step works on the module as it sits
//! in guest memory, in the order and with the checks of Azahar's `cro_helper.cpp` (the only
//! complete description of what the RO sysmodule does; 3dbrew documents the layout).

use std::cell::Cell;

/// what the helper needs from guest memory
pub trait Guest {
    fn read8(&self, address: u32) -> u8;
    fn read32(&self, address: u32) -> u32;
    fn write8(&self, address: u32, value: u8);
    fn write32(&self, address: u32, value: u32);
    fn read16(&self, address: u32) -> u16 {
        u16::from_le_bytes([self.read8(address), self.read8(address.wrapping_add(1))])
    }
}

pub const HEADER_SIZE: u32 = 0x138;
const HASH_SIZE: u32 = 0x80;
pub const MAGIC_CRO0: u32 = 0x304F_5243;
pub const MAGIC_FIXD: u32 = 0x4458_4946;
const PAGE: u32 = 0x1000;

/// RO's result codes (module 75): a format error carries a description of its own
pub fn format_error(description: u32) -> u32 {
    0xD901_2C00 | description
}
pub const ERROR_BUFFER_TOO_SMALL: u32 = 0xE0E1_2C1F;

/// the header's u32 fields from +0x80, by index
mod field {
    pub const MAGIC: u32 = 0;
    pub const NAME_OFFSET: u32 = 1;
    pub const NEXT: u32 = 2;
    pub const PREVIOUS: u32 = 3;
    pub const FILE_SIZE: u32 = 4;
    pub const BSS_SIZE: u32 = 5;
    pub const FIXED_SIZE: u32 = 6;
    pub const ON_UNRESOLVED: u32 = 11;
    pub const CODE_OFFSET: u32 = 12;
    pub const CODE_SIZE: u32 = 13;
    pub const DATA_OFFSET: u32 = 14;
    pub const MODULE_NAME_OFFSET: u32 = 16;
    pub const MODULE_NAME_SIZE: u32 = 17;
    pub const SEGMENT_TABLE: u32 = 18;
    pub const SEGMENT_NUM: u32 = 19;
    pub const EXPORT_NAMED: u32 = 20;
    pub const EXPORT_NAMED_NUM: u32 = 21;
    pub const EXPORT_INDEXED: u32 = 22;
    pub const EXPORT_STRINGS: u32 = 24;
    pub const EXPORT_STRINGS_SIZE: u32 = 25;
    pub const EXPORT_TREE: u32 = 26;
    pub const EXPORT_TREE_NUM: u32 = 27;
    pub const IMPORT_MODULE: u32 = 28;
    pub const IMPORT_MODULE_NUM: u32 = 29;
    pub const EXTERNAL_RELOCATION: u32 = 30;
    pub const EXTERNAL_RELOCATION_NUM: u32 = 31;
    pub const IMPORT_NAMED: u32 = 32;
    pub const IMPORT_NAMED_NUM: u32 = 33;
    pub const IMPORT_INDEXED: u32 = 34;
    pub const IMPORT_INDEXED_NUM: u32 = 35;
    pub const IMPORT_ANONYMOUS: u32 = 36;
    pub const IMPORT_ANONYMOUS_NUM: u32 = 37;
    pub const IMPORT_STRINGS: u32 = 38;
    pub const IMPORT_STRINGS_SIZE: u32 = 39;
    pub const STATIC_ANONYMOUS: u32 = 40;
    pub const STATIC_ANONYMOUS_NUM: u32 = 41;
    pub const INTERNAL_RELOCATION: u32 = 42;
    pub const INTERNAL_RELOCATION_NUM: u32 = 43;
    pub const STATIC_RELOCATION: u32 = 44;
    pub const STATIC_RELOCATION_NUM: u32 = 45;
    /// one past the last field
    pub const FIX0_BARRIER: u32 = 46;
    pub const FIX1_BARRIER: u32 = STATIC_ANONYMOUS;
    pub const FIX2_BARRIER: u32 = IMPORT_MODULE;
    pub const FIX3_BARRIER: u32 = EXPORT_NAMED;
}
use field as f;

/// the entry size of each (offset, count) pair from CODE_OFFSET on; byte strings count 1
const ENTRY_SIZE: [u32; 17] = [1, 1, 1, 12, 8, 4, 1, 8, 20, 12, 8, 8, 8, 1, 8, 12, 12];
const FIX_BARRIERS: [u32; 4] = [f::FIX0_BARRIER, f::FIX1_BARRIER, f::FIX2_BARRIER, f::FIX3_BARRIER];

const SEGMENT_CODE: u32 = 0;
const SEGMENT_DATA: u32 = 2;
const SEGMENT_BSS: u32 = 3;

/// relocation types (ARM ELF numbers)
const R_NOTHING: u8 = 0;
const R_ABS32: u8 = 2;
const R_REL32: u8 = 3;
const R_THM_CALL: u8 = 10;
const R_CALL: u8 = 28;
const R_JUMP24: u8 = 29;
const R_TARGET1: u8 = 38;
const R_PREL31: u8 = 42;

/// the most modules the list walks hold (a cycle in a corrupt list stops here)
const MAX_MODULES: usize = 4096;

type Res<T = ()> = Result<T, u32>;

/// one module at its address
pub struct Cro<'g, G: Guest> {
    pub address: u32,
    g: &'g G,
    /// relocations of a type RO does not apply either (branches, PREL31), counted for the log
    pub skipped: Cell<u32>,
}

impl<'g, G: Guest> Cro<'g, G> {
    pub fn new(g: &'g G, address: u32) -> Cro<'g, G> {
        Cro { address, g, skipped: Cell::new(0) }
    }

    fn at(&self, address: u32) -> Cro<'g, G> {
        Cro::new(self.g, address)
    }

    fn get(&self, index: u32) -> u32 {
        self.g.read32(self.address + HASH_SIZE + index * 4)
    }

    fn set(&self, index: u32, value: u32) {
        self.g.write32(self.address + HASH_SIZE + index * 4, value)
    }

    fn cstring(&self, address: u32, max: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..max {
            let byte = self.g.read8(address.wrapping_add(i));
            if byte == 0 {
                break;
            }
            out.push(byte);
        }
        out
    }

    pub fn module_name(&self) -> String {
        let name = self.cstring(self.get(f::MODULE_NAME_OFFSET), self.get(f::MODULE_NAME_SIZE));
        String::from_utf8_lossy(&name).into_owned()
    }

    pub fn file_size(&self) -> u32 {
        self.get(f::FILE_SIZE)
    }

    pub fn next(&self) -> u32 {
        self.get(f::NEXT)
    }

    pub fn previous(&self) -> u32 {
        self.get(f::PREVIOUS)
    }

    fn set_next(&self, value: u32) {
        self.set(f::NEXT, value)
    }

    fn set_previous(&self, value: u32) {
        self.set(f::PREVIOUS, value)
    }

    pub fn is_fixed(&self) -> bool {
        self.get(f::MAGIC) == MAGIC_FIXD
    }

    pub fn fixed_size(&self) -> u32 {
        self.get(f::FIXED_SIZE)
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self.get(f::MAGIC), MAGIC_CRO0 | MAGIC_FIXD)
    }

    /// (offset, size, type) of segment index
    fn segment(&self, index: u32) -> (u32, u32, u32) {
        let at = self.get(f::SEGMENT_TABLE) + index * 12;
        (self.g.read32(at), self.g.read32(at + 4), self.g.read32(at + 8))
    }

    fn set_segment_offset(&self, index: u32, offset: u32) {
        self.g.write32(self.get(f::SEGMENT_TABLE) + index * 12, offset)
    }

    /// a segment tag (index in bits 0-3, offset above) as an address in this module; 0 if invalid
    pub fn tag_address(&self, tag: u32) -> u32 {
        let (index, offset) = (tag & 0xF, tag >> 4);
        if index >= self.get(f::SEGMENT_NUM) {
            return 0;
        }
        let (start, size, _) = self.segment(index);
        if offset >= size {
            return 0;
        }
        start.wrapping_add(offset)
    }

    /// the address of the module's on-unresolved handler, what imports point at until linked
    fn unresolved(&self) -> u32 {
        self.tag_address(self.get(f::ON_UNRESOLVED))
    }

    fn apply(&self, target: u32, kind: u8, addend: u32, symbol: u32, future: u32) -> Res {
        match kind {
            R_NOTHING => {}
            R_ABS32 | R_TARGET1 => self.g.write32(target, symbol.wrapping_add(addend)),
            R_REL32 => self.g.write32(target, symbol.wrapping_add(addend).wrapping_sub(future)),
            R_THM_CALL | R_CALL | R_JUMP24 | R_PREL31 => self.skipped.set(self.skipped.get() + 1),
            _ => return Err(format_error(0x22)),
        }
        Ok(())
    }

    fn clear(&self, target: u32, kind: u8) -> Res {
        match kind {
            R_NOTHING => {}
            R_ABS32 | R_TARGET1 | R_REL32 => self.g.write32(target, 0),
            R_THM_CALL | R_CALL | R_JUMP24 | R_PREL31 => self.skipped.set(self.skipped.get() + 1),
            _ => return Err(format_error(0x22)),
        }
        Ok(())
    }

    /// a batch of 12-byte relocation entries ending at the one with is_batch_end; the first's
    /// is_batch_resolved byte says whether the batch is linked
    fn apply_batch(&self, batch: u32, symbol: u32, reset: bool) -> Res {
        if symbol == 0 && !reset {
            return Err(format_error(0x10));
        }
        let mut at = batch;
        for _ in 0..0x10_0000 {
            let target = self.tag_address(self.g.read32(at));
            if target == 0 {
                return Err(format_error(0x12));
            }
            self.apply(target, self.g.read8(at + 4), self.g.read32(at + 8), symbol, target)?;
            if self.g.read8(at + 5) != 0 {
                break;
            }
            at += 12;
        }
        self.g.write8(batch + 6, if reset { 0 } else { 1 });
        Ok(())
    }

    fn batch_resolved(&self, batch: u32) -> bool {
        self.g.read8(batch + 6) != 0
    }

    /// the address of an exported name, by the export tree (a crit-bit tree over the name's bits)
    pub fn find_export(&self, name: &[u8]) -> u32 {
        let tree_num = self.get(f::EXPORT_TREE_NUM);
        if tree_num == 0 {
            return 0;
        }
        let tree = self.get(f::EXPORT_TREE);
        let node = |i: u32| {
            let at = tree + (i & 0x7FFF) * 8;
            (self.g.read16(at), self.g.read16(at + 2), self.g.read16(at + 4), self.g.read16(at + 6))
        };
        let mut next = node(0).1;
        let mut found = None;
        for _ in 0..=tree_num {
            let (test_bit, left, right, export) = node(u32::from(next));
            if next & 0x8000 != 0 {
                found = Some(u32::from(export));
                break;
            }
            let (byte, bit) = (usize::from(test_bit >> 3), test_bit & 7);
            next = match name.get(byte) {
                Some(&c) if (c >> bit) & 1 != 0 => right,
                _ => left,
            };
        }
        let Some(found) = found else { return 0 };
        if found >= self.get(f::EXPORT_NAMED_NUM) {
            return 0;
        }
        let entry = self.get(f::EXPORT_NAMED) + found * 8;
        let text = self.cstring(self.g.read32(entry), self.get(f::EXPORT_STRINGS_SIZE));
        if text != name {
            return 0;
        }
        self.tag_address(self.g.read32(entry + 4))
    }

    fn rebase_header(&self, cro_size: u32) -> Res {
        let error = Err(format_error(0x11));
        if self.get(f::MAGIC) != MAGIC_CRO0 || self.next() != 0 || self.previous() != 0 {
            return error;
        }
        if self.get(f::FILE_SIZE) > 0x1000_0000 || self.get(f::BSS_SIZE) > 0x1000_0000 {
            return error;
        }
        if self.get(f::FIXED_SIZE) != 0 || self.get(f::CODE_OFFSET) < HEADER_SIZE {
            return error;
        }
        const ORDER: [u32; 18] = [
            f::CODE_OFFSET,
            f::MODULE_NAME_OFFSET,
            f::SEGMENT_TABLE,
            f::EXPORT_NAMED,
            f::EXPORT_TREE,
            f::EXPORT_INDEXED,
            f::EXPORT_STRINGS,
            f::IMPORT_MODULE,
            f::EXTERNAL_RELOCATION,
            f::IMPORT_NAMED,
            f::IMPORT_INDEXED,
            f::IMPORT_ANONYMOUS,
            f::IMPORT_STRINGS,
            f::STATIC_ANONYMOUS,
            f::INTERNAL_RELOCATION,
            f::STATIC_RELOCATION,
            f::DATA_OFFSET,
            f::FILE_SIZE,
        ];
        if ORDER.windows(2).any(|pair| self.get(pair[1]) < self.get(pair[0])) {
            return error;
        }
        let name = self.get(f::NAME_OFFSET);
        if name != 0 {
            self.set(f::NAME_OFFSET, name + self.address);
        }
        for index in (f::CODE_OFFSET..f::FIX0_BARRIER).step_by(2) {
            let offset = self.get(index);
            if offset != 0 {
                self.set(index, offset + self.address);
            }
        }
        let end = u64::from(self.address) + u64::from(cro_size);
        for (i, index) in (f::CODE_OFFSET..f::FIX0_BARRIER).step_by(2).enumerate() {
            let last = u64::from(self.get(index)) + u64::from(self.get(index + 1)) * u64::from(ENTRY_SIZE[i]);
            if last > end {
                return error;
            }
        }
        Ok(())
    }

    /// moves the segments to the module's address and the .data/.bss buffers the title gave;
    /// returns where .data was in the module image (its internal relocations land there)
    fn rebase_segments(&self, cro_size: u32, data: u32, data_size: u32, bss: u32, bss_size: u32) -> Res<u32> {
        let mut previous_data = 0;
        for i in 0..self.get(f::SEGMENT_NUM) {
            let (offset, size, kind) = self.segment(i);
            let moved = match kind {
                SEGMENT_DATA if size != 0 => {
                    if size > data_size {
                        return Err(ERROR_BUFFER_TOO_SMALL);
                    }
                    previous_data = offset;
                    data
                }
                SEGMENT_BSS if size != 0 => {
                    if size > bss_size {
                        return Err(ERROR_BUFFER_TOO_SMALL);
                    }
                    bss
                }
                SEGMENT_DATA | SEGMENT_BSS => offset,
                _ if offset != 0 => {
                    let moved = offset.wrapping_add(self.address);
                    if u64::from(moved) > u64::from(self.address) + u64::from(cro_size) {
                        return Err(format_error(0x19));
                    }
                    moved
                }
                _ => offset,
            };
            self.set_segment_offset(i, moved);
        }
        Ok(previous_data.wrapping_add(self.address))
    }

    /// adds the module address to the nonzero words at `words` of each entry of a table, checking
    /// each against its range (start, end inclusive or not)
    fn rebase_table(&self, table: u32, num: u32, size: u32, words: &[(u32, u32, u32, bool)], error: u32) -> Res {
        let (table, num) = (self.get(table), self.get(num));
        for i in 0..num {
            let entry = table + i * size;
            for &(word, start, end, inclusive) in words {
                let value = self.g.read32(entry + word);
                if value == 0 {
                    continue;
                }
                let moved = value.wrapping_add(self.address);
                let past = if inclusive { moved > end } else { moved >= end };
                if moved < start || past {
                    return Err(format_error(error));
                }
                self.g.write32(entry + word, moved);
            }
        }
        Ok(())
    }

    /// (start, end) of a table from its offset and count fields
    fn span(&self, table: u32, num: u32, size: u32) -> (u32, u32) {
        let start = self.get(table);
        (start, start.wrapping_add(self.get(num) * size))
    }

    fn unrebase_table(&self, table: u32, num: u32, size: u32, words: &[u32]) {
        let (table, num) = (self.get(table), self.get(num));
        for i in 0..num {
            for &word in words {
                let at = table + i * size + word;
                let value = self.g.read32(at);
                if value != 0 {
                    self.g.write32(at, value.wrapping_sub(self.address));
                }
            }
        }
    }

    fn verify_export_tree(&self) -> Res {
        let (tree, num) = (self.get(f::EXPORT_TREE), self.get(f::EXPORT_TREE_NUM));
        for i in 0..num {
            let left = u32::from(self.g.read16(tree + i * 8 + 2) & 0x7FFF);
            let right = u32::from(self.g.read16(tree + i * 8 + 4) & 0x7FFF);
            if left >= num || right >= num {
                return Err(format_error(0x11));
            }
        }
        Ok(())
    }

    fn verify_string_table(&self, address: u32, size: u32) -> Res {
        if size != 0 && self.g.read8(address + size - 1) != 0 {
            return Err(format_error(0x0B));
        }
        Ok(())
    }

    /// every external relocation pointed at the on-unresolved handler, every batch unresolved
    fn reset_external_relocations(&self) -> Res {
        let unresolved = self.unresolved();
        let num = self.get(f::EXTERNAL_RELOCATION_NUM);
        let table = self.get(f::EXTERNAL_RELOCATION);
        if num == 0 {
            return Ok(());
        }
        if self.g.read8(table + (num - 1) * 12 + 5) == 0 {
            return Err(format_error(0x12));
        }
        let mut begin = true;
        for i in 0..num {
            let entry = table + i * 12;
            let target = self.tag_address(self.g.read32(entry));
            if target == 0 {
                return Err(format_error(0x12));
            }
            self.apply(target, self.g.read8(entry + 4), self.g.read32(entry + 8), unresolved, target)?;
            if begin {
                self.g.write8(entry + 6, 0);
            }
            begin = self.g.read8(entry + 5) != 0;
        }
        Ok(())
    }

    fn clear_external_relocations(&self) -> Res {
        let (table, num) = (self.get(f::EXTERNAL_RELOCATION), self.get(f::EXTERNAL_RELOCATION_NUM));
        let mut begin = true;
        for i in 0..num {
            let entry = table + i * 12;
            let target = self.tag_address(self.g.read32(entry));
            if target == 0 {
                return Err(format_error(0x12));
            }
            self.clear(target, self.g.read8(entry + 4))?;
            if begin {
                self.g.write8(entry + 6, 0);
            }
            begin = self.g.read8(entry + 5) != 0;
        }
        Ok(())
    }

    /// the module's static anonymous symbols relocate the CRS (its batches sit in this module)
    fn apply_static_anonymous_to_crs(&self, crs: &Cro<'g, G>) -> Res {
        let (start, end) = self.span(f::STATIC_RELOCATION, f::STATIC_RELOCATION_NUM, 12);
        let table = self.get(f::STATIC_ANONYMOUS);
        for i in 0..self.get(f::STATIC_ANONYMOUS_NUM) {
            let entry = table + i * 8;
            let batch = self.g.read32(entry + 4).wrapping_add(self.address);
            if batch < start || batch > end {
                return Err(format_error(0x16));
            }
            crs.apply_batch(batch, self.tag_address(self.g.read32(entry)), false)?;
        }
        Ok(())
    }

    fn apply_internal_relocations(&self, old_data: u32) -> Res {
        let (table, num) = (self.get(f::INTERNAL_RELOCATION), self.get(f::INTERNAL_RELOCATION_NUM));
        let segments = self.get(f::SEGMENT_NUM);
        for i in 0..num {
            let entry = table + i * 12;
            let tag = self.g.read32(entry);
            let future = self.tag_address(tag);
            if future == 0 {
                return Err(format_error(0x15));
            }
            // a target in .data is relocated in the image; the title copies .data to its buffer
            let target = if self.segment(tag & 0xF).2 == SEGMENT_DATA {
                old_data.wrapping_add(tag >> 4)
            } else {
                future
            };
            let symbol_segment = u32::from(self.g.read8(entry + 5));
            if symbol_segment >= segments {
                return Err(format_error(0x15));
            }
            let symbol = self.segment(symbol_segment).0;
            self.apply(target, self.g.read8(entry + 4), self.g.read32(entry + 8), symbol, future)?;
        }
        Ok(())
    }

    fn clear_internal_relocations(&self) -> Res {
        let (table, num) = (self.get(f::INTERNAL_RELOCATION), self.get(f::INTERNAL_RELOCATION_NUM));
        for i in 0..num {
            let entry = table + i * 12;
            let target = self.tag_address(self.g.read32(entry));
            if target == 0 {
                return Err(format_error(0x15));
            }
            self.clear(target, self.g.read8(entry + 4))?;
        }
        Ok(())
    }

    /// walks the auto-link list from the CRS (the CRS first) while `each` says go on
    fn for_each_auto_link(&self, crs: u32, mut each: impl FnMut(&Cro<'g, G>) -> Res<bool>) -> Res {
        let mut current = crs;
        for _ in 0..MAX_MODULES {
            if current == 0 {
                break;
            }
            let module = self.at(current);
            let go_on = each(&module);
            self.skipped.set(self.skipped.get() + module.skipped.get());
            if !go_on? {
                break;
            }
            current = module.next();
        }
        Ok(())
    }

    /// (name address, batch) of import named entry i
    fn import_named(&self, i: u32) -> (u32, u32) {
        let entry = self.get(f::IMPORT_NAMED) + i * 8;
        (self.g.read32(entry), self.g.read32(entry + 4))
    }

    fn import_name(&self, address: u32) -> Vec<u8> {
        self.cstring(address, self.get(f::IMPORT_STRINGS_SIZE))
    }

    /// the imports still pointing at the on-unresolved handler: named ones by name, module
    /// imports as `<module>#<indexed|anonymous><j>` (3DS-MOON3: which import a null call missed)
    pub fn unresolved_imports(&self) -> Vec<String> {
        let mut out = Vec::new();
        for i in 0..self.get(f::IMPORT_NAMED_NUM) {
            let (name, batch) = self.import_named(i);
            if !self.batch_resolved(batch) {
                out.push(String::from_utf8_lossy(&self.import_name(name)).into_owned());
            }
        }
        for i in 0..self.get(f::IMPORT_MODULE_NUM) {
            let (want, indexed, indexed_num, anonymous, anonymous_num) = self.import_module(i);
            let want = String::from_utf8_lossy(&want).into_owned();
            for (kind, table, num) in [("indexed", indexed, indexed_num), ("anonymous", anonymous, anonymous_num)] {
                for j in 0..num {
                    if !self.batch_resolved(self.g.read32(table + j * 8 + 4)) {
                        out.push(format!("{want}#{kind}{j}"));
                    }
                }
            }
        }
        out
    }

    /// (name, indexed table, indexed num, anonymous table, anonymous num) of import module i
    fn import_module(&self, i: u32) -> (Vec<u8>, u32, u32, u32, u32) {
        let entry = self.get(f::IMPORT_MODULE) + i * 20;
        let word = |k: u32| self.g.read32(entry + k * 4);
        (self.import_name(word(0)), word(1), word(2), word(3), word(4))
    }

    fn apply_import_named(&self, crs: u32) -> Res {
        for i in 0..self.get(f::IMPORT_NAMED_NUM) {
            let (name, batch) = self.import_named(i);
            if self.batch_resolved(batch) {
                continue;
            }
            let name = self.import_name(name);
            self.for_each_auto_link(crs, |source| {
                let symbol = source.find_export(&name);
                if symbol == 0 {
                    return Ok(true);
                }
                self.apply_batch(batch, symbol, false)?;
                Ok(false)
            })?;
        }
        Ok(())
    }

    /// relocates this module's imports of `source`'s indexed and anonymous symbols
    fn import_from(&self, source: &Cro<'g, G>, indexed: (u32, u32), anonymous: (u32, u32), target: &Cro<'g, G>) -> Res {
        for j in 0..indexed.1 {
            let entry = indexed.0 + j * 8;
            let index = self.g.read32(entry);
            let tag = self.g.read32(source.get(f::EXPORT_INDEXED) + index * 4);
            target.apply_batch(self.g.read32(entry + 4), source.tag_address(tag), false)?;
        }
        for j in 0..anonymous.1 {
            let entry = anonymous.0 + j * 8;
            let symbol = source.tag_address(self.g.read32(entry));
            target.apply_batch(self.g.read32(entry + 4), symbol, false)?;
        }
        Ok(())
    }

    fn apply_module_import(&self, crs: u32) -> Res {
        for i in 0..self.get(f::IMPORT_MODULE_NUM) {
            let (want, indexed, indexed_num, anonymous, anonymous_num) = self.import_module(i);
            self.for_each_auto_link(crs, |source| {
                if source.module_name().as_bytes() != want.as_slice() {
                    return Ok(true);
                }
                self.import_from(source, (indexed, indexed_num), (anonymous, anonymous_num), self)?;
                Ok(false)
            })?;
        }
        Ok(())
    }

    fn reset_imports(&self, table: u32, num: u32, size: u32, batch_word: u32) -> Res {
        let unresolved = self.unresolved();
        let (table, num) = (self.get(table), self.get(num));
        for i in 0..num {
            let batch = self.g.read32(table + i * size + batch_word);
            self.apply_batch(batch, unresolved, true)?;
        }
        Ok(())
    }

    fn apply_export_named(&self, target: &Cro<'g, G>) -> Res {
        for i in 0..target.get(f::IMPORT_NAMED_NUM) {
            let (name, batch) = target.import_named(i);
            if target.batch_resolved(batch) {
                continue;
            }
            let symbol = self.find_export(&target.import_name(name));
            if symbol != 0 {
                target.apply_batch(batch, symbol, false)?;
            }
        }
        Ok(())
    }

    fn reset_export_named(&self, target: &Cro<'g, G>) -> Res {
        let unresolved = target.unresolved();
        for i in 0..target.get(f::IMPORT_NAMED_NUM) {
            let (name, batch) = target.import_named(i);
            if !target.batch_resolved(batch) {
                continue;
            }
            if self.find_export(&target.import_name(name)) != 0 {
                target.apply_batch(batch, unresolved, true)?;
            }
        }
        Ok(())
    }

    fn apply_module_export(&self, target: &Cro<'g, G>) -> Res {
        let name = self.module_name();
        for i in 0..target.get(f::IMPORT_MODULE_NUM) {
            let (want, indexed, indexed_num, anonymous, anonymous_num) = target.import_module(i);
            if want.as_slice() != name.as_bytes() {
                continue;
            }
            target.import_from(self, (indexed, indexed_num), (anonymous, anonymous_num), target)?;
        }
        Ok(())
    }

    fn reset_module_export(&self, target: &Cro<'g, G>) -> Res {
        let unresolved = target.unresolved();
        let name = self.module_name();
        for i in 0..target.get(f::IMPORT_MODULE_NUM) {
            let (want, indexed, indexed_num, anonymous, anonymous_num) = target.import_module(i);
            if want.as_slice() != name.as_bytes() {
                continue;
            }
            for j in 0..indexed_num {
                target.apply_batch(self.g.read32(indexed + j * 8 + 4), unresolved, true)?;
            }
            for j in 0..anonymous_num {
                target.apply_batch(self.g.read32(anonymous + j * 8 + 4), unresolved, true)?;
            }
        }
        Ok(())
    }

    /// `__aeabi_atexit` imports go to the CRS's `nnroAeabiAtexit_`
    fn apply_exit_relocations(&self, crs: u32) -> Res {
        for i in 0..self.get(f::IMPORT_NAMED_NUM) {
            let (name, batch) = self.import_named(i);
            if self.import_name(name) != b"__aeabi_atexit" {
                continue;
            }
            self.for_each_auto_link(crs, |source| {
                let symbol = source.find_export(b"nnroAeabiAtexit_");
                if symbol == 0 {
                    return Ok(true);
                }
                self.apply_batch(batch, symbol, false)?;
                Ok(false)
            })?;
        }
        Ok(())
    }

    /// LoadCRO's / Initialize's rebase (Azahar `CROHelper::Rebase`)
    #[allow(clippy::too_many_arguments)]
    pub fn rebase(&self, crs: u32, cro_size: u32, data: u32, data_size: u32, bss: u32, bss_size: u32, is_crs: bool) -> Res {
        self.rebase_header(cro_size)?;
        self.verify_string_table(self.get(f::MODULE_NAME_OFFSET), self.get(f::MODULE_NAME_SIZE))?;
        let old_data = if is_crs { 0 } else { self.rebase_segments(cro_size, data, data_size, bss, bss_size)? };
        let (strings, strings_end) = (self.get(f::EXPORT_STRINGS), self.get(f::EXPORT_STRINGS) + self.get(f::EXPORT_STRINGS_SIZE));
        self.rebase_table(f::EXPORT_NAMED, f::EXPORT_NAMED_NUM, 8, &[(0, strings, strings_end, false)], 0x11)?;
        self.verify_export_tree()?;
        self.verify_string_table(self.get(f::EXPORT_STRINGS), self.get(f::EXPORT_STRINGS_SIZE))?;
        let (istr, istr_end) = (self.get(f::IMPORT_STRINGS), self.get(f::IMPORT_STRINGS) + self.get(f::IMPORT_STRINGS_SIZE));
        let (ind, ind_end) = self.span(f::IMPORT_INDEXED, f::IMPORT_INDEXED_NUM, 8);
        let (anon, anon_end) = self.span(f::IMPORT_ANONYMOUS, f::IMPORT_ANONYMOUS_NUM, 8);
        self.rebase_table(
            f::IMPORT_MODULE,
            f::IMPORT_MODULE_NUM,
            20,
            &[(0, istr, istr_end, false), (4, ind, ind_end, true), (12, anon, anon_end, true)],
            0x18,
        )?;
        self.reset_external_relocations()?;
        let (ext, ext_end) = self.span(f::EXTERNAL_RELOCATION, f::EXTERNAL_RELOCATION_NUM, 12);
        self.rebase_table(f::IMPORT_NAMED, f::IMPORT_NAMED_NUM, 8, &[(0, istr, istr_end, false), (4, ext, ext_end, true)], 0x1B)?;
        self.rebase_table(f::IMPORT_INDEXED, f::IMPORT_INDEXED_NUM, 8, &[(4, ext, ext_end, true)], 0x14)?;
        self.rebase_table(f::IMPORT_ANONYMOUS, f::IMPORT_ANONYMOUS_NUM, 8, &[(4, ext, ext_end, true)], 0x17)?;
        self.verify_string_table(istr, self.get(f::IMPORT_STRINGS_SIZE))?;
        if !is_crs {
            self.apply_static_anonymous_to_crs(&self.at(crs))?;
        }
        self.apply_internal_relocations(old_data)?;
        if !is_crs {
            self.apply_exit_relocations(crs)?;
        }
        Ok(())
    }

    /// UnloadCRO's / Shutdown's undo of `rebase`
    pub fn unrebase(&self, is_crs: bool) {
        self.unrebase_table(f::IMPORT_ANONYMOUS, f::IMPORT_ANONYMOUS_NUM, 8, &[4]);
        self.unrebase_table(f::IMPORT_INDEXED, f::IMPORT_INDEXED_NUM, 8, &[4]);
        self.unrebase_table(f::IMPORT_NAMED, f::IMPORT_NAMED_NUM, 8, &[0, 4]);
        self.unrebase_table(f::IMPORT_MODULE, f::IMPORT_MODULE_NUM, 20, &[0, 4, 12]);
        self.unrebase_table(f::EXPORT_NAMED, f::EXPORT_NAMED_NUM, 8, &[0]);
        if !is_crs {
            for i in 0..self.get(f::SEGMENT_NUM) {
                let (offset, _, kind) = self.segment(i);
                let back = if kind == SEGMENT_BSS {
                    0
                } else if offset != 0 {
                    offset.wrapping_sub(self.address)
                } else {
                    0
                };
                self.set_segment_offset(i, back);
            }
        }
        self.set_next(0);
        self.set_previous(0);
        self.set(f::FIXED_SIZE, 0);
        let name = self.get(f::NAME_OFFSET);
        if name != 0 {
            self.set(f::NAME_OFFSET, name.wrapping_sub(self.address));
        }
        for index in (f::CODE_OFFSET..f::FIX0_BARRIER).step_by(2) {
            let offset = self.get(index);
            if offset != 0 {
                self.set(index, offset.wrapping_sub(self.address));
            }
        }
    }

    /// imports from and exports to the auto-link modules (Azahar `CROHelper::Link`); the
    /// LoadCRO_New fix links imports against .data still in the image
    pub fn link(&self, crs: u32, on_load_fix: bool) -> Res {
        let swapped = on_load_fix && self.get(f::SEGMENT_NUM) >= 2;
        let mut data = 0;
        if swapped {
            data = self.segment(2).0;
            self.set_segment_offset(2, self.get(f::DATA_OFFSET));
        }
        let imports = self.apply_import_named(crs).and_then(|()| self.apply_module_import(crs));
        if swapped {
            self.set_segment_offset(2, data);
        }
        imports?;
        self.for_each_auto_link(crs, |target| {
            self.apply_export_named(target)?;
            self.apply_module_export(target)?;
            Ok(true)
        })
    }

    pub fn unlink(&self, crs: u32) -> Res {
        self.reset_imports(f::IMPORT_NAMED, f::IMPORT_NAMED_NUM, 8, 4)?;
        self.reset_imports(f::IMPORT_INDEXED, f::IMPORT_INDEXED_NUM, 8, 4)?;
        self.reset_imports(f::IMPORT_ANONYMOUS, f::IMPORT_ANONYMOUS_NUM, 8, 4)?;
        self.for_each_auto_link(crs, |target| {
            self.reset_export_named(target)?;
            self.reset_module_export(target)?;
            Ok(true)
        })
    }

    pub fn clear_relocations(&self) -> Res {
        self.clear_external_relocations()?;
        self.clear_internal_relocations()
    }

    pub fn init_crs(&self) {
        self.set_next(0);
        self.set_previous(0);
    }

    /// appends the module to the CRS's auto-link list (next) or its other list (previous); each
    /// list's head keeps the tail in its previous field
    pub fn register(&self, crs: u32, auto_link: bool) {
        let crs = self.at(crs);
        let head = self.at(if auto_link { crs.next() } else { crs.previous() });
        if head.address != 0 {
            let tail = self.at(head.previous());
            self.set_previous(tail.address);
            tail.set_next(self.address);
            head.set_previous(self.address);
        } else {
            self.set_previous(self.address);
            if auto_link {
                crs.set_next(self.address);
            } else {
                crs.set_previous(self.address);
            }
        }
        self.set_next(0);
    }

    pub fn unregister(&self, crs: u32) {
        let crs = self.at(crs);
        let (next_head, previous_head) = (crs.next(), crs.previous());
        let (next, previous) = (self.next(), self.previous());
        if self.address == next_head || self.address == previous_head {
            if next != 0 {
                self.at(next).set_previous(previous);
            }
            if self.address == previous_head {
                crs.set_previous(next);
            } else {
                crs.set_next(next);
            }
        } else if next != 0 {
            self.at(previous).set_next(next);
            self.at(next).set_previous(previous);
        } else {
            self.at(previous).set_next(0);
            if next_head != 0 && self.at(next_head).previous() == self.address {
                self.at(next_head).set_previous(previous);
            } else if previous_head != 0 && self.at(previous_head).previous() == self.address {
                self.at(previous_head).set_previous(previous);
            }
        }
        self.set_next(0);
        self.set_previous(0);
    }

    fn fix_end(&self, level: u32) -> u32 {
        let mut end = self.address + HEADER_SIZE;
        end = end.max(self.get(f::CODE_OFFSET) + self.get(f::CODE_SIZE));
        let mut size = 2;
        let mut index = f::MODULE_NAME_OFFSET;
        loop {
            end = end.max(self.get(index) + self.get(index + 1) * ENTRY_SIZE[size]);
            size += 1;
            index += 2;
            if index == FIX_BARRIERS[level as usize] {
                return end;
            }
        }
    }

    /// crops the tables past the fix level's barrier (no later linking needs them) and returns
    /// the page-aligned size the module keeps
    pub fn fix(&self, level: u32) -> u32 {
        let level = level.min(3);
        let end = self.fix_end(level);
        if level != 0 {
            self.set(f::MAGIC, MAGIC_FIXD);
            for index in (FIX_BARRIERS[level as usize]..f::FIX0_BARRIER).step_by(2) {
                self.set(index, end);
                self.set(index + 1, 0);
            }
        }
        let fixed = ((end + PAGE - 1) & !(PAGE - 1)) - self.address;
        self.set(f::FIXED_SIZE, fixed);
        fixed
    }

    /// the code segment's (address, size), (0, 0) without one
    pub fn code(&self) -> (u32, u32) {
        (0..self.get(f::SEGMENT_NUM))
            .map(|i| self.segment(i))
            .find(|&(_, size, kind)| kind == SEGMENT_CODE && size != 0)
            .map(|(offset, size, _)| (offset, size))
            .unwrap_or((0, 0))
    }
}

#[cfg(test)]
#[path = "cro_tests.rs"]
mod tests;
