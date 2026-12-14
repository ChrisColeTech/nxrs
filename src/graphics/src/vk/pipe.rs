//! Pipelines.
//!
//! Every state NVN changes per draw is dynamic (extended dynamic state 1-3 and dynamic vertex input), so a graphics
//! pipeline's key is only its shaders, its attachment formats and its sample count; every program shares the one
//! layout (`layout`). That keeps the pipeline count close to the program count, which is what bounds the driver's
//! memory: NVIDIA's driver grew to 61 GB when one game's pipelines multiplied per state.
//!
//! A pipeline nothing built yet is linked from four parts (VK_EXT_graphics_pipeline_library):
//! vertex input, pre-rasterization shaders, fragment shader, fragment output, each compiled once and kept by what it
//! depends on; a new combination of known parts is only linked (about a millisecond against 50-250 ms for a whole
//! pipeline: Super Mario Bros. Wonder's frames of 60-2,000 ms at every new place). The whole, optimized pipeline is
//! then built on a background thread and takes the linked one's place. `NXGFX_GPL=0`: whole pipelines only.
//!
//! New keys are appended to a key file; `prewarm` builds the keys of earlier runs on background threads, the latest
//! runs' first, stopping at a private-memory budget (`NXGFX_PREWARM_BUDGET_MB`, default a sixteenth of the machine's
//! memory, 2048-8192) or a count cap. A VkPipelineCache is kept on disk.

use super::shader::Module;
use super::Gpu;
use crate::nvn::prog::ShaderKey;
use ash::vk;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug, Default)]
pub struct GfxKey {
    /// vertex, fragment, geometry, tess control (or task), tess evaluation (or mesh); zero = none
    pub shaders: [ShaderKey; 5],
    pub colors: [i32; 8],
    pub ncolor: u8,
    pub depth: i32,
    pub samples: u8,
    /// the vertex input layout's hash (0 = dynamic vertex input, set per draw). Non-zero only where the driver lacks
    /// VK_EXT_vertex_input_dynamic_state (docs/43 R1): the layout is then baked into the pipeline. Not persisted to the
    /// key file (the disk keys are vin 0), so `vin` changes nothing on Windows/Linux.
    pub vin: u64,
    /// the blend state's hash (0 = dynamic blend, set per draw). Non-zero only where the driver lacks eds3's blend
    /// trio (MoltenVK): enable, equation and write mask are then baked into the pipeline, one variant per state.
    pub blend: u64,
    /// the depth clip range baked into the pipeline (0 = dynamic, set per draw; `CLIP_MINUS_ONE`; `CLIP_ZERO`).
    /// Non-zero only where the driver lacks eds3's depth-clip-negative-one-to-one state (MoltenVK, measured:
    /// `extendedDynamicState3DepthClipNegativeOneToOne = false` beside `depthClipControl = true`): the device's
    /// depth mode is then in the pipeline's viewport state. Not persisted to the key file, as `vin`.
    pub clip: u8,
}

/// `GfxKey::clip`: clip z in [-w, w] (NVN's default depth mode, NEAR_IS_MINUS_W).
pub const CLIP_MINUS_ONE: u8 = 1;
/// `GfxKey::clip`: clip z in [0, w] (nvnDeviceSetDepthMode NEAR_IS_ZERO; Vulkan's own default).
pub const CLIP_ZERO: u8 = 2;

/// The key's static clip range for a device: none where the driver sets the range per draw.
pub fn static_clip(dynamic: bool, depth_zero: bool) -> u8 {
    match (dynamic, depth_zero) {
        (true, _) => 0,
        (false, false) => CLIP_MINUS_ONE,
        (false, true) => CLIP_ZERO,
    }
}

/// The viewport state's depth clip control for a key with a static clip range (None: dynamic, nothing chained).
/// Without it a pipeline clips z to Vulkan's [0, w]: a game in NVN's default depth mode lost everything in front of
/// its clip space's middle, and a quad drawn at z = -w (NSMBU's blits, the last one into the window's image among
/// them) was clipped away whole.
fn clip_control(k: &GfxKey) -> Option<vk::PipelineViewportDepthClipControlCreateInfoEXT<'static>> {
    (k.clip != 0).then(|| {
        vk::PipelineViewportDepthClipControlCreateInfoEXT::default().negative_one_to_one(k.clip == CLIP_MINUS_ONE)
    })
}

/// A static blend state (`GfxKey::blend` names it): the color-blend attachment states the pipeline bakes, one
/// attachment per render target, exactly what the eds3 dynamic commands would have set per draw.
#[derive(Clone, Default)]
pub struct StaticBlend {
    pub atts: Vec<vk::PipelineColorBlendAttachmentState>,
}

/// The static blend states the draw path recorded, by their hash (`GfxKey::blend`).
static BLEND_STATES: Mutex<Option<HashMap<u64, Arc<StaticBlend>>>> = Mutex::new(None);

/// Records a static blend state for `hash` (kept if first, so the pipeline builders share one copy).
pub fn store_blend(hash: u64, blend: StaticBlend) {
    BLEND_STATES
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry(hash)
        .or_insert_with(|| Arc::new(blend));
}

/// The static blend state for `hash`, or `None` (hash 0 / dynamic blend / never recorded).
pub fn blend_of(hash: u64) -> Option<Arc<StaticBlend>> {
    BLEND_STATES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&hash).cloned())
}

/// A static vertex input layout (`GfxKey::vin` names it): the classic binding/attribute descriptions and the divisor
/// state for instance-rate streams, as a Vulkan pipeline's `VertexInputStateCreateInfo` uses them.
#[derive(Clone, Default)]
pub struct StaticVin {
    pub binds: Vec<vk::VertexInputBindingDescription>,
    pub attrs: Vec<vk::VertexInputAttributeDescription>,
    pub divisors: Vec<vk::VertexInputBindingDivisorDescriptionEXT>,
}

/// The static vertex input layouts the draw path recorded, by their hash (`GfxKey::vin`).
static VIN_LAYOUTS: Mutex<Option<HashMap<u64, Arc<StaticVin>>>> = Mutex::new(None);

/// Records a static vertex input layout for `hash` (kept if first, so the pipeline builders share one copy).
pub fn store_vin(hash: u64, vin: StaticVin) {
    VIN_LAYOUTS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry(hash)
        .or_insert_with(|| Arc::new(vin));
}

/// The static vertex input layout for `hash`, or `None` (hash 0 / dynamic vertex input / never recorded).
pub fn vin_of(hash: u64) -> Option<Arc<StaticVin>> {
    VIN_LAYOUTS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&hash).cloned())
}

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub enum Key {
    Gfx(GfxKey),
    Compute(ShaderKey),
}

/// Key-file record tags after 0 (graphics) and 1 (compute), written only where the driver bakes the vertex input or
/// the blend state into each pipeline (MoltenVK): a graphics key with its static state's hashes and clip range, and
/// the vertex input layout and blend state those hashes name.
const REC_STATIC_GFX: u8 = 2;
const REC_VIN: u8 = 3;
const REC_BLEND: u8 = 4;

impl Key {
    /// The key file's record: `to_bytes` (also the crash list's form), or with a static state the tag 2 record that
    /// keeps it, so the next run's prewarm can build the pipeline a draw will ask for.
    fn file_bytes(self) -> Vec<u8> {
        let mut v = self.to_bytes();
        if let Key::Gfx(k) = self {
            if k.vin != 0 || k.blend != 0 || k.clip != 0 {
                v[0] = REC_STATIC_GFX;
                v.extend_from_slice(&k.vin.to_le_bytes());
                v.extend_from_slice(&k.blend.to_le_bytes());
                v.push(k.clip);
            }
        }
        v
    }
    fn to_bytes(self) -> Vec<u8> {
        let mut v = Vec::new();
        match self {
            Key::Gfx(k) => {
                v.push(0u8);
                for s in k.shaders {
                    v.extend_from_slice(&s);
                }
                for c in k.colors {
                    v.extend_from_slice(&c.to_le_bytes());
                }
                v.push(k.ncolor);
                v.extend_from_slice(&k.depth.to_le_bytes());
                v.push(k.samples);
            }
            Key::Compute(s) => {
                v.push(1u8);
                v.extend_from_slice(&s);
            }
        }
        v
    }
    fn from_bytes(b: &[u8]) -> Option<(Key, usize)> {
        match *b.first()? {
            REC_STATIC_GFX => {
                let mut plain = b.get(..79)?.to_vec();
                plain[0] = 0;
                let (Key::Gfx(mut k), n) = Key::from_bytes(&plain)? else {
                    return None;
                };
                let tail = b.get(n..n + 17)?;
                k.vin = u64::from_le_bytes(tail[..8].try_into().ok()?);
                k.blend = u64::from_le_bytes(tail[8..16].try_into().ok()?);
                k.clip = tail[16];
                Some((Key::Gfx(k), n + 17))
            }
            0 => {
                let n = 1 + 40 + 32 + 1 + 4 + 1;
                if b.len() < n {
                    return None;
                }
                let mut k = GfxKey::default();
                for i in 0..5 {
                    k.shaders[i].copy_from_slice(&b[1 + 8 * i..9 + 8 * i]);
                }
                for i in 0..8 {
                    k.colors[i] = i32::from_le_bytes(b[41 + 4 * i..45 + 4 * i].try_into().ok()?);
                }
                k.ncolor = b[73];
                k.depth = i32::from_le_bytes(b[74..78].try_into().ok()?);
                k.samples = b[78];
                Some((Key::Gfx(k), n))
            }
            1 => {
                if b.len() < 9 {
                    return None;
                }
                let mut s = [0u8; 8];
                s.copy_from_slice(&b[1..9]);
                Some((Key::Compute(s), 9))
            }
            _ => None,
        }
    }
}

/// Reads the little-endian words of a state record.
struct Words<'a>(&'a [u8], usize);

impl Words<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.0.get(self.1)?;
        self.1 += 1;
        Some(v)
    }
    fn u32(&mut self) -> Option<u32> {
        let v = self.0.get(self.1..self.1 + 4)?;
        self.1 += 4;
        Some(u32::from_le_bytes(v.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(self.u32()? as u64 | (self.u32()? as u64) << 32)
    }
}

fn vin_record(hash: u64, vin: &StaticVin) -> Vec<u8> {
    let mut v = vec![REC_VIN];
    v.extend_from_slice(&hash.to_le_bytes());
    let mut put = |w: u32| v.extend_from_slice(&w.to_le_bytes());
    put(vin.binds.len() as u32);
    for b in &vin.binds {
        put(b.binding);
        put(b.stride);
        put(b.input_rate.as_raw() as u32);
    }
    put(vin.attrs.len() as u32);
    for a in &vin.attrs {
        put(a.location);
        put(a.binding);
        put(a.format.as_raw() as u32);
        put(a.offset);
    }
    put(vin.divisors.len() as u32);
    for d in &vin.divisors {
        put(d.binding);
        put(d.divisor);
    }
    v
}

fn blend_record(hash: u64, blend: &StaticBlend) -> Vec<u8> {
    let mut v = vec![REC_BLEND];
    v.extend_from_slice(&hash.to_le_bytes());
    v.push(blend.atts.len() as u8);
    for a in &blend.atts {
        for w in [
            a.blend_enable,
            a.src_color_blend_factor.as_raw() as u32,
            a.dst_color_blend_factor.as_raw() as u32,
            a.color_blend_op.as_raw() as u32,
            a.src_alpha_blend_factor.as_raw() as u32,
            a.dst_alpha_blend_factor.as_raw() as u32,
            a.alpha_blend_op.as_raw() as u32,
            a.color_write_mask.as_raw(),
        ] {
            v.extend_from_slice(&w.to_le_bytes());
        }
    }
    v
}

fn read_vin(w: &mut Words) -> Option<(u64, StaticVin)> {
    // more entries than any device's limit is a torn or foreign record
    let count = |w: &mut Words| w.u32().filter(|&n| n <= 64);
    let hash = w.u64()?;
    let mut vin = StaticVin::default();
    for _ in 0..count(w)? {
        vin.binds.push(vk::VertexInputBindingDescription {
            binding: w.u32()?,
            stride: w.u32()?,
            input_rate: vk::VertexInputRate::from_raw(w.u32()? as i32),
        });
    }
    for _ in 0..count(w)? {
        vin.attrs.push(vk::VertexInputAttributeDescription {
            location: w.u32()?,
            binding: w.u32()?,
            format: vk::Format::from_raw(w.u32()? as i32),
            offset: w.u32()?,
        });
    }
    for _ in 0..count(w)? {
        vin.divisors.push(vk::VertexInputBindingDivisorDescriptionEXT {
            binding: w.u32()?,
            divisor: w.u32()?,
        });
    }
    Some((hash, vin))
}

fn read_blend(w: &mut Words) -> Option<(u64, StaticBlend)> {
    let hash = w.u64()?;
    let mut blend = StaticBlend::default();
    for _ in 0..w.u8()?.min(8) {
        blend.atts.push(vk::PipelineColorBlendAttachmentState {
            blend_enable: w.u32()?,
            src_color_blend_factor: vk::BlendFactor::from_raw(w.u32()? as i32),
            dst_color_blend_factor: vk::BlendFactor::from_raw(w.u32()? as i32),
            color_blend_op: vk::BlendOp::from_raw(w.u32()? as i32),
            src_alpha_blend_factor: vk::BlendFactor::from_raw(w.u32()? as i32),
            dst_alpha_blend_factor: vk::BlendFactor::from_raw(w.u32()? as i32),
            alpha_blend_op: vk::BlendOp::from_raw(w.u32()? as i32),
            color_write_mask: vk::ColorComponentFlags::from_raw(w.u32()?),
        });
    }
    Some((hash, blend))
}

/// The key file's keys in order, the static states it holds recorded for the pipeline builds (`store_vin`,
/// `store_blend`). Stops at the first record it cannot read (a torn end).
fn read_key_file(data: &[u8]) -> Vec<Key> {
    let mut keys = Vec::new();
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            REC_VIN => {
                let mut w = Words(data, i + 1);
                let Some((hash, vin)) = read_vin(&mut w) else { break };
                store_vin(hash, vin);
                i = w.1;
            }
            REC_BLEND => {
                let mut w = Words(data, i + 1);
                let Some((hash, blend)) = read_blend(&mut w) else { break };
                store_blend(hash, blend);
                i = w.1;
            }
            _ => {
                let Some((k, n)) = Key::from_bytes(&data[i..]) else { break };
                keys.push(k);
                i += n;
            }
        }
    }
    keys
}

