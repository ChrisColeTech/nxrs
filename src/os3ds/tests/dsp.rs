//! The HLE audio firmware: the Audio pipe protocol, the region/frame protocol, decode, mixing and
//! the output resampler, over a memory mock (DSP RAM at 0x1FF00000, FCRAM at physical 0x20000000).

use os3ds::dsp::mixer::{Mixers, Resampler};
use os3ds::dsp::shared::{self, cfg, src, REGION0, REGION1, SAMPLES};
use os3ds::dsp::source::{adpcm_sample, decode_pcm, PCM16};
use os3ds::dsp::{Bus, Dsp, Interrupt, State, PIPE_AUDIO};
use std::cell::RefCell;

const FCRAM: u32 = 0x2000_0000;

struct Mock {
    dsp_ram: RefCell<Vec<u8>>,
    fcram: RefCell<Vec<u8>>,
}

impl Mock {
    fn new() -> Mock {
        Mock { dsp_ram: RefCell::new(vec![0; 0x8_0000]), fcram: RefCell::new(vec![0; 0x10_0000]) }
    }
    fn region(&self, base: u32) -> Vec<u8> {
        let mut out = vec![0u8; shared::REGION_SIZE];
        self.read(base, &mut out);
        out
    }
    fn poke(&self, address: u32, bytes: &[u8]) {
        self.write(address, bytes);
    }
}

impl Bus for Mock {
    fn read(&self, address: u32, out: &mut [u8]) {
        let at = (address - shared::DSP_RAM) as usize;
        out.copy_from_slice(&self.dsp_ram.borrow()[at..at + out.len()]);
    }
    fn write(&self, address: u32, bytes: &[u8]) {
        let at = (address - shared::DSP_RAM) as usize;
        self.dsp_ram.borrow_mut()[at..at + bytes.len()].copy_from_slice(bytes);
    }
    fn read_phys(&self, address: u32, out: &mut [u8]) -> bool {
        if !(FCRAM..FCRAM + 0x10_0000).contains(&address) {
            return false;
        }
        let at = (address - FCRAM) as usize;
        let fcram = self.fcram.borrow();
        for (i, b) in out.iter_mut().enumerate() {
            *b = fcram.get(at + i).copied().unwrap_or(0);
        }
        true
    }
}

fn initialize(dsp: &mut Dsp, bus: &Mock) -> Vec<Interrupt> {
    dsp.pipe_write(bus, PIPE_AUDIO, &[0, 0, 0, 0]).expect("Initialize")
}

#[test]
fn the_struct_addresses_are_the_firmware_layout() {
    // Azahar's table (shared_memory.h): status 0x8400 ... frame counter 0xBFFF
    let a = shared::struct_addresses();
    assert_eq!(a[0], 0xBFFF, "frame counter");
    assert_eq!(a[1], 0x9E92, "source configurations");
    assert_eq!(a[2], 0x8680, "source statuses");
    assert_eq!(a[3], 0xA792, "ADPCM coefficients");
    assert_eq!(a[4], 0x9430, "DSP configuration");
    assert_eq!(a[5], 0x8400, "DSP status");
    assert_eq!(a[6], 0x8540, "final samples");
    assert_eq!(a[7], 0x9492, "intermediate mix samples");
    assert_eq!(a[8], 0x8710, "compressor");
    assert_eq!(a[9], 0x8410, "debug");
    assert_eq!(&a[10..], &[0xA912, 0xAA12, 0xAAD2, 0xAC52, 0xAC5C]);
}

