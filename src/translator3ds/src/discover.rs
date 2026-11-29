//! finds the code, starting at the entry points and following calls and branches
//! plus any word pointing into code, that's where vtables and callbacks hide

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::arm::{self, Flow, Instruction};
use crate::image::Segment;
use crate::thumb;
use crate::Target;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Entry,
    Call,
    /// a code addr sitting in a literal pool or in data
    Pointer,
    /// exported for other modules
    Export,
    /// a code addr some module's relocs store (vtables, jump tables, literal pools)
    Relocation,
    /// a code addr another module grabs from us w/o a name
    Import,
    /// start of a gap nobody reached, or a push inside one
    /// that's how funcs only reachable thru invisible tables show up
    Scan,
    /// an addr a handwritten func replaces, its author swears it's code
    Override,
    /// an addr zakuro had to interpret w/ the title's last lib, nothing else led there
    Hint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Arm,
    Thumb,
}

/// whether an A32 instruction may write core register `r`; errs toward yes (used to stop a backward scan for a jump
/// table's bound at an older value of its index)
fn writes_register(w: u32, r: u32) -> bool {
    let (rd, rn) = ((w >> 12) & 0xF, (w >> 16) & 0xF);
    if w >> 28 == 0xF {
        return false;
    }
    match (w >> 25) & 7 {
        0 | 1 => {
            let opcode = (w >> 21) & 0xF;
            let compare = (8..=11).contains(&opcode) && w & 0x0010_0000 != 0;
            let multiply_or_extra = w & 0x0200_0000 == 0 && w & 0x90 == 0x90;
            if multiply_or_extra {
                rd == r || rn == r
            } else {
                !compare && rd == r
            }
        }
        3 if w & 0x10 != 0 => rd == r || rn == r, // media: bit fields, packing, saturation, parallel add
        2 | 3 => {
            let load = w & 0x0010_0000 != 0;
            let writeback = w & 0x0020_0000 != 0 || w & 0x0100_0000 == 0;
            (load && rd == r) || (writeback && rn == r)
        }
        4 => (w & 0x0010_0000 != 0 && w & (1 << r) != 0) || (w & 0x0020_0000 != 0 && rn == r),
        5 => w & 0x0100_0000 != 0 && matches!(r, 0..=3 | 12 | 14),
        _ => w & 0x0010_0000 != 0 && (rd == r || rn == r),
    }
}

/// bit for mode in Discovery::modes
fn mode_bit(mode: Mode) -> u8 {
    match mode {
        Mode::Arm => 1,
        Mode::Thumb => 2,
    }
}

