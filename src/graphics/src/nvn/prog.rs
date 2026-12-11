//! Programs and shader keys.
//!
//! A stage's key is the first 8 bytes of sha256(control section bytes + code area), computed at SetShaders: NVN lets
//! the caller free the control section once SetShaders returns. NVN: the code area's length at control +0x704, the
//! control bytes in the key are its own length at +0x20 when that is in [0x760, 0x880), else 0x880. NVN2 (magic
//! 0x98761234, version 0xc9): the code length at +0x44, the first 0x48 control bytes with +0x30 hashed as zero.
//! The shader library (lane C) stores each translated stage under this key.

use super::entry::nvn_fns;
use super::obj::*;
use super::types::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

pub type ShaderKey = [u8; 8];

pub fn key_hex(k: &ShaderKey) -> String {
    k.iter().map(|b| format!("{b:02x}")).collect()
}

const NVN2_KEY_CTL: usize = 0x48;

/// # Safety
/// `c` points at a control section of at least 0x48 (NVN2) or 0x708 bytes.
unsafe fn nvn2_ctl(c: *const u8) -> bool {
    let magic = core::ptr::read_unaligned(c as *const u32);
    let ver = core::ptr::read_unaligned(c.add(4) as *const u32);
    magic == 0x98761234 && ver == 0xc9
}

/// The control section's bytes in the key and the code area's length.
/// # Safety
/// As `nvn2_ctl`.
pub unsafe fn ctl_lens(c: *const u8) -> (usize, usize) {
    if nvn2_ctl(c) {
        return (
            NVN2_KEY_CTL,
            core::ptr::read_unaligned(c.add(0x44) as *const u32) as usize,
        );
    }
    let ncode = core::ptr::read_unaligned(c.add(0x704) as *const u32) as usize;
    let own = core::ptr::read_unaligned(c.add(0x20) as *const u32) as usize;
    let nctl = if (0x760..0x880).contains(&own) {
        own
    } else {
        0x880
    };
    (nctl, ncode)
}

/// The key of one stage; None when the code area is not readable (`need_mapped`: not inside a known memory pool).
/// # Safety
/// The control section and, when in a pool, the code area are readable.
pub unsafe fn shader_key(sd: &NVNshaderData, need_mapped: bool) -> Option<ShaderKey> {
    if sd.control.is_null() {
        return None;
    }
    let (nctl, ncode) = ctl_lens(sd.control);
    let code = sd.data != 0 && ncode != 0 && ncode < (1 << 24);
    if need_mapped && !(code && crate::vk::mem::addr_known(sd.data, ncode as u64)) {
        return None;
    }
    let mut h = Sha256::new();
    if nvn2_ctl(sd.control) {
        let mut ctl = [0u8; NVN2_KEY_CTL];
        core::ptr::copy_nonoverlapping(sd.control, ctl.as_mut_ptr(), NVN2_KEY_CTL);
        ctl[0x30..0x34].fill(0);
        h.update(ctl);
    } else if shaders::nvn::key_skip().is_some() {
        // the profile's shader_key_skip: those control bytes hash as zeros, as the build's keys do
        let mut ctl = core::slice::from_raw_parts(sd.control, nctl).to_vec();
        shaders::nvn::apply_key_skip(&mut ctl);
        h.update(&ctl);
    } else {
        h.update(core::slice::from_raw_parts(sd.control, nctl));
    }
    if code {
        h.update(core::slice::from_raw_parts(sd.data as *const u8, ncode));
    }
    let d = h.finalize();
    let mut k = [0u8; 8];
    k.copy_from_slice(&d[..8]);
    Some(k)
}

#[derive(Default, Clone)]
struct ProgKeys {
    key: [Option<ShaderKey>; 6],
    /// the control bytes of a stage keyed later (its code area was in no pool yet at SetShaders)
    ctl: [Option<Vec<u8>>; 6],
    /// when a stage whose key failed to translate was last keyed again (`rekey_due`)
    rekeyed: [Option<std::time::Instant>; 6],
}

