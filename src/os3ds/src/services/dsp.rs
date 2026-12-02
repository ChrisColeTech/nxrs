//! dsp::DSP (3dbrew `DSP Services`; Azahar `core/hle/service/dsp/dsp_dsp.cpp`) over the HLE audio
//! firmware in `crate::dsp`: the pipes, RecvData, the interrupt events, address conversion. The
//! first Audio-pipe Initialize starts the DSP's frame clock (a host thread, one frame every 160
//! samples at 32,728 Hz): each frame is mixed from the title's voices, written back into the
//! shared regions, signalled through the pipe interrupt, and played on the engine's sound card
//! (`nxos::media::sink`, 48 kHz).

use crate::dsp::{self, Bus, Dsp, Interrupt, Stats};
use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const RECV_DATA: u32 = 0x0001;
pub const RECV_DATA_IS_READY: u32 = 0x0002;
pub const SEND_DATA: u32 = 0x0003;
pub const SEND_DATA_IS_EMPTY: u32 = 0x0004;
pub const SET_SEMAPHORE: u32 = 0x0007;
pub const CONVERT_PROCESS_ADDRESS_FROM_DSP_DRAM: u32 = 0x000C;
pub const WRITE_PROCESS_PIPE: u32 = 0x000D;
pub const READ_PIPE: u32 = 0x000E;
pub const GET_PIPE_READABLE_SIZE: u32 = 0x000F;
pub const READ_PIPE_IF_POSSIBLE: u32 = 0x0010;
pub const LOAD_COMPONENT: u32 = 0x0011;
pub const UNLOAD_COMPONENT: u32 = 0x0012;
pub const FLUSH_DATA_CACHE: u32 = 0x0013;
pub const INVALIDATE_DATA_CACHE: u32 = 0x0014;
pub const REGISTER_INTERRUPT_EVENTS: u32 = 0x0015;
pub const GET_SEMAPHORE_EVENT_HANDLE: u32 = 0x0016;
pub const SET_SEMAPHORE_MASK: u32 = 0x0017;
pub const GET_HEADPHONE_STATUS: u32 = 0x001F;
pub const FORCE_HEADPHONE_OUT: u32 = 0x0020;

/// one audio frame: 160 samples at 32,728 Hz
pub const FRAME: Duration = Duration::from_nanos(160 * 1_000_000_000 / dsp::shared::RATE as u64);

/// the DSP's DRAM as the app sees it (3dbrew DSP:ConvertProcessAddressFromDspDram)
pub fn dram_address(dsp_address: u32) -> u32 {
    (dsp_address << 1).wrapping_add(0x1FF4_0000)
}

/// guest memory for the DSP: the DSP RAM at 0x1FF00000 (identity), the voices' buffers by
/// physical address (FCRAM = the linear heap, VRAM)
pub struct GuestBus<'a>(pub &'a runtime3ds::mem::Memory);

impl Bus for GuestBus<'_> {
    fn read(&self, address: u32, out: &mut [u8]) {
        self.0.read_bytes(address, out);
    }
    fn write(&self, address: u32, bytes: &[u8]) {
        self.0.write_bytes(address, bytes);
    }
    fn read_phys(&self, address: u32, out: &mut [u8]) -> bool {
        let dsp_ram = dsp::shared::DSP_RAM..dsp::shared::DSP_RAM + dsp::shared::DSP_RAM_SIZE;
        let virt = if dsp_ram.contains(&address) {
            Some(address)
        } else {
            crate::services::gsp::phys_to_virt(self.0, address)
        };
        match virt {
            Some(v) => {
                self.0.read_bytes(v, out);
                true
            }
            None => false,
        }
    }
}

/// the DSP and what the service keeps beside it
#[derive(Default)]
pub struct DspHost {
    pub dsp: Mutex<Dsp>,
    /// interrupt events: type 0, type 1, then the 8 pipes
    events: Mutex<[u32; 2 + dsp::PIPES]>,
    running: AtomicBool,
    /// the frames are ticked by the caller (unit tests: no clock thread, no sound card)
    pub manual_clock: AtomicBool,
    /// the sound card's line for this run (device, played, underruns), filled at the end
    pub sink_report: Mutex<Vec<String>>,
    pub sent_frames: Mutex<u64>,
}

impl DspHost {
    fn event_of(&self, interrupt: Interrupt) -> u32 {
        let events = self.events.lock().unwrap();
        match interrupt {
            Interrupt::Zero => events[0],
            Interrupt::One => events[1],
            Interrupt::Pipe(pipe) => events.get(2 + pipe).copied().unwrap_or(0),
        }
    }