#[test]
fn initialize_answers_the_audio_pipe_with_the_addresses_and_raises_the_pipe_interrupt() {
    let bus = Mock::new();
    let mut dsp = Dsp::new();
    assert_eq!(dsp.recv_data(), 1, "off before Initialize");
    let interrupts = initialize(&mut dsp, &bus);
    assert_eq!(interrupts, vec![Interrupt::Pipe(PIPE_AUDIO)]);
    assert_eq!(dsp.state, State::On);
    assert_eq!(dsp.recv_data(), 0);
    assert_eq!(dsp.readable(PIPE_AUDIO), 32, "count + 15 addresses");
    // the title reads the count, then the addresses (ReadPipeIfPossible twice)
    let count = dsp.pipe_read(PIPE_AUDIO, 2);
    assert_eq!(u16::from_le_bytes([count[0], count[1]]), 15);
    let rest = dsp.pipe_read(PIPE_AUDIO, 30);
    assert_eq!(u16::from_le_bytes([rest[0], rest[1]]), 0xBFFF);
    assert_eq!(dsp.readable(PIPE_AUDIO), 0);
    // a read past the end returns what is there (ReadPipeIfPossible answers 0 bytes)
    assert!(dsp.pipe_read(PIPE_AUDIO, 2).is_empty());
    // a wrong-sized Audio write and the unserved pipes are refused, not answered
    assert!(dsp.pipe_write(&bus, PIPE_AUDIO, &[0, 0]).is_err());
    assert!(dsp.pipe_write(&bus, 3, &[0; 32]).is_err());
}

#[test]
fn shutdown_and_sleep_follow_the_firmware() {
    let bus = Mock::new();
    let mut dsp = Dsp::new();
    initialize(&mut dsp, &bus);
    dsp.pipe_write(&bus, PIPE_AUDIO, &[3, 0, 0, 0]).unwrap();
    assert_eq!(dsp.recv_data(), 1, "a pending sleep reads as asleep");
    assert!(!dsp.recv_data_ready());
    let (_, i1) = dsp.tick(&bus);
    assert!(i1.is_empty(), "the sleep is taken, no frame");
    let (_, i2) = dsp.tick(&bus);
    assert!(i2.is_empty());
    let (_, i3) = dsp.tick(&bus);
    assert_eq!(i3, vec![Interrupt::Zero], "the reply interrupt two frames after");
    assert!(dsp.recv_data_ready());
    assert_eq!(dsp.state, State::Sleeping);
    dsp.pipe_write(&bus, PIPE_AUDIO, &[2, 0, 0, 0]).unwrap();
    assert_eq!(dsp.state, State::On);
    dsp.pipe_write(&bus, PIPE_AUDIO, &[1, 0, 0, 0]).unwrap();
    assert_eq!(dsp.state, State::Off);
    assert_eq!(dsp.tick(&bus).0, None, "no frames while off");
}

#[test]
fn the_read_region_is_the_newer_counter_with_wraparound() {
    assert_eq!(shared::read_region(5, 4), 0);
    assert_eq!(shared::read_region(4, 5), 1);
    assert_eq!(shared::read_region(0xFFFF, 0), 1, "region 1 wrapped past region 0");
    assert_eq!(shared::read_region(0, 0xFFFF), 0);
    assert_eq!(shared::read_region(0xFFFF, 0xFFFE), 0);
}

#[test]
fn middle_endian_u32_swaps_halves() {
    let mut b = [0u8; 4];
    shared::put_dsp_u32(&mut b, 0, 0x1234_5678);
    assert_eq!(b, [0x34, 0x12, 0x78, 0x56]);
    assert_eq!(shared::dsp_u32_at(&b, 0), 0x1234_5678);
}

#[test]
fn adpcm_and_pcm_decode() {
    // scale 1 << 2, coefficient pair 1 = (2048, 0): y = x*4 + y1 (11-bit fixed point)
    let mut coeffs = [0i16; 16];
    coeffs[2] = 2048;
    let mut yn = [0i16; 2];
    let header = 0x12;
    assert_eq!(adpcm_sample(0x3, header, &coeffs, &mut yn), 12);
    assert_eq!(adpcm_sample(0xF, header, &coeffs, &mut yn), 8, "nibble 0xF is -1: 12 - 4");
    assert_eq!(yn, [8, 12]);
    // clamping
    let mut yn = [32767, 0];
    assert_eq!(adpcm_sample(0x7, 0x1F, &coeffs, &mut yn), 32767);
    assert_eq!(decode_pcm(&[0x80, 0x7F], 0, false), vec![[-32768, -32768], [0x7F00, 0x7F00]]);
    assert_eq!(decode_pcm(&[1, 0, 2, 0], PCM16, true), vec![[1, 2]]);
}

