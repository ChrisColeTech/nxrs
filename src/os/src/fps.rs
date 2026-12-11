//! The live frame-rate target (nxnative `loader.c` dm_fps_set_target / dm_fps_live_target): a target set while the
//! game runs (the macOS Frame Rate menu, the control command `fps`) that overrides the start-up target
//! (`NXOS_FPS_TARGET` / the profile's `fps_target`) for the rest of the run. −1 = none (the start-up target stands,
//! and nothing here does anything), 0 = Native, 30, 60, 120 (120 only with the profile's `fps_max 120`).
//!
//! Who follows it, each present:
//! * `fpslock::target()` returns it, so the engine limiters (`fpslock::tick`) and the frame step (`fstep::present`)
//!   run at it; at Native the limiters go back to what the game had set (`fpslock`'s snapshots) and the frame step
//!   hands the timing back to the game.
//! * The display: a title with no rate mechanism (no limiter place, no frame-step patches) cannot be made to run at
//!   another rate, so there 30 and 60 are a display cap (`nxconfig::set_fps_cap_live`: at 30 at most 30 images a
//!   second are shown while the game keeps its own steps and speed; at 60 every image, in 1/60 s slots). 120 is 60
//!   there: the display is never run faster than the game steps. On a title with a mechanism the game follows the
//!   target itself and the display is left to the ini's `fps_limit`.
//! * The ini's `fps_limit` (F4, `set fps_limit`, the file edited) changed after the pick: the newest choice wins, so
//!   on a title without a mechanism the live target goes back to Native and the ini's limit shows (`display_step`).
//!
//! Per run only: nothing is written to the ini.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

/// The live target: −1 none, 0 Native, 30, 60, 120.
static LIVE: AtomicI32 = AtomicI32::new(-1);
/// The ini's `fps_limit` when the live display cap went into force (None: no cap in force, or a pick since).
static INI_AT_PICK: Mutex<Option<i64>> = Mutex::new(None);

/// The live target (−1: none, the start-up target stands).
pub fn live_target() -> i32 {
    LIVE.load(Ordering::Relaxed)
}

/// The largest target this game's profile allows (`fps_max`: 60 or 120). 60 until the boot has set the profile (the
/// menu can be opened before that, and asking the profile then would settle it at its defaults).
pub fn fps_max() -> u32 {
    if crate::profile::try_get().is_none() {
        return 60;
    }
    crate::options::game("fps_max", "60")
        .trim()
        .parse()
        .unwrap_or(60)
}

/// The setter's rule (nxnative dm_fps_set_target): 0, 30 and 60 as asked; 120 only with `fps_max 120`, else 60 with
/// the reason; anything else is refused and nothing changes.
pub fn accept(n: i64, fps_max: u32) -> Result<(u32, Option<&'static str>), &'static str> {
    match n {
        0 | 30 | 60 => Ok((n as u32, None)),
        120 if fps_max >= 120 => Ok((120, None)),
        120 => Ok((
            60,
            Some("this game's speed at 120 fps is not checked (profile fps_max); running at 60"),
        )),
        _ => Err("the target must be 0 (the game's native rate), 30, 60 or 120; nothing changed"),
    }
}

/// What a target is called (the menu's titles, the log).
pub fn name(target: u32) -> &'static str {
    match target {
        0 => "Native",
        30 => "30 fps",
        60 => "60 fps",
        120 => "120 fps",
        _ => "?",
    }
}

/// Sets the live target for the rest of the run (the menu item and the control command both call this). Returns the
/// target now in force, or why nothing changed.
pub fn set_target(n: i64) -> Result<u32, &'static str> {
    let (t, said) = match accept(n, fps_max()) {
        Ok(v) => v,
        Err(e) => {
            crate::log!("[RED] fps toggle: {e}");
            return Err(e);
        }
    };
    if let Some(m) = said {
        crate::log!("[RED] fps toggle: {m}");
    }
    // a pick is the newest choice: the ini's limit as it is now is what a later change is measured against
    let mut held = INI_AT_PICK.lock().unwrap();
    *held = None;
    let was = LIVE.swap(t as i32, Ordering::Relaxed);
    drop(held);
    crate::log!(
        "fps toggle: {} -> {} at run time",
        if was < 0 {
            "the start-up target"
        } else {
            name(was as u32)
        },
        name(t)
    );
    Ok(t)
}