    fn raise(&self, process: &Process3ds, interrupts: &[Interrupt]) {
        for &interrupt in interrupts {
            let event = self.event_of(interrupt);
            if event != 0 {
                process.signal_event(event);
            }
        }
    }

    pub fn stats(&self) -> Stats {
        self.dsp.lock().unwrap().stats
    }

    /// the frame clock: from the first Initialize to the end of the run
    fn start(self: &Arc<Self>, process: &Process3ds) {
        if self.manual_clock.load(Ordering::Acquire) || self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let host = Arc::clone(self);
        let process = process as *const Process3ds as usize;
        std::thread::Builder::new()
            .name("os3ds-dsp".into())
            .spawn(move || {
                // safe: the harness keeps the process alive until every thread it started is joined
                let process = unsafe { &*(process as *const Process3ds) };
                host.run(process);
            })
            .ok();
    }

    fn run(&self, process: &Process3ds) {
        let bus = GuestBus(&process.memory);
        let stream = nxos::media::sink::open("3ds dsp");
        stream.start();
        let mut resampler = dsp::mixer::Resampler::new(dsp::shared::RATE, nxos::media::sink::RATE);
        let mut next = Instant::now();
        let mut tag = 0u64;
        let mut ticks = 0u64;
        while !process.stopped() {
            next += FRAME;
            let (frame, interrupts) = self.dsp.lock().unwrap().tick(&bus);
            self.raise(process, &interrupts);
            ticks += 1;
            if ticks % 1024 == 0 {
                // about every 5 s: what the voices did, for the boot log
                let dsp = self.dsp.lock().unwrap();
                let s = dsp.stats;
                process.say(format!(
                    "dsp: {} frames ({} submitted by the title, {} with sound, {} with a voice, at most {} voices, {} enables, {} buffers started, {} dropped (last at {:#x})); voices {}",
                    s.frames,
                    s.title_frames,
                    s.frames_with_sound,
                    s.voice_frames,
                    s.max_voices,
                    s.enables,
                    s.buffers_started,
                    dsp::source::DROPPED.load(Ordering::Relaxed),
                    dsp::source::LAST_DROPPED.load(Ordering::Relaxed),
                    dsp.voices_summary()
                ));
            }
            if let Some(frame) = frame {
                stream.append_i16(tag, &resampler.push(&frame));
                tag += 1;
                *self.sent_frames.lock().unwrap() += 1;
            }
            while stream.released().is_some() {}
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_millis(100) {
                // the host fell behind by more than 100 ms: the clock restarts from now
                next = now;
            }
        }
        // let the queued sound play out, then the sink's numbers for the log
        std::thread::sleep(Duration::from_millis(150));
        *self.sink_report.lock().unwrap() = nxos::media::sink::report();
        stream.close();
    }
}

/// a static buffer descriptor's size (3dbrew `IPC`: bits 14-31)
fn static_size(descriptor: u32) -> usize {
    (descriptor >> 14) as usize
}

