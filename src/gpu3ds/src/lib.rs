//! gpu3ds: the 3DS GPU. The GSP hands it GX commands (process command list, display transfer,
//! texture copy) and register writes; it runs the PICA200 command processor (`gx`), turns draws
//! into Vulkan work (`vk`: the vertex program and the TEV combiners as SPIR-V, `shader`), runs the
//! PPF copy engine (`transfer`) and keeps the LCD framebuffer state (`lcd`). Everything addresses
//! guest memory physically through `Guest`; render targets live in guest memory as on the
//! hardware. Parts of the hardware that are not built are named in the gap ledger per draw.

pub mod gs;
pub mod gx;
pub mod lcd;
pub mod regs;
pub mod shader;
pub mod tex;
pub mod transfer;
pub mod vertex;
pub mod vk;

use std::sync::Mutex;

/// guest memory by physical address (VRAM 0x18000000, FCRAM 0x20000000)
pub trait Guest {
    fn read(&self, address: u32, out: &mut [u8]);
    fn write(&self, address: u32, bytes: &[u8]);
}

/// the interrupts the GPU raises (GSP ids: PSC0 0, PSC1 1, PPF 4, P3D 5)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Irq {
    Psc0,
    Psc1,
    Ppf,
    P3d,
}

impl Irq {
    pub fn gsp_id(self) -> u8 {
        match self {
            Irq::Psc0 => 0,
            Irq::Psc1 => 1,
            Irq::Ppf => 4,
            Irq::P3d => 5,
        }
    }
}

/// at most this many notes a run
const NOTES: usize = 4000;

/// the diagnostic notes, on their own lock so the feed reads them while a command list runs
#[derive(Default)]
pub struct Notes(Mutex<Vec<String>>);

impl Notes {
    pub fn push(&self, line: String) {
        let mut notes = self.0.lock().unwrap();
        if notes.len() < NOTES {
            notes.push(line);
        }
    }
}
/// a command list this slow is noted
const SLOW_LIST_NOTE_MS: u128 = 250;
/// a draw shape is noted again with other constants this many times
const SHAPE_REPEATS: u32 = 6;

