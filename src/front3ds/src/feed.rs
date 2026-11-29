//! The 3DS anomalies on the run's log, in the shapes `scripts/play_events.py` reads: once a second
//! every gap line not seen before (`3ds gap: ...`), the guest's new faults (`3ds guest fault:
//! ...`), the os3ds and runtime3ds log lines (IPC traffic left out: it is per call), and a totals
//! line (`3ds totals up to frame N: ... (in all)`) whose per-period differences are the periodic
//! kinds (gap answers, interpreted blocks, draws missing a GPU stage). The same totals are engine
//! counters (`counters`, the metrics rows).

use std::collections::HashSet;

/// what the run has met so far (cumulative)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub frame: u64,
    pub gap_answers: u64,
    pub interpreted: u64,
    pub faults: u64,
    pub missing_stage: u64,
}

/// the gpu3ds gap lines that are a draw run without a stage the hardware has (`gx.rs`
/// `assemble`): counted as `missing_stage`, everything else as a gap answer
pub fn is_missing_stage(line: &str) -> bool {
    line.starts_with("gpu3ds: draw needs ")
}

/// the totals line (play_events.TOTALS3DS parses it)
pub fn totals_line(t: &Totals) -> String {
    format!(
        "3ds totals up to frame {}: gap answers {}, interpreted blocks {}, guest faults {}, draws missing a stage {} (in all)",
        t.frame, t.gap_answers, t.interpreted, t.faults, t.missing_stage
    )
}

/// the gap lines in `ledger` not in `seen` yet, as log lines (and now seen)
pub fn new_gaps(seen: &mut HashSet<String>, ledger: &[(String, u64)]) -> Vec<String> {
    ledger
        .iter()
        .filter(|(line, _)| seen.insert(line.clone()))
        .map(|(line, _)| format!("3ds gap: {line}"))
        .collect()
}

/// an os3ds / runtime3ds log line worth the run's log (the per-call IPC lines and the per-frame GX
/// memory fills are not: 5860 of 6657 lines in 47 s, build/play/20261128-131612-sonic3ds-smoke)
pub fn keep_line(line: &str) -> bool {
    !line.starts_with("ipc ") && !line.starts_with("srv: session ") && !line.starts_with("gsp: GX memory fill")
}

/// an IPC line the first time its (service, command, result) is seen, without the call site
/// (3DS-MOON3: which commands a title uses and what they answered, in a few hundred lines)
pub fn first_ipc(seen: &mut HashSet<String>, line: &str) -> Option<String> {
    let call = line.strip_prefix("ipc ")?;
    let call = call.split(" at ").next().unwrap_or(call);
    seen.insert(call.to_owned()).then(|| format!("ipc first: {call}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_ipc_command_and_result_is_logged_once() {
        let mut seen = HashSet::new();
        let line = "ipc FsUser cmd 0x0814 -> 0x00000000 at 0x1234";
        assert_eq!(first_ipc(&mut seen, line).as_deref(), Some("ipc first: FsUser cmd 0x0814 -> 0x00000000"));
        assert_eq!(first_ipc(&mut seen, "ipc FsUser cmd 0x0814 -> 0x00000000 at 0x5678"), None);
        assert!(first_ipc(&mut seen, "ipc FsUser cmd 0x0814 -> 0xc8804478 at 0x1234").is_some());
        assert_eq!(first_ipc(&mut seen, "gsp: something"), None);
    }

    #[test]
    fn the_totals_line_keeps_its_shape() {
        let t = Totals { frame: 120, gap_answers: 7, interpreted: 3, faults: 0, missing_stage: 1196 };
        assert_eq!(
            totals_line(&t),
            "3ds totals up to frame 120: gap answers 7, interpreted blocks 3, guest faults 0, draws missing a stage 1196 (in all)"
        );
    }

    #[test]
    fn a_gap_is_said_once() {
        let mut seen = HashSet::new();
        let ledger = vec![("cecd:u refused".to_owned(), 1), ("frd:u refused".to_owned(), 4)];
        assert_eq!(new_gaps(&mut seen, &ledger), ["3ds gap: cecd:u refused", "3ds gap: frd:u refused"]);
        let more = vec![("frd:u refused".to_owned(), 9), ("fs: archive 0x2345678A".to_owned(), 1)];
        assert_eq!(new_gaps(&mut seen, &more), ["3ds gap: fs: archive 0x2345678A"]);
    }

    #[test]
    fn ipc_traffic_stays_out_of_the_log() {
        assert!(!keep_line("ipc Apt cmd 0x0003 -> 0x00000000 at 0x1234"));
        assert!(keep_line("apt: ReplySleepQuery 1"));
        assert!(!keep_line("gsp: GX memory fill 0: 0x18000000..0x18046000 = 0x0"));
        assert!(is_missing_stage("gpu3ds: draw needs geometry shader (not built, drawn without it)"));
        assert!(!is_missing_stage("gpu3ds: shader error"));
    }
}
