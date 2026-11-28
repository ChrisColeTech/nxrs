//! the W3 headless harness: open the staged title, load/reuse the generated DLL, map the exe's
//! segments and the wave doc's regions, install os3ds's services, run the scripted input, and write
//! the boot log, the gap summary and the input script/consumed log under the output folder.

use os3ds::{parse_input, Host};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use translator3ds::gen::{Generated, GenOptions3ds};
use translator3ds::Mods;

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dump, mut out, mut dll, mut romfs, mut save, mut input) = (None, None, None, None, None, None);
    let (mut slice, mut seconds) = (200_000i32, 90u64);
    let mut ticks = runtime3ds::BootOptions::default().tick_cap;
    let (mut gpu, mut shots, mut window) = (false, 1000u64, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dump" => dump = args.next(),
            "--out" => out = args.next(),
            "--dll" => dll = args.next(),
            "--romfs" => romfs = args.next(),
            "--save" => save = args.next(),
            "--input" => input = args.next(),
            "--slice" => slice = args.next().and_then(|v| v.parse().ok()).unwrap_or(slice),
            "--seconds" => seconds = args.next().and_then(|v| v.parse().ok()).unwrap_or(seconds),
            // 3DS-W5: the guest instruction cap (runtime3ds's default stops a boot after 200M)
            "--ticks" => ticks = args.next().and_then(|v| v.parse().ok()).unwrap_or(ticks),
            // 3DS-W4: run the GPU (Vulkan on the NXGFX_GPU device) and capture both screens
            "--gpu" => gpu = true,
            "--shots" => shots = args.next().and_then(|v| v.parse().ok()).unwrap_or(shots),
            // 3DS-W5b: opt-in, both screens in a real window (front::ds stacked layout) with the
            // keyboard as the pad; implies --gpu. Agent runs stay windowless.
            "--window" => {
                window = true;
                gpu = true;
                // the owner's run lasts until the window closes (a later --seconds/--ticks wins)
                seconds = 24 * 3600;
                ticks = u64::MAX;
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    let Some(dump) = dump.map(PathBuf::from) else {
        eprintln!("usage: boot3ds_os --dump <game.3ds> --out <dir> [--dll code.dll] [--romfs dir] [--save dir] [--input script] [--slice n] [--seconds n]");
        std::process::exit(2);
    };
    let out = out.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("build/DS/W3/boot"));
    std::fs::create_dir_all(&out).expect("the output folder");
    if gpu && std::env::var("NXGFX_GPU").is_err() {
        eprintln!("boot3ds_os: --gpu needs NXGFX_GPU=<device index> (never the display GPU by default)");
        std::process::exit(2);
    }
    let capture = gpu.then_some(shots.max(100));
    if let Err(error) = run(&dump, &out, dll.map(PathBuf::from), romfs.map(PathBuf::from), save.map(PathBuf::from), input.map(PathBuf::from), slice, seconds, ticks, capture, window) {
        eprintln!("boot3ds_os: {error}");
        std::process::exit(1);
    }
}

