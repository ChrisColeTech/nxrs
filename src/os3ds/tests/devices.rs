//! hid's scripted ring, cfg's blocks, gsp's queue and interrupts, dsp's address conversion,
//! ldr:ro's module-base write

mod common;

use common::{process, staged, HEAP, TLS};
use os3ds::hle::{parse_input, Request, SharedKind, GSP_VBLANK0, GSP_VBLANK1, R_INVALID_CMD, R_OK};
use os3ds::services::{cfg, dsp, gsp, hid, ldr_ro};
use os3ds::Host;
use runtime3ds::context::{self, Entry, Module};
use runtime3ds::dispatch::Library;
use std::ffi::c_char;

fn request(cmd: u32, params: Vec<u32>, translated: Vec<u32>) -> Request {
    Request { cmd, normal: params.len(), translate: translated.len(), params, translated }
}

/// a shared block the tests map at a free address
const SHARED_AT: u32 = 0x1000_0000;

#[test]
fn the_hid_script_lands_in_successive_ring_entries() {
    let script = parse_input("0 neutral\n10 a+left\n20 neutral\n").unwrap();
    let host = Host::new(staged("hid"), script);
    let process = process();
    let reply = hid::command(&host, &process, TLS, &request(hid::GET_IPC_HANDLES, vec![], vec![]));
    assert_eq!(reply.words[..2], [R_OK, 0x1400_0000]);
    assert!(reply.words[2..8].iter().all(|&handle| handle != 0), "block + five events");
    assert!(host.map_block(&process, reply.words[2], SHARED_AT));
    let memory = &process.memory;
    // the map published entry 0 (neutral)
    assert_eq!(memory.read32(SHARED_AT + 0x10), 0);
    host.input.lock().unwrap().advance(15);
    assert!(host.write_pad(&process));
    // entry 1: A (bit 0) + Left (bit 5) held and newly pressed
    assert_eq!(memory.read32(SHARED_AT + 0x10), 1, "latest index");
    assert_eq!(memory.read32(SHARED_AT + 0x28 + 0x10), 0x21);
    assert_eq!(memory.read32(SHARED_AT + 0x28 + 0x14), 0x21, "pressed");
    assert_eq!(memory.read32(SHARED_AT + 0x1C), 0x21, "raw PAD state");
    let tick0 = memory.read32(SHARED_AT);
    host.input.lock().unwrap().advance(25);
    host.write_pad(&process);
    assert_eq!(memory.read32(SHARED_AT + 0x10), 2);
    assert_eq!(memory.read32(SHARED_AT + 0x28 + 0x20), 0);
    assert_eq!(memory.read32(SHARED_AT + 0x28 + 0x28), 0x21, "released");
    // 3DS-MOON5 (C-40): the header tick is the ring's reset tick (entry 0), not the latest sample's
    assert_eq!(memory.read32(SHARED_AT), tick0, "the reset tick stays until the ring wraps");
    assert_eq!(host.input_applied().len(), 3);
}