/// one line describing a draw: target, geometry, lighting, the TEV stages and their constants, the
/// combiner buffer, blend, masks, tests and textures
pub fn describe(d: &gx::Draw) -> String {
    use std::fmt::Write;
    let t = &d.target;
    let mut s = format!(
        "target {:#x} fmt {} {}x{} depth {:#x}; {} vertices topology {}",
        t.color,
        t.color_format,
        t.width,
        t.height,
        t.depth,
        d.vertices.len() / 16,
        d.topology
    );
    if let Some((mode, st)) = d.gs {
        let _ = write!(s, "; gs mode {mode} ({} runs, {} emits, {} triangles)", st.invocations, st.emitted, st.triangles);
    }
    if let Some(l) = &d.fs.lighting {
        let slots: Vec<String> = l.slots[..l.count.clamp(1, 8) as usize]
            .iter()
            .map(|x| format!("{}{}{}", x.num, if x.directional { "d" } else { "p" }, if x.spot { "s" } else { "" }))
            .collect();
        let _ = write!(s, "; lighting config {} lights [{}] bump {} luts {:?}", l.config, slots.join(" "), l.bump_mode, l.luts.iter().map(|u| (u.enable as u8, u.input, u.scale)).collect::<Vec<_>>());
        let light0 = shader::FRAG_LIGHTS as usize + shader::light::LIGHT_VEC4S as usize * l.slots[0].num as usize;
        let v = |c: [f32; 4]| format!("({:.3} {:.3} {:.3} {:.3})", c[0], c[1], c[2], c[3]);
        let _ = write!(
            s,
            "; light{} spec0 {} spec1 {} diffuse {} ambient {} pos {} spot {} atten {}; global {}; dist {} tables {:?}; vs map {:08x?} mask {:#x}",
            l.slots[0].num,
            v(d.frag[light0]),
            v(d.frag[light0 + 1]),
            v(d.frag[light0 + 2]),
            v(d.frag[light0 + 3]),
            v(d.frag[light0 + 4]),
            v(d.frag[light0 + 5]),
            v(d.frag[light0 + 6]),
            v(d.frag[shader::FRAG_LIGHTS as usize + 8 * shader::light::LIGHT_VEC4S as usize]),
            l.slots[0].dist,
            d.tables.iter().map(|(id, t)| (*id, t.first().map(|e| e[0]).unwrap_or(0.0), t.get(64).map(|e| e[0]).unwrap_or(0.0))).collect::<Vec<_>>(),
            d.vs.output_map,
            d.vs.output_mask
        );
    }
    if let Some(flip) = d.fs.fog {
        let _ = write!(s, "; fog flip {flip}");
    }
    let rgba = |c: [f32; 4]| format!("{:02x}{:02x}{:02x}{:02x}", (c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, (c[3] * 255.0) as u8);
    for (i, st) in d.fs.stages.iter().enumerate() {
        // a pass-through stage (previous, replace) is left out
        if st.sources & 0xF0F == 0xF && st.ops & 0xF000F == 0 && (st.sources >> 16) & 0xF == 0xF {
            continue;
        }
        let _ = write!(s, "; tev{i} src {:#x} opnd {:#x} op {:#x} scale {:#x} k {}", st.sources, st.operands, st.ops, st.scale, rgba(d.frag[i]));
    }
    let _ = write!(s, "; buffer {:#x} {}", d.fs.buffer_update, rgba(d.frag[shader::FRAG_BUFFER_COLOR as usize]));
    let r = &d.raster;
    let _ = write!(s, "; blend {:?} const {} mask {:#x}", r.blend, rgba(r.blend_color), r.color_mask);
    if let Some(f) = d.fs.alpha_test {
        let _ = write!(s, "; alpha test {f} ref {:.3}", d.frag[shader::FRAG_DEPTH as usize][2]);
    }
    let dz = d.frag[shader::FRAG_DEPTH as usize];
    let _ = write!(s, "; depth {:?} write {} scale {:.4} offset {:.4} w-buffer {}", r.depth_test, r.depth_write, dz[0], dz[1], d.fs.w_buffer);
    for (u, tex) in d.textures.iter().enumerate() {
        if let Some(tex) = tex {
            let mut sum = [0u64; 4];
            for px in tex.rgba.chunks_exact(4) {
                for c in 0..4 {
                    sum[c] += px[c] as u64;
                }
            }
            let n = (tex.rgba.len() / 4).max(1) as u64;
            let _ = write!(
                s,
                "; tex{u} {:#x} fmt {} {}x{} avg {:02x}{:02x}{:02x}{:02x}",
                tex.address,
                tex.format,
                tex.width,
                tex.height,
                sum[0] / n,
                sum[1] / n,
                sum[2] / n,
                sum[3] / n
            );
        }
    }
    s
}

struct Inner {
    pica: gx::Pica,
    vk: Option<vk::Vk>,
    gaps: Vec<(String, u64)>,
    log: Vec<String>,
    /// diagnostic notes (3DS-W5c): one line per new draw shape and per new geometry set-up, read
    /// by the front end's feed (`notes_since`)
    notes: std::sync::Arc<Notes>,
    /// draw shapes already noted (structure key -> times noted with other constants)
    shapes: std::collections::HashMap<u64, u32>,
    /// the GPU external registers written through WriteHWRegs (offset -> value)
    hw: std::collections::BTreeMap<u32, u32>,
    screens: [lcd::Screen; 2],
    transfers: u64,
    copies: u64,
}

pub struct Gpu {
    inner: Mutex<Inner>,
    notes: std::sync::Arc<Notes>,
    pub device: String,
}

impl Inner {
    fn gap(&mut self, line: String) {
        for (known, count) in self.gaps.iter_mut() {
            if *known == line {
                *count += 1;
                return;
            }
        }
        self.gaps.push((line, 1));
    }
    fn note(&mut self, line: String) {
        self.notes.push(line);
    }

    /// notes a draw whose shape (target, stages, blend, textures' formats, geometry, lighting) was
    /// not seen, and a seen shape again with other constants up to `SHAPE_REPEATS` times
    fn note_draw(&mut self, draw: &gx::Draw) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        draw.target.hash(&mut h);
        draw.fs.hash(&mut h);
        draw.raster.blend.hash(&mut h);
        draw.raster.color_mask.hash(&mut h);
        draw.topology.hash(&mut h);
        draw.gs.map(|g| g.0).hash(&mut h);
        for t in draw.textures.iter().flatten() {
            (t.format, t.width, t.height).hash(&mut h);
        }
        let shape = h.finish();
        let seen = self.shapes.entry(shape).or_insert(0);
        let first = *seen == 0;
        *seen += 1;
        if !first && *seen > SHAPE_REPEATS {
            return;
        }
        if first {
            if let (Some((mode, _)), Some(line)) = (draw.gs, &draw.gs_line) {
                self.note(format!("draw shape {shape:016x}: geometry mode {mode}; {line}"));
            }
        }
        self.note(format!("draw shape {shape:016x}{}: {}", if first { "" } else { " (again)" }, describe(draw)));
    }

    fn say(&mut self, line: String) {
        if self.log.len() < 4000 {
            self.log.push(line);
        }
    }
}