/// Whether a key read from the key file can be built into a pipeline a draw will ask for: where the driver lacks the
/// dynamic vertex input or the dynamic blend trio (MoltenVK), a draw's key carries the layout's and the blend state's
/// hashes, so the file's key must carry them and their records must have been read. A key without them would match no
/// draw, and built without a vertex layout it is a pipeline Metal refuses (seen on an A14 iPad: 267 keys, 267
/// `Render pipeline compile failed`).
fn key_buildable(k: &Key, vin_dynamic: bool, blend_dynamic: bool) -> bool {
    match k {
        Key::Compute(_) => true,
        Key::Gfx(k) => {
            (vin_dynamic || (k.vin != 0 && vin_of(k.vin).is_some()))
                && (blend_dynamic || (k.blend != 0 && blend_of(k.blend).is_some()))
        }
    }
}

pub struct Pipes {
    /// static states (record tag, hash) this session has written to the key file
    stated: Mutex<std::collections::HashSet<(u8, u64)>>,
    map: Mutex<HashMap<Key, vk::Pipeline>>,
    /// pipeline-library parts by what they depend on (vk::Pipeline::null(): it could not be made)
    parts: Mutex<HashMap<Vec<u8>, vk::Pipeline>>,
    /// linked pipelines an optimized one has replaced (a recorded command buffer may still use them)
    retired: Mutex<Vec<vk::Pipeline>>,
    /// keys whose whole pipeline the background builder is to make
    optimize: Mutex<Option<std::sync::mpsc::Sender<(GfxKey, GfxKey, Vec<Arc<Module>>)>>>,
    pub linked: AtomicU64,
    pub optimized: AtomicU64,
    /// shader parts made ahead (`prebuild`)
    pub prebuilt: AtomicU64,
    pub cache: vk::PipelineCache,
    dir: Mutex<Option<PathBuf>>,
    known: Mutex<std::collections::HashSet<Key>>,
    pub created_sync: AtomicU64,
    pub prewarmed: AtomicU64,
}

fn cache_dir() -> Option<PathBuf> {
    std::env::var("NXGFX_CACHE").ok().map(PathBuf::from)
}

impl Pipes {
    pub fn new(d: &super::device::Device) -> Pipes {
        let dir = cache_dir();
        let data = dir
            .as_ref()
            .filter(|_| super::pcache::on())
            .and_then(|p| std::fs::read(p.join("pipeline-cache.bin")).ok())
            .filter(|data| super::pcache::header_ok(data, &d.props))
            .unwrap_or_default();
        let ci = vk::PipelineCacheCreateInfo::default().initial_data(&data);
        let cache = unsafe { d.dev.create_pipeline_cache(&ci, None) }
            .or_else(|_| unsafe {
                d.dev
                    .create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None)
            })
            .expect("pipeline cache");
        Pipes {
            stated: Mutex::new(Default::default()),
            map: Mutex::new(HashMap::new()),
            parts: Mutex::new(HashMap::new()),
            retired: Mutex::new(Vec::new()),
            optimize: Mutex::new(None),
            linked: AtomicU64::new(0),
            optimized: AtomicU64::new(0),
            prebuilt: AtomicU64::new(0),
            cache,
            dir: Mutex::new(dir),
            known: Mutex::new(Default::default()),
            created_sync: AtomicU64::new(0),
            prewarmed: AtomicU64::new(0),
        }
    }

    /// Where the key file and the pipeline cache live (the game's `_data`).
    pub fn set_dir(&self, p: PathBuf) {
        *self.dir.lock().unwrap() = Some(p);
    }

    fn note_key(&self, k: Key) {
        if !self.known.lock().unwrap().insert(k) {
            return;
        }
        if let Some(d) = self.dir.lock().unwrap().clone() {
            let _ = std::fs::create_dir_all(&d);
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(d.join("pipeline-keys.bin"))
            {
                let mut record = self.state_records(k);
                record.extend_from_slice(&k.file_bytes());
                let _ = f.write_all(&record);
            }
        }
    }

    /// The records of the static states `k` names that this session has not written yet.
    fn state_records(&self, k: Key) -> Vec<u8> {
        let mut v = Vec::new();
        let Key::Gfx(k) = k else {
            return v;
        };
        let mut stated = self.stated.lock().unwrap();
        if let Some(vin) = vin_of(k.vin) {
            if stated.insert((REC_VIN, k.vin)) {
                v.extend_from_slice(&vin_record(k.vin, &vin));
            }
        }
        if let Some(blend) = blend_of(k.blend) {
            if stated.insert((REC_BLEND, k.blend)) {
                v.extend_from_slice(&blend_record(k.blend, &blend));
            }
        }
        v
    }

    /// Writes the pipeline cache now (it is also saved incrementally, `pcache`).
    pub fn save(&self, g: &Gpu) {
        super::pcache::save_now(g);
    }

    pub fn count(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    /// Destroys every pipeline once the GPU is idle (tests of the prewarm; a device lost).
    pub fn clear(&self, g: &Gpu) {
        super::queue::finish();
        let mut m = self.map.lock().unwrap();
        for (_, p) in m.drain() {
            unsafe { g.dev().destroy_pipeline(p, None) };
        }
        for p in self.retired.lock().unwrap().drain(..) {
            unsafe { g.dev().destroy_pipeline(p, None) };
        }
    }
}

fn dynamic_states(g: &Gpu, tess: bool, mesh: bool) -> Vec<vk::DynamicState> {
    use vk::DynamicState as D;
    let c = &g.d.caps;
    let mut v = vec![
        D::VIEWPORT_WITH_COUNT,
        D::SCISSOR_WITH_COUNT,
        D::LINE_WIDTH,
        D::DEPTH_BIAS,
        D::BLEND_CONSTANTS,
        D::DEPTH_BOUNDS,
        D::STENCIL_COMPARE_MASK,
        D::STENCIL_WRITE_MASK,
        D::STENCIL_REFERENCE,
        D::CULL_MODE,
        D::FRONT_FACE,
        D::PRIMITIVE_TOPOLOGY,
        D::DEPTH_TEST_ENABLE,
        D::DEPTH_WRITE_ENABLE,
        D::DEPTH_COMPARE_OP,
        D::DEPTH_BOUNDS_TEST_ENABLE,
        D::STENCIL_TEST_ENABLE,
        D::STENCIL_OP,
        D::RASTERIZER_DISCARD_ENABLE,
        D::DEPTH_BIAS_ENABLE,
        D::PRIMITIVE_RESTART_ENABLE,
    ];
    // the blend trio is dynamic state only where the driver has eds3's blend features; without it the blend state is
    // baked into each pipeline (the static fallback, the same pattern as the vertex input)
    if c.blend_dyn {
        v.extend([D::COLOR_BLEND_ENABLE_EXT, D::COLOR_BLEND_EQUATION_EXT, D::COLOR_WRITE_MASK_EXT]);
    }
    // the vertex input is dynamic state only where the driver has VK_EXT_vertex_input_dynamic_state; without it the
    // layout is baked into each pipeline (the static fallback, docs/43 R1)
    if c.vin {
        v.push(D::VERTEX_INPUT_EXT);
    }
    if mesh {
        // a mesh pipeline has no vertex input or input assembly: those states may not be dynamic
        v.retain(|d| {
            !matches!(
                *d,
                D::PRIMITIVE_TOPOLOGY | D::PRIMITIVE_RESTART_ENABLE | D::VERTEX_INPUT_EXT
            )
        });
    }
    if c.logic_op_dyn {
        v.push(D::LOGIC_OP_EXT);
    }
    if c.patch_dyn && tess && !mesh {
        v.push(D::PATCH_CONTROL_POINTS_EXT);
    }
    if c.eds3_poly {
        v.push(D::POLYGON_MODE_EXT);
    }
    if c.eds3_samples {
        v.push(D::RASTERIZATION_SAMPLES_EXT);
    }
    if c.eds3_sample_mask {
        v.push(D::SAMPLE_MASK_EXT);
    }
    if c.eds3_a2c {
        v.push(D::ALPHA_TO_COVERAGE_ENABLE_EXT);
    }
    if c.eds3_logic_en {
        v.push(D::LOGIC_OP_ENABLE_EXT);
    }
    if c.eds3_clamp {
        v.push(D::DEPTH_CLAMP_ENABLE_EXT);
    }
    if c.eds3_clip_neg {
        v.push(D::DEPTH_CLIP_NEGATIVE_ONE_TO_ONE_EXT);
    }
    if c.eds3_cons_raster {
        v.push(D::CONSERVATIVE_RASTERIZATION_MODE_EXT);
    }
    v
}

fn samples_flag(n: u8) -> vk::SampleCountFlags {
    match n {
        2 => vk::SampleCountFlags::TYPE_2,
        4 => vk::SampleCountFlags::TYPE_4,
        8 => vk::SampleCountFlags::TYPE_8,
        16 => vk::SampleCountFlags::TYPE_16,
        _ => vk::SampleCountFlags::TYPE_1,
    }
}

fn depth_has_stencil(f: vk::Format) -> bool {
    matches!(
        f,
        vk::Format::D24_UNORM_S8_UINT
            | vk::Format::D32_SFLOAT_S8_UINT
            | vk::Format::S8_UINT
            | vk::Format::D16_UNORM_S8_UINT
    )
}
fn depth_has_depth(f: vk::Format) -> bool {
    f != vk::Format::UNDEFINED && f != vk::Format::S8_UINT
}

/// `driver_exclusive` (auto = on for Intel, whose driver crashes compiling and drawing at once): pipeline creation and
/// queue submissions take turns.
pub static EXCLUSIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Pipelines the driver's compiler died on: a pipeline whose compile (whole or linked from parts) was under way when
/// the process ended abruptly (`<data>/pipeline-compiling.bin`, written before each compile and removed after) is recorded in
/// `<data>/pipeline-crashed.bin` at the next start and not compiled again: its draws are skipped (a red line says so).
/// Donkey Kong Bananza: the NVIDIA compiler (nvgpucomp64) faults on one vertex + pixel pair, whole or linked from
/// parts; each stage compiles with other partners. One session ends there, the next ones go on without that program.
///
/// Only a session that died of an unhandled exception while compiles were in flight lists them (Windows: the
/// process's unhandled-exception filter writes `pipeline-compiling.crash` beside the marker, `crash_filter`). A
/// session ended any other way (killed by PID, a Rust allocation failure's abort at the memory cap, a panic) left the
/// marker too, and listed whatever was compiling at that moment as a "compiler crash" (OOT-FIX: two of Ocarina of
/// Time's scene pipelines, two draws a frame skipped from 2026-11-27 05:43 on, after OOT-COMBO's runs died at the
/// memory cap and were stopped at their time limit). Those keys are now compiled again.
static COMPILERS: CompileJournal = CompileJournal::new();

/// The crash mark beside the compile marker: present at start = the last session died of an unhandled exception.
fn crash_mark(marker: &std::path::Path) -> PathBuf {
    marker.with_extension("crash")
}

/// Windows: the process's last-chance filter. Reached only when no handler took the exception (the runtime's crash
/// reporter leaves a fault in another module, such as the driver's compiler, to the handlers after it): with compiles
/// in flight it writes the crash mark, then hands the exception to the filter it replaced.
#[cfg(windows)]
mod crash_filter {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SetUnhandledExceptionFilter, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
    };

    static PREV: AtomicUsize = AtomicUsize::new(0);
    static ONCE: std::sync::Once = std::sync::Once::new();

    pub fn install() {
        ONCE.call_once(|| {
            // SAFETY: replaces the process's top-level filter with one that chains to the previous filter
            let prev = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
            PREV.store(prev.map_or(0, |f| f as usize), Ordering::SeqCst);
        });
    }

    unsafe extern "system" fn filter(ep: *const EXCEPTION_POINTERS) -> i32 {
        super::COMPILERS.dying();
        let prev = PREV.load(Ordering::SeqCst);
        if prev != 0 {
            // SAFETY: the value SetUnhandledExceptionFilter returned, a filter of this signature
            let f: LPTOP_LEVEL_EXCEPTION_FILTER = Some(std::mem::transmute::<
                usize,
                unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32,
            >(prev));
            if let Some(f) = f {
                return f(ep);
            }
        }
        0 // EXCEPTION_CONTINUE_SEARCH: the process ends as it would have
    }
}
static CRASHED: Mutex<Option<std::collections::HashSet<GfxKey>>> = Mutex::new(None);