impl Mode {
    fn other(self) -> Mode {
        match self {
            Mode::Arm => Mode::Thumb,
            Mode::Thumb => Mode::Arm,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Function {
    pub source: Source,
    pub mode: Mode,
    /// every instruction addr, in order
    pub instructions: Vec<u32>,
    /// where we can come in, the entry, branch targets and right after calls and svc
    pub labels: BTreeSet<u32>,
}

/// what each text byte turned out to be
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Byte {
    Unknown,
    Code,
    Literal,
}

pub struct Analysis {
    pub functions: BTreeMap<u32, Function>,
    pub map: Vec<Byte>,
    pub indirect_sites: usize,
    pub jump_tables: usize,
    pub svc_sites: usize,
    /// paths dropped bc they hit something that can't be code
    pub dead_ends: usize,
}

impl Analysis {
    pub fn count(&self, kind: Byte) -> usize {
        self.map.iter().filter(|&&byte| byte == kind).count()
    }

    /// longest unreached runs of text as (start, length)
    pub fn largest_gaps(&self, base: u32, count: usize) -> Vec<(u32, usize)> {
        let mut gaps = Vec::new();
        let mut start = None;
        for (offset, &byte) in self.map.iter().chain(std::iter::once(&Byte::Code)).enumerate() {
            match (byte == Byte::Unknown, start) {
                (true, None) => start = Some(offset),
                (false, Some(s)) => {
                    gaps.push((base + s as u32, offset - s));
                    start = None;
                }
                _ => {}
            }
        }
        gaps.sort_by_key(|gap| std::cmp::Reverse(gap.1));
        gaps.truncate(count);
        gaps
    }
}

/// a chunk of code to analyze plus what we know upfront
pub struct Program {
    pub text: Segment,
    /// addrs that may start funcs and how we know, odd means Thumb
    pub seeds: Vec<(u32, Source)>,
    /// words in the code holding addrs, when relocs say exactly which
    /// w/o them any literal landing in code counts as a pointer
    pub slots: Option<BTreeSet<u32>>,
}

/// past this many instructions a func grew by chasing tail calls, not its own code
/// MH3U had one chain thru 62k instructions and the C compiler cried for most of a build
const HUGE: usize = 10_000;

/// how far a huge func's branch goes b4 we call it a tail call, real branches stay closer
const FAR: u32 = 0x4000;

/// shortest guess we judge on looks, for ARM and Thumb, shorter ones are cheap to keep anyway
const JUDGED_ARM: usize = 16;
const JUDGED_THUMB: usize = 9;

/// max share of a guess's ARM code that's conditional, 4/5 overall and at the start
/// compiler code stays under it in every title we checked, junk read as ARM has random cond bits
/// and real Thumb or text read as ARM is basically all conditional
const MOST_CONDITIONAL: usize = 4;
const ARM_START: usize = 32;

/// how many first Thumb instrs we check for a push branch call or ret, text read as Thumb never has those
const THUMB_FLOW_WITHIN: usize = 64;

/// a place to explore, how we found it, and whether smth sure led there or just a guess
type Lead = (u32, Mode, Source, bool);

/// what exploring a guess did, held till it proves to be code
/// bytes it marked (w/ their old values), where it leads, where it joined others, tail calls split_huge noted
#[derive(Default)]
struct Trial {
    marked: Vec<(usize, Byte, u8)>,
    leads: Vec<Lead>,
    joins: Vec<(u32, Mode)>,
    entries: Vec<u32>,
}

/// how far back from `add pc, rA, rB` a clang PIC jump table's `add rT, pc, #k`, index shift and `cmp` may sit
const PIC_TABLE_WINDOW: u32 = 12;

/// a jump table bigger than this is a misread
const PIC_TABLE_MAX: u32 = 4096;

struct Discovery<'a> {
    target: Target,
    text: &'a Segment,
    slots: Option<&'a BTreeSet<u32>>,
    analysis: Analysis,
    /// func entries a branch hits as a tail call instead of more of this func, while huge ones get redone
    entries: Option<BTreeSet<u32>>,
    queue: VecDeque<Lead>,
    /// pointers found in data, only followed once nothing surer is left
    guesses: VecDeque<Lead>,
    /// whether the func being explored came from a guess, then whatever it leads to is a guess too
    guessing: bool,
    /// set while a guess gets its first look
    trial: Option<Trial>,
    /// guesses that went nowhere, by entry and mode
    rejected: BTreeSet<(u32, Mode)>,
    /// funcs that came from guesses
    guessed: BTreeSet<u32>,
    /// per text byte, bit 0 if some func decoded it as ARM, bit 1 as Thumb
    modes: Vec<u8>,
    /// where guesses ran into (or pointed into) other funcs' code
    /// those become labels so the host can go on there in recompiled code, and split_huge can cut there
    joins: BTreeSet<(u32, Mode)>,
    /// where a guessed func's paths stop bc another func owns the code, kept for the next look
    cuts: BTreeMap<u32, BTreeSet<u32>>,
}

pub fn analyze(program: &Program) -> Analysis {
    analyze_for(program, Target::Ctr)
}

/// `analyze` for a target; under `Target::Switch32` it also follows clang's PIC jump tables and takes
/// `mov lr, pc` before a branch as a call (A32-W1); `Target::Ctr` is `analyze` exactly
pub fn analyze_for(program: &Program, target: Target) -> Analysis {
    let mut discovery = Discovery {
        target,
        text: &program.text,
        slots: program.slots.as_ref(),
        analysis: Analysis {
            functions: BTreeMap::new(),
            map: vec![Byte::Unknown; program.text.bytes.len()],
            indirect_sites: 0,
            jump_tables: 0,
            svc_sites: 0,
            dead_ends: 0,
        },
        entries: None,
        queue: VecDeque::new(),
        guesses: VecDeque::new(),
        guessing: false,
        trial: None,
        rejected: BTreeSet::new(),
        guessed: BTreeSet::new(),
        modes: vec![0; program.text.bytes.len()],
        joins: BTreeSet::new(),
        cuts: BTreeMap::new(),
    };
    // relocs say data lives here, so not code
    for &slot in program.slots.iter().flatten() {
        discovery.mark(slot, 4, Byte::Literal);
    }
    for &(address, source) in &program.seeds {
        discovery.code_pointer(address, source);
    }
    discovery.run();
    // once nothing surer is left, gaps get checked for func starts, each round can find more
    loop {
        let starts = discovery.gap_starts();
        if starts.is_empty() {
            break;
        }
        discovery.queue.extend(starts.into_iter().map(|address| (address, Mode::Arm, Source::Scan, false)));
        discovery.run();
    }
    discovery.split_huge();
    discovery.label_joins();
    discovery.analysis
}

impl Discovery<'_> {
    /// redoes huge funcs now that every func is known
    /// branches to other entries or far away become tail calls, and their targets get the same treatment
    fn split_huge(&mut self) {
        let huge: Vec<(u32, Mode)> =
            self.analysis.functions.iter().filter(|(_, f)| f.instructions.len() > HUGE).map(|(&entry, f)| (entry, f.mode)).collect();
        if huge.is_empty() {
            return;
        }
        // already counted on the first pass
        let counts = self.counts();
        // plus where guesses showed other code starts
        self.entries = Some(self.analysis.functions.keys().copied().chain(self.joins.iter().map(|&(address, _)| address)).collect());
        let mut huge = huge;
        for _ in 0..4 {
            for &(entry, mode) in &huge {
                self.guessing = self.guessed.contains(&entry);
                let (instructions, labels) = self.explore(entry, mode);
                self.guessing = false;
                if let Some(function) = self.analysis.functions.get_mut(&entry) {
                    function.instructions = instructions;
                    function.labels = labels;
                }
            }
            // the funcs those tail calls hit, same deal
            self.run();
            let still: Vec<(u32, Mode)> =
                self.analysis.functions.iter().filter(|(_, f)| f.instructions.len() > HUGE).map(|(&entry, f)| (entry, f.mode)).collect();
            if still.is_empty() || still == huge {
                break;
            }
            huge = still;
        }
        self.entries = None;
        self.set_counts(counts);
    }

    fn run(&mut self) {
        while let Some((entry, mode, source, sure)) = self.queue.pop_front().or_else(|| self.guesses.pop_front()) {
            if self.analysis.functions.contains_key(&entry) {
                continue;
            }
            // a guess gets tried b4 it counts, but the pieces of a huge func (cut at its tail calls) are its own code, already taken
            let piece = self.entries.as_ref().is_some_and(|entries| entries.contains(&entry));
            let judged = !sure && !piece;
            // a guess into a literal is data, and one into code held in the same mode would just copy it
            // code in the other mode goes to looks_like_code, could be text or a bad guess
            let held = self.holds(entry, mode);
            let taken = self.byte(entry) == Byte::Literal || held;
            if judged && (taken || self.rejected.contains(&(entry, mode))) {
                if held {
                    // in case the pointer's real, the host can go on there
                    self.joins.insert((entry, mode));
                }
                self.rejected.insert((entry, mode));
                continue;
            }
            self.guessing = !sure;
            self.trial = judged.then(Trial::default);
            let counts = self.counts();
            let (instructions, labels) = self.explore(entry, mode);
            self.guessing = false;
            if let Some(trial) = self.trial.take() {
                if !self.looks_like_code(entry, mode, &instructions, !trial.joins.is_empty()) {
                    // not code, so undo what exploring marked and counted, and never look where it led
                    for (offset, byte, modes) in trial.marked.into_iter().rev() {
                        self.analysis.map[offset] = byte;
                        self.modes[offset] = modes;
                    }
                    if let Some(entries) = self.entries.as_mut() {
                        for target in trial.entries {
                            entries.remove(&target);
                        }
                    }
                    self.set_counts(counts);
                    self.rejected.insert((entry, mode));
                    continue;
                }
                for lead in trial.leads {
                    self.follow(lead);
                }
                if !trial.joins.is_empty() {
                    self.cuts.entry(entry).or_default().extend(trial.joins.iter().map(|&(address, _)| address));
                }
                self.joins.extend(trial.joins);
            }
            if !sure {
                self.guessed.insert(entry);
            }
            self.analysis.functions.insert(entry, Function { source, mode, instructions, labels });
        }
    }

    /// does what a guess led to look like code
    /// compiler ARM is mostly unconditional, Thumb pushes, branches, calls or returns within a few dozen instrs (or runs into other code)
    /// text read as Thumb is all loads, stores, moves and math
    fn looks_like_code(&self, entry: u32, mode: Mode, instructions: &[u32], joins: bool) -> bool {
        let from_entry = instructions.partition_point(|&address| address < entry);
        match mode {
            Mode::Arm => {
                // 0xF counts too, blx to Thumb and pld use it, but so do Thumb bl halves read as ARM, way more often
                let mostly_unconditional = |instructions: &[u32]| {
                    let conditional = instructions
                        .iter()
                        .filter(|&&address| self.text.read32(address).is_some_and(|word| word >> 28 != arm::ALWAYS))
                        .count();
                    conditional * (MOST_CONDITIONAL + 1) <= instructions.len() * MOST_CONDITIONAL
                };
                let start = &instructions[from_entry..(from_entry + ARM_START).min(instructions.len())];
                instructions.len() < JUDGED_ARM || (mostly_unconditional(instructions) && (start.len() < JUDGED_ARM || mostly_unconditional(start)))
            }
            Mode::Thumb => {
                instructions.len() < JUDGED_THUMB
                    || joins
                    || instructions[from_entry..].iter().take(THUMB_FLOW_WITHIN).any(|&address| {
                        let push = self.text.read16(address).is_some_and(|halfword| halfword & 0xFE00 == 0xB400 || halfword == 0xE92D);
                        let flows = self.decode(address, Mode::Thumb).is_some_and(|(instruction, _)| {
                            !matches!(instruction.flow, Flow::Other | Flow::LiteralLoad { .. } | Flow::Undefined)
                        });
                        push || flows
                    })
            }
        }
    }

    /// turns each place a guess joined other code into a label of the funcs holding it
    fn label_joins(&mut self) {
        if self.joins.is_empty() {
            return;
        }
        let joins = std::mem::take(&mut self.joins);
        for function in self.analysis.functions.values_mut() {
            for &address in &function.instructions {
                if joins.contains(&(address, function.mode)) {
                    function.labels.insert(address);
                }
            }
        }
    }

    /// what exploring counts, to put back after a failed guess
    fn counts(&self) -> (usize, usize, usize, usize) {
        (self.analysis.indirect_sites, self.analysis.jump_tables, self.analysis.svc_sites, self.analysis.dead_ends)
    }

    fn set_counts(&mut self, counts: (usize, usize, usize, usize)) {
        (self.analysis.indirect_sites, self.analysis.jump_tables, self.analysis.svc_sites, self.analysis.dead_ends) = counts;
    }

    fn mark(&mut self, address: u32, size: u32, kind: Byte) {
        for byte in address..address + size {
            if let Some(offset) = byte.checked_sub(self.text.base) {
                if let Some(slot) = self.analysis.map.get_mut(offset as usize) {
                    // code beats a literal guess
                    if *slot != Byte::Code {
                        if let Some(trial) = &mut self.trial {
                            trial.marked.push((offset as usize, *slot, self.modes[offset as usize]));
                        }
                        *slot = kind;
                    }
                }
            }
        }
    }

    fn byte(&self, address: u32) -> Byte {
        self.analysis.map[(address - self.text.base) as usize]
    }

    fn mark_code(&mut self, address: u32, size: u32, mode: Mode) {
        self.mark(address, size, Byte::Code);
        let bit = mode_bit(mode);
        for byte in address..address + size {
            if let Some(offset) = byte.checked_sub(self.text.base).map(|offset| offset as usize).filter(|&offset| offset < self.modes.len()) {
                if self.modes[offset] & bit == 0 {
                    if let Some(trial) = &mut self.trial {
                        trial.marked.push((offset, self.analysis.map[offset], self.modes[offset]));
                    }
                    self.modes[offset] |= bit;
                }
            }
        }
    }

    /// does some func own the code at address in mode
    fn holds(&self, address: u32, mode: Mode) -> bool {
        self.modes[(address - self.text.base) as usize] & mode_bit(mode) != 0
    }

    /// likely ARM funcs in unreached text, a gap's first word if it's unconditional, plus every push
    /// Thumb gets skipped, too much data looks like it
    fn gap_starts(&self) -> Vec<u32> {
        let mut starts = Vec::new();
        let mut in_gap = false;
        let mut address = self.text.base.next_multiple_of(4);
        while let Some(word) = self.text.read32(address) {
            let offset = (address - self.text.base) as usize;
            let unknown = self.analysis.map[offset..offset + 4].iter().all(|&byte| byte == Byte::Unknown);
            if unknown && !self.analysis.functions.contains_key(&address) && !self.rejected.contains(&(address, Mode::Arm)) {
                let instruction = arm::decode(word, address);
                let push = word & 0xFFFF_0000 == 0xE92D_0000 && word & 0xFFFF != 0;
                let starts_gap = !in_gap && instruction.condition == arm::ALWAYS && instruction.flow != Flow::Undefined;
                if push || starts_gap {
                    starts.push(address);
                }
            }
            in_gap = unknown;
            address += 4;
        }
        starts
    }

    /// can the word at address hold a code addr
    fn may_point(&self, address: u32) -> bool {
        self.slots.is_none_or(|slots| slots.contains(&address))
    }

    /// a value that might be a func addr, odd means Thumb
    fn code_pointer(&mut self, value: u32, source: Source) {
        let (address, mode) = if value & 1 != 0 {
            (value & !1, Mode::Thumb)
        } else if value & 3 == 0 {
            (value, Mode::Arm)
        } else {
            return;
        };
        if self.text.contains(address) && !self.analysis.functions.contains_key(&address) {
            self.lead(address, mode, source);
        }
    }

    fn call(&mut self, target: u32, mode: Mode) {
        if self.text.contains(target) && !self.analysis.functions.contains_key(&target) {
            self.lead(target, mode, Source::Call);
        }
    }

    /// somewhere the current func leads, a guess's leads are guesses too and wait for it to check out
    fn lead(&mut self, address: u32, mode: Mode, source: Source) {
        let lead = (address, mode, source, !self.guessing && source != Source::Pointer);
        match &mut self.trial {
            Some(trial) => trial.leads.push(lead),
            None => self.follow(lead),
        }
    }

    /// queues a lead, pointers go last
    fn follow(&mut self, lead: Lead) {
        match lead.2 {
            Source::Pointer => self.guesses.push_back(lead),
            _ => self.queue.push_back(lead),
        }
    }

    fn decode(&self, address: u32, mode: Mode) -> Option<(Instruction, u32)> {
        match mode {
            Mode::Arm => {
                let word = self.text.read32(address)?;
                let mut instruction = arm::decode(word, address);
                // Switch32 (A32-W2): the media space (bits 27:25 011, bit 4 set: sdiv/udiv, the bitfields, smmul,
                // usad8, ...) holds no load, so its bits 15:12 of 1111 are no `ldr pc` ending the block
                if self.target == Target::Switch32 && word >> 28 != 0xF && word & 0x0E00_0010 == 0x0600_0010 {
                    instruction.flow = Flow::Other;
                }
                Some((instruction, 4))
            }
            Mode::Thumb => {
                let halfword = self.text.read16(address)?;
                Some(thumb::decode(halfword, self.text.read16(address + 2), address))
            }
        }
    }

    /// walks every path thru one func, gives back its instructions and labels
    fn explore(&mut self, entry: u32, mode: Mode) -> (Vec<u32>, BTreeSet<u32>) {
        // a guess stops where it stopped last time
        let cuts = self.cuts.get(&entry).cloned().unwrap_or_default();
        let mut blocks = vec![entry];
        let mut seen = BTreeSet::new();
        let mut code = BTreeSet::new();
        let mut labels = BTreeSet::new();

        while let Some(start) = blocks.pop() {
            labels.insert(start);
            let mut address = start;
            while self.text.contains(address) && seen.insert(address) {
                if self.byte(address) == Byte::Literal {
                    // hit a literal pool, wrong path or the end
                    break;
                }
                if cuts.contains(&address) {
                    break;
                }
                if self.holds(address, mode) && !code.contains(&address) {
                    if let Some(trial) = &mut self.trial {
                        // a guess running into code another func holds in the same mode joins it, no copies
                        trial.joins.push((address, mode));
                        break;
                    }
                }
                let Some((instruction, size)) = self.decode(address, mode) else { break };
                if instruction.flow == Flow::Undefined {
                    self.analysis.dead_ends += 1;
                    break;
                }
                self.mark_code(address, size, mode);
                code.insert(address);
                let conditional = instruction.is_conditional();

                let returns = matches!(
                    instruction.flow,
                    Flow::Branch { link: true, .. }
                        | Flow::CallOtherMode { .. }
                        | Flow::BranchRegister { link: true, .. }
                        | Flow::Svc
                );
                if returns {
                    // execution comes back here after a call or svc
                    labels.insert(address + size);
                }
                let switch32 = self.target == Target::Switch32 && mode == Mode::Arm;
                // Switch32: `mov lr, pc` right before makes a branch a call (lr = the next instruction)
                let linked = switch32 && self.after_mov_lr_pc(address, &code);
                let pic = (switch32 && instruction.flow == Flow::IndirectJump).then(|| self.pic_table(address)).flatten();
                match instruction.flow {
                    Flow::Branch { target, link: false } if linked => {
                        labels.insert(address + size);
                        self.call(target, mode);
                    }
                    Flow::BranchRegister { link: false, .. } | Flow::IndirectJump if linked => {
                        self.analysis.indirect_sites += 1;
                        labels.insert(address + size);
                    }
                    Flow::IndirectJump if pic.is_some() => {
                        let (table, entries) = pic.unwrap();
                        self.analysis.jump_tables += 1;
                        self.mark(table, entries * 4, Byte::Literal);
                        for i in 0..entries {
                            let target = self.text.read32(table + i * 4).map(|offset| table.wrapping_add(offset));
                            if let Some(target) = target.filter(|&t| t % 4 == 0 && self.text.contains(t)) {
                                blocks.push(target);
                            }
                        }
                        if !conditional {
                            break;
                        }
                    }
                    Flow::Branch { target, link: true } => self.call(target, mode),
                    Flow::CallOtherMode { target } => self.call(target, mode.other()),
                    Flow::Branch { target, link: false } => {
                        let far = target < entry || target.abs_diff(address) > FAR;
                        let tail_call = target != entry
                            && self.entries.as_ref().is_some_and(|entries| entries.contains(&target) || far);
                        if tail_call && self.text.contains(target) {
                            if let Some(entries) = self.entries.as_mut() {
                                if entries.insert(target) {
                                    if let Some(trial) = &mut self.trial {
                                        trial.entries.push(target);
                                    }
                                }
                            }
                            // a piece stops where its parent func does
                            if !cuts.is_empty() {
                                self.cuts.entry(target).or_default().extend(cuts.iter().copied());
                            }
                            self.call(target, mode);
                        }
                        if self.text.contains(target) && !tail_call {
                            blocks.push(target);
                        }
                        if !conditional {
                            break;
                        }
                    }
                    Flow::BranchRegister { link: true, .. } => self.analysis.indirect_sites += 1,
                    Flow::BranchRegister { link: false, .. } | Flow::IndirectJump => {
                        self.analysis.indirect_sites += 1;
                        if !conditional {
                            break;
                        }
                    }
                    Flow::Return => {
                        if !conditional {
                            break;
                        }
                    }
                    Flow::JumpTable => {
                        self.branch_table(address, &mut blocks);
                        break;
                    }
                    Flow::AddressTable { index } => {
                        self.address_table(address, index, &mut blocks);
                        if !conditional {
                            break;
                        }
                    }
                    Flow::LoadPcLiteral { literal } => {
                        self.mark(literal, 4, Byte::Literal);
                        if let Some(target) = self.text.read32(literal).filter(|_| self.may_point(literal)) {
                            self.code_pointer(target, Source::Pointer);
                        }
                        if !conditional {
                            break;
                        }
                    }
                    Flow::LiteralLoad { literal, size } => {
                        // loads from stuff already decoded as code are left alone
                        if self.text.contains(literal) && self.byte(literal) != Byte::Code {
                            self.mark(literal, size, Byte::Literal);
                            if size == 4 && self.may_point(literal) {
                                if let Some(value) = self.text.read32(literal) {
                                    self.code_pointer(value, Source::Pointer);
                                }
                            }
                        }
                    }
                    Flow::Svc => self.analysis.svc_sites += 1,
                    Flow::Undefined | Flow::Other => {}
                }
                address += size;
            }
        }
        labels.retain(|label| code.contains(label));
        (code.into_iter().collect(), labels)
    }

    /// Switch32: the instruction before address is `mov lr, pc` under the same condition, decoded in this func
    fn after_mov_lr_pc(&self, address: u32, code: &BTreeSet<u32>) -> bool {
        let Some(previous) = address.checked_sub(4).filter(|previous| code.contains(previous)) else { return false };
        match (self.text.read32(previous), self.text.read32(address)) {
            (Some(mov), Some(word)) => mov & 0x0FFF_FFFF == 0x01A0_E00F && mov >> 28 == word >> 28,
            _ => false,
        }
    }

    /// Switch32: clang's PIC jump table ends in `add pc, rA, rB` (no shift), one of rA/rB set by
    /// `add rT, pc, #k` (the table, entries are offsets from it), the other loaded w/ the index shifted by 2
    /// (`lsl rJ, rI, #2` or `ldr rX, [rT, rI, lsl #2]`), and rI bounded by `cmp rI, #n` b4 it
    /// gives the table and its n + 1 entries, None when the pattern isn't all there
    fn pic_table(&self, address: u32) -> Option<(u32, u32)> {
        let word = self.text.read32(address)?;
        if word & 0x0FE0_FFF0 != 0x0080_F000 {
            return None;
        }
        let operands = [(word >> 16) & 0xF, word & 0xF];
        let (mut table, mut index) = (None, None);
        // `cmp rK, #n` on a register other than the index, waiting for `lsr rK, rI, #s` before it (A32-W9: NSMBU's
        // `sub r0, r0, #7; lsr r1, r0, #1; cmp r1, #166; bhi`: rI <= (n << s) + 2^s - 1, a table of (n + 1) << s)
        let mut shifted: Option<(u32, u32)> = None;
        let sized = |table: u32, entries: u32| {
            let entries = Some(entries).filter(|&n| n >= 1 && n <= PIC_TABLE_MAX)?;
            let last = table.checked_add(entries * 4 - 1)?;
            (self.text.contains(table) && self.text.contains(last)).then_some((table, entries))
        };
        for back in 1..=PIC_TABLE_WINDOW {
            let Some(w) = address.checked_sub(back * 4).and_then(|at| self.text.read32(at)) else { break };
            let at = address - back * 4;
            if table.is_none() && w & 0x0FFF_0000 == 0x028F_0000 && operands.contains(&((w >> 12) & 0xF)) {
                table = Some(at.wrapping_add(8).wrapping_add((w & 0xFF).rotate_right((w >> 8 & 0xF) * 2)));
            } else if index.is_none() && (w & 0x0FFF_0FF0 == 0x01A0_0100 || w & 0x0FF0_0FF0 == 0x0790_0100) {
                index = Some(w & 0xF);
            } else if let (Some(table), Some(index), Some((register, limit))) = (table, index, arm::compare_immediate(w)) {
                if register != index {
                    shifted = shifted.or(Some((register, limit)));
                    continue;
                }
                return sized(table, limit.checked_add(1)?);
            } else if let (Some(table), Some(index), Some((register, limit))) = (table, index, shifted) {
                // `lsr rK, rI, #s` (mov rK, rI, lsr #s, s > 0) sets the compared register from the index
                let shift = (w >> 7) & 0x1F;
                if w & 0x0FEF_0070 == 0x01A0_0020 && (w >> 12) & 0xF == register && w & 0xF == index && shift > 0 {
                    return sized(table, limit.checked_add(1)?.checked_shl(shift)?);
                }
                if writes_register(w, index) || writes_register(w, register) {
                    break; // an older compare bounds an older value
                }
            } else if let (Some(_), Some(index)) = (table, index) {
                if writes_register(w, index) {
                    break; // an older compare bounds an older value of the index (`cmp r0, #0` before `sub r0, r0, #7`)
                }
            }
        }
        // the bound checked in another block (A32-W8: the SDK's MixContext::TsortInfo and zlib's inflate, `add r1,
        // pc, #k` a few instructions before): the table runs while its words are offsets to word-aligned places in the
        // text within 1 MiB, outside the table, and before the first case that follows it (code and padding read as
        // offsets land far away or inside the table: an A32 instruction word is 0xE....... for `always`)
        let (table, _) = (table?, index?);
        let (mut entries, mut first) = (0u32, u32::MAX);
        while entries < PIC_TABLE_MAX {
            let at = table.checked_add(entries * 4)?;
            if at >= first {
                break;
            }
            let target = self.text.read32(at).map(|o| table.wrapping_add(o));
            let case = |t: u32| {
                t & 3 == 0 && (t < table || t > at) && t.abs_diff(table) < 0x10_0000 && self.text.contains(t)
            };
            match target.filter(|&t| case(t)) {
                Some(t) if t > at => first = first.min(t),
                Some(_) => {}
                None => break,
            }
            entries += 1;
        }
        (entries >= 2).then_some((table, entries))
    }

    /// add pc, pc, rm lsl 2 jumps into a run of branches, default case first right after it
    fn branch_table(&mut self, address: u32, blocks: &mut Vec<u32>) {
        self.analysis.jump_tables += 1;
        let mut entry = address + 4;
        while let Some(word) = self.text.read32(entry) {
            match arm::decode(word, entry) {
                Instruction { condition: arm::ALWAYS, flow: Flow::Branch { link: false, .. } } => {
                    blocks.push(entry);
                    entry += 4;
                }
                _ => break,
            }
        }
    }

    /// ldr pc, [pc, rm lsl 2] loads its target from the addr table right after the default branch
    /// size comes from the cmp just b4 it, else from how far entries keep pointing into code
    fn address_table(&mut self, address: u32, index: u32, blocks: &mut Vec<u32>) {
        self.analysis.jump_tables += 1;
        let entries = address
            .checked_sub(4)
            .and_then(|previous| self.text.read32(previous))
            .and_then(arm::compare_immediate)
            .filter(|&(register, _)| register == index)
            .map(|(_, limit)| limit as usize + 1);
        let table = address + 8;
        for i in 0..entries.unwrap_or(256) {
            let slot = table + i as u32 * 4;
            let Some(target) = self.text.read32(slot) else { break };
            if !self.text.contains(target & !1) || !self.may_point(slot) {
                break;
            }
            self.mark(slot, 4, Byte::Literal);
            if target & 3 == 0 {
                blocks.push(target);
            } else {
                self.code_pointer(target, Source::Pointer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x0010_0000;

    fn analyze_words(words: &[u32]) -> Analysis {
        analyze(&program(words))
    }

    fn program(words: &[u32]) -> Program {
        Program {
            text: Segment { base: BASE, bytes: words.iter().flat_map(|w| w.to_le_bytes()).collect() },
            seeds: vec![(BASE, Source::Entry)],
            slots: None,
        }
    }

    #[test]
    fn follows_calls_and_marks_literals() {
        let analysis = analyze_words(&[
            0xEB00_0002, // bl 0x100010
            0xEF00_0000, // svc 0
            0xEAFF_FFFE, // b . (spins forever lol)
            0xDEAD_BEEF, // never reached
            0xE59F_0000, // ldr r0, [pc] (literal at 0x100018)
            0xE12F_FF1E, // bx lr
            0x0010_0000, // the literal
        ]);
        assert_eq!(analysis.functions.keys().copied().collect::<Vec<_>>(), [BASE, BASE + 0x10]);
        assert_eq!(analysis.functions[&BASE].labels, BTreeSet::from([BASE, BASE + 4, BASE + 8]));
        assert_eq!(analysis.functions[&(BASE + 0x10)].source, Source::Call);
        assert_eq!(analysis.count(Byte::Code), 5 * 4);
        assert_eq!(analysis.count(Byte::Literal), 4);
        assert_eq!(analysis.largest_gaps(BASE, 1), [(BASE + 0xC, 4)]);
        assert_eq!(analysis.svc_sites, 1);
    }

    /// far apart branches (like tail calls) make one func while it's small, as always
    /// past the limit each piece becomes its own func, the branch a tail call
    #[test]
    fn a_huge_chain_of_tail_calls_is_split_into_functions() {
        const SPACING: u32 = 2 * FAR;
        let chain = |links: u32, length: u32| {
            let mut words = vec![0u32; (links * SPACING / 4) as usize];
            for link in 0..links {
                let start = link * SPACING / 4;
                for i in 0..length {
                    words[(start + i) as usize] = 0xE1A0_0000; // mov r0, r0
                }
                words[(start + length) as usize] = if link + 1 == links {
                    0xE12F_FF1E // bx lr
                } else {
                    0xEA00_0000 | ((SPACING - length * 4 - 8) / 4) // b to the next piece
                };
            }
            analyze_words(&words)
        };
        let small = chain(3, 100);
        assert_eq!(small.functions.len(), 1);
        assert_eq!(small.functions[&BASE].instructions.len(), 3 * 101);
        let huge = chain(30, 400);
        assert_eq!(huge.functions.len(), 30);
        assert!(huge.functions.values().all(|f| f.instructions.len() == 401));
        assert!(huge.functions.values().skip(1).all(|f| f.source == Source::Call));
    }

    #[test]
    fn a_switch_table_leads_to_every_case() {
        let analysis = analyze_words(&[
            0xE350_0001, // cmp r0, 1
            0x908F_F100, // addls pc, pc, r0 lsl 2
            0xEA00_0002, // b default (0x100018)
            0xEA00_0002, // b case 0 (0x10001c)
            0xEA00_0002, // b case 1 (0x100020)
            0x0000_0000, // data between the table and the cases
            0xE12F_FF1E, // default
            0xE12F_FF1E, // case 0
            0xE12F_FF1E, // case 1
        ]);
        assert_eq!(analysis.jump_tables, 1);
        assert_eq!(analysis.count(Byte::Code), 8 * 4);
        let labels: Vec<_> = analysis.functions[&BASE].labels.iter().map(|l| l - BASE).collect();
        assert_eq!(labels, [0, 8, 0xC, 0x10, 0x18, 0x1C, 0x20]);
    }

    #[test]
    fn an_address_table_is_sized_by_its_compare() {
        let analysis = analyze_words(&[
            0xE350_0001, // cmp r0, 1
            0x979F_F100, // ldrls pc, [pc, r0 lsl 2]
            0xE12F_FF1E, // bx lr, the default case
            BASE + 0x14, // case 0
            BASE + 0x18, // case 1
            0xE12F_FF1E, // case 0
            0xE12F_FF1E, // case 1
        ]);
        assert_eq!(analysis.jump_tables, 1);
        assert_eq!(analysis.count(Byte::Literal), 8);
        assert_eq!(analysis.count(Byte::Code), 5 * 4);
    }

    #[test]
    fn blx_leads_into_thumb_code() {
        let analysis = analyze_words(&[
            0xFA00_0000, // blx 0x100008
            0xE12F_FF1E, // bx lr
            0x4770_2001, // movs r0, 1 then bx lr, in Thumb
        ]);
        let thumb = &analysis.functions[&(BASE + 8)];
        assert_eq!(thumb.mode, Mode::Thumb);
        assert_eq!(thumb.instructions, [BASE + 8, BASE + 10]);
    }

    #[test]
    fn pointer_seeds_become_functions() {
        let mut program = program(&[0xE12F_FF1E, 0x4770_4770, 0xE12F_FF1E]);
        program.seeds.extend([(BASE + 8, Source::Pointer), (BASE + 5, Source::Pointer)]);
        let analysis = analyze(&program);
        assert_eq!(analysis.functions[&(BASE + 8)].source, Source::Pointer);
        assert_eq!(analysis.functions[&(BASE + 4)].mode, Mode::Thumb);
    }

    #[test]
    fn with_slots_only_relocated_literals_are_pointers() {
        let words = [
            0xE59F_0000, // ldr r0, [pc] (literal at 0x100008)
            0xE12F_FF1E, // bx lr
            BASE + 0xC,  // looks like a code address
            0xE12F_FF1E, // bx lr
        ];
        assert_eq!(analyze_words(&words).functions[&(BASE + 0xC)].source, Source::Pointer);
        let mut program = program(&words);
        program.slots = Some(BTreeSet::new());
        // the code's still there for the scan, just not via the literal
        assert_eq!(analyze(&program).functions[&(BASE + 0xC)].source, Source::Scan);
    }

    /// unreached code still becomes funcs where a gap starts w/ an instruction or a push saves regs, data doesn't
    #[test]
    fn gaps_are_scanned_for_functions() {
        let analysis = analyze_words(&[
            0xE12F_FF1E, // bx lr, the entry
            0xE3A0_0001, // mov r0, #1, the start of a gap
            0xE12F_FF1E, // bx lr
            0x1234_5678, // data
            0xE92D_4010, // push {r4, lr}
            0xE8BD_8010, // pop {r4, pc}
        ]);
        assert_eq!(analysis.functions[&(BASE + 4)].source, Source::Scan);
        assert_eq!(analysis.functions[&(BASE + 16)].source, Source::Scan);
        assert!(!analysis.functions.contains_key(&(BASE + 12)));
    }

    /// a mostly conditional guess isn't compiler ARM, so no func, its bytes aren't code and its call goes nowhere
    #[test]
    fn a_guess_that_is_not_code_leads_nowhere() {
        let mut words = vec![0xE12F_FF1E]; // bx lr, the entry
        let garbage = 1;
        for i in 0..24u32 {
            words.push((i % 14) << 28 | 0x0081_0002); // add<cond> r0, r1, r2
        }
        // blne to the bx lr after the garbage
        let call = garbage + 10;
        let after = garbage + 24;
        words[call] = 0x1B00_0000 | (after - call - 2) as u32;
        words.push(0xE12F_FF1E);
        let mut program = program(&words);
        program.seeds.push((BASE + 4 * garbage as u32, Source::Pointer));
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.keys().copied().collect::<Vec<_>>(), [BASE]);
        assert_eq!(analysis.count(Byte::Code), 4);
    }

    /// text read as Thumb has no push, branch, call or ret, so no func
    #[test]
    fn text_taken_for_thumb_is_no_function() {
        let text = b"abcdefghijklmnopqrstuvwxyzabcdefghijklmn";
        let mut words = vec![0xE12F_FF1E]; // bx lr, the entry
        words.extend(text.chunks(4).map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap())));
        let mut program = program(&words);
        program.seeds.push((BASE + 4 + 1, Source::Pointer));
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.keys().copied().collect::<Vec<_>>(), [BASE]);
    }

    /// a guess hitting held code stops there (it becomes a label of that func), and a guess into the middle of it is no func, no copying
    #[test]
    fn guesses_join_code_instead_of_copying_it() {
        let mut program = program(&[
            0xEB00_0002, // bl 0x100010, the entry
            0xE12F_FF1E, // bx lr
            0xE3A0_0001, // mov r0, 1, a guess
            0xEA00_0000, // b 0x100014, into the called function
            0xE3A0_2003, // mov r2, 3, the called function
            0xE3A0_3004, // mov r3, 4
            0xE12F_FF1E, // bx lr
        ]);
        program.seeds.extend([(BASE + 8, Source::Pointer), (BASE + 0x14, Source::Pointer)]);
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.keys().copied().collect::<Vec<_>>(), [BASE, BASE + 8, BASE + 0x10]);
        assert_eq!(analysis.functions[&(BASE + 8)].instructions, [BASE + 8, BASE + 0xC]);
        assert!(analysis.functions[&(BASE + 0x10)].labels.contains(&(BASE + 0x14)));
    }

