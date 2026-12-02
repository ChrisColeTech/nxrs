//! The DSP: an HLE of the standard audio firmware the title loads (3DS-W5; the choice and its
//! reasons are in `docs/waves/3DS-W5.md`). The firmware's whole interface to the ARM11 is the
//! pipes (the Audio pipe's state changes in, the structure addresses out), the two
//! double-buffered regions of DSP RAM (`shared`), and the pipe interrupt it raises every audio
//! frame. This module runs that interface: every 160-sample frame (32,728 Hz) it reads the region
//! the title last submitted, plays the 24 voices (`source`), mixes them (`mixer`), writes the
//! statuses and the final samples into the other region, raises the interrupt, and hands the
//! frame to the host's sound card (the engine's media sink).
//!
//! Sources: Azahar `audio_core/hle/hle.cpp` (pipes, state changes, region choice, tick order),
//! `core/hle/service/dsp/dsp_dsp.cpp` (the service side).

pub mod mixer;
pub mod shared;
pub mod source;

use shared::{REGION0, REGION1, REGION_SIZE, SAMPLES, SOURCES};
use source::{QuadFrame, Source};

/// guest memory as the DSP sees it
pub trait Bus {
    /// the application's view (the DSP RAM regions live at 0x1FF00000)
    fn read(&self, address: u32, out: &mut [u8]);
    fn write(&self, address: u32, bytes: &[u8]);
    /// a physical address (the voices' buffers); false when no memory backs it
    fn read_phys(&self, address: u32, out: &mut [u8]) -> bool;
}

pub const PIPES: usize = 8;
pub const PIPE_DEBUG: usize = 0;
pub const PIPE_AUDIO: usize = 2;
pub const PIPE_BINARY: usize = 3;

/// the interrupt types of RegisterInterruptEvents
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupt {
    Zero,
    One,
    Pipe(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    On,
    Sleeping,
}

/// what the frames carried (the report's audio numbers)
#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub frames: u64,
    pub frames_with_sound: u64,
    pub sum_squares: f64,
    pub samples: u64,
    pub peak: i32,
    /// frames in which at least one voice was enabled
    pub voice_frames: u64,
    pub max_voices: usize,
    pub buffers_started: u64,
    /// voices that went from disabled to enabled
    pub enables: u64,
    /// frames in which the title had submitted a new region (its frame counter moved)
    pub title_frames: u64,
    pub last_counter: u16,
}

impl Stats {
    /// RMS of every final sample so far, in dBFS (None before any frame)
    pub fn rms_dbfs(&self) -> Option<f64> {
        if self.samples == 0 {
            return None;
        }
        let rms = (self.sum_squares / self.samples as f64).sqrt() / 32768.0;
        Some(if rms > 0.0 { 20.0 * rms.log10() } else { f64::NEG_INFINITY })
    }
}

pub struct Dsp {
    pub state: State,
    pipes: [Vec<u8>; PIPES],
    sleep_pending: bool,
    sleep_reply_frames: u32,
    sources: Vec<Source>,
    mixers: mixer::Mixers,
    backup: Option<Vec<u8>>,
    pub stats: Stats,
    /// one line per new kind of event, for the boot log
    pub notes: Vec<String>,
}

impl Default for Dsp {
    fn default() -> Dsp {
        Dsp::new()
    }
}

impl Dsp {
    pub fn new() -> Dsp {
        Dsp {
            state: State::Off,
            pipes: Default::default(),
            sleep_pending: false,
            sleep_reply_frames: 0,
            sources: (0..SOURCES).map(Source::new).collect(),
            mixers: mixer::Mixers::default(),
            backup: None,
            stats: Stats::default(),
            notes: Vec::new(),
        }
    }

    fn reset_pipes(&mut self) {
        for pipe in self.pipes.iter_mut() {
            pipe.clear();
        }
    }

    /// the 15 structure addresses into the Audio pipe (count first, little-endian u16s)
    fn write_struct_addresses(&mut self) {
        let addresses = shared::struct_addresses();
        let pipe = &mut self.pipes[PIPE_AUDIO];
        pipe.extend_from_slice(&(addresses.len() as u16).to_le_bytes());
        for address in addresses {
            pipe.extend_from_slice(&address.to_le_bytes());
        }
    }