struct Inflight {
    keys: Vec<GfxKey>,
    /// Only a marker this session wrote may be removed on clean exit. An unconsumed previous crash stays intact.
    marker: Option<PathBuf>,
    closed: bool,
}

/// This lock covers marker I/O, never a driver call. Closing the journal and removing its marker are atomic with
/// respect to late workers starting/finishing compiles, including workers already waiting for this lock.
struct CompileJournal {
    stopping: AtomicBool,
    inflight: Mutex<Inflight>,
    /// compiles in flight (read by the crash filter, which takes no lock)
    count: std::sync::atomic::AtomicUsize,
    /// the crash mark's path, set at the first compile
    mark: std::sync::OnceLock<PathBuf>,
}

impl CompileJournal {
    const fn new() -> Self {
        Self {
            stopping: AtomicBool::new(false),
            inflight: Mutex::new(Inflight {
                keys: Vec::new(),
                marker: None,
                closed: false,
            }),
            count: std::sync::atomic::AtomicUsize::new(0),
            mark: std::sync::OnceLock::new(),
        }
    }

    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    /// The process is dying of an unhandled exception: with compiles in flight, the crash mark says so to the next
    /// session (`load_crashed`).
    fn dying(&self) {
        if self.count.load(Ordering::SeqCst) != 0 {
            if let Some(p) = self.mark.get() {
                let _ = std::fs::write(p, b"crash");
            }
        }
    }

    fn note(&self, path: &std::path::Path, k: &GfxKey, on: bool) {
        let mut s = self.inflight.lock().unwrap();
        if s.closed {
            return;
        }
        if on {
            if self.mark.get().is_none() {
                let _ = self.mark.set(crash_mark(path));
                #[cfg(windows)]
                crash_filter::install();
            }
            s.marker = Some(path.to_path_buf());
            s.keys.push(*k);
        } else if let Some(i) = s.keys.iter().position(|x| x == k) {
            s.keys.swap_remove(i);
        }
        self.count.store(s.keys.len(), Ordering::SeqCst);
        if s.keys.is_empty() {
            let _ = std::fs::remove_file(path);
        } else {
            let b: Vec<u8> = s
                .keys
                .iter()
                .flat_map(|k| Key::Gfx(*k).to_bytes())
                .collect();
            let _ = std::fs::write(path, b);
        }
    }

    fn shutdown(&self) -> std::io::Result<()> {
        self.stopping.store(true, Ordering::Release);
        let mut s = self.inflight.lock().unwrap();
        s.closed = true;
        s.keys.clear();
        self.count.store(0, Ordering::SeqCst);
        if let Some(path) = &s.marker {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Normal frontend quit only, before its exit deadline starts. Stop scheduling without joining detached driver
/// compiles; unfinished work at an intentional exit is not evidence of a compiler crash. Never clears CRASHED.
pub fn begin_clean_shutdown() {
    if let Err(e) = COMPILERS.shutdown() {
        crate::log::red(&format!(
            "clean exit: could not remove the pipeline compile marker: {e}"
        ));
    }
}

fn crash_files(g: &Gpu) -> Option<(PathBuf, PathBuf)> {
    let d = g.pipes.dir.lock().unwrap().clone()?;
    Some((
        d.join("pipeline-compiling.bin"),
        d.join("pipeline-crashed.bin"),
    ))
}

fn read_keys(b: &[u8]) -> Vec<Key> {
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match Key::from_bytes(&b[i..]) {
            Some((k, n)) => {
                v.push(k);
                i += n;
            }
            None => break,
        }
    }
    v
}

/// The draw keys (before IO linking) whose linked key `crashed` matched: skipped at once from then on (the list is
/// fixed for the session).
static CRASHED_SEEN: Mutex<Option<std::collections::HashSet<GfxKey>>> = Mutex::new(None);

fn crashed_seen(k: &GfxKey) -> bool {
    CRASHED_SEEN.lock().unwrap().as_ref().is_some_and(|s| s.contains(k))
}

fn note_crashed_seen(k: GfxKey) {
    CRASHED_SEEN.lock().unwrap().get_or_insert_with(Default::default).insert(k);
}

/// Whether `k` crashed the compiler in an earlier session (the crash list is read once, the in-flight file of the
/// last session folded into it then).
fn crashed(g: &Gpu, k: &GfxKey) -> bool {
    let mut c = CRASHED.lock().unwrap();
    if c.is_none() {
        let set = crash_files(g)
            .map(|(inflight, list)| load_crashed(&inflight, &list))
            .unwrap_or_default();
        *c = Some(set);
    }
    crash_matches(c.as_ref().unwrap(), k)
}

fn load_crashed(
    inflight: &std::path::Path,
    list: &std::path::Path,
) -> std::collections::HashSet<GfxKey> {
    let mut set = std::collections::HashSet::new();
    let old = read_keys(&std::fs::read(list).unwrap_or_default());
    let mut new = read_keys(&std::fs::read(inflight).unwrap_or_default());
    // Windows: listed only when the session died of an unhandled exception with them in flight (the crash mark);
    // ended any other way (killed, an abort), they were only in flight then (`COMPILERS`)
    let mark = crash_mark(inflight);
    let crashed = !cfg!(windows) || mark.exists();
    let _ = std::fs::remove_file(&mark);
    if !new.is_empty() && !crashed {
        crate::vklog!(
            "{} pipeline(s) were compiling when the last session ended, not by a crash (no {}): compiled again",
            new.len(),
            mark.display()
        );
        new.clear();
    }
    if !new.is_empty() {
        let mut all = std::fs::read(list).unwrap_or_default();
        for k in &new {
            all.extend_from_slice(&k.to_bytes());
        }
        let _ = std::fs::write(list, all);
        crate::log::red(&format!(
            "{} pipeline(s) were compiling when the last session ended (a compiler crash): not compiled again (a library part: its programs are compiled whole; a whole pipeline: its draws are skipped) ({})",
            new.len(),
            list.display()
        ));
    }
    let _ = std::fs::remove_file(inflight);
    for k in old.into_iter().chain(new) {
        if let Key::Gfx(gk) = k {
            set.insert(gk);
        }
    }
    if !set.is_empty() {
        crate::vklog!(
            "pipelines not compiled (they crashed the compiler in an earlier session): {}",
            set.len()
        );
    }
    set
}

fn crash_matches(set: &std::collections::HashSet<GfxKey>, k: &GfxKey) -> bool {
    let legacy = GfxKey {
        shaders: k.shaders.map(|s| super::shader::legacy_shader_key(&s)),
        ..*k
    };
    set.contains(k) || set.contains(&legacy)
}

/// The crash-list key of a program's pipeline-library part: its pre-rasterization shaders (`frag` false) or its pixel
/// shader, marked by an impossible colour count (never a real pipeline's key). DKB's vertex shader d87ccbede95b9f2c
/// crashes the compiler as a pre-rasterization part, with any pixel shader (the shader parts made ahead at
/// ProgramSetShaders died at 2.8 s in every session after the first, lane X2).
fn part_mark(k: &GfxKey, frag: bool) -> GfxKey {
    let mut m = GfxKey {
        ncolor: if frag { 254 } else { 255 },
        ..Default::default()
    };
    for (i, s) in k.shaders.iter().enumerate() {
        if (i == 1) == frag {
            m.shaders[i] = *s;
        }
    }
    m
}

/// A whole-pipeline compile starts (`on`) or ends: the in-flight file names the ones under way.
fn note_inflight(g: &Gpu, k: &GfxKey, on: bool) {
    let Some((inflight, _)) = crash_files(g) else {
        return;
    };
    let t0 = std::time::Instant::now();
    COMPILERS.note(&inflight, k, on);
    cost::marker(t0.elapsed());
}

/// Where a pipeline made at its draw spent its time (MKW-2). A draw whose pipeline nothing made ahead waits for it on
/// the replay or a translation thread; Mario Kart World had such waits of 1-4 s for one pipeline. Each driver call
/// made for it is timed with what it was and how many other driver compiles (the shader-part and optimizer threads,
/// which run below normal priority) were under way when it began, and the in-flight marker file's writes are timed
/// apart; a pipeline that took `SLOW` or more is logged with them (`Gpu::gfx_pipeline`).
mod cost {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::Duration;

    pub const SLOW: Duration = Duration::from_millis(250);
    /// Driver compiles under way, every thread.
    static COMPILING: AtomicU64 = AtomicU64::new(0);

    #[derive(Default)]
    struct Notes {
        /// (what, ms, other compiles under way when it began)
        calls: Vec<(&'static str, f64, u64)>,
        marker_ms: f64,
        markers: u32,
    }
    thread_local! {
        static NOTES: RefCell<Notes> = RefCell::new(Notes::default());
    }

    /// A driver call that makes a pipeline or a part of one, timed.
    pub fn compile<T>(what: &'static str, f: impl FnOnce() -> T) -> T {
        let others = COMPILING.fetch_add(1, Relaxed);
        let t0 = std::time::Instant::now();
        let r = f();
        COMPILING.fetch_sub(1, Relaxed);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        NOTES.with(|n| {
            let mut n = n.borrow_mut();
            if n.calls.len() < 16 {
                n.calls.push((what, ms, others));
            }
        });
        r
    }

    /// A write of the in-flight marker file by this thread.
    pub fn marker(d: Duration) {
        NOTES.with(|n| {
            let mut n = n.borrow_mut();
            n.marker_ms += d.as_secs_f64() * 1e3;
            n.markers += 1;
        });
    }

    /// Forgets this thread's notes (a pipeline's making begins).
    pub fn begin() {
        NOTES.with(|n| *n.borrow_mut() = Notes::default());
    }

    /// This thread's notes since `begin`, as the slow pipeline's line says them.
    pub fn told() -> String {
        NOTES.with(|n| {
            let n = n.borrow();
            let calls: Vec<String> = n
                .calls
                .iter()
                .map(|(what, ms, others)| format!("{what} {ms:.0} ms ({others} other compiles under way)"))
                .collect();
            format!(
                "driver calls: {}; the in-flight marker file written {} times in {:.0} ms",
                if calls.is_empty() { "none".to_string() } else { calls.join(", ") },
                n.markers,
                n.marker_ms
            )
        })
    }

    #[cfg(test)]
    mod tests {
        /// A pipeline's notes name each driver call with its time and the compiles under way beside it, and the
        /// marker file's writes; `begin` starts them over.
        #[test]
        fn notes_name_the_calls_and_the_marker_writes() {
            super::begin();
            assert_eq!(super::compile("a part", || 7), 7);
            super::marker(std::time::Duration::from_millis(3));
            super::marker(std::time::Duration::from_millis(2));
            let t = super::told();
            assert!(t.starts_with("driver calls: a part "), "{t}");
            assert!(t.contains("other compiles under way)"), "{t}");
            assert!(t.ends_with("the in-flight marker file written 2 times in 5 ms"), "{t}");
            super::begin();
            assert_eq!(super::told(), "driver calls: none; the in-flight marker file written 0 times in 0 ms");
        }
    }
}

/// `NXGFX_PIPE_LOG=1`: every pipeline the driver compiles is logged as it starts and ends (the one a compiler crash
/// stopped in is the last started and not ended).
fn pipe_log(what: &str, mods: &[&Module], phase: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("NXGFX_PIPE_LOG").as_deref() == Ok("1")) {
        return;
    }
    let keys: Vec<String> = mods
        .iter()
        .map(|m| m.key.iter().map(|b| format!("{b:02x}")).collect())
        .collect();
    let th = std::thread::current();
    crate::vklog!(
        "pipeline {what} {phase} on {} {:?}: {}",
        th.name().unwrap_or("?"),
        th.id(),
        keys.join(" ")
    );
}

/// Diagnostic compiler mode applies equally to whole graphics and compute pipelines.
/// In particular, NDVE's large compute programs must not silently ignore this switch.
fn optimization_flags() -> vk::PipelineCreateFlags {
    static NOOPT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *NOOPT.get_or_init(|| std::env::var("NXGFX_PIPE_NOOPT").as_deref() == Ok("1")) {
        vk::PipelineCreateFlags::DISABLE_OPTIMIZATION
    } else {
        vk::PipelineCreateFlags::empty()
    }
}

pub fn driver_exclusive(g: &Gpu) -> bool {
    driver_exclusive_d(&g.d)
}
pub fn driver_exclusive_d(d: &super::device::Device) -> bool {
    nxconfig::tristate("driver_exclusive").unwrap_or(d.props.vendor_id == 0x8086)
}

fn build_gfx(g: &Gpu, k: &GfxKey, mods: &[Arc<Module>]) -> Result<vk::Pipeline, String> {
    let _x = driver_exclusive(g).then(|| EXCLUSIVE.lock().unwrap());
    if COMPILERS.stopping() {
        return Err("pipeline compilation stopped for clean exit".into());
    }
    let stages: Vec<vk::PipelineShaderStageCreateInfo> = mods
        .iter()
        .map(|m| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(m.vk_stage())
                .module(m.module)
                .name(&m.entry)
        })
        .collect();
    let mesh = mods.iter().any(|m| m.mesh != 0);
    let tess = !mesh && mods.iter().any(|m| m.stage == 3 || m.stage == 4);
    let vin_hold = if g.d.caps.vin { None } else { vin_of(k.vin) };
    let mut vin_div = vk::PipelineVertexInputDivisorStateCreateInfoEXT::default();
    let vi = match vin_hold.as_deref() {
        Some(vin) if !vin.divisors.is_empty() => {
            vin_div = vin_div.vertex_binding_divisors(&vin.divisors);
            vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(&vin.binds)
                .vertex_attribute_descriptions(&vin.attrs)
                .push_next(&mut vin_div)
        }
        Some(vin) => vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&vin.binds)
            .vertex_attribute_descriptions(&vin.attrs),
        None => vk::PipelineVertexInputStateCreateInfo::default(),
    };
    let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(if tess {
        vk::PrimitiveTopology::PATCH_LIST
    } else {
        vk::PrimitiveTopology::TRIANGLE_LIST
    });
    let ts = vk::PipelineTessellationStateCreateInfo::default().patch_control_points(3);
    let mut clip = clip_control(k);
    let vp = match clip.as_mut() {
        Some(c) => vk::PipelineViewportStateCreateInfo::default().push_next(c),
        None => vk::PipelineViewportStateCreateInfo::default(),
    };
    let rs = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .line_width(1.0);
    let mask = [u32::MAX];
    let ms = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(samples_flag(k.samples))
        .sample_mask(&mask);
    let ds = vk::PipelineDepthStencilStateCreateInfo::default();
    // the static blend fallback: without eds3's blend trio the attachment states are in the pipeline
    let blend_hold = if g.d.caps.blend_dyn {
        None
    } else {
        blend_of(k.blend)
    };
    let att: Vec<vk::PipelineColorBlendAttachmentState> = match blend_hold.as_deref() {
        Some(blend) => blend.atts.clone(),
        None => (0..k.ncolor)
            .map(|_| {
                vk::PipelineColorBlendAttachmentState::default()
                    .color_write_mask(vk::ColorComponentFlags::RGBA)
            })
            .collect(),
    };
    let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&att);
    let dyns = dynamic_states(g, tess, mesh);
    let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyns);
    let colors: Vec<vk::Format> = k.colors[..k.ncolor as usize]
        .iter()
        .map(|&f| vk::Format::from_raw(f))
        .collect();
    let df = vk::Format::from_raw(k.depth);
    let mut ri = vk::PipelineRenderingCreateInfo::default()
        .color_attachment_formats(&colors)
        .depth_attachment_format(if depth_has_depth(df) {
            df
        } else {
            vk::Format::UNDEFINED
        })
        .stencil_attachment_format(if depth_has_stencil(df) {
            df
        } else {
            vk::Format::UNDEFINED
        });
    let mut ci = vk::GraphicsPipelineCreateInfo::default()
        .flags(db_flag(g) | optimization_flags())
        .stages(&stages)
        .viewport_state(&vp)
        .rasterization_state(&rs)
        .multisample_state(&ms)
        .depth_stencil_state(&ds)
        .color_blend_state(&cb)
        .dynamic_state(&dy)
        .layout(g.layout.pipeline)
        .push_next(&mut ri);
    if !mesh {
        ci = ci.vertex_input_state(&vi).input_assembly_state(&ia);
    }
    if tess {
        ci = ci.tessellation_state(&ts);
    }
    let ml: Vec<&Module> = mods.iter().map(|m| &**m).collect();
    pipe_log("graphics", &ml, "compiling");
    note_inflight(g, k, true);
    let (cache, hold) = create_cache(g);
    let p = cost::compile("a whole pipeline", || unsafe {
        g.dev().create_graphics_pipelines(cache, &[ci], None)
    });
    note_inflight(g, k, false);
    pipe_log("graphics", &ml, if p.is_ok() { "made" } else { "failed" });
    let p = p.map_err(|(_, e)| format!("vkCreateGraphicsPipelines: {e}"))?;
    // (made without the cache during a save: nothing new for the next save)
    if hold.is_some() {
        super::pcache::note_created(1);
    }
    Ok(p[0])
}

