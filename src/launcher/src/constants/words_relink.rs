//! What Relink host says: the game's code linked again with the current engine (`nxrs-build relink`),
//! from the objects its last full build kept; nothing is translated or compiled.

/// Why it cannot run now (the disabled entry's tooltip, a headless run's error).
pub const NO_BUILD: &str = "No native build to relink: build the game first.";
pub const NO_RECORD: &str = "This build has no link record: it was made before Relink host \
                             existed, or its last build did not finish. Build it in full once; \
                             after that an engine change needs only a relink.";
pub const CANNOT_START: &str = "Cannot relink";
pub const OUTPUT: &str = "Relink output";
pub const OUTPUT_COMPLETE: &str = "Relink output — complete";
pub const OUTPUT_STOPPED: &str = "Relink output — stopped";
pub const DONE: &str = "Relink complete. The game now runs on the current engine.";
pub const FAILED: &str = "Relink failed (exit {}). See the build log for details.";
pub const CANCELLED: &str = "Relink cancelled. The game keeps a whole build.";
pub const JOB_DONE: &str = "Relink complete — ready to play";
pub const JOB_STOPPED: &str = "Relink stopped — see output";
