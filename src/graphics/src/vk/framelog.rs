//! The verbose frame log (`NXGFX_FRAME_LOG=<s>[,<s>...]`, diagnosis, every host): at each moment one frame is written
//! to the log as a table of its render passes in order, as they are handed to the driver: the attachments (texture
//! serial, format, size, samples) with each one's load and store action, the render area, the draws (and how many of
//! them test or write depth), the work recorded before the pass (copies, clears, dispatches), what ended it, its GPU
//! milliseconds by the pass dump's timestamps, and whether the same targets are used earlier or later in the frame
//! (a pass that is interrupted and resumed reads as such). Then a summary: passes and milliseconds per distinct set
//! of targets, full-size against small passes, the megapixels loaded and stored, attachments that ride along unused.
//! It is the pass dump (`NXGFX_DUMP_AT_S`) with no pictures unless `NXGFX_DUMP_PNG` asks for them; the dump's own
//! per-draw lines are in the log too. On Apple hosts the switch also turns on MoltenVK's performance statistics.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

/// One attachment of a pass as the driver is given it.
#[derive(Clone, Debug, PartialEq)]
pub struct Att {
    /// `c<i>`, `depth`, `stencil` or `depth+stencil`
    pub slot: String,
    pub serial: u64,
    pub format: String,
    pub w: u32,
    pub h: u32,
    pub samples: u32,
    /// `load`, `clear` or `dontcare`
    pub load: &'static str,
    /// `store` or `dontcare`
    pub store: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Pass {
    pub frame: u64,
    pub pass: u64,
    pub sub: u64,
    pub area: (u32, u32),
    pub layers: u32,
    pub atts: Vec<Att>,
    /// a pass made only for clears kept until a pass began
    pub clears_only: bool,
    /// clears drawn after the pass began (they did not cover it)
    pub drawn_clears: u32,
    pub draws: u32,
    /// draws that test or write depth, or test stencil
    pub depth_draws: u32,
    /// vertices (or indices) times instances over the pass's direct draws, the largest instance count, and the
    /// indirect draws (whose counts the GPU reads)
    pub verts: u64,
    pub instances: u64,
    pub indirect: u32,
    /// the work recorded since the pass before this one ended
    pub ops: Vec<&'static str>,
    /// every record replayed since the pass before this one began to end, up to this pass's first draw, by opcode
    /// (`nvn::obj::op`): what the game asked for between two passes, also where it draws nothing
    pub recs: Vec<u32>,
    /// textures the pass's draws sample
    pub sampled: Vec<u64>,
    pub ended: String,
    pub ms: Option<f64>,
}

thread_local! {
    static CUR: RefCell<Option<Pass>> = const { RefCell::new(None) };
    static OPS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static RECS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// A record is replayed on this thread (a logged frame's).
pub fn record(opc: u32) {
    RECS.with(|r| r.borrow_mut().push(opc));
}

/// `8 14x3 21x2`: the opcodes in order of first appearance, with how often each came.
fn histogram(recs: &[u32]) -> String {
    let mut v: Vec<(u32, u32)> = vec![];
    for &o in recs {
        match v.iter_mut().find(|x| x.0 == o) {
            Some(x) => x.1 += 1,
            None => v.push((o, 1)),
        }
    }
    let parts: Vec<String> = v
        .iter()
        .map(|(o, n)| {
            if *n > 1 {
                format!("{o}x{n}")
            } else {
                o.to_string()
            }
        })
        .collect();
    parts.join(" ")
}
static DONE: Mutex<Vec<Pass>> = Mutex::new(Vec::new());
/// lines about the frame's submissions (GPU time, the time after the last pass)
static SUBS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// the logged frame whose passes are all recorded (0: none)
static CLOSED: AtomicU64 = AtomicU64::new(0);

/// The moments asked for (seconds since the start), empty when the switch is not set.
pub fn times() -> Vec<f64> {
    std::env::var("NXGFX_FRAME_LOG")
        .map(|v| {
            v.split(',')
                .filter_map(|x| x.trim().parse::<f64>().ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !times().is_empty())
}

/// Before the Vulkan instance is made: MoltenVK's own performance statistics into the log with the same switch
/// (its activity times every 600 frames), unless the environment already says.
pub fn before_instance() {
    if !cfg!(any(target_os = "macos", target_os = "ios")) || !enabled() {
        return;
    }
    for (k, v) in [
        ("MVK_CONFIG_PERFORMANCE_TRACKING", "1"),
        ("MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE", "0"),
        ("MVK_CONFIG_PERFORMANCE_LOGGING_FRAME_COUNT", "600"),
    ] {
        if std::env::var_os(k).is_none() {
            std::env::set_var(k, v);
        }
    }
}

/// A pass of a logged frame begins on this thread.
pub fn begin(mut p: Pass) {
    p.ops = OPS.with(|o| std::mem::take(&mut *o.borrow_mut()));
    p.recs = RECS.with(|o| std::mem::take(&mut *o.borrow_mut()));
    CUR.with(|c| *c.borrow_mut() = Some(p));
}

/// Work other than a draw was recorded (a copy, a clear, a dispatch).
pub fn op(name: &'static str) {
    OPS.with(|o| o.borrow_mut().push(name));
}

pub fn draw(uses_depth: bool) {
    CUR.with(|c| {
        if let Some(p) = c.borrow_mut().as_mut() {
            p.draws += 1;
            p.depth_draws += uses_depth as u32;
        }
    });
}

/// A draw's size: `count` vertices or indices, `inst` instances; `indirect`: the GPU reads them from a buffer.
pub fn verts(count: u64, inst: u64, indirect: bool) {
    CUR.with(|c| {
        if let Some(p) = c.borrow_mut().as_mut() {
            if indirect {
                p.indirect += 1;
            } else {
                p.verts += count * inst.max(1);
                p.instances = p.instances.max(inst);
            }
        }
    });
}

pub fn sampled(serial: u64) {
    CUR.with(|c| {
        if let Some(p) = c.borrow_mut().as_mut() {
            if !p.sampled.contains(&serial) {
                p.sampled.push(serial);
            }
        }
    });
}

/// The open pass ended as pass `pass` of its frame.
pub fn end(pass: u64, ended: String) {
    if let Some(mut p) = CUR.with(|c| c.borrow_mut().take()) {
        p.pass = pass;
        p.ended = ended;
        DONE.lock().unwrap().push(p);
    }
}

/// The GPU's clock for one pass (from the stamp before it to its own).
pub fn gpu(frame: u64, pass: u64, ms: f64) {
    if let Some(p) = DONE
        .lock()
        .unwrap()
        .iter_mut()
        .find(|p| p.frame == frame && p.pass == pass)
    {
        p.ms = Some(ms);
    }
}

/// A line about one of the logged frame's submissions.
pub fn submission(line: String) {
    if !DONE.lock().unwrap().is_empty() {
        SUBS.lock().unwrap().push(line);
    }
}

/// Every pass of `frame` has been recorded (the frame after it began).
pub fn close(frame: u64) {
    CLOSED.store(frame, Relaxed);
}

/// Writes the closed frame's table once none of its stamps is outstanding.
pub fn report(outstanding: impl Fn(u64) -> bool) {
    let f = CLOSED.load(Relaxed);
    if f == 0 || outstanding(f) {
        return;
    }
    let mut passes: Vec<Pass> = {
        let mut d = DONE.lock().unwrap();
        let (mine, rest) = std::mem::take(&mut *d)
            .into_iter()
            .partition(|p| p.frame <= f);
        *d = rest;
        mine
    };
    CLOSED.store(0, Relaxed);
    let subs = std::mem::take(&mut *SUBS.lock().unwrap());
    if passes.is_empty() {
        return;
    }
    passes.sort_by_key(|p| p.pass);
    for l in table(&passes) {
        crate::vklog!("frame log {f}: {l}");
    }
    for l in subs {
        crate::vklog!("frame log {f}: {l}");
    }
}

fn key(p: &Pass) -> String {
    let v: Vec<String> = p
        .atts
        .iter()
        .map(|a| format!("{}=ser{}", a.slot, a.serial))
        .collect();
    v.join(" ")
}

fn px(a: &Att) -> f64 {
    a.w as f64 * a.h as f64 * a.samples.max(1) as f64 / 1e6
}

/// The table and the summary, one line each.
pub fn table(passes: &[Pass]) -> Vec<String> {
    let mut out = vec![];
    let largest = passes
        .iter()
        .map(|p| p.area.0 as u64 * p.area.1 as u64)
        .max()
        .unwrap_or(0);
    let full = |p: &Pass| (p.area.0 as u64 * p.area.1 as u64) * 2 >= largest;
    // attachments nothing reads later in the frame, and depth that no draw of the pass uses
    let mut unread = vec![];
    let mut idle_depth = vec![];
    let (mut loaded, mut stored) = (0.0, 0.0);
    for (i, p) in passes.iter().enumerate() {
        let k = key(p);
        let before = passes[..i]
            .iter()
            .rev()
            .find(|q| key(q) == k)
            .map(|q| q.pass);
        let after = passes[i + 1..].iter().find(|q| key(q) == k).map(|q| q.pass);
        let again = match (before, after) {
            (Some(b), Some(a)) => format!("resumes pass {b}, resumed by pass {a}"),
            (Some(b), None) => format!("resumes pass {b}"),
            (None, Some(a)) => format!("resumed by pass {a}"),
            (None, None) => "targets used once".into(),
        };
        let mut atts = vec![];
        for a in &p.atts {
            if a.load == "load" {
                loaded += px(a);
            }
            if a.store == "store" {
                stored += px(a);
            }
            let next = passes[i + 1..].iter().find_map(|q| {
                if q.atts.iter().any(|b| b.serial == a.serial) {
                    Some(format!("attached in {}", q.pass))
                } else if q.sampled.contains(&a.serial) {
                    Some(format!("sampled in {}", q.pass))
                } else {
                    None
                }
            });
            if next.is_none() && a.store == "store" {
                unread.push(format!("{}:{} ser{}", p.pass, a.slot, a.serial));
            }
            if a.slot != "stencil"
                && !a.slot.starts_with('c')
                && p.depth_draws == 0
                && !p.clears_only
            {
                idle_depth.push((p.pass, px(a), p.ms.unwrap_or(0.0)));
            }
            atts.push(format!(
                "{} ser{} {} {}x{} x{} {}/{} next: {}",
                a.slot,
                a.serial,
                a.format,
                a.w,
                a.h,
                a.samples,
                a.load,
                a.store,
                next.unwrap_or_else(|| "none this frame".into())
            ));
        }
        out.push(format!(
            "pass {} sub {}: area {}x{}{} | {} draws ({} use depth, {} vertices, at most {} instances, {} indirect){}{} | GPU {} ms | before it: {} (records {}) | ended by {} | {} | {}",
            p.pass,
            p.sub,
            p.area.0,
            p.area.1,
            if p.layers > 1 { format!(" x{} layers", p.layers) } else { String::new() },
            p.draws,
            p.depth_draws,
            p.verts,
            p.instances,
            p.indirect,
            if p.clears_only { ", clears only" } else { "" },
            if p.drawn_clears > 0 { format!(", {} clears drawn", p.drawn_clears) } else { String::new() },
            p.ms.map(|m| format!("{m:.2}")).unwrap_or_else(|| "?".into()),
            if p.ops.is_empty() { "nothing".into() } else { p.ops.join(", ") },
            histogram(&p.recs),
            p.ended,
            again,
            atts.join("; ")
        ));
    }
    // per distinct set of targets, by milliseconds
    let mut sets: Vec<(String, Vec<&Pass>)> = vec![];
    for p in passes {
        let k = key(p);
        match sets.iter_mut().find(|s| s.0 == k) {
            Some(s) => s.1.push(p),
            None => sets.push((k, vec![p])),
        }
    }
    let ms = |v: &[&Pass]| v.iter().filter_map(|p| p.ms).sum::<f64>();
    sets.sort_by(|a, b| ms(&b.1).total_cmp(&ms(&a.1)));
    let all: Vec<&Pass> = passes.iter().collect();
    out.push(format!(
        "summary: {} passes, {} distinct target sets, GPU {:.2} ms in passes, {} draws; {:.1} megapixels loaded and {:.1} stored",
        passes.len(),
        sets.len(),
        ms(&all),
        passes.iter().map(|p| p.draws).sum::<u32>(),
        loaded,
        stored
    ));
    let (big, small): (Vec<&Pass>, Vec<&Pass>) = passes.iter().partition(|p| full(p));
    out.push(format!(
        "summary: full-size passes (at least half of the largest area): {} with {:.2} ms; small passes: {} with {:.2} ms",
        big.len(),
        ms(&big),
        small.len(),
        ms(&small)
    ));
    for (k, v) in &sets {
        let nums: Vec<String> = v.iter().map(|p| p.pass.to_string()).collect();
        out.push(format!(
            "summary: set [{k}] {}x{}: {} passes ({}), {:.2} ms, {} draws",
            v[0].area.0,
            v[0].area.1,
            v.len(),
            nums.join(" "),
            ms(v),
            v.iter().map(|p| p.draws).sum::<u32>()
        ));
    }
    let idle: Vec<String> = idle_depth.iter().map(|(p, _, _)| p.to_string()).collect();
    out.push(format!(
        "summary: depth attached to passes none of whose draws uses it: {} passes ({}), {:.1} megapixels loaded and stored for nothing, those passes {:.2} ms",
        idle.len(),
        idle.join(" "),
        idle_depth.iter().map(|x| x.1).sum::<f64>(),
        idle_depth.iter().map(|x| x.2).sum::<f64>()
    ));
    out.push(format!(
        "summary: stored and neither attached nor sampled again in this frame (the next frame may read them): {}",
        if unread.is_empty() { "none".into() } else { unread.join(", ") }
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(slot: &str, serial: u64, w: u32, h: u32) -> Att {
        Att {
            slot: slot.into(),
            serial,
            format: "R8G8B8A8_UNORM".into(),
            w,
            h,
            samples: 1,
            load: "load",
            store: "store",
        }
    }

    fn pass(n: u64, atts: Vec<Att>, draws: u32, depth_draws: u32, ms: f64) -> Pass {
        Pass {
            frame: 7,
            pass: n,
            area: (atts[0].w, atts[0].h),
            layers: 1,
            atts,
            draws,
            depth_draws,
            ms: Some(ms),
            ended: "render targets set".into(),
            ..Default::default()
        }
    }

    /// A target set left and come back to reads as resumed, its passes and milliseconds are summed under one set, a
    /// depth attachment no draw uses is named, and a stored attachment nothing reads later is listed.
    #[test]
    fn the_table_names_resumed_sets_idle_depth_and_unread_stores() {
        let scene = || vec![att("c0", 10, 1000, 1000), att("depth", 11, 1000, 1000)];
        let mut small = pass(1, vec![att("c0", 20, 48, 48)], 1, 0, 0.5);
        small.sampled = vec![10];
        let passes = vec![
            pass(0, scene(), 5, 5, 2.0),
            small,
            pass(2, scene(), 1, 0, 1.0),
        ];
        let t = table(&passes);
        assert!(t[0].contains("resumed by pass 2"), "{}", t[0]);
        assert!(
            t[0].contains("c0 ser10 R8G8B8A8_UNORM 1000x1000 x1 load/store next: sampled in 1"),
            "{}",
            t[0]
        );
        assert!(t[1].contains("targets used once"), "{}", t[1]);
        assert!(t[2].contains("resumes pass 0"), "{}", t[2]);
        let s = t.join("\n");
        assert!(
            s.contains("3 passes, 2 distinct target sets, GPU 3.50 ms"),
            "{s}"
        );
        assert!(s.contains("4.0 megapixels loaded and 4.0 stored"), "{s}");
        assert!(s.contains("full-size passes (at least half of the largest area): 2 with 3.00 ms; small passes: 1 with 0.50 ms"), "{s}");
        assert!(
            s.contains("set [c0=ser10 depth=ser11] 1000x1000: 2 passes (0 2), 3.00 ms, 6 draws"),
            "{s}"
        );
        assert!(
            s.contains("none of whose draws uses it: 1 passes (2), 1.0 megapixels"),
            "{s}"
        );
        assert!(
            s.contains(
                "this frame (the next frame may read them): 1:c0 ser20, 2:c0 ser10, 2:depth ser11"
            ),
            "{s}"
        );
    }
}
