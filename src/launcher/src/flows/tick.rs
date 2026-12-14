//! Each frame's work: the tools check, the doctor, the engine runs' events, the running-games watch.

use super::App;
use crate::constants::timing;
use crate::services::platform;
use std::time::{Duration, Instant};

impl App {
    /// Remember the group while the observed loader is alive. After a second
    /// handoff the cached PID need not be the original group leader.
    pub fn poll_games(&mut self) -> bool {
        let detected = platform::find_running_games(&self.lib.games);
        #[cfg(target_os = "macos")]
        {
            self.game_groups = detected
                .values()
                .filter_map(|&pid| Some((pid, platform::process_group(pid)?)))
                .collect();
        }
        let changed = self.running != detected;
        self.running = detected;
        changed
    }

    pub fn tick(&mut self) {
        if let Some(t) = self.tools_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.tools, self.tools_checked, self.tools_rx) = (t, true, None);
            self.refresh_facts();
            // Settings opened before nxrs-build was found: its checks run now
            let settings = self
                .surfaces
                .iter()
                .any(|s| matches!(s, super::surface::Surface::Settings(_)));
            if settings && !self.doctor_running {
                self.run_doctor();
            }
            // and its engine field shows the engine found, when none was chosen
            let found = crate::model::path_text::native(&self.tools.nxrs_build);
            let psxrs = crate::model::path_text::native(&self.tools.psxrs.path);
            for s in &mut self.surfaces {
                if let super::surface::Surface::Settings(d) = s {
                    if d.nxrs_build.trim().is_empty() {
                        d.nxrs_build = found.clone();
                    }
                    if d.psxrs_build.trim().is_empty() {
                        d.psxrs_build = psxrs.clone();
                    }
                }
            }
        }
        if let Some(d) = self.doctor_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.doctor_text, self.doctor_running, self.doctor_rx) = (d.summary(), false, None);
        }
        self.drain_build();
        self.drain_probe();
        self.drain_dlc();
        self.drain_drive();
        if !self.demo && self.last_poll.elapsed() >= Duration::from_millis(timing::POLL_MS) {
            self.last_poll = Instant::now();
            if self.poll_games() {
                self.fix_selection();
            }
            self.refresh_facts();
        }
    }

    /// An engine run is going (the UI keeps repainting for its events).
    pub fn working(&self) -> bool {
        self.build.is_some()
            || self.probe.is_some()
            || self.dlc_run.is_some()
            || self.tools_rx.is_some()
            || self.doctor_rx.is_some()
            || self.drive_busy()
    }

    /// Waits, ticking, until no engine run is left (command-line verbs, tests).
    pub fn wait_idle(&mut self, limit: Duration) -> bool {
        let start = Instant::now();
        while self.working() {
            if start.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.tick();
        }
        true
    }
}
