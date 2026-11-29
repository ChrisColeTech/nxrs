//! ldr:ro: the CRO loader (3dbrew `RO Services`, Azahar `ldr_ro.cpp`). Initialize maps the CRS
//! (the static module describing the exe), LoadCRO maps a CRO at the address the title chose,
//! rebases and links it (`cro.rs`), puts it on the module list, fixes it, and writes the load
//! address into the generated module's `base` variable (`place_module`) so its recompiled code
//! runs there. UnloadCRO undoes all of it.
//!
//! Mapping: the kernel aliases the title's buffer pages at the mapping address. Guest memory here
//! is one flat reservation (host reads and writes go to `base + address`, not through the page
//! tables), so an alias cannot share pages; the buffer is copied to the mapping address (mapped
//! read-only, as RO maps it) and the module's bytes are copied back into the buffer at unload.
//! While loaded, the title only touches the module through the mapping (the buffer belongs to RO).

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use crate::services::cro::{self, Cro, Guest};
use runtime3ds::dispatch::Library;
use runtime3ds::mem::{Kind, Memory, Perm, State};
use runtime3ds::Process3ds;

pub const INITIALIZE: u32 = 0x0001;
pub const LOAD_CRR: u32 = 0x0002;
pub const UNLOAD_CRR: u32 = 0x0003;
pub const LOAD_CRO: u32 = 0x0004;
pub const UNLOAD_CRO: u32 = 0x0005;
pub const LINK_CRO: u32 = 0x0006;
pub const UNLINK_CRO: u32 = 0x0007;
pub const SHUTDOWN: u32 = 0x0008;
pub const LOAD_CRO_NEW: u32 = 0x0009;

const PAGE_MASK: u32 = 0xFFF;
/// the process image region mappings must sit in (Azahar PROCESS_IMAGE_VADDR..._END)
const IMAGE_START: u32 = 0x0010_0000;
const IMAGE_END: u32 = 0x0400_0000;

const ERROR_ALREADY_INITIALIZED: u32 = 0xD961_2FF9;
const ERROR_NOT_INITIALIZED: u32 = 0xD961_2FF8;
const ERROR_MISALIGNED_ADDRESS: u32 = 0xD901_2FF1;
const ERROR_MISALIGNED_SIZE: u32 = 0xD901_2FF2;
const ERROR_ILLEGAL_ADDRESS: u32 = 0xE161_2C0F;
const ERROR_NOT_LOADED: u32 = 0xD8A1_2C0D;
const ERROR_INVALID_MEMORY_STATE: u32 = 0xD8A1_2C08;
/// LoadCRO's reserved word was not zero (description 29, Internal, Usage)
const ERROR_ZERO_NOT_ZERO: u32 = 0xE161_2C1D;

/// one mapped module: where it is, the title's buffer behind it, how much is mapped now
#[derive(Debug, Clone, Copy)]
pub struct Mapping {
    pub address: u32,
    pub buffer: u32,
    pub size: u32,
}

/// the RO client state (one session per process in practice)
#[derive(Debug, Default)]
pub struct RoState {
    pub crs: Option<Mapping>,
    pub cros: Vec<Mapping>,
}

/// guest memory for the helper: RO is privileged, so it writes the read-only mapping too;
/// addresses nothing maps are dropped (a bad relocation must not take the host down)
struct Privileged<'m>(&'m Memory);

impl Guest for Privileged<'_> {
    fn read8(&self, address: u32) -> u8 {
        self.0.read8(address)
    }
    fn read32(&self, address: u32) -> u32 {
        self.0.read32(address)
    }
    fn write8(&self, address: u32, value: u8) {
        if self.0.query(address).state != State::Free {
            self.0.load_bytes(address, &[value]);
        }
    }
    fn write32(&self, address: u32, value: u32) {
        if self.0.query(address).state != State::Free && self.0.query(address + 3).state != State::Free {
            self.0.load_bytes(address, &value.to_le_bytes());
        }
    }
}

/// writes a module's load address where the generated code reads it; says whether the module exists
pub fn place_module(library: &mut Library, name: &str, base: u32) -> bool {
    match library.module_index(name) {
        Some(index) => {
            library.place(index, base);
            // 3DS-MOON4 diagnostics: RUNTIME3DS_INTERP_CRO=<name,name> runs the named modules'
            // functions in the interpreter (their recompiled code goes stale), a differential of
            // the module's translated code against the interpreter, and with RUNTIME3DS_TRACE an
            // instruction trace of it; `name:lo-hi` (module offsets, hex) takes only the functions
            // starting there, to bisect a module function by function
            for item in std::env::var("RUNTIME3DS_INTERP_CRO").unwrap_or_default().split(',') {
                let (module, range) = item.trim().split_once(':').unwrap_or((item.trim(), "0-1000000"));
                let hex = |text: &str| u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok();
                let Some((lo, hi)) = range.split_once('-').and_then(|(lo, hi)| Some((hex(lo)?, hex(hi)?))) else {
                    continue;
                };
                if module == name {
                    library.force_stale(index + 1, base, base.wrapping_add(lo), base.wrapping_add(hi));
                }
            }
            true
        }
        None => false,
    }
}

