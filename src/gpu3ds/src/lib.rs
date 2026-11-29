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
pub mod resident;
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
    /// changes whenever host-side work (a resident target's read-back) changed guest memory, so a
    /// command list's per-list caches of guest bytes know to start over (3DS-W5d)
    fn generation(&self) -> u64 {
        0
    }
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

/// `GPU3DS_DEBUG_STALL=<every>:<ms>` (debug only, unset in every normal run): every `every`-th
/// command list holds its guest thread `ms` longer, the shape of the first-pipeline stalls that
/// exposed the GSP interrupt-queue deadlock (3DS-W5d)
fn debug_stall() {
    static STALL: std::sync::OnceLock<Option<(u64, u64)>> = std::sync::OnceLock::new();
    static LISTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stall = STALL.get_or_init(|| {
        let v = std::env::var("GPU3DS_DEBUG_STALL").ok()?;
        let (every, ms) = v.split_once(':')?;
        Some((every.trim().parse().ok()?, ms.trim().parse().ok()?))
    });
    if let Some((every, ms)) = *stall {
        let n = LISTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if every > 0 && n % every == 0 {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
}

/// `GPU3DS_DEBUG_MARK=<shape hash>` (debug only, unset in every normal run): draws of that shape
/// are drawn solid magenta with no depth test, culling or blending, to see where their triangles
/// land (3DS-W5d: is the sky's geometry rasterised at all)
fn debug_mark(shape: u64, draw: &mut gx::Draw) {
    static MARK: std::sync::OnceLock<Option<(u64, bool)>> = std::sync::OnceLock::new();
    let mark = MARK.get_or_init(|| {
        let v = std::env::var("GPU3DS_DEBUG_MARK").ok()?;
        let (hash, mode) = v.trim().split_once(':').unwrap_or((v.trim(), ""));
        Some((u64::from_str_radix(hash, 16).ok()?, mode == "nodepth"))
    });
    let Some((hash, nodepth)) = *mark else { return };
    if hash != shape {
        return;
    }
    // `<hash>:nodepth`: the draw as the title set it, only without the depth test
    if nodepth {
        draw.raster.depth_test = None;
        draw.raster.depth_write = false;
        return;
    }
    let constant = shader::tev::Stage { sources: 0x0EEE_0EEE, operands: 0, ops: 0, scale: 0 };
    let pass = shader::tev::Stage { sources: 0x000F_000F, operands: 0, ops: 0, scale: 0 };
    draw.fs = shader::tev::FsKey { stages: [constant, pass, pass, pass, pass, pass], w_buffer: draw.fs.w_buffer, ..Default::default() };
    draw.frag[0] = [1.0, 0.0, 1.0, 1.0];
    draw.textures = [None, None, None];
    draw.tables.clear();
    draw.raster.depth_test = None;
    draw.raster.depth_write = false;
    draw.raster.cull = 0;
    draw.raster.blend = None;
    draw.raster.color_mask = 0xF;
    draw.raster.stencil = None;
}

/// guest memory as the command processor sees it while resident targets hold newer bytes: a read
/// of a range a target owns reads that target back first (a texture sampled from a render target,
/// a vertex buffer drawn by the GPU); a write makes the targets there upload at their next pass
struct Coherent<'a, 'b> {
    guest: &'a dyn Guest,
    vk: &'a std::cell::RefCell<&'b mut vk::Vk>,
    writes: std::cell::Cell<u64>,
}

impl Guest for Coherent<'_, '_> {
    fn read(&self, address: u32, out: &mut [u8]) {
        let end = address.saturating_add(out.len() as u32);
        self.vk.borrow_mut().sync_read(self.guest, address, end, vk::WHY_TEXTURE);
        self.guest.read(address, out);
    }
    fn write(&self, address: u32, bytes: &[u8]) {
        self.guest.write(address, bytes);
        self.vk.borrow_mut().written(address, address.saturating_add(bytes.len() as u32));
        self.writes.set(self.writes.get() + 1);
    }
    fn generation(&self) -> u64 {
        self.vk.borrow().profile.readbacks + self.writes.get()
    }
}

/// the GPU's own counters beside the executor's (cumulative)
#[derive(Clone, Copy, Debug, Default)]
pub struct Profile {
    pub lists: u64,
    pub list_us: u64,
    pub transfers: u64,
    pub transfer_us: u64,
    /// draw assembly: all, vertex gather, textures, geometry stage (`gx::Pica::prof`)
    pub assemble_us: [u64; 4],
    pub vk: vk::Profile,
}

/// one line of what the GPU did between two profiles (the feed's `3ds gpu profile:` line)
pub fn profile_line(a: &Profile, b: &Profile) -> String {
    let (x, y) = (&a.vk, &b.vk);
    let ms = |p: u64, q: u64| q.saturating_sub(p) as f64 / 1000.0;
    let why: Vec<String> = vk::WHY
        .iter()
        .enumerate()
        .filter(|(i, _)| y.why[*i] > x.why[*i])
        .map(|(i, name)| format!("{name} {}", y.why[i] - x.why[i]))
        .collect();
    let asm = |i: usize| ms(a.assemble_us[i], b.assemble_us[i]);
    format!(
        "lists {} ({:.1} ms; assembly {:.1} ms: vertices {:.1}, textures {:.1}, geometry {:.1}), passes {} (draws {}; keep {} clear {} upload {} {:.1} ms; record {:.1} ms, pipelines {:.1} ms), submits {}, waits {} ({:.1} ms), read-backs {} ({} KB, {:.1} ms: {}), transfers+copies {} ({:.1} ms; on the GPU {}), sets {} new {} reused, cpu-vertex draws {}",
        b.lists - a.lists,
        ms(a.list_us, b.list_us),
        asm(0),
        asm(1),
        asm(2),
        asm(3),
        y.passes - x.passes,
        y.draws - x.draws,
        y.keeps - x.keeps,
        y.clears - x.clears,
        y.uploads - x.uploads,
        ms(x.upload_us, y.upload_us),
        ms(x.record_us, y.record_us),
        ms(x.pipeline_us, y.pipeline_us),
        y.submits - x.submits,
        y.waits - x.waits,
        ms(x.wait_us, y.wait_us),
        y.readbacks - x.readbacks,
        (y.readback_bytes - x.readback_bytes) / 1024,
        ms(x.readback_us, y.readback_us),
        if why.is_empty() { "-".to_owned() } else { why.join(", ") },
        b.transfers - a.transfers,
        ms(a.transfer_us, b.transfer_us),
        y.gpu_transfers - x.gpu_transfers,
        y.sets_written - x.sets_written,
        y.sets_reused - x.sets_reused,
        y.cpu_vertex_draws - x.cpu_vertex_draws
    )
}

/// the first vertices of a draw through its vertex program on the CPU (`shader::interp`, the
/// GLSL's semantics): clip position as the rasteriser gets it (x, y, z, w with z already the
/// PICA's, in [-w, 0] when inside) and the colour, for the notes (3DS-W5d: which draw is the sky,
/// and is it clipped or black)
pub fn probe(d: &gx::Draw) -> String {
    let unit = shader::interp::Unit { code: &d.vs.code, desc: &d.vs.desc, entry: d.vs.entry, uniforms: &d.uniforms };
    let routes = shader::pica::semantic_routes(&d.vs);
    let mut parts = Vec::new();
    for v in d.vertices.chunks_exact(16).take(3) {
        let mut inputs = [[0.0f32; 4]; 16];
        inputs.copy_from_slice(v);
        let o = shader::interp::run(&unit, &inputs, None);
        let mut sem = [0.0f32; 24];
        sem[3] = 1.0;
        for &(s, r, c) in &routes {
            sem[s as usize] = o[r as usize][c];
        }
        parts.push(format!(
            "pos ({:.2} {:.2} {:.2} {:.2}) col ({:.2} {:.2} {:.2} {:.2}) tc0 ({:.2} {:.2})",
            sem[0], sem[1], sem[2], sem[3], sem[8], sem[9], sem[10], sem[11], sem[12], sem[13]
        ));
    }
    // every vertex: how many are behind the eye (w <= 0), and the range of w and z/w of the rest
    let (mut behind, mut w_range, mut ndc_range) = (0usize, [f32::MAX, f32::MIN], [f32::MAX, f32::MIN]);
    for v in d.vertices.chunks_exact(16).take(4096) {
        let mut inputs = [[0.0f32; 4]; 16];
        inputs.copy_from_slice(v);
        let o = shader::interp::run(&unit, &inputs, None);
        let (mut z, mut w) = (0.0f32, 1.0f32);
        for &(s, r, c) in &routes {
            match s {
                2 => z = o[r as usize][c],
                3 => w = o[r as usize][c],
                _ => {}
            }
        }
        if w <= 0.0 {
            behind += 1;
            continue;
        }
        w_range = [w_range[0].min(w), w_range[1].max(w)];
        ndc_range = [ndc_range[0].min(z / w), ndc_range[1].max(z / w)];
    }
    parts.push(format!("all: {behind} behind, w {:.1}..{:.1}, z/w {:.6}..{:.6}", w_range[0], w_range[1], ndc_range[0], ndc_range[1]));
    parts.join("; ")
}

/// notes a draw whose shape (target, stages, blend, textures' formats, geometry, lighting) was not
/// seen, and a seen shape again with other constants up to `SHAPE_REPEATS` times
fn note_draw(shapes: &mut std::collections::HashMap<u64, u32>, notes: &Notes, draw: &gx::Draw) -> u64 {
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
    let seen = shapes.entry(shape).or_insert(0);
    let first = *seen == 0;
    *seen += 1;
    if !first && *seen > SHAPE_REPEATS {
        return shape;
    }
    if first {
        if let (Some((mode, _)), Some(line)) = (draw.gs, &draw.gs_line) {
            notes.push(format!("draw shape {shape:016x}: geometry mode {mode}; {line}"));
        }
    }
    notes.push(format!("draw shape {shape:016x}{}: {}", if first { "" } else { " (again)" }, describe(draw)));
    if first {
        notes.push(format!("draw shape {shape:016x} vertices: {}", probe(draw)));
    }
    shape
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
    profile: Profile,
    /// the profile the last `profile_since_last` line started from
    profile_said: Profile,
    /// display transfer shapes already noted (input dims, output dims, flags, output address)
    transfer_shapes: std::collections::HashSet<(u32, u32, u32, u32)>,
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

    /// the executor's errors and slow work into the ledger, the notes and the log
    fn drain_vk(&mut self) {
        let Some(vk) = self.vk.as_mut() else { return };
        let errors: Vec<String> = vk.shader_errors.drain(..).collect();
        let slow_pipelines: Vec<String> = vk.slow_pipelines.drain(..).collect();
        let slow: Vec<String> = vk.slow.drain(..).collect();
        for e in errors {
            self.gaps.push((format!("gpu3ds: {e}"), 1));
        }
        for line in slow_pipelines {
            self.notes.push(line);
        }
        for line in slow {
            self.say(line);
        }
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
            profile: Profile::default(),
            profile_said: Profile::default(),
            transfer_shapes: Default::default(),
        };
        if let Some(gap) = gap {
            inner.gap(gap);
        }
        Gpu { inner: Mutex::new(inner), notes, device }
    }

    /// GX command 1: runs a command list; returns the interrupts it raised (P3D per `0x010`)
    pub fn process_command_list(&self, guest: &dyn Guest, address: u32, bytes: u32) -> Vec<Irq> {
        let mut guard = self.inner.lock().unwrap();
        let inner = &mut *guard;
        let mut irqs = Vec::new();
        let mut missing: Vec<&'static str> = Vec::new();
        let mut count = 0usize;
        let began = std::time::Instant::now();
        let (shapes, notes) = (&mut inner.shapes, &inner.notes);
        // 3DS-W5d: each draw goes to the executor as it is assembled (a texture read of a target
        // drawn earlier in the same list then sees its pixels), through the coherent guest view
        match inner.vk.as_mut() {
            Some(vk) => {
                vk.list += 1;
                let cell = std::cell::RefCell::new(vk);
                let coherent = Coherent { guest, vk: &cell, writes: Default::default() };
                inner.pica.run_list(&coherent, address, bytes, &mut |event| match event {
                    gx::Event::Draw(mut d) => {
                        count += 1;
                        missing.extend(d.missing.iter().copied());
                        let shape = note_draw(shapes, notes, &d);
                        debug_mark(shape, &mut d);
                        cell.borrow_mut().draw(guest, *d);
                    }
                    gx::Event::Finalize => irqs.push(Irq::P3d),
                });
                cell.into_inner().end_list(guest);
            }
            None => {
                let mut dropped = 0u64;
                inner.pica.run_list(guest, address, bytes, &mut |event| match event {
                    gx::Event::Draw(d) => {
                        count += 1;
                        dropped += 1;
                        missing.extend(d.missing.iter().copied());
                        note_draw(shapes, notes, &d);
                    }
                    gx::Event::Finalize => irqs.push(Irq::P3d),
                });
                for _ in 0..dropped {
                    inner.gap("gpu3ds: draw not executed (no Vulkan executor)".to_owned());
                }
            }
        }
        for m in missing {
            inner.gap(format!("gpu3ds: draw needs {m} (not built, drawn without it)"));
        }
        inner.drain_vk();
        inner.say(format!("command list {address:#x} ({bytes:#x} bytes): {count} draws, {} P3D", irqs.len()));
        // 3DS-W5b: a slow list holds the calling guest thread
        let total = began.elapsed();
        inner.profile.lists += 1;
        inner.profile.list_us += total.as_micros() as u64;
        if total.as_millis() >= 10 {
            let line = format!("command list {address:#x}: {} ms, {count} draws", total.as_millis());
            if total.as_millis() >= SLOW_LIST_NOTE_MS {
                inner.note(line.clone());
            }
            inner.say(line);
        }
        debug_stall();
        irqs
    }

    /// GX command 3 (display transfer) or a texture-copy-flagged transfer: a resident target it
    /// reads is read back first; the targets its output covers upload at their next pass
    pub fn display_transfer(&self, guest: &dyn Guest, t: &transfer::DisplayTransfer) -> Irq {
        let mut inner = self.inner.lock().unwrap();
        let began = std::time::Instant::now();
        let ((is, ie), (os, oe)) = (t.input_range(), t.output_range());
        // 3DS-MOON3: each new transfer shape (sizes, flags, the output address) is noted once
        if inner.transfer_shapes.insert((t.input_dims, t.output_dims, t.flags, t.output)) {
            let line = format!(
                "display transfer shape: {:#x} {}x{} fmt {} -> {:#x} {}x{} fmt {} (flags {:#x})",
                t.input,
                t.input_dims & 0xFFFF,
                t.input_dims >> 16,
                t.input_format(),
                t.output,
                t.output_dims & 0xFFFF,
                t.output_dims >> 16,
                t.output_format(),
                t.flags
            );
            inner.note(line);
        }
        // 3DS-W5e: a transfer out of a resident target runs on the GPU (no read-back, no CPU loop)
        if inner.vk.as_mut().is_some_and(|vk| vk.display_transfer_on_gpu(guest, t)) {
            inner.transfers += 1;
            inner.profile.transfers += 1;
            inner.profile.transfer_us += began.elapsed().as_micros() as u64;
            inner.drain_vk();
            return Irq::Ppf;
        }
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
            vk.sync_read(guest, is, ie, vk::WHY_TRANSFER);
            vk.sync_read(guest, os, oe, vk::WHY_WRITE);
        }
        let line = transfer::display_transfer(guest, t);
        if let Some(vk) = inner.vk.as_mut() {
            vk.written(os, oe);
        }
        inner.transfers += 1;
        inner.profile.transfers += 1;
        inner.profile.transfer_us += began.elapsed().as_micros() as u64;
        inner.drain_vk();
        inner.say(line);
        Irq::Ppf
    }

    /// GX command 4: texture copy (the same coherency as a display transfer)
    pub fn texture_copy(&self, guest: &dyn Guest, input: u32, output: u32, size: u32, in_wg: u32, out_wg: u32) -> Irq {
        let mut inner = self.inner.lock().unwrap();
        let began = std::time::Instant::now();
        let ((is, ie), (os, oe)) = transfer::texture_copy_ranges(input, output, size, in_wg, out_wg);
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
            vk.sync_read(guest, is, ie, vk::WHY_TRANSFER);
            vk.sync_read(guest, os, oe, vk::WHY_WRITE);
        }
        let line = transfer::texture_copy(guest, input, output, size, in_wg, out_wg);
        if let Some(vk) = inner.vk.as_mut() {
            vk.written(os, oe);
        }
        inner.copies += 1;
        inner.profile.transfers += 1;
        inner.profile.transfer_us += began.elapsed().as_micros() as u64;
        inner.drain_vk();
        inner.say(line);
        Irq::Ppf
    }

    /// before a memory fill over [start, end) is written: pending draws land, and resident targets
    /// it covers only in part are read back (their other bytes must survive the fill)
    pub fn before_fill(&self, guest: &dyn Guest, start: u32, end: u32) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.sync_partial(guest, start, end);
        }
        inner.drain_vk();
    }

    /// a memory fill the GSP ran over [start, end): depth targets clear, colour targets it covers
    /// whole clear at their next pass (no read-back, no upload)
    pub fn note_fill(&self, guest: &dyn Guest, start: u32, end: u32, value: u32) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.flush(guest);
            vk.note_fill(guest, start, end, value);
        }
    }

    /// the guest is about to read [start, end) of guest memory (a GX DMA's source, a cache
    /// invalidate before a CPU read): resident targets with newer bytes there are read back
    pub fn sync_read(&self, guest: &dyn Guest, start: u32, end: u32, why: usize) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(vk) = inner.vk.as_mut() {
            vk.sync_read(guest, start, end, why);
        }
        inner.drain_vk();
    }

    /// guest memory in [start, end) is about to be written by the guest's own copy (a GX DMA):
    /// targets with newer bytes there are read back first (a partial write must merge)
    pub fn before_write(&self, guest: &dyn Guest, start: u32, end: u32) {
        self.sync_read(guest, start, end, vk::WHY_WRITE);
    }

    /// guest memory in [start, end) was written: the targets there upload at their next pass
    pub fn written(&self, start: u32, end: u32) {
        if let Some(vk) = self.inner.lock().unwrap().vk.as_mut() {
            vk.written(start, end);
        }
    }

    /// both LCDs' framebuffers as the scan-out reads them (resident targets over them read back
    /// first), upright RGBA
    pub fn read_screens(&self, guest: &dyn Guest) -> [Option<lcd::Image>; 2] {
        let screens = self.screens();
        let widths = [lcd::TOP_WIDTH, lcd::BOTTOM_WIDTH];
        for (s, &width) in screens.iter().zip(&widths) {
            if s.address != 0 {
                let (start, end) = lcd::range(s, width);
                self.sync_read(guest, start, end, vk::WHY_LCD);
            }
        }
        [lcd::read_screen(guest, &screens[0], widths[0]), lcd::read_screen(guest, &screens[1], widths[1])]
    }

    /// what the GPU did since the last call (the feed's once-a-second line)
    pub fn profile_since_last(&self) -> String {
        let mut inner = self.inner.lock().unwrap();
        let mut now = inner.profile;
        now.assemble_us = inner.pica.prof;
        if let Some(vk) = inner.vk.as_ref() {
            now.vk = vk.profile;
        }
        let line = profile_line(&inner.profile_said, &now);
        inner.profile_said = now;
        line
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
