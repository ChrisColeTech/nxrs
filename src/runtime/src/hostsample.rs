//! Where the game's threads spend their time, on Apple systems (`NXRS_SAMPLE=<name prefixes>`, comma-separated;
//! `1` means `guest,vk replay`): a thread reads the pc of every thread whose name starts with one of the
//! prefixes about a thousand times a second and counts the module and the function it is in, apart for readings
//! taken while the thread was on a core and while it waited. Every 10 s one log line a thread: the share of each
//! module, and the functions with the most readings.
//!
//! It answers what the CPU profiler (`profile=1`) cannot for a 32-bit title, whose code is in module libraries of
//! its own: how a guest thread's time divides between the game's translated code (`main.dylib`, `sdk.dylib`), the
//! engine (the executable), the GPU's driver and the system. A device's log is all that comes back from it, so the
//! account is in the log, not in a file. Threads are not stopped; costs nothing unless set.

use std::collections::HashMap;

/// One thread's readings: (on a core, module, function) and how many.
#[derive(Default, Debug)]
pub struct Counts {
    pub n: u64,
    pub at: HashMap<(bool, String, String), u64>,
}

/// The switch's prefixes: `1` (or `on`) is the guest's threads and the replay thread.
pub fn prefixes(spec: &str) -> Vec<String> {
    let s = spec.trim();
    if s.is_empty() || s == "0" {
        return vec![];
    }
    if s == "1" || s.eq_ignore_ascii_case("on") {
        return vec!["guest".into(), "vk replay".into()];
    }
    s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// A function's name short enough for a log line.
fn short(sym: &str) -> String {
    if sym.is_empty() {
        "?".into()
    } else if sym.len() > 72 {
        format!("{}…", &sym[..sym.char_indices().take_while(|(i, _)| *i < 72).last().map_or(0, |(i, c)| i + c.len_utf8())])
    } else {
        sym.into()
    }
}

/// One thread's line: the share of its readings on a core and waiting, by module (the largest first), and the
/// `top` functions of each state with their share of all the thread's readings.
pub fn words(name: &str, c: &Counts, top: usize) -> String {
    let all = c.n.max(1) as f64;
    let pct = |v: u64| 100.0 * v as f64 / all;
    let mut out = format!("{name}: {} readings", c.n);
    for (running, what) in [(true, "on a core"), (false, "waiting")] {
        let mut modules: HashMap<&str, u64> = HashMap::new();
        let mut funcs: Vec<(&str, &str, u64)> = Vec::new();
        let mut sum = 0u64;
        for ((r, m, f), v) in &c.at {
            if *r == running {
                *modules.entry(m.as_str()).or_default() += v;
                funcs.push((m.as_str(), f.as_str(), *v));
                sum += v;
            }
        }
        if sum == 0 {
            continue;
        }
        let mut modules: Vec<(&str, u64)> = modules.into_iter().collect();
        modules.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        funcs.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(b.1)));
        out += &format!(
            "; {what} {:.0}%: {}; most: {}",
            pct(sum),
            modules.iter().take(8).map(|(m, v)| format!("{m} {:.1}%", pct(*v))).collect::<Vec<_>>().join(", "),
            funcs
                .iter()
                .take(top)
                .map(|(m, f, v)| format!("{m}`{} {:.1}%", short(f), pct(*v)))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    out
}

/// Starts the sampler when `NXRS_SAMPLE` asks for it (once).
pub fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let pre = prefixes(&std::env::var("NXRS_SAMPLE").unwrap_or_default());
        if pre.is_empty() {
            return;
        }
        crate::rt::log(&format!(
            "hostsample: threads named {pre:?}, about 1000 readings a second, a line a thread every 10 s (NXRS_SAMPLE)"
        ));
        let _ = std::thread::Builder::new().name("host sampler".into()).spawn(move || {
            let mut by_thread: HashMap<String, Counts> = HashMap::new();
            // an address's module and function, looked up once
            let mut names: HashMap<u64, (String, String)> = HashMap::new();
            let mut last = std::time::Instant::now();
            loop {
                std::thread::sleep(std::time::Duration::from_micros(900));
                for (name, running, pc, lr) in crate::sys::sample_threads(&pre) {
                    let (module, func) = names
                        .entry(pc)
                        .or_insert_with(|| crate::sys::symbol_of(pc).unwrap_or_else(|| ("?".into(), String::new())))
                        .clone();
                    // a waiting thread is in the kernel's entry stub: its caller says what it waits in
                    let (module, func) = if !running && module.starts_with("libsystem_kernel") {
                        let (m2, f2) = names
                            .entry(lr)
                            .or_insert_with(|| {
                                crate::sys::symbol_of(lr).unwrap_or_else(|| ("?".into(), String::new()))
                            })
                            .clone();
                        (m2, format!("{f2} < {func}"))
                    } else {
                        (module, func)
                    };
                    let c = by_thread.entry(name).or_default();
                    c.n += 1;
                    *c.at.entry((running, module, func)).or_default() += 1;
                }
                if names.len() > 200_000 {
                    names.clear();
                }
                if last.elapsed().as_secs() >= 10 {
                    last = std::time::Instant::now();
                    let mut all: Vec<(String, Counts)> = by_thread.drain().collect();
                    all.sort_by(|a, b| b.1.n.cmp(&a.1.n).then(a.0.cmp(&b.0)));
                    for (name, c) in all.iter().filter(|(_, c)| c.at.keys().any(|k| k.0)) {
                        crate::rt::log(&format!("hostsample: {}", words(name, c, 12)));
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_thread_prefixes() {
        assert!(prefixes("").is_empty());
        assert!(prefixes("0").is_empty());
        assert_eq!(prefixes("1"), vec!["guest", "vk replay"]);
        assert_eq!(prefixes(" guest 0x1001 , vk translate,"), vec!["guest 0x1001", "vk translate"]);
    }

    #[test]
    fn a_threads_line_gives_modules_and_functions_by_share() {
        let mut c = Counts::default();
        for (running, m, f, v) in [
            (true, "main.dylib", "sub_200100", 500u64),
            (true, "main.dylib", "sub_200200", 100),
            (true, "game", "_ZN4nxos3nvn4draw", 200),
            (false, "game", "park < __psynch_cvwait", 200),
        ] {
            c.at.insert((running, m.into(), f.into()), v);
            c.n += v;
        }
        assert_eq!(
            words("guest 0x1001", &c, 2),
            "guest 0x1001: 1000 readings; on a core 80%: main.dylib 60.0%, game 20.0%; most: main.dylib`sub_200100 \
             50.0%, game`_ZN4nxos3nvn4draw 20.0%; waiting 20%: game 20.0%; most: game`park < __psynch_cvwait 20.0%"
        );
        // nothing read: only the head
        assert_eq!(words("x", &Counts::default(), 3), "x: 0 readings");
        // a long name is cut, an unknown one is a question mark
        assert_eq!(short(""), "?");
        assert_eq!(short(&"a".repeat(100)).chars().count(), 73);
    }

    /// The real thing: a busy thread of this test is found by its name, on a core, in this test's own image.
    #[test]
    fn a_busy_thread_is_read_where_it_runs() {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        let t = std::thread::Builder::new()
            .name("sampled spin".into())
            .spawn(move || {
                let mut x = 1u64;
                while !s2.load(std::sync::atomic::Ordering::Relaxed) {
                    x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            })
            .unwrap();
        let mut running = 0;
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            for (name, on_core, pc, _) in crate::sys::sample_threads(&["sampled spin".to_string()]) {
                assert_eq!(name, "sampled spin");
                if on_core && crate::sys::symbol_of(pc).is_some() {
                    running += 1;
                }
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        t.join().unwrap();
        assert!(running > 50, "{running} of 200 readings on a core");
    }
}