/// Whether the title has a rate mechanism the host drives (a limiter place in main, or frame-step patches). None
/// before the first present has looked.
pub fn mechanism() -> Option<bool> {
    if crate::fstep::on() {
        return Some(true);
    }
    crate::fpslock::engine()
}

/// The target in effect (the menu's check, `status`): the live one when set; else the start-up target, which only a
/// title with a mechanism follows; else Native.
pub fn effective_of(live: i32, startup: u32, mechanism: Option<bool>) -> u32 {
    if live >= 0 {
        live as u32
    } else if mechanism == Some(false) {
        0
    } else {
        startup
    }
}

pub fn effective() -> u32 {
    let live = live_target();
    if live >= 0 {
        return live as u32;
    }
    if crate::profile::try_get().is_none() {
        // before the boot: no profile to ask yet, and nothing is in force
        return 0;
    }
    effective_of(live, crate::fpslock::startup_target(), mechanism())
}

/// The display cap a live target asks for (0 = none): only on a title without a mechanism, 30 as 30, 60 and 120
/// as 60.
pub fn display_cap_of(live: i32, mechanism: bool) -> u32 {
    match live {
        _ if mechanism => 0,
        30 => 30,
        60 | 120 => 60,
        _ => 0,
    }
}

/// One present's step of the display rule: from the live target, whether the title has a mechanism, the ini's
/// `fps_limit` now and its value when the cap went into force, to (the live target, the display cap, the remembered
/// ini value). A cap going into force remembers the ini's limit; the ini's limit changed since (F4) releases the cap
/// and puts the live target at Native.
pub fn display_step(
    live: i32,
    mechanism: bool,
    ini: i64,
    held: Option<i64>,
) -> (i32, u32, Option<i64>) {
    let cap = display_cap_of(live, mechanism);
    if cap == 0 {
        return (live, 0, None);
    }
    match held {
        None => (live, cap, Some(ini)),
        Some(h) if h != ini => (0, 0, None),
        Some(_) => (live, cap, held),
    }
}

/// Each present (after `fpslock::tick`, which has looked for the limiters by then): the display rule applied.
/// Nothing at all while no live target was ever set.
pub fn present() {
    let live = live_target();
    if live < 0 {
        return;
    }
    let mech = mechanism().unwrap_or(false);
    let mut held = INI_AT_PICK.lock().unwrap();
    let (now, cap, keep) = display_step(live, mech, nxconfig::int("fps_limit"), *held);
    *held = keep;
    if now != live
        && LIVE
            .compare_exchange(live, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        crate::log!(
            "fps toggle: {} -> Native: the ini's fps_limit changed after the pick (F4), the newest choice wins",
            name(live as u32)
        );
    }
    drop(held);
    if nxconfig::fps_cap_live() != cap {
        nxconfig::set_fps_cap_live(cap);
        if cap > 0 {
            crate::log!(
                "fps toggle: display cap {cap} images a second (this title has no rate mechanism the host drives: the game keeps its own steps and speed)"
            );
        } else {
            crate::log!("fps toggle: no display cap of the toggle's; the ini's fps_limit stands");
        }
    }
}

/// One row of the Frame Rate menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MenuItem {
    /// what a click sets (`set_target`)
    pub target: u32,
    pub title: &'static str,
    pub checked: bool,
}

/// The menu's rows for the target in effect: Native, 30 fps, 60 fps, and 120 fps only with `fps_max 120`; the check
/// on the one in effect (nxnative front_mac.m DmFpsMenuDelegate).
pub fn menu_items_of(effective: u32, fps_max: u32) -> Vec<MenuItem> {
    [0u32, 30, 60, 120]
        .into_iter()
        .filter(|&t| t != 120 || fps_max >= 120)
        .map(|t| MenuItem {
            target: t,
            title: name(t),
            checked: t == effective,
        })
        .collect()
}

