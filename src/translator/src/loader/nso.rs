//! NSO loader: decompress segments, build the memory image, parse MOD0/dynamic info.

use std::collections::HashMap;

pub const DT_NULL: u64 = 0;
pub const DT_NEEDED: u64 = 1;
pub const DT_PLTRELSZ: u64 = 2;
pub const DT_HASH: u64 = 4;
pub const DT_STRTAB: u64 = 5;
pub const DT_SYMTAB: u64 = 6;
pub const DT_RELA: u64 = 7;
pub const DT_RELASZ: u64 = 8;
pub const DT_JMPREL: u64 = 23;
pub const DT_RELRSZ: u64 = 0x23;
pub const DT_RELR: u64 = 0x24;
pub const DT_GNU_HASH: u64 = 0x6FFF_FEF5;
pub const R_AARCH64_ABS64: u32 = 257;
pub const R_AARCH64_GLOB_DAT: u32 = 1025;
pub const R_AARCH64_JUMP_SLOT: u32 = 1026;
pub const R_AARCH64_RELATIVE: u32 = 1027;

#[derive(Debug, thiserror::Error)]
pub enum NsoError {
    #[error("not an NSO (no NSO0 magic)")]
    Magic,
    #[error("segment {0}: {1}")]
    Segment(usize, String),
    #[error("no MOD0 header")]
    Mod0,
    #[error("out of bounds read at {0:#x}")]
    Bounds(usize),
    #[error("{0}")]
    Elf32(String),
}

/// A dynamic symbol.
#[derive(Debug, Clone)]
pub struct Sym {
    pub name: String,
    pub info: u8,
    pub shndx: u16,
    pub value: u64,
    pub size: u64,
}

/// A relocation: offset, type, symbol index, addend.
#[derive(Debug, Clone, Copy)]
pub struct Reloc {
    pub off: u64,
    pub typ: u32,
    pub sym: u32,
    pub addend: i64,
}

#[derive(Debug, Clone)]
pub struct Nso {
    /// Hex of the build id with trailing zero bytes stripped (Python `.rstrip(b'\0').hex()`).
    pub build_id: String,
    pub bss_size: u32,
    pub text: (usize, usize),
    pub rodata: (usize, usize),
    pub data: (usize, usize),
    pub size: usize,
    pub image: Vec<u8>,
    pub dynamic: usize,
    pub bss_start: usize,
    pub bss_end: usize,
    pub eh_start: usize,
    pub eh_end: usize,
    pub module_obj: usize,
    pub dyn_: HashMap<u64, u64>,
    pub strtab: u64,
    pub needed: Vec<String>,
    pub syms: Vec<Sym>,
    pub relocs: Vec<Reloc>,
    /// A 32-bit (AArch32) module's Elf32 dynamic information (A32-W1); `syms`, `relocs` and `dyn_` then hold
    /// the same in their 64-bit shapes (relocation types `R_ARM_*`, the addend the word in place). None for Elf64.
    pub dyn32: Option<super::elf32::Dynamic32>,
}

fn rd32(b: &[u8], o: usize) -> Result<u32, NsoError> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or(NsoError::Bounds(o))
}

/// One compressed segment: a ZBIC frame (Switch 2) or an LZ4 block.
pub fn unpack_segment(data: &[u8], size: usize) -> Result<Vec<u8>, String> {
    if super::zbic::is_zbic(data) {
        super::zbic::decompress(data, size)
    } else {
        lz4_flex::block::decompress(data, size).map_err(|e| format!("LZ4: {e}"))
    }
}