/// The cache a pipeline (or a part of one) is made with, and the hold it is used under: the live cache, or none
/// while a save reads the live cache (`pcache::shared`: the driver holds the cache for the whole of a save, and a
/// pipeline made with it meanwhile waited the save out on its draw's thread).
fn create_cache(g: &Gpu) -> (vk::PipelineCache, Option<std::sync::RwLockReadGuard<'static, ()>>) {
    match super::pcache::shared() {
        Some(hold) => (g.pipes.cache, Some(hold)),
        None => (vk::PipelineCache::null(), None),
    }
}

/// Pipelines of the shared layout read descriptor buffers when the device has them (`caps.descbuf`).
fn db_flag(g: &Gpu) -> vk::PipelineCreateFlags {
    if g.d.caps.descbuf {
        vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT
    } else {
        vk::PipelineCreateFlags::empty()
    }
}

/// One pipeline-library part, made once for its key.
fn gpl_part(
    g: &Gpu,
    key: Vec<u8>,
    what: vk::GraphicsPipelineLibraryFlagsEXT,
    ci: vk::GraphicsPipelineCreateInfo,
) -> Option<vk::Pipeline> {
    if let Some(&p) = g.pipes.parts.lock().unwrap().get(&key) {
        return (p != vk::Pipeline::null()).then_some(p);
    }
    // a part made on the replay's thread (a draw waits for it): what it was, so a first run shows why the ones made
    // ahead did not cover it (NXGFX_PIPE_LOG=1)
    if std::env::var("NXGFX_PIPE_LOG").as_deref() == Ok("1")
        && !std::thread::current()
            .name()
            .is_some_and(|n| n.starts_with("vk shader parts"))
    {
        static N: AtomicU64 = AtomicU64::new(0);
        if N.fetch_add(1, Ordering::Relaxed) < 400 {
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            crate::vklog!(
                "pipeline part {what:?} made at its draw on {}: key {hex}",
                std::thread::current().name().unwrap_or("?")
            );
        }
    }
    let mut li = vk::GraphicsPipelineLibraryCreateInfoEXT::default().flags(what);
    // no RETAIN_LINK_TIME_OPTIMIZATION_INFO: nothing links these with LINK_TIME_OPTIMIZATION (the optimized pipeline is
    // built whole from the modules, `build_gfx`), and the retained information made each part bigger and slower to
    // make (NXGFX_PART_LTO=1: retained, as before)
    static LTO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let lto = *LTO.get_or_init(|| std::env::var("NXGFX_PART_LTO").as_deref() == Ok("1"));
    let f = vk::PipelineCreateFlags::LIBRARY_KHR
        | db_flag(g)
        | if lto {
            vk::PipelineCreateFlags::RETAIN_LINK_TIME_OPTIMIZATION_INFO_EXT
        } else {
            vk::PipelineCreateFlags::empty()
        };
    let ci = ci.flags(f).push_next(&mut li);
    let name = if what == vk::GraphicsPipelineLibraryFlagsEXT::PRE_RASTERIZATION_SHADERS {
        "the pre-rasterization shaders' part"
    } else if what == vk::GraphicsPipelineLibraryFlagsEXT::FRAGMENT_SHADER {
        "the fragment shader's part"
    } else {
        "an interface part"
    };
    let (cache, _hold) = create_cache(g);
    let p = match cost::compile(name, || unsafe {
        g.dev().create_graphics_pipelines(cache, &[ci], None)
    }) {
        Ok(v) => v[0],
        Err((_, e)) => {
            static N: AtomicU64 = AtomicU64::new(0);
            if N.fetch_add(1, Ordering::Relaxed) < 8 {
                crate::log::red(&format!(
                    "pipeline part {what:?} could not be made ({e}): whole pipelines for it"
                ));
            }
            vk::Pipeline::null()
        }
    };
    let mut m = g.pipes.parts.lock().unwrap();
    if let Some(&there) = m.get(&key) {
        if there != vk::Pipeline::null() && p != vk::Pipeline::null() {
            unsafe { g.dev().destroy_pipeline(p, None) };
            return Some(there);
        }
    }
    m.insert(key, p);
    (p != vk::Pipeline::null()).then_some(p)
}

/// A graphics pipeline linked from its four parts (the shared layout, no link-time optimization: fast).
fn link_gfx(g: &Gpu, k: &GfxKey, mods: &[Arc<Module>]) -> Option<vk::Pipeline> {
    let _x = driver_exclusive(g).then(|| EXCLUSIVE.lock().unwrap());
    let mesh = mods.iter().any(|m| m.mesh != 0);
    let tess = !mesh && mods.iter().any(|m| m.stage == 3 || m.stage == 4);
    let dyns = dynamic_states(g, tess, mesh);
    let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyns);
    let colors: Vec<vk::Format> = k.colors[..k.ncolor as usize]
        .iter()
        .map(|&f| vk::Format::from_raw(f))
        .collect();
    let df = vk::Format::from_raw(k.depth);
    let ri = || {
        vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&colors)
            .depth_attachment_format(if depth_has_depth(df) {
                df
            } else {
                vk::Format::UNDEFINED
            })
            .stencil_attachment_format(if depth_has_stencil(df) {
                df
            } else {
                vk::Format::UNDEFINED
            })
    };
    let mask = [u32::MAX];
    let ms = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(samples_flag(k.samples))
        .sample_mask(&mask);
    let flags = [tess as u8, mesh as u8];
    let mut parts = Vec::with_capacity(4);
    // vertex input: the input assembly (the vertex layout and topology are dynamic where the driver has the state,
    // else baked in from the recorded layout — the static fallback, docs/43 R1)
    if !mesh {
        let vin_hold = if g.d.caps.vin { None } else { vin_of(k.vin) };
        let mut vin_div = vk::PipelineVertexInputDivisorStateCreateInfoEXT::default();
        let vi = match vin_hold.as_deref() {
            Some(vin) if !vin.divisors.is_empty() => {
                vin_div = vin_div.vertex_binding_divisors(&vin.divisors);
                vk::PipelineVertexInputStateCreateInfo::default()
                    .vertex_binding_descriptions(&vin.binds)
                    .vertex_attribute_descriptions(&vin.attrs)
                    .push_next(&mut vin_div)
            }
            Some(vin) => vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(&vin.binds)
                .vertex_attribute_descriptions(&vin.attrs),
            None => vk::PipelineVertexInputStateCreateInfo::default(),
        };
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(if tess {
            vk::PrimitiveTopology::PATCH_LIST
        } else {
            vk::PrimitiveTopology::TRIANGLE_LIST
        });
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .dynamic_state(&dy);
        parts.push(gpl_part(
            g,
            vec![1, flags[0], flags[1]],
            vk::GraphicsPipelineLibraryFlagsEXT::VERTEX_INPUT_INTERFACE,
            ci,
        )?);
    }
    // the shaders' parts: pre-rasterization and fragment shader (made ahead when the game sets a program: `prebuild`)
    let [pre, frag] = shader_parts(g, k, mods)?;
    parts.push(pre);
    parts.push(frag);
    // fragment output: the targets' formats, blending, multisampling
    {
        let mut key = vec![4, flags[0], flags[1], k.samples, k.ncolor];
        for c in &k.colors[..k.ncolor as usize] {
            key.extend_from_slice(&c.to_le_bytes());
        }
        key.extend_from_slice(&k.depth.to_le_bytes());
        // the static blend fallback: without eds3's blend trio the attachment states are in this part, and the
        // state's hash joins the part's key so the states do not share one pipeline
        let blend_hold = if g.d.caps.blend_dyn {
            None
        } else {
            blend_of(k.blend)
        };
        key.extend_from_slice(&k.blend.to_le_bytes());
        let att: Vec<vk::PipelineColorBlendAttachmentState> = match blend_hold.as_deref() {
            Some(blend) => blend.atts.clone(),
            None => (0..k.ncolor)
                .map(|_| {
                    vk::PipelineColorBlendAttachmentState::default()
                        .color_write_mask(vk::ColorComponentFlags::RGBA)
                })
                .collect(),
        };
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&att);
        let mut r = ri();
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .multisample_state(&ms)
            .color_blend_state(&cb)
            .dynamic_state(&dy)
            .push_next(&mut r);
        parts.push(gpl_part(
            g,
            key,
            vk::GraphicsPipelineLibraryFlagsEXT::FRAGMENT_OUTPUT_INTERFACE,
            ci,
        )?);
    }
    let mut li = vk::PipelineLibraryCreateInfoKHR::default().libraries(&parts);
    let ci = vk::GraphicsPipelineCreateInfo::default()
        .flags(db_flag(g))
        .layout(g.layout.pipeline)
        .push_next(&mut li);
    match cost::compile("the link", || unsafe {
        g.dev()
            .create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None)
    }) {
        Ok(v) => Some(v[0]),
        Err((_, e)) => {
            static N: AtomicU64 = AtomicU64::new(0);
            if N.fetch_add(1, Ordering::Relaxed) < 8 {
                crate::log::red(&format!(
                    "a pipeline could not be linked from its parts ({e}): made whole"
                ));
            }
            None
        }
    }
}