/// How often a stage whose shader failed to translate is keyed again from its code.
const REKEY_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// Whether a stage is keyed again from its code now: its key's live translation failed (the code may have been read
/// before the game had written all of it: Yoshi and the Mysterious Book's `cd17eb2ef29e654e`, zeros from 0x980, one
/// draw a frame skipped for the rest of the run), at most every `REKEY_EVERY`.
fn rekey_due(failed: bool, last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    failed && last.is_none_or(|t| now.duration_since(t) >= REKEY_EVERY)
}
static KEYS: Mutex<Option<HashMap<u64, ProgKeys>>> = Mutex::new(None);

/// The stage keys retained for a program. Unlike `prog_keys`, this preserves empty stage slots for capture/replay.
/// # Safety
/// `p` is a program the game initialized.
pub unsafe fn prog_stage_keys(p: &prog_t) -> [Option<ShaderKey>; 6] {
    let mut g = KEYS.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    let rec = map.entry(p.serial).or_default();
    for i in 0..(p.nstage as usize).min(6) {
        if rec.key[i].is_none() {
            let mut sd = p.sd[i];
            if let Some(c) = &rec.ctl[i] {
                sd.control = c.as_ptr();
            }
            rec.key[i] = shader_key(&sd, false);
            if let Some(k) = rec.key[i] {
                if sd.data != 0
                    && crate::vk::mem::addr_known(sd.data, ctl_lens(sd.control).1 as u64)
                {
                    live_if_missing(&k, &sd);
                }
                // the control section kept: the game may free it once SetShaders returns, and a re-key reads it
                if rec.ctl[i].is_none() && !sd.control.is_null() {
                    let n = ctl_lens(sd.control).0;
                    rec.ctl[i] = Some(core::slice::from_raw_parts(sd.control, n).to_vec());
                }
            }
        } else if let Some(k) = rec.key[i] {
            let now = std::time::Instant::now();
            if rekey_due(crate::vk::live::failed(&k), rec.rekeyed[i], now) {
                rec.rekeyed[i] = Some(now);
                // the control section as the game holds it now (it may have been written after SetShaders too) and
                // as kept then; the one whose key the library has, else the game's own if it keys differently
                let live = p.sd[i];
                let mut kept = live;
                if let Some(c) = &rec.ctl[i] {
                    kept.control = c.as_ptr();
                }
                let has = |k: &ShaderKey| crate::vk::Gpu::try_get().is_some_and(|g| g.shaders.has(k));
                let cands: Vec<(ShaderKey, NVNshaderData)> = [live, kept]
                    .into_iter()
                    .filter_map(|sd| shader_key(&sd, false).map(|k2| (k2, sd)))
                    .filter(|(k2, _)| *k2 != k)
                    .collect();
                let pick = cands
                    .iter()
                    .find(|(k2, _)| has(k2))
                    .or(cands.first())
                    .copied();
                if let Some((k2, sd)) = pick {
                    crate::vklog!(
                        "shader {} failed to translate; its code now keys as {}: that one is used",
                        key_hex(&k),
                        key_hex(&k2)
                    );
                    rec.key[i] = Some(k2);
                    if sd.data != 0
                        && crate::vk::mem::addr_known(sd.data, ctl_lens(sd.control).1 as u64)
                    {
                        live_if_missing(&k2, &sd);
                    }
                }
            }
        }
    }
    rec.key
}

/// A program serial's records go: its stage keys and kept control sections (`KEYS`, ~2 KB a stage) and its device
/// compute size (`prog2`). Called where the serial ends (Finalize, and SetShaders giving the object a new serial);
/// before, every SetShaders of the run kept its record.
pub fn forget_keys(serial: u64) {
    if let Some(m) = KEYS.lock().unwrap().as_mut() {
        m.remove(&serial);
    }
    super::prog2::forget_program(serial);
}