    /// a pointer into the middle of held code (where it falls thru) becomes a label of that func, so the host can go on there if it's real
    #[test]
    fn a_pointer_into_held_code_becomes_a_label() {
        let mut program = program(&[
            0xEB00_0000, // bl 0x100008, the entry
            0xE12F_FF1E, // bx lr
            0xE3A0_2000, // mov r2, 0, the called function, falling through
            0xE3A0_0001, // mov r0, 1, where a vtable points
            0xE12F_FF1E, // bx lr
        ]);
        program.seeds.push((BASE + 0xC, Source::Pointer));
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.keys().copied().collect::<Vec<_>>(), [BASE, BASE + 8]);
        assert!(analysis.functions[&(BASE + 8)].labels.contains(&(BASE + 0xC)));
    }

    /// a huge chain of near tail calls w/ vtables pointing at the links splits at the links, like when each pointer made its own func
    #[test]
    fn a_huge_near_chain_splits_where_pointers_point() {
        let (links, length, spacing) = (30u32, 400u32, 0x1000u32);
        let mut words = vec![0u32; (links * spacing / 4) as usize];
        for link in 0..links {
            let start = (link * spacing / 4) as usize;
            for i in 0..length as usize {
                words[start + i] = 0xE1A0_0000; // mov r0, r0
            }
            words[start + length as usize] =
                if link + 1 == links { 0xE12F_FF1E } else { 0xEA00_0000 | ((spacing - length * 4 - 8) / 4) };
        }
        let mut program = program(&words);
        program.seeds.extend((1..links).map(|link| (BASE + link * spacing, Source::Pointer)));
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.len(), links as usize);
        assert!(analysis.functions.values().all(|f| f.instructions.len() == length as usize + 1));
    }

    /// Switch32 follows clang's PIC jump table to every case and marks the table as data; Ctr doesn't know it
    #[test]
    fn switch32_follows_a_pic_jump_table() {
        let program = program(&[
            0xE350_0002, // cmp r0, #2
            0x8A00_0007, // bhi 0x100028
            0xE1A0_1100, // lsl r1, r0, #2
            0xE28F_2008, // add r2, pc, #8 (table at 0x10001c)
            0xE791_1002, // ldr r1, [r1, r2]
            0xE081_F002, // add pc, r1, r2
            0x0000_0000, // padding
            0x0000_0010, // case 0: 0x10002c
            0x0000_0014, // case 1: 0x100030
            0x0000_0018, // case 2: 0x100034
            0xE12F_FF1E, // default: bx lr
            0xE3A0_0001, // mov r0, #1
            0xE3A0_0002, // mov r0, #2
            0xE12F_FF1E, // bx lr
        ]);
        let switch = analyze_for(&program, Target::Switch32);
        assert_eq!(switch.jump_tables, 1);
        assert_eq!(switch.indirect_sites, 0);
        let labels: Vec<_> = switch.functions[&BASE].labels.iter().map(|l| l - BASE).collect();
        assert_eq!(labels, [0, 0x28, 0x2C, 0x30, 0x34]);
        assert_eq!(switch.count(Byte::Literal), 12);
        assert_eq!(switch.functions.len(), 1);
        let ctr = analyze_for(&program, Target::Ctr);
        assert_eq!((ctr.jump_tables, ctr.indirect_sites), (0, 1));
        // `ldr rX, [rT, rI, lsl #2]` indexes the same way
        let mut words = program.text.bytes.clone();
        words[8..12].copy_from_slice(&0xE1A0_0000u32.to_le_bytes()); // nop
        words[16..20].copy_from_slice(&0xE792_1100u32.to_le_bytes()); // ldr r1, [r2, r0, lsl #2]
        let program = Program { text: Segment { base: BASE, bytes: words }, ..program };
        assert_eq!(analyze_for(&program, Target::Switch32).jump_tables, 1);
    }

    /// Switch32: a PIC jump table whose bound is checked in another block (no `cmp` in the window: the SDK's
    /// MixContext::TsortInfo) runs up to its first case (A32-W8)
    #[test]
    fn switch32_pic_table_bounded_by_its_first_case() {
        let program = program(&[
            0xE352_0002, // cmp r2, #2 (not the index: no bound for the table in the window)
            0x8A00_000A, // bhi 0x100034 (bx lr)
            0xEA00_0000, // b 0x100010
            0xE12F_FF1E, // bx lr (never reached)
            0xE28F_100C, // 0x100010: add r1, pc, #12 (table at 0x100024)
            0xE1A0_0100, // lsl r0, r0, #2
            0xE59D_5008, // ldr r5, [sp, #8]
            0xE790_0001, // ldr r0, [r0, r1]
            0xE080_F001, // add pc, r0, r1
            0x0000_000C, // case 0: 0x100030
            0x0000_0010, // case 1: 0x100034
            0x0000_0014, // case 2: 0x100038
            0xE3A0_0001, // 0x100030: mov r0, #1
            0xE12F_FF1E, // bx lr
            0xE3A0_0002, // mov r0, #2
            0xE12F_FF1E, // bx lr
        ]);
        let switch = analyze_for(&program, Target::Switch32);
        assert_eq!((switch.jump_tables, switch.indirect_sites), (1, 0));
        let labels: Vec<_> = switch.functions[&BASE].labels.iter().map(|l| l - BASE).collect();
        for case in [0x30, 0x34, 0x38] {
            assert!(labels.contains(&case), "case {case:#x} in {labels:x?}");
        }
        assert_eq!(analyze_for(&program, Target::Ctr).jump_tables, 0);
        // a padding word between the table and its first case (zlib's inflate in the SDK)
        let padded = super::tests::program(&[
            0xE352_0002, // cmp r2, #2
            0x8A00_000B, // bhi 0x100038 (bx lr)
            0xEA00_0000, // b 0x100010
            0xE12F_FF1E, // bx lr
            0xE28F_100C, // 0x100010: add r1, pc, #12 (table at 0x100024)
            0xE1A0_0100, // lsl r0, r0, #2
            0xE59D_5008, // ldr r5, [sp, #8]
            0xE790_0001, // ldr r0, [r0, r1]
            0xE080_F001, // add pc, r0, r1
            0x0000_0010, // case 0: 0x100034
            0x0000_0014, // case 1: 0x100038
            0x0000_0018, // case 2: 0x10003c
            0x0000_0000, // padding
            0xE3A0_0001, // 0x100034: mov r0, #1
            0xE12F_FF1E, // bx lr
            0xE3A0_0002, // mov r0, #2
            0xE12F_FF1E, // bx lr
        ]);
        let switch = analyze_for(&padded, Target::Switch32);
        assert_eq!((switch.jump_tables, switch.indirect_sites), (1, 0), "padded table");
    }

    /// Switch32: a PIC jump table bounded through a shifted copy of its index (`lsr r1, r0, #1; cmp r1, #n`: NSMBU's
    /// 334-case switch was read as 1 case off an older `cmp r0, #0`, A32-W9); an older compare on the index before it
    /// was changed does not bound it
    #[test]
    fn switch32_pic_table_bounded_through_a_shifted_index() {
        let program = program(&[
            0xE350_0000, // cmp r0, #0 (an older value of the index)
            0x0A00_0007, // beq 0x100028
            0xE240_0007, // sub r0, r0, #7
            0xE1A0_10A0, // lsr r1, r0, #1
            0xE351_0001, // cmp r1, #1: r0 <= 3, four entries
            0x8A00_0003, // bhi 0x100028
            0xE1A0_0100, // lsl r0, r0, #2
            0xE28F_1008, // add r1, pc, #8 (table at 0x10002c)
            0xE790_0001, // ldr r0, [r0, r1]
            0xE080_F001, // add pc, r0, r1
            0xE12F_FF1E, // 0x100028: bx lr
            0x0000_0014, // case 0: 0x100040
            0x0000_001C, // case 1: 0x100048
            0x0000_0024, // case 2: 0x100050
            0x0000_002C, // case 3: 0x100058
            0x0000_0034, // padding that reads as an offset (0x100060): not a case
            0xE3A0_0001, // 0x100040: mov r0, #1
            0xE12F_FF1E, // bx lr
            0xE3A0_0002, // mov r0, #2
            0xE12F_FF1E, // bx lr
            0xE3A0_0003, // mov r0, #3
            0xE12F_FF1E, // bx lr
            0xE3A0_0004, // mov r0, #4
            0xE12F_FF1E, // bx lr
            0xE3A0_0005, // 0x100060: mov r0, #5 (no case leads here)
            0xE12F_FF1E, // bx lr
        ]);
        let switch = analyze_for(&program, Target::Switch32);
        assert_eq!((switch.jump_tables, switch.indirect_sites), (1, 0));
        let labels: Vec<_> = switch.functions[&BASE].labels.iter().map(|l| l - BASE).collect();
        for case in [0x40, 0x48, 0x50, 0x58] {
            assert!(labels.contains(&case), "case {case:#x} in {labels:x?}");
        }
        assert!(!labels.contains(&0x60), "the padding is not a case: {labels:x?}");
        assert!(super::writes_register(0xE240_0007, 0) && !super::writes_register(0xE351_0001, 1));
        assert!(super::writes_register(0xEB00_0000, 0) && !super::writes_register(0xEB00_0000, 4));
    }

    /// Switch32 takes `mov lr, pc` then b / bx as a call: the code after it is the same func, the target its own
    #[test]
    fn switch32_takes_mov_lr_pc_as_a_call() {
        let program = program(&[
            0xE92D_4010, // push {r4, lr}
            0xE1A0_E00F, // mov lr, pc
            0xEA00_0003, // b 0x10001c
            0xE3A0_0005, // mov r0, #5
            0xE1A0_E00F, // mov lr, pc
            0xE12F_FF13, // bx r3
            0xE8BD_8010, // pop {r4, pc}
            0xE3A0_1001, // mov r1, #1, the called func
            0xE12F_FF1E, // bx lr
        ]);
        let switch = analyze_for(&program, Target::Switch32);
        assert_eq!(switch.functions.keys().copied().collect::<Vec<_>>(), [BASE, BASE + 0x1C]);
        assert_eq!(switch.functions[&(BASE + 0x1C)].source, Source::Call);
        let entry = &switch.functions[&BASE];
        assert_eq!(entry.instructions, (0..7).map(|i| BASE + 4 * i).collect::<Vec<_>>());
        assert_eq!(entry.labels, BTreeSet::from([BASE, BASE + 0xC, BASE + 0x18]));
        assert_eq!(switch.indirect_sites, 1);
        let ctr = analyze_for(&program, Target::Ctr);
        assert_eq!(ctr.functions[&BASE].instructions, [BASE, BASE + 4, BASE + 8, BASE + 0x1C, BASE + 0x20]);
    }

    /// a huge guessed func splits into pieces w/o losing code, same as one the entry leads to
    #[test]
    fn a_huge_guess_splits_without_losing_code() {
        const SPACING: u32 = 2 * FAR;
        let (links, length) = (30, 400);
        let mut words = vec![0xE12F_FF1E]; // bx lr, the entry
        let start = words.len();
        words.resize(start + (links * SPACING / 4) as usize, 0);
        for link in 0..links {
            let piece = start + (link * SPACING / 4) as usize;
            for i in 0..length {
                words[piece + i as usize] = 0xE1A0_0000; // mov r0, r0
            }
            words[piece + length as usize] =
                if link + 1 == links { 0xE12F_FF1E } else { 0xEA00_0000 | ((SPACING - length * 4 - 8) / 4) };
        }
        let mut program = program(&words);
        program.seeds.push((BASE + 4, Source::Pointer));
        let analysis = analyze(&program);
        assert_eq!(analysis.functions.len(), 1 + links as usize);
        assert!(analysis.functions.values().skip(1).all(|f| f.instructions.len() == length as usize + 1));
    }
}
