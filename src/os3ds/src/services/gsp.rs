//! gsp::Gpu: the handshake, the shared memory and the GX command queue (3dbrew `GSPGPU`,
//! `GSP Shared Memory`, `GX Shared Memory`). `RegisterInterruptRelayQueue` returns a real shared
//! block and the client index; the frame clock pushes VBlank0/VBlank1 into the client's interrupt
//! queue and applies the shared framebuffer info to the LCDs. GX commands run for real: DMA (a
//! copy, then DMA), memory fill (the fill, then PSC0/PSC1), and through gpu3ds (3DS-W4) process
//! command list (P3D per finalize), display transfer and texture copy (PPF). Register writes go
//! to gpu3ds's external register file (the LCD framebuffer registers among them).

use crate::hle::{push_interrupt, Host, Reply, Request, SharedKind, CLIENT_ID, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;

pub const WRITE_HW_REGS: u32 = 0x0001;
pub const WRITE_HW_REGS_WITH_MASK: u32 = 0x0002;
pub const WRITE_HW_REG_REPEAT: u32 = 0x0003;
pub const READ_HW_REGS: u32 = 0x0004;
pub const SET_BUFFER_SWAP: u32 = 0x0005;
pub const FLUSH_DATA_CACHE: u32 = 0x0008;
pub const INVALIDATE_DATA_CACHE: u32 = 0x0009;
pub const SET_LCD_FORCE_BLACK: u32 = 0x000B;
pub const TRIGGER_CMD_REQ_QUEUE: u32 = 0x000C;
pub const SET_AXI_CONFIG_QOS_MODE: u32 = 0x0010;
pub const REGISTER_INTERRUPT_RELAY_QUEUE: u32 = 0x0013;
pub const UNREGISTER_INTERRUPT_RELAY_QUEUE: u32 = 0x0014;
pub const ACQUIRE_RIGHT: u32 = 0x0016;
pub const RELEASE_RIGHT: u32 = 0x0017;
pub const IMPORT_DISPLAY_CAPTURE_INFO: u32 = 0x0018;
pub const SAVE_VRAM_SYS_AREA: u32 = 0x0019;
pub const RESTORE_VRAM_SYS_AREA: u32 = 0x001A;
pub const SET_INTERNAL_PRIORITIES: u32 = 0x001E;
pub const STORE_DATA_CACHE: u32 = 0x001F;

pub const SHARED_SIZE: u32 = 0x1000;
/// the command queue's offset for this client (shared base + 0x800 + client * 0x200)
pub const COMMAND_QUEUE: u32 = 0x800 + CLIENT_ID * 0x200;
/// the queue holds 15 commands of 0x20 bytes from +0x20
pub const QUEUE_COMMANDS: u32 = 15;
/// the framebuffer info blocks: top at +0x200, bottom at +0x240 (client * 0x80)
pub const FRAMEBUFFER_INFO: u32 = 0x200 + CLIENT_ID * 0x80;
/// 3dbrew: RegisterInterruptRelayQueue's result for the first client (success level)
pub const R_FIRST_INITIALIZATION: u32 = 0x2A07;

/// GSP interrupt ids
pub const IRQ_PSC0: u8 = 0;
pub const IRQ_PSC1: u8 = 1;
pub const IRQ_DMA: u8 = 6;

/// the largest register block one WriteHWRegs carries (3dbrew: 0x80 bytes)
const HW_BLOCK: u32 = 0x80;

/// guest memory by physical address (VRAM 0x18000000 = 0x1F000000, FCRAM 0x20000000 = the
/// title's LINEAR window, 0x14000000 or 0x30000000)
pub struct Phys<'a>(pub &'a runtime3ds::mem::Memory);

pub fn phys_to_virt(memory: &runtime3ds::mem::Memory, address: u32) -> Option<u32> {
    match address {
        0x1800_0000..=0x185F_FFFF => Some(address - 0x1800_0000 + 0x1F00_0000),
        _ => memory.fcram_to_virt(address),
    }
}

/// the GSP's virtual -> physical conversion for the addresses a GX command carries
pub fn virt_to_phys(address: u32) -> u32 {
    match address {
        0x1F00_0000..=0x1F5F_FFFF => address - 0x1F00_0000 + 0x1800_0000,
        0x1400_0000..=0x1BFF_FFFF => address - 0x1400_0000 + 0x2000_0000,
        0x3000_0000..=0x37FF_FFFF => address - 0x3000_0000 + 0x2000_0000,
        other => other,
    }
}