/// An NSO as the runtime's loader reads it. The runtime unpacks LZ4 segments only, so an NSO with ZBIC segments
/// (Ocarina of Time's `main`: flags 0xff) is stored with its three segments unpacked: the same header (build id,
/// memory layout, hashes), the compression flags cleared, file offsets and sizes of the stored bytes. Any other file
/// comes back unchanged.
pub fn for_runtime(d: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    use std::borrow::Cow;
    if d.len() < 0x100 || &d[..4] != b"NSO0" {
        return Ok(Cow::Borrowed(d));
    }
    let r = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let flags = r(0xC);
    let segs: Vec<(usize, usize, usize)> = (0..3)
        .map(|i| {
            (
                r(0x10 + i * 0x10) as usize,
                r(0x18 + i * 0x10) as usize,
                r(0x60 + i * 4) as usize,
            )
        })
        .collect();
    let packed = |i: usize| flags >> i & 1 != 0;
    let zbic = flags & super::zbic::NSO_FLAG_ZBIC != 0
        || (0..3).any(|i| {
            packed(i)
                && d.get(segs[i].0..segs[i].0 + segs[i].2)
                    .is_some_and(super::zbic::is_zbic)
        });
    if !zbic {
        return Ok(Cow::Borrowed(d));
    }
    let mut head = d[..0x100].to_vec();
    let mut body = vec![];
    let mut at = 0x100usize;
    for (i, &(foff, size, stored)) in segs.iter().enumerate() {
        let raw = d
            .get(foff..foff + if packed(i) { stored } else { size })
            .ok_or(format!("segment {i} is truncated"))?;
        let seg = if packed(i) {
            unpack_segment(raw, size).map_err(|e| format!("segment {i}: {e}"))?
        } else {
            raw.to_vec()
        };
        if seg.len() < size {
            return Err(format!("segment {i} is truncated"));
        }
        head[0x10 + i * 0x10..0x14 + i * 0x10].copy_from_slice(&(at as u32).to_le_bytes());
        head[0x60 + i * 4..0x64 + i * 4].copy_from_slice(&(size as u32).to_le_bytes());
        body.extend_from_slice(&seg[..size]);
        at += size;
    }
    head[0xC..0x10].copy_from_slice(&(flags & !(7 | super::zbic::NSO_FLAG_ZBIC)).to_le_bytes());
    head.extend_from_slice(&body);
    Ok(Cow::Owned(head))
}

/// An NRO (homebrew) as (text, rodata, data) segments at their file offsets, which are their memory offsets: (offset,
/// size) each, and the bss size. `NRO0` at +0x10, the image size at +0x18, segments from +0x20, bss at +0x38.
fn nro_segments(raw: &[u8]) -> Option<([(usize, usize); 3], u32, usize)> {
    if raw.get(0x10..0x14) != Some(b"NRO0") {
        return None;
    }
    let r = |o: usize| rd32(raw, o).ok().map(|v| v as usize);
    let size = r(0x18)?;
    let segs = [
        (r(0x20)?, r(0x24)?),
        (r(0x28)?, r(0x2C)?),
        (r(0x30)?, r(0x34)?),
    ];
    (size <= raw.len() && segs.iter().all(|&(o, n)| o + n <= size)).then_some((
        segs,
        r(0x38)? as u32,
        size,
    ))
}

impl Nso {
    pub fn parse(raw: &[u8]) -> Result<Nso, NsoError> {
        if let Some((segs, bss, _)) = nro_segments(raw) {
            return Self::from_segments(raw, &segs.map(|(o, n)| (o, raw[o..o + n].to_vec())), bss);
        }
        if raw.get(..4) != Some(b"NSO0") {
            return Err(NsoError::Magic);
        }
        let flags = rd32(raw, 0xC)?;
        let mut segs = Vec::new();
        for i in 0..3 {
            let file_off = rd32(raw, 0x10 + i * 0x10)? as usize;
            let mem_off = rd32(raw, 0x14 + i * 0x10)? as usize;
            let dec_size = rd32(raw, 0x18 + i * 0x10)? as usize;
            let comp_size = rd32(raw, 0x60 + i * 4)? as usize;
            let data = raw
                .get(file_off..file_off + comp_size)
                .ok_or_else(|| NsoError::Segment(i, "truncated".into()))?;
            let data = if flags & (1 << i) != 0 {
                unpack_segment(data, dec_size).map_err(|e| NsoError::Segment(i, e))?
            } else {
                data.to_vec()
            };
            segs.push((mem_off, data));
        }
        let segs: [(usize, Vec<u8>); 3] = segs.try_into().unwrap();
        Self::from_segments(raw, &segs, rd32(raw, 0x3C)?)
    }