/// Senran Kagura 2 (0x13DF50) asks for 0x0016 at boot, breaks on a failed result, then copies
/// words 2-5 and the low half of word 6 and divides by positive - negative on each axis
#[test]
fn the_gyroscope_calibration_answers_three_axes_of_hardware_points() {
    let host = Host::new(staged("hid-gyro"), parse_input("").unwrap());
    let process = process();
    let reply = hid::command(&host, &process, TLS, &request(0x0016, vec![], vec![]));
    assert_eq!(reply.words.len(), 6, "result + 18 bytes in five words");
    assert_eq!(reply.translate, 0);
    assert_eq!(reply.words[0], R_OK);
    let bytes: Vec<u8> = reply.words[1..].iter().flat_map(|word| word.to_le_bytes()).collect();
    let points: Vec<i16> = bytes[..18].chunks(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect();
    for axis in points.chunks(3) {
        assert_eq!(axis, [0, 6700, -6700], "Azahar's hardware-approximate points");
    }
    assert_eq!(&bytes[18..], [0, 0], "the padding after the struct");
}

#[test]
fn a_config_block_lands_in_the_mapped_buffer_and_unknown_ones_are_refused() {
    let host = Host::new(staged("cfg"), Vec::new());
    let process = process();
    process.memory.write_bytes(HEAP, &[0xAA; 8]);
    // 3dbrew CFG:GetConfigInfoBlk2: size, block id; mapped-buffer descriptor + pointer
    let language = request(cfg::GET_CONFIG_INFO_BLK2, vec![1, 0x000A_0002], vec![(1 << 4) | 0xC, HEAP]);
    assert_eq!(cfg::command(&host, &process, TLS, &language).words[0], R_OK);
    assert_eq!(process.memory.read8(HEAP), cfg::LANGUAGE_ENGLISH);
    assert_eq!(process.memory.read8(HEAP + 1), 0xAA, "only the block's size is written");
    let country = request(cfg::GET_CONFIG_INFO_BLK2, vec![4, 0x000B_0000], vec![(4 << 4) | 0xC, HEAP]);
    cfg::command(&host, &process, TLS, &country);
    assert_eq!(process.memory.read8(HEAP + 3), cfg::COUNTRY_USA);
    // the stereo camera settings (Sonic reads them before its first draw; 3DS-W5)
    let stereo = request(cfg::GET_CONFIG_INFO_BLK2, vec![32, 0x0005_0005], vec![(32 << 4) | 0xC, HEAP]);
    assert_eq!(cfg::command(&host, &process, TLS, &stereo).words[0], R_OK);
    assert_eq!(f32::from_bits(process.memory.read32(HEAP)), 62.0);
    assert_eq!(f32::from_bits(process.memory.read32(HEAP + 28)), 21.57);
    let unknown = request(cfg::GET_CONFIG_INFO_BLK2, vec![4, 0x0099_0000], vec![(4 << 4) | 0xC, HEAP]);
    assert_ne!(cfg::command(&host, &process, TLS, &unknown).words[0], R_OK);
    assert!(host.gaps().iter().any(|(line, _)| line.contains("0x00990000")));
    let region = cfg::command(&host, &process, TLS, &request(cfg::SECURE_INFO_GET_REGION, vec![], vec![]));
    assert_eq!(region.words, vec![R_OK, cfg::REGION as u32]);
    let not_2ds = cfg::command(&host, &process, TLS, &request(cfg::GET_MODEL_NINTENDO_2DS, vec![], vec![]));
    assert_eq!(not_2ds.words, vec![R_OK, 1]);
}

#[test]
fn gsp_runs_cpu_gx_commands_and_refuses_gpu_ones() {
    let host = Host::new(staged("gsp"), Vec::new());
    let process = process();
    let register = request(gsp::REGISTER_INTERRUPT_RELAY_QUEUE, vec![1], vec![0, process.create_event(0)]);
    let reply = gsp::command(&host, &process, TLS, &register);
    assert_eq!(reply.words[0], gsp::R_FIRST_INITIALIZATION);
    assert!(host.map_block(&process, reply.words[3], SHARED_AT));
    let memory = &process.memory;
    let queue = SHARED_AT + gsp::COMMAND_QUEUE;
    // command 0: DMA HEAP -> HEAP+0x100 (4 bytes); command 1: memory fill of buffer 0, 32-bit
    memory.write_bytes(HEAP, b"gsp!");
    for (i, word) in [0, HEAP, HEAP + 0x100, 4].iter().enumerate() {
        memory.write32(queue + 0x20 + 4 * i as u32, *word);
    }
    for (i, word) in [2, HEAP + 0x200, 0x1122_3344, HEAP + 0x208, 0, 0, 0, 0x201].iter().enumerate() {
        memory.write32(queue + 0x40 + 4 * i as u32, *word);
    }
    // command 2: a display transfer (PICA): refused
    memory.write32(queue + 0x60, 3);
    memory.write8(queue + 1, 3);
    gsp::command(&host, &process, TLS, &request(gsp::TRIGGER_CMD_REQ_QUEUE, vec![], vec![]));
    let mut out = [0u8; 4];
    memory.read_bytes(HEAP + 0x100, &mut out);
    assert_eq!(&out, b"gsp!");
    assert_eq!(memory.read32(HEAP + 0x204), 0x1122_3344);
    assert_eq!(memory.read8(queue + 1), 0, "drained");
    // the interrupt queue: DMA (6), then PSC0 (0); no PPF for the refused transfer
    assert_eq!(memory.read8(SHARED_AT + 1), 2);
    assert_eq!(memory.read8(SHARED_AT + 0xC), gsp::IRQ_DMA);
    assert_eq!(memory.read8(SHARED_AT + 0xD), gsp::IRQ_PSC0);
    assert!(host.gaps().iter().any(|(line, _)| line.contains("display transfer")));
    // the frame clock pushes the two VBlanks
    host.frame(&process);
    assert_eq!(memory.read8(SHARED_AT + 1), 4);
    assert_eq!(memory.read8(SHARED_AT + 0xE), GSP_VBLANK0);
    assert_eq!(memory.read8(SHARED_AT + 0xF), GSP_VBLANK1);
    let regs = gsp::command(&host, &process, TLS, &request(gsp::WRITE_HW_REGS, vec![0x400000, 4], vec![]));
    assert_eq!(regs.words[0], R_INVALID_CMD);
    let _ = SharedKind::Gsp;
}

/// ImportDisplayCaptureInfo answers each screen's current framebuffer from the shared memory
/// (Azahar `GSP_GPU::ImportDisplayCaptureInfo`: left, right, format, stride); Senran Kagura 2's
/// keyboard start copied the screens from garbage addresses while it was refused
#[test]
fn display_capture_info_is_the_current_framebuffers() {
    let host = Host::new(staged("gsp-capture"), Vec::new());
    let process = process();
    let register = request(gsp::REGISTER_INTERRUPT_RELAY_QUEUE, vec![1], vec![0, process.create_event(0)]);
    let reply = gsp::command(&host, &process, TLS, &register);
    assert!(host.map_block(&process, reply.words[3], SHARED_AT));
    let memory = &process.memory;
    // top: index 1 (second entry), bottom: index 0
    let top = SHARED_AT + 0x200;
    memory.write8(top, 1);
    for (i, word) in [1, 0x1F00_0000, 0x1F04_6500, 240 * 3, 1].iter().enumerate() {
        memory.write32(top + 4 + 0x1C + 4 * i as u32, *word);
    }
    let bottom = SHARED_AT + 0x240;
    memory.write8(bottom, 0);
    for (i, word) in [0, 0x1F08_C000, 0, 240 * 3, 1].iter().enumerate() {
        memory.write32(bottom + 4 + 4 * i as u32, *word);
    }
    let info = gsp::command(&host, &process, TLS, &request(gsp::IMPORT_DISPLAY_CAPTURE_INFO, vec![], vec![]));
    assert_eq!(
        info.words,
        vec![R_OK, 0x1F00_0000, 0x1F04_6500, 1, 240 * 3, 0x1F08_C000, 0, 1, 240 * 3]
    );
}

/// 3DS-W5d, the stall deadlock (runs 20261128-140346/-140813): a GX command holding its guest
/// thread for seconds let the frame clock fill the interrupt queue with VBlanks; the command
/// list's P3D was then dropped and the thread waiting for it never woke
#[test]
fn a_long_gx_stall_cannot_crowd_the_p3d_out_of_the_interrupt_queue() {
    let host = Host::new(staged("gsp-stall"), Vec::new());
    let process = process();
    let register = request(gsp::REGISTER_INTERRUPT_RELAY_QUEUE, vec![1], vec![0, process.create_event(0)]);
    let reply = gsp::command(&host, &process, TLS, &register);
    assert!(host.map_block(&process, reply.words[3], SHARED_AT));
    let memory = &process.memory;
    // 2 s of frames while nothing drains the queue: one VBlank pair stays pending, not 0x34 entries
    for _ in 0..120 {
        host.frame(&process);
    }
    assert_eq!(memory.read8(SHARED_AT + 1), 2, "a pending VBlank is not queued again");
    assert_eq!(memory.read8(SHARED_AT + 2), 0, "nothing missed");
    os3ds::hle::push_interrupt(&process, SHARED_AT, 5);
    assert_eq!(memory.read8(SHARED_AT + 1), 3);
    assert_eq!(memory.read8(SHARED_AT + 0xC + 2), 5, "the P3D is queued after the VBlanks");
    // a queue already full of VBlanks (the old behaviour's state): the P3D replaces the oldest one
    memory.write8(SHARED_AT, 7);
    memory.write8(SHARED_AT + 1, 0x34);
    for i in 0..0x34u32 {
        memory.write8(SHARED_AT + 0xC + i, if i % 2 == 0 { GSP_VBLANK0 } else { GSP_VBLANK1 });
    }
    os3ds::hle::push_interrupt(&process, SHARED_AT, 4);
    assert_eq!(memory.read8(SHARED_AT + 1), 0x34);
    assert_eq!(memory.read8(SHARED_AT + 2), 0, "not missed");
    let last = (7 + 0x33) % 0x34;
    assert_eq!(memory.read8(SHARED_AT + 0xC + last), 4, "the PPF is the newest entry");
    let pending: Vec<u8> = (0..0x34u32).map(|i| memory.read8(SHARED_AT + 0xC + (7 + i) % 0x34)).collect();
    assert_eq!(pending.iter().filter(|&&id| id == 4).count(), 1);
    // a full queue of non-VBlank interrupts still sets the missed flag
    for i in 0..0x34u32 {
        memory.write8(SHARED_AT + 0xC + i, 5);
    }
    os3ds::hle::push_interrupt(&process, SHARED_AT, 4);
    assert_eq!(memory.read8(SHARED_AT + 2), 1);
}

/// the frame clock writes the queue (the title's LDREX/STREX word) only while it holds the core,
/// so it never lands between a guest thread's LDREX and STREX
#[test]
fn the_frame_clock_writes_the_interrupt_queue_only_on_the_core() {
    let host = std::sync::Arc::new(Host::new(staged("gsp-core"), Vec::new()));
    let process: &'static runtime3ds::Process3ds = Box::leak(process());
    let register = request(gsp::REGISTER_INTERRUPT_RELAY_QUEUE, vec![1], vec![0, process.create_event(0)]);
    let reply = gsp::command(&host, process, TLS, &register);
    assert!(host.map_block(process, reply.words[3], SHARED_AT));
    // a guest thread runs (holds the core) between its LDREX and STREX
    process.core.acquire(0x30);
    let clock = {
        let host = host.clone();
        std::thread::spawn(move || host.frame(process))
    };
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(process.memory.read8(SHARED_AT + 1), 0, "no write while the guest holds the core");
    process.core.release();
    clock.join().unwrap();
    assert_eq!(process.memory.read8(SHARED_AT + 1), 2, "the VBlanks land once it is free");
}

/// 3DS-W5f (D4): with the GX thread the trigger only takes the queued commands; they run on that
/// thread, beside the guest, and their interrupts land when each is done, in order, written only
/// while the GX thread holds the core
#[test]
fn the_gx_thread_runs_the_queue_and_raises_the_interrupts_when_done() {
    let host = Host::new(staged("gsp-gx"), Vec::new());
    let process: &'static runtime3ds::Process3ds = Box::leak(process());
    let register = request(gsp::REGISTER_INTERRUPT_RELAY_QUEUE, vec![1], vec![0, process.create_event(0)]);
    let reply = gsp::command(&host, process, TLS, &register);
    assert!(host.map_block(process, reply.words[3], SHARED_AT));
    host.attach_process(process);
    host.start_gx();
    let memory = &process.memory;
    let queue = SHARED_AT + gsp::COMMAND_QUEUE;
    memory.write_bytes(HEAP, b"gx!!");
    for (i, word) in [0, HEAP, HEAP + 0x100, 4].iter().enumerate() {
        memory.write32(queue + 0x20 + 4 * i as u32, *word);
    }
    for (i, word) in [2, HEAP + 0x200, 0x5566_7788, HEAP + 0x208, 0, 0, 0, 0x201].iter().enumerate() {
        memory.write32(queue + 0x40 + 4 * i as u32, *word);
    }
    memory.write8(queue + 1, 2);
    // the calling guest thread holds the core through the trigger
    process.core.acquire(0x30);
    gsp::command(&host, process, TLS, &request(gsp::TRIGGER_CMD_REQ_QUEUE, vec![], vec![]));
    assert_eq!(memory.read8(queue + 1), 0, "the queue is taken at the trigger");
    let until = |done: &dyn Fn() -> bool| {
        let began = std::time::Instant::now();
        while !done() && began.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        done()
    };
    let copied = || {
        let mut out = [0u8; 4];
        memory.read_bytes(HEAP + 0x100, &mut out);
        &out == b"gx!!"
    };
    assert!(until(&copied), "the DMA ran on the GX thread while the guest held the core");
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(memory.read8(SHARED_AT + 1), 0, "no interrupt written while a guest thread holds the core");
    process.core.release();
    assert!(until(&|| memory.read8(SHARED_AT + 1) == 2), "the interrupts land once the core is free");
    assert_eq!(memory.read32(HEAP + 0x204), 0x5566_7788, "the fill ran after the DMA");
    assert_eq!(memory.read8(SHARED_AT + 0xC), gsp::IRQ_DMA);
    assert_eq!(memory.read8(SHARED_AT + 0xD), gsp::IRQ_PSC0);
}

/// 3DS-W5f: a command list the GX thread runs later reads the bytes taken at the trigger; the
/// rest of guest memory reads as it is
#[test]
fn a_taken_command_list_overlays_only_its_own_range() {
    let process = process();
    let taken = gsp::Taken { phys: gsp::Phys(&process.memory), start: 0x1000, bytes: &[1, 2, 3, 4] };
    let mut out = [9u8; 8];
    gpu3ds::Guest::read(&taken, 0xFFE, &mut out);
    assert_eq!(out, [0, 0, 1, 2, 3, 4, 0, 0], "unbacked memory reads 0, the list its taken bytes");
    let mut inside = [0u8; 2];
    gpu3ds::Guest::read(&taken, 0x1001, &mut inside);
    assert_eq!(inside, [2, 3]);
    // a process-command-list command takes its list; other commands take nothing
    assert_eq!(gsp::take_list(&process, &[1, 0x1000, 16, 0, 0, 0, 0, 0]).map(|b| b.len()), Some(16));
    assert_eq!(gsp::take_list(&process, &[3, 0x1000, 16, 0, 0, 0, 0, 0]), None);
    assert_eq!(gsp::take_list(&process, &[1, 0x1000, 0, 0, 0, 0, 0, 0]), None, "an empty list");
}

#[test]
fn dsp_converts_dram_addresses_and_answers_the_audio_pipe() {
    let host = Host::new(staged("dsp"), Vec::new());
    host.dsp.manual_clock.store(true, std::sync::atomic::Ordering::Release);
    let process = process();
    process
        .memory
        .map(0x1FF0_0000, 0x8_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Locked, runtime3ds::mem::Kind::Dsp)
        .unwrap();
    let convert = request(dsp::CONVERT_PROCESS_ADDRESS_FROM_DSP_DRAM, vec![0x8000], vec![]);
    assert_eq!(dsp::command(&host, &process, TLS, &convert).words, vec![R_OK, 0x1FF5_0000]);
    // the Audio pipe's Initialize, with stack garbage in bytes 2-3 (the service zeroes them)
    process.memory.write_bytes(HEAP, &[0, 0, 0xAA, 0xBB]);
    let pipe = request(dsp::WRITE_PROCESS_PIPE, vec![2, 4], vec![(4 << 14) | 2, HEAP]);
    assert_eq!(dsp::command(&host, &process, TLS, &pipe).words[0], R_OK);
    let size = request(dsp::GET_PIPE_READABLE_SIZE, vec![2, 0], vec![]);
    assert_eq!(dsp::command(&host, &process, TLS, &size).words, vec![R_OK, 32]);
    // the reply lands in the thread's static buffer 0 (TLS+0x184)
    process.memory.write32(TLS + 0x184, HEAP + 0x100);
    let read = request(dsp::READ_PIPE_IF_POSSIBLE, vec![2, 0, 2], vec![]);
    let reply = dsp::command(&host, &process, TLS, &read);
    assert_eq!(reply.words, vec![R_OK, 2, (2 << 14) | 2, HEAP + 0x100]);
    assert_eq!(process.memory.read16(HEAP + 0x100), 15);
    // a read larger than what is held answers 0 bytes (ReadPipeIfPossible)
    let too_much = request(dsp::READ_PIPE_IF_POSSIBLE, vec![2, 0, 64], vec![]);
    assert_eq!(dsp::command(&host, &process, TLS, &too_much).words[1], 0);
    let recv = request(dsp::RECV_DATA, vec![0], vec![]);
    assert_eq!(dsp::command(&host, &process, TLS, &recv).words, vec![R_OK, 0], "the DSP is on");
    // a pipe the firmware does not serve is refused with a gap line
    let binary = request(dsp::WRITE_PROCESS_PIPE, vec![3, 4], vec![(4 << 14) | 2, HEAP]);
    assert_eq!(dsp::command(&host, &process, TLS, &binary).words[0], R_INVALID_CMD);
    assert!(!host.gaps().is_empty());
}

/// 3DS-MOON: Moon's boot asks cfg GetRegionCanadaUSA and opens frd:u and boss:U; the region
/// call was refused and the title threw a fatal err:f
#[test]
fn moon_boot_handshakes_answer_and_the_rest_stays_refused() {
    use os3ds::services::misc;
    let host = Host::new(staged("moon-handshakes"), Vec::new());
    let process = process();
    let region = cfg::command(&host, &process, TLS, &request(cfg::GET_REGION_CANADA_USA, vec![], vec![]));
    assert_eq!(region.words, vec![R_OK, 1], "USA region, USA country");
    assert_eq!(os3ds::hle::service_named("frd:u"), Some(os3ds::hle::Service::Misc("frd:u")));
    let frd = request(misc::FRD_SET_CLIENT_SDK_VERSION, vec![0x7000_0C8], vec![0x20, 0]);
    assert_eq!(misc::command(&host, &process, TLS, "frd:u", &frd).words, vec![R_OK]);
    let boss = request(misc::BOSS_INITIALIZE_SESSION, vec![0, 0], vec![0x20, 0]);
    assert_eq!(misc::command(&host, &process, TLS, "boss:U", &boss).words, vec![R_OK]);
    // frd as Azahar answers it: no friend key, an empty presence, no friends; the outputs land in
    // the receiving thread's static buffer 0 (TLS+0x184)
    process.memory.write32(TLS + 0x184, HEAP);
    process.memory.write_bytes(HEAP, &[0xAA; 0x200]);
    let key = misc::command(&host, &process, TLS, "frd:u", &request(misc::FRD_GET_MY_FRIEND_KEY, vec![], vec![]));
    assert_eq!(key.words, vec![R_OK, 0, 0, 0, 0]);
    let presence = misc::command(&host, &process, TLS, "frd:u", &request(misc::FRD_GET_MY_PRESENCE, vec![], vec![]));
    assert_eq!(presence.words, vec![R_OK, (0x12C << 14) | 2, HEAP]);
    assert_eq!((process.memory.read8(HEAP + 0x12B), process.memory.read8(HEAP + 0x12C)), (0, 0xAA));
    let list = request(misc::FRD_GET_FRIEND_KEY_LIST, vec![0, 4], vec![]);
    assert_eq!(misc::command(&host, &process, TLS, "frd:u", &list).words, vec![R_OK, 0, (64 << 14) | 2, HEAP]);
    assert!(host.gaps().is_empty());
    let other = request(0x0009, vec![], vec![]);
    assert_eq!(misc::command(&host, &process, TLS, "frd:u", &other).words, vec![R_INVALID_CMD]);
    assert_eq!(host.gaps().len(), 1, "anything else is a named gap");
}

#[repr(C)]
struct RawModule {
    name: *const c_char,
    base: *mut u32,
    size: u32,
    count: u32,
    entries: *const Entry,
}

#[test]
fn ldr_ro_writes_a_module_base_where_the_code_reads_it_and_checks_its_calls() {
    let name = b"Battle.cro\0";
    let mut base: u32 = 0;
    let raw = RawModule { name: name.as_ptr() as *const c_char, base: &mut base, size: 0x1000, count: 0, entries: std::ptr::null() };
    // safe: one module record laid out like the generated table, no entries
    let mut library = unsafe {
        Library::linked(context::ABI, [].as_ptr(), 0, &raw as *const RawModule as *const Module, 1, std::ptr::null(), 0)
    };
    assert!(ldr_ro::place_module(&mut library, "Battle.cro", 0x0012_3400));
    assert_eq!(base, 0x0012_3400);
    assert!(!ldr_ro::place_module(&mut library, "Missing.cro", 0));
    let host = Host::new(staged("ldr"), Vec::new());
    let process = process();
    // RO's own refusals (Azahar ldr_ro.cpp): LoadCRO before Initialize, with its size word
    let load = ldr_ro::command(&host, &process, TLS, &request(ldr_ro::LOAD_CRO, vec![HEAP, 0x0050_0000, 0x1000], vec![]));
    assert_eq!(load.words, vec![0xD961_2FF8, 0], "not initialized");
    // Initialize(buffer, size, address): a misaligned mapping address, then a buffer nothing maps
    let misaligned = request(ldr_ro::INITIALIZE, vec![HEAP, 0x1000, 0x0050_0010], vec![]);
    assert_eq!(ldr_ro::command(&host, &process, TLS, &misaligned).words, vec![0xD901_2FF1]);
    let unmapped = request(ldr_ro::INITIALIZE, vec![0x0700_0000, 0x1000, 0x0050_0000], vec![]);
    assert_eq!(ldr_ro::command(&host, &process, TLS, &unmapped).words, vec![0xD8A1_2C08]);
    // a CRS buffer that is not a CRS: mapped, the rebase refuses it, the mapping is undone
    let bad = request(ldr_ro::INITIALIZE, vec![HEAP, 0x1000, 0x0050_0000], vec![]);
    assert_eq!(ldr_ro::command(&host, &process, TLS, &bad).words, vec![0xD901_2C11], "format error 0x11");
    assert_eq!(process.memory.query(0x0050_0000).state, runtime3ds::mem::State::Free, "unmapped again");
    assert!(ldr_ro::command(&host, &process, TLS, &request(0x0042, vec![], vec![])).words[0] == R_INVALID_CMD);
}