/// one PCM16 mono voice on mix 0 (gains L/R 1.0), master volume 1.0, written into region 0 with
/// the newer counter
fn configure_voice(bus: &Mock, samples: &[i16], looping: bool) {
    let mut pcm = Vec::new();
    for s in samples {
        pcm.extend_from_slice(&s.to_le_bytes());
    }
    bus.fcram.borrow_mut()[0x1000..0x1000 + pcm.len()].copy_from_slice(&pcm);
    let mut c = vec![0u8; shared::SOURCE_CONFIG_SIZE];
    shared::put_u32(&mut c, src::GAIN, 1f32.to_bits());
    shared::put_u32(&mut c, src::GAIN + 4, 1f32.to_bits());
    shared::put_u32(&mut c, src::RATE, 1f32.to_bits());
    c[src::INTERPOLATION] = 1;
    c[src::ENABLE] = 1;
    shared::put_dsp_u32(&mut c, src::ADDRESS, FCRAM + 0x1000);
    shared::put_dsp_u32(&mut c, src::LENGTH, samples.len() as u32);
    shared::put_u16(&mut c, src::FLAGS1, (1 << 0) | (PCM16 << 2)); // mono, PCM16
    shared::put_u16(&mut c, src::FLAGS2, if looping { 2 } else { 0 });
    shared::put_u16(&mut c, src::BUFFER_ID, 7);
    shared::put_u32(
        &mut c,
        src::DIRTY,
        src::ENABLE_DIRTY | src::RATE_DIRTY | src::INTERPOLATION_DIRTY | src::GAIN0_DIRTY | src::EMBEDDED_DIRTY,
    );
    bus.poke(REGION0 + shared::SOURCE_CONFIG as u32, &c);
    let mut d = vec![0u8; 8];
    shared::put_u32(&mut d, cfg::DIRTY, cfg::MASTER_VOLUME_DIRTY);
    shared::put_u32(&mut d, cfg::MASTER_VOLUME, 1f32.to_bits());
    bus.poke(REGION0 + shared::DSP_CONFIG as u32, &d);
    bus.poke(REGION0 + shared::FRAME_COUNTER as u32, &2u16.to_le_bytes());
    bus.poke(REGION1 + shared::FRAME_COUNTER as u32, &1u16.to_le_bytes());
}

#[test]
fn a_pcm16_voice_plays_into_the_final_mix_and_reports_its_status() {
    let bus = Mock::new();
    let mut dsp = Dsp::new();
    initialize(&mut dsp, &bus);
    let samples: Vec<i16> = (0..400).map(|i| (i * 50) as i16).collect();
    configure_voice(&bus, &samples, false);
    // frame 1: the configuration is parsed and the buffer dequeued (the firmware's silent frame)
    let (frame, interrupts) = dsp.tick(&bus);
    assert_eq!(interrupts, vec![Interrupt::Pipe(PIPE_AUDIO)]);
    assert!(frame.unwrap().iter().all(|s| *s == [0, 0]));
    let read = bus.region(REGION0);
    assert_eq!(shared::u32_at(&read, shared::SOURCE_CONFIG + src::DIRTY), 0, "dirty cleared in the read region");
    assert_eq!(shared::u32_at(&read, shared::DSP_CONFIG + cfg::DIRTY), 0);
    let write = bus.region(REGION1);
    let status = &write[shared::SOURCE_STATUS..shared::SOURCE_STATUS + 12];
    assert_eq!(status[0], 1, "enabled");
    assert_eq!(shared::u16_at(status, 8), 7, "current buffer id");
    // frame 2: the samples, two behind (the resampler's history), at full gain on both sides
    let frame = dsp.tick(&bus).0.unwrap();
    assert_eq!(frame[0], [0, 0]);
    assert_eq!(frame[2], [0, 0]);
    assert_eq!(frame[3], [50, 50]);
    assert_eq!(frame[100], [98 * 50, 98 * 50]);
    // the final samples are in the write region (region 1: region 0 is the newer one)
    let write = bus.region(REGION1);
    let at = shared::FINAL_SAMPLES + 100 * 4;
    assert_eq!(shared::u16_at(&write, at) as i16, 98 * 50);
    let position = shared::dsp_u32_at(&write, shared::SOURCE_STATUS + 4);
    assert!((158..=162).contains(&position), "position {position}");
    // frames 3-4: the buffer ends; then the voice turns itself off and reports the last id
    dsp.tick(&bus);
    dsp.tick(&bus);
    dsp.tick(&bus);
    let write = bus.region(REGION1);
    let status = &write[shared::SOURCE_STATUS..shared::SOURCE_STATUS + 12];
    assert_eq!(status[0], 0, "disabled once its queue ran out");
    assert_eq!(shared::u16_at(status, 10), 7, "last buffer id");
    assert!(dsp.stats.frames_with_sound >= 2);
    assert!(dsp.stats.rms_dbfs().unwrap() > -60.0);
}