/// The menu's rows now (rebuilt at every open, so the check follows the control command and F4 too).
pub fn menu_items() -> Vec<MenuItem> {
    menu_items_of(effective(), fps_max())
}

/// The control command's argument: `0` / `native`, `30`, `60`, `120` (a trailing `fps` allowed: `60fps`).
pub fn parse(arg: &str) -> Option<i64> {
    let a = arg.trim().to_ascii_lowercase();
    if a == "native" {
        return Some(0);
    }
    a.strip_suffix("fps").unwrap_or(&a).trim().parse().ok()
}

/// `fps [n|native]`: sets the live target (as the menu does), or with no argument says what is in effect.
pub fn command(args: &[&str]) -> String {
    match args.first() {
        None => {}
        Some(a) => match parse(a) {
            None => return "usage: fps [0|native|30|60|120]\n".into(),
            Some(n) => {
                if let Err(e) = set_target(n) {
                    return format!("refused: {e}\n");
                }
            }
        },
    }
    report()
}

/// `fps_target <n>` (the target in effect), `fps_live <n>` (−1: none set), `fps_cap <hz>` (the display cap in force,
/// 0 = unlimited), `fps_mechanism 0|1|?`.
pub fn report() -> String {
    format!(
        "fps_target {}\nfps_live {}\nfps_cap {}\nfps_mechanism {}\n",
        effective(),
        live_target(),
        nxconfig::fps_cap_hz(),
        match mechanism() {
            Some(true) => "1",
            Some(false) => "0",
            None => "?",
        }
    )
}

