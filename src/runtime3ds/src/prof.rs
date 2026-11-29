//! the hot-set / miss recorder: where the interpreter had to run and why, written as
//! `<data>\discovered.tsv` (one address per line, bit 0 Thumb — the hints file W1's pipeline
//! reads for the next build) and `<data>\hotset.txt` (the miss counts, W7's websplit side).

use crate::interp::MissLog;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

struct Miss {
    count: u64,
    why: String,
}

pub struct Recorder {
    misses: Mutex<BTreeMap<u32, Miss>>,
    /// addresses the interpreter ran from with no recompiled entry (hints for the next build)
    hints: Mutex<BTreeSet<u32>>,
}

impl Recorder {
    pub fn new() -> Recorder {
        Recorder { misses: Mutex::new(BTreeMap::new()), hints: Mutex::new(BTreeSet::new()) }
    }

    fn record(&self, address: u32, why: &str) {
        let mut misses = self.misses.lock().unwrap();
        let miss = misses.entry(address).or_insert_with(|| Miss { count: 0, why: why.to_owned() });
        miss.count += 1;
        if miss.why != why {
            miss.why.push_str(&format!("; {why}"));
        }
    }

    /// where the interpreter had to start, bit 0 set for Thumb (`r15 | thumb`): a function seed for the next
    /// build's hints. 3DS-MOON2 (C-21): this used to drop bit 0, so every Thumb start became an ARM seed
    pub fn hint(&self, address: u32) {
        self.hints.lock().unwrap().insert(address);
    }

    /// addresses with misses, ascending
    pub fn addresses(&self) -> Vec<(u32, u64, String)> {
        self.misses
            .lock()
            .unwrap()
            .iter()
            .map(|(&address, miss)| (address, miss.count, miss.why.clone()))
            .collect()
    }

    pub fn total(&self) -> u64 {
        self.misses.lock().unwrap().values().map(|m| m.count).sum()
    }

    /// the hints file: one address per line, bit 0 set for Thumb: the addresses the interpreter
    /// started from. Miss sites stay out (3DS-MOON2): they are single instructions inside code,
    /// recorded without their mode, so as seeds they started ARM functions in Thumb code; the
    /// interpreted block that holds one is a start already, and the hot set keeps them
    pub fn write_hints(&self, path: &std::path::Path) -> std::io::Result<usize> {
        let sites = self.hints.lock().unwrap().clone();
        let mut text = String::new();
        for address in &sites {
            text.push_str(&format!("0x{address:08X}\n"));
        }
        std::fs::write(path, text)?;
        Ok(sites.len())
    }

    /// the hot-set file: address (bit 0 Thumb) and the miss count per line
    pub fn write_hotset(&self, path: &std::path::Path) -> std::io::Result<usize> {
        let mut text = String::new();
        for &(address, count, _) in &self.addresses() {
            text.push_str(&format!("0x{address:08X} {count}\n"));
        }
        std::fs::write(path, text)?;
        Ok(self.addresses().len())
    }
}

/// whether an interpreter start can seed the next build: inside the exe's own code (its text or
/// rodata, mapped `State::Code`). 3DS-MOON4 (D27): C-37's walk from address 0 put 65 starts of
/// unmapped low memory (`0x0`, `0x4000`, ...) into Moon's file; a CRO's code (`AliasCode`) sits
/// where each load puts it, and the build seeds the exe only (`hints::apply_hints`)
pub fn is_hint(memory: &crate::mem::Memory, address: u32) -> bool {
    memory.query(address & !1).state == crate::mem::State::Code
}

/// one hints file from an earlier file and this run's: the union of their address lines, except
/// that an even line from the earlier file goes when this run has its odd (Thumb) twin; files
/// written before 3DS-MOON2 lost bit 0, and their ARM reading of Thumb code must not stay a seed.
/// Lines `keep` refuses go too (D27: an earlier file's garbage starts, `is_hint`)
pub fn merge_hints(earlier: &str, run: &str, keep: impl Fn(u32) -> bool) -> String {
    let parse = |text: &str| -> BTreeSet<u32> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| u32::from_str_radix(l.trim_start_matches("0x"), 16).ok())
            .collect()
    };
    let run = parse(run);
    let mut all: BTreeSet<u32> =
        parse(earlier).into_iter().filter(|&a| a & 1 != 0 || !run.contains(&(a | 1))).collect();
    all.extend(run.iter().copied());
    all.iter().filter(|&&a| keep(a)).map(|a| format!("0x{a:08X}\n")).collect()
}