impl Gpu {
    /// `vulkan`: create the executor (else draws are counted and refused in the ledger)
    pub fn new(vulkan: bool) -> Gpu {
        let (vk, device, gap) = if vulkan {
            match vk::Vk::new() {
                Ok(v) => {
                    let name = v.name.clone();
                    (Some(v), name, None)
                }
                Err(e) => (None, "none".to_owned(), Some(format!("gpu3ds: Vulkan unavailable ({e}): draws not executed"))),
            }
        } else {
            (None, "none".to_owned(), Some("gpu3ds: no Vulkan executor in this run: draws not executed".to_owned()))
        };
        let notes: std::sync::Arc<Notes> = Default::default();
        let mut pica = gx::Pica::default();
        pica.notes = Some(notes.clone());
        let mut inner = Inner {
            pica,
            vk,
            gaps: Vec::new(),
            log: Vec::new(),
            notes: notes.clone(),
            shapes: Default::default(),
            hw: Default::default(),
            screens: Default::default(),
            transfers: 0,
            copies: 0,
        };
        if let Some(gap) = gap {
            inner.gap(gap);
        }
        Gpu { inner: Mutex::new(inner), notes, device }
    }

    /// GX command 1: runs a command list; returns the interrupts it raised (P3D per `0x010`)
    pub fn process_command_list(&self, guest: &dyn Guest, address: u32, bytes: u32) -> Vec<Irq> {
        let mut inner = self.inner.lock().unwrap();
        let inner = &mut *inner;
        let mut irqs = Vec::new();
        let mut draws = Vec::new();
        let began = std::time::Instant::now();
        inner.pica.run_list(guest, address, bytes, &mut |event| match event {
            gx::Event::Draw(d) => draws.push(d),
            gx::Event::Finalize => irqs.push(Irq::P3d),
        });
        let parsed = began.elapsed();
        let count = draws.len();
        for draw in draws {
            for missing in &draw.missing {
                inner.gap(format!("gpu3ds: draw needs {missing} (not built, drawn without it)"));
            }
            inner.note_draw(&draw);
            match inner.vk.as_mut() {
                Some(vk) => vk.draw(guest, *draw),
                None => inner.gap("gpu3ds: draw not executed (no Vulkan executor)".to_owned()),
            }
        }
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
            for e in vk.shader_errors.drain(..) {
                inner.gaps.push((format!("gpu3ds: {e}"), 1));
            }
            for line in vk.slow_pipelines.drain(..) {
                inner.notes.push(line);
            }
            let slow: Vec<String> = vk.slow.drain(..).collect();
            for line in slow {
                inner.say(line);
            }
        }
        inner.say(format!("command list {address:#x} ({bytes:#x} bytes): {count} draws, {} P3D", irqs.len()));
        // 3DS-W5b: where a slow list's time went (the list holds the calling guest thread)
        let total = began.elapsed();
        if total.as_millis() >= 10 {
            let line = format!(
                "command list {address:#x}: {} ms, {count} draws (parse + vertex/texture decode + geometry {} ms, Vulkan {} ms)",
                total.as_millis(),
                parsed.as_millis(),
                (total - parsed).as_millis()
            );
            if total.as_millis() >= SLOW_LIST_NOTE_MS {
                inner.note(line.clone());
            }
            inner.say(line);
        }
        irqs
    }

    /// GX command 3 (display transfer) or a texture-copy-flagged transfer
    pub fn display_transfer(&self, guest: &dyn Guest, t: &transfer::DisplayTransfer) -> Irq {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
        }
        let line = transfer::display_transfer(guest, t);
        inner.transfers += 1;
        inner.say(line);
        Irq::Ppf
    }

    /// GX command 4: texture copy
    pub fn texture_copy(&self, guest: &dyn Guest, input: u32, output: u32, size: u32, in_wg: u32, out_wg: u32) -> Irq {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
        }
        let line = transfer::texture_copy(guest, input, output, size, in_wg, out_wg);
        inner.copies += 1;
        inner.say(line);
        Irq::Ppf
    }

    /// a memory fill the GSP ran over [start, end): pending draws land first, depth targets clear
    pub fn note_fill(&self, guest: &dyn Guest, start: u32, end: u32, value: u32) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
            vk.note_fill(start, end, value);
        }
    }

    /// a GPU external register write (offset relative to 0x1EB00000, as WriteHWRegs gives it)
    pub fn write_hw(&self, offset: u32, value: u32) {
        let mut inner = self.inner.lock().unwrap();
        inner.hw.insert(offset, value);
        for (screen, &base) in lcd::PDC.iter().enumerate() {
            if offset < base || offset >= base + 0x100 {
                continue;
            }
            let hw = |o: u32| inner.hw.get(&(base + o)).copied().unwrap_or(0);
            let select = hw(lcd::PDC_SELECT) & 1;
            let address = if select == 0 { hw(lcd::PDC_LEFT_A) } else { hw(lcd::PDC_LEFT_B) };
            let format = hw(lcd::PDC_FORMAT) & 7;
            let stride = hw(lcd::PDC_STRIDE);
            let s = &mut inner.screens[screen];
            if (s.address, s.format, s.stride) != (address, format, stride) {
                s.address = address;
                s.format = format;
                s.stride = stride;
                s.updates += 1;
            }
        }
    }

    pub fn read_hw(&self, offset: u32) -> u32 {
        self.inner.lock().unwrap().hw.get(&offset).copied().unwrap_or(0)
    }

    /// SetBufferSwap / the GSP framebuffer info: the LCD shows `address` (physical)
    pub fn set_screen(&self, screen: usize, address: u32, stride: u32, format: u32) {
        let mut inner = self.inner.lock().unwrap();
        let base = lcd::PDC[screen.min(1)];
        inner.hw.insert(base + lcd::PDC_LEFT_A, address);
        inner.hw.insert(base + lcd::PDC_SELECT, 0);
        inner.hw.insert(base + lcd::PDC_FORMAT, format);
        inner.hw.insert(base + lcd::PDC_STRIDE, stride);
        let s = &mut inner.screens[screen.min(1)];
        s.address = address;
        s.stride = stride;
        s.format = format & 7;
        s.updates += 1;
    }

    pub fn screens(&self) -> [lcd::Screen; 2] {
        self.inner.lock().unwrap().screens
    }

    pub fn gaps(&self) -> Vec<(String, u64)> {
        self.inner.lock().unwrap().gaps.clone()
    }

    /// the notes from `from` on, and the index to ask from next
    pub fn notes_since(&self, from: usize) -> (Vec<String>, usize) {
        let notes = self.notes.0.lock().unwrap();
        let from = from.min(notes.len());
        (notes[from..].to_vec(), notes.len())
    }

    pub fn log(&self) -> Vec<String> {
        self.inner.lock().unwrap().log.clone()
    }

    /// one line of counters for the boot log
    pub fn stats(&self) -> String {
        let inner = self.inner.lock().unwrap();
        let (passes, draws) = inner.vk.as_ref().map_or((0, 0), |v| (v.passes, v.draws));
        format!(
            "gpu3ds: device {}, command lists {}, draws assembled {}, draws executed {draws} in {passes} passes, display transfers {}, texture copies {}",
            self.device, inner.pica.lists, inner.pica.draws, inner.transfers, inner.copies
        )
    }
}
