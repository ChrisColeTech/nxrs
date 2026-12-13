//! nxrt: the runtime that executes translated game code. See README.md for the ABI and the module map.
// The `unsafe extern "C"` functions are entry points generated code calls with its own `Cpu`; their contract is the
// ABI in README.md, not a per-function Safety section.
#![allow(clippy::missing_safety_doc)]

pub mod a32;
pub mod asm;
pub mod boundary;
pub mod cpu;
pub mod dispatch;
pub mod fault;
pub mod fiber;
pub mod hostfn;
#[cfg(target_vendor = "apple")]
pub mod guestfile;
pub mod hostprof;
#[cfg(target_vendor = "apple")]
pub mod hostsample;
pub mod interp;
pub mod kernel;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_vendor = "apple")]
pub mod macos;
#[cfg(target_os = "linux")]
pub use linux as sys;
#[cfg(target_vendor = "apple")]
pub use macos as sys;
pub mod loader;
#[cfg(any(target_os = "ios", test))]
mod ios_layout;
pub mod mem;
pub mod patchset;
pub mod process;
pub mod profile;
pub mod rt;
pub mod sjlj;
pub mod svc;
pub mod waitacct;
#[cfg(target_os = "emscripten")]
pub mod web;

/// The address-space tests reserve fixed windows of the one process: cargo's threads must take turns.
#[cfg(test)]
pub(crate) static SPACE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