/// the per-thread handle the run loop hands the interpreter
pub struct Handle(Arc<Recorder>);

impl Handle {
    pub fn new(recorder: &std::sync::Arc<Recorder>) -> Handle {
        Handle(recorder.clone())
    }
}

impl MissLog for Handle {
    fn miss(&mut self, address: u32, _opcode: u32, why: &str) {
        self.0.record(address, why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the recorder counts per site, names the reasons and writes both files
    #[test]
    fn the_recorder_counts_and_writes() {
        let recorder = std::sync::Arc::new(Recorder::new());
        {
            let mut log = Handle::new(&recorder);
            log.miss(0x0010_0101, 0, "an msr control field");
            log.miss(0x0010_0101, 0, "an msr control field");
            log.miss(0x0010_0201, 0, "a coprocessor this host does not have");
        }
        assert_eq!(recorder.total(), 3);
        let sites = recorder.addresses();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].0, 0x0010_0101, "ascending");
        assert_eq!(sites[0].2, "an msr control field", "the same reason is not repeated");
        let dir = std::env::temp_dir().join(format!("runtime3ds-prof-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hints = dir.join("discovered.tsv");
        let hotset = dir.join("hotset.txt");
        // the starts the interpreter ran from, Thumb with bit 0 (C-21); miss sites only in the hot set
        recorder.hint(0x0010_3E85);
        recorder.hint(0x0051_085C);
        assert_eq!(recorder.write_hints(&hints).unwrap(), 2);
        assert_eq!(recorder.write_hotset(&hotset).unwrap(), 2);
        let hints = std::fs::read_to_string(&hints).unwrap();
        assert_eq!(hints, "0x00103E85\n0x0051085C\n");
        let hotset = std::fs::read_to_string(&hotset).unwrap();
        assert!(hotset.contains("0x00100101 2\n"), "{hotset}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// an old file's mode-less line goes once this run has its Thumb twin; the rest is a union
    #[test]
    fn merging_drops_an_even_line_with_a_thumb_twin() {
        let earlier = "0x00103E84\n0x0051085C\n0x00200001\n";
        let run = "0x00103E85\n0x00300000\n";
        let all = |_: u32| true;
        assert_eq!(merge_hints(earlier, run, all), "0x00103E85\n0x00200001\n0x00300000\n0x0051085C\n");
        assert_eq!(merge_hints("", "", all), "");
    }

    /// D27: only starts in the exe's code are hints; an earlier file's garbage lines (C-37's walk
    /// through unmapped low memory) and a CRO's placed code drop out at the next merge
    #[test]
    fn only_starts_in_the_exes_code_are_hints() {
        use crate::mem::{Kind, Memory, Perm, State};
        let memory = Memory::new().unwrap();
        memory.map(0x0010_0000, 0x10_0000, Perm::R, State::Code, Kind::Exe).unwrap();
        memory.map(0x0020_0000, 0x1000, Perm::Rw, State::Private, Kind::Exe).unwrap();
        memory.map(0x006B_2000, 0x3000, Perm::R, State::AliasCode, Kind::Exe).unwrap();
        let keep = |a: u32| is_hint(&memory, a);
        assert!(keep(0x0010_3E85) && keep(0x0051_085C & 0x001F_FFFF));
        assert!(!keep(0x0000_0000) && !keep(0x0000_4000), "unmapped low memory");
        assert!(!keep(0x0020_0010), "the exe's data");
        assert!(!keep(0x006B_2458), "a CRO's code");
        let earlier = "0x00000000\n0x00004000\n0x00061490\n0x00103E85\n";
        assert_eq!(merge_hints(earlier, "0x006B23B0\n0x00110000\n", keep), "0x00103E85\n0x00110000\n");
    }
}