    /// WriteProcessPipe. Returns the interrupts the write raises, or an error line for a pipe
    /// this firmware does not serve.
    pub fn pipe_write(&mut self, bus: &dyn Bus, pipe: usize, bytes: &[u8]) -> Result<Vec<Interrupt>, String> {
        match pipe {
            PIPE_AUDIO => {
                if bytes.len() != 4 {
                    return Err(format!("dsp: Audio pipe write of {} bytes (the firmware takes 4)", bytes.len()));
                }
                self.finish_pending_sleep(bus);
                self.sleep_reply_frames = 0;
                match bytes[0] {
                    0 => {
                        // Initialize: the DSP's memory starts clean
                        let zero = vec![0u8; shared::DSP_RAM_SIZE as usize];
                        bus.write(shared::DSP_RAM, &zero);
                        self.mixers = mixer::Mixers::default();
                        for source in self.sources.iter_mut() {
                            source.reset();
                        }
                        self.reset_pipes();
                        self.write_struct_addresses();
                        self.state = State::On;
                        self.notes.push("dsp: Audio pipe Initialize -> 15 structure addresses, DSP on".into());
                        Ok(vec![Interrupt::Pipe(PIPE_AUDIO)])
                    }
                    1 => {
                        self.state = State::Off;
                        self.notes.push("dsp: Audio pipe Shutdown -> DSP off".into());
                        Ok(vec![])
                    }
                    2 => {
                        // Wakeup: the regions as they were at Sleep (the voices restart)
                        if let Some(backup) = self.backup.take() {
                            bus.write(shared::DSP_RAM, &backup);
                        }
                        self.mixers = mixer::Mixers::default();
                        for source in self.sources.iter_mut() {
                            source.reset();
                        }
                        self.reset_pipes();
                        self.write_struct_addresses();
                        self.state = State::On;
                        self.notes.push("dsp: Audio pipe Wakeup -> DSP on".into());
                        Ok(vec![Interrupt::Pipe(PIPE_AUDIO)])
                    }
                    3 => {
                        // Sleep: taken at the next frame, replied to two frames later
                        self.sleep_pending = true;
                        self.notes.push("dsp: Audio pipe Sleep requested".into());
                        Ok(vec![])
                    }
                    other => {
                        self.state = State::Off;
                        Err(format!("dsp: Audio pipe state change {other} is unknown (DSP off)"))
                    }
                }
            }
            other => Err(format!(
                "dsp: pipe {other} write of {} bytes: only the Audio pipe is served (the Binary pipe is the AAC decoder)",
                bytes.len()
            )),
        }
    }

    fn finish_pending_sleep(&mut self, bus: &dyn Bus) {
        if !self.sleep_pending {
            return;
        }
        self.sleep_pending = false;
        let mut backup = vec![0u8; shared::DSP_RAM_SIZE as usize];
        bus.read(shared::DSP_RAM, &mut backup);
        self.backup = Some(backup);
        self.write_struct_addresses();
        self.state = State::Sleeping;
    }

    /// the enabled voices, one `id:format/buffer@position+queued` entry each, for the boot log
    pub fn voices_summary(&self) -> String {
        let list: Vec<String> = self.sources.iter().filter_map(|s| s.summary()).collect();
        if list.is_empty() {
            "none enabled".into()
        } else {
            list.join(" ")
        }
    }

    pub fn readable(&self, pipe: usize) -> usize {
        self.pipes.get(pipe).map(|p| p.len()).unwrap_or(0)
    }

    /// up to `len` bytes from a pipe (fewer when it holds fewer)
    pub fn pipe_read(&mut self, pipe: usize, len: usize) -> Vec<u8> {
        let Some(data) = self.pipes.get_mut(pipe) else {
            return Vec::new();
        };
        let len = len.min(data.len());
        data.drain(..len).collect()
    }

    /// RecvData register 0: 0 while the DSP runs, 1 once it is off or asleep (or about to be)
    pub fn recv_data(&self) -> u16 {
        if self.sleep_pending || self.sleep_reply_frames > 0 {
            return 1;
        }
        match self.state {
            State::On => 0,
            State::Off | State::Sleeping => 1,
        }
    }

    pub fn recv_data_ready(&self) -> bool {
        !self.sleep_pending && self.sleep_reply_frames == 0
    }

    /// one audio frame. Returns the final frame (when on) and the interrupts to raise.
    pub fn tick(&mut self, bus: &dyn Bus) -> (Option<[[i16; 2]; SAMPLES]>, Vec<Interrupt>) {
        let mut interrupts = Vec::new();
        if self.sleep_pending {
            self.finish_pending_sleep(bus);
            self.sleep_reply_frames = 2;
        } else if self.sleep_reply_frames > 0 {
            self.sleep_reply_frames -= 1;
            if self.sleep_reply_frames == 0 {
                interrupts.push(Interrupt::Zero);
            }
        }
        if self.state != State::On {
            return (None, interrupts);
        }
        let frame = self.generate(bus);
        interrupts.push(Interrupt::Pipe(PIPE_AUDIO));
        (Some(frame), interrupts)
    }