/// The control command, registered with the engine's registry (`nxconfig::ctl`).
pub fn register_controls() {
    nxconfig::ctl::register(
        "fps",
        "[0|native|30|60|120]: the frame-rate target for the rest of the run (the Frame Rate menu's setter); alone: what is in effect",
        command,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// nxnative dm_fps_set_target: 0 / 30 / 60 are taken, 120 only with fps_max 120 (else 60, said), anything else
    /// is refused.
    #[test]
    fn the_setter_takes_0_30_60_and_120_only_where_checked() {
        assert_eq!(accept(0, 60), Ok((0, None)));
        assert_eq!(accept(30, 60), Ok((30, None)));
        assert_eq!(accept(60, 60), Ok((60, None)));
        assert_eq!(accept(120, 120), Ok((120, None)));
        let (t, said) = accept(120, 60).unwrap();
        assert_eq!(t, 60);
        assert!(said.unwrap().contains("fps_max"));
        for bad in [-1, 1, 20, 45, 90, 144, 240] {
            assert!(accept(bad, 120).is_err(), "{bad}");
        }
    }

    /// No live target (−1): the start-up target stands where a mechanism follows it, and a title with none is at
    /// Native whatever the start-up target says; a live target is what is in effect, Native included.
    #[test]
    fn the_target_in_effect() {
        assert_eq!(effective_of(-1, 60, Some(true)), 60);
        assert_eq!(effective_of(-1, 60, None), 60, "not looked yet");
        assert_eq!(effective_of(-1, 60, Some(false)), 0);
        assert_eq!(effective_of(-1, 0, Some(true)), 0);
        assert_eq!(
            effective_of(0, 60, Some(true)),
            0,
            "Native beats the start-up 60"
        );
        assert_eq!(effective_of(30, 60, Some(true)), 30);
        assert_eq!(effective_of(30, 0, Some(false)), 30);
    }

    /// The display cap is the toggle's only on a title without a mechanism: 30 is 30, 60 and 120 are 60, Native and
    /// none are no cap.
    #[test]
    fn the_display_cap_of_a_live_target() {
        assert_eq!(display_cap_of(30, false), 30);
        assert_eq!(display_cap_of(60, false), 60);
        assert_eq!(display_cap_of(120, false), 60);
        assert_eq!(display_cap_of(0, false), 0);
        assert_eq!(display_cap_of(-1, false), 0);
        for t in [-1, 0, 30, 60, 120] {
            assert_eq!(
                display_cap_of(t, true),
                0,
                "{t}: the game follows the target itself"
            );
        }
    }

    /// The live target and the ini's fps_limit, the newest choice winning: a pick puts its cap in force and remembers
    /// the ini's limit; the same limit keeps it; a changed one (F4) releases it to Native; Native holds nothing.
    #[test]
    fn the_newest_of_the_pick_and_f4_wins() {
        // the pick: 30 with the ini at 1
        assert_eq!(display_step(30, false, 1, None), (30, 30, Some(1)));
        assert_eq!(display_step(30, false, 1, Some(1)), (30, 30, Some(1)));
        // F4: the ini goes to 0 (unlimited)
        assert_eq!(display_step(30, false, 0, Some(1)), (0, 0, None));
        // then at Native nothing is held, whatever F4 does next
        assert_eq!(display_step(0, false, 0, None), (0, 0, None));
        assert_eq!(display_step(0, false, 1, None), (0, 0, None));
        // a pick over an unlimited ini puts the pacing back and holds until the ini changes
        assert_eq!(display_step(60, false, 0, None), (60, 60, Some(0)));
        assert_eq!(display_step(60, false, 1, Some(0)), (0, 0, None));
        // a title with a mechanism: the toggle never caps the display, F4 and it do not meet
        assert_eq!(display_step(30, true, 1, None), (30, 0, None));
        assert_eq!(display_step(30, true, 0, None), (30, 0, None));
    }

    /// The menu (nxnative DmFpsMenuDelegate): Native, 30 fps, 60 fps, and 120 fps only with fps_max 120; one check,
    /// on the target in effect; a click's target is the row's.
    #[test]
    fn the_menu_rows_and_the_check() {
        let rows = menu_items_of(0, 60);
        assert_eq!(
            rows.iter()
                .map(|r| (r.target, r.title, r.checked))
                .collect::<Vec<_>>(),
            vec![
                (0, "Native", true),
                (30, "30 fps", false),
                (60, "60 fps", false)
            ]
        );
        let rows = menu_items_of(60, 120);
        assert_eq!(
            rows.iter()
                .map(|r| (r.target, r.title, r.checked))
                .collect::<Vec<_>>(),
            vec![
                (0, "Native", false),
                (30, "30 fps", false),
                (60, "60 fps", true),
                (120, "120 fps", false)
            ]
        );
        for eff in [0, 30, 60, 120] {
            let rows = menu_items_of(eff, 120);
            assert_eq!(rows.iter().filter(|r| r.checked).count(), 1, "{eff}");
            assert!(rows
                .iter()
                .find(|r| r.checked)
                .is_some_and(|r| r.target == eff));
            // every row's click is a target the setter takes as it is
            for r in &rows {
                assert_eq!(accept(r.target as i64, 120), Ok((r.target, None)));
            }
        }
        // a start-up 120 on a title that does not allow it runs at 60 (fpslock::target_within): 60 is checked
        assert!(menu_items_of(60, 60).iter().all(|r| r.target != 120));
    }

    /// The control command's argument: a number, `native`, or a number with `fps`; anything else is no target.
    #[test]
    fn the_control_commands_argument() {
        assert_eq!(parse("0"), Some(0));
        assert_eq!(parse("native"), Some(0));
        assert_eq!(parse("Native"), Some(0));
        assert_eq!(parse("30"), Some(30));
        assert_eq!(parse("60fps"), Some(60));
        assert_eq!(parse("120"), Some(120));
        assert_eq!(parse("45"), Some(45), "parsed; the setter refuses it");
        assert!(accept(45, 120).is_err());
        assert_eq!(parse("fast"), None);
        assert_eq!(parse(""), None);
        assert_eq!(command(&["fast"]), "usage: fps [0|native|30|60|120]\n");
    }
}