fn shader_part_key(k: &GfxKey, flags: [u8; 2], frag: bool) -> Vec<u8> {
    if frag {
        let mut key = vec![3, flags[0], flags[1], k.samples];
        key.extend_from_slice(&k.shaders[1]);
        key.extend_from_slice(&k.depth.to_le_bytes());
        key
    } else {
        let mut key = vec![2, flags[0], flags[1]];
        for (i, s) in k.shaders.iter().enumerate() {
            if i != 1 {
                key.extend_from_slice(s);
            }
        }
        // a static clip range is in this part's viewport state (nothing added where it is dynamic: the key's bytes
        // are as before there)
        if k.clip != 0 {
            key.push(k.clip);
        }
        key
    }
}

/// The pre-rasterization part (every stage but the fragment shader, viewport, rasterization, tessellation) and the
/// fragment shader part (its stage, depth / stencil, multisampling) of a pipeline: what costs the shader compiles.
fn shader_parts(g: &Gpu, k: &GfxKey, mods: &[Arc<Module>]) -> Option<[vk::Pipeline; 2]> {
    if COMPILERS.stopping() {
        return None;
    }
    // a pre-rasterization part needs its vertex (or mesh) shader: a program made ahead whose vertex shader is not
    // translated yet had none, and an empty pre-rasterization library is invalid (llvmpipe crashed on it: lane L)
    if !mods.iter().any(|m| m.stage != 1) {
        return None;
    }
    let mesh = mods.iter().any(|m| m.mesh != 0);
    let tess = !mesh && mods.iter().any(|m| m.stage == 3 || m.stage == 4);
    let dyns = dynamic_states(g, tess, mesh);
    let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyns);
    let df = vk::Format::from_raw(k.depth);
    let colors: Vec<vk::Format> = k.colors[..k.ncolor as usize]
        .iter()
        .map(|&f| vk::Format::from_raw(f))
        .collect();
    let ri = || {
        vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&colors)
            .depth_attachment_format(if depth_has_depth(df) {
                df
            } else {
                vk::Format::UNDEFINED
            })
            .stencil_attachment_format(if depth_has_stencil(df) {
                df
            } else {
                vk::Format::UNDEFINED
            })
    };
    let mask = [u32::MAX];
    let ms = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(samples_flag(k.samples))
        .sample_mask(&mask);
    let flags = [tess as u8, mesh as u8];
    let pre = {
        let stages: Vec<vk::PipelineShaderStageCreateInfo> = mods
            .iter()
            .filter(|m| m.stage != 1)
            .map(|m| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(m.vk_stage())
                    .module(m.module)
                    .name(&m.entry)
            })
            .collect();
        let key = shader_part_key(k, flags, false);
        let mut clip = clip_control(k);
        let vp = match clip.as_mut() {
            Some(c) => vk::PipelineViewportStateCreateInfo::default().push_next(c),
            None => vk::PipelineViewportStateCreateInfo::default(),
        };
        let rs = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .line_width(1.0);
        let ts = vk::PipelineTessellationStateCreateInfo::default().patch_control_points(3);
        let mut r = ri();
        let mut ci = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .viewport_state(&vp)
            .rasterization_state(&rs)
            .dynamic_state(&dy)
            .layout(g.layout.pipeline)
            .push_next(&mut r);
        if tess {
            ci = ci.tessellation_state(&ts);
        }
        // a part the compiler died on in an earlier session is not made again: the program is compiled whole
        let mark = part_mark(k, false);
        if crashed(g, &mark) {
            return None;
        }
        note_inflight(g, &mark, true);
        let p = gpl_part(
            g,
            key,
            vk::GraphicsPipelineLibraryFlagsEXT::PRE_RASTERIZATION_SHADERS,
            ci,
        );
        note_inflight(g, &mark, false);
        p?
    };
    let frag = {
        let stages: Vec<vk::PipelineShaderStageCreateInfo> = mods
            .iter()
            .filter(|m| m.stage == 1)
            .map(|m| {
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(m.vk_stage())
                    .module(m.module)
                    .name(&m.entry)
            })
            .collect();
        let key = shader_part_key(k, flags, true);
        let ds = vk::PipelineDepthStencilStateCreateInfo::default();
        let mut r = ri();
        let ci = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .multisample_state(&ms)
            .depth_stencil_state(&ds)
            .dynamic_state(&dy)
            .layout(g.layout.pipeline)
            .push_next(&mut r);
        let mark = part_mark(k, true);
        if crashed(g, &mark) {
            return None;
        }
        note_inflight(g, &mark, true);
        let p = gpl_part(
            g,
            key,
            vk::GraphicsPipelineLibraryFlagsEXT::FRAGMENT_SHADER,
            ci,
        );
        note_inflight(g, &mark, false);
        p?
    };
    Some([pre, frag])
}

/// The (sample count, depth format) pairs pipelines were made for lately (the fragment parts made ahead use them).
static TARGETS: Mutex<Vec<(u8, i32)>> = Mutex::new(Vec::new());

fn note_targets(k: &GfxKey) {
    let mut t = TARGETS.lock().unwrap();
    if let Some(i) = t.iter().position(|&x| x == (k.samples, k.depth)) {
        let x = t.remove(i);
        t.insert(0, x);
    } else {
        t.insert(0, (k.samples, k.depth));
        t.truncate(4);
    }
}