fn run(
    dump: &Path,
    out: &Path,
    dll: Option<PathBuf>,
    romfs: Option<PathBuf>,
    save: Option<PathBuf>,
    input: Option<PathBuf>,
    slice: i32,
    seconds: u64,
    ticks: u64,
    capture: Option<u64>,
    window: bool,
) -> Result<(), String> {
    let say = |line: String| {
        println!("{line}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
    };
    say(format!("boot3ds_os: {}", dump.display()));
    let opened = translator3ds::title::open(dump).map_err(|e| e.to_string())?;
    let program_id = opened.title.program_id();
    say(format!("program id {program_id:016X}"));
    let library_path = match dll {
        Some(path) => {
            say(format!("using {}", path.display()));
            path
        }
        None => {
            let hints_path = out.join("discovered.tsv");
            let hints = std::fs::read_to_string(&hints_path)
                .map(|text| translator3ds::hints::read_hints(&text))
                .unwrap_or_default();
            let gen_dir = out.join("gen");
            let began = Instant::now();
            let generated: Generated = translator3ds::gen::generate(
                &opened.title,
                Mods::default(),
                GenOptions3ds { dir: &gen_dir, overrides: None, hints },
                &|_| {},
            )
            .map_err(|e| e.to_string())?;
            say(format!(
                "C generated: {} files, {:.1} MB ({:.1}s)",
                generated.files,
                generated.bytes as f64 / 1048576.0,
                began.elapsed().as_secs_f64()
            ));
            let compiler = translator3ds::compile::check(None)?;
            say(format!("compiler: {}", compiler.describe()));
            let library_path = out.join(format!("{program_id:016X}.dll"));
            translator3ds::compile::compile(&compiler, &gen_dir, &generated.sources, &library_path, &|done, total| {
                if done % 40 == 0 || done == total {
                    say(format!("compiling {done}/{total}"));
                }
                true
            }, false)
            .map_err(|e| e.to_string())?;
            library_path
        }
    };
    // the RomFS root is the staged folder (read-only); the save root is fresh under the output
    let romfs = romfs.unwrap_or_else(|| out.join("Sonic_data/romfs"));
    let save = save.unwrap_or_else(|| out.join("save"));
    std::fs::create_dir_all(&save).map_err(|e| e.to_string())?;
    say(format!("romfs root {} (read-only)", romfs.display()));
    say(format!("save root {}", save.display()));
    // the input script: the named file, or the wave doc's default
    let script_text = match &input {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
        // with the window the owner's keyboard is the pad: no scripted presses
        None if window => "0 neutral\n".to_owned(),
        None => "0 neutral\n2500 start\n3500 neutral\n5000 a\n6000 neutral\n".to_owned(),
    };
    let steps = parse_input(&script_text)?;
    std::fs::write(out.join("input.txt"), &script_text).map_err(|e| e.to_string())?;
    say(format!("input script: {} steps", steps.len()));
    // the staged image
    let image = translator3ds::image::Image::from_title(&opened.title).map_err(|e| e.to_string())?;
    let code_bytes = opened.title.code().map_err(|e| e.to_string())?;
    let bss = opened.title.exheader.bss_size;
    let mut library = runtime3ds::dispatch::Library::open(&library_path)?;
    say(format!(
        "code: {} (abi {}, generation {})",
        library.describe(),
        library.abi,
        library.generation
    ));
    let memory = Arc::new(runtime3ds::mem::Memory::new().map_err(|e| e.to_string())?);
    let rounded = |bytes: u32| bytes.next_multiple_of(0x1000);
    for (base, bytes, perm) in [
        (image.text.base, &image.text.bytes, runtime3ds::mem::Perm::R),
        (image.rodata.base, &image.rodata.bytes, runtime3ds::mem::Perm::R),
    ] {
        memory
            .map(base, rounded(bytes.len() as u32).max(0x1000), perm, runtime3ds::mem::State::Code, runtime3ds::mem::Kind::Exe)
            .map_err(|e| format!("{base:#x}: {e}"))?;
        memory.load_bytes(base, bytes);
    }
    let data_span = rounded(image.data.bytes.len() as u32 + bss);
    memory
        .map(image.data.base, data_span, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Private, runtime3ds::mem::Kind::Exe)
        .map_err(|e| format!("{:#x}: {e}", image.data.base))?;
    memory.write_bytes(image.data.base, &image.data.bytes);
    for (base, size, perm, state, kind) in [
        (0x0800_0000, 0x0400_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Private, runtime3ds::mem::Kind::Heap),
        (0x1400_0000, 0x0800_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Continuous, runtime3ds::mem::Kind::Linear),
        (0x0FF0_0000, 0x0010_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Private, runtime3ds::mem::Kind::Stack),
        (0x1F00_0000, 0x0060_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Locked, runtime3ds::mem::Kind::Vram),
        (0x1EC0_0000, 0x0040_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Io, runtime3ds::mem::Kind::Mmio),
        (0x1FF0_0000, 0x0008_0000, runtime3ds::mem::Perm::Rw, runtime3ds::mem::State::Locked, runtime3ds::mem::Kind::Dsp),
        (0x1FF8_0000, 0x0000_1000, runtime3ds::mem::Perm::R, runtime3ds::mem::State::Static, runtime3ds::mem::Kind::Config),
        (0x1FF8_1000, 0x0000_1000, runtime3ds::mem::Perm::R, runtime3ds::mem::State::Static, runtime3ds::mem::Kind::SharedConfig),
    ] {
        memory.map(base, size, perm, state, kind).map_err(|e| format!("{base:#x}: {e}"))?;
    }
    let poke = |address: u32, value: u32| memory.load_bytes(address, &value.to_le_bytes());
    poke(0x1FF8_0030, 0);
    poke(0x1FF8_0040, 0x0400_0000);
    poke(0x1FF8_0044, 0x02C0_0000);
    poke(0x1FF8_0048, 0x0140_0000);
    let stale = library.check(0, 0, |address, out| {
        let offset = (address - image.text.base) as usize;
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = code_bytes.get(offset + i).copied().unwrap_or(0);
        }
    });
    say(format!("origins checked, {stale} funcs stale"));
    // 3DS-W5b diagnostics: RUNTIME3DS_INTERP=<hex lo>-<hex hi> runs the funcs starting there
    // in the interpreter instead of the recompiled code (a live differential)
    if let Some((lo, hi)) = std::env::var("RUNTIME3DS_INTERP").ok().and_then(|v| {
        let (lo, hi) = v.split_once('-')?;
        Some((u32::from_str_radix(lo.trim_start_matches("0x"), 16).ok()?, u32::from_str_radix(hi.trim_start_matches("0x"), 16).ok()?))
    }) {
        let forced = library.force_stale(0, 0, lo, hi);
        say(format!("interpreter forced for {forced} funcs in {lo:#x}..{hi:#x}"));
    }
    let host = Host::new_with(&romfs, &save, out.join("sdmc"), steps.clone());
    match romfs_image_range(dump) {
        Some((base, size)) => {
            host.set_romfs_image(dump, base, size);
            say(format!("romfs image: dump + {base:#x}, {size:#x} bytes"));
        }
        None => say("romfs image: the dump's IVFC level-3 range was not found (directory fallback)".to_owned()),
    }
    let options = runtime3ds::BootOptions {
        slice,
        time_cap: std::time::Duration::from_secs(seconds),
        tick_cap: ticks,
        ..Default::default()
    };
    let process = runtime3ds::Process3ds::new(library, memory.clone(), options);
    say(format!("booting at {:#x} (main stack 0x10000000, 0x4000)", image.entry));
    let began = Instant::now();
    // 3DS-W4: the GPU and the frame captures (read back from guest memory, never a screen grab)
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capturer = match capture {
        Some(every) => {
            let gpu = Arc::new(gpu3ds::Gpu::new(true));
            say(format!("gpu: {}", gpu.device));
            let _ = host.gpu.set(gpu.clone());
            let (memory, stop, frames) = (memory.clone(), stop.clone(), out.join("frames"));
            std::fs::create_dir_all(&frames).map_err(|e| e.to_string())?;
            Some(std::thread::spawn(move || capture_frames(&gpu, &memory, &stop, &frames, every)))
        }
        None => None,
    };
    // 3DS-W5 diagnostics: NXRS3DS_WATCH=<hex address> logs every change of that guest word with
    // each thread's last pc (who overwrote it, to the grain the run loop records pcs)
    let watch = std::env::var("NXRS3DS_WATCH").ok().and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok());
    let watch_stop = std::sync::atomic::AtomicBool::new(false);
    let (report, watched) = std::thread::scope(|scope| {
        let watcher = watch.map(|address| {
            let (process, watch_stop, began) = (&process, &watch_stop, Instant::now());
            scope.spawn(move || {
                let mut lines = Vec::new();
                let mut last = process.memory.read32(address);
                while !watch_stop.load(std::sync::atomic::Ordering::Acquire) && lines.len() < 64 {
                    let now = process.memory.read32(address);
                    if now != last {
                        let pcs: Vec<String> = (0..10)
                            .filter_map(|i| process.thread_pc(i).map(|(pc, _, _)| format!("t{i}@{pc:#x}")))
                            .collect();
                        lines.push(format!("watch {address:#x}: {last:#x} -> {now:#x} at {} ms ({})", began.elapsed().as_millis(), pcs.join(" ")));
                        last = now;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                lines
            })
        });
        // 3DS-W5b: the owner's window (opt-in), on its own thread for the run's length
        let presenter = (window && host.gpu.get().is_some()).then(|| {
            let (process, host, memory, done) = (&process, &host, &memory, &watch_stop);
            say(format!("window: both screens, stacked; keys {}", present::KEY_MAP));
            scope.spawn(move || {
                let gpu = host.gpu.get().expect("the window needs the GPU");
                let frame = || {
                    let guest = os3ds::services::gsp::Phys(memory);
                    let [top, bottom] = gpu.screens();
                    [
                        gpu3ds::lcd::read_screen(&guest, &top, gpu3ds::lcd::TOP_WIDTH).map(|i| i.rgba),
                        gpu3ds::lcd::read_screen(&guest, &bottom, gpu3ds::lcd::BOTTOM_WIDTH).map(|i| i.rgba),
                    ]
                };
                let pad = |buttons: u32, cx: i16, cy: i16| {
                    let mut input = host.input.lock().unwrap();
                    input.now.buttons = buttons;
                    input.now.cx = cx;
                    input.now.cy = cy;
                };
                let closed = || process.stop_boot("the window was closed".to_owned());
                if let Err(error) = present::run(done, &frame, &pad, &closed) {
                    process.say(format!("window: {error}"));
                }
            })
        });
        let report = os3ds::nxos3ds_main(host.clone(), &process, program_id, image.entry, 0x1000_0000, 0x4000);
        watch_stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(presenter) = presenter {
            let _ = presenter.join();
        }
        (report, watcher.and_then(|w| w.join().ok()).unwrap_or_default())
    });
    let report = report?;
    for line in &watched {
        host.say(line.clone());
    }
    // 3DS-W5b diagnostics: NXRS3DS_DUMP=<hex address>:<hex length> saves that guest range at the
    // end of the run as <out>/mem-<address>.bin (what a stuck loop was walking)
    let ranges: Vec<(u32, u32)> = std::env::var("NXRS3DS_DUMP")
        .map(|v| {
            v.split(',')
                .filter_map(|range| {
                    let (a, l) = range.split_once(':')?;
                    Some((u32::from_str_radix(a.trim_start_matches("0x"), 16).ok()?, u32::from_str_radix(l.trim_start_matches("0x"), 16).ok()?))
                })
                .collect()
        })
        .unwrap_or_default();
    for (at, len) in ranges {
        let bytes: Vec<u8> = (0..len).map(|i| process.memory.read8(at.wrapping_add(i))).collect();
        std::fs::write(out.join(format!("mem-{at:08x}.bin")), bytes).map_err(|e| e.to_string())?;
    }
    stop.store(true, std::sync::atomic::Ordering::Release);
    let shots = capturer.and_then(|c| c.join().ok()).unwrap_or_default();
    if !shots.is_empty() {
        write_sheets(out, &shots)?;
        say(format!("frames: {} captured, sheets in {}", shots.len(), out.display()));
    }
    let seconds_ran = began.elapsed().as_secs_f64();
    std::thread::sleep(std::time::Duration::from_millis(40));
    // the log
    let mut log = format!("boot3ds_os {}\n", dump.display());
    log.push_str(&format!("program id {program_id:016X}\ncode {}\n", report.describe));
    log.push_str(&format!("dll sha {}\n", content_hash(&library_path)));
    log.push_str(&format!("romfs {}\nsave {}\n", romfs.display(), save.display()));
    log.push_str("\n-- os3ds --\n");
    for line in host.log() {
        log.push_str(&line);
        log.push('\n');
    }
    log.push_str("\n-- runtime3ds --\n");
    for line in &report.log {
        log.push_str(line);
        log.push('\n');
    }
    let total = report.recompiled + report.interpreted;
    log.push_str(&format!(
        "\nstop: {:?}\nticks {} ({:.1}M, {:.1}s host)\nrecompiled {} interpreted {} ({:.2}% interpreted)\n",
        report.stop,
        report.ticks,
        report.ticks as f64 / 1048576.0,
        seconds_ran,
        report.recompiled,
        report.interpreted,
        if total > 0 { report.interpreted as f64 * 100.0 / total as f64 } else { 100.0 }
    ));
    log.push_str(&format!(
        "svcs {} answered in place by the code {}, gaps {}, cache ops {}\n",
        report.svcs, report.ticks_answered_in_place, report.gaps.len(), report.cache_ops
    ));
    log.push_str(&format!(
        "misses {} at {} sites\nfaults {} (last {:#x}) mmio reads {} writes {} watched writes {}\n",
        report.misses, report.miss_sites, report.faults, report.last_fault, report.mmio_reads, report.mmio_writes, report.watched_writes
    ));
    log.push_str(&format!("threads that ran: {}\n", report.threads_ran));
    for (number, result, count) in &report.svcs_seen {
        log.push_str(&format!(
            "svc [{count}x] {number:#04x} {} -> {result:#010x}\n",
            runtime3ds::svc::svc_name(*number)
        ));
    }
    log.push_str("\n-- gap summary (runtime3ds kernel + os3ds services) --\n");
    for (line, count) in &report.gaps {
        log.push_str(&format!("gap [{count}x] {line}\n"));
    }
    for (line, count) in host.gaps() {
        log.push_str(&format!("gap [{count}x] {line}\n"));
    }
    if let Some(gpu) = host.gpu.get() {
        log.push_str("\n-- gpu3ds --\n");
        log.push_str(&gpu.stats());
        log.push('\n');
        for (i, s) in gpu.screens().iter().enumerate() {
            log.push_str(&format!("screen {i}: address {:#x} stride {:#x} format {} (set {}x)\n", s.address, s.stride, s.format, s.updates));
        }
        for (line, count) in gpu.gaps() {
            log.push_str(&format!("gap [{count}x] {line}\n"));
        }
        for line in gpu.log() {
            log.push_str(&line);
            log.push('\n');
        }
    }
    // 3DS-W5: the DSP's frames and what the sound card did with them
    log.push_str("\n-- dsp audio --\n");
    let sent = *host.dsp.sent_frames.lock().unwrap();
    if sent > 0 {
        // the DSP thread writes the sink's numbers once the process has stopped
        for _ in 0..50 {
            if !host.dsp.sink_report.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let stats = host.dsp.stats();
    log.push_str(&format!(
        "frames {} ({} sent to the sink, {} with sound, {} with a voice on, at most {} voices), buffers started {}\n",
        stats.frames, sent, stats.frames_with_sound, stats.voice_frames, stats.max_voices, stats.buffers_started
    ));
    match stats.rms_dbfs() {
        Some(db) => log.push_str(&format!("final mix RMS {db:.1} dBFS, peak {} ({:.1} dBFS)\n", stats.peak, 20.0 * (stats.peak.max(1) as f64 / 32768.0).log10())),
        None => log.push_str("final mix: no frame was produced (the DSP never ran)\n"),
    }
    for line in host.dsp.sink_report.lock().unwrap().iter() {
        log.push_str(&format!("{line}\n"));
    }
    log.push_str("\n-- input --\n");
    let (applied, serves, updates) = {
        let input = host.input.lock().unwrap();
        (input.applied.clone(), input.serves, input.updates)
    };
    log.push_str(&format!("hid shared-memory serves {serves}, pad updates {updates}\n"));
    log.push_str(&format!(
        "gsp vblank pairs pushed {}, frames {}\n",
        host.vblanks.load(std::sync::atomic::Ordering::Relaxed),
        host.frames.load(std::sync::atomic::Ordering::Relaxed)
    ));
    for index in 0..8 {
        if let Some((pc, budget, thumb)) = process.thread_pc(index) {
            log.push_str(&format!("thread {index} parked at {pc:#x} (thumb {thumb}, budget {budget})\n"));
        }
    }
    for line in &applied {
        log.push_str(&format!("input applied {line}\n"));
    }
    std::fs::write(out.join("boot.log"), &log).map_err(|e| e.to_string())?;
    std::fs::write(out.join("gaps.txt"), {
        let mut text = String::new();
        for (line, count) in report.gaps.iter().chain(host.gaps().iter()) {
            text.push_str(&format!("[{count}x] {line}\n"));
        }
        text
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(out.join("input-consumed.txt"), {
        let mut text = format!("script {} steps, serves {serves}, pad updates {updates}\n", steps.len());
        for line in &applied {
            text.push_str(line);
            text.push('\n');
        }
        text
    })
    .map_err(|e| e.to_string())?;
    if !report.interp_starts.is_empty() {
        let hints = process.recorder.write_hints(&out.join("discovered.tsv")).map_err(|e| e.to_string())?;
        let _ = process.recorder.write_hotset(&out.join("hotset.txt"));
        say(format!("hints written: {hints}"));
    }
    say(format!("stop: {:?}", report.stop));
    say(format!(
        "ticks {}M, svcs {}, runtime gaps {}, os3ds gaps {}, input steps {}",
        report.ticks / 1_000_000,
        report.svcs,
        report.gaps.len(),
        host.gaps().len(),
        applied.len()
    ));
    say(format!("artifacts: {}", out.join("boot.log").display()));
    Ok(())
}


/// the RomFS IVFC level-3 image: (offset in the dump, size). A cart's exe is partition 0; a bare
/// NCCH/CXI sits at 0. Mirrors 3dbrew `RomFS` (header 0x5C, level-3 logical offset/size at
/// 0x3C/0x44, block log2 at 0x4C) and translator3ds's `read_romfs`.
fn romfs_image_range(dump: &Path) -> Option<(u64, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(dump).ok()?;
    let mut head = [0u8; 0x200];
    file.read_exact(&mut head).ok()?;
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let ncch = if &head[0x100..0x104] == b"NCSD" {
        word(&head, 0x120) as u64 * 0x200
    } else if &head[0x100..0x104] == b"NCCH" {
        0
    } else {
        return None;
    };
    let mut ncch_header = [0u8; 0x200];
    file.seek(SeekFrom::Start(ncch)).ok()?;
    file.read_exact(&mut ncch_header).ok()?;
    if &ncch_header[0x100..0x104] != b"NCCH" {
        return None;
    }
    let romfs_offset = ncch + word(&ncch_header, 0x1B0) as u64 * 0x200;
    let mut ivfc = [0u8; 0x5C];
    file.seek(SeekFrom::Start(romfs_offset)).ok()?;
    file.read_exact(&mut ivfc).ok()?;
    if &ivfc[..4] != b"IVFC" {
        return None;
    }
    let u64_at = |at: usize| u64::from_le_bytes(ivfc[at..at + 8].try_into().unwrap());
    let master_hash = word(&ivfc, 0x08) as u64;
    let block = 1u64 << word(&ivfc, 0x4C).min(31);
    let level3 = romfs_offset + (0x60 + master_hash).next_multiple_of(block);
    let size = u64_at(0x44);
    (size > 0).then_some((level3, size))
}

/// the two-screen layout lives in `front::ds` (the window's present uses it); the headless harness
/// compiles the same file rather than linking the whole front end (its Switch engine) for it
/// the owner's opt-in window (`--window`)
#[cfg(windows)]
#[path = "window/present.rs"]
mod present;

/// the window is Win32 for now; elsewhere `--window` says so and the run goes on headless
#[cfg(not(windows))]
mod present {
    pub const KEY_MAP: &str = "-";
    pub fn run(
        _done: &std::sync::atomic::AtomicBool,
        _frame: &dyn Fn() -> [Option<Vec<u8>>; 2],
        _pad: &dyn Fn(u32, i16, i16),
        _closed: &dyn Fn(),
    ) -> Result<(), String> {
        Err("--window is Windows-only for now; the run goes on headless".to_owned())
    }
}

#[path = "../../../front/src/ds/layout.rs"]
#[allow(dead_code)]
mod layout;

/// one captured frame: its time and the composed RGBA (stacked layout, 400x480)
struct Shot {
    ms: u64,
    rgba: Vec<u8>,
}

/// every `every` ms: read both LCD framebuffers out of guest memory, compose them in the
/// `front::ds` stacked layout, write `frames/frame-<ms>.png`
fn capture_frames(gpu: &gpu3ds::Gpu, memory: &runtime3ds::mem::Memory, stop: &std::sync::atomic::AtomicBool, dir: &Path, every: u64) -> Vec<Shot> {
    let began = Instant::now();
    let mut shots = Vec::new();
    let mut next = every;
    loop {
        let done = stop.load(std::sync::atomic::Ordering::Acquire);
        let ms = began.elapsed().as_millis() as u64;
        if ms >= next || done {
            next += every;
            let guest = os3ds::services::gsp::Phys(memory);
            let [top, bottom] = gpu.screens();
            let top = gpu3ds::lcd::read_screen(&guest, &top, gpu3ds::lcd::TOP_WIDTH);
            let bottom = gpu3ds::lcd::read_screen(&guest, &bottom, gpu3ds::lcd::BOTTOM_WIDTH);
            let (w, h) = layout::Arrangement::Stacked.canvas();
            let rgba = layout::compose(layout::Arrangement::Stacked, top.as_ref().map(|i| &i.rgba[..]), bottom.as_ref().map(|i| &i.rgba[..]), w, h);
            let _ = write_png(&dir.join(format!("frame-{ms:06}.png")), w, h, &rgba);
            shots.push(Shot { ms, rgba });
        }
        if done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    shots
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())
}

/// contact sheets of the captured frames: 6 columns x 4 rows of half-size frames per sheet
fn write_sheets(out: &Path, shots: &[Shot]) -> Result<(), String> {
    let (fw, fh) = layout::Arrangement::Stacked.canvas();
    let (tw, th, columns, rows, gap) = (fw / 2, fh / 2, 6u32, 4u32, 4u32);
    for (sheet, chunk) in shots.chunks((columns * rows) as usize).enumerate() {
        let (sw, sh) = (columns * (tw + gap) + gap, rows * (th + gap) + gap);
        let mut rgba = vec![48u8; (sw * sh * 4) as usize];
        for (i, shot) in chunk.iter().enumerate() {
            let (cx, cy) = (gap + (i as u32 % columns) * (tw + gap), gap + (i as u32 / columns) * (th + gap));
            for y in 0..th {
                for x in 0..tw {
                    let s = (((y * 2) * fw + x * 2) * 4) as usize;
                    let o = (((cy + y) * sw + cx + x) * 4) as usize;
                    rgba[o..o + 4].copy_from_slice(&shot.rgba[s..s + 4]);
                }
            }
            // the frame's second as a row of ticks under it (one tick per second)
            for t in 0..(shot.ms / 1000).min(tw as u64 / 3) as u32 {
                let o = (((cy + th + 1) * sw + cx + t * 3) * 4) as usize;
                if o + 4 <= rgba.len() {
                    rgba[o..o + 4].copy_from_slice(&[255, 200, 0, 255]);
                }
            }
        }
        write_png(&out.join(format!("sheet-{}.png", sheet + 1)), sw, sh, &rgba)?;
    }
    Ok(())
}

/// the DLL's content hash for the log (a 64-bit FNV1a over the bytes)
fn content_hash(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_default();
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for byte in &bytes {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3);
    }
    format!("fnv1a:{hash:016X} ({} bytes)", bytes.len())
}
