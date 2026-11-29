//! The code of a 32-bit program: one library per module (`nxrs-build a32-build`), each exporting recomp.h's
//! tables for a module generated at its fixed a32 address (`recomp_abi`, `recomp_entry_count`, `recomp_entries`:
//! every label the host may enter, absolute, bit 0 for Thumb). Lookup is by exact address over all of them.

use super::abi::{Code, Entry, Origins, NO_START, RECOMP_ABI};
use std::collections::HashMap;
use std::path::Path;

/// Every entry of the loaded libraries, by address (bit 0 for Thumb).
#[derive(Default)]
pub struct CodeMap {
    entries: HashMap<u32, Code>,
    /// (module name, entries) per library, for the log.
    pub libraries: Vec<(String, usize)>,
    /// each library's origins (its functions' stale flags and starts)
    origins: Vec<usize>,
}

// the origins point into the libraries' own data, which lives as long as the process; only `take_over` writes
// there, before any guest thread runs
unsafe impl Send for CodeMap {}
unsafe impl Sync for CodeMap {}

impl CodeMap {
    /// Makes the function starting at `address` hand its address to the host instead of running (recomp.h's stale
    /// function: its start set to `NO_START`, its flag set). False when no library has a function starting there.
    pub fn take_over(&self, address: u32) -> bool {
        let mut found = false;
        for &o in &self.origins {
            // SAFETY: a library's exported `recomp_origins[0]`, its arrays `count` long.
            unsafe {
                let o = &*(o as *const Origins);
                let functions = core::slice::from_raw_parts(o.functions, o.count as usize);
                for (i, f) in functions.iter().enumerate() {
                    if f.start == address {
                        *o.starts.add(i) = NO_START;
                        *o.stale.add(i) = 1;
                        found = true;
                    }
                }
            }
        }
        found
    }

    /// The function to run at `address` (bit 0 for Thumb).
    pub fn get(&self, address: u32) -> Option<Code> {
        self.entries.get(&address).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds a table's entries (a library's, or a test's own); a later table does not replace an address.
    pub fn add(&mut self, name: &str, table: &[Entry]) {
        for e in table {
            self.entries.entry(e.address).or_insert(e.code);
        }
        self.libraries.push((name.to_string(), table.len()));
    }

    /// Loads the library at `path` (kept loaded for the process) and adds its entries.
    pub fn load(&mut self, name: &str, path: &Path) -> Result<(), String> {
        let lib = open(path)?;
        let sym = |s: &str| lib_symbol(lib, s).ok_or_else(|| format!("{}: no {s}", path.display()));
        // SAFETY: the exported data has the types recomp.h declares for these names.
        unsafe {
            let abi = *(sym("recomp_abi")? as *const u32);
            if abi != RECOMP_ABI {
                return Err(format!("{}: recomp ABI {abi}, this host is {RECOMP_ABI}", path.display()));
            }
            let count = *(sym("recomp_entry_count")? as *const u32) as usize;
            let table = core::slice::from_raw_parts(sym("recomp_entries")? as *const Entry, count);
            self.add(name, table);
            self.origins.push(sym("recomp_origins")? as usize);
        }
        Ok(())
    }
}

#[cfg(windows)]
fn open(path: &Path) -> Result<usize, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let wide: Vec<u16> = abs.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path; the library is never unloaded.
    let h = unsafe { LoadLibraryExW(wide.as_ptr(), core::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if h.is_null() {
        return Err(format!("{}: LoadLibrary failed ({})", path.display(), std::io::Error::last_os_error()));
    }
    Ok(h as usize)
}

#[cfg(windows)]
fn lib_symbol(lib: usize, name: &str) -> Option<*const u8> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    let c = std::ffi::CString::new(name).ok()?;
    // SAFETY: a module handle from LoadLibrary and a NUL-terminated name.
    unsafe { GetProcAddress(lib as _, c.as_ptr() as *const u8).map(|f| f as *const u8) }
}

#[cfg(not(windows))]
fn open(path: &Path) -> Result<usize, String> {
    Err(format!("{}: 32-bit code libraries load on Windows only for now (A32-W5)", path.display()))
}

#[cfg(not(windows))]
fn lib_symbol(_lib: usize, _name: &str) -> Option<*const u8> {
    None
}