#[test]
fn a_looping_buffer_rereads_memory_as_it_plays() {
    let bus = Mock::new();
    let mut dsp = Dsp::new();
    initialize(&mut dsp, &bus);
    configure_voice(&bus, &vec![100i16; 1000], true);
    dsp.tick(&bus);
    assert_eq!(dsp.tick(&bus).0.unwrap()[50], [100, 100]);
    // the title refills the stream ahead of the play position
    let refill: Vec<u8> = (0..1000).flat_map(|_| 300i16.to_le_bytes()).collect();
    bus.fcram.borrow_mut()[0x1000..0x1000 + refill.len()].copy_from_slice(&refill);
    assert_eq!(dsp.tick(&bus).0.unwrap()[50], [300, 300]);
    // it loops: still playing after many times its length
    for _ in 0..20 {
        dsp.tick(&bus);
    }
    assert_eq!(dsp.tick(&bus).0.unwrap()[80], [300, 300]);
}

#[test]
fn the_aux_bus_sends_to_the_title_and_mono_downmixes() {
    let mut mixers = Mixers::default();
    let mut config = vec![0u8; 196];
    shared::put_u32(&mut config, cfg::DIRTY, cfg::MASTER_VOLUME_DIRTY | cfg::AUX_BUS0_DIRTY | cfg::OUTPUT_FORMAT_DIRTY);
    shared::put_u32(&mut config, cfg::MASTER_VOLUME, 0.5f32.to_bits());
    shared::put_u16(&mut config, cfg::AUX_BUS_ENABLE, 1);
    shared::put_u16(&mut config, cfg::OUTPUT_FORMAT, 0);
    let mut input = [[[0i32; 4]; SAMPLES]; 3];
    input[0][0] = [1000, 3000, 0, 0];
    input[1][0] = [7, 8, 9, 10];
    let read_mix = vec![0u8; 2 * shared::MIX_SAMPLES_SIZE];
    let mut write_mix = vec![0u8; 2 * shared::MIX_SAMPLES_SIZE];
    let (clear, out) = mixers.tick(&config, &read_mix, &mut write_mix, &input);
    assert!(clear);
    // mono: (0.5 * 1000 + 0.5 * 3000) / 2
    assert_eq!(out[0], [1000, 1000]);
    // mix 1 went to the title (channel-major: channel c of sample 0 at c * 160)
    assert_eq!(shared::u32_at(&write_mix, 0), 7);
    assert_eq!(shared::u32_at(&write_mix, SAMPLES * 4), 8);
    assert_eq!(shared::u32_at(&write_mix, 3 * SAMPLES * 4), 10);
}

#[test]
fn the_resampler_turns_32728_hz_into_48_khz() {
    let mut r = Resampler::new(shared::RATE, 48_000);
    let frame = [[1000i16, -1000]; SAMPLES];
    let mut total = 0;
    // one second of frames
    let frames = shared::RATE as usize / SAMPLES;
    for _ in 0..frames {
        let out = r.push(&frame);
        total += out.len() / 2;
        assert!(out.chunks(2).skip(2).all(|s| s == [1000, -1000]));
    }
    let expected = frames * SAMPLES * 48_000 / shared::RATE as usize;
    assert!((total as i64 - expected as i64).abs() <= 1, "{total} vs {expected}");
}