/// the shared checks of Initialize and LoadCRO (alignment, buffer state, the image region)
fn check_mapping(memory: &Memory, buffer: u32, address: u32, size: u32) -> Result<(), u32> {
    if buffer & PAGE_MASK != 0 || address & PAGE_MASK != 0 {
        return Err(ERROR_MISALIGNED_ADDRESS);
    }
    if size & PAGE_MASK != 0 {
        return Err(ERROR_MISALIGNED_SIZE);
    }
    let info = memory.query(buffer);
    let buffer_end = u64::from(info.base) + u64::from(info.size);
    if info.perm != Perm::Rw || buffer_end < u64::from(buffer) + u64::from(size) {
        return Err(ERROR_INVALID_MEMORY_STATE);
    }
    if address < IMAGE_START || u64::from(address) + u64::from(size) > u64::from(IMAGE_END) {
        return Err(ERROR_ILLEGAL_ADDRESS);
    }
    Ok(())
}

/// maps `size` bytes at `address` read-only and copies the buffer there
fn map_copy(memory: &Memory, mapping: Mapping) -> Result<(), String> {
    let mut bytes = vec![0u8; mapping.size as usize];
    memory.read_bytes(mapping.buffer, &mut bytes);
    memory.map(mapping.address, mapping.size, Perm::R, State::AliasCode, Kind::Exe)?;
    memory.load_bytes(mapping.address, &bytes);
    Ok(())
}

/// LoadCRO's crop to the fixed size: the tail past the fix goes back to the title and only what
/// the module keeps stays mapped. On the hardware the buffer and the module are one memory (the
/// mapping aliases it, Azahar `MapBackingMemoryToBase`), so the tail the title gets back holds
/// what rebase and link wrote there: .data's relocated image, which the title then copies to its
/// .data buffer. `map_copy` makes them two memories, so the tail is written back to the buffer
/// first (3DS-MOON4, C-37: SequencePlayer's .data image sits past its fix at 0x29000, its handler
/// table came out of the buffer unrelocated, and handler 0x5d was a jump to 0)
pub fn crop(memory: &Memory, mapping: Mapping, fixed: u32) -> Result<Mapping, String> {
    let mut tail = vec![0u8; mapping.size.saturating_sub(fixed) as usize];
    memory.read_bytes(mapping.address.wrapping_add(fixed), &mut tail);
    memory.write_bytes(mapping.buffer.wrapping_add(fixed), &tail);
    memory.unmap(mapping.address, mapping.size)?;
    memory.map(mapping.address, fixed, Perm::R, State::AliasCode, Kind::Exe)?;
    Ok(Mapping { size: fixed, ..mapping })
}

/// copies the mapped bytes back into the buffer and unmaps
fn unmap_copy(memory: &Memory, mapping: Mapping) -> Result<(), String> {
    let mut bytes = vec![0u8; mapping.size as usize];
    memory.read_bytes(mapping.address, &mut bytes);
    memory.write_bytes(mapping.buffer, &bytes);
    memory.unmap(mapping.address, mapping.size)
}