/// Restores the process-side key state which is not part of the guest `NVNprogram` object.
pub fn restore_prog_keys(serial: u64, keys: [Option<ShaderKey>; 6]) {
    KEYS.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(
            serial,
            ProgKeys {
                key: keys,
                ..Default::default()
            },
        );
}

/// The keys of a program's stages, by its serial (a game may copy an NVNprogram after SetShaders and draw with the copy).
/// # Safety
/// `p` is a program the game initialized.
pub unsafe fn prog_keys(p: &prog_t) -> Vec<ShaderKey> {
    prog_stage_keys(p).into_iter().flatten().collect()
}

/// A stage the shader library lacks goes to the live translator (its control and code copied: the game may free the
/// control section once SetShaders returns).
/// # Safety
/// `sd`'s control section and code area are readable.
unsafe fn live_if_missing(k: &ShaderKey, sd: &NVNshaderData) {
    let Some(g) = crate::vk::Gpu::try_get() else {
        return;
    };
    if g.shaders.has(k) || sd.control.is_null() || sd.data == 0 {
        return;
    }
    let (nctl, ncode) = ctl_lens(sd.control);
    let ctl = core::slice::from_raw_parts(sd.control, nctl).to_vec();
    let code = core::slice::from_raw_parts(sd.data as *const u8, ncode).to_vec();
    crate::vk::live::request(*k, ctl, code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_program_keys_do_not_rehash_guest_shader_pointers() {
        let serial = 0xffff_ffff_0000_0000 | std::process::id() as u64;
        let key = [0xf1, 0xaa, 0x1f, 0xe9, 0xef, 0x30, 0x01, 0x07];
        let mut keys = [None; 6];
        keys[1] = Some(key);
        restore_prog_keys(serial, keys);
        let p = prog_t {
            magic: MAGIC_PROG,
            nstage: 2,
            sd: unsafe { core::mem::zeroed() },
            serial,
        };
        assert_eq!(unsafe { prog_keys(&p) }, vec![key]);
    }

    /// A serial's records go when it ends (Finalize, a new SetShaders): `KEYS` and the device compute size kept no
    /// longer one record per SetShaders of the run.
    #[test]
    fn a_forgotten_serial_takes_its_records() {
        let serial = 0xfffe_ffff_0000_0000 | std::process::id() as u64;
        let other = serial + 1;
        restore_prog_keys(serial, [None; 6]);
        restore_prog_keys(other, [None; 6]);
        // an NVN2 compute stage asking for device compute memory (control +0xa8 = 1)
        let mut ctl = [0u8; 0x100];
        ctl[0..4].copy_from_slice(&0x9876_1234u32.to_le_bytes());
        ctl[4..8].copy_from_slice(&0xc9u32.to_le_bytes());
        ctl[0x56] = stage::COMPUTE as u8;
        ctl[0xa8] = 1;
        // SAFETY: plain data; the control section is the buffer above
        let mut sd: NVNshaderData = unsafe { core::mem::zeroed() };
        sd.control = ctl.as_ptr();
        unsafe { super::super::prog2::note_program(serial, &[sd]) };
        let has = |s: u64| KEYS.lock().unwrap().as_ref().is_some_and(|m| m.contains_key(&s));
        let compute = super::super::prog2::device_compute_of;
        assert!(has(serial) && compute(serial) != 0);
        forget_keys(serial);
        assert!(!has(serial), "its keys went");
        assert_eq!(compute(serial), 0, "its device compute size went");
        assert!(has(other), "another program's stay");
        forget_keys(other);
    }

    /// A stage whose shader failed to translate is keyed again, at most every `REKEY_EVERY`; a working one never.
    #[test]
    fn a_failed_stage_is_keyed_again_now_and_then() {
        let t0 = std::time::Instant::now();
        assert!(rekey_due(true, None, t0));
        assert!(!rekey_due(true, Some(t0), t0 + REKEY_EVERY / 2));
        assert!(rekey_due(true, Some(t0), t0 + REKEY_EVERY));
        assert!(!rekey_due(false, None, t0));
    }

    /// The key follows the code: code read before the game wrote all of it (zeros at its end, Yoshi's
    /// `cd17eb2ef29e654e`) keys differently from the whole code, so keying again finds the library's shader.
    #[test]
    fn the_key_follows_the_code_written_since() {
        let mut ctl = [0u8; NVN2_KEY_CTL];
        ctl[0..4].copy_from_slice(&0x9876_1234u32.to_le_bytes());
        ctl[4..8].copy_from_slice(&0xc9u32.to_le_bytes());
        ctl[0x44..0x48].copy_from_slice(&0x100u32.to_le_bytes());
        let mut code = vec![0u8; 0x100];
        code[..0x80].fill(0x5a);
        // SAFETY: plain data; the control section and code area are the buffers above
        let mut sd: NVNshaderData = unsafe { core::mem::zeroed() };
        sd.control = ctl.as_ptr();
        sd.data = code.as_ptr() as u64;
        let partial = unsafe { shader_key(&sd, false) }.unwrap();
        code[0x80..].fill(0xa5);
        let whole = unsafe { shader_key(&sd, false) }.unwrap();
        assert_ne!(partial, whole);
        assert_eq!(unsafe { shader_key(&sd, false) }, Some(whole), "the same code keys the same");
    }
}

nvn_fns! {
    fn nvnProgramInitialize(p: *mut NVNprogram, d: *mut NVNdevice) -> NVNboolean {
        let _ = d;
        core::ptr::write_bytes(p as *mut u8, 0, core::mem::size_of::<prog_t>());
        (*(p as *mut prog_t)).magic = MAGIC_PROG;
        1
    }
    fn nvnProgramFinalize(p: *mut NVNprogram) {
        let o = &mut *(p as *mut prog_t);
        crate::vk::Gpu::with(|g| g.prog_forget(o.serial));
        forget_keys(o.serial);
        o.magic = 0;
    }
    fn nvnProgramSetDebugLabel(p: *mut NVNprogram, s: *const u8) { let _ = (p, s); }
    fn nvnProgramSetShaders(p: *mut NVNprogram, n: i32, sd: *const NVNshaderData) -> NVNboolean {
        if !(0..=6).contains(&n) {
            crate::log::red(&format!("ProgramSetShaders stage count {n}"));
            return 0;
        }
        let o = &mut *(p as *mut prog_t);
        if o.serial != 0 {
            crate::vk::Gpu::with(|g| g.prog_forget(o.serial));
            forget_keys(o.serial);
        }
        o.nstage = n as u32;
        for i in 0..n as usize {
            o.sd[i] = *sd.add(i);
        }
        o.serial = super::new_serial();
        let mut rec = ProgKeys::default();
        for i in 0..n as usize {
            let s = &*sd.add(i);
            rec.key[i] = shader_key(s, true);
            if let Some(k) = rec.key[i] {
                live_if_missing(&k, s);
            }
            // kept for a stage keyed later and for a re-key (`rekey_due`): the game may free the control section
            if !s.control.is_null() {
                // nctl covers what ctl_lens reads again (+0x704 / +0x44)
                let (nctl, _) = ctl_lens(s.control);
                rec.ctl[i] = Some(core::slice::from_raw_parts(s.control, nctl).to_vec());
            }
        }
        // its pipeline-library parts made ahead (vk::pipe::prebuild)
        if let Some(g) = crate::vk::Gpu::try_get() {
            crate::vk::pipe::prebuild(g, rec.key.iter().flatten().copied().collect());
        }
        KEYS.lock().unwrap().get_or_insert_with(HashMap::new).insert(o.serial, rec);
        super::prog2::note_program(o.serial, core::slice::from_raw_parts(sd, n as usize));
        1
    }
}
