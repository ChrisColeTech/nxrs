//! What the startup log and the stop message say about the window's graphics device.

/// The startup log's line for the adapter the window draws with: `gpu <backend> <name> ...`.
pub const ADAPTER: &str = "gpu {} {} (driver {} {}, bus {})";
/// The startup log's line when the graphics device is lost: reason, then the driver's message.
pub const LOST: &str = "gpu device lost ({}): {}";
/// Added to the stop message when the device was lost before the launcher stopped.
pub const LOST_BEFORE: &str = "\n\nThe graphics device had been lost before this ({}): {}";
/// The startup log's line for a warning or error from the graphics stack.
pub const LOG_LINE: &str = "gpu {} {}: {}";
/// The graphics stack's log targets that reach the startup log.
pub const LOG_TARGETS: [&str; 3] = ["wgpu", "naga", "egui_wgpu"];
/// At most this many of those lines a run (a flood of one repeated warning stays short).
pub const LOG_LINES_MAX: usize = 100;