    fn generate(&mut self, bus: &dyn Bus) -> [[i16; 2]; SAMPLES] {
        let mut regions = [vec![0u8; REGION_SIZE], vec![0u8; REGION_SIZE]];
        bus.read(REGION0, &mut regions[0]);
        bus.read(REGION1, &mut regions[1]);
        let counter = |r: &Vec<u8>| shared::u16_at(r, shared::FRAME_COUNTER);
        let ri = shared::read_region(counter(&regions[0]), counter(&regions[1]));
        let newest = counter(&regions[ri]);
        if newest != self.stats.last_counter {
            self.stats.last_counter = newest;
            self.stats.title_frames += 1;
        }
        let (read_base, write_base) = if ri == 0 { (REGION0, REGION1) } else { (REGION1, REGION0) };
        let [r0, r1] = &mut regions;
        let (read, write) = if ri == 0 { (r0, r1) } else { (r1, r0) };

        let mut mixes: [QuadFrame; 3] = [[[0; 4]; SAMPLES]; 3];
        let mut statuses = vec![0u8; SOURCES * shared::SOURCE_STATUS_SIZE];
        let mut voices = 0;
        for (i, source) in self.sources.iter_mut().enumerate() {
            let at = shared::SOURCE_CONFIG + i * shared::SOURCE_CONFIG_SIZE;
            let config = &read[at..at + shared::SOURCE_CONFIG_SIZE];
            let coeffs = &read[shared::ADPCM_COEFFS + i * 32..shared::ADPCM_COEFFS + i * 32 + 32];
            let before = source.playing_id();
            let was_enabled = source.enabled;
            let (parsed, status) = source.tick(bus, config, coeffs);
            if parsed.clear_dirty {
                bus.write(read_base + (at + shared::src::DIRTY) as u32, &[0; 4]);
            }
            if parsed.clear_buffers_dirty {
                bus.write(read_base + (at + shared::src::BUFFERS_DIRTY) as u32, &[0; 2]);
            }
            if source.playing_id().is_some() && source.playing_id() != before {
                self.stats.buffers_started += 1;
            }
            if source.enabled && !was_enabled {
                self.stats.enables += 1;
            }
            if source.enabled {
                voices += 1;
            }
            statuses[i * 12..i * 12 + 12].copy_from_slice(&status);
            for (mix, dest) in mixes.iter_mut().enumerate() {
                source.mix_into(dest, mix);
            }
        }
        bus.write(write_base + shared::SOURCE_STATUS as u32, &statuses);

        let config = &read[shared::DSP_CONFIG..shared::DSP_CONFIG + 196];
        let read_mix = &read[shared::INTERMEDIATE..shared::INTERMEDIATE + 2 * shared::MIX_SAMPLES_SIZE];
        let write_mix = &mut write[shared::INTERMEDIATE..shared::INTERMEDIATE + 2 * shared::MIX_SAMPLES_SIZE];
        let (clear, frame) = self.mixers.tick(config, read_mix, write_mix, &mixes);
        if clear {
            bus.write(read_base + (shared::DSP_CONFIG + shared::cfg::DIRTY) as u32, &[0; 4]);
        }
        bus.write(write_base + shared::INTERMEDIATE as u32, write_mix);
        // the DSP status: nothing dropped
        bus.write(write_base + shared::DSP_STATUS as u32, &[0; 4]);
        let mut samples = vec![0u8; SAMPLES * 4];
        for (s, pair) in frame.iter().enumerate() {
            shared::put_u16(&mut samples, s * 4, pair[0] as u16);
            shared::put_u16(&mut samples, s * 4 + 2, pair[1] as u16);
        }
        bus.write(write_base + shared::FINAL_SAMPLES as u32, &samples);

        if self.mixers.effects_requested {
            self.mixers.effects_requested = false;
            self.notes.push("dsp: the title enabled a delay/reverb effect (not built; the dry mix plays)".into());
        }
        let stats = &mut self.stats;
        stats.frames += 1;
        stats.max_voices = stats.max_voices.max(voices);
        if voices > 0 {
            stats.voice_frames += 1;
        }
        let mut loud = false;
        for pair in frame.iter() {
            for &v in pair {
                stats.sum_squares += (v as f64) * (v as f64);
                stats.peak = stats.peak.max((v as i32).abs());
                loud |= v != 0;
            }
        }
        stats.samples += (SAMPLES * 2) as u64;
        if loud {
            stats.frames_with_sound += 1;
        }
        frame
    }
}