    /// The image from its three segments (memory offset, bytes) and the bss size; the build id at +0x40 (NSO and NRO
    /// alike).
    fn from_segments(
        raw: &[u8],
        segs: &[(usize, Vec<u8>); 3],
        bss_size: u32,
    ) -> Result<Nso, NsoError> {
        let bid = raw.get(0x40..0x60).ok_or(NsoError::Bounds(0x40))?;
        let end = bid.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
        let build_id = bid[..end]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let text = (segs[0].0, segs[0].1.len());
        let rodata = (segs[1].0, segs[1].1.len());
        let data = (segs[2].0, segs[2].1.len());
        let end = segs[2].0 + segs[2].1.len() + bss_size as usize;
        let size = (end + 0xFFF) & !0xFFF;
        let mut image = vec![0u8; size];
        for (off, d) in segs.iter() {
            image[*off..*off + d.len()].copy_from_slice(d);
        }
        let mut n = Nso {
            build_id,
            bss_size,
            text,
            rodata,
            data,
            size,
            image,
            dynamic: 0,
            bss_start: 0,
            bss_end: 0,
            eh_start: 0,
            eh_end: 0,
            module_obj: 0,
            dyn_: HashMap::new(),
            strtab: 0,
            needed: vec![],
            syms: vec![],
            relocs: vec![],
            dyn32: None,
        };
        n.parse_mod0()?;
        Ok(n)
    }