pub fn command(host: &Host, process: &Process3ds, tls: u32, request: &Request) -> Reply {
    let dsp_host = &host.dsp;
    match request.cmd {
        LOAD_COMPONENT => {
            // 3dbrew DSP:LoadComponent (0x001100C2): size, program mask, data mask; translate: the
            // component buffer. The HLE firmware needs no program bytes; the reply is the real one.
            host.say(format!(
                "dsp: LoadComponent ({:#x} bytes, program mask {:#x}, data mask {:#x}): the HLE audio firmware serves it",
                request.word(0),
                request.word(1) & 0xFFFF,
                request.word(2) & 0xFFFF
            ));
            let descriptor = request.translated.first().copied().unwrap_or(0);
            let buffer = request.translated.get(1).copied().unwrap_or(0);
            Reply::new(vec![R_OK, 1, descriptor, buffer], 2)
        }
        UNLOAD_COMPONENT => Reply::ok(),
        // the host's view of guest memory is always coherent
        FLUSH_DATA_CACHE | INVALIDATE_DATA_CACHE => Reply::ok(),
        CONVERT_PROCESS_ADDRESS_FROM_DSP_DRAM => Reply::new(vec![R_OK, dram_address(request.word(0))], 0),
        RECV_DATA => {
            let value = dsp_host.dsp.lock().unwrap().recv_data();
            Reply::new(vec![R_OK, value as u32], 0)
        }
        RECV_DATA_IS_READY => {
            let ready = dsp_host.dsp.lock().unwrap().recv_data_ready();
            Reply::new(vec![R_OK, ready as u32], 0)
        }
        // the HLE firmware does not wait on the semaphore (Azahar: SetSemaphore does nothing)
        SET_SEMAPHORE | SET_SEMAPHORE_MASK => Reply::ok(),
        WRITE_PROCESS_PIPE => {
            let (channel, size) = (request.word(0) as usize, request.word(1) as usize);
            let descriptor = request.translated.first().copied().unwrap_or(0);
            let buffer = request.translated.get(1).copied().unwrap_or(0);
            let len = size.min(static_size(descriptor));
            let mut bytes = vec![0u8; len];
            process.memory.read_bytes(buffer, &mut bytes);
            // RE'd (Azahar): titles pass stack garbage in the Audio command's bytes 2-3
            if channel == dsp::PIPE_AUDIO && bytes.len() >= 4 {
                bytes[2] = 0;
                bytes[3] = 0;
            }
            let bus = GuestBus(&process.memory);
            let result = dsp_host.dsp.lock().unwrap().pipe_write(&bus, channel, &bytes);
            let notes: Vec<String> = std::mem::take(&mut dsp_host.dsp.lock().unwrap().notes);
            for note in notes {
                host.say(note);
            }
            match result {
                Ok(interrupts) => {
                    if dsp_host.dsp.lock().unwrap().state == dsp::State::On {
                        host.dsp_start(process);
                    }
                    dsp_host.raise(process, &interrupts);
                    Reply::ok()
                }
                Err(line) => {
                    host.gap(line);
                    Reply::err(R_INVALID_CMD)
                }
            }
        }
        READ_PIPE | READ_PIPE_IF_POSSIBLE => {
            let (channel, size) = (request.word(0) as usize, (request.word(2) & 0xFFFF) as usize);
            let mut dsp = dsp_host.dsp.lock().unwrap();
            let readable = dsp.readable(channel);
            let bytes = if readable >= size { dsp.pipe_read(channel, size) } else { Vec::new() };
            drop(dsp);
            if request.cmd == READ_PIPE && bytes.len() < size {
                // the hardware hangs here; no title should ask for more than the pipe holds
                host.gap(format!("dsp: ReadPipe of {size} bytes from pipe {channel} holding {readable}"));
            }
            // the reply's static buffer: the receiving thread's static buffer 0 (TLS+0x184)
            let target = process.memory.read32(tls.wrapping_add(0x184));
            process.memory.write_bytes(target, &bytes);
            let descriptor = ((bytes.len() as u32) << 14) | 2;
            host.say(format!("dsp: read pipe {channel}: {} of {size} bytes ({readable} held)", bytes.len()));
            if request.cmd == READ_PIPE {
                Reply::new(vec![R_OK, descriptor, target], 2)
            } else {
                Reply::new(vec![R_OK, bytes.len() as u32, descriptor, target], 2)
            }
        }
        GET_PIPE_READABLE_SIZE => {
            let readable = dsp_host.dsp.lock().unwrap().readable(request.word(0) as usize);
            Reply::new(vec![R_OK, readable as u32 & 0xFFFF], 0)
        }
        GET_SEMAPHORE_EVENT_HANDLE => {
            let event = process.create_event(0);
            host.say(format!("dsp: GetSemaphoreEventHandle -> {event:#x}"));
            Reply::new(vec![R_OK, 0, event], 2)
        }
        REGISTER_INTERRUPT_EVENTS => {
            let (interrupt, channel) = (request.word(0) as usize, request.word(1) as usize);
            let event = request.translated.get(1).copied().unwrap_or(0);
            let slot = match interrupt {
                0 => Some(0),
                1 => Some(1),
                2 if channel < dsp::PIPES => Some(2 + channel),
                _ => None,
            };
            let Some(slot) = slot else {
                host.gap(format!("dsp: RegisterInterruptEvents interrupt {interrupt} channel {channel} is out of range"));
                return Reply::err(R_INVALID_CMD);
            };
            dsp_host.events.lock().unwrap()[slot] = event;
            host.say(format!("dsp: RegisterInterruptEvents interrupt {interrupt} channel {channel} event {event:#x}"));
            Reply::ok()
        }
        // 0 = no headphones
        GET_HEADPHONE_STATUS => Reply::new(vec![R_OK, 0], 0),
        FORCE_HEADPHONE_OUT => Reply::ok(),
        SEND_DATA | SEND_DATA_IS_EMPTY => {
            host.gap(format!(
                "dsp: command {:#06x} (the DSP's raw data registers) is not part of the audio firmware's protocol",
                request.cmd
            ));
            Reply::err(R_INVALID_CMD)
        }
        other => {
            host.gap(format!("dsp: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

impl Host {
    /// starts the DSP's frame clock (once)
    pub fn dsp_start(&self, process: &Process3ds) {
        self.dsp.start(process);
    }
}
