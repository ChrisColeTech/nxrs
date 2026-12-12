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

    /// Undoes `take_over` (true) or does it again (false) for the function starting at `address`: a host function
    /// that wraps the guest's own (`run::call_current` of a taken-over address) runs the original meanwhile.
    pub fn set_original(&self, address: u32, original: bool) {
        for &o in &self.origins {
            // SAFETY: as `take_over`; the flag and start are single words the generated code reads as they are
            unsafe {
                let o = &*(o as *const Origins);
                let functions = core::slice::from_raw_parts(o.functions, o.count as usize);
                for (i, f) in functions.iter().enumerate() {
                    if f.start == address {
                        *o.starts.add(i) = if original { address } else { NO_START };
                        *o.stale.add(i) = (!original) as u8;
                    }
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a32::abi::Origin;

    /// take_over sets a function's start to NO_START and its flag; set_original undoes it and does it again (a host
    /// function wrapping the guest's own definition runs the original meanwhile).
    #[test]
    fn take_over_and_the_original() {
        let functions = [Origin { first: 0, count: 1, start: 0x1000 }, Origin { first: 1, count: 1, start: 0x2000 }];
        let mut stale = [0u8; 2];
        let mut starts = [0x1000u32, 0x2000];
        let o = Box::leak(Box::new(Origins {
            count: 2,
            piece_count: 0,
            pieces: core::ptr::null(),
            functions: functions.as_ptr(),
            runs: core::ptr::null(),
            owners: core::ptr::null(),
            stale: stale.as_mut_ptr(),
            starts: starts.as_mut_ptr(),
        }));
        let map = CodeMap { origins: vec![o as *const Origins as usize], ..Default::default() };
        assert!(map.take_over(0x2000));
        assert!(!map.take_over(0x3000));
        // SAFETY: the arrays above, read after the map's writes
        let read = |s: &[u8; 2], t: &[u32; 2]| unsafe { (core::ptr::read_volatile(&s[1]), core::ptr::read_volatile(&t[1])) };
        assert_eq!(read(&stale, &starts), (1, NO_START));
        map.set_original(0x2000, true);
        assert_eq!(read(&stale, &starts), (0, 0x2000));
        map.set_original(0x2000, false);
        assert_eq!(read(&stale, &starts), (1, NO_START));
        assert_eq!((stale[0], starts[0]), (0, 0x1000), "the other function untouched");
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

#[cfg(unix)]
fn open(path: &Path) -> Result<usize, String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: a NUL-terminated path; the library is never unloaded.
    let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if h.is_null() {
        let e = unsafe { libc::dlerror() };
        let why = if e.is_null() {
            std::io::Error::last_os_error().to_string()
        } else {
            // SAFETY: a NUL-terminated message from dlerror, read before any other dlopen
            unsafe { std::ffi::CStr::from_ptr(e) }.to_string_lossy().into_owned()
        };
        return Err(format!("{}: dlopen failed ({why})", path.display()));
    }
    Ok(h as usize)
}

#[cfg(unix)]
fn lib_symbol(lib: usize, name: &str) -> Option<*const u8> {
    use std::ffi::CString;
    let c = CString::new(name).ok()?;
    // SAFETY: a library handle from dlopen and a NUL-terminated name; dlerror clears and reports
    // the failure, because dlsym can legitimately return null.
    unsafe {
        libc::dlerror();
        let p = libc::dlsym(lib as _, c.as_ptr()) as *const u8;
        if libc::dlerror().is_null() {
            Some(p)
        } else {
            None
        }
    }
}

#[cfg(not(any(windows, unix)))]
fn open(path: &Path) -> Result<usize, String> {
    Err(format!("{}: 32-bit code libraries load on Windows only for now (A32-W5)", path.display()))
}

#[cfg(not(any(windows, unix)))]
fn lib_symbol(_lib: usize, _name: &str) -> Option<*const u8> {
    None
}