impl gpu3ds::Guest for Phys<'_> {
    fn read(&self, address: u32, out: &mut [u8]) {
        match phys_to_virt(self.0, address) {
            Some(v) => self.0.read_bytes(v, out),
            None => out.fill(0),
        }
    }
    fn write(&self, address: u32, bytes: &[u8]) {
        if let Some(v) = phys_to_virt(self.0, address) {
            self.0.write_bytes(v, bytes);
        }
    }
}

pub fn command(host: &Host, process: &Process3ds, tls: u32, request: &Request) -> Reply {
    let gpu = host.gpu.get();
    match request.cmd {
        REGISTER_INTERRUPT_RELAY_QUEUE => {
            // word 1 = flags; translate = copy-handle descriptor + the client's KEvent
            let event = request.translated.get(1).copied().unwrap_or(0);
            let first = host.gsp_event.swap(event, std::sync::atomic::Ordering::AcqRel) == 0;
            let existing = host.state.lock().unwrap().gsp_shared;
            let shared = match existing {
                Some(shared) => shared,
                None => match host.register_shared(process, SharedKind::Gsp, SHARED_SIZE) {
                    Some(shared) => shared,
                    None => return Reply::err(crate::hle::R_INVALID),
                },
            };
            host.say(format!(
                "gsp: RegisterInterruptRelayQueue flags {:#x}, event {event:#x} -> shared {shared:#x}, client {CLIENT_ID}",
                request.word(0)
            ));
            // response: result, GSP thread index, copy-handle descriptor + shared block
            let result = if first { R_FIRST_INITIALIZATION } else { R_OK };
            Reply::new(vec![result, CLIENT_ID, 0, shared], 2)
        }
        UNREGISTER_INTERRUPT_RELAY_QUEUE => {
            host.gsp_event.store(0, std::sync::atomic::Ordering::Release);
            Reply::ok()
        }
        TRIGGER_CMD_REQ_QUEUE => {
            let address = host.gsp_address.load(std::sync::atomic::Ordering::Acquire);
            if address != 0 {
                run_queue(host, process, address);
            }
            Reply::ok()
        }
        // InvalidateDataCache (address, size) precedes the CPU's read of what the GPU wrote: a
        // GPU-resident render target over the range lands in guest memory first (3DS-W5d)
        INVALIDATE_DATA_CACHE => {
            if let Some(gpu) = gpu {
                let start = virt_to_phys(request.word(0));
                gpu.sync_read(&Phys(&process.memory), start, start.saturating_add(request.word(1)), gpu3ds::vk::WHY_CACHE);
            }
            Reply::ok()
        }
        // one client: the right is always granted; the bus priority needs no host action, and a
        // cache flush/store needs none either (a CPU write a resident target missed is caught by
        // its guest-byte check at the next pass)
        ACQUIRE_RIGHT | RELEASE_RIGHT | SET_AXI_CONFIG_QOS_MODE | SET_INTERNAL_PRIORITIES
        | FLUSH_DATA_CACHE | STORE_DATA_CACHE => Reply::ok(),
        SET_LCD_FORCE_BLACK => {
            host.say(format!("gsp: SetLcdForceBlack {}", request.word(0) & 1));
            Reply::ok()
        }
        // no system applet shares VRAM headless: nothing to save or restore
        SAVE_VRAM_SYS_AREA | RESTORE_VRAM_SYS_AREA => Reply::ok(),
        SET_BUFFER_SWAP if gpu.is_some() => {
            // word 0 = screen; words 1-7 = active fb, left, right, stride, format, select, attribute
            let screen = (request.word(0) & 1) as usize;
            let address = virt_to_phys(request.word(2));
            gpu.unwrap().set_screen(screen, address, request.word(4), request.word(5));
            Reply::ok()
        }
        WRITE_HW_REGS | WRITE_HW_REGS_WITH_MASK | WRITE_HW_REG_REPEAT if gpu.is_some() => {
            let gpu = gpu.unwrap();
            let (offset, size) = (request.word(0), request.word(1).min(HW_BLOCK));
            // the static-buffer descriptors ((size << 14) | 2 [| index << 10]) and their pointers
            // after the offset and size: the data, then (WithMask) the mask
            let words: Vec<u32> = request.params.iter().skip(2).chain(&request.translated).copied().collect();
            let buffers: Vec<u32> = words
                .windows(2)
                .filter(|pair| pair[0] & 0xF == 2 && pair[0] >> 14 != 0)
                .map(|pair| pair[1])
                .collect();
            let data = buffers.first().copied().unwrap_or(0);
            let mask = buffers.get(1).copied().unwrap_or(0);
            for i in 0..size / 4 {
                let value = process.memory.read32(data + 4 * i);
                let register = if request.cmd == WRITE_HW_REG_REPEAT { offset } else { offset + 4 * i };
                let value = if request.cmd == WRITE_HW_REGS_WITH_MASK {
                    let m = process.memory.read32(mask + 4 * i);
                    (gpu.read_hw(register) & !m) | (value & m)
                } else {
                    value
                };
                gpu.write_hw(register, value);
            }
            Reply::ok()
        }
        READ_HW_REGS if gpu.is_some() => {
            let gpu = gpu.unwrap();
            let (offset, size) = (request.word(0), request.word(1).min(HW_BLOCK));
            // the reply's static buffer: the receiving thread's static buffer 0 (TLS+0x184)
            let buffer = process.memory.read32(tls.wrapping_add(0x184));
            for i in 0..size / 4 {
                process.memory.write32(buffer + 4 * i, gpu.read_hw(offset + 4 * i));
            }
            Reply::new(vec![R_OK, (size << 14) | 2, buffer], 2)
        }
        IMPORT_DISPLAY_CAPTURE_INFO if host.gsp_address.load(std::sync::atomic::Ordering::Acquire) != 0 => {
            // Azahar `GSP_GPU::ImportDisplayCaptureInfo`: each screen's current framebuffer
            // info from the shared memory (left address, right address, format, stride); the
            // SDK copies the screens from there before a library applet takes them
            let shared = host.gsp_address.load(std::sync::atomic::Ordering::Acquire);
            let mut words = vec![R_OK];
            for screen in 0..2u32 {
                let info = shared + FRAMEBUFFER_INFO + screen * 0x40;
                let index = (process.memory.read8(info) & 1) as u32;
                let entry = info + 4 + index * 0x1C;
                let read = |at: u32| process.memory.read32(entry + at);
                words.extend_from_slice(&[read(4), read(8), read(0x10), read(0xC)]);
            }
            Reply::new(words, 0)
        }
        SET_BUFFER_SWAP | WRITE_HW_REGS | WRITE_HW_REGS_WITH_MASK | WRITE_HW_REG_REPEAT | READ_HW_REGS
        | IMPORT_DISPLAY_CAPTURE_INFO => {
            host.gap(format!("gsp: command {:#06x} (GPU registers/display) refused (no GPU in this run)", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        other => {
            host.gap(format!("gsp: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

/// one GX command as the title queued it (8 words; word 0's low byte the command id)
pub type GxCommand = [u32; 8];

/// what the GX thread runs: the client's shared block (its interrupt queue) and the commands,
/// each process-command-list with its list's bytes as they were at the trigger
pub type GxBatch = (u32, Vec<(GxCommand, Option<Vec<u8>>)>);

/// the most of a command list taken at the trigger (larger lists are read when they run)
const LIST_TAKE_MAX: u32 = 0x0040_0000;

/// the bytes of a process-command-list command's list, read at the trigger (3DS-W5f): the GX
/// thread may run it later, after the title has started reusing a buffer it no longer waits on
pub fn take_list(process: &Process3ds, command: &GxCommand) -> Option<Vec<u8>> {
    if command[0] & 0xFF != 1 || command[2] == 0 || command[2] > LIST_TAKE_MAX {
        return None;
    }
    let mut bytes = vec![0u8; command[2] as usize];
    gpu3ds::Guest::read(&Phys(&process.memory), virt_to_phys(command[1]), &mut bytes);
    Some(bytes)
}

/// guest memory, with one range served from bytes taken earlier (a command list's)
pub struct Taken<'a> {
    pub phys: Phys<'a>,
    pub start: u32,
    pub bytes: &'a [u8],
}

impl gpu3ds::Guest for Taken<'_> {
    fn read(&self, address: u32, out: &mut [u8]) {
        self.phys.read(address, out);
        let end = self.start.saturating_add(self.bytes.len() as u32);
        let (lo, hi) = (address.max(self.start), address.saturating_add(out.len() as u32).min(end));
        if lo < hi {
            out[(lo - address) as usize..(hi - address) as usize]
                .copy_from_slice(&self.bytes[(lo - self.start) as usize..(hi - self.start) as usize]);
        }
    }
    fn write(&self, address: u32, bytes: &[u8]) {
        self.phys.write(address, bytes);
    }
}

/// takes the client's queued GX commands out of the shared block and empties the queue (header
/// byte 0 = index of the next command, byte 1 = pending count; commands are 0x20 bytes from
/// +0x20). The caller holds the core (the title fills the queue with LDREX/STREX).
pub fn take_queue(process: &Process3ds, shared: u32) -> Vec<GxCommand> {
    let memory = &process.memory;
    let queue = shared + COMMAND_QUEUE;
    let mut index = memory.read8(queue) as u32 % QUEUE_COMMANDS;
    let total = memory.read8(queue + 1) as u32;
    let mut commands = Vec::with_capacity(total as usize);
    for _ in 0..total {
        let at = queue + 0x20 + index * 0x20;
        commands.push(std::array::from_fn(|i| memory.read32(at + 4 * i as u32)));
        index = (index + 1) % QUEUE_COMMANDS;
    }
    memory.write8(queue, index as u8);
    memory.write8(queue + 1, 0);
    commands
}

/// TriggerCmdReqQueue: the queued GX commands run. 3DS-W5f (D4): with the GX thread
/// (`Host::start_gx`) they run there, in order, beside the guest threads, as the GPU runs beside
/// the CPU on the hardware; each command's interrupt (P3D, PPF, PSC0/1, DMA) is pushed and the
/// GSP event signaled when that command is done (`run_async`). Before, they ran here on the
/// calling guest thread while it held the core, so no guest thread ran while the GPU work was
/// assembled, submitted and waited for. Without the thread (tests, `GSP3DS_GX_SYNC=1`) they run
/// here as before.
pub fn run_queue(host: &Host, process: &Process3ds, shared: u32) {
    let commands = take_queue(process, shared);
    if commands.is_empty() {
        return;
    }
    let items = commands.into_iter().map(|command| (command, take_list(process, &command))).collect();
    let items = match host.gx_send((shared, items)) {
        Ok(()) => return,
        Err((_, items)) => items,
    };
    let interrupts = shared + CLIENT_ID * 0x40;
    for (command, list) in &items {
        for irq in execute(host, process, command, list.as_deref()) {
            push_interrupt(process, interrupts, irq);
        }
    }
    let event = host.gsp_event.load(std::sync::atomic::Ordering::Acquire);
    if event != 0 {
        process.signal_event(event);
    }
}

/// the GX thread's work: each command, then its interrupts pushed (the core taken for the
/// queue's few writes, as the frame clock does) and the GSP event signaled
pub fn run_async(host: &Host, process: &Process3ds, batch: &GxBatch) {
    let (shared, commands) = batch;
    let interrupts = shared + CLIENT_ID * 0x40;
    for (command, list) in commands {
        let irqs = execute(host, process, command, list.as_deref());
        if irqs.is_empty() {
            continue;
        }
        process.core.acquire(crate::hle::FRAME_CLOCK_PRIORITY);
        for irq in irqs {
            push_interrupt(process, interrupts, irq);
        }
        process.core.release();
        let event = host.gsp_event.load(std::sync::atomic::Ordering::Acquire);
        if event != 0 {
            process.signal_event(event);
        }
    }
}

/// runs one GX command (a command list from `list`, its bytes taken at the trigger, when
/// given); returns the interrupt ids it raises, in order
pub fn execute(host: &Host, process: &Process3ds, command: &GxCommand, list: Option<&[u8]>) -> Vec<u8> {
    let memory = &process.memory;
    let gpu = host.gpu.get();
    let phys = Phys(memory);
    let mut raised = Vec::new();
    {
        let word = |i: u32| command[i as usize];
        let began = std::time::Instant::now();
        match (word(0) & 0xFF, gpu) {
            // DMA request: source, destination, size
            (0, _) => {
                let (source, destination, size) = (word(1), word(2), word(3).min(0x0100_0000));
                // a GPU-resident target the copy reads or partly overwrites lands first (3DS-W5d)
                let (src, dst) = (virt_to_phys(source), virt_to_phys(destination));
                if let Some(gpu) = gpu {
                    gpu.sync_read(&phys, src, src.saturating_add(size), gpu3ds::vk::WHY_DMA);
                    gpu.before_write(&phys, dst, dst.saturating_add(size));
                }
                let mut bytes = vec![0u8; size as usize];
                memory.read_bytes(source, &mut bytes);
                memory.write_bytes(destination, &bytes);
                if let Some(gpu) = gpu {
                    gpu.written(dst, dst.saturating_add(size));
                }
                // 3DS-W5c: how much of the copy is data (textures in VRAM sampled as all zero)
                let nonzero = bytes.iter().filter(|&&b| b != 0).count();
                host.say(format!("gsp: GX DMA {source:#x} -> {destination:#x} ({size:#x} bytes, {nonzero} non-zero)"));
                raised.push(IRQ_DMA);
            }
            // process command list: address, size (3dbrew GX command 1)
            (1, Some(gpu)) => {
                let start = virt_to_phys(word(1));
                let irqs = match list {
                    Some(bytes) => {
                        let taken = Taken { phys: Phys(memory), start, bytes };
                        gpu.process_command_list(&taken, start, word(2))
                    }
                    None => gpu.process_command_list(&phys, start, word(2)),
                };
                raised.extend(irqs.iter().map(|irq| irq.gsp_id()));
            }
            // memory fill: two buffers (start, value, end) and their control halfwords
            (2, _) => {
                let control = word(7);
                for (buffer, start, value, end, ctl) in [
                    (0, word(1), word(2), word(3), control & 0xFFFF),
                    (1, word(4), word(5), word(6), control >> 16),
                ] {
                    if start == 0 {
                        continue;
                    }
                    if let Some(gpu) = gpu {
                        gpu.before_fill(&phys, virt_to_phys(start), virt_to_phys(end));
                    }
                    fill(process, start, end, value, (ctl >> 8) & 3);
                    if let Some(gpu) = gpu {
                        gpu.note_fill(&phys, virt_to_phys(start), virt_to_phys(end), value);
                    }
                    host.say(format!("gsp: GX memory fill {buffer}: {start:#x}..{end:#x} = {value:#x}"));
                    raised.push(if buffer == 0 { IRQ_PSC0 } else { IRQ_PSC1 });
                }
            }
            // display transfer: input, output, input dims, output dims, flags
            (3, Some(gpu)) => {
                let t = gpu3ds::transfer::DisplayTransfer {
                    input: virt_to_phys(word(1)),
                    output: virt_to_phys(word(2)),
                    input_dims: word(3),
                    output_dims: word(4),
                    flags: word(5),
                };
                raised.push(gpu.display_transfer(&phys, &t).gsp_id());
            }
            // texture copy: input, output, size, input width/gap, output width/gap, flags
            (4, Some(gpu)) => {
                raised.push(gpu.texture_copy(&phys, virt_to_phys(word(1)), virt_to_phys(word(2)), word(3), word(4), word(5)).gsp_id());
            }
            // flush cache regions: coherent host, nothing to do
            (5, _) => {}
            (id, _) => {
                let name = match id {
                    1 => "process command list",
                    3 => "display transfer",
                    4 => "texture copy",
                    _ => "an unknown GX command",
                };
                host.gap(format!("gsp: GX {name} ({id}) not executed (no GPU in this run)"));
            }
        }
        // 3DS-W5b: a GX command that takes long is named (bounded)
        let took = began.elapsed();
        if took.as_millis() >= 4 {
            static SLOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if SLOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 {
                host.say(format!("gsp: GX command {} took {} ms", word(0) & 0xFF, took.as_millis()));
            }
        }
    }
    raised
}

/// on VBlank the GSP applies each screen's framebuffer info whose update flag the title set
/// (shared +0x200 top / +0x240 bottom: byte 0 index, byte 1 update flag, entries of 0x1C bytes
/// from +4: active fb, left address, right address, stride, format, select, attribute)
pub fn vblank_framebuffers(host: &Host, process: &Process3ds, shared: u32) {
    let Some(gpu) = host.gpu.get() else { return };
    let memory = &process.memory;
    for screen in 0..2u32 {
        let info = shared + FRAMEBUFFER_INFO + screen * 0x40;
        if memory.read8(info + 1) == 0 {
            continue;
        }
        let index = (memory.read8(info) & 1) as u32;
        let entry = info + 4 + index * 0x1C;
        let address = virt_to_phys(memory.read32(entry + 4));
        gpu.set_screen(screen as usize, address, memory.read32(entry + 0xC), memory.read32(entry + 0x10));
        memory.write8(info + 1, 0);
    }
}

/// a GX memory fill: `width` 0 = 16-bit, 1 = 24-bit, 2/3 = 32-bit pattern (3dbrew GX MemoryFill)
pub fn fill(process: &Process3ds, start: u32, end: u32, value: u32, width: u32) {
    let pattern: Vec<u8> = match width {
        0 => (value as u16).to_le_bytes().to_vec(),
        1 => value.to_le_bytes()[..3].to_vec(),
        _ => value.to_le_bytes().to_vec(),
    };
    let size = end.saturating_sub(start).min(0x0100_0000) as usize;
    let bytes: Vec<u8> = pattern.iter().copied().cycle().take(size).collect();
    process.memory.write_bytes(start, &bytes);
}