fn command_name(cmd: u32) -> &'static str {
    match cmd {
        INITIALIZE => "Initialize",
        LOAD_CRR => "LoadCRR",
        UNLOAD_CRR => "UnloadCRR",
        LOAD_CRO => "LoadCRO",
        LOAD_CRO_NEW => "LoadCRO_New",
        UNLOAD_CRO => "UnloadCRO",
        LINK_CRO => "LinkCRO",
        UNLINK_CRO => "UnlinkCRO",
        SHUTDOWN => "Shutdown",
        _ => "an unknown command",
    }
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    let mut state = host.state.lock().unwrap();
    let ro = &mut state.ro;
    let memory = &*process.memory;
    let g = Privileged(memory);
    let p = |i: usize| request.word(i);
    let result: Result<Vec<u32>, u32> = match request.cmd {
        INITIALIZE => initialize(host, memory, &g, ro, p(0), p(1), p(2)),
        // the CRR lists the hashes of the CROs the title may load; RO checks a CRO's hash
        // against it, which the recompiled code needs nothing from (Azahar does not either)
        LOAD_CRR | UNLOAD_CRR => Ok(vec![]),
        LOAD_CRO | LOAD_CRO_NEW => {
            let args = LoadArgs {
                buffer: p(0),
                address: p(1),
                size: p(2),
                data: p(3),
                zero: p(4),
                data_size: p(5),
                bss: p(6),
                bss_size: p(7),
                auto_link: p(8) & 0xFF != 0,
                fix_level: p(9),
            };
            load(host, process, &g, ro, &args, request.cmd == LOAD_CRO_NEW)
        }
        UNLOAD_CRO => unload(host, process, &g, ro, p(0)),
        LINK_CRO | UNLINK_CRO => {
            let crs = ro.crs.map(|m| m.address);
            match crs {
                None => Err(ERROR_NOT_INITIALIZED),
                Some(_) if p(0) & PAGE_MASK != 0 => Err(ERROR_MISALIGNED_ADDRESS),
                Some(crs) => {
                    let module = Cro::new(&g, p(0));
                    if !module.is_loaded() {
                        Err(ERROR_NOT_LOADED)
                    } else if request.cmd == LINK_CRO {
                        module.link(crs, false).map(|()| vec![])
                    } else {
                        module.unlink(crs).map(|()| vec![])
                    }
                }
            }
        }
        SHUTDOWN => match ro.crs.take() {
            None => Err(ERROR_NOT_INITIALIZED),
            Some(mapping) => {
                Cro::new(&g, mapping.address).unrebase(true);
                if let Err(why) = unmap_copy(memory, mapping) {
                    host.gap(format!("ldr:ro: Shutdown could not unmap the CRS: {why}"));
                }
                Ok(vec![])
            }
        },
        other => {
            host.gap(format!("ldr:ro: command {other:#06x} is not an RO command"));
            Err(R_INVALID_CMD)
        }
    };
    match result {
        Ok(mut words) => {
            words.insert(0, R_OK);
            Reply::new(words, 0)
        }
        Err(code) => {
            host.gap(format!("ldr:ro: {} ({:#06x}) failed {code:#010x}", command_name(request.cmd), request.cmd));
            // LoadCRO answers its size word even on failure
            let words = if matches!(request.cmd, LOAD_CRO | LOAD_CRO_NEW) { vec![code, 0] } else { vec![code] };
            Reply::new(words, 0)
        }
    }
}

fn initialize(host: &Host, memory: &Memory, g: &Privileged, ro: &mut RoState, buffer: u32, size: u32, address: u32) -> Result<Vec<u32>, u32> {
    if ro.crs.is_some() {
        return Err(ERROR_ALREADY_INITIALIZED);
    }
    if size < cro::HEADER_SIZE {
        return Err(cro::ERROR_BUFFER_TOO_SMALL);
    }
    check_mapping(memory, buffer, address, size)?;
    let mapping = Mapping { address, buffer, size };
    if let Err(why) = map_copy(memory, mapping) {
        host.gap(format!("ldr:ro: Initialize could not map the CRS at {address:#x}: {why}"));
        return Err(ERROR_INVALID_MEMORY_STATE);
    }
    let crs = Cro::new(g, address);
    crs.init_crs();
    if let Err(code) = crs.rebase(0, size, 0, 0, 0, 0, true) {
        let _ = unmap_copy(memory, mapping);
        return Err(code);
    }
    host.say(format!("ldr:ro: CRS at {address:#x} ({size:#x} bytes, from {buffer:#x})"));
    ro.crs = Some(mapping);
    Ok(vec![])
}

struct LoadArgs {
    buffer: u32,
    address: u32,
    size: u32,
    data: u32,
    zero: u32,
    data_size: u32,
    bss: u32,
    bss_size: u32,
    auto_link: bool,
    fix_level: u32,
}

