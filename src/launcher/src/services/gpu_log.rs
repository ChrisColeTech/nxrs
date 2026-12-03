//! What the window's graphics device does, in the startup log: the adapter it draws with, the graphics
//! stack's warnings and errors (wgpu, naga, egui-wgpu; at most `LOG_LINES_MAX` a run), and a lost
//! device with the driver's reason. A lost device is also named in the stop message: the panic
//! egui-wgpu raises on the next frame ("Failed to create staging buffer ...") does not say it.

use super::startup_log::note;
use crate::constants::words_gpu as w;
use crate::model::fill::fill;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

static LOST: Mutex<Option<(String, String)>> = Mutex::new(None);
static LINES: AtomicUsize = AtomicUsize::new(0);

/// The graphics device was lost: `reason` (wgpu's kind), `message` (the driver's words).
pub fn lost(reason: &str, message: &str) {
    note(&fill(w::LOST, &[reason, message]));
    if let Ok(mut l) = LOST.lock() {
        *l = Some((reason.to_string(), message.to_string()));
    }
}

/// `text` (a stop message), with the lost device named when one was lost before it.
pub fn explain(text: &str) -> String {
    let lost = LOST.lock().ok().and_then(|l| l.clone());
    match lost {
        Some((reason, message)) => format!("{text}{}", fill(w::LOST_BEFORE, &[&reason, &message])),
        None => text.to_string(),
    }
}

/// The adapter line: backend, name, driver name and version, PCI bus.
pub fn adapter(backend: &str, name: &str, driver: &str, version: &str, bus: &str) {
    note(&fill(w::ADAPTER, &[backend, name, driver, version, bus]));
}

struct Sink;

impl log::Log for Sink {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn && w::LOG_TARGETS.iter().any(|t| m.target().starts_with(t))
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) && LINES.fetch_add(1, Ordering::Relaxed) < w::LOG_LINES_MAX {
            let (level, args) = (r.level().to_string(), r.args().to_string());
            note(&fill(w::LOG_LINE, &[&level, r.target(), &args]));
        }
    }
    fn flush(&self) {}
}

static SINK: Sink = Sink;

/// Sends the graphics stack's warnings and errors to the startup log (once; later calls do nothing).
pub fn forward_log() {
    if log::set_logger(&SINK).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_message_names_a_device_lost_before_it() {
        let text = "The launcher stopped: Failed to create staging buffer for index data.";
        assert_eq!(explain(text), text);
        lost("Unknown", "Parent device is lost");
        let said = explain(text);
        assert!(said.starts_with(text));
        assert!(said.contains("graphics device had been lost before this (Unknown)"));
        assert!(said.ends_with("Parent device is lost"));
    }

    #[test]
    fn only_the_graphics_stack_at_warn_or_worse_is_kept() {
        use log::Log;
        let at = |level, target| {
            Sink.enabled(&log::Metadata::builder().level(level).target(target).build())
        };
        assert!(at(log::Level::Error, "wgpu_core::device"));
        assert!(at(log::Level::Warn, "egui_wgpu::winit"));
        assert!(!at(log::Level::Info, "wgpu_hal::vulkan::adapter"));
        assert!(!at(log::Level::Error, "winit::platform"));
    }
}