    pub fn u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.image[off..off + 4].try_into().unwrap())
    }

    pub fn u64(&self, off: usize) -> u64 {
        u64::from_le_bytes(self.image[off..off + 8].try_into().unwrap())
    }

    fn parse_mod0(&mut self) -> Result<(), NsoError> {
        let mod0 = self.u32(4) as usize;
        if self.image.get(mod0..mod0 + 4) != Some(b"MOD0") {
            return Err(NsoError::Mod0);
        }
        let rel = |s: &Self, i: usize| -> usize {
            let d = i32::from_le_bytes(
                s.image[mod0 + 4 + i * 4..mod0 + 8 + i * 4]
                    .try_into()
                    .unwrap(),
            );
            (mod0 as i64 + d as i64) as usize
        };
        self.dynamic = rel(self, 0);
        self.bss_start = rel(self, 1);
        self.bss_end = rel(self, 2);
        self.eh_start = rel(self, 3);
        self.eh_end = rel(self, 4);
        self.module_obj = rel(self, 5);
        if !self.elf64_dynamic() && super::elf32::looks_elf32(&self.image, self.dynamic) {
            return self.parse_elf32();
        }
        let mut dyn_ = HashMap::new();
        let mut needed = vec![];
        let mut off = self.dynamic;
        loop {
            let (tag, val) = (self.u64(off), self.u64(off + 8));
            off += 16;
            if tag == DT_NULL {
                break;
            }
            if tag == DT_NEEDED {
                needed.push(val);
            }
            dyn_.entry(tag).or_insert(val);
        }
        self.dyn_ = dyn_;
        let strtab = *self.dyn_.get(&DT_STRTAB).unwrap_or(&0);
        self.strtab = strtab;
        self.needed = needed
            .iter()
            .map(|&v| self.cstr((strtab + v) as usize))
            .collect();
        let nsyms = self.symbol_count();
        if nsyms > 0 {
            if let Some(&st) = self.dyn_.get(&DT_SYMTAB) {
                for i in 0..nsyms {
                    let o = st as usize + i * 24;
                    let name = self.u32(o);
                    let info = self.image[o + 4];
                    let shndx = u16::from_le_bytes([self.image[o + 6], self.image[o + 7]]);
                    let value = self.u64(o + 8);
                    let size = self.u64(o + 16);
                    let name = self.cstr((strtab + name as u64) as usize);
                    self.syms.push(Sym {
                        name,
                        info,
                        shndx,
                        value,
                        size,
                    });
                }
            }
        }
        for (base_tag, size_tag) in [(DT_RELA, DT_RELASZ), (DT_JMPREL, DT_PLTRELSZ)] {
            if let Some(&b) = self.dyn_.get(&base_tag) {
                let n = self.dyn_.get(&size_tag).copied().unwrap_or(0) / 24;
                for i in 0..n as usize {
                    let o = b as usize + i * 24;
                    let r_off = self.u64(o);
                    let r_info = self.u64(o + 8);
                    let r_add = self.u64(o + 16) as i64;
                    self.relocs.push(Reloc {
                        off: r_off,
                        typ: r_info as u32,
                        sym: (r_info >> 32) as u32,
                        addend: r_add,
                    });
                }
            }
        }
        // DT_RELR: packed RELATIVE relocations whose addend is the word in place.
        if let Some(&relr) = self.dyn_.get(&DT_RELR) {
            let mut where_ = 0u64;
            let cnt = self.dyn_.get(&DT_RELRSZ).copied().unwrap_or(0) / 8;
            for i in 0..cnt as usize {
                let e = self.u64(relr as usize + i * 8);
                if e & 1 == 0 {
                    let v = self.u64(e as usize);
                    self.relocs.push(Reloc {
                        off: e,
                        typ: R_AARCH64_RELATIVE,
                        sym: 0,
                        addend: v as i64,
                    });
                    where_ = e + 8;
                    continue;
                }
                for k in 0..63u64 {
                    if (e >> (k + 1)) & 1 != 0 {
                        let a = where_ + k * 8;
                        let v = self.u64(a as usize);
                        self.relocs.push(Reloc {
                            off: a,
                            typ: R_AARCH64_RELATIVE,
                            sym: 0,
                            addend: v as i64,
                        });
                    }
                }
                where_ += 63 * 8;
            }
        }
        Ok(())
    }

    /// Whether the dynamic table reads as Elf64: 16-byte pairs whose tags all have a zero high word, up to a
    /// `DT_NULL` inside the image. An Elf32 table read so has a value in a tag's high word.
    fn elf64_dynamic(&self) -> bool {
        let mut off = self.dynamic;
        while off + 16 <= self.image.len() {
            let tag = self.u64(off);
            if tag == DT_NULL {
                return true;
            }
            if tag >> 32 != 0 {
                return false;
            }
            off += 16;
        }
        false
    }

    /// A 32-bit module: the Elf32 reader's tables, also copied into the 64-bit fields.
    fn parse_elf32(&mut self) -> Result<(), NsoError> {
        let d = super::elf32::read(&self.image, self.dynamic).map_err(NsoError::Elf32)?;
        for &(tag, val) in &d.tags {
            self.dyn_.entry(tag as u64).or_insert(val as u64);
        }
        self.strtab = d.get(super::elf32::DT_STRTAB).unwrap_or(0) as u64;
        self.needed = d.needed.clone();
        self.syms = d
            .syms
            .iter()
            .map(|s| Sym {
                name: s.name.clone(),
                info: s.info,
                shndx: s.shndx,
                value: s.value as u64,
                size: s.size as u64,
            })
            .collect();
        self.relocs = d
            .rels
            .iter()
            .map(|r| Reloc {
                off: r.off as u64,
                typ: r.typ,
                sym: r.sym,
                addend: r.addend as i64,
            })
            .collect();
        self.dyn32 = Some(d);
        Ok(())
    }

    /// A 32-bit (AArch32) module.
    pub fn is_a32(&self) -> bool {
        self.dyn32.is_some()
    }

    /// Number of .dynsym entries: DT_HASH nchain, else one past the last symbol a DT_GNU_HASH chain reaches.
    pub fn symbol_count(&self) -> usize {
        if let Some(&h) = self.dyn_.get(&DT_HASH) {
            return self.u32(h as usize + 4) as usize;
        }
        let Some(&h) = self.dyn_.get(&DT_GNU_HASH) else {
            return 0;
        };
        let h = h as usize;
        let (nbuckets, symoffset, bloom_size) = (
            self.u32(h) as usize,
            self.u32(h + 4),
            self.u32(h + 8) as usize,
        );
        let buckets = h + 16 + bloom_size * 8;
        let mut last = (0..nbuckets)
            .map(|i| self.u32(buckets + 4 * i))
            .max()
            .unwrap_or(0);
        if last < symoffset {
            return symoffset as usize;
        }
        let chains = buckets + 4 * nbuckets;
        while self.u32(chains + 4 * (last - symoffset) as usize) & 1 == 0 {
            last += 1;
        }
        last as usize + 1
    }

    pub fn cstr(&self, off: usize) -> String {
        if off >= self.image.len() {
            return String::new();
        }
        let end = self.image[off..]
            .iter()
            .position(|&b| b == 0)
            .map_or(self.image.len(), |p| off + p);
        String::from_utf8_lossy(&self.image[off..end]).into_owned()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::loader::elf32;

    /// An uncompressed NSO0 file over `image`: text, rodata and data at the image's thirds of 0x400, 0x400 and
    /// the rest (no bss).
    pub fn nso_file(image: &[u8]) -> Vec<u8> {
        let segs = [(0usize, 0x400usize), (0x400, 0x400), (0x800, image.len() - 0x800)];
        let mut f = vec![0u8; 0x100];
        f[..4].copy_from_slice(b"NSO0");
        for (i, &(mem, size)) in segs.iter().enumerate() {
            let put = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
            put(&mut f, 0x10 + i * 0x10, (0x100 + mem) as u32);
            put(&mut f, 0x14 + i * 0x10, mem as u32);
            put(&mut f, 0x18 + i * 0x10, size as u32);
            put(&mut f, 0x60 + i * 4, size as u32);
        }
        f[0x40] = 0xAB;
        f.extend_from_slice(image);
        f
    }

    #[test]
    fn an_elf32_module_is_read_as_one() {
        let (img, _) = elf32::tests::module();
        let n = Nso::parse(&nso_file(&img)).unwrap();
        assert!(n.is_a32());
        assert_eq!((n.dynamic, n.build_id.as_str()), (0x400, "ab"));
        assert_eq!(n.needed, ["sdk"]);
        assert_eq!(n.syms.len(), 4);
        assert_eq!((n.syms[2].name.as_str(), n.syms[2].value), ("func", 0x20));
        assert_eq!(n.relocs.len(), 6);
        assert_eq!(n.relocs[3].typ, elf32::R_ARM_ABS32);
        assert_eq!(n.dyn_.get(&(elf32::DT_REL as u64)), Some(&0xA00));
    }

    /// The same tables as Elf64 pairs, 24-byte symbols and RELA: the 64-bit path, as before
    #[test]
    fn an_elf64_module_is_not_taken_for_elf32() {
        let mut img = vec![0u8; 0x1000];
        img[4..8].copy_from_slice(&0x10u32.to_le_bytes());
        img[0x10..0x14].copy_from_slice(b"MOD0");
        img[0x14..0x18].copy_from_slice(&(0x400u32 - 0x10).to_le_bytes());
        img[0x601..0x605].copy_from_slice(b"fn\0\0");
        img[0x700..0x708].copy_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0]); // nbucket 1, nchain 2
        let s = 0x800 + 24;
        img[s..s + 4].copy_from_slice(&1u32.to_le_bytes());
        img[s + 4] = 0x12;
        img[s + 6] = 1;
        img[s + 8..s + 16].copy_from_slice(&0x20u64.to_le_bytes());
        img[0xA00..0xA08].copy_from_slice(&0x900u64.to_le_bytes());
        img[0xA08..0xA10].copy_from_slice(&(R_AARCH64_RELATIVE as u64).to_le_bytes());
        img[0xA10..0xA18].copy_from_slice(&0x20u64.to_le_bytes());
        for (i, (t, v)) in [(DT_HASH, 0x700u64), (DT_STRTAB, 0x600), (DT_SYMTAB, 0x800), (DT_RELA, 0xA00), (DT_RELASZ, 24)]
            .iter()
            .enumerate()
        {
            let o = 0x400 + 16 * i;
            img[o..o + 8].copy_from_slice(&t.to_le_bytes());
            img[o + 8..o + 16].copy_from_slice(&v.to_le_bytes());
        }
        let n = Nso::parse(&nso_file(&img)).unwrap();
        assert!(!n.is_a32());
        assert_eq!((n.syms.len(), n.syms[1].name.as_str(), n.syms[1].value), (2, "fn", 0x20));
        assert_eq!(n.relocs.len(), 1);
        assert_eq!((n.relocs[0].typ, n.relocs[0].addend), (R_AARCH64_RELATIVE, 0x20));
    }
}
