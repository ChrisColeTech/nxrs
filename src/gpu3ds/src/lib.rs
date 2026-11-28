//! gpu3ds: the 3DS GPU. The GSP hands it GX commands (process command list, display transfer,
//! texture copy) and register writes; it runs the PICA200 command processor (`gx`), turns draws
//! into Vulkan work (`vk`: the vertex program and the TEV combiners as SPIR-V, `shader`), runs the
//! PPF copy engine (`transfer`) and keeps the LCD framebuffer state (`lcd`). Everything addresses
//! guest memory physically through `Guest`; render targets live in guest memory as on the
//! hardware. Parts of the hardware that are not built are named in the gap ledger per draw.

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

struct Inner {
    pica: gx::Pica,
    vk: Option<vk::Vk>,
    gaps: Vec<(String, u64)>,
    log: Vec<String>,
    /// the GPU external registers written through WriteHWRegs (offset -> value)
    hw: std::collections::BTreeMap<u32, u32>,
    screens: [lcd::Screen; 2],
    transfers: u64,
    copies: u64,
}

pub struct Gpu {
    inner: Mutex<Inner>,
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
        let mut inner = Inner {
            pica: gx::Pica::default(),
            vk,
            gaps: Vec::new(),
            log: Vec::new(),
            hw: Default::default(),
            screens: Default::default(),
            transfers: 0,
            copies: 0,
        };
        if let Some(gap) = gap {
            inner.gap(gap);
        }
        Gpu { inner: Mutex::new(inner), device }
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
            let slow: Vec<String> = vk.slow.drain(..).collect();
            for line in slow {
                inner.say(line);
            }
        }
        inner.say(format!("command list {address:#x} ({bytes:#x} bytes): {count} draws, {} P3D", irqs.len()));
        // 3DS-W5b: where a slow list's time went (the list holds the calling guest thread)
        let total = began.elapsed();
        if total.as_millis() >= 10 {
            inner.say(format!(
                "command list {address:#x}: {} ms (parse + vertex/texture decode {} ms, Vulkan {} ms)",
                total.as_millis(),
                parsed.as_millis(),
                (total - parsed).as_millis()
            ));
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