/// nvnProgramSetShaders: the program's shader parts are made ahead on a background thread (a pipeline of it is then
/// only linked at its first draw: a new place in a game no longer waits for its shaders to compile there). The
/// fragment part for the depth formats and sample counts pipelines were made for lately.
pub fn prebuild(g: &'static Gpu, keys: Vec<ShaderKey>) {
    // shader_thread=0: nothing made on threads of its own (every pipeline at its first draw)
    if COMPILERS.stopping() || !g.d.caps.gpl || keys.is_empty() || !nxconfig::flag("shader_thread")
    {
        return;
    }
    static TX: Mutex<Option<std::sync::mpsc::Sender<Vec<ShaderKey>>>> = Mutex::new(None);
    let mut tx = TX.lock().unwrap();
    if COMPILERS.stopping() {
        return;
    }
    if tx.is_none() {
        let (s, r) = std::sync::mpsc::channel::<Vec<ShaderKey>>();
        let r = Arc::new(Mutex::new(r));
        // two (four on the 16-core test machine made Super Mario Bros. Wonder's first run worse: multi-second frames)
        for i in 0..2 {
            let r = r.clone();
            let _ = std::thread::Builder::new().name(format!("vk shader parts {i}")).spawn(move || {
                low_priority();
                // the driver's memory bounds it: the process's private memory other than the game's own and the GPU
                // allocator's blocks (`accounted`), and its growth since the first part, at most parts_cap()
                let cap = parts_cap();
                static BASE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
                loop {
                    let job = r.lock().unwrap().recv();
                    let Ok(keys) = job else { return };
                    if COMPILERS.stopping() {
                        return;
                    }
                    let (private, known) = (private_bytes(), accounted(g));
                    let base = *BASE.get_or_init(|| {
                        crate::vklog!("shader parts made ahead: at the first, the process's private memory is {} MB, {} MB of it the game's own and the GPU allocator's blocks; they stop {} MB past the rest (NXGFX_PARTS_PRIVATE_MB)", private >> 20, known >> 20, cap >> 20);
                        private.saturating_sub(known)
                    });
                    if parts_past_cap(private, known, base, cap) {
                        static SAID: AtomicBool = AtomicBool::new(false);
                        if !SAID.swap(true, Ordering::Relaxed) {
                            crate::vklog!("shader parts are no longer made ahead: the process's private memory other than the game's own and the GPU allocator's blocks ({} MB of {} MB) grew more than {} MB past the {} MB it was at the first part (NXGFX_PARTS_PRIVATE_MB)", private.saturating_sub(known) >> 20, private >> 20, cap >> 20, base >> 20);
                        }
                        continue;
                    }
                    let _x = driver_exclusive(g).then(|| EXCLUSIVE.lock().unwrap());
                    let mut k = GfxKey::default();
                    let mut mods = Vec::new();
                    for key in keys {
                        // a shader not translated yet is made when its draw comes (the live translator)
                        let Some(m) = g.shaders.get(g.dev(), &key) else { continue };
                        if (m.stage as usize) < 5 {
                            k.shaders[m.stage as usize] = m.key;
                            mods.push(m);
                        }
                    }
                    if mods.is_empty() {
                        continue;
                    }
                    link_io(g, &mut k, &mut mods);
                    let targets = TARGETS.lock().unwrap().clone();
                    for (samples, depth) in if targets.is_empty() { vec![(1, 0)] } else { targets } {
                        k.samples = samples;
                        k.depth = depth;
                        if shader_parts(g, &k, &mods).is_some() {
                            g.pipes.prebuilt.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
        *tx = Some(s);
    }
    let _ = tx.as_ref().unwrap().send(keys);
}

/// The growth past which no more shader parts are made ahead: NXGFX_PARTS_PRIVATE_MB, default an eighth of the
/// machine's memory, at least 6 GB. What grows is the process's private memory other than the game's own and the GPU
/// allocator's blocks (`accounted`), measured from the first part on (`parts_past_cap`). (A budget on the parts' own
/// growth stopped them at 4.3 s in Super Mario Bros. Wonder's first run, the game's boot loading counted with them:
/// 3,100 parts, the process at 2.4 GB, and the first level compiled 61 pipelines in 2 s. A fixed 6 GB of the whole
/// process counted the guest's own memory too: Super Smash Bros. Ultimate's process passes it before its first
/// match, so every new stage's and effect's parts were made at their draws on the replay thread, 50-330 ms frames
/// mid-match. An eighth of the machine for the whole process did the same to Mario Kart World on a 128 GB machine:
/// its process is 17-19 GB, 13 GB of it the game's own and the allocator's blocks, and passed 16.3 GB 39-120 s into
/// every run, in its first loads; every program set after that had its parts compiled at its first draw on the
/// replay thread, 80-440 ms a pipeline in Free Roam, where new programs keep coming: MKW-2.)
fn parts_cap() -> u64 {
    std::env::var("NXGFX_PARTS_PRIVATE_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or_else(|| parts_cap_for(super::total_phys()), |mb| mb << 20)
}

fn parts_cap_for(total_phys: u64) -> u64 {
    (total_phys / 8).max(6 << 30)
}

/// Whether the parts' budget is spent: the process's private memory other than what is accounted for (`private`
/// less `known`: the game's own memory and the GPU allocator's blocks) has grown more than `cap` past what it was at
/// the first part (`base`).
fn parts_past_cap(private: u64, known: u64, base: u64, cap: u64) -> bool {
    private.saturating_sub(known).saturating_sub(base) > cap
}

/// The private memory of this process that is known not to be the driver's compiler's: the game's own committed
/// memory (its heap and its physical maps; none without a guest: tools, tests) and the GPU allocator's blocks
/// (Mario Kart World, MKW-2: the private memory less these two stayed at 5.8-6.1 GB from 30 s to 122 s of a run while
/// the blocks grew 6.7 -> 8.2 GB and the game's own 3.0 -> 5.0 GB). Taken at most four times a second: the first
/// walks every region of two address ranges, the second reads the allocator's report under its lock.
fn accounted(g: &Gpu) -> u64 {
    static LAST: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((at, v)) = *last {
        if at.elapsed() < std::time::Duration::from_millis(250) {
            return v;
        }
    }
    let guest = nxrt::kernel::try_get().map_or(0, |k| {
        let (heap, alias) = k.space.committed();
        heap + alias
    });
    let blocks = g.alloc.lock().unwrap().generate_report().total_reserved_bytes;
    let v = guest + blocks;
    *last = Some((std::time::Instant::now(), v));
    v
}

/// A pipeline replaced (its optimized build took its place, or another thread made the same one first): destroyed once
/// the work recorded with it has run. They were kept to the end of the session: the driver's memory for each linked
/// pipeline stayed (Mario Kart World's private memory grew with every pipeline made in play).
fn retire(g: &Gpu, p: vk::Pipeline) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("NXGFX_RETIRE_KEEP").as_deref() != Ok("1")) {
        g.pipes.retired.lock().unwrap().push(p);
        return;
    }
    g.q.defer_after_use(Box::new(move |g: &Gpu| unsafe {
        g.dev().destroy_pipeline(p, None)
    }));
}

/// The background builders of the whole pipelines that replace linked ones (below normal priority).
/// `at`: the key the pipeline is found by; `k`: the one it is built from (its linked variant, `link_io`).
fn queue_optimize(g: &'static Gpu, at: GfxKey, k: GfxKey, mods: Vec<Arc<Module>>) {
    let mut tx = g.pipes.optimize.lock().unwrap();
    if COMPILERS.stopping() {
        return;
    }
    if tx.is_none() {
        let (s, r) = std::sync::mpsc::channel::<(GfxKey, GfxKey, Vec<Arc<Module>>)>();
        let r = Arc::new(Mutex::new(r));
        for i in 0..2 {
            let r = r.clone();
            let _ = std::thread::Builder::new()
                .name(format!("vk pipeline optimizer {i}"))
                .spawn(move || {
                    low_priority();
                    loop {
                        let job = r.lock().unwrap().recv();
                        let Ok((at, k, mods)) = job else { return };
                        if COMPILERS.stopping() {
                            return;
                        }
                        if crashed(g, &k) {
                            continue;
                        }
                        if let Ok(p) = build_gfx(g, &k, &mods) {
                            let old = g.pipes.map.lock().unwrap().insert(Key::Gfx(at), p);
                            if let Some(o) = old {
                                retire(g, o);
                            }
                            g.pipes.optimized.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
        }
        *tx = Some(s);
    }
    let _ = tx.as_ref().unwrap().send((at, k, mods));
}

fn build_compute(g: &Gpu, m: &Module) -> Result<vk::Pipeline, String> {
    let _x = driver_exclusive(g).then(|| EXCLUSIVE.lock().unwrap());
    if COMPILERS.stopping() {
        return Err("pipeline compilation stopped for clean exit".into());
    }
    let st = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(m.module)
        .name(&m.entry);
    let ci = vk::ComputePipelineCreateInfo::default()
        .flags(db_flag(g) | optimization_flags())
        .stage(st)
        .layout(g.layout.pipeline);
    pipe_log("compute", &[m], "compiling");
    let (cache, hold) = create_cache(g);
    let p = unsafe { g.dev().create_compute_pipelines(cache, &[ci], None) };
    pipe_log("compute", &[m], if p.is_ok() { "made" } else { "failed" });
    let p = p.map_err(|(_, e)| format!("vkCreateComputePipelines: {e}"))?;
    if hold.is_some() {
        super::pcache::note_created(1);
    }
    Ok(p[0])
}

/// 1 an unsigned integer colour format, 2 a signed one, 0 otherwise.
fn int_class(f: vk::Format) -> u8 {
    let n = format!("{f:?}");
    if n.contains("UINT") {
        1
    } else if n.contains("SINT") {
        2
    } else {
        0
    }
}

/// A program's stage before the pixel shader with outputs for the varyings the pixel shader reads and it never writes
/// (undefined on the console, an interface error on Vulkan): the variant module in `mods` and its key in `k`.
/// `NXGFX_LINK_IO=0` off.
fn link_io(g: &Gpu, k: &mut GfxKey, mods: &mut [Arc<Module>]) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("NXGFX_LINK_IO").as_deref() != Ok("0"))
        || mods.iter().any(|m| m.mesh != 0)
    {
        return;
    }
    let Some(ps) = mods.iter().position(|m| m.stage == 1) else {
        return;
    };
    // integer colour targets: the pixel shader's float outputs there retyped (the integer output variant)
    let outs = shaders::link::output_kinds(&mods[ps].words);
    let mut kinds = [0u8; 8];
    for (l, kind) in kinds.iter_mut().enumerate().take(k.ncolor as usize) {
        let want = int_class(vk::Format::from_raw(k.colors[l]));
        if want != 0 && outs[l] == Some(0) {
            *kind = want;
        }
    }
    if kinds.iter().any(|&x| x != 0) {
        if let Some(v) = g.shaders.with_int_outputs(g.dev(), &mods[ps], &kinds) {
            k.shaders[1] = v.key;
            mods[ps] = v;
        }
    }
    let Some(prev) = [2u32, 4, 0]
        .iter()
        .find_map(|&s| mods.iter().position(|m| m.stage == s))
    else {
        return;
    };
    let inputs = shaders::link::io_locations(&mods[ps].words, false);
    if inputs.is_empty() {
        return;
    }
    let add = shaders::link::missing(
        &shaders::link::io_locations(&mods[prev].words, true),
        &inputs,
    );
    if add.is_empty() {
        return;
    }
    if let Some(v) = g.shaders.with_outputs(g.dev(), &mods[prev], &add) {
        k.shaders[mods[prev].stage as usize] = v.key;
        mods[prev] = v;
    }
}

fn modules_of(g: &Gpu, k: &GfxKey) -> Option<Vec<Arc<Module>>> {
    let mut v = Vec::new();
    for s in k.shaders {
        if s != [0; 8] {
            v.push(g.shaders.get(g.dev(), &s)?);
        }
    }
    Some(v)
}

impl Gpu {
    /// The graphics pipeline of a key, built now if no prewarm built it.
    pub fn gfx_pipeline(&self, k: &GfxKey, mods: &[Arc<Module>]) -> Option<vk::Pipeline> {
        let key = Key::Gfx(*k);
        if let Some(p) = self.pipes.map.lock().unwrap().get(&key) {
            return Some(*p);
        }
        // a key already found on the crash list: its draws are skipped without the IO linking (SPIR-V parsed, variants
        // looked up) and the list lookup again at every draw (Mario Kart World: 18 such draws a frame, ~16 ms of
        // `pipeline lookups` a race frame, MKW-RACE)
        if crashed_seen(k) {
            return None;
        }
        let at = *k;
        let (k, mods) = {
            let (mut k2, mut m2) = (*k, mods.to_vec());
            link_io(self, &mut k2, &mut m2);
            (k2, m2)
        };
        let (k, mods) = (&k, &mods[..]);
        // it crashed the driver's compiler in an earlier session: not compiled again, its draws are skipped
        if crashed(self, k) {
            crate::log::red_once("a pipeline that crashed the driver's compiler in an earlier session is not compiled again: its draws are skipped (pipeline-crashed.bin)");
            let names: Vec<String> = k
                .shaders
                .iter()
                .filter(|s| **s != [0u8; 8])
                .map(|s| s.iter().map(|b| format!("{b:02x}")).collect())
                .collect();
            crate::vklog!(
                "crash-listed pipeline skipped: shaders {}, targets {:?}, depth {}",
                names.join(" + "),
                &k.colors[..k.ncolor as usize],
                k.depth
            );
            note_crashed_seen(at);
            return None;
        }
        let t0 = std::time::Instant::now();
        cost::begin();
        note_targets(k);
        let linked = if self.d.caps.gpl {
            note_inflight(self, k, true);
            let l = link_gfx(self, k, mods);
            note_inflight(self, k, false);
            l
        } else {
            None
        };
        let r = match linked {
            Some(p) => Ok(p),
            None => build_gfx(self, k, mods),
        };
        let took = t0.elapsed();
        let ns = took.as_nanos() as u64;
        if took >= cost::SLOW {
            static N: AtomicU64 = AtomicU64::new(0);
            if N.fetch_add(1, Ordering::Relaxed) < 200 {
                let th = std::thread::current();
                crate::vklog!(
                    "a pipeline made at its draw took {:.0} ms on {} ({}): {}",
                    took.as_secs_f64() * 1e3,
                    th.name().unwrap_or("?"),
                    if linked.is_some() { "linked from its parts" } else { "made whole" },
                    cost::told()
                );
            }
        }
        super::perf::add(super::perf::C::PipeNs, ns);
        super::perf::max(super::perf::C::PipeMaxNs, ns);
        match r {
            Ok(p) => {
                super::perf::inc(super::perf::C::PipesGfx);
                self.pipes.created_sync.fetch_add(1, Ordering::Relaxed);
                {
                    let mut m = self.pipes.map.lock().unwrap();
                    // made meanwhile by another thread (the prewarm): that one stays
                    if let Some(&there) = m.get(&key) {
                        drop(m);
                        retire(self, p);
                        return Some(there);
                    }
                    m.insert(key, p);
                }
                self.pipes.note_key(key);
                if linked.is_some() {
                    self.pipes.linked.fetch_add(1, Ordering::Relaxed);
                    // shader_thread=0: the linked pipeline stays (no optimizer thread)
                    if let Some(g) = Gpu::try_get().filter(|_| nxconfig::flag("shader_thread")) {
                        queue_optimize(g, at, *k, mods.to_vec());
                    }
                }
                Some(p)
            }
            Err(e) => {
                crate::log::red(&e);
                None
            }
        }
    }
    pub fn compute_pipeline(&self, m: &Module) -> Option<vk::Pipeline> {
        let key = Key::Compute(m.key);
        if let Some(p) = self.pipes.map.lock().unwrap().get(&key) {
            return Some(*p);
        }
        let t0 = std::time::Instant::now();
        let r = build_compute(self, m);
        let ns = t0.elapsed().as_nanos() as u64;
        super::perf::add(super::perf::C::PipeNs, ns);
        super::perf::max(super::perf::C::PipeMaxNs, ns);
        match r {
            Ok(p) => {
                super::perf::inc(super::perf::C::PipesCompute);
                self.pipes.created_sync.fetch_add(1, Ordering::Relaxed);
                self.pipes.map.lock().unwrap().insert(key, p);
                self.pipes.note_key(key);
                Some(p)
            }
            Err(e) => {
                crate::log::red(&e);
                None
            }
        }
    }
}

/// `low_priority_shader_compiler`: the pipeline builder threads run below normal priority.
fn low_priority() {
    #[cfg(windows)]
    if nxconfig::flag("low_priority_shader_compiler") {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
    // Linux: a nice value of its own for the calling thread (Linux threads carry their own niceness)
    #[cfg(target_os = "linux")]
    if nxconfig::flag("low_priority_shader_compiler") {
        unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 5) };
    }
}

/// The process's private bytes (committed memory the driver's compiler shows up in).
pub fn private_bytes() -> u64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut c: PROCESS_MEMORY_COUNTERS_EX = core::mem::zeroed();
        c.cb = core::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) != 0 {
            return c.PrivateUsage as u64;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let (rss, swap) = nxrt::linux::process_memory();
        return rss + swap;
    }
    #[allow(unreachable_code)]
    0
}

/// A first run (the pipeline key file holds fewer than `NXGFX_PROFILE_PREWARM_MIN` keys, 64): the shader parts of the
/// programs the profile's tables name (`<shaders>/profile/`, written by the build: nxnative's prewarm seed
/// `pso_manifest.tsv` in first-use order, then the vertex / pixel pairs of `shader_pairs.tsv`) are made ahead on the
/// shader-part threads (`prebuild`, within its memory budget), so a level's first entry links its pipelines from
/// parts instead of compiling them at the first draw. `NXGFX_PROFILE_PREWARM=0` off. Returns the programs queued.
pub fn prewarm_profile(g: &'static Gpu, keys_known: usize) -> usize {
    if COMPILERS.stopping()
        || std::env::var("NXGFX_PROFILE_PREWARM").as_deref() == Ok("0")
        || !g.d.caps.gpl
        || !nxconfig::flag("shader_thread")
    {
        return 0;
    }
    let min = std::env::var("NXGFX_PROFILE_PREWARM_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64usize);
    if keys_known >= min {
        return 0;
    }
    let Some(dir) = g.shaders.dir().map(|d| d.join("profile")) else {
        return 0;
    };
    let key = |h: &str| -> Option<ShaderKey> {
        let h = h.split('_').next()?;
        if h.len() != 16 {
            return None;
        }
        let mut k = [0u8; 8];
        for i in 0..8 {
            k[i] = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(k)
    };
    let pairs: Vec<(ShaderKey, ShaderKey)> = std::fs::read_to_string(dir.join("shader_pairs.tsv"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split(char::from(9u8));
            Some((key(f.next()?)?, key(f.next()?)?))
        })
        .collect();
    // the seed's shaders in first-use order: their pairs first
    let mut order: Vec<ShaderKey> = Vec::new();
    for l in std::fs::read_to_string(dir.join("pso_manifest.tsv"))
        .unwrap_or_default()
        .lines()
    {
        let f: Vec<&str> = l.split(char::from(9u8)).collect();
        if let ["S", k, ..] = f[..] {
            if let Some(k) = key(k) {
                order.push(k);
            }
        }
    }
    let mut queued = std::collections::HashSet::new();
    let mut programs: Vec<Vec<ShaderKey>> = Vec::new();
    let pos: std::collections::HashMap<ShaderKey, usize> =
        order.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    let mut sorted = pairs;
    sorted.sort_by_key(|(v, p)| {
        pos.get(v)
            .copied()
            .unwrap_or(usize::MAX)
            .min(pos.get(p).copied().unwrap_or(usize::MAX))
    });
    for (v, p) in sorted {
        if queued.insert((v, p)) {
            programs.push(vec![v, p]);
        }
    }
    let n = programs.len();
    if n == 0 {
        return 0;
    }
    crate::vklog!("profile prewarm: a first run ({keys_known} pipeline keys known): the shader parts of {n} programs from {} made ahead ({} seeded shaders first)", dir.display(), order.len());
    for p in programs {
        prebuild(g, p);
    }
    n
}

#[derive(Debug, Default, Clone)]
pub struct PrewarmReport {
    pub keys: usize,
    pub built: usize,
    pub skipped: usize,
    pub private_growth: u64,
    pub stopped_by_budget: bool,
    pub secs: f64,
}

fn pipeline_shader_keys(key: &Key) -> Vec<ShaderKey> {
    match key {
        Key::Gfx(k) => k.shaders.iter().copied().filter(|s| *s != [0; 8]).collect(),
        Key::Compute(s) => vec![*s],
    }
}

/// The process's private memory less the guest's own committed memory (its heap and physical memory maps). Prewarm
/// runs while the game boots, and a boot commits gigabytes of guest memory in the same seconds (Super Smash Bros.
/// Ultimate: +2,039 MB in 3 s stopped the prewarm at 258 of 1,587 pipelines, leaving the rest to compile on the replay
/// thread mid-match, 50-880 ms frames); that growth is not the pipelines'.
///
/// Windows only: there a guest commit is a private `VirtualAlloc` commit, counted once in `private_bytes`. On Linux a
/// commit is only an `mprotect` (pages resident once touched) while `private_bytes` is resident + swap, so subtracting
/// the committed size would hide real growth and could leave the budget never tripping; Linux keeps the plain figure.
#[cfg(windows)]
fn engine_private_bytes() -> u64 {
    let guest = nxrt::kernel::try_get().map_or(0, |k| {
        let (heap, alias) = k.space.committed();
        heap + alias
    });
    private_bytes().saturating_sub(guest)
}
#[cfg(not(windows))]
fn engine_private_bytes() -> u64 {
    private_bytes()
}

/// The key file's keys once each, at their last place in it, so the queue (taken from its end) builds the latest
/// runs' keys first: the file only grows, and a budget stop used to leave an arbitrary half unbuilt (the keys were
/// built in the order of their `Debug` text; Super Smash Bros. Ultimate: 874 of 1,712, the match's among the rest).
fn newest_last(keys: Vec<Key>) -> Vec<Key> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Key> = keys.into_iter().rev().filter(|k| seen.insert(*k)).collect();
    out.reverse();
    out
}

/// The prewarm's private-memory budget, scaled to the machine: a sixteenth of its memory, 2 to 8 GB. A prewarmed
/// pipeline costs about 1 MB of private memory (Super Smash Bros. Ultimate: 1,804 for +1,879 MB); the fixed 2 GB
/// stopped that title's prewarm halfway on a 128 GB machine.
fn prewarm_budget(total_phys: u64) -> u64 {
    (total_phys / 16).clamp(2 << 30, 8 << 30)
}

/// The pipelines built ahead at most. An iPad has no private-memory figure here (`private_bytes`) and the key file
/// grows with every area the game has shown, so its count is bounded: the latest runs' 1,024.
fn prewarm_cap() -> usize {
    std::env::var("NXGFX_PREWARM_MAX")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(if cfg!(target_os = "ios") { 1024 } else { 50_000 })
}

/// Builds the pipelines of the key file on `threads` background threads until done or over the memory budget, and
/// returns when they have finished.
pub fn prewarm(g: &'static Gpu, threads: usize) -> PrewarmReport {
    if COMPILERS.stopping() {
        return PrewarmReport::default();
    }
    let t0 = std::time::Instant::now();
    let Some(dir) = g.pipes.dir.lock().unwrap().clone() else {
        return PrewarmReport::default();
    };
    let data = std::fs::read(dir.join("pipeline-keys.bin")).unwrap_or_default();
    let mut keys = newest_last(read_key_file(&data));
    let known = keys.len();
    keys.retain(|k| key_buildable(k, g.d.caps.vin, g.d.caps.blend_dyn));
    if keys.len() != known {
        crate::vklog!(
            "prewarm: {} of {known} keys carry no vertex layout or blend state this driver needs: made at their draws",
            known - keys.len()
        );
    }
    let budget = std::env::var("NXGFX_PREWARM_BUDGET_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or_else(|| prewarm_budget(super::total_phys()), |mb| mb << 20);
    let cap = prewarm_cap();
    let base = engine_private_bytes();
    let queue = Arc::new(Mutex::new(keys.clone()));
    let built = Arc::new(AtomicU64::new(0));
    let skipped = Arc::new(AtomicU64::new(0));
    let over = Arc::new(AtomicBool::new(false));
    let mut hs = Vec::new();
    for _ in 0..threads.max(1) {
        let (queue, built, skipped, over) =
            (queue.clone(), built.clone(), skipped.clone(), over.clone());
        hs.push(std::thread::spawn(move || loop {
            low_priority();
            if COMPILERS.stopping() || over.load(Ordering::Relaxed) {
                return;
            }
            let Some(k) = queue.lock().unwrap().pop() else {
                return;
            };
            if built.load(Ordering::Relaxed) as usize >= cap
                || engine_private_bytes().saturating_sub(base) > budget
            {
                over.store(true, Ordering::Relaxed);
                return;
            }
            if g.pipes.map.lock().unwrap().contains_key(&k) {
                continue;
            }
            // Persisted pipeline keys name the draw-time variants (vertex input classes, blend / alpha test, storage
            // emulation): those are made again from their recorded recipes (`shader::Library::remake`); a key whose
            // shaders are neither in the library nor remade is skipped.
            if pipeline_shader_keys(&k)
                .iter()
                .any(|s| !g.shaders.has(s) && g.shaders.remake(g.dev(), s).is_none())
            {
                skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let p = match k {
                Key::Gfx(gk) if crashed(g, &gk) => None,
                Key::Gfx(gk) => modules_of(g, &gk).and_then(|mut m| {
                    let mut k2 = gk;
                    link_io(g, &mut k2, &mut m);
                    // The effective variant (and its old blacklist alias) is only known after link_io.
                    if crashed(g, &k2) {
                        return None;
                    }
                    build_gfx(g, &k2, &m).ok()
                }),
                Key::Compute(s) => g
                    .shaders
                    .get(g.dev(), &s)
                    .and_then(|m| build_compute(g, &m).ok()),
            };
            match p {
                Some(p) => {
                    g.pipes.map.lock().unwrap().insert(k, p);
                    g.pipes.known.lock().unwrap().insert(k);
                    built.fetch_add(1, Ordering::Relaxed);
                    g.pipes.prewarmed.fetch_add(1, Ordering::Relaxed);
                }
                None => {
                    skipped.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
    }
    for h in hs {
        let _ = h.join();
    }
    let r = PrewarmReport {
        keys: known,
        built: built.load(Ordering::Relaxed) as usize,
        skipped: skipped.load(Ordering::Relaxed) as usize,
        private_growth: engine_private_bytes().saturating_sub(base),
        stopped_by_budget: over.load(Ordering::Relaxed),
        secs: t0.elapsed().as_secs_f64(),
    };
    crate::vklog!(
        "prewarm: {} of {} pipelines in {:.2} s ({} without their shaders), private memory +{} MB{}",
        r.built,
        r.keys,
        r.secs,
        r.skipped,
        r.private_growth >> 20,
        if r.stopped_by_budget { ", stopped at the budget" } else { "" }
    );
    r
}

#[cfg(test)]
mod pipeline_identity_tests {
    use super::super::shader::{legacy_shader_key, note_variant_key, variant_key};
    use super::*;

    #[test]
    fn prewarm_extracts_only_pipeline_shader_members() {
        let a = [1; 8];
        let b = [2; 8];
        let mut gfx = GfxKey::default();
        gfx.shaders[0] = a;
        gfx.shaders[1] = b;
        assert_eq!(pipeline_shader_keys(&Key::Gfx(gfx)), vec![a, b]);
        assert_eq!(pipeline_shader_keys(&Key::Compute(b)), vec![b]);
    }

    /// The prewarm's queue (taken from its end) holds each key once, at its last place in the file: the latest runs'
    /// keys are built first, and a key a later run wrote again counts as that run's.
    #[test]
    fn prewarm_builds_the_latest_keys_first() {
        let k = |n: u8| Key::Compute([n; 8]);
        let file = vec![k(1), k(2), k(3), k(1), k(4)];
        let mut q = newest_last(file);
        assert_eq!(q, vec![k(2), k(3), k(1), k(4)]);
        assert_eq!(q.pop(), Some(k(4)), "the newest key goes first");
        assert_eq!(newest_last(vec![]), vec![]);
    }

    /// A key without the static state's hashes is built ahead only by a driver with that state dynamic (an A14 iPad
    /// built 267 of them into 267 Metal compile failures over 16 s).
    #[test]
    fn a_key_without_its_static_state_is_built_ahead_only_where_that_state_is_dynamic() {
        let plain = Key::Gfx(GfxKey::default());
        assert!(key_buildable(&plain, true, true));
        assert!(!key_buildable(&plain, false, true));
        assert!(!key_buildable(&plain, true, false));
        assert!(!key_buildable(&plain, false, false));
        // hashes whose records were never read: still not buildable
        let lost = Key::Gfx(GfxKey { vin: 0x1234_5678, blend: 0x8765_4321, ..Default::default() });
        assert!(!key_buildable(&lost, false, false));
        assert!(key_buildable(&Key::Compute([1; 8]), false, false));
    }

    /// The key file as a driver with a static vertex input and blend writes it (MoltenVK): the next run reads the
    /// keys with their hashes and clip range, finds the layout and the blend state under them and can build them.
    #[test]
    fn static_state_keys_and_their_records_come_back_from_the_key_file() {
        let (vin_hash, blend_hash) = (0x51a7_0000_0000_0001u64, 0xb1e4_d000_0000_0002u64);
        let vin = StaticVin {
            binds: vec![vk::VertexInputBindingDescription { binding: 2, stride: 24, input_rate: vk::VertexInputRate::INSTANCE }],
            attrs: vec![vk::VertexInputAttributeDescription { location: 3, binding: 2, format: vk::Format::R32G32_SFLOAT, offset: 8 }],
            divisors: vec![vk::VertexInputBindingDivisorDescriptionEXT { binding: 2, divisor: 4 }],
        };
        let blend = StaticBlend {
            atts: vec![vk::PipelineColorBlendAttachmentState {
                blend_enable: 1,
                src_color_blend_factor: vk::BlendFactor::SRC_ALPHA,
                dst_color_blend_factor: vk::BlendFactor::ONE_MINUS_SRC_ALPHA,
                color_blend_op: vk::BlendOp::MAX,
                src_alpha_blend_factor: vk::BlendFactor::ONE,
                dst_alpha_blend_factor: vk::BlendFactor::ZERO,
                alpha_blend_op: vk::BlendOp::SUBTRACT,
                color_write_mask: vk::ColorComponentFlags::R | vk::ColorComponentFlags::A,
            }],
        };
        let mut k = GfxKey { vin: vin_hash, blend: blend_hash, clip: CLIP_MINUS_ONE, ncolor: 1, samples: 1, ..Default::default() };
        k.shaders[0] = [9; 8];
        k.colors[0] = 37;
        let mut file = vin_record(vin_hash, &vin);
        file.extend(blend_record(blend_hash, &blend));
        file.extend(Key::Gfx(k).file_bytes());
        file.extend(Key::Compute([4; 8]).file_bytes());
        // a record torn off by a kill ends the reading, keeping what came before
        file.extend(&Key::Gfx(k).file_bytes()[..40]);

        assert_eq!(read_key_file(&file), vec![Key::Gfx(k), Key::Compute([4; 8])]);
        let got = vin_of(vin_hash).unwrap();
        assert_eq!((got.binds[0].binding, got.binds[0].stride, got.binds[0].input_rate), (2, 24, vk::VertexInputRate::INSTANCE));
        assert_eq!((got.attrs[0].location, got.attrs[0].format, got.attrs[0].offset), (3, vk::Format::R32G32_SFLOAT, 8));
        assert_eq!(got.divisors[0].divisor, 4);
        let got = blend_of(blend_hash).unwrap();
        assert_eq!(format!("{:?}", got.atts[0]), format!("{:?}", blend.atts[0]));
        assert!(key_buildable(&Key::Gfx(k), false, false));
    }

    /// Without a static state (Windows, Linux) the key file's bytes and the crash list's are as before.
    #[test]
    fn a_dynamic_state_key_is_written_as_before() {
        let mut k = GfxKey { samples: 1, ..Default::default() };
        k.shaders[1] = [3; 8];
        assert_eq!(Key::Gfx(k).file_bytes(), Key::Gfx(k).to_bytes());
        assert_eq!(Key::Gfx(k).to_bytes()[0], 0);
        let with = GfxKey { clip: CLIP_ZERO, ..k };
        assert_eq!(Key::Gfx(with).to_bytes(), Key::Gfx(k).to_bytes(), "the crash list keeps its form");
    }

    #[test]
    fn prewarm_budget_scales_with_the_machine() {
        const G: u64 = 1 << 30;
        assert_eq!(prewarm_budget(0), 2 * G, "unknown memory: the old 2 GB");
        assert_eq!(prewarm_budget(16 * G), 2 * G);
        assert_eq!(prewarm_budget(64 * G), 4 * G);
        assert_eq!(prewarm_budget(128 * G), 8 * G);
        assert_eq!(prewarm_budget(512 * G), 8 * G);
        assert_eq!(parts_cap_for(0), 6 * G, "unknown memory: the old 6 GB");
        assert_eq!(parts_cap_for(32 * G), 6 * G);
        assert_eq!(parts_cap_for(128 * G), 16 * G);
    }

    /// The parts' budget counts the process's private memory other than the game's own and the GPU allocator's
    /// blocks, from the first part on. Mario Kart World at a Battle arena's load (`base-battle` at 122 s: 19,285 MB
    /// private, 4,988 MB the game's heap and physical maps, 8,192 MB the allocator's blocks; `fix-battle3`: 3,291 MB
    /// private at the first part, 243 MB of it the game's) is inside the budget of a 128 GB and of a 32 GB machine,
    /// where the whole process's size was past both; a process whose other memory really grows past it is not.
    #[test]
    fn parts_budget_leaves_out_the_games_own_memory_and_the_allocators_blocks() {
        const M: u64 = 1 << 20;
        let cap = parts_cap_for(128 << 30);
        let (private, known) = (19_285 * M, (4_988 + 8_192) * M);
        assert!(private > cap, "the old rule: the whole process against the cap");
        let base = (3_291 - 243) * M;
        assert!(!parts_past_cap(private, known, base, cap));
        assert!(private > parts_cap_for(32 << 30));
        assert!(!parts_past_cap(private, known, base, parts_cap_for(32 << 30)));
        // the rest grown by more than the budget
        assert!(parts_past_cap(private + 17_000 * M, known, base, cap));
        // the game's own growth alone never spends it
        assert!(!parts_past_cap(private + 30_000 * M, known + 30_000 * M, base, cap));
        // no guest and no blocks yet (tools): the whole process's growth
        assert!(parts_past_cap(20_000 * M, 0, 1_000 * M, cap));
        assert!(!parts_past_cap(500 * M, 0, 1_000 * M, cap));
    }

    #[test]
    fn whole_and_gpl_keys_distinguish_old_collisions_but_honor_old_blacklists() {
        let base = [0x37; 8];
        for (what, stage, a, b) in [
            (
                2,
                1,
                vec![0, 0, 0, 0, 0, 0, 2, 1],
                vec![0, 1, 0, 0, 0, 2, 0, 0],
            ),
            (4, 0, vec![0, 1, 12, 2], vec![12, 2, 16, 1]),
        ] {
            let mut ka = GfxKey {
                samples: 1,
                ncolor: 8,
                ..Default::default()
            };
            let mut kb = ka;
            ka.shaders[stage] = variant_key(&base, what, &a, &[1, 2, 3]);
            kb.shaders[stage] = variant_key(&base, what, &b, &[1, 2, 3]);
            note_variant_key(ka.shaders[stage], &base, what, &a);
            note_variant_key(kb.shaders[stage], &base, what, &b);

            let whole = HashMap::from([(Key::Gfx(ka), 1), (Key::Gfx(kb), 2)]);
            let parts = HashMap::from([
                (shader_part_key(&ka, [0; 2], stage == 1), 1),
                (shader_part_key(&kb, [0; 2], stage == 1), 2),
            ]);
            assert_eq!(whole.len(), 2);
            assert_eq!(parts.len(), 2);
            assert_ne!(Key::Gfx(ka).to_bytes(), Key::Gfx(kb).to_bytes());
            assert_eq!(
                Key::from_bytes(&Key::Gfx(ka).to_bytes()).unwrap().0,
                Key::Gfx(ka)
            );

            let mut old = ka;
            old.shaders[stage] = legacy_shader_key(&ka.shaders[stage]);
            assert_eq!(old.shaders[stage], legacy_shader_key(&kb.shaders[stage]));
            let blocked = std::collections::HashSet::from([old]);
            assert!(crash_matches(&blocked, &ka));
            assert!(
                crash_matches(&blocked, &kb),
                "old ambiguous crash entries remain conservative"
            );
            let blocked = std::collections::HashSet::from([part_mark(&old, stage == 1)]);
            assert!(crash_matches(&blocked, &part_mark(&ka, stage == 1)));
            assert!(crash_matches(&blocked, &part_mark(&kb, stage == 1)));
            let new_blocked = std::collections::HashSet::from([ka]);
            assert!(crash_matches(&new_blocked, &ka));
            assert!(!crash_matches(&new_blocked, &kb));
        }
    }
}

#[cfg(test)]
mod crashed_seen_tests {
    use super::*;

    /// A draw key once matched on the crash list is skipped at once afterwards; other keys are not.
    #[test]
    fn a_crashed_key_is_remembered_and_only_it() {
        let mut a = GfxKey::default();
        a.shaders[0] = [0xc4; 8];
        let mut b = a;
        b.ncolor = 1;
        assert!(!crashed_seen(&a));
        note_crashed_seen(a);
        assert!(crashed_seen(&a));
        assert!(!crashed_seen(&b), "another key still goes through linking and the list");
    }
}

#[cfg(test)]
mod static_clip_tests {
    use super::*;

    /// The depth clip range is in the key (and the pipeline's viewport state) only where the driver cannot set it
    /// per draw, and then it is the device's depth mode: NVN's default clips z in [-w, w] (`negativeOneToOne`),
    /// NEAR_IS_ZERO in [0, w]. With the dynamic state nothing is chained and the key is as it was.
    #[test]
    fn the_clip_range_is_static_only_without_the_dynamic_state() {
        assert_eq!(static_clip(true, false), 0);
        assert_eq!(static_clip(true, true), 0);
        assert_eq!(static_clip(false, false), CLIP_MINUS_ONE);
        assert_eq!(static_clip(false, true), CLIP_ZERO);
        let key = |clip| GfxKey { clip, samples: 1, ..Default::default() };
        assert!(clip_control(&key(0)).is_none(), "dynamic: nothing in the viewport state");
        assert_eq!(clip_control(&key(CLIP_MINUS_ONE)).map(|c| c.negative_one_to_one), Some(vk::TRUE));
        assert_eq!(clip_control(&key(CLIP_ZERO)).map(|c| c.negative_one_to_one), Some(vk::FALSE));
    }

    /// The two ranges are two pipelines: the key differs, and so does the pre-rasterization part's key (the part
    /// that holds the viewport state); the dynamic key's part bytes are unchanged, and the key file's bytes do not
    /// carry the range (as `vin` and `blend`).
    #[test]
    fn the_clip_range_tells_pipelines_apart() {
        let key = |clip| {
            let mut k = GfxKey { clip, samples: 1, ncolor: 1, ..Default::default() };
            k.shaders[0] = [7; 8];
            k
        };
        assert_ne!(key(CLIP_MINUS_ONE), key(CLIP_ZERO));
        assert_ne!(key(0), key(CLIP_MINUS_ONE));
        let part = |clip| shader_part_key(&key(clip), [0, 0], false);
        assert_ne!(part(CLIP_MINUS_ONE), part(CLIP_ZERO));
        assert_eq!(part(0).len() + 1, part(CLIP_ZERO).len(), "dynamic: the part key's bytes as before");
        assert_eq!(shader_part_key(&key(CLIP_ZERO), [0, 0], true), shader_part_key(&key(0), [0, 0], true), "the fragment part has no viewport state");
        assert_eq!(Key::Gfx(key(CLIP_MINUS_ONE)).to_bytes(), Key::Gfx(key(0)).to_bytes(), "not persisted");
    }
}

#[cfg(test)]
mod compile_journal_tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!(
                    "compile-journal-test-{}-{stamp}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn marker(&self) -> PathBuf {
            self.0.join("pipeline-compiling.bin")
        }
        fn blacklist(&self) -> PathBuf {
            self.0.join("pipeline-crashed.bin")
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn key(n: u8) -> GfxKey {
        let mut k = GfxKey {
            samples: 1,
            ..Default::default()
        };
        k.shaders[0] = [n; 8];
        k
    }

    #[test]
    fn abrupt_exit_still_promotes_whole_and_part_markers() {
        let tmp = Scratch::new();
        let old = Key::Gfx(key(1)).to_bytes();
        std::fs::write(tmp.blacklist(), &old).unwrap();
        let part = part_mark(&key(2), false);
        {
            let journal = CompileJournal::new();
            journal.note(&tmp.marker(), &key(2), true);
            journal.note(&tmp.marker(), &part, true);
            // No shutdown: dropping this CPU fixture simulates the journal left by an abrupt process death; the
            // unhandled-exception filter's mark says the death was a crash.
            journal.dying();
        }
        assert!(crash_mark(&tmp.marker()).exists());
        let set = load_crashed(&tmp.marker(), &tmp.blacklist());
        assert_eq!(set, std::collections::HashSet::from([key(1), key(2), part]));
        assert!(std::fs::read(tmp.blacklist()).unwrap().starts_with(&old));
        assert!(!tmp.marker().exists());
        assert!(!crash_mark(&tmp.marker()).exists());
    }

    /// OOT-FIX: a session killed by PID or aborted at the memory cap with compiles in flight lists nothing (Windows,
    /// where the crash filter writes the mark); the list as it was stays.
    #[cfg(windows)]
    #[test]
    fn an_end_without_a_crash_lists_nothing() {
        let tmp = Scratch::new();
        let old = Key::Gfx(key(1)).to_bytes();
        std::fs::write(tmp.blacklist(), &old).unwrap();
        {
            let journal = CompileJournal::new();
            journal.note(&tmp.marker(), &key(2), true);
            // killed here: no dying(), no shutdown
        }
        assert!(tmp.marker().exists());
        let set = load_crashed(&tmp.marker(), &tmp.blacklist());
        assert_eq!(set, std::collections::HashSet::from([key(1)]));
        assert_eq!(std::fs::read(tmp.blacklist()).unwrap(), old);
        assert!(!tmp.marker().exists());
    }

    /// The crash mark is written only with compiles in flight.
    #[test]
    fn dying_with_nothing_compiling_leaves_no_mark() {
        let tmp = Scratch::new();
        let journal = CompileJournal::new();
        journal.note(&tmp.marker(), &key(2), true);
        journal.note(&tmp.marker(), &key(2), false);
        journal.dying();
        assert!(!crash_mark(&tmp.marker()).exists());
    }

    #[test]
    fn clean_exit_removes_only_current_work_and_late_workers_cannot_recreate_it() {
        let tmp = Scratch::new();
        let old = Key::Gfx(key(1)).to_bytes();
        std::fs::write(tmp.blacklist(), &old).unwrap();
        let journal = CompileJournal::new();
        journal.note(&tmp.marker(), &key(2), true);
        journal.note(&tmp.marker(), &part_mark(&key(2), false), true);
        journal.shutdown().unwrap();
        assert!(journal.stopping());
        assert!(!tmp.marker().exists());
        journal.note(&tmp.marker(), &key(2), false);
        journal.note(&tmp.marker(), &key(3), true);
        journal.shutdown().unwrap(); // idempotent
        assert!(!tmp.marker().exists());
        assert_eq!(std::fs::read(tmp.blacklist()).unwrap(), old);
        assert_eq!(
            load_crashed(&tmp.marker(), &tmp.blacklist()),
            std::collections::HashSet::from([key(1)])
        );
        assert_eq!(std::fs::read(tmp.blacklist()).unwrap(), old);
    }

    #[test]
    fn clean_exit_before_any_compile_preserves_unconsumed_previous_crash() {
        let tmp = Scratch::new();
        std::fs::write(tmp.marker(), Key::Gfx(key(4)).to_bytes()).unwrap();
        std::fs::write(crash_mark(&tmp.marker()), b"crash").unwrap();
        let journal = CompileJournal::new();
        journal.shutdown().unwrap();
        journal.note(&tmp.marker(), &key(5), true);
        assert_eq!(
            read_keys(&std::fs::read(tmp.marker()).unwrap()),
            vec![Key::Gfx(key(4))]
        );
        assert_eq!(
            load_crashed(&tmp.marker(), &tmp.blacklist()),
            std::collections::HashSet::from([key(4)])
        );
    }

    #[test]
    fn overlapping_compiles_keep_marker_until_the_last_completion() {
        let tmp = Scratch::new();
        let journal = CompileJournal::new();
        journal.note(&tmp.marker(), &key(6), true);
        journal.note(&tmp.marker(), &key(6), true);
        journal.note(&tmp.marker(), &key(6), false);
        assert_eq!(
            read_keys(&std::fs::read(tmp.marker()).unwrap()),
            vec![Key::Gfx(key(6))]
        );
        journal.note(&tmp.marker(), &key(6), false);
        assert!(!tmp.marker().exists());
    }

    #[test]
    fn racing_marker_start_and_shutdown_is_safe_in_either_lock_order() {
        let tmp = Scratch::new();
        for _ in 0..32 {
            let journal = Arc::new(CompileJournal::new());
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let (worker, ready, path) = (journal.clone(), barrier.clone(), tmp.marker());
            let thread = std::thread::spawn(move || {
                ready.wait();
                worker.note(&path, &key(7), true);
            });
            barrier.wait();
            journal.shutdown().unwrap();
            thread.join().unwrap();
            assert!(!tmp.marker().exists());
            journal.note(&tmp.marker(), &key(7), false);
            journal.note(&tmp.marker(), &key(8), true);
            assert!(!tmp.marker().exists());
        }
    }
}