fn load(host: &Host, process: &Process3ds, g: &Privileged, ro: &mut RoState, a: &LoadArgs, on_load_fix: bool) -> Result<Vec<u32>, u32> {
    let memory = &*process.memory;
    let crs = ro.crs.ok_or(ERROR_NOT_INITIALIZED)?.address;
    if a.size < cro::HEADER_SIZE {
        return Err(cro::ERROR_BUFFER_TOO_SMALL);
    }
    check_mapping(memory, a.buffer, a.address, a.size)?;
    if a.zero != 0 {
        return Err(ERROR_ZERO_NOT_ZERO);
    }
    let mapping = Mapping { address: a.address, buffer: a.buffer, size: a.size };
    if let Err(why) = map_copy(memory, mapping) {
        host.gap(format!("ldr:ro: LoadCRO could not map {:#x}: {why}", a.address));
        return Err(ERROR_INVALID_MEMORY_STATE);
    }
    let module = Cro::new(g, a.address);
    let steps = module
        .rebase(crs, a.size, a.data, a.data_size, a.bss, a.bss_size, false)
        .and_then(|()| module.link(crs, on_load_fix));
    if let Err(code) = steps {
        let _ = unmap_copy(memory, mapping);
        return Err(code);
    }
    module.register(crs, a.auto_link);
    let fixed = module.fix(a.fix_level);
    let mut kept = mapping;
    if fixed < a.size {
        match crop(memory, mapping, fixed) {
            Ok(cropped) => kept = cropped,
            Err(why) => host.gap(format!("ldr:ro: could not crop {:#x} to {fixed:#x}: {why}", a.address)),
        }
        memory.populate(a.address, kept.size);
    }
    ro.cros.push(kept);
    let name = module.module_name();
    let placed = place_module(&mut process.library.lock().unwrap(), &name, a.address);
    let (code, code_size) = module.code();
    host.say(format!(
        "ldr:ro: CRO {name:?} at {:#x} (code {code:#x}+{code_size:#x}, data {:#x}, bss {:#x}), fixed {fixed:#x} level {}, auto-link {}, {} relocations skipped, {}",
        a.address,
        a.data,
        a.bss,
        a.fix_level,
        a.auto_link,
        module.skipped.get(),
        if placed { "recompiled code placed" } else { "no recompiled code (interpreter)" }
    ));
    if !placed {
        host.gap(format!("ldr:ro: CRO {name:?} has no recompiled module"));
    }
    // 3DS-MOON3: every loaded module's imports still unresolved after this load (a later
    // module's load resolves an earlier one's), so a call into the on-unresolved handler or a
    // null slot can be traced to the import it missed
    // (the CRS's imports of modules not loaded stay unresolved by design: not listed)
    for loaded in ro.cros.iter().map(|m| m.address) {
        let other = Cro::new(g, loaded);
        let missing = other.unresolved_imports();
        if !missing.is_empty() {
            let shown: Vec<&str> = missing.iter().take(8).map(String::as_str).collect();
            host.say(format!(
                "ldr:ro: after {name:?}: {:?} has {} unresolved imports: {}",
                other.module_name(),
                missing.len(),
                shown.join(", ")
            ));
        }
    }
    Ok(vec![fixed])
}

fn unload(host: &Host, process: &Process3ds, g: &Privileged, ro: &mut RoState, address: u32) -> Result<Vec<u32>, u32> {
    let memory = &*process.memory;
    let crs = ro.crs.ok_or(ERROR_NOT_INITIALIZED)?.address;
    if address & PAGE_MASK != 0 {
        return Err(ERROR_MISALIGNED_ADDRESS);
    }
    let module = Cro::new(g, address);
    let Some(index) = ro.cros.iter().position(|m| m.address == address).filter(|_| module.is_loaded()) else {
        return Err(ERROR_NOT_LOADED);
    };
    let name = module.module_name();
    module.unregister(crs);
    module.unlink(crs)?;
    if !module.is_fixed() {
        module.clear_relocations()?;
    }
    module.unrebase(false);
    let mapping = ro.cros.remove(index);
    place_module(&mut process.library.lock().unwrap(), &name, 0);
    if let Err(why) = unmap_copy(memory, mapping) {
        host.gap(format!("ldr:ro: UnloadCRO could not unmap {address:#x}: {why}"));
    }
    host.say(format!("ldr:ro: CRO {name:?} unloaded from {address:#x}"));
    Ok(vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the fix's tail goes back to the title with what was written into the module there (C-37:
    /// SequencePlayer's .data image at 0x2b4dc, past its fix at 0x29000, relocated in the module;
    /// the title copies .data out of its buffer). Before 3DS-MOON4 the buffer kept the file's
    /// zeros: Moon's handler table[0x5d] at 0x803ff88 read 0 and the opening jumped to 0
    #[test]
    fn the_cropped_tail_goes_back_to_the_buffer_with_the_modules_bytes() {
        let memory = Memory::new().unwrap();
        let (buffer, address, size) = (0x0800_0000u32, 0x0060_0000u32, 0x3000u32);
        memory.map(buffer, size, Perm::Rw, State::Private, Kind::Heap).unwrap();
        memory.write_bytes(buffer + 0x2654, &0u32.to_le_bytes());
        memory.write_bytes(buffer + 0x0100, &0x1111_1111u32.to_le_bytes());
        let mapping = Mapping { address, buffer, size };
        map_copy(&memory, mapping).unwrap();
        // what the internal relocation writes into .data's image in the module (Moon's slot)
        memory.load_bytes(address + 0x2654, &0x006C_25FCu32.to_le_bytes());
        let kept = crop(&memory, mapping, 0x2000).unwrap();
        assert_eq!(kept.size, 0x2000);
        assert_eq!(memory.read32(buffer + 0x2654), 0x006C_25FC, "the tail holds the relocated word");
        assert_eq!(memory.query(address).size, 0x2000, "the module keeps only its fixed part");
        assert_eq!(memory.query(address + 0x2000).state, State::Free, "the tail is unmapped");
        assert_eq!(memory.read32(address + 0x100), 0x1111_1111, "the kept part is the module's");
    }
}
